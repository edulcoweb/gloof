//! Attention requests: **flash** detection (`FlashWindowEx`) through the **shell hooks**.
//!
//! The real taskbar makes the button of an app that calls `FlashWindowEx` blink; it learns about it
//! through `RegisterShellHookWindow` → `SHELLHOOK` message with code **`HSHELL_FLASH`**. We
//! subscribe to it, resolve the flashing window
//! to an **app key** (same resolver as the window list → keys identical to the dock), and **clear**
//! the app on its activation (the flash stops when the user looks at it).
//!
//! **Starting applications**: the same window receives `HSHELL_WINDOWCREATED` for every
//! unowned top-level window that **becomes visible**, even if the tracking (`watch`) does not list
//! it yet (UWP frame, window hidden by DWM, untitled). Measured by the tests' probe: a window
//! created invisible is only announced when it is first shown, not when it is created (creation is
//! only seen through `EVENT_OBJECT_CREATE`, which the tracking deliberately does not hook), and a
//! tool or owned window is never announced. The message already arrives (no extra
//! hook or wake-up); it is only handled if someone is listening (`wanted`), and the identity
//! resolution is paid once per process, for a process that has just been born (see
//! [`crate::start`]).
//!
//! **TOP-LEVEL window required**: a *message-only* window (`HWND_MESSAGE`) receives **no** shell
//! hook (observed in the spike). Dedicated thread with a message pump (like
//! [`systray`](crate::systray) and [`watch`](crate::watch)). Assumes COM is initialized by the
//! caller (identity resolution).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use crate::start::{self, Seen};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, DispatchMessageW,
    GetMessageW, KillTimer, MSG, RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW,
    SetTimer, TranslateMessage, WINDOW_EX_STYLE, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::w;

/// Shell hook codes (not exposed by the crate). `HSHELL_FLASH` = `HSHELL_REDRAW | HSHELL_HIGHBIT`.
const HSHELL_WINDOWCREATED: u32 = 1;
const HSHELL_WINDOWDESTROYED: u32 = 2;
const HSHELL_WINDOWACTIVATED: u32 = 4;
/// The keyboard language changed or a new layout was loaded (`lParam`: the layout).
const HSHELL_LANGUAGE: u32 = 8;
const HSHELL_RUDEAPPACTIVATED: u32 = 0x8004;
const HSHELL_FLASH: u32 = 0x8006;

/// What the Keyboard language Module listens to on this same hook window: `Language` when
/// Windows says the layout changed, `Activated` when another window was activated (the layout is
/// per thread, so it may be another one now). The callback only wakes the module's provider: it runs
/// on this thread's pump and must not wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Language,
    Activated,
}

type InputListener = std::sync::Arc<dyn Fn(InputEvent) + Send + Sync>;

static INPUT_LISTENER: std::sync::Mutex<Option<InputListener>> = std::sync::Mutex::new(None);
/// The last activated top-level window that is not one of gloof's own, as an `HWND` value: the
/// window whose keyboard layout the user means while a gloof Flyout holds the foreground.
static LAST_APP_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Whether the module listens at all: while it does not (no Bar declares it), the hook window
/// does nothing for these messages, not even the lookup of whose window it is.
static INPUT_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Says whether the listener of [`InputEvent`]s is wanted now.
pub fn set_input_wanted(wanted: bool) {
    INPUT_WANTED.store(wanted, std::sync::atomic::Ordering::Relaxed);
}

/// Registers the listener of [`InputEvent`]s. The shell hook already runs for the dock; this adds
/// no hook and no wake-up of its own.
pub fn set_input_listener(listener: impl Fn(InputEvent) + Send + Sync + 'static) {
    *INPUT_LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::sync::Arc::new(listener));
}

