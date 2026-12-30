//! Enumeration + "taskbar quality" filtering + self-exclusion by pid.
//!
//! Reproduces the eligibility rules of the native Alt+Tab list (ref. Raymond Chen). The Win32
//! `unsafe` is confined here; the rest of the crate handles safe [`WindowInfo`]s.

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOTOWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetForegroundWindow,
    GetLastActivePopup, GetTitleBarInfo, GetWindowLongPtrW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, TITLEBARINFO, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use crate::{AppIdentity, Decision, WindowInfo, identity};

/// `TITLEBARINFO.rgstate[0]` = invisible title bar (UWP ghost frames). Stable MSAA value.
const STATE_SYSTEM_INVISIBLE: u32 = 0x0000_8000;

/// The top-level windows, in Z-order, classified. The enumeration callback only collects the
/// handles: the classification (process, identity through COM, styles) runs afterwards on the
/// caller's frame, where a panic can unwind to the service's supervisor. Inside the callback, a
/// frame that cannot unwind, it would end the core.
pub(crate) fn enumerate(exclude_pids: &[u32]) -> Vec<WindowInfo> {
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: `EnumWindows` calls `enum_proc` synchronously for each top-level window; `lparam`
    // carries an exclusive pointer to `found`, valid for the whole duration of the call.
    let ptr = &mut found as *mut Vec<HWND> as isize;
    let _ = unsafe { EnumWindows(Some(enum_proc), LPARAM(ptr)) };
    found
        .into_iter()
        .map(|hwnd| classify(hwnd, exclude_pids))
        .collect()
}

extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    // SAFETY: `lparam` is the `&mut Vec<HWND>` passed to `EnumWindows`.
    let found = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    found.push(hwnd);
    windows::core::BOOL(1) // continue
}

/// Collects the attributes of `hwnd` and applies the eligibility rules.
pub(crate) fn classify(hwnd: HWND, exclude_pids: &[u32]) -> WindowInfo {
    let pid = pid_of(hwnd);
    let decision = eligibility(hwnd, pid, exclude_pids);
    let title = window_text(hwnd);
    let class = class_name(hwnd);
    let exe = exe_path(hwnd, pid);
    // The identity is only used by dock windows → we only resolve it for the retained ones.
    let identity = if decision.is_included() {
        identity::identify(hwnd, &class, &exe)
    } else {
        AppIdentity::Unknown
    };
    let id = hwnd.0 as i64;
    WindowInfo {
        id,
        pid,
        process_started: if decision.is_included() {
            crate::commands::process_start_time(pid).unwrap_or(0)
        } else {
            0
        },
        title,
        class,
        exe,
        identity,
        minimized: is_iconic(hwnd),
        maximized: is_zoomed(hwnd),
        focused: is_foreground(hwnd),
        // Like the identity: only a dock uses it, so only the retained windows pay for it (2
        // user32/gdi32 calls, no COM).
        monitor: if decision.is_included() {
            crate::monitors::device_of_window(id)
        } else {
            String::new()
        },
        decision,
    }
}

/// Direct eligibility verdict from an `hwnd` (computes the pid) — without resolving the identity.
/// Used by the event-driven tracking to re-validate a window on every WinEvent, at a lower cost;
/// the tracking reads the **reason** (a cloak does not share the fate of a style change).
pub(crate) fn window_decision(hwnd: HWND, exclude_pids: &[u32]) -> crate::Decision {
    eligibility(hwnd, pid_of(hwnd), exclude_pids)
}

/// Revalidates a HWND that was already admitted into the tracked-window set.
///
/// A live HWND cannot change owning process. Rewalking the process-incarnation subtree on every
/// 250 ms reconciliation tick is therefore redundant and turns the PID-reuse hardening into a hot
/// `OpenProcess`/`GetProcessTimes` loop. New HWNDs still pass through [`window_decision`]; this path
/// only rechecks mutable window properties (visibility, cloak, styles and ownership).
pub(crate) fn tracked_window_decision(hwnd: HWND) -> crate::Decision {
    native_eligibility(hwnd)
}

/// "Alt+Tab list" eligibility rules, in the order Windows applies them — preceded by the
/// **self-exclusion by pid** (our own surfaces, whatever their styles): exact pid (`exclude_pids`:
/// the core) or **declared subtree** ([`crate::exclusion`]: the UI host and its descendants,
/// their windows do not carry our pids).
fn eligibility(hwnd: HWND, pid: u32, exclude_pids: &[u32]) -> Decision {
    if pid != 0 && (exclude_pids.contains(&pid) || crate::exclusion::is_ours(pid)) {
        return Decision::ExcludeShell;
    }
    native_eligibility(hwnd)
}

/// Local check of the reconciliation: visibility and extended styles, read without any
/// cross-process call. `true` when the window might have become ineligible; the full decision (DWM,
/// title bar) then settles it.
pub(crate) fn may_have_become_ineligible(hwnd: HWND) -> bool {
    // SAFETY: state reads on an HWND that may have been destroyed since.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return true;
    }
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    exstyle_exclusion(ex).is_some()
}

