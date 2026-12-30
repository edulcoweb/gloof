//! Window commands: focus / restore / minimize + **foreground lock**.
//!
//! `SetForegroundWindow` is locked: a background process does not steal the foreground without the
//! right to. Two paths: [`focus`] tries the **clean** path then a **forced** fallback
//! (`AttachThreadInput`, like komorebi). `restore`/`minimize` go through `ShowWindowAsync`
//! (**Async required** — a frozen app does not block) and escape the lock.
//!
//! A window of an elevated process is out of reach of both paths (UIPI): `ShowWindowAsync` is
//! refused (access denied) and `AttachThreadInput` fails, so a minimized one stays minimized.
//! The window commands then post the matching `WM_SYSCOMMAND` instead, which UIPI lets through, and
//! [`focus`] falls back on the system's task switch (`SwitchToThisWindow`), which restores it like
//! Alt+Tab does.
//!
//! The API takes the window `id` (the HWND exposed as an `i64`). Since the foreground change is
//! **asynchronous**, [`focus`] confirms with a bounded wait; in production the real success signal
//! is the tracking's `EVENT_SYSTEM_FOREGROUND`. On click, the UI host hands the foreground
//! right over to the core's PID only; the core keeps the authority and runs this command.

use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, GetProcessTimes, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsZoomed, PostMessageW, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE,
    SHOW_WINDOW_CMD, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
    SwitchToThisWindow, WM_CLOSE, WM_SYSCOMMAND,
};

/// Maximum delay for the foreground to settle (ms) before concluding that a path failed.
const FOREGROUND_SETTLE_MS: u64 = 300;

/// Result of a focus: the path that succeeded, or the failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusResult {
    /// Brought to the front by the clean path (`SetForegroundWindow`).
    Clean,
    /// Brought to the front by the forced fallback (`AttachThreadInput`).
    Forced,
    /// Brought back by the system's task switch (`SwitchToThisWindow`): the window belongs to an
    /// elevated process, out of reach of the two other paths.
    Switched,
    /// Refused by both paths (stubborn foreground lock / UIPI).
    Failed,
}

/// Result of an [`activate_or_minimize`].
#[derive(Debug, Clone, Copy)]
pub enum Action {
    Minimized,
    Focused(FocusResult),
}

/// Result of toggling the native maximized state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaximizeAction {
    Maximized,
    Restored,
}

fn hwnd(id: i64) -> HWND {
    HWND(id as *mut core::ffi::c_void)
}

/// Asks `show` asynchronously (a frozen application does not block). Refused toward a window of an
/// elevated process (UIPI), the request is posted as the system command `fallback` instead, as the
/// window's own caption buttons would.
fn show_async(h: HWND, show: SHOW_WINDOW_CMD, fallback: u32) {
    // SAFETY: asynchronous command, then a posted message (non-blocking) to a third-party HWND.
    unsafe {
        if !ShowWindowAsync(h, show).as_bool() {
            let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(fallback as usize), LPARAM(0));
        }
    }
}

pub(crate) fn process_start_time(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: the process handle is owned here and all FILETIME values are writable out params.
    let result =
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) };
    unsafe {
        let _ = CloseHandle(process);
    }
    result.ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Revalidates a server-side window target immediately before a native action.
pub fn identity_is_current(id: i64, expected_pid: u32, expected_started: u64) -> bool {
    if expected_pid == 0 || expected_started == 0 {
        return false;
    }
    let target = hwnd(id);
    if !unsafe { IsWindow(Some(target)) }.as_bool() {
        return false;
    }
    let mut current_pid = 0;
    unsafe { GetWindowThreadProcessId(target, Some(&mut current_pid)) };
    current_pid == expected_pid && process_start_time(current_pid) == Some(expected_started)
}

/// Is the window in the foreground?
pub fn is_foreground(id: i64) -> bool {
    // SAFETY: read-only.
    unsafe { GetForegroundWindow() == hwnd(id) }
}

/// Minimizes (`ShowWindowAsync`, never synchronous). Not subject to the foreground lock.
pub fn minimize(id: i64) {
    show_async(hwnd(id), SW_MINIMIZE, SC_MINIMIZE);
}