/// The last window of an application (not gloof's) that was activated, if it still exists.
pub fn last_app_window() -> Option<isize> {
    let hwnd = LAST_APP_WINDOW.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: a documented validity check on a handle value.
    (hwnd != 0
        && unsafe {
            windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(HWND(
                hwnd as *mut core::ffi::c_void,
            )))
        }
        .as_bool())
    .then_some(hwnd)
}

/// The window whose keyboard layout the user means: the foreground window, or, while one of
/// gloof's own windows (a Flyout) holds the foreground, the last application window that did.
pub fn foreground_app_window() -> Option<isize> {
    // SAFETY: a documented read of the foreground window.
    let foreground = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    if !foreground.0.is_null() {
        let pid = crate::filter::pid_of(foreground);
        if pid != 0 && !crate::exclusion::is_ours(pid) {
            return Some(foreground.0 as isize);
        }
    }
    last_app_window()
}

fn notify_input(event: InputEvent) {
    if !INPUT_WANTED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let listener = INPUT_LISTENER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(listener) = listener {
        listener(event);
    }
}

/// An activation: remembers the window when it is an application's, and tells the module.
fn window_activated(target: HWND) {
    if !INPUT_WANTED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if !target.0.is_null() {
        let pid = crate::filter::pid_of(target);
        if pid != 0 && !crate::exclusion::is_ours(pid) {
            LAST_APP_WINDOW.store(target.0 as isize, std::sync::atomic::Ordering::Relaxed);
        }
    }
    notify_input(InputEvent::Activated);
}

type Sink = Box<dyn FnMut(Vec<String>)>;
type CreatedSink = Box<dyn FnMut(Created)>;

/// The first window of a process that has just started, seen when it becomes visible (listed by the
/// window tracking or not yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    /// Group key the window tracking would give its windows (AUMID or executable), as far as the
    /// window can tell at its creation: an application that declares its AUMID later on shows an
    /// executable key here.
    pub key: String,
    /// Executable of the process, lowercase: the other key a pinned item may stand under.
    pub exe_key: Option<String>,
}

thread_local! {
    /// App keys currently requesting attention (flash in progress).
    static FLASHING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// Callback installed by [`run`]: receives the current set on every change.
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
    /// Id of the `SHELLHOOK` message (resolved at startup).
    static HOOK_MSG: Cell<u32> = const { Cell::new(0) };
    /// Receives the first window of a process that starts.
    static CREATED: RefCell<Option<CreatedSink>> = const { RefCell::new(None) };
    /// Is anyone waiting for these windows? Without a subscriber, creating a window costs nothing.
    static WANTED: RefCell<Option<Box<dyn Fn() -> bool>>> = const { RefCell::new(None) };
    /// Exact pids of our own processes (the core): their windows are never an app's.
    static EXCLUDE: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// Processes already looked at.
    static SEEN: RefCell<Seen> = RefCell::new(Seen::default());
}