/// Can the window, which may not be visible yet, ever stand for its application on a taskbar? A
/// tool window never does, nor one that cannot be activated unless it asks to be listed: the
/// extended styles are given when the window is created, so this holds at its very creation.
pub(crate) fn may_be_listed_later(hwnd: HWND) -> bool {
    // SAFETY: state read on an HWND that may have been destroyed since.
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    exstyle_exclusion(ex).is_none()
}

fn native_eligibility(hwnd: HWND) -> Decision {
    // SAFETY: read-only calls on an HWND provided by EnumWindows.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return Decision::Exclude("invisible");
    }
    if is_cloaked(hwnd) {
        return Decision::Exclude("cloaked");
    }

    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if let Some(reason) = exstyle_exclusion(ex) {
        return Decision::Exclude(reason);
    }
    if ex & WS_EX_APPWINDOW.0 == 0 {
        // TASKBAR semantics, not alt-tab: the button belongs to the ROOT (non-owned) window, always
        // — an owned dialog never gets its own (which is why `WS_EX_APPWINDOW` exists). Chen's walk
        // (`GetLastActivePopup`) is an ALT-TAB rule: applied here, it excluded OrcaSlicer's main
        // window as long as a dialog was the last active popup — and since wx hides its closed
        // dialogs without destroying them, the app vanished from the dock (T17bis). We only keep it
        // as a fallback for a chain whose root is INVISIBLE (login dialog before the main window):
        // better to show the dialog than nothing.
        let root = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
        if root != hwnd {
            if unsafe { IsWindowVisible(root) }.as_bool() {
                return Decision::Exclude("owned (the visible root carries the button)");
            }
            if !is_last_active_visible_popup(hwnd) {
                return Decision::Exclude("owned / not the last active popup");
            }
        }
    }
    // Rule reserved for UWP frames (the "ghost windows" it targeted): a **borderless Win32 app
    // with a custom title bar** (OrcaSlicer, games, frameless Electron) ALSO reports
    // `STATE_SYSTEM_INVISIBLE` — the native taskbar shows it all the same. Generalized, the rule
    // excluded OrcaSlicer's main window (T17bis, 2nd layer behind Chen's walk).
    if is_uwp_frame_class(&class_name(hwnd)) && titlebar_invisible(hwnd) {
        return Decision::Exclude("titlebar invisible (frame UWP)");
    }
    Decision::Include
}

/// Classes of UWP frame windows — the only ones where "invisible titlebar" signals a ghost.
fn is_uwp_frame_class(class: &str) -> bool {
    class == "ApplicationFrameWindow" || class == "Windows.UI.Core.CoreWindow"
}

/// Exclusions by extended styles — **taskbar** semantics (T17ter, measured on Raycast):
/// - `WS_EX_TOOLWINDOW` **never** gets a button, not even `WS_EX_APPWINDOW` forces it (the native
///   taskbar does not show Raycast's TOOL+APPWINDOW window; APPWINDOW only forces against the
///   *owned* exclusion);
/// - `WS_EX_NOACTIVATE` gets no button **by default**, APPWINDOW forces it (MSDN doc) — the rule
///   had never been wired.
fn exstyle_exclusion(ex: u32) -> Option<&'static str> {
    if ex & WS_EX_TOOLWINDOW.0 != 0 {
        return Some("tool window");
    }
    if ex & WS_EX_NOACTIVATE.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 {
        return Some("noactivate without appwindow");
    }
    None
}

/// `DWMWA_CLOAKED` ≠ 0: hidden by DWM (other virtual desktop, suspended UWP).
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: local buffer of the right size; the API writes a u32.
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    ok.is_ok() && cloaked != 0
}

/// Raymond Chen's canonical walk (root owner → chain of visible `GetLastActivePopup`s).
fn is_last_active_visible_popup(hwnd: HWND) -> bool {
    // SAFETY: series of read-only calls on top-level HWNDs.
    unsafe {
        let mut walk = GetAncestor(hwnd, GA_ROOTOWNER);
        loop {
            let last = GetLastActivePopup(walk);
            if last == walk || IsWindowVisible(last).as_bool() {
                walk = last;
                break;
            }
            walk = last;
        }
        walk == hwnd
    }
}

fn titlebar_invisible(hwnd: HWND) -> bool {
    let mut info = TITLEBARINFO {
        cbSize: std::mem::size_of::<TITLEBARINFO>() as u32,
        rcTitleBar: RECT::default(),
        rgstate: [0; 6],
    };
    // SAFETY: `info` correctly sized through `cbSize`.
    if unsafe { GetTitleBarInfo(hwnd, &mut info) }.is_err() {
        return false;
    }
    info.rgstate[0] & STATE_SYSTEM_INVISIBLE != 0
}

pub(crate) fn window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: `GetWindowTextW` bounds the write by `buf.len()` and returns the copied length.
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