/// Requests the window's **clean close** (`WM_CLOSE`, never a process kill). Posted (asynchronous):
/// the app receives its request and decides (a "save?" dialog, a refusal…) without blocking the
/// core, even when frozen. Closing a process's last window makes it quit — that is the intended
/// behavior (taskbar parity), not a kill.
pub fn close(id: i64) {
    // SAFETY: posted message (non-blocking) to a third-party HWND; no shared pointer.
    unsafe {
        let _ = PostMessageW(Some(hwnd(id)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Restores if iconified. Not subject to the foreground lock.
pub fn restore(id: i64) {
    let h = hwnd(id);
    // SAFETY: read-only query.
    if unsafe { IsIconic(h) }.as_bool() {
        show_async(h, SW_RESTORE, SC_RESTORE);
    }
}

/// Maximize a normal window, or restore one that is already maximized. The request stays
/// asynchronous so a hung target cannot block the core.
pub fn toggle_maximize(id: i64) -> MaximizeAction {
    let h = hwnd(id);
    // SAFETY: read-only state query.
    if unsafe { IsZoomed(h) }.as_bool() {
        show_async(h, SW_RESTORE, SC_RESTORE);
        MaximizeAction::Restored
    } else {
        show_async(h, SW_MAXIMIZE, SC_MAXIMIZE);
        MaximizeAction::Maximized
    }
}

/// Taskbar-style toggle: in the foreground → minimize; otherwise focus.
pub fn activate_or_minimize(id: i64) -> Action {
    if is_foreground(id) {
        minimize(id);
        Action::Minimized
    } else {
        Action::Focused(focus(id))
    }
}

/// Brings to the foreground by the clean path, forced fallback if it fails, then the task switch
/// for a window out of reach of both. Confirms each with a bounded wait: in front **and** shown.
pub fn focus(id: i64) -> FocusResult {
    let h = hwnd(id);
    restore(id);
    // SAFETY: foreground command; result confirmed by `wait_in_front`.
    unsafe {
        let _ = SetForegroundWindow(h);
    }
    if wait_in_front(h, FOREGROUND_SETTLE_MS) {
        return FocusResult::Clean;
    }
    force_foreground(h);
    if wait_in_front(h, FOREGROUND_SETTLE_MS) {
        return FocusResult::Forced;
    }
    // Last resort only: Microsoft documents this call as not meant for general use.
    // SAFETY: plain call on a window handle; `true` restores a minimized window.
    unsafe { SwitchToThisWindow(h, true) };
    if wait_in_front(h, FOREGROUND_SETTLE_MS) {
        FocusResult::Switched
    } else {
        FocusResult::Failed
    }
}

/// Hands the foreground right this process holds (after a click on a surface) over to the
/// process of `h`: a restore asked next with `ShowWindowAsync` runs on the window's own thread,
/// which may then activate the window as it comes back, like a click on its taskbar button.
pub(crate) fn allow_foreground(h: HWND) {
    // SAFETY: plain calls on a window handle.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
    }
}

/// Brings `h` to the foreground by the clean path only, at once, without the bounded wait nor the
/// forced fallback of [`focus`] (which stays the caller's next step). `true` when it is in front.
pub(crate) fn foreground_now(h: HWND) -> bool {
    // SAFETY: plain foreground calls on a window handle.
    unsafe {
        GetForegroundWindow() == h || SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h
    }
}

/// Brings the shown `h` in front by the documented fallback of [`force_foreground`], without
/// asking a restore (a maximized window stays maximized).
pub(crate) fn force_front(h: HWND) {
    // SAFETY: each `AttachThreadInput(.., true)` is detached before exiting.
    unsafe {
        let fg = GetForegroundWindow();
        let our = GetCurrentThreadId();
        let fg_thread = if fg.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, None)
        };
        let target_thread = GetWindowThreadProcessId(h, None);
        let attached =
            fg_thread != 0 && fg_thread != our && AttachThreadInput(our, fg_thread, true).as_bool();
        let joined = attached
            && target_thread != 0
            && target_thread != fg_thread
            && AttachThreadInput(target_thread, fg_thread, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if joined {
            let _ = AttachThreadInput(target_thread, fg_thread, false);
        }
        if attached {
            let _ = AttachThreadInput(our, fg_thread, false);
        }
    }
}

/// Waits (bounded) for `h` to be the foreground window and not minimized: an elevated window can
/// take the foreground while it stays minimized, which shows nothing.
fn wait_in_front(h: HWND, timeout_ms: u64) -> bool {
    let start = std::time::Instant::now();
    loop {
        // SAFETY: read-only.
        if unsafe { GetForegroundWindow() == h && !IsIconic(h).as_bool() } {
            return true;
        }
        if start.elapsed().as_millis() as u64 >= timeout_ms {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
}

/// Documented fallback: attaches our input queue (and the target's) to the foreground thread's,
/// just long enough to raise the window. To be kept behind this path, never by default.
fn force_foreground(h: HWND) {
    // SAFETY: each `AttachThreadInput(.., true)` is detached before exiting.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return;
        }
        let our = GetCurrentThreadId();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let target_thread = GetWindowThreadProcessId(h, None);
        if fg_thread == 0 || target_thread == 0 {
            return;
        }
        let _ = AttachThreadInput(our, fg_thread, true);
        let _ = AttachThreadInput(target_thread, fg_thread, true);
        let _ = ShowWindowAsync(h, SW_RESTORE);
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        let _ = AttachThreadInput(target_thread, fg_thread, false);
        let _ = AttachThreadInput(our, fg_thread, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_or_incomplete_native_identity_fails_closed() {
        assert!(!identity_is_current(0, 0, 0));
        assert!(!identity_is_current(0, 1, 1));
    }
}