/// Starts listening to the shell hooks (to be launched on a dedicated thread). `on_change` receives
/// the set of app keys requesting attention **on every change** (flash added / app activated).
/// `on_created` receives the first window of each process that starts, as long as `wanted` answers
/// yes; `exclude_pids`: the core's processes, never an application. Pumps indefinitely.
pub fn run(
    on_change: impl FnMut(Vec<String>) + 'static,
    on_created: impl FnMut(Created) + 'static,
    wanted: impl Fn() -> bool + 'static,
    exclude_pids: Vec<u32>,
    should_stop: impl Fn() -> bool,
    mut on_tick: impl FnMut(),
) {
    SINK.with(|s| *s.borrow_mut() = Some(Box::new(on_change)));
    CREATED.with(|s| *s.borrow_mut() = Some(Box::new(on_created)));
    WANTED.with(|s| *s.borrow_mut() = Some(Box::new(wanted)));
    EXCLUDE.with(|s| *s.borrow_mut() = exclude_pids);
    // SAFETY: standard Win32 sequence (class → top-level window → shell hook → pump). Failures
    // logged.
    unsafe {
        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => return eprintln!("[attention] GetModuleHandleW: {e}"),
        };
        let class = w!("gloof.attention.shellhook");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        // Invisible TOP-LEVEL (never shown): message-only windows do not receive the shell hooks.
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("gloof attention"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => return eprintln!("[attention] CreateWindowExW: {e}"),
        };
        let hook_msg = RegisterWindowMessageW(w!("SHELLHOOK"));
        HOOK_MSG.with(|c| c.set(hook_msg));
        let ok = RegisterShellHookWindow(hwnd).as_bool();
        eprintln!("[attention] shell hook active ({ok}) — listening for HSHELL_FLASH");

        crate::watch_trace::name_thread("attention");
        let timer = SetTimer(None, 1, 500, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_TIMER {
                crate::watch_trace::tick("timer");
                crate::watch_trace::report_if_due();
                on_tick();
                if should_stop() {
                    break;
                }
                continue;
            }
            // The shell posts its notifications: they are handled here, on the service's own frame,
            // where a panic stops this service and its supervisor starts it again. Inside the window
            // procedure, a frame that cannot unwind, it would end the core.
            if is_shell_hook(&msg, hwnd, hook_msg) {
                shell_message(
                    msg.wParam.0 as u32,
                    HWND(msg.lParam.0 as *mut core::ffi::c_void),
                );
                continue;
            }
            crate::watch_trace::tick("other message");
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if timer != 0 {
            let _ = KillTimer(None, timer);
        }
        let _ = DeregisterShellHookWindow(hwnd);
        let _ = DestroyWindow(hwnd);
        SINK.with(|sink| *sink.borrow_mut() = None);
        CREATED.with(|sink| *sink.borrow_mut() = None);
        WANTED.with(|wanted| *wanted.borrow_mut() = None);
        FLASHING.with(|flashing| flashing.borrow_mut().clear());
    }
}

/// `HSHELL_WINDOWCREATED`: a top-level window became visible. Everything cheap comes first and the
/// identity last, so that the appearance of a window costs a few reads of its styles unless it is
/// the first window of a process that has just started.
fn window_created(target: HWND) {
    if !WANTED.with(|wanted| wanted.borrow().as_ref().is_some_and(|wanted| wanted())) {
        return;
    }
    if !crate::filter::may_be_listed_later(target)
        || start::is_helper_class(&crate::filter::class_name(target))
    {
        return;
    }
    let pid = crate::filter::pid_of(target);
    if pid == 0 || EXCLUDE.with(|exclude| exclude.borrow().contains(&pid)) {
        return;
    }
    let Some(started) = crate::commands::process_start_time(pid) else {
        return;
    };
    // Once per process, whatever its age: an old process is not looked at again either.
    if !SEEN.with(|seen| seen.borrow_mut().first(pid, started)) {
        return;
    }
    if !start::is_young(started, start::filetime_now()) || crate::exclusion::is_ours(pid) {
        return;
    }
    let Some(key) = crate::filter::app_key_of(target) else {
        return;
    };
    let exe_key = crate::filter::exe_of(target).map(|exe| exe.to_lowercase());
    CREATED.with(|sink| {
        if let Some(sink) = sink.borrow_mut().as_mut() {
            sink(Created { key, exe_key });
        }
    });
}

/// The trace's name for a shell hook code: `HSHELL_REDRAW`, a title or icon redrawn, is the
/// one an application can repeat many times a second.
fn shell_hook_name(code: u32) -> &'static str {
    const HSHELL_GETMINRECT: u32 = 5;
    const HSHELL_REDRAW: u32 = 6;
    match code {
        HSHELL_WINDOWCREATED => "shell window created",
        HSHELL_WINDOWDESTROYED => "shell window destroyed",
        HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => "shell activated",
        HSHELL_LANGUAGE => "shell language",
        HSHELL_FLASH => "shell flash",
        HSHELL_REDRAW => "shell redraw",
        HSHELL_GETMINRECT => "shell minimize rect",
        _ => "shell other",
    }
}