pub(crate) fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: same, bounded by `buf.len()`.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

/// App key (`group_key`) of an **arbitrary** window — same identity resolution as the window list.
/// Used to align an external signal (e.g. flash/shell-hook) with the identity the dock
/// displays: the flashing window resolves to the **same** key as its dock tile. `None` if the
/// identity is undetermined. Assumes COM is initialized (as the identity resolution does in
/// general).
pub(crate) fn app_key_of(hwnd: HWND) -> Option<String> {
    let class = class_name(hwnd);
    let exe = exe_of(hwnd);
    match identity::identify(hwnd, &class, &exe) {
        AppIdentity::Unknown => None,
        id => Some(id.group_key()),
    }
}

/// PID owning `hwnd` (0 if undetermined).
pub(crate) fn pid_of(hwnd: HWND) -> u32 {
    let mut pid: u32 = 0;
    // SAFETY: `GetWindowThreadProcessId` writes the pid into `pid`.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// Exe path through `QueryFullProcessImageNameW`. `None` if the process is inaccessible.
fn exe_path(hwnd: HWND, pid: u32) -> Option<String> {
    let _ = hwnd;
    if pid == 0 {
        return None;
    }
    // SAFETY: handle closed at the end of the function; the write is bounded by `size` (in/out).
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let res = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        res.ok()?;
        Some(String::from_utf16_lossy(&buf[..size as usize]))
    }
}

/// Path of the exe **owning a window** (shared utility — the systray uses it for a stable
/// identity and the icon fallback). `None` if the process is inaccessible.
pub(crate) fn exe_of(hwnd: HWND) -> Option<String> {
    exe_path(hwnd, pid_of(hwnd))
}

/// Is the window minimized (iconified)?
pub(crate) fn is_iconic(hwnd: HWND) -> bool {
    // SAFETY: read-only.
    unsafe { IsIconic(hwnd) }.as_bool()
}

/// Is the window maximized (zoomed)?
pub(crate) fn is_zoomed(hwnd: HWND) -> bool {
    // SAFETY: read-only state query.
    unsafe { IsZoomed(hwnd) }.as_bool()
}

/// Is the window in the foreground?
fn is_foreground(hwnd: HWND) -> bool {
    // SAFETY: read-only.
    unsafe { GetForegroundWindow() == hwnd }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The enumeration classifies each top-level window once, in Z-order, after the callback that
    /// only collected the handles. Read-only: no window is touched.
    #[test]
    fn the_enumeration_classifies_every_collected_window_once() {
        let mut collected: Vec<HWND> = Vec::new();
        // SAFETY: same contract as in `enumerate`.
        let _ = unsafe {
            EnumWindows(
                Some(enum_proc),
                LPARAM(&mut collected as *mut Vec<HWND> as isize),
            )
        };
        let listed = enumerate(&[]);
        let ids: std::collections::HashSet<i64> = listed.iter().map(|window| window.id).collect();
        assert_eq!(ids.len(), listed.len(), "each window once");
        assert!(!collected.is_empty() && !listed.is_empty());
    }

    const TOOL: u32 = WS_EX_TOOLWINDOW.0;
    const NOACT: u32 = WS_EX_NOACTIVATE.0;
    const APPWIN: u32 = WS_EX_APPWINDOW.0;

    /// Taskbar semantics of the styles (T17ter, measured Raycast cases): TOOLWINDOW always excludes
    /// (even APPWINDOW), NOACTIVATE excludes by default (APPWINDOW forces it), the rest passes.
    #[test]
    fn exstyle_taskbar_semantics() {
        // The Raycast overlay: TOOL + NOACTIVATE (+ layered/transparent, no effect here).
        assert_eq!(exstyle_exclusion(TOOL | NOACT), Some("tool window"));
        // The "dismissed" Raycast main window: TOOL + APPWINDOW → still no button.
        assert_eq!(exstyle_exclusion(TOOL | APPWIN), Some("tool window"));
        // NOACTIVATE alone: no button by default…
        assert_eq!(
            exstyle_exclusion(NOACT),
            Some("noactivate without appwindow")
        );
        // …but APPWINDOW forces it (MSDN doc).
        assert_eq!(exstyle_exclusion(NOACT | APPWIN), None);
        // Ordinary window or plain APPWINDOW: passes.
        assert_eq!(exstyle_exclusion(0), None);
        assert_eq!(exstyle_exclusion(APPWIN), None);
    }

    /// Only the UWP frame classes undergo the "invisible titlebar" rule (T17bis): a Win32
    /// borderless app with a custom title (OrcaSlicer, wx) would trigger it wrongly.
    #[test]
    fn titlebar_rule_targets_uwp_frames_only() {
        assert!(is_uwp_frame_class("ApplicationFrameWindow"));
        assert!(is_uwp_frame_class("Windows.UI.Core.CoreWindow"));
        assert!(!is_uwp_frame_class("wxWindowNR"));
        assert!(!is_uwp_frame_class("Chrome_WidgetWin_1"));
    }
}