/// Whether `message`, taken from the queue, is a shell notification for the hook window `window`
/// (`hook`: the registered `SHELLHOOK` message, 0 before it is known).
fn is_shell_hook(message: &MSG, window: HWND, hook: u32) -> bool {
    hook != 0 && message.message == hook && message.hwnd == window
}

/// A shell notification: `code` is the `HSHELL_*` event, `target` the window it is about.
fn shell_message(code: u32, target: HWND) {
    // Every shell hook of the session reaches this thread, whatever the code; counted here
    // once, whether the pump took it or the window procedure got it sent.
    crate::watch_trace::tick(shell_hook_name(code));
    if code == HSHELL_LANGUAGE {
        notify_input(InputEvent::Language);
    } else if code == HSHELL_WINDOWACTIVATED || code == HSHELL_RUDEAPPACTIVATED {
        window_activated(target);
    }
    let changed = match code {
        // A top-level window becomes visible: an app may be starting.
        HSHELL_WINDOWCREATED => {
            window_created(target);
            false
        }
        // A window flashes → its app requests attention.
        HSHELL_FLASH => crate::filter::app_key_of(target)
            .map(|k| FLASHING.with(|f| f.borrow_mut().insert(k)))
            .unwrap_or(false),
        // An app is activated (the user looks at it), or a flashing window is destroyed without
        // having been activated (closed from its tray menu / process ended) → the flash stops,
        // we clear it. Without the DESTROYED case, an app closed without focus left its key in
        // FLASHING indefinitely (phantom attention badge when relaunched).
        HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED | HSHELL_WINDOWDESTROYED => {
            crate::filter::app_key_of(target)
                .map(|k| FLASHING.with(|f| f.borrow_mut().remove(&k)))
                .unwrap_or(false)
        }
        _ => false,
    };
    if changed {
        let apps: Vec<String> = FLASHING.with(|f| f.borrow().iter().cloned().collect());
        SINK.with(|s| {
            if let Some(cb) = s.borrow_mut().as_mut() {
                cb(apps);
            }
        });
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // The pump handles the notifications the shell posts (see `run`): only one sent to the window
    // directly comes here.
    let hook = HOOK_MSG.try_with(Cell::get).unwrap_or(0);
    if hook != 0 && msg == hook {
        shell_message(wparam.0 as u32, HWND(lparam.0 as *mut core::ffi::c_void));
        return LRESULT(0);
    }
    // SAFETY: standard delegation outside the shell hook message.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        SW_SHOWNA, ShowWindow, WINDOW_STYLE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
    };

    /// The pump takes the shell's notifications for its own hook window only, and only once the
    /// `SHELLHOOK` message is known; everything else goes on to the window procedure.
    #[test]
    fn the_pump_takes_the_shell_notifications_of_its_window_only() {
        const HOOK: u32 = 0xC123;
        let window = HWND(0x10 as *mut core::ffi::c_void);
        let other = HWND(0x20 as *mut core::ffi::c_void);
        let message = |hwnd: HWND, message: u32| MSG {
            hwnd,
            message,
            ..Default::default()
        };
        assert!(is_shell_hook(&message(window, HOOK), window, HOOK));
        assert!(!is_shell_hook(&message(other, HOOK), window, HOOK));
        assert!(!is_shell_hook(&message(window, WM_TIMER), window, HOOK));
        assert!(!is_shell_hook(&message(window, 0), window, 0));
    }

    /// What the hook window received after a step of the probe: its name, the window of the step
    /// and every (code, window) message.
    type Step = (&'static str, isize, Vec<(u32, isize)>);

    thread_local! {
        static PROBED: RefCell<Vec<(u32, isize)>> = const { RefCell::new(Vec::new()) };
        static PROBE_HOOK: Cell<u32> = const { Cell::new(0) };
    }

    extern "system" fn probe_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == PROBE_HOOK.with(Cell::get) {
            PROBED.with(|probed| probed.borrow_mut().push((wparam.0 as u32, lparam.0)));
            return LRESULT(0);
        }
        // SAFETY: standard delegation.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// Pumps this thread's messages for `ms` milliseconds.
    unsafe fn pump(ms: u32) {
        // SAFETY: standard thread timer and pump, on the probe's thread.
        unsafe {
            let timer = SetTimer(None, 1, ms, None);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                if msg.message == WM_TIMER {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = KillTimer(None, timer);
        }
    }

    /// **Probe** (not a test of the suite): when does the shell hook window receive
    /// `HSHELL_WINDOWCREATED`? It creates windows of its own on a pump of its own, all 1 x 1 pixel
    /// and out of every screen (-32000, -32000), and reads which of them the hook reports, and when.
    /// Nothing of anybody else's is read. Measured on Windows 11 (10.0.28020): a window created
    /// hidden is reported when it is first shown, one created visible at once, a tool window and an
    /// owned window never.
    /// `cargo test -p loof-winsys -- --ignored --nocapture shell_hook_reports`
    #[test]
    #[ignore = "probe: registers a shell hook window for a second"]
    fn shell_hook_reports_the_creation_of_windows() {
        // SAFETY: standard Win32 sequence on a dedicated test thread (class, windows, pump).
        let result = std::thread::spawn(|| unsafe {
            let hinstance = GetModuleHandleW(None).unwrap();
            let class = w!("gloof.probe.shellhook");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(probe_proc),
                hInstance: hinstance.into(),
                lpszClassName: class,
                ..Default::default()
            });
            let make = |ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, owner: Option<HWND>| {
                CreateWindowExW(
                    ex,
                    class,
                    w!("gloof probe"),
                    style,
                    -32000,
                    -32000,
                    1,
                    1,
                    owner,
                    None,
                    Some(hinstance.into()),
                    None,
                )
                .unwrap()
            };
            let hook = make(WINDOW_EX_STYLE(0), WS_OVERLAPPED, None);
            PROBE_HOOK.with(|c| c.set(RegisterWindowMessageW(w!("SHELLHOOK"))));
            assert!(RegisterShellHookWindow(hook).as_bool());
            let mut steps: Vec<Step> = Vec::new();
            let mut step = |name: &'static str, window: isize| {
                pump(200);
                let seen = PROBED.with(|probed| std::mem::take(&mut *probed.borrow_mut()));
                steps.push((name, window, seen));
            };
            let plain = make(WINDOW_EX_STYLE(0), WS_OVERLAPPED, None);
            step("created hidden", plain.0 as isize);
            let _ = ShowWindow(plain, SW_SHOWNA);
            step("shown (SW_SHOWNA)", plain.0 as isize);
            let visible = make(WINDOW_EX_STYLE(0), WS_OVERLAPPED | WS_VISIBLE, None);
            step("created visible", visible.0 as isize);
            let tool = make(WS_EX_TOOLWINDOW, WS_OVERLAPPED | WS_VISIBLE, None);
            step("tool window created visible", tool.0 as isize);
            let owned = make(WINDOW_EX_STYLE(0), WS_POPUP | WS_VISIBLE, Some(plain));
            step("owned created visible", owned.0 as isize);
            let _ = DeregisterShellHookWindow(hook);
            for window in [owned, tool, visible, plain, hook] {
                let _ = DestroyWindow(window);
            }
            steps
        })
        .join()
        .unwrap();
        for (name, window, seen) in &result {
            let created = seen
                .iter()
                .any(|(code, lparam)| *code == HSHELL_WINDOWCREATED && lparam == window);
            println!("{name:<30} HSHELL_WINDOWCREATED reported: {created}   (all: {seen:?})");
        }
    }
}
