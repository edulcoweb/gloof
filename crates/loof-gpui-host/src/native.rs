//! Win32 settings of a shell surface on the HWND that GPUI owns: above the windows, never activated
//! by a click, absent from Alt-Tab (`WS_EX_TOOLWINDOW`, set by `WindowKind::PopUp`), without a
//! native frame: Windows 11 rounds, borders and shadows popups with its own radius, which would
//! draw a second panel behind the surface's shape. Only GPUI draws the surface.

use crate::args::Edge;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, INFINITE, OpenMutexW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_CAPTION,
    WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
};

pub fn make_shell_surface(window: &gpui::Window) {
    let Ok(RawWindowHandle::Win32(handle)) =
        HasWindowHandle::window_handle(window).map(|handle| handle.as_raw())
    else {
        eprintln!("[loof-gpui-host] surface HWND not found");
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    set_dwm(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    set_dwm(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    set_dwm(hwnd, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED);
    // SAFETY: live HWND, owned by this thread (GPUI window being created).
    unsafe {
        // GPUI creates a `PopUp` with a null style, which Windows completes into a window with a
        // title bar (`WS_CAPTION`): it then never goes below `SM_CYMIN` (39 px at 96 dpi) and no
        // Status bar could be lower. A surface is a real popup.
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            (style & !((WS_CAPTION.0 | WS_THICKFRAME.0) as isize)) | WS_POPUP.0 as isize,
        );
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            style | (WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0) as isize,
        );
        if let Err(error) = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        ) {
            eprintln!("[loof-gpui-host] surface not placed in the foreground: {error}");
        }
    }
    // The first window of the thread owns its Default IME window, and may be refused the band.
    if !is_topmost(hwnd.0 as isize) {
        enter_topmost(hwnd.0 as isize);
    }
}

/// Ordinary window without native decoration (Scratchpad): no Windows rounded corners, border or
/// shadow, only the drawn surface counts. It keeps its resize edges.
pub fn make_plain_window(window: &gpui::Window) {
    let Some(key) = hwnd_of(window) else {
        return;
    };
    let hwnd = HWND(key as *mut _);
    set_dwm(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    set_dwm(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    set_dwm(hwnd, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED);
}

/// Gives the `key` window the foreground: a window opened at the request of another process
/// (Settings) is otherwise shown inactive. Allowed when that process granted it
/// (`AllowSetForegroundWindow`); refused otherwise, and the window stays as it is.
pub fn bring_to_front(key: isize) {
    use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    // SAFETY: live HWND of this thread; no pointer.
    if !unsafe { SetForegroundWindow(HWND(key as *mut _)) }.as_bool() {
        eprintln!("[loof-gpui-host] the foreground was refused to the window");
    }
}

/// Keeps the `key` window above the others, or returns it to the ordinary order.
pub fn set_topmost(key: isize, topmost: bool) {
    use windows::Win32::UI::WindowsAndMessaging::HWND_NOTOPMOST;
    let after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: live HWND of this thread; no move, no resize, no activation.
    if let Err(error) = unsafe {
        SetWindowPos(
            HWND(key as *mut _),
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    } {
        eprintln!("[loof-gpui-host] pinning the window: {error}");
    }
}

thread_local! {
    static SIZING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const SIZE_MOVE_SUBCLASS_ID: usize = 0x5c_7a;

/// Tracks the modal move and resize loop of the `key` window.
pub fn watch_size_move(key: isize) {
    // SAFETY: live HWND of this thread; static procedure, with no attached data.
    let installed = unsafe {
        windows::Win32::UI::Shell::SetWindowSubclass(
            HWND(key as *mut _),
            Some(size_move_proc),
            SIZE_MOVE_SUBCLASS_ID,
            0,
        )
    };
    if !installed.as_bool() {
        eprintln!("[loof-gpui-host] resize not tracked");
    }
}

/// Is a user move or resize in progress?
pub fn is_sizing() -> bool {
    SIZING.get()
}

unsafe extern "system" fn size_move_proc(
    hwnd: HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE};
    match message {
        WM_ENTERSIZEMOVE => SIZING.set(true),
        WM_EXITSIZEMOVE => SIZING.set(false),
        _ => {}
    }
    // SAFETY: standard relay of the subclass.
    unsafe { windows::Win32::UI::Shell::DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn set_dwm<T>(hwnd: HWND, attribute: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, value: T) {
    // SAFETY: local value read by DWM during the call only.
    if let Err(error) = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            &value as *const T as *const core::ffi::c_void,
            std::mem::size_of::<T>() as u32,
        )
    } {
        eprintln!(
            "[loof-gpui-host] DWM attribute {} rejected: {error}",
            attribute.0
        );
    }
}

/// Cloaks or uncloaks a window of this process (`DWMWA_CLOAK`). A cloaked window keeps its
/// visibility, its place and its rendering: DWM only leaves it out of the composition. A Bar or a
/// Dock opens cloaked and shows once its content is painted, without touching `ShowWindow`, which
/// `presence` and the appbars own.
pub fn cloak(hwnd: isize, cloaked: bool) {
    set_dwm(
        HWND(hwnd as *mut _),
        windows::Win32::Graphics::Dwm::DWMWA_CLOAK,
        windows::core::BOOL::from(cloaked),
    );
}

/// Exit code `loof-rescue` gives the processes it terminates: rescue restores the taskbar itself.
const RESCUE_EXIT_CODE: u32 = 0x4c4f_4f46;
/// Lets a restart or an update handoff take the instance mutex before the host concludes that no
/// core will follow the one that just died.
const SUCCESSOR_GRACE: std::time::Duration = std::time::Duration::from_millis(1500);

/// Ends the host as soon as the parent core disappears (stop, crash or kill): without it, no
/// surface has a reason to exist and the reconnection would only spin idle.
///
/// A core that dies abruptly (killed, crashed) runs no restoration of its own: the taskbar would stay
/// hidden until gloof starts again. The host then starts `loof-rescue --restore-only`,
/// unless the core stopped normally (exit code 0), rescue terminated it, or another core of the
/// same profile holds the instance mutex (restart, update or uninstall handoff).
///
/// A core that **crashed** ([`loof_profile::crashes::is_crash`]) is also written down and
/// started again, unless it crashed [`loof_profile::crashes::LIMIT`] times in ten minutes: the
/// host is the only witness left. The taskbar is given back first, and rescue waited for, so that
/// it never shows the taskbar again after the new core hid it.
pub fn exit_with_core(core_pid: u32) {
    std::thread::Builder::new()
        .name("loof-core-watch".into())
        .spawn(move || {
            // SAFETY: the handle, owned by this thread, serves the wait and the exit code only.
            unsafe {
                match OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    core_pid,
                ) {
                    Ok(process) => {
                        WaitForSingleObject(process, INFINITE);
                        let mut code = 0u32;
                        let exit_code = GetExitCodeProcess(process, &mut code).ok().map(|_| code);
                        let _ = CloseHandle(process);
                        eprintln!(
                            "[loof-gpui-host] core {core_pid} exited ({exit_code:?}): stopping the host"
                        );
                        remove_appbars();
                        let crash = exit_code.filter(|code| loof_profile::crashes::is_crash(*code));
                        let rescue = needs_taskbar_rescue(exit_code);
                        if rescue || crash.is_some() {
                            std::thread::sleep(SUCCESSOR_GRACE);
                            if !core_instance_held() {
                                if rescue {
                                    start_restore_only_rescue(crash.is_some());
                                }
                                if let Some(code) = crash {
                                    after_crash(code);
                                }
                            }
                        }
                    }
                    Err(error) => {
                        eprintln!("[loof-gpui-host] core {core_pid} not found ({error}): stopping")
                    }
                }
            }
            std::process::exit(0);
        })
        .expect("core watch thread");
}

/// Only an abrupt end of a core that owned the taskbar leaves it to restore.
fn needs_taskbar_rescue(exit_code: Option<u32>) -> bool {
    let owns_taskbar =
        loof_profile::Profile::current().is_ok_and(|profile| profile.owns_system_effects());
    owns_taskbar && !matches!(exit_code, Some(0) | Some(RESCUE_EXIT_CODE))
}

/// Whether a core of this session profile holds the instance mutex right now.
fn core_instance_held() -> bool {
    let Ok(profile) = loof_profile::Profile::current() else {
        return false;
    };
    let name: Vec<u16> = profile
        .object_name(loof_profile::CORE_INSTANCE_OBJECT)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: NUL-terminated wide name alive for the call; the handle is closed right away.
    match unsafe {
        OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE,
            false,
            windows::core::PCWSTR(name.as_ptr()),
        )
    } {
        Ok(mutex) => {
            // SAFETY: handle just opened by this thread.
            let _ = unsafe { CloseHandle(mutex) };
            true
        }
        Err(_) => false,
    }
}

/// How long the host waits for rescue before it starts a new core.
const RESCUE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Writes the crash down and starts the core again, unless it crashed too often.
fn after_crash(code: u32) {
    let Some(dir) = loof_profile::logs::dir() else {
        // No log folder, no history: without the count, a new start could loop.
        eprintln!("[loof-gpui-host] core crashed ({code:#010X}); no log folder, not started again");
        return;
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    match loof_profile::crashes::note(&dir, now_ms, code) {
        Ok(pending) if pending.gave_up => eprintln!(
            "[loof-gpui-host] core crashed ({code:#010X}), {} times in ten minutes: not started again",
            pending.in_window
        ),
        Ok(_) => start_core_again(code),
        Err(error) => eprintln!(
            "[loof-gpui-host] core crashed ({code:#010X}); not written down ({error}), not started again"
        ),
    }
}

/// Starts the sibling `gloof-core.exe`, which starts its own host; this one is about to leave.
fn start_core_again(code: u32) {
    let Some(core) = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|directory| directory.join(loof_profile::install::CORE_EXE))
    }) else {
        return;
    };
    match std::process::Command::new(&core)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(_) => eprintln!("[loof-gpui-host] core crashed ({code:#010X}): started again"),
        Err(error) => eprintln!("[loof-gpui-host] {} not started: {error}", core.display()),
    }
}

/// Starts the sibling `gloof-rescue.exe` in post-mortem mode; it outlives this host. `wait`: a new
/// core follows, which must find the taskbar already given back.
fn start_restore_only_rescue(wait: bool) {
    let Some(rescue) = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|directory| directory.join(loof_profile::install::RESCUE_EXE))
    }) else {
        return;
    };
    match std::process::Command::new(&rescue)
        .arg("--restore-only")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            eprintln!("[loof-gpui-host] core killed abruptly: loof-rescue --restore-only started");
            if wait {
                let deadline = std::time::Instant::now() + RESCUE_WAIT;
                while std::time::Instant::now() < deadline {
                    if !matches!(child.try_wait(), Ok(None)) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
        Err(error) => eprintln!("[loof-gpui-host] {} not started: {error}", rescue.display()),
    }
}

#[cfg(test)]
mod core_exit_tests {
    use super::*;

    #[test]
    fn normal_and_rescue_exits_need_no_rescue() {
        assert!(!needs_taskbar_rescue(Some(0)));
        assert!(!needs_taskbar_rescue(Some(RESCUE_EXIT_CODE)));
    }

    #[test]
    fn abrupt_exits_need_rescue_in_a_session_owning_the_taskbar() {
        let owns =
            loof_profile::Profile::current().is_ok_and(|profile| profile.owns_system_effects());
        assert_eq!(needs_taskbar_rescue(Some(1)), owns);
        assert_eq!(needs_taskbar_rescue(Some(101)), owns);
        assert_eq!(needs_taskbar_rescue(None), owns);
    }
}

/// Seat of a surface on its monitor: anchor edge, logical thickness measured away from that edge,
/// and the logical insets that bound a lateral surface along its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    pub edge: Edge,
    pub thickness: f32,
    pub insets: (f32, f32),
}

impl Seat {
    /// Physical rectangle (x, y, width, height) on `monitor` at `scale`: the whole width along
    /// the top or bottom edge, or the height left between the insets along a side.
    pub fn rect(&self, monitor: loof_monitor::MonitorBounds, scale: f32) -> (i32, i32, i32, i32) {
        let physical = |logical: f32| (logical * scale).round() as i32;
        let thickness = physical(self.thickness);
        match self.edge {
            Edge::Top => (monitor.x, monitor.y, monitor.width, thickness),
            Edge::Bottom => (
                monitor.x,
                monitor.y + monitor.height - thickness,
                monitor.width,
                thickness,
            ),
            Edge::Left | Edge::Right => {
                let (start, end) = (physical(self.insets.0), physical(self.insets.1));
                let x = if self.edge == Edge::Left {
                    monitor.x
                } else {
                    monitor.x + monitor.width - thickness
                };
                (
                    x,
                    monitor.y + start,
                    thickness,
                    (monitor.height - start - end).max(1),
                )
            }
        }
    }
}

#[cfg(test)]
mod under_tests {
    use super::{UnderSeat, above_seat, stray_topmost_owned, under_seat};

    /// A Dock goes right above the Bar of its edge, under whatever already stands above that
    /// Bar (a popup, the editor's column), and is left alone when it is above it already.
    #[test]
    fn a_dock_goes_right_above_the_bar_of_its_edge() {
        const DOCK: isize = 10;
        // The windows above the Bar, nearest first.
        assert_eq!(above_seat(DOCK, [30, DOCK, 40]), None);
        assert_eq!(above_seat(DOCK, [30, 40]), Some(Some(30)));
        assert_eq!(above_seat(DOCK, std::iter::empty()), Some(None));
    }

    /// A Dock under the windows sits right above the desktop window, among the other surfaces
    /// under the windows stacked there, and follows the desktop to the top of the ordinary band when
    /// `Show desktop` raises it; without a desktop window, at the bottom.
    #[test]
    fn a_dock_under_the_windows_sits_right_above_the_desktop() {
        const DOCK: isize = 10;
        // (window, ours, topmost), nearest the desktop first.
        let app = (20, false, false);
        let other_dock = (11, true, false);
        let taskbar = (30, false, true);
        // Already right above it, alone or among ours: nothing to do.
        assert_eq!(under_seat(DOCK, true, [(DOCK, true, false), app]), None);
        assert_eq!(
            under_seat(DOCK, true, [other_dock, (DOCK, true, false), app]),
            None
        );
        // An application in between: right behind the window directly above the desktop.
        assert_eq!(
            under_seat(DOCK, true, [app, (DOCK, true, false)]),
            Some(UnderSeat::Behind(20))
        );
        assert_eq!(
            under_seat(DOCK, true, [other_dock, app]),
            Some(UnderSeat::Behind(11))
        );
        // The desktop raised to the top of the ordinary band (`Show desktop`): only topmost windows
        // above it, or none.
        assert_eq!(
            under_seat(DOCK, true, [taskbar]),
            Some(UnderSeat::TopOfOrdinary)
        );
        assert_eq!(
            under_seat(DOCK, true, std::iter::empty()),
            Some(UnderSeat::TopOfOrdinary)
        );
        // No Explorer: the bottom of the order.
        assert_eq!(under_seat(DOCK, false, [app]), Some(UnderSeat::Bottom));
    }

    /// The Dock back from a UAC prompt: it and its Default IME window are out of the band, the
    /// `MSCTFIME UI` the IME window owns is still in it, and Windows refuses the Dock the band.
    #[test]
    fn a_topmost_window_owned_through_an_ordinary_one_is_released() {
        const DOCK: isize = 10;
        let ime = (20, DOCK, false);
        let ime_ui = (30, 20, true);
        let unrelated = (40, 0, true);
        let popup_of_other = (50, 40, true);
        assert_eq!(
            stray_topmost_owned(
                DOCK,
                &[(DOCK, 0, false), ime, ime_ui, unrelated, popup_of_other]
            ),
            vec![30]
        );
        // Everything in the band: nothing to release.
        assert_eq!(
            stray_topmost_owned(DOCK, &[(DOCK, 0, true), (20, DOCK, true), (30, 20, true)]),
            Vec::<isize>::new()
        );
        // A chain of strays goes owners first.
        assert_eq!(
            stray_topmost_owned(DOCK, &[(DOCK, 0, false), (31, 20, true), (20, DOCK, true)]),
            vec![20, 31]
        );
    }
}

#[cfg(test)]
mod topmost_tests {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SW_SHOWNOACTIVATE, ShowWindow, WINDOW_EX_STYLE,
        WS_DISABLED, WS_EX_TOOLWINDOW,
    };
    use windows::core::w;

    use super::*;

    fn popup(ex_style: WINDOW_EX_STYLE, owner: Option<HWND>) -> HWND {
        // SAFETY: a window of a system class, off every screen, destroyed by the test.
        unsafe {
            CreateWindowExW(
                ex_style | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                None,
                WS_POPUP | WS_DISABLED,
                -20_000,
                -20_000,
                200,
                50,
                owner,
                None,
                None,
                None,
            )
        }
        .expect("a popup")
    }

    /// The first surface of the thread, then one that owns a topmost window through an ordinary one,
    /// as the Dock owns `MSCTFIME UI`: Windows refuses both at first, both end up in the band, and
    /// come back to it after a yield.
    #[test]
    #[ignore = "opens windows, off every screen"]
    fn a_surface_refused_by_a_window_it_owns_enters_the_band() {
        let first = popup(WINDOW_EX_STYLE(0), None);
        let second = popup(WINDOW_EX_STYLE(0), None);
        let between = popup(WINDOW_EX_STYLE(0), Some(second));
        popup(WS_EX_TOPMOST, Some(between));
        for surface in [first, second] {
            let key = surface.0 as isize;
            // SAFETY: windows of this test, shown without activation, off every screen.
            unsafe {
                let _ = ShowWindow(surface, SW_SHOWNOACTIVATE);
            }
            enter_topmost(key);
            assert!(is_topmost(key));
            crate::fullscreen::yield_to_fullscreen(key, true);
            assert!(!is_topmost(key));
            enter_topmost(key);
            assert!(is_topmost(key));
        }
        // SAFETY: the owned windows go with their owner.
        unsafe {
            let _ = DestroyWindow(second);
            let _ = DestroyWindow(first);
        }
    }
}

#[cfg(test)]
mod seat_tests {
    use super::*;

    const MONITOR: loof_monitor::MonitorBounds = loof_monitor::MonitorBounds {
        x: 1_920,
        y: 0,
        width: 2_560,
        height: 1_440,
    };

    fn seat(edge: Edge, insets: (f32, f32)) -> Seat {
        Seat {
            edge,
            thickness: 100.,
            insets,
        }
    }

    #[test]
    fn a_top_or_bottom_surface_spans_the_whole_width_whatever_the_insets() {
        assert_eq!(
            seat(Edge::Top, (40., 60.)).rect(MONITOR, 1.),
            (1_920, 0, 2_560, 100)
        );
        assert_eq!(
            seat(Edge::Bottom, (40., 60.)).rect(MONITOR, 1.5),
            (1_920, 1_290, 2_560, 150)
        );
    }

    #[test]
    fn a_lateral_surface_stops_at_the_bands_reserved_above_and_below() {
        assert_eq!(
            seat(Edge::Left, (40., 60.)).rect(MONITOR, 1.),
            (1_920, 40, 100, 1_340)
        );
        // Physical pixels at the monitor scale, against the right edge.
        assert_eq!(
            seat(Edge::Right, (40., 0.)).rect(MONITOR, 1.5),
            (4_330, 60, 150, 1_380)
        );
    }
}

/// Places the surface against its edge of `monitor` ([`Seat::rect`]), its logical dimensions
/// converted at the scale of that screen. The first move makes the window change
/// scale (`WM_DPICHANGED`, which resizes it its own way); the second sets the
/// exact dimensions at the new scale.
///
/// Windows does not always tell a surface that the scale of its screen changed: seen on
/// 14 Dec, a screen set from 100 % to 150 % sent `WM_DISPLAYCHANGE` only, and the surfaces kept
/// 96 dpi. The scale is then taken from the screen and handed to GPUI as Windows would have
/// ([`follow_screen_scale`]).
pub fn place(hwnd: isize, monitor: loof_monitor::MonitorBounds, seat: Seat) {
    let key = hwnd;
    let hwnd = HWND(hwnd as *mut _);
    // The `WM_DPICHANGED` caused by this move is not a display change.
    PLACING.set(true);
    let _placing = scopeguard(|| PLACING.set(false));
    if let Some(dpi) = monitor_dpi(monitor) {
        follow_screen_scale(key, dpi, seat.rect(monitor, dpi as f32 / 96.));
    }
    for _ in 0..2 {
        let (x, y, width, height) = seat.rect(monitor, dpi_of(key).max(1) as f32 / 96.);
        // SAFETY: live HWND, owned by this thread; no activation or order change.
        if let Err(error) = unsafe {
            SetWindowPos(
                hwnd,
                None,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        } {
            eprintln!("[loof-gpui-host] surface placement: {error}");
            return;
        }
    }
}

/// The effective DPI of the screen at `monitor`.
fn monitor_dpi(monitor: loof_monitor::MonitorBounds) -> Option<u32> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let rect = RECT {
        left: monitor.x,
        top: monitor.y,
        right: monitor.x + monitor.width,
        bottom: monitor.y + monitor.height,
    };
    // SAFETY: Win32 state reads on local values.
    unsafe {
        let handle = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
        if handle.is_invalid() {
            return None;
        }
        let (mut dpi, mut unused) = (0, 0);
        GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused).ok()?;
        (dpi > 0).then_some(dpi)
    }
}

/// Hands GPUI the scale of the screen when the surface stands at another: the
/// `WM_DPICHANGED` Windows did not send, with the rectangle at the new scale, which GPUI reads to
/// set its scale factor and resize. Remembered as the surface's scale ([`dpi_of`]).
fn follow_screen_scale(key: isize, dpi: u32, (x, y, width, height): (i32, i32, i32, i32)) {
    use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_DPICHANGED};
    let now = dpi_of(key);
    if now == dpi || now == 0 {
        return;
    }
    let rect = RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    loof_shell_native::glass_log::line(&format!(
        "surface {key:#x}: screen at {dpi} dpi, surface at {now}: scale handed to GPUI"
    ));
    // SAFETY: a window of this thread; `rect` outlives the synchronous send.
    unsafe {
        SendMessageW(
            HWND(key as *mut _),
            WM_DPICHANGED,
            Some(WPARAM(scale_wparam(dpi))),
            Some(LPARAM(&rect as *const RECT as isize)),
        );
    }
    // After the send: the procedure forgets a handed scale at each `WM_DPICHANGED`, this one too.
    SCALE_DPI.with_borrow_mut(|scales| scales.insert(key, dpi));
}

/// `WM_DPICHANGED`'s `wParam`: the DPI on both axes.
fn scale_wparam(dpi: u32) -> usize {
    let dpi = dpi as usize & 0xffff;
    dpi | (dpi << 16)
}

/// The DPI the surface `hwnd` is drawn at: the one handed to GPUI when Windows did not follow its
/// screen ([`follow_screen_scale`]), otherwise the window's as Windows gives it now; 0 for a
/// window that is gone.
pub fn dpi_of(hwnd: isize) -> u32 {
    if let Some(dpi) = SCALE_DPI.with_borrow(|scales| scales.get(&hwnd).copied()) {
        return dpi;
    }
    // SAFETY: a documented read on a window handle value.
    unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(HWND(hwnd as *mut _)) }
}

thread_local! {
    /// A surface is being placed by [`place`].
    static PLACING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The DPI handed to GPUI for a surface Windows left at another, by window handle.
    static SCALE_DPI: std::cell::RefCell<std::collections::HashMap<isize, u32>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Runs `done` on scope exit, early return included.
fn scopeguard(done: impl FnOnce()) -> impl Drop {
    struct Guard<F: FnOnce()>(Option<F>);
    impl<F: FnOnce()> Drop for Guard<F> {
        fn drop(&mut self) {
            if let Some(done) = self.0.take() {
                done();
            }
        }
    }
    Guard(Some(done))
}

/// Physical rectangle (left, top, right, bottom) of the screen that holds the window.
pub fn monitor_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Win32 state reads on a local structure.
    let found = unsafe {
        let monitor = MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    let rect = info.rcMonitor;
    found.then_some((rect.left, rect.top, rect.right, rect.bottom))
}

/// Screen targeted by the `monitor` option of an Overlay, other than the button's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MonitorTarget {
    Cursor,
    Primary,
    Device(String),
}

/// Screen then work area of `target`, in GPUI logical coordinates (physical pixels divided
/// by the scale of that screen, like `WindowsDisplay::bounds`).
pub fn monitor_area(
    target: &MonitorTarget,
) -> Option<(gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    // SAFETY: Win32 state reads on local structures.
    unsafe {
        let monitor = match target {
            MonitorTarget::Cursor => {
                let mut cursor = POINT::default();
                GetCursorPos(&mut cursor).ok()?;
                MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
            }
            MonitorTarget::Primary => MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
            MonitorTarget::Device(device) => {
                let resolved = loof_monitor::resolve(device);
                let monitors = loof_monitor::list();
                let found = monitors
                    .iter()
                    .find(|monitor| monitor.device.eq_ignore_ascii_case(&resolved))
                    .or_else(|| monitors.iter().find(|monitor| monitor.primary))?;
                let bounds = found.bounds;
                MonitorFromPoint(
                    POINT {
                        x: bounds.x + bounds.width / 2,
                        y: bounds.y + bounds.height / 2,
                    },
                    MONITOR_DEFAULTTOPRIMARY,
                )
            }
        };
        area_of(monitor)
    }
}

/// Screen then work area of the screen that holds most of the window `hwnd`, read now from Win32, in
/// GPUI logical coordinates like [`monitor_area`]. GPUI's own `window.display()` is the screen it
/// cached when the window was made and updates only when the window's centre leaves it, compared in
/// logical coordinates: with screens of different scales stacked, it can stay on the screen above.
pub fn window_monitor_area(
    hwnd: isize,
) -> Option<(gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>)> {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    // SAFETY: Win32 state read.
    let monitor = unsafe { MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST) };
    area_of(monitor)
}

/// Screen then work area of `monitor`, in GPUI logical coordinates (physical pixels divided by the
/// scale of that screen).
fn area_of(
    monitor: windows::Win32::Graphics::Gdi::HMONITOR,
) -> Option<(gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>)> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    // SAFETY: Win32 state reads on local structures.
    unsafe {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dpi, mut unused) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
        let scale = dpi.max(1) as f32 / 96.;
        let logical = |rect: windows::Win32::Foundation::RECT| {
            gpui::Bounds::new(
                gpui::point(
                    gpui::px(rect.left as f32 / scale),
                    gpui::px(rect.top as f32 / scale),
                ),
                gpui::size(
                    gpui::px((rect.right - rect.left) as f32 / scale),
                    gpui::px((rect.bottom - rect.top) as f32 / scale),
                ),
            )
        };
        Some((logical(info.rcMonitor), logical(info.rcWork)))
    }
}

/// The screen that holds the logical point `at` (or the nearest one), in GPUI logical coordinates
/// like [`monitor_area`].
pub fn monitor_at(at: gpui::Point<gpui::Pixels>) -> Option<gpui::Bounds<gpui::Pixels>> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let scale = scale_at(at);
    let point = POINT {
        x: (f32::from(at.x) * scale).round() as i32,
        y: (f32::from(at.y) * scale).round() as i32,
    };
    // SAFETY: Win32 state read on a local value.
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    area_of(monitor).map(|(screen, _)| screen)
}

/// Scale of the screen that holds the logical point `at` (GPUI convention: physical pixels divided
/// by the scale of their screen); that of the primary outside any screen.
pub fn scale_at(at: gpui::Point<gpui::Pixels>) -> f32 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let dpi_at = |x: i32, y: i32| {
        let (mut dpi, mut unused) = (96, 96);
        // SAFETY: Win32 state reads on local values.
        unsafe {
            let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTOPRIMARY);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
        }
        dpi.max(1) as f32 / 96.
    };
    let (x, y) = (f32::from(at.x), f32::from(at.y));
    loof_monitor::list()
        .into_iter()
        .map(|monitor| monitor.bounds)
        .find_map(|bounds| {
            let scale = dpi_at(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
            let (left, top) = (bounds.x as f32 / scale, bounds.y as f32 / scale);
            let (width, height) = (bounds.width as f32 / scale, bounds.height as f32 / scale);
            (x >= left && x < left + width && y >= top && y < top + height).then_some(scale)
        })
        .unwrap_or_else(|| dpi_at(0, 0))
}

/// Places the `key` window on `bounds` (GPUI logical coordinates), in the foreground, without
/// activating it, and shows it if `show`. The second pass catches up with the resize of
/// `WM_DPICHANGED` when it changes screen.
pub fn place_window_at(key: isize, bounds: gpui::Bounds<gpui::Pixels>, show: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{SET_WINDOW_POS_FLAGS, SWP_SHOWWINDOW};
    let visibility = if show {
        SWP_SHOWWINDOW
    } else {
        SET_WINDOW_POS_FLAGS(0)
    };
    let scale = scale_at(bounds.origin);
    let rect = |value: gpui::Pixels| (f32::from(value) * scale).round() as i32;
    for _ in 0..2 {
        // SAFETY: live HWND of this thread; no activation or focus change.
        if let Err(error) = unsafe {
            SetWindowPos(
                HWND(key as *mut _),
                Some(HWND_TOPMOST),
                rect(bounds.origin.x),
                rect(bounds.origin.y),
                rect(bounds.size.width).max(1),
                rect(bounds.size.height).max(1),
                SWP_NOACTIVATE | visibility,
            )
        } {
            eprintln!("[loof-gpui-host] popup placement: {error}");
            return;
        }
    }
}

/// Does the `key` window still exist?
/// The client area of the window, in physical pixels, and its scale.
pub fn client_metrics(key: isize) -> Option<(i32, i32, f32)> {
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let hwnd = HWND(key as _);
    let mut rect = windows::Win32::Foundation::RECT::default();
    // SAFETY: plain queries; a stale handle fails without effect.
    unsafe { GetClientRect(hwnd, &mut rect) }.ok()?;
    let dpi = dpi_of(key).max(96);
    Some((
        rect.right - rect.left,
        rect.bottom - rect.top,
        dpi as f32 / 96.,
    ))
}

/// Where the client area of the `key` window starts on the virtual desktop, in physical pixels.
pub fn client_origin(key: isize) -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    let mut origin = POINT::default();
    // SAFETY: plain query on a local point; a stale handle fails without effect.
    unsafe { ClientToScreen(HWND(key as _), &mut origin) }
        .as_bool()
        .then_some((origin.x, origin.y))
}

/// Of the surfaces (the windows made click-through: Bars and Docks) that are shown, the one lowest in
/// the order of the windows: what a layer meant to lie beneath all of them goes just under.
pub fn lowest_surface() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetTopWindow, GetWindow};
    let surfaces: Vec<isize> = CLICK_THROUGH
        .with_borrow(|states| states.keys().copied().collect::<Vec<_>>())
        .into_iter()
        .filter(|key| is_visible(*key))
        .collect();
    let mut lowest = None;
    // SAFETY: walks the top-level windows by handle, read only; a window that goes meanwhile ends the
    // walk.
    unsafe {
        let mut at = GetTopWindow(None).ok();
        while let Some(hwnd) = at {
            if surfaces.contains(&(hwnd.0 as isize)) {
                lowest = Some(hwnd.0 as isize);
            }
            at = GetWindow(hwnd, GW_HWNDNEXT).ok();
        }
    }
    lowest
}

/// The surfaces that are shown and whose window touches the physical rectangle `bounds` (left, top,
/// right, bottom): the Bars and the Docks of one screen.
pub fn surfaces_on(bounds: (i32, i32, i32, i32)) -> Vec<isize> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let (left, top, right, bottom) = bounds;
    CLICK_THROUGH
        .with_borrow(|states| states.keys().copied().collect::<Vec<_>>())
        .into_iter()
        .filter(|key| is_visible(*key))
        .filter(|key| {
            let mut rect = RECT::default();
            // SAFETY: plain query on a local rectangle; a stale handle fails without effect.
            unsafe { GetWindowRect(HWND(*key as _), &mut rect) }.is_ok()
                && rect.left < right
                && rect.right > left
                && rect.top < bottom
                && rect.bottom > top
        })
        .collect()
}

const FULL_CLIENT_SUBCLASS_ID: usize = 0x5c_7b;

/// The client area of the `key` window covers the whole window, as a surface's does: GPUI otherwise
/// reserves the border of a resizable window there (8 px at the sides and the foot, 1 px at the top),
/// which a window the size of its screen leaves uncovered (the veil of `Select on desktop`).
pub fn fill_client_area(key: isize) {
    let hwnd = HWND(key as *mut _);
    // SAFETY: live HWND of this thread; static procedure, with no attached data.
    let installed = unsafe {
        windows::Win32::UI::Shell::SetWindowSubclass(
            hwnd,
            Some(full_client_proc),
            FULL_CLIENT_SUBCLASS_ID,
            0,
        )
    };
    if !installed.as_bool() {
        eprintln!("[loof-gpui-host] client area not extended to the window");
        return;
    }
    // SAFETY: same window: the frame is computed again under the procedure, nothing else moves.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
    };
}

unsafe extern "system" fn full_client_proc(
    hwnd: HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{WM_NCCALCSIZE, WM_NCDESTROY};
    if message == WM_NCCALCSIZE && wparam.0 != 0 {
        return windows::Win32::Foundation::LRESULT(0);
    }
    if message == WM_NCDESTROY {
        // SAFETY: the subclass of this window, installed above, removed before it goes.
        let _ = unsafe {
            windows::Win32::UI::Shell::RemoveWindowSubclass(
                hwnd,
                Some(full_client_proc),
                FULL_CLIENT_SUBCLASS_ID,
            )
        };
    }
    // SAFETY: standard relay of the subclass.
    unsafe { windows::Win32::UI::Shell::DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Shows (with `show`) the `key` window, without activating it, at the top of the ordinary band of
/// the windows: under every topmost window (the Bars, the Docks, their popups, the editor's column),
/// over every application. A topmost window leaves the band first (`HWND_NOTOPMOST`, which does
/// nothing to a window already out of it), then goes to the top of the ordinary one (`HWND_TOP`).
pub fn seat_on_top_of_the_ordinary(key: isize, show: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOP, SET_WINDOW_POS_FLAGS, SWP_SHOWWINDOW,
    };
    let hwnd = HWND(key as *mut _);
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    let shown = if show {
        SWP_SHOWWINDOW
    } else {
        SET_WINDOW_POS_FLAGS(0)
    };
    // SAFETY: a window of this process, on its own thread: order (and visibility) only.
    unsafe {
        if is_topmost(key) {
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        }
        if let Err(error) = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, flags | shown) {
            eprintln!("[loof-gpui-host] veil not seated: {error}");
        }
    }
}

/// Shows (with `show`) the `key` window, without activating it, just beneath `above`. Beneath an
/// ordinary window, a topmost one leaves the topmost band first.
pub fn seat_beneath(key: isize, above: isize, show: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, SET_WINDOW_POS_FLAGS, SWP_SHOWWINDOW,
    };
    let shown = if show {
        SWP_SHOWWINDOW
    } else {
        SET_WINDOW_POS_FLAGS(0)
    };
    if is_topmost(key) && !is_topmost(above) {
        // SAFETY: a window of this process, on its own thread: order only.
        let _ = unsafe {
            SetWindowPos(
                HWND(key as *mut _),
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }
    // SAFETY: both are window handles; a handle that is not a window is refused by the call.
    if let Err(error) = unsafe {
        SetWindowPos(
            HWND(key as *mut _),
            Some(HWND(above as *mut _)),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | shown,
        )
    } {
        eprintln!("[loof-gpui-host] veil not seated beneath the editor: {error}");
    }
}

/// Where `key` goes to stand above `below`, from the windows ranked above `below`, nearest first:
/// `None` when it is among them already, `Some(None)` at the top of the band when nothing is above
/// `below`, `Some(Some(window))` right behind the window that is directly above it.
pub(crate) fn above_seat(
    key: isize,
    above: impl IntoIterator<Item = isize>,
) -> Option<Option<isize>> {
    let mut nearest = None;
    for window in above {
        if window == key {
            return None;
        }
        nearest.get_or_insert(window);
    }
    Some(nearest)
}

/// Seats the topmost window `key` right above the topmost window `below` (a Dock above the Bar of
/// its edge), unless it is above it already. No activation, no move; the order of the other
/// windows is left alone. Returns whether the order changed.
pub fn seat_above(key: isize, below: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDPREV, GetWindow};
    let mut at = HWND(below as *mut _);
    let above = std::iter::from_fn(move || {
        // SAFETY: Z-order walk from a live HWND; the top ends it.
        at = unsafe { GetWindow(at, GW_HWNDPREV) }.ok()?;
        (!at.is_invalid()).then_some(at.0 as isize)
    })
    .take(1024);
    let Some(seat) = above_seat(key, above) else {
        return false;
    };
    let after = seat.map_or(HWND_TOPMOST, |window| HWND(window as *mut _));
    // SAFETY: a window of this process, on its own thread: order only.
    let placed = yielding(key, || unsafe {
        SetWindowPos(
            HWND(key as *mut _),
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    });
    if let Err(error) = &placed {
        eprintln!("[loof-gpui-host] dock not seated above the bar of its edge: {error}");
    }
    placed.is_ok()
}

/// Whether the window `key` is in the band of the topmost windows (a surface that yields to a full
/// screen leaves it).
pub fn is_topmost(key: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, WS_EX_TOPMOST};
    // SAFETY: Win32 state read on a window handle; a stale handle reads 0.
    let style = unsafe { GetWindowLongPtrW(HWND(key as _), GWL_EXSTYLE) };
    style & WS_EX_TOPMOST.0 as isize != 0
}

/// The windows to take out of the topmost band so that `key` can enter it again: among `windows`
/// (each with its owner and whether it is topmost), those owned, directly or not, by `key` that are
/// topmost while their owner is not. Windows refuses the topmost band to a window as long as one of
/// the windows it owns is in that state, and says nothing: `SetWindowPos(HWND_TOPMOST)` succeeds and
/// the window stays where it is. A Dock owns the thread's Default IME window once it took the focus
/// (a click), and that one owns the topmost `MSCTFIME UI`; a yield to `HWND_BOTTOM` (a UAC prompt)
/// takes the Dock and its IME window out of the band but leaves `MSCTFIME UI` in it, and the Dock
/// stayed under every window until the shell restarted. The first window of the thread owns the
/// Default IME window from its creation: its very first entry can be refused, and the refused call
/// itself puts the IME window in the band.
pub(crate) fn stray_topmost_owned(key: isize, windows: &[(isize, isize, bool)]) -> Vec<isize> {
    let owner_of = |window: isize| {
        windows
            .iter()
            .find(|(w, _, _)| *w == window)
            .map(|(_, owner, _)| *owner)
    };
    let owned_by_key = |window: isize| {
        let mut at = window;
        for _ in 0..16 {
            match owner_of(at) {
                Some(owner) if owner == key => return true,
                Some(owner) if owner != 0 => at = owner,
                _ => return false,
            }
        }
        false
    };
    let mut topmost: std::collections::HashMap<isize, bool> =
        windows.iter().map(|(w, _, top)| (*w, *top)).collect();
    let mut stray = Vec::new();
    // Owners first: a demoted window may leave one it owns in the same state.
    loop {
        let next = windows.iter().find(|(window, owner, _)| {
            topmost.get(window).copied().unwrap_or(false)
                && !topmost.get(owner).copied().unwrap_or(false)
                && owned_by_key(*window)
        });
        let Some((window, _, _)) = next else {
            return stray;
        };
        topmost.insert(*window, false);
        stray.push(*window);
    }
}

/// Puts the surface `key` in the topmost band, without moving or activating it. Windows can refuse
/// it in silence because of a window it owns ([`stray_topmost_owned`]): that one is taken out of the
/// band first, then follows its owner back into it.
pub fn enter_topmost(key: isize) {
    let place = || {
        // SAFETY: Z-order only of our window, without moving or activating it.
        let _ = yielding(key, || unsafe {
            SetWindowPos(
                HWND(key as *mut _),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        });
    };
    place();
    if is_topmost(key) {
        return;
    }
    let released = release_stray_topmost_owned(key);
    place();
    eprintln!(
        "[loof-gpui-host] surface {key:#x} refused the topmost band; {released} owned window(s) \
         taken out of it, {}",
        if is_topmost(key) {
            "back in the band"
        } else {
            "still out of it"
        }
    );
}

/// Takes out of the topmost band the windows of this thread that would keep `key` out of it
/// ([`stray_topmost_owned`]). Returns how many were moved.
fn release_stray_topmost_owned(key: isize) -> usize {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, GW_OWNER, GetWindow, HWND_NOTOPMOST,
    };
    use windows::core::BOOL;
    unsafe extern "system" fn collect(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the `Vec` lent below for the duration of the enumeration.
        let found = unsafe { &mut *(found.0 as *mut Vec<isize>) };
        found.push(window.0 as isize);
        BOOL(1)
    }
    let mut found: Vec<isize> = Vec::new();
    // SAFETY: enumeration of this thread's top-level windows into a local `Vec`.
    unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(collect),
            LPARAM(&raw mut found as isize),
        );
    }
    let windows: Vec<(isize, isize, bool)> = found
        .into_iter()
        .map(|window| {
            // SAFETY: owner read of a live HWND; none reads as null.
            let owner = unsafe { GetWindow(HWND(window as *mut _), GW_OWNER) }
                .map_or(0, |owner| owner.0 as isize);
            (window, owner, is_topmost(window))
        })
        .collect();
    let stray = stray_topmost_owned(key, &windows);
    for window in &stray {
        // Without `SWP_NOOWNERZORDER`: with it, Windows takes the window out of the band but refuses
        // the band to its owner again right after.
        // SAFETY: a window of this thread: order only.
        let _ = unsafe {
            SetWindowPos(
                HWND(*window as *mut _),
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }
    stray.len()
}

/// The top-level window that holds the desktop's icons: `Progman`, or the `WorkerW` Explorer moves
/// them into (an animated wallpaper, `Show desktop`). `Progman` alone when neither holds them;
/// `None` without Explorer.
fn desktop_window() -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW};
    use windows::core::w;
    // SAFETY: lookups of top-level windows and of their children by class, read-only.
    unsafe {
        let holds_icons = |window: HWND| {
            FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), None)
                .is_ok_and(|view| !view.is_invalid())
        };
        let progman = FindWindowW(w!("Progman"), None)
            .ok()
            .filter(|window| !window.is_invalid());
        if progman.is_some_and(holds_icons) {
            return progman;
        }
        let mut previous = None;
        while let Ok(worker) = FindWindowExW(None, previous, w!("WorkerW"), None) {
            if worker.is_invalid() {
                break;
            }
            if holds_icons(worker) {
                return Some(worker);
            }
            previous = Some(worker);
        }
        progman
    }
}

/// Where a surface that sits under the windows goes, from what lies above the desktop window:
/// `above` the windows ranked above the desktop, nearest first, each with whether it is one of our
/// own surfaces under the windows and whether it is topmost. `None` when the surface `key` is
/// already there: right above the desktop, or among our own surfaces stacked right above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnderSeat {
    /// Right behind this window, the one directly above the desktop: just above the desktop.
    Behind(isize),
    /// At the top of the ordinary band: the desktop is at its top (`Show desktop`).
    TopOfOrdinary,
    /// No desktop window: at the bottom of the order.
    Bottom,
}

pub(crate) fn under_seat(
    key: isize,
    desktop: bool,
    above: impl IntoIterator<Item = (isize, bool, bool)>,
) -> Option<UnderSeat> {
    if !desktop {
        return Some(UnderSeat::Bottom);
    }
    let mut nearest = None;
    for (window, ours, topmost) in above {
        if window == key {
            return None;
        }
        if nearest.is_none() {
            nearest = Some((window, topmost));
        }
        if !ours {
            break;
        }
    }
    Some(match nearest {
        Some((window, false)) => UnderSeat::Behind(window),
        _ => UnderSeat::TopOfOrdinary,
    })
}

/// Seats the surface `key` under the windows (a Dock windows can cover, decided on
/// 2026-11-20): out of the topmost band, right above the window that holds the desktop's icons,
/// wherever that one is (at the bottom of the order, or at the top while the desktop is shown), so
/// that any application window covers it and the desktop shows it. `ours` tells the other surfaces
/// under the windows, which stack with it there. No activation, no move.
pub fn seat_under_the_windows(key: isize, ours: impl Fn(isize) -> bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GetWindow, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOP,
    };
    let hwnd = HWND(key as *mut _);
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    let desktop = desktop_window();
    // The windows above the desktop, nearest first, as long as they are ours: a short walk.
    let above = desktop.map(|desktop| {
        let mut at = desktop;
        std::iter::from_fn(move || {
            // SAFETY: Z-order walk from a live HWND; the top ends it.
            at = unsafe { GetWindow(at, GW_HWNDPREV) }.ok()?;
            let window = at.0 as isize;
            Some((window, ours(window), is_topmost(window)))
        })
        .take(64)
    });
    let seat = match above {
        Some(above) => under_seat(key, true, above),
        None => under_seat(key, false, std::iter::empty()),
    };
    // SAFETY: a window of this process, on its own thread: order only.
    unsafe {
        if is_topmost(key) {
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        }
        let after = match seat {
            None => return,
            Some(UnderSeat::Behind(window)) => HWND(window as *mut _),
            Some(UnderSeat::TopOfOrdinary) => HWND_TOP,
            Some(UnderSeat::Bottom) => HWND_BOTTOM,
        };
        if let Err(error) = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, flags) {
            eprintln!("[loof-gpui-host] surface not seated under the windows: {error}");
        }
    }
}

pub fn is_window(key: isize) -> bool {
    // SAFETY: Win32 state read; a destroyed HWND returns false.
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(HWND(key as *mut _))) }
        .as_bool()
}

/// Shows the `key` window without activating it.
pub fn show_window(key: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindow};
    // SAFETY: live HWND of this thread.
    unsafe {
        let _ = ShowWindow(HWND(key as *mut _), SW_SHOWNOACTIVATE);
    }
}

/// Is the `key` window shown?
pub fn is_visible(key: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    // SAFETY: Win32 state read; an invalid HWND returns false.
    unsafe { IsWindowVisible(HWND(key as *mut _)) }.as_bool()
}

/// Hides the `key` window without destroying it.
pub fn hide_window(key: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
    // SAFETY: live HWND of this thread.
    unsafe {
        let _ = ShowWindow(HWND(key as *mut _), SW_HIDE);
    }
}

/// Hides the `key` popup and, if it still holds the foreground (Escape, action done), gives it back
/// to the window that had it before. A click elsewhere has already moved the foreground: nothing to
/// give back. A child gives the foreground back to its parent; if the parent closes too, it hands
/// it to the window that preceded the parent.
pub fn hide_popup(key: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindowVisible, SetForegroundWindow,
    };
    let hwnd = HWND(key as *mut _);
    // SAFETY: state reads and foreground call; a stale third-party HWND fails with no effect.
    unsafe {
        if GetForegroundWindow() == hwnd {
            // Forgotten before the foreground is given back: the deactivation that follows is not a
            // bounce. The record of a popup that does not hold the foreground stays: its child,
            // which may still hold it, reads there who preceded it.
            let activations = ACTIVATION.with_borrow_mut(|activations| {
                let own = activations.iter().position(|a| a.popup == key);
                let own = own.map(|index| activations.remove(index));
                (own, activations.clone())
            });
            let (own, others) = activations;
            let mut previous = own.map(|activation| activation.previous);
            // A parent already hidden does not take the foreground back: its predecessor does.
            for _ in 0..LEVELS_BACK {
                let Some(candidate) = previous else {
                    break;
                };
                if IsWindowVisible(HWND(candidate as *mut _)).as_bool() {
                    break;
                }
                previous = others
                    .iter()
                    .find(|a| a.popup == candidate)
                    .map(|a| a.previous);
            }
            if let Some(previous) = previous.map(|previous| HWND(previous as *mut _))
                && previous != hwnd
                && IsWindowVisible(previous).as_bool()
                && !IsIconic(previous).as_bool()
            {
                // While the popup holds the foreground, this process may give it away.
                let _ = SetForegroundWindow(previous);
            }
        }
    }
    hide_window(key);
}

/// Stacked popups that a returned foreground goes back through at most: a parent and its child.
const LEVELS_BACK: usize = 2;

/// Pointer in GPUI logical coordinates: physical pixels divided by the scale of its screen.
pub fn cursor_position() -> Option<gpui::Point<gpui::Pixels>> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut cursor = POINT::default();
    // SAFETY: Win32 state reads on local structures.
    unsafe {
        GetCursorPos(&mut cursor).ok()?;
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let (mut dpi, mut unused) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
        let scale = dpi.max(1) as f32 / 96.;
        Some(gpui::point(
            gpui::px(cursor.x as f32 / scale),
            gpui::px(cursor.y as f32 / scale),
        ))
    }
}

/// Physical insets (top, right, bottom, left) of the work area within the window's
/// screen: the room of the reserved bars (AppBars, taskbar).
pub fn work_insets(hwnd: isize) -> Option<[i32; 4]> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Win32 state reads on a local structure.
    let found = unsafe {
        let monitor = MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    let (screen, work) = (info.rcMonitor, info.rcWork);
    found.then_some([
        work.top - screen.top,
        screen.right - work.right,
        screen.bottom - work.bottom,
        work.left - screen.left,
    ])
}

/// Windows taskbar set on the `top`/bottom edge of `screen`: its rectangle and whether it
/// really occupies it (visible and not auto-hidden).
fn taskbar_on(
    screen: windows::Win32::Foundation::RECT,
    top: bool,
) -> Option<(windows::Win32::Foundation::RECT, bool)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::Shell::{ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowRect, IsWindowVisible};
    use windows::core::w;
    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: local structure, state query with no effect.
    let auto_hide = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) } as u32 & ABS_AUTOHIDE != 0;
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut previous = None;
        // SAFETY: enumeration of the top-level windows of a class, read-only.
        while let Ok(tray) = unsafe { FindWindowExW(None, previous, class, None) } {
            if tray.is_invalid() {
                break;
            }
            previous = Some(tray);
            let mut rect = RECT::default();
            // SAFETY: reading the rectangle of an existing window.
            if unsafe { GetWindowRect(tray, &mut rect) }.is_err() {
                continue;
            }
            let across = rect.left < screen.right && rect.right > screen.left;
            let thin = (rect.bottom - rect.top) * 2 < screen.bottom - screen.top;
            let on_edge = if top {
                (rect.top - screen.top).abs() <= 2
            } else {
                (rect.bottom - screen.bottom).abs() <= 2
            };
            if across && thin && on_edge {
                // SAFETY: reading the visibility of an existing window.
                let visible = unsafe { IsWindowVisible(tray) }.as_bool();
                return Some((rect, visible && !auto_hide));
            }
        }
    }
    None
}

/// Band proposed by the shell, put back against the screen edge when only a hidden or
/// auto-hidden taskbar kept it away: since a Windows 11 update, it keeps its
/// band in `ABM_QUERYPOS` even when hidden.
fn over_hidden_taskbar(
    band: windows::Win32::Foundation::RECT,
    screen: windows::Win32::Foundation::RECT,
    top: bool,
    taskbar: Option<(windows::Win32::Foundation::RECT, bool)>,
) -> windows::Win32::Foundation::RECT {
    let Some((tray, false)) = taskbar else {
        return band;
    };
    let mut band = band;
    if top && (band.top - tray.bottom).abs() <= 2 {
        band.top = screen.top;
    } else if !top && (band.bottom - tray.top).abs() <= 2 {
        band.bottom = screen.bottom;
    }
    band
}

pub fn hwnd_of(window: &gpui::Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
        _ => None,
    }
}

thread_local! {
    /// Subclassed popups: original GPUI procedure.
    static POPUP_PROCS: std::cell::RefCell<std::collections::HashMap<isize, isize>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// Last activation of each popup (one per level at most): an immediate deactivation in favour of
    /// the window that had the foreground is the activation bouncing back, not a click elsewhere.
    static ACTIVATION: std::cell::RefCell<Vec<Activation>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[derive(Clone)]
struct Activation {
    popup: isize,
    /// Window that had the foreground before the popup: it gives it back when closing.
    previous: isize,
    previous_pid: u32,
    at: std::time::Instant,
    retried: bool,
}

/// Delay during which a loss of activation in favor of the previous foreground is taken back.
const ACTIVATION_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

fn process_of(hwnd: HWND) -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut pid = 0;
    // SAFETY: Win32 state read; an invalid HWND returns 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// Deactivation of the `key` popup in favor of `other`: true if it must close it. A return of
/// the previous foreground right after opening is taken back once at the next tick.
fn deactivation_closes(key: isize, other: HWND) -> bool {
    let other_pid = process_of(other);
    ACTIVATION.with_borrow_mut(|activations| {
        let Some(activation) = activations.iter_mut().find(|a| a.popup == key) else {
            return true;
        };
        let elapsed = activation.at.elapsed();
        let bounce = !activation.retried
            && elapsed < ACTIVATION_GRACE
            && (other.is_invalid() || other_pid == activation.previous_pid);

        if bounce {
            activation.retried = true;
            REACTIVATE.with(|pending| pending.set(key));
        }
        !bounce
    })
}

thread_local! {
    static REACTIVATE: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// Takes back the activation of a popup given back to the previous foreground; called at the host's
/// tick.
pub fn poll_reactivation() {
    let key = REACTIVATE.with(|pending| pending.replace(0));
    if key != 0 && POPUP_PROCS.with_borrow(|procs| procs.contains_key(&key)) {
        let _ = activate_popup(key);
    }
}

/// Popup window: without a native frame, above the surfaces, activatable (it takes focus
/// in order to close when it loses it), subclassed for focus loss and Escape.
pub fn make_popup_surface(window: &gpui::Window) {
    use windows::Win32::UI::WindowsAndMessaging::GWLP_WNDPROC;
    let Some(key) = hwnd_of(window) else {
        return;
    };
    let hwnd = HWND(key as *mut _);
    set_dwm(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    set_dwm(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    set_dwm(hwnd, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED);
    // SAFETY: live HWND of the UI thread; the original procedure is called back for every message.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_TOPMOST.0 as isize);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let previous = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, popup_proc as *const () as isize);
        if previous != 0 {
            POPUP_PROCS.with_borrow_mut(|procs| procs.insert(key, previous));
        }
        // Recomputes the client area under the installed procedure (see `WM_NCCALCSIZE`).
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOACTIVATE
                | windows::Win32::UI::WindowsAndMessaging::SWP_FRAMECHANGED,
        );
    }
}

thread_local! {
    static OUTSIDE_CLICKS: std::cell::Cell<Option<windows::Win32::UI::WindowsAndMessaging::HHOOK>> =
        const { std::cell::Cell::new(None) };
}

/// A click outside the open popup closes it, even if it never had the foreground: Windows
/// often refuses it on opening (right-click menu on the Dock), and without activation no
/// deactivation would come. Low-level mouse hook of the UI thread, present only while a popup is
/// open (`wanted`): every mouse event of the whole system goes through the hooking thread, so a
/// hook kept for good woke the host at each move of the pointer, popup or not. The click
/// goes on its way.
pub fn follow_outside_clicks(wanted: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL,
    };
    let current = OUTSIDE_CLICKS.get();
    match (wanted, current) {
        (true, None) => {
            // SAFETY: static `extern "system"` procedure, removed by this same thread.
            match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(outside_click), None, 0) } {
                Ok(hook) => OUTSIDE_CLICKS.set(Some(hook)),
                Err(error) => {
                    eprintln!("[loof-gpui-host] clicks outside popups not followed ({error})")
                }
            }
        }
        (false, Some(hook)) => {
            OUTSIDE_CLICKS.set(None);
            // SAFETY: hook set by this thread and not removed yet.
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        }
        _ => {}
    }
}

extern "system" fn outside_click(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, MSLLHOOKSTRUCT, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_RBUTTONDOWN,
        WM_XBUTTONDOWN,
    };
    let pressed = matches!(
        wparam.0 as u32,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
    );
    if code >= 0 && pressed {
        // SAFETY: for WH_MOUSE_LL, `lparam` designates a valid MSLLHOOKSTRUCT during the call.
        let point = unsafe { (*(lparam.0 as *const MSLLHOOKSTRUCT)).pt };
        crate::popup::close_unless_inside(point.x, point.y);
    }
    // SAFETY: standard relay to the next hook.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Is the physical screen point (`x`, `y`) inside the `key` window?
pub fn contains_point(key: isize, x: i32, y: i32) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut rect = RECT::default();
    // SAFETY: Win32 state read; an invalid HWND fails.
    unsafe { GetWindowRect(HWND(key as *mut _), &mut rect) }.is_ok()
        && (rect.left..rect.right).contains(&x)
        && (rect.top..rect.bottom).contains(&y)
}

extern "system" fn popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN,
        WM_NCDESTROY, WNDPROC,
    };
    let key = hwnd.0 as isize;
    let Some(previous) = POPUP_PROCS.with_borrow(|procs| procs.get(&key).copied()) else {
        // SAFETY: documented fallback for an already uninstalled window.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    // Like the surfaces: the client area covers the whole window. GPUI otherwise reserves a
    // resize border there (8 px at the edges, 1 px at the top): the frame, drawn in the client
    // area, became smaller than the material set at the popup's bounds, cut square.
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_NCCALCSIZE && wparam.0 != 0 {
        return windows::Win32::Foundation::LRESULT(0);
    }
    match msg {
        // A click elsewhere activated another window: the popup fades away. Unless the activation
        // moves to the child this popup carries (it stays open underneath), or to the context menu
        // of the application whose Flyout icon was just right-clicked.
        WM_ACTIVATE
            if (wparam.0 & 0xffff) as u32 == WA_INACTIVE
                && !crate::popup::hands_over(key, lparam.0)
                && !crate::popup::menu_holds(key)
                && deactivation_closes(key, HWND(lparam.0 as *mut _)) =>
        {
            crate::popup::deactivated(key, lparam.0)
        }
        // Escape closes the child first; a view that edits a text keeps the key.
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => crate::popup::request_escape(key),
        // A click on a flyout icon lets the core give the foreground to its application; the
        // left click goes off at release, the press first arming the drag and drop.
        windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN
        | windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP
        | windows::Win32::UI::WindowsAndMessaging::WM_RBUTTONDOWN => allow_core_foreground(),
        WM_NCDESTROY => {
            // SAFETY: restores the original procedure before destruction.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, previous) };
            POPUP_PROCS.with_borrow_mut(|procs| procs.remove(&key));
        }
        _ => {}
    }
    // SAFETY: `previous` is the GPUI procedure recorded at installation.
    let previous: WNDPROC = unsafe { std::mem::transmute(previous) };
    unsafe { CallWindowProcW(previous, hwnd, msg, wparam, lparam) }
}

/// Gives the keyboard to the popup during the gesture that opens it, like the PopupHost of the
/// former web host: surfaces never activate their window, so a plain `SetForegroundWindow` may be
/// refused; the foreground queue is only attached for the duration of the call.
///
/// This is what brings the keyboard to the popup (arrows, Enter, Tab, Escape): a window
/// only receives keys in the foreground, with Win32 focus on its HWND; the GPUI focus of the view
/// (`popup::claim_focus`) only acts inside the window. Nothing else is taken: neither the input
/// queue permanently, nor the focus of a third-party window, and `hide_popup` gives the foreground
/// back to the window that had it. True if the popup holds the foreground at the end.
pub fn activate_popup(key: isize) -> bool {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
    };
    if key == 0 {
        return false;
    }
    let hwnd = HWND(key as *mut _);
    // SAFETY: foreground calls on the live HWND of this thread; bounded attachment.
    unsafe {
        let before = GetForegroundWindow();
        if before != hwnd {
            let previous_pid = process_of(before);
            ACTIVATION.with_borrow_mut(|activations| {
                let retried = activations
                    .iter()
                    .any(|a| a.popup == key && a.retried && a.at.elapsed() < ACTIVATION_GRACE);
                activations.retain(|a| a.popup != key);
                activations.push(Activation {
                    popup: key,
                    previous: before.0 as isize,
                    previous_pid,
                    at: std::time::Instant::now(),
                    retried,
                });
            });
        }
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            let _ = SetFocus(Some(hwnd));
            return true;
        }
        let foreground = GetForegroundWindow();
        let current = GetCurrentThreadId();
        let thread = GetWindowThreadProcessId(foreground, None);
        let attached = thread != 0
            && thread != current
            && windows::Win32::System::Threading::AttachThreadInput(current, thread, true)
                .as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if attached {
            let _ = windows::Win32::System::Threading::AttachThreadInput(current, thread, false);
        }
        GetForegroundWindow() == hwnd
    }
}

/// Parent core: the only process allowed to come to the foreground after a surface click, so
/// that a notification-area app opens its menu in front of the windows.
static CORE_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_core_pid(pid: u32) {
    CORE_PID.store(pid, std::sync::atomic::Ordering::Relaxed);
}

pub fn allow_core_foreground() {
    let pid = CORE_PID.load(std::sync::atomic::Ordering::Relaxed);
    if pid != 0 && pid != std::process::id() {
        // SAFETY: documented right granted to the sole PID supplied by the parent.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid) };
    }
}

/// Bars that reserve a screen band: window placement and logical reserved band.
#[derive(Clone, Copy)]
struct AppBar {
    seat: Seat,
    reserved: f32,
    /// The window shows elsewhere than its band, at this seat, while Settings previews another
    /// geometry: the band stays negotiated, the window is placed by `presence`.
    shown: Option<Seat>,
    /// Where the last negotiation glued the window to its band (x, y, width, height).
    glued: Option<(i32, i32, i32, i32)>,
    /// Declared at the start but not negotiated yet: the band waits for the shell's
    /// entrance, [`reserve_all`], so that every band changes the work area in one pass.
    pending: bool,
    /// The band last set with the shell (`ABM_SETPOS`), forgotten when the registration is.
    held: Option<Held>,
    /// Explorer's tray window the band was last registered with.
    tray: TrayMark,
    /// The periodic look at the work area of the band's screen.
    watch: WorkAreaWatch,
}

/// A band as a rectangle in physical pixels: left, top, right, bottom.
pub(crate) type Band = (i32, i32, i32, i32);

/// The band a surface holds: the rectangle it asked for and the one the shell granted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    asked: Band,
    granted: Band,
}

/// Whether a band must be set again with the shell: only when the rectangle wanted is not
/// the one already asked for. Asking again for the same band changes no work area, but makes the
/// shell notify every other appbar, which would negotiate again in turn.
pub(crate) fn needs_setpos(held: Option<Band>, wanted: Band) -> bool {
    held != Some(wanted)
}

/// Forgets what every band holds: after a display or scale change the shell may have trimmed or
/// dropped a band between two states that look the same from here, so each is asked again.
/// The watch of the work area starts afresh too ([`WorkAreaWatch::rearm`]).
fn forget_held_bands() {
    let now = std::time::Instant::now();
    APPBARS.with_borrow_mut(|bars| {
        for bar in bars.values_mut() {
            bar.held = None;
            bar.watch.rearm(now);
        }
    });
}

fn band_of(rect: windows::Win32::Foundation::RECT) -> Band {
    (rect.left, rect.top, rect.right, rect.bottom)
}

fn rect_of((left, top, right, bottom): Band) -> windows::Win32::Foundation::RECT {
    windows::Win32::Foundation::RECT {
        left,
        top,
        right,
        bottom,
    }
}

/// Where the host stands with the shell's bands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    /// The start: a band is declared, not negotiated.
    Gathering,
    /// The shell entered: each band is negotiated as soon as it is declared.
    Open,
    /// The shell is going: no band is negotiated any more.
    Closed,
}

thread_local! {
    static APPBARS: std::cell::RefCell<std::collections::HashMap<isize, AppBar>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    static HOLD: std::cell::Cell<Hold> = const { std::cell::Cell::new(Hold::Gathering) };
    /// Until when each message about a band is traced: the burst at the start, the one at
    /// the exit, and a few seconds past each, for a before/after measurement.
    static BAND_TRACE: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
    /// The deferred renegotiation of every band, once posted.
    static RENEGOTIATION: std::cell::RefCell<Renegotiation> =
        const { std::cell::RefCell::new(Renegotiation { posted: None }) };
    /// The notifications held back while the shell arrives.
    static QUIET: std::cell::RefCell<Quiet> =
        const { std::cell::RefCell::new(Quiet { until: None, noted: 0 }) };
}

/// How long the band messages are traced past a burst.
const BAND_TRACE_SPAN: std::time::Duration = std::time::Duration::from_secs(15);

fn trace_bands() {
    BAND_TRACE.set(Some(std::time::Instant::now() + BAND_TRACE_SPAN));
}

/// One startup mark per band message while the trace runs: what was sent, for which surface, and
/// the rectangle when there is one.
fn trace_band(what: &str, key: isize, band: Option<Band>) {
    if BAND_TRACE
        .get()
        .is_none_or(|until| std::time::Instant::now() >= until)
    {
        return;
    }
    let name = crate::frame_trace::window_title(HWND(key as *mut _));
    let rect = band.map_or(String::new(), |(left, top, right, bottom)| {
        format!(" ({left}, {top}, {right}, {bottom})")
    });
    crate::startup_phases::mark(&format!("band {what}: {name} {key:#x}{rect}"));
}

/// The shell's notifications to the appbars renegotiate every band once, after the message that
/// caused them, instead of each band at once and inside it: one notification per change of
/// every other appbar would otherwise renegotiate each band as many times.
#[derive(Debug, Default)]
struct Renegotiation {
    /// The window the renegotiation is posted to, until it runs.
    posted: Option<isize>,
}

impl Renegotiation {
    /// A notification reached `key`: whether to post the renegotiation to it.
    fn ask(&mut self, key: isize) -> bool {
        if self.posted.is_some() {
            return false;
        }
        self.posted = Some(key);
        true
    }

    /// The posted renegotiation runs: a later notification posts another one.
    fn run(&mut self) {
        self.posted = None;
    }

    /// The window `key` is gone, or the post failed: a message to it never comes.
    fn forget(&mut self, key: isize) {
        if self.posted == Some(key) {
            self.posted = None;
        }
    }
}

/// The quiet of the shell's arrival: from the reservation of the bands until the entrance of
/// the surfaces is over, Explorer's burst of notifications is only counted. Each renegotiation
/// asks Explorer (ABM_QUERYPOS) while it is busy, and the UI thread that waits for it cannot draw
/// the first frames of the entrance. The notifications noted lead to one renegotiation afterwards.
#[derive(Debug, Default)]
struct Quiet {
    /// When the quiet ends whatever happens: `None` outside the arrival.
    until: Option<std::time::Instant>,
    /// The notifications noted since the quiet began.
    noted: usize,
}

impl Quiet {
    /// The bands are being reserved: the quiet lasts at most `cap`, so that a stuck entrance
    /// cannot silence the shell's notifications for good.
    fn begin(&mut self, now: std::time::Instant, cap: std::time::Duration) {
        self.until = Some(now + cap);
        self.noted = 0;
    }

    /// A notification arrived: whether it is deferred to the end of the quiet. Past the cap the
    /// quiet is over and the notification goes its way, which also covers the ones noted before.
    fn note(&mut self, now: std::time::Instant) -> bool {
        match self.until {
            Some(until) if now < until => {
                self.noted += 1;
                true
            }
            Some(_) => {
                self.until = None;
                self.noted = 0;
                false
            }
            None => false,
        }
    }

    /// The entrance is over, or the cap: how many notifications were deferred when a
    /// renegotiation is due (once, whatever the number), `None` otherwise.
    fn end(&mut self) -> Option<usize> {
        self.until.take()?;
        let noted = std::mem::take(&mut self.noted);
        (noted > 0).then_some(noted)
    }
}

/// Explorer's tray window: its handle and its process. A restarted Explorer has a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tray {
    pub(crate) hwnd: isize,
    pub(crate) pid: u32,
}

/// How long after Explorer's tray changed a `TaskbarCreated` still registers the band again: the
/// one that told the change may be the core's own, sent before Explorer's own one.
const REBIRTH_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// What a band knows of the Explorer it is registered with. `TaskbarCreated` is broadcast by
/// Explorer when it restarts, and also by the core's systray spy (at its start, once more two
/// seconds later, and when its mailbox overflows). A broadcast says nothing of its sender, so the
/// band looks at what a restart changes: Explorer's tray window. The same tray as at the band's
/// registration means Explorer kept the band, and the broadcast is ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TrayMark {
    /// The tray found when the band was last registered, `None` when none was found.
    tray: Option<Tray>,
    /// Until when a broadcast registers the band again although the tray is the same.
    grace_until: Option<std::time::Instant>,
}

impl TrayMark {
    /// The band is registered while `current` is Explorer's tray. A grace under way goes on only
    /// for the same tray.
    pub(crate) fn registered(self, current: Option<Tray>) -> Self {
        Self {
            tray: current,
            grace_until: self.grace_until.filter(|_| self.tray == current),
        }
    }

    /// `TaskbarCreated` reached the band while `current` is Explorer's tray: whether the band
    /// registers again. Only a broadcast that finds the very tray the band was registered with,
    /// outside the grace after a change, is ignored; whatever cannot be told registers again.
    pub(crate) fn taskbar_created(
        &mut self,
        current: Option<Tray>,
        now: std::time::Instant,
    ) -> bool {
        match (self.tray, current) {
            (Some(known), Some(found)) if known == found => {
                self.grace_until.is_some_and(|until| now < until)
            }
            (Some(_), Some(found)) => {
                self.tray = Some(found);
                self.grace_until = Some(now + REBIRTH_GRACE);
                true
            }
            _ => true,
        }
    }

    /// The work area changed while `current` is Explorer's tray: whether the band registers again.
    /// A restarted Explorer computes the work area from its own list of bands, which is empty, and
    /// its `TaskbarCreated` is not known to reach the band (measured on 2 Dec. 2026: no
    /// broadcast received, the reservations lost twenty seconds after the restart). Only a tray
    /// that is there and is not the one of the registration registers again; without a tray
    /// Explorer is not back yet, and the next change looks again. The grace then lets Explorer's
    /// own broadcast, should it come, register once more.
    pub(crate) fn work_area_changed(
        &mut self,
        current: Option<Tray>,
        now: std::time::Instant,
    ) -> bool {
        match (self.tray, current) {
            (known, Some(found)) if known != Some(found) => {
                self.tray = Some(found);
                self.grace_until = Some(now + REBIRTH_GRACE);
                true
            }
            _ => false,
        }
    }
}

/// Whether the work area of a screen covers the band a surface holds on it: the shell lost
/// the band. `band` is the rectangle the shell granted, `work` and `screen` the work area and the
/// rectangle of the screen the band's window is on, all in physical pixels (left, top, right,
/// bottom; negative on a screen left of or above the primary one). Only the band's own edge is
/// compared: the work area must stop at the inner side of the band. A band that no longer lies on
/// this screen (a display change under way) or that is empty is never taken as lost.
pub(crate) fn work_area_lost(band: Band, edge: Edge, work: Band, screen: Band) -> bool {
    let (left, top, right, bottom) = (
        band.0.max(screen.0),
        band.1.max(screen.1),
        band.2.min(screen.2),
        band.3.min(screen.3),
    );
    if left >= right || top >= bottom {
        return false;
    }
    match edge {
        Edge::Top => work.1 < bottom,
        Edge::Bottom => work.3 > top,
        Edge::Left => work.0 < right,
        Edge::Right => work.2 > left,
    }
}

/// How often the work area of each band is looked at.
const WORK_AREA_PERIOD: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a band is not looked at after it registered: Explorer may apply a band some time after
/// `ABM_SETPOS` (the gap measured between two bands at the start), and a look meanwhile would
/// take a band on its way for a lost one and register it once more.
const WORK_AREA_SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

/// Registrations in a row that did not bring the band back, after which the watch gives up.
const WORK_AREA_ATTEMPTS: u8 = 3;

/// How long a band must stay in place after the watch registered it for the attempts to count from
/// zero again. A band that comes back and is lost again shortly after (another program fighting
/// for the edge) keeps counting, so that it ends in a give-up rather than one registration every
/// few seconds for ever.
const WORK_AREA_STREAK: std::time::Duration = std::time::Duration::from_secs(60);

/// What the watch of a band does after a look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WatchStep {
    /// Nothing to do: the band is in place, or it is not looked at now.
    Nothing,
    /// The band is lost: register it again.
    Register,
    /// The band is lost again after [`WORK_AREA_ATTEMPTS`] registrations: say it once, then stop.
    GiveUp,
}

/// The watch of the work area of a band: a restarted Explorer forgets the bands, and
/// neither its `TaskbarCreated` nor a `WM_SETTINGCHANGE` reached the host when it did (measured on
/// 2 Dec. 2026). The host looks by itself every [`WORK_AREA_PERIOD`] and registers a lost band
/// again. Its guards keep a band whose reservation is rightly missing, or that Explorer will not
/// take, from registering in a loop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkAreaWatch {
    /// No look before this instant: a registration went out, or a display changed.
    settle_until: Option<std::time::Instant>,
    /// Registrations by the watch in a row that did not keep the band in place.
    attempts: u8,
    /// When the watch last registered the band.
    last_attempt: Option<std::time::Instant>,
    /// The watch gave up: no look until [`Self::rearm`].
    given_up: bool,
}

impl WorkAreaWatch {
    /// Whether the band is worth a look at `now`: the system calls are skipped otherwise.
    pub(crate) fn wants_look(&self, now: std::time::Instant) -> bool {
        !self.given_up && self.settle_until.is_none_or(|until| now >= until)
    }

    /// The band was found `lost` or in place at `now`: what to do.
    pub(crate) fn look(&mut self, lost: bool, now: std::time::Instant) -> WatchStep {
        if !self.wants_look(now) {
            return WatchStep::Nothing;
        }
        if !lost {
            // Back in place for long enough since the last attempt: the next loss starts afresh.
            if self
                .last_attempt
                .is_none_or(|last| now.duration_since(last) >= WORK_AREA_STREAK)
            {
                self.attempts = 0;
                self.last_attempt = None;
            }
            return WatchStep::Nothing;
        }
        if self.attempts >= WORK_AREA_ATTEMPTS {
            // Explorer does not keep the band (not ready, or the band is rightly absent): asking
            // again every few seconds would only make every other appbar renegotiate.
            self.given_up = true;
            return WatchStep::GiveUp;
        }
        self.attempts += 1;
        self.last_attempt = Some(now);
        self.settle_until = Some(now + WORK_AREA_SETTLE);
        WatchStep::Register
    }

    /// The band registered at `now`, whoever asked: it is left to settle.
    pub(crate) fn registered(&mut self, now: std::time::Instant) {
        self.settle_until = Some(now + WORK_AREA_SETTLE);
    }

    /// Explorer or the displays changed (`TaskbarCreated`, a new work area from Explorer, a display
    /// or scale change): what made the watch give up may be over, it starts afresh after a settle.
    pub(crate) fn rearm(&mut self, now: std::time::Instant) {
        *self = Self {
            settle_until: Some(now + WORK_AREA_SETTLE),
            ..Self::default()
        };
    }
}

thread_local! {
    /// When the work area of the bands was last looked at.
    static WORK_AREA_LOOKED: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

/// `SPI_SETWORKAREA`, the `wParam` of the `WM_SETTINGCHANGE` that tells a new work area.
const SPI_SETWORKAREA: usize = 0x002F;

/// The title of the core's systray spy, which also has the `Shell_TrayWnd` class.
const SPY_TITLE: &str = "gloof systray host";

/// Explorer's tray window: the first top-level `Shell_TrayWnd` that is neither the core's spy nor
/// of the core's process. Read on a registration and on `TaskbarCreated` only.
fn explorer_tray() -> Option<Tray> {
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowTextW, GetWindowThreadProcessId,
    };
    use windows::core::w;
    let core = CORE_PID.load(std::sync::atomic::Ordering::Relaxed);
    let mut previous = None;
    // A hard limit: the search never traps the UI thread if the shell misbehaves.
    for _ in 0..16 {
        // SAFETY: enumeration of the top-level windows of a class, read-only.
        let Ok(tray) = (unsafe { FindWindowExW(None, previous, w!("Shell_TrayWnd"), None) }) else {
            break;
        };
        if tray.is_invalid() {
            break;
        }
        previous = Some(tray);
        let mut pid = 0u32;
        // SAFETY: reads of an existing window; a window gone meanwhile reads 0 and an empty title.
        let mut title = [0u16; 32];
        let length = unsafe {
            GetWindowThreadProcessId(tray, Some(&mut pid));
            GetWindowTextW(tray, &mut title)
        };
        let title = String::from_utf16_lossy(&title[..length.max(0) as usize]);
        if pid == 0 || (core != 0 && pid == core) || title == SPY_TITLE {
            continue;
        }
        return Some(Tray {
            hwnd: tray.0 as isize,
            pid,
        });
    }
    None
}

/// Active reservations, also removed when the host stops with the core (outside the UI thread).
static RESERVED: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

/// The appbar callback, Explorer's `TaskbarCreated`, and the host's own deferred renegotiation.
fn appbar_messages() -> (u32, u32, u32) {
    use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
    use windows::core::w;
    static MESSAGES: std::sync::OnceLock<(u32, u32, u32)> = std::sync::OnceLock::new();
    // SAFETY: constant names; the identifiers are stable for the session.
    *MESSAGES.get_or_init(|| unsafe {
        (
            RegisterWindowMessageW(w!("gloofAppBarMessage")),
            RegisterWindowMessageW(w!("TaskbarCreated")),
            RegisterWindowMessageW(w!("gloofRenegotiateBands")),
        )
    })
}

fn appbar_data(hwnd: HWND) -> windows::Win32::UI::Shell::APPBARDATA {
    windows::Win32::UI::Shell::APPBARDATA {
        cbSize: std::mem::size_of::<windows::Win32::UI::Shell::APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: appbar_messages().0,
        ..Default::default()
    }
}

/// Declares the band of a Bar or a Dock: maximized windows will back off by as much.
/// At the start, the band waits for the shell's entrance ([`reserve_all`]); later on (a
/// display that comes back, a new surface) it is negotiated at once. To be called after
/// `install_click_through`, which subclasses the window and receives the shell notifications.
pub fn declare_appbar(window: &gpui::Window, seat: Seat, reserved: f32) {
    let Ok(RawWindowHandle::Win32(handle)) =
        HasWindowHandle::window_handle(window).map(|handle| handle.as_raw())
    else {
        return;
    };
    reserve(handle.hwnd.get(), seat, reserved, None, false);
}

/// Registers `key` with the shell as an appbar. Its band is set anew by the next negotiation, and
/// the band remembers which Explorer tray it is registered with.
fn send_new(key: isize) {
    use windows::Win32::UI::Shell::{ABM_NEW, SHAppBarMessage};
    let tray = explorer_tray();
    let now = std::time::Instant::now();
    APPBARS.with_borrow_mut(|bars| {
        if let Some(bar) = bars.get_mut(&key) {
            bar.held = None;
            bar.tray = bar.tray.registered(tray);
            bar.watch.registered(now);
        }
    });
    trace_band("ABM_NEW", key, None);
    let mut data = appbar_data(HWND(key as *mut _));
    // SAFETY: local structure; live HWND of the UI thread.
    unsafe { SHAppBarMessage(ABM_NEW, &mut data) };
}

/// Removes the appbar `key` from the shell, its band given back to the work area. No effect for a
/// window the shell does not know.
fn send_remove(key: isize) {
    use windows::Win32::UI::Shell::{ABM_REMOVE, SHAppBarMessage};
    APPBARS.with_borrow_mut(|bars| {
        if let Some(bar) = bars.get_mut(&key) {
            bar.held = None;
        }
    });
    trace_band("ABM_REMOVE", key, None);
    let mut data = appbar_data(HWND(key as *mut _));
    // SAFETY: ABM_REMOVE only requires the HWND; no effect if it is not registered.
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
}

/// Reserves the band of a surface, or renegotiates the one it holds, at `seat`: a
/// Save that moves a reserving surface, or makes a floating one reserve. `shown` is where its window
/// shows meanwhile, when a preview keeps it elsewhere. A surface whose screen is absent (`hidden`)
/// keeps its band for the screen's return ([`set_appbar_hidden`]). Before the shell's entrance the
/// band is only declared; once the shell is going, nothing is reserved any more.
pub fn reserve(key: isize, seat: Seat, reserved: f32, shown: Option<Seat>, hidden: bool) {
    let hold = HOLD.get();
    if hold == Hold::Closed {
        return;
    }
    let previous = APPBARS.with_borrow_mut(|bars| {
        let previous = bars.get(&key).copied();
        bars.insert(
            key,
            AppBar {
                seat,
                reserved,
                shown,
                glued: None,
                pending: previous.map_or(hold == Hold::Gathering, |bar| bar.pending),
                held: previous.and_then(|bar| bar.held),
                tray: previous.map_or_else(TrayMark::default, |bar| bar.tray),
                watch: previous.map_or_else(WorkAreaWatch::default, |bar| bar.watch),
            },
        );
        previous
    });
    if previous.is_none() {
        RESERVED
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(key);
        if hidden {
            APPBARS_HIDDEN.with_borrow_mut(|set| set.insert(key));
            return;
        }
        if hold == Hold::Gathering {
            return;
        }
        send_new(key);
    }
    position_appbar(key);
}

/// Gives up the band of a surface that no longer reserves one: a Save made it float. The
/// shell gives the room back to the maximized windows.
pub fn release(key: isize) {
    let Some(bar) = APPBARS.with_borrow_mut(|bars| bars.remove(&key)) else {
        return;
    };
    RESERVED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .retain(|bar| *bar != key);
    if !APPBARS_HIDDEN.with_borrow_mut(|set| set.remove(&key)) && !bar.pending {
        send_remove(key);
    }
}

/// Whether a band waits for the shell's entrance: declared, on a present screen, not
/// negotiated yet. Without one, the surfaces have nothing to wait for.
pub fn has_pending_bands() -> bool {
    HOLD.get() == Hold::Gathering
        && APPBARS.with_borrow(|bars| {
            bars.iter()
                .any(|(key, bar)| bar.pending && !appbar_hidden(*key))
        })
}

/// The bands in [`crate::seating::band_order`], among those `wanted` keeps: in the order the host
/// declared them, screen by screen, the top and bottom ones first.
fn ordered_bands(wanted: impl Fn(isize, &AppBar) -> bool) -> Vec<isize> {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    let declared = RESERVED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    let bands: Vec<(isize, isize, Edge)> = APPBARS.with_borrow(|bars| {
        declared
            .iter()
            .filter_map(|key| {
                let bar = bars.get(key)?;
                wanted(*key, bar).then(|| {
                    // SAFETY: read-only lookup of the monitor of a window of the UI thread.
                    let screen = unsafe {
                        MonitorFromWindow(HWND(*key as *mut _), MONITOR_DEFAULTTONEAREST)
                    };
                    (*key, screen.0 as isize, bar.seat.edge)
                })
            })
            .collect()
    });
    crate::seating::band_order(&bands)
}

/// What [`reserve_all`] sends, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BandStep {
    /// A band a previous host left behind: removed first, so that no band of this host is
    /// negotiated next to it.
    RemoveStale(isize),
    Reserve(isize),
}

/// The burst of the shell's entrance: the stale bands removed, then this host's bands in
/// [`crate::seating::band_order`]. `ordered` is already in that order.
pub(crate) fn burst(stale: &[isize], ordered: &[isize]) -> Vec<BandStep> {
    stale
        .iter()
        .filter(|key| !ordered.contains(key))
        .map(|key| BandStep::RemoveStale(*key))
        .chain(ordered.iter().map(|key| BandStep::Reserve(*key)))
        .collect()
}

/// The shell enters: every declared band is reserved in one pass of the UI thread, so that
/// the work area changes in one short burst while the surfaces are still cloaked. `stale`: windows
/// of a previous host whose bands it left reserved through a relaunch; only those that no longer
/// exist are removed, so that the band of a live window is never touched. Runs once; later
/// declarations are negotiated as they come. Returns the number of bands reserved.
pub fn reserve_all(stale: &[isize]) -> usize {
    if HOLD.get() != Hold::Gathering {
        return 0;
    }
    HOLD.set(Hold::Open);
    trace_bands();
    let ordered = ordered_bands(|key, bar| bar.pending && !appbar_hidden(key));
    let dead = dead_stale(stale, &[], window_exists);
    // A band whose screen is absent leaves the gathering too: it is negotiated when its screen
    // comes back ([`set_appbar_hidden`]).
    APPBARS.with_borrow_mut(|bars| {
        for bar in bars.values_mut() {
            bar.pending = false;
        }
    });
    if !ordered.is_empty() {
        QUIET.with_borrow_mut(|quiet| {
            quiet.begin(std::time::Instant::now(), crate::entrance::QUIET_CAP)
        });
    }
    let steps = burst(&dead, &ordered);
    for step in &steps {
        match *step {
            BandStep::RemoveStale(key) => {
                trace_band("stale", key, None);
                send_remove(key);
            }
            BandStep::Reserve(key) => {
                send_new(key);
                position_appbar(key);
            }
        }
    }
    eprintln!(
        "[entrance] bands reserved in one pass: {} band(s), {} stale removed",
        ordered.len(),
        dead.len()
    );
    ordered.len()
}

/// Whether the window `key` still exists.
fn window_exists(key: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsWindow;
    // SAFETY: existence check of a window handle, with no effect.
    unsafe { IsWindow(Some(HWND(key as *mut _))) }.as_bool()
}

/// The bands of a previous host to remove: those of `stale` whose window no longer exists and that
/// are not among `own`, this host's bands. The band of a live window is never touched.
pub(crate) fn dead_stale(
    stale: &[isize],
    own: &[isize],
    exists: impl Fn(isize) -> bool,
) -> Vec<isize> {
    stale
        .iter()
        .copied()
        .filter(|key| !own.contains(key) && !exists(*key))
        .collect()
}

/// The stale bands a late `enter` still removes: once this host reserved its own bands
/// without waiting any longer ([`crate::entrance::ENTER_FALLBACK`], [`crate::entrance::RESERVE_DEADLINE`]),
/// the core's list of the previous host's bands comes after the pass. While the bands gather the
/// pass removes them itself ([`reserve_all`]); once the shell is going nothing is touched.
fn late_stale(
    hold: Hold,
    stale: &[isize],
    own: &[isize],
    exists: impl Fn(isize) -> bool,
) -> Vec<isize> {
    match hold {
        Hold::Open => dead_stale(stale, own, exists),
        Hold::Gathering | Hold::Closed => Vec::new(),
    }
}

/// The core's `enter` came after this host reserved its bands: the bands of a previous host
/// whose windows are gone are removed now. Returns the number of bands removed.
pub fn remove_late_stale(stale: &[isize]) -> usize {
    if stale.is_empty() {
        return 0;
    }
    let own: Vec<isize> = APPBARS.with_borrow(|bars| bars.keys().copied().collect());
    let dead = late_stale(HOLD.get(), stale, &own, window_exists);
    if dead.is_empty() {
        return 0;
    }
    trace_bands();
    for key in &dead {
        trace_band("stale", *key, None);
        send_remove(*key);
    }
    eprintln!(
        "[entrance] {} stale band(s) removed after the pass (late enter)",
        dead.len()
    );
    dead.len()
}

/// Renegotiates every band once, in [`crate::seating::band_order`]: what the shell's
/// notifications ask for, after them. A band that does not change is not set again.
fn renegotiate_all() {
    for key in ordered_bands(|key, bar| !bar.pending && !appbar_hidden(key)) {
        position_appbar(key);
    }
}

/// Looks at the work area of every registered band, at most once per [`WORK_AREA_PERIOD`], and
/// registers again a band the shell lost. Called on the cursor tick, which already runs
/// while any surface is visible: no wake-up of its own. Per band and look, one `MonitorFromWindow`
/// and one `GetMonitorInfoW`, nothing allocated. Bands waiting for the entrance, on an absent
/// screen, being renegotiated (no band held yet) or settling are skipped.
pub fn poll_work_area() {
    let now = std::time::Instant::now();
    if WORK_AREA_LOOKED
        .get()
        .is_some_and(|last| now.duration_since(last) < WORK_AREA_PERIOD)
    {
        return;
    }
    WORK_AREA_LOOKED.set(Some(now));
    if HOLD.get() != Hold::Open {
        return;
    }
    // One band acted upon per round, outside the borrow (the registration borrows the bands
    // again). A band acted upon is then settling or given up: the rounds end. They only repeat
    // when a band is lost, which is rare.
    loop {
        let found = APPBARS.with_borrow_mut(|bars| {
            bars.iter_mut().find_map(|(key, bar)| {
                if bar.pending || !bar.watch.wants_look(now) || appbar_hidden(*key) {
                    return None;
                }
                let held = bar.held?;
                let (work, screen) = screen_areas(*key)?;
                let lost = work_area_lost(held.granted, bar.seat.edge, work, screen);
                match bar.watch.look(lost, now) {
                    WatchStep::Nothing => None,
                    step => Some((*key, step)),
                }
            })
        });
        match found {
            None => return,
            Some((key, WatchStep::Register)) => {
                eprintln!("[appbar] work area lost: band {key:#x} registered again");
                send_new(key);
                position_appbar(key);
            }
            Some((key, _)) => eprintln!(
                "[appbar] work area lost: band {key:#x} still lost after {WORK_AREA_ATTEMPTS} registrations, given up until Explorer or the displays change"
            ),
        }
    }
}

/// The work area and the rectangle of the screen the window `key` is on.
fn screen_areas(key: isize) -> Option<(Band, Band)> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: read-only lookups of a window of the UI thread and its monitor, local structure.
    let read = unsafe {
        let handle = MonitorFromWindow(HWND(key as *mut _), MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(handle, &mut monitor).as_bool()
    };
    read.then(|| (band_of(monitor.rcWork), band_of(monitor.rcMonitor)))
}

/// Asks for the one deferred renegotiation of every band, through the window `key`.
fn request_renegotiation(key: isize) {
    if !RENEGOTIATION.with_borrow_mut(|renegotiation| renegotiation.ask(key)) {
        return;
    }
    let (_, _, renegotiate) = appbar_messages();
    // SAFETY: posts a registered message to a live window of this thread.
    let posted = unsafe {
        windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(HWND(key as *mut _)),
            renegotiate,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(0),
        )
    };
    if posted.is_err() {
        // As before: this band at once.
        RENEGOTIATION.with_borrow_mut(|renegotiation| renegotiation.forget(key));
        position_appbar(key);
    }
}

/// The shell's arrival is over, or its cap is reached: the notifications noted meanwhile
/// renegotiate the bands once. No effect outside the quiet, or once the shell is going.
pub fn end_quiet() {
    let Some(deferred) = QUIET.with_borrow_mut(Quiet::end) else {
        return;
    };
    if HOLD.get() == Hold::Closed {
        return;
    }
    crate::startup_phases::mark(&format!(
        "band renegotiation after the arrival: {deferred} notification(s) deferred"
    ));
    if let Some(key) = APPBARS.with_borrow(|bars| bars.keys().next().copied()) {
        request_renegotiation(key);
    }
}

/// The windows whose bands this host holds with the shell: on a relaunch, the next host removes
/// them once these windows are gone.
pub fn held_bands() -> Vec<isize> {
    let declared = RESERVED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    APPBARS.with_borrow(|bars| {
        declared
            .into_iter()
            .filter(|key| bars.get(key).is_some_and(|bar| !bar.pending) && !appbar_hidden(*key))
            .collect()
    })
}

/// The shell is going. `release`: every band is removed in one pass, and none is reserved
/// again, whatever the shell or a display change says; otherwise (a relaunch) the bands stay for
/// the next host and only new reservations stop. Returns the number of bands removed.
pub fn close_bands(release: bool) -> usize {
    HOLD.set(Hold::Closed);
    if !release {
        return 0;
    }
    trace_bands();
    let held = held_bands();
    for key in &held {
        send_remove(*key);
    }
    APPBARS.with_borrow_mut(std::collections::HashMap::clear);
    APPBARS_HIDDEN.with_borrow_mut(std::collections::HashSet::clear);
    RESERVED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clear();
    held.len()
}

/// Where the window of a reserving surface shows: at `shown` while a preview keeps it away from
/// its band, glued to its band otherwise. No effect for a surface that reserves nothing.
pub fn show_appbar_at(key: isize, shown: Option<Seat>) {
    APPBARS.with_borrow_mut(|bars| {
        if let Some(bar) = bars.get_mut(&key) {
            bar.shown = shown;
        }
    });
}

/// Glues the window of a reserving surface back to its band, where the last negotiation put it,
/// without negotiating again: the band has not changed, the maximized windows stay where they are.
/// Returns `false` when there is no such place (a floating surface, a preview, a band never
/// negotiated, an absent screen).
pub fn glue_to_band(key: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::MoveWindow;
    let glued = APPBARS.with_borrow(|bars| {
        bars.get(&key)
            .filter(|bar| bar.shown.is_none())
            .and_then(|bar| bar.glued)
    });
    let Some((x, y, width, height)) = glued.filter(|_| !appbar_hidden(key)) else {
        return false;
    };
    // SAFETY: live HWND of the UI thread.
    let _ = unsafe { MoveWindow(HWND(key as *mut _), x, y, width, height, true) };
    true
}

thread_local! {
    /// AppBars unregistered while their screen is absent.
    static APPBARS_HIDDEN: std::cell::RefCell<std::collections::HashSet<isize>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// Gives up (`hidden`) or takes back the reserved band of a surface whose screen disappears or
/// returns; no effect for a surface that reserves nothing.
///
/// A band still waiting for the shell's entrance only records it; once the shell is going,
/// a band is never registered again.
pub fn set_appbar_hidden(key: isize, hidden: bool) {
    let Some(bar) = APPBARS.with_borrow(|bars| bars.get(&key).copied()) else {
        return;
    };
    let changed = APPBARS_HIDDEN.with_borrow_mut(|set| {
        if hidden {
            set.insert(key)
        } else {
            set.remove(&key)
        }
    });
    if bar.pending {
        return;
    }
    if !changed {
        if !hidden {
            position_appbar(key);
        }
        return;
    }
    if hidden {
        send_remove(key);
    } else if HOLD.get() != Hold::Closed {
        send_new(key);
        position_appbar(key);
    }
}

fn appbar_hidden(key: isize) -> bool {
    APPBARS_HIDDEN.with_borrow(|set| set.contains(&key))
}

/// `ABM_QUERYPOS`/`ABM_SETPOS` cycle on the window's monitor, at the current DPI. The band is only
/// set when it differs from the one held ([`needs_setpos`]): the window is glued to it either
/// way. A band still waiting for the shell's entrance is not negotiated.
pub fn position_appbar(key: isize) {
    if appbar_hidden(key) {
        return;
    }
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::Shell::{
        ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_QUERYPOS, ABM_SETPOS, SHAppBarMessage,
    };
    let Some(bar) = APPBARS
        .with_borrow(|bars| bars.get(&key).copied())
        .filter(|bar| !bar.pending)
    else {
        return;
    };
    // Sets the band asked for, unless it is the one held: the band granted either way.
    let set = |data: &mut windows::Win32::UI::Shell::APPBARDATA| -> Band {
        let asked = band_of(data.rc);
        // Skipped only for a band the shell granted as asked. One it pushed away (the band of a
        // taskbar just hidden, which Explorer still held) is asked again at each renegotiation,
        // until it is granted: otherwise the work area would keep a taskbar's height too many.
        if let Some(held) = bar.held
            && held.granted == held.asked
            && !needs_setpos(Some(held.asked), asked)
        {
            trace_band("unchanged, no ABM_SETPOS", key, Some(asked));
            return held.granted;
        }
        // SAFETY: local structure negotiated with the shell, UI thread window.
        unsafe { SHAppBarMessage(ABM_SETPOS, data) };
        let granted = band_of(data.rc);
        trace_band("ABM_SETPOS", key, Some(granted));
        APPBARS.with_borrow_mut(|bars| {
            if let Some(bar) = bars.get_mut(&key) {
                bar.held = Some(Held { asked, granted });
            }
        });
        granted
    };
    let hwnd = HWND(key as *mut _);
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Win32 state reads on local structures.
    let (screen, scale) = unsafe {
        let handle = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(handle, &mut monitor).as_bool() {
            return;
        }
        (monitor.rcMonitor, dpi_of(key).max(96) as f32 / 96.)
    };
    let reserved = (bar.reserved * scale).round() as i32;
    let thickness = (bar.seat.thickness * scale).round() as i32;
    let edge = bar.seat.edge;
    let mut data = appbar_data(hwnd);
    if edge.lateral() {
        // The band stops at the bands reserved above and below it, whichever registered first:
        // a top or bottom surface keeps the whole width and its corners.
        let along = |rect: &mut RECT| {
            rect.top = screen.top + (bar.seat.insets.0 * scale).round() as i32;
            rect.bottom = screen.bottom - (bar.seat.insets.1 * scale).round() as i32;
        };
        let across = |rect: &mut RECT| {
            if edge == Edge::Left {
                rect.right = rect.left + reserved;
            } else {
                rect.left = rect.right - reserved;
            }
        };
        data.uEdge = if edge == Edge::Left {
            ABE_LEFT
        } else {
            ABE_RIGHT
        };
        data.rc = screen;
        along(&mut data.rc);
        across(&mut data.rc);
        // SAFETY: local structure negotiated with the shell, UI thread window.
        unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
        along(&mut data.rc);
        across(&mut data.rc);
        data.rc = rect_of(set(&mut data));
        along(&mut data.rc);
        let band = data.rc;
        let left = if edge == Edge::Left {
            band.left
        } else {
            band.right - thickness
        };
        glue(key, (left, band.top, thickness, band.bottom - band.top));
        return;
    }
    let top = edge == Edge::Top;
    data.uEdge = if top { ABE_TOP } else { ABE_BOTTOM };
    data.rc = if top {
        RECT {
            bottom: screen.top + reserved,
            ..screen
        }
    } else {
        RECT {
            top: screen.bottom - reserved,
            ..screen
        }
    };
    // A lateral band never narrows a top or bottom one.
    let across = |rect: &mut RECT| {
        rect.left = screen.left;
        rect.right = screen.right;
    };
    // SAFETY: local structure negotiated with the shell, UI thread window.
    unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
    let taskbar = taskbar_on(screen, top);
    data.rc = over_hidden_taskbar(data.rc, screen, top, taskbar);
    across(&mut data.rc);
    if top {
        data.rc.bottom = data.rc.top + reserved;
    } else {
        data.rc.top = data.rc.bottom - reserved;
    }
    let granted = rect_of(set(&mut data));
    // `ABM_SETPOS` may again move the band away: the window stays glued to the edge.
    let mut band = over_hidden_taskbar(granted, screen, top, taskbar);
    across(&mut band);
    let y = if top {
        band.top
    } else {
        band.bottom - thickness
    };
    glue(key, (band.left, y, band.right - band.left, thickness));
}

/// Records where the window of `key` belongs on its band and puts it there, unless a preview shows
/// it elsewhere: the band is negotiated all the same, the window stays where `presence` put it.
fn glue(key: isize, (x, y, width, height): (i32, i32, i32, i32)) {
    use windows::Win32::UI::WindowsAndMessaging::MoveWindow;
    let shown_elsewhere = APPBARS.with_borrow_mut(|bars| {
        bars.get_mut(&key).is_some_and(|bar| {
            bar.glued = Some((x, y, width, height));
            bar.shown.is_some()
        })
    });
    if !shown_elsewhere {
        // SAFETY: live HWND of the UI thread.
        let _ = unsafe { MoveWindow(HWND(key as *mut _), x, y, width, height, true) };
    }
}

/// Removes all the host's reservations: without this, the shell would keep the empty band.
pub fn remove_appbars() {
    use windows::Win32::UI::Shell::{ABM_REMOVE, SHAppBarMessage};
    let reserved =
        std::mem::take(&mut *RESERVED.lock().unwrap_or_else(|poison| poison.into_inner()));
    for key in reserved {
        let mut data = appbar_data(HWND(key as *mut _));
        // SAFETY: ABM_REMOVE only requires the HWND; no effect if it is no longer registered.
        unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
    }
}

thread_local! {
    /// Subclassed windows: original GPUI procedure and current click-through state.
    static CLICK_THROUGH: std::cell::RefCell<std::collections::HashMap<isize, (isize, bool)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Makes a surface click-through outside its hit areas: `WS_EX_LAYERED` (alpha 255, the
/// composition stays intact) and subclassing to react to movement without latency.
pub fn install_click_through(window: &gpui::Window) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWLP_WNDPROC, LWA_ALPHA, SetLayeredWindowAttributes, WS_EX_LAYERED,
    };
    let Ok(RawWindowHandle::Win32(handle)) =
        HasWindowHandle::window_handle(window).map(|handle| handle.as_raw())
    else {
        return;
    };
    let key = handle.hwnd.get();
    let hwnd = HWND(key as *mut _);
    if CLICK_THROUGH.with_borrow(|states| states.contains_key(&key)) {
        return;
    }
    // SAFETY: live HWND of the UI thread; the original procedure is called back for every message.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
        let _ = SetLayeredWindowAttributes(
            hwnd,
            windows::Win32::Foundation::COLORREF(0),
            255,
            LWA_ALPHA,
        );
        // The Dock's stage window is created hidden.
        settle_hidden(key);
        let previous = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, surface_proc as *const () as isize);
        if previous != 0 {
            CLICK_THROUGH.with_borrow_mut(|states| states.insert(key, (previous, false)));
        }
        // Lock, sign-out and resume of the session (`WM_WTSSESSION_CHANGE`).
        if let Err(error) = windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(
            hwnd,
            windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION,
        ) {
            eprintln!("[loof-gpui-host] session notifications unavailable ({error})");
        }
    }
}

extern "system" fn surface_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use crate::system_events::{Change, resume, signal, suspend};
    use windows::Win32::UI::Shell::{ABN_POSCHANGED, ABN_STATECHANGE};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, PBT_APMRESUMEAUTOMATIC,
        PBT_APMRESUMECRITICAL, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, WM_DISPLAYCHANGE,
        WM_DPICHANGED, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCDESTROY,
        WM_POWERBROADCAST, WM_RBUTTONDOWN, WM_WTSSESSION_CHANGE, WNDPROC, WTS_CONSOLE_CONNECT,
        WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK,
        WTS_SESSION_UNLOCK,
    };
    let key = hwnd.0 as isize;
    let Some((previous, _)) = CLICK_THROUGH.with_borrow(|states| states.get(&key).copied()) else {
        // SAFETY: documented fallback for an already uninstalled window.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    // Shell surface: its client area covers the whole window. GPUI otherwise reserves there the
    // border thickness of a resizable window (8 px at the edges, 1 px at the top), which would
    // detach the capsule from the screen edge and trim its shadow.
    if msg == WM_NCCALCSIZE && wparam.0 != 0 {
        return windows::Win32::Foundation::LRESULT(0);
    }
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_WINDOWPOSCHANGING && lparam.0 != 0 {
        // SAFETY: `WM_WINDOWPOSCHANGING` carries a live `WINDOWPOS` the procedure may change.
        keep_yielded(key, unsafe {
            &mut *(lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::WINDOWPOS)
        });
    }
    if msg == release_message() {
        POINTER_IN.with_borrow_mut(|surfaces| surfaces.remove(&key));
        if !mouse_button_down() {
            // SAFETY: `previous` is the GPUI procedure recorded at installation.
            let gpui: WNDPROC = unsafe { std::mem::transmute(previous) };
            replay_outside(hwnd, gpui);
        }
        return windows::Win32::Foundation::LRESULT(0);
    }
    if msg == windows::Win32::UI::Controls::WM_MOUSELEAVE {
        POINTER_IN.with_borrow_mut(|surfaces| surfaces.remove(&key));
        // SAFETY: `previous` is the GPUI procedure recorded at installation.
        let gpui: WNDPROC = unsafe { std::mem::transmute(previous) };
        let result = unsafe { CallWindowProcW(gpui, hwnd, msg, wparam, lparam) };
        release_hover(key, hwnd, gpui);
        return result;
    }
    let (appbar_callback, taskbar_created, renegotiate) = appbar_messages();
    // The deferred renegotiation of every band, posted by a shell notification.
    if msg == renegotiate {
        RENEGOTIATION.with_borrow_mut(Renegotiation::run);
        renegotiate_all();
        return windows::Win32::Foundation::LRESULT(0);
    }
    match msg {
        // Complement of the timer: no latency as long as the window is interactive.
        WM_MOUSEMOVE => {
            LEAVE_ECHO.with_borrow_mut(|surfaces| surfaces.remove(&key));
            if POINTER_IN.with_borrow_mut(|surfaces| surfaces.insert(key)) {
                crate::foreground::pointer_entered(key);
            }
            update_click_through(key)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            allow_core_foreground();
            // A click on a shell surface does not deactivate the popup (non-activatable surface).
            crate::popup::request_close();
        }
        // The shell moved the reservations (another AppBar, taskbar, screen): renegotiate.
        // Taskbar auto-hide toggled: the band may regain the edge. Every band once, after the
        // message that caused it, however many notifications came.
        message
            if message == appbar_callback
                && (wparam.0 == ABN_POSCHANGED as usize
                    || wparam.0 == ABN_STATECHANGE as usize) =>
        {
            // While the shell arrives the notification is only noted: the entrance would wait
            // for Explorer's answers otherwise ([`Quiet`]).
            let deferred = QUIET.with_borrow_mut(|quiet| {
                quiet.note(std::time::Instant::now()).then_some(quiet.noted)
            });
            match deferred {
                Some(count) => crate::startup_phases::mark(&format!(
                    "band notification deferred until the arrival is over ({count} so far)"
                )),
                None => request_renegotiation(key),
            }
        }
        // Sleep and session: each surface receives the message; only the first one
        // acts.
        WM_POWERBROADCAST => match wparam.0 as u32 {
            PBT_APMSUSPEND => suspend("sleep"),
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND => {
                resume("system resume")
            }
            _ => {}
        },
        WM_WTSSESSION_CHANGE => match wparam.0 as u32 {
            WTS_SESSION_LOCK => suspend("session locked"),
            WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => suspend("session disconnected"),
            WTS_SESSION_UNLOCK => resume("session unlocked"),
            WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => resume("session reconnected"),
            _ => {}
        },
        // Screen connected, removed, resolution or scale changed: each surface rejoins its target
        // screen (task of `surface`, outside this procedure).
        WM_DISPLAYCHANGE => {
            forget_held_bands();
            signal(Change::Display);
            crate::foreground::recheck("display changed");
        }
        WM_DPICHANGED => {
            // Traced, the move of `place` included: a scale change that does not reach the
            // surfaces shows here as a missing line, or as one swallowed by a placement.
            let placing = PLACING.get();
            loof_shell_native::glass_log::line(&format!(
                "surface {key:#x}: WM_DPICHANGED to {} dpi{}",
                wparam.0 & 0xffff,
                if placing { " (own placement)" } else { "" }
            ));
            // Windows gave the window a scale of its own: it is the one, not one handed earlier.
            SCALE_DPI.with_borrow_mut(|scales| scales.remove(&key));
            if !placing {
                forget_held_bands();
                signal(Change::Display);
            }
        }
        // The work area changed: a restarted Explorer whose `TaskbarCreated` never reached the
        // band forgot it. Our own `ABM_SETPOS` changes the work area too: the tray is then
        // the one of the registration and nothing is done. When the message does not come either,
        // the periodic watch ([`poll_work_area`]) finds the lost band.
        windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE
            if wparam.0 == SPI_SETWORKAREA
                && APPBARS.with_borrow(|bars| bars.get(&key).is_some_and(|bar| !bar.pending))
                && !appbar_hidden(key) =>
        {
            let tray = explorer_tray();
            let now = std::time::Instant::now();
            let again = APPBARS.with_borrow_mut(|bars| {
                bars.get_mut(&key).is_some_and(|bar| {
                    let again = bar.tray.work_area_changed(tray, now);
                    if again {
                        bar.watch.rearm(now);
                    }
                    again
                })
            });
            if again {
                eprintln!(
                    "[appbar] work area changed: band {key:#x} registered again, Explorer's tray is new"
                );
                send_new(key);
                position_appbar(key);
            }
        }
        // Explorer restarted: it forgot the reservation, register it again. A band still waiting
        // for the shell's entrance was never registered: it is at the entrance. The core's
        // systray spy broadcasts the same message: a band whose Explorer tray is the one it was
        // registered with keeps its registration. Either way the watch of the work area
        // starts afresh, should it have given up.
        message
            if message == taskbar_created
                && APPBARS.with_borrow(|bars| bars.get(&key).is_some_and(|bar| !bar.pending))
                && !appbar_hidden(key) =>
        {
            let tray = explorer_tray();
            let now = std::time::Instant::now();
            let again = APPBARS.with_borrow_mut(|bars| {
                bars.get_mut(&key).is_none_or(|bar| {
                    bar.watch.rearm(now);
                    bar.tray.taskbar_created(tray, now)
                })
            });
            if again {
                eprintln!("[appbar] TaskbarCreated: band {key:#x} registered again");
                send_new(key);
                position_appbar(key);
            } else {
                eprintln!(
                    "[appbar] TaskbarCreated: band {key:#x} kept, Explorer's tray is unchanged"
                );
            }
        }
        // A band left out of the branch above: waiting for the entrance, or on an absent screen,
        // where it registers on its own. Said so that a missing reaction can be told from a
        // message that never came. A window that reserves nothing is not a band: silent.
        message if message == taskbar_created => {
            if let Some(pending) = APPBARS.with_borrow(|bars| bars.get(&key).map(|bar| bar.pending))
            {
                let why = if pending {
                    "waiting for the entrance"
                } else {
                    "its screen is absent"
                };
                eprintln!("[appbar] TaskbarCreated: band {key:#x} skipped, {why}");
            }
        }
        WM_NCDESTROY => {
            RENEGOTIATION.with_borrow_mut(|renegotiation| renegotiation.forget(key));
            if let Some(bar) = APPBARS.with_borrow_mut(|bars| bars.remove(&key)) {
                if !bar.pending {
                    let mut data = appbar_data(hwnd);
                    // SAFETY: removes the reservation of the destroyed window.
                    unsafe {
                        windows::Win32::UI::Shell::SHAppBarMessage(
                            windows::Win32::UI::Shell::ABM_REMOVE,
                            &mut data,
                        )
                    };
                }
                RESERVED
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .retain(|bar| *bar != key);
            }
            // SAFETY: unregistration of the destroyed window, then original procedure restored.
            unsafe {
                let _ =
                    windows::Win32::System::RemoteDesktop::WTSUnRegisterSessionNotification(hwnd);
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, previous)
            };
            forget_surface(key);
        }
        _ => {}
    }
    // SAFETY: `previous` is the GPUI procedure recorded at installation.
    let previous: WNDPROC = unsafe { std::mem::transmute(previous) };
    unsafe { CallWindowProcW(previous, hwnd, msg, wparam, lparam) }
}

/// The surface window `key` is destroyed: nothing of it stays keyed by its handle, which Windows
/// may give to a later window. Its band, reserved or not, is handled by its caller.
fn forget_surface(key: isize) {
    SCALE_DPI.with_borrow_mut(|scales| scales.remove(&key));
    POINTER_IN.with_borrow_mut(|surfaces| surfaces.remove(&key));
    LEAVE_ECHO.with_borrow_mut(|surfaces| surfaces.remove(&key));
    APPBARS_HIDDEN.with_borrow_mut(|set| set.remove(&key));
    CLICK_THROUGH.with_borrow_mut(|states| states.remove(&key));
    SETTLED.with_borrow_mut(|known| known.remove(&key));
    set_reach(key, None);
}

/// Click-through tick (10 ms): a transparent window no longer receives
/// WM_MOUSEMOVE, only this timer makes it interactive when the cursor reaches an area.
/// All the surfaces are covered by a full-screen application: the click-through has
/// nothing to decide until the next change.
pub fn click_through_idle() -> bool {
    CLICK_THROUGH.with_borrow(|states| {
        !states.is_empty() && states.keys().all(|key| crate::foreground::is_covered(*key))
    })
}

thread_local! {
    /// Part of a surface window that the pointer can reach an input zone from, in logical pixels of
    /// its client area, with the scale factor it was measured at. A Dock spans its whole edge and
    /// keeps a transparent headroom past its capsule: its window says nothing of where its
    /// zones are. A surface without a reach is near as soon as the pointer nears its window.
    static REACH: std::cell::RefCell<std::collections::HashMap<isize, (gpui::Bounds<gpui::Pixels>, f32)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Records (or, with `None`, forgets) the reach of the surface `hwnd`.
pub fn set_reach(hwnd: isize, reach: Option<(gpui::Bounds<gpui::Pixels>, f32)>) {
    REACH.with_borrow_mut(|reaches| match reach {
        Some(reach) => {
            reaches.insert(hwnd, reach);
        }
        None => {
            reaches.remove(&hwnd);
        }
    });
}

/// Screen rectangle of `reach` (logical client pixels at `scale`) in a window whose client area
/// starts at `origin` on the screen, in physical pixels.
pub(crate) fn reach_on_screen(
    origin: (i32, i32),
    reach: gpui::Bounds<gpui::Pixels>,
    scale: f32,
) -> (i32, i32, i32, i32) {
    let physical = |value: gpui::Pixels| (f32::from(value) * scale).round() as i32;
    (
        origin.0 + physical(reach.origin.x),
        origin.1 + physical(reach.origin.y),
        origin.0 + physical(reach.origin.x + reach.size.width),
        origin.1 + physical(reach.origin.y + reach.size.height),
    )
}

/// Distance in physical pixels from the cursor to the nearest surface, which sets the pace of the
/// tracking: the full cadence near a surface, slower the farther it is. A hit
/// area can only be left from inside its window, hence "near"; outside any window, the
/// click-through leaves the safe state, with no effect on clicks. The distance is measured to the
/// surface's reach when it declares one. A held button, or a cursor that cannot be read,
/// counts as 0: a Dock gesture can take an icon far from its capsule. Without any surface, the
/// cursor is as far as can be.
pub fn pointer_distance_to_surfaces() -> i32 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let surfaces: Vec<isize> = CLICK_THROUGH.with_borrow(|states| states.keys().copied().collect());
    let mut cursor = POINT::default();
    // SAFETY: Win32 state reads on local structures.
    if unsafe { GetCursorPos(&mut cursor) }.is_err() || mouse_button_down() {
        return 0;
    }
    surfaces
        .iter()
        .filter_map(|key| surface_area(*key))
        .map(|area| crate::click_through::distance_to(cursor.x, cursor.y, area))
        .min()
        .unwrap_or(i32::MAX)
}

/// Where the surface `key` takes the pointer, in physical screen pixels: its reach when it declares
/// one, else its window.
fn surface_area(key: isize) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let hwnd = HWND(key as *mut _);
    match REACH.with_borrow(|reaches| reaches.get(&key).copied()) {
        Some((reach, scale)) => {
            let mut origin = POINT::default();
            // SAFETY: live surface HWND; local point.
            unsafe { ClientToScreen(hwnd, &mut origin) }
                .as_bool()
                .then(|| reach_on_screen((origin.x, origin.y), reach, scale))
        }
        None => {
            let mut rect = RECT::default();
            // SAFETY: live surface HWND; local rectangle.
            unsafe { GetWindowRect(hwnd, &mut rect) }
                .is_ok()
                .then_some((rect.left, rect.top, rect.right, rect.bottom))
        }
    }
}

/// Is `Esc` down right now, whichever window has the keyboard? The shell's windows never take it, so
/// a drag of Carve's Pick cannot hear the key otherwise.
pub fn escape_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
    // SAFETY: reads the asynchronous state of one key.
    let state = unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) };
    state < 0
}

thread_local! {
    /// Raises refused to covered surfaces, logged up to [`MAX_REFUSED_LOGS`].
    static REFUSED_RAISES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

const MAX_REFUSED_LOGS: u32 = 20;

thread_local! {
    /// Surface whose own Z-order change is in progress ([`yielding`]).
    static YIELDING: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// Runs the surface's own Z-order change: [`keep_yielded`] lets through whatever position Windows
/// derives from it. A surface that owns a window — the thread's Default IME window follows the last
/// focused one — is not placed at `HWND_BOTTOM` but right after its owned windows: refusing that
/// position cancelled the yield itself, and the Dock stayed over the game.
pub fn yielding<T>(key: isize, change: impl FnOnce() -> T) -> T {
    let previous = YIELDING.replace(key);
    let result = change();
    YIELDING.set(previous);
    result
}

/// A surface that yielded to a fullscreen application stays under it: any other change of its
/// Z-order (the shell reordering its AppBars, a stray `HWND_TOP`) is dropped while it is covered,
/// and logged so the caller can be told apart. Its own yield goes through ([`yielding`]). So
/// does a surface that sits under the windows by choice (a Dock windows can cover): nothing but its
/// own seat raises it above them.
fn keep_yielded(key: isize, position: &mut windows::Win32::UI::WindowsAndMessaging::WINDOWPOS) {
    use windows::Win32::UI::WindowsAndMessaging::{HWND_BOTTOM, SWP_NOZORDER};
    if position.flags.contains(SWP_NOZORDER)
        || position.hwndInsertAfter == HWND_BOTTOM
        || YIELDING.get() == key
        || !(crate::foreground::is_covered(key) || crate::foreground::is_under(key))
    {
        return;
    }
    let after = position.hwndInsertAfter.0 as isize;
    position.flags |= SWP_NOZORDER;
    let logged = REFUSED_RAISES.get();
    if logged < MAX_REFUSED_LOGS {
        REFUSED_RAISES.set(logged + 1);
        eprintln!(
            "[loof-gpui-host] surface {key:#x} kept under the fullscreen or the windows: Z-order \
             change refused (after {after:#x}, flags {:#x}) ({})",
            position.flags.0,
            crate::fullscreen::describe_foreground()
        );
    }
}

thread_local! {
    /// Surfaces the pointer is over, between its first move and its leave: the entry checks the
    /// surface's place in the Z-order once, not every move.
    static POINTER_IN: std::cell::RefCell<std::collections::HashSet<isize>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
    /// Surfaces waiting for the leave their replayed move provokes ([`release_hover`]).
    static LEAVE_ECHO: std::cell::RefCell<std::collections::HashSet<isize>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// The pointer left the surface without a last move outside its zones (a capture overlay slid
/// under it, a quick exit): GPUI clears its hovers only on a move, so the Dock would stay
/// magnified. A move far outside the window is replayed to GPUI, unless a button is held
/// (a drag keeps its pointer). GPUI then tracks the leave again and Windows answers with a second
/// leave, which is not replayed.
fn release_hover(key: isize, hwnd: HWND, gpui: windows::Win32::UI::WindowsAndMessaging::WNDPROC) {
    if LEAVE_ECHO.with_borrow_mut(|surfaces| surfaces.remove(&key)) || mouse_button_down() {
        return;
    }
    LEAVE_ECHO.with_borrow_mut(|surfaces| surfaces.insert(key));
    replay_outside(hwnd, gpui);
}

/// Hands GPUI a move far outside the window: every hover it holds falls.
fn replay_outside(hwnd: HWND, gpui: windows::Win32::UI::WindowsAndMessaging::WNDPROC) {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, WM_MOUSEMOVE};
    // Client coordinates, signed 16 bits each: far above and left of any screen.
    let outside = client_lparam(-32_000, -32_000);
    // SAFETY: GPUI's own procedure, called on its window and thread like a posted move.
    unsafe { CallWindowProcW(gpui, hwnd, WM_MOUSEMOVE, WPARAM(0), outside) };
}

/// The `LPARAM` of a mouse message at (`x`, `y`) in client pixels, signed 16 bits each.
fn client_lparam(x: i32, y: i32) -> windows::Win32::Foundation::LPARAM {
    let word = |value: i32| u32::from(value.clamp(i16::MIN.into(), i16::MAX.into()) as i16 as u16);
    windows::Win32::Foundation::LPARAM((word(x) | (word(y) << 16)) as isize)
}

/// Posted to a surface whose hovers must fall although GPUI saw the pointer leave nothing
/// ([`nudge_gpui`]); handled in its procedure, between two messages, like a leave.
fn release_message() -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
    use windows::core::w;
    static MESSAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    // SAFETY: constant name; the identifier is stable for the session.
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("gloofReleaseHover")) })
}

/// Tells GPUI what a click-through decision changed under a pointer it has not seen move:
/// the window turned click-through as the pointer left its zones (the Dock stayed lifted, since
/// GPUI drops a hover only on a move), or turned interactive under a pointer that then held still
/// (the Dock rose only at the next move or click). Posted, so that GPUI hears it between two
/// messages, never inside this decision.
fn nudge_gpui(
    key: isize,
    reason: crate::click_through::Reason,
    was_transparent: bool,
    point: Option<(i32, i32)>,
) {
    use crate::click_through::Nudge;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEMOVE};
    let pointer_in = POINTER_IN.with_borrow(|surfaces| surfaces.contains(&key));
    let (msg, lparam) =
        match crate::click_through::nudge(reason, was_transparent, pointer_in, mouse_button_down())
        {
            Nudge::Leave => (release_message(), LPARAM(0)),
            Nudge::Enter => match point {
                Some((x, y)) => (WM_MOUSEMOVE, client_lparam(x, y)),
                None => return,
            },
            Nudge::Nothing => return,
        };
    // SAFETY: posts to a live window of this thread; a window gone meanwhile drops it.
    let _ = unsafe { PostMessageW(Some(HWND(key as *mut _)), msg, WPARAM(0), lparam) };
}

/// A mouse button is held right now, whatever window has the pointer.
fn mouse_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        // SAFETY: read of the global key state, no side effect.
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0)
}

thread_local! {
    /// What the last click-through decision of each surface saw: pointer, client area and frame.
    static SETTLED: std::cell::RefCell<
        std::collections::HashMap<isize, crate::click_through::Settled<gpui::loof_input_scene::InputScene>>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

pub fn tick_click_through() {
    let windows: Vec<isize> = CLICK_THROUGH.with_borrow(|states| states.keys().copied().collect());
    for hwnd in windows {
        update_click_through(hwnd);
    }
}

/// Decides and applies the click-through state of a window at the cursor point, on the hit
/// scene of the current frame.
fn update_click_through(key: isize) {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetClientRect, GetCursorPos, GetGUIThreadInfo, SWP_FRAMECHANGED,
        SWP_NOZORDER, WS_EX_TRANSPARENT,
    };
    let Some((_, current)) = CLICK_THROUGH.with_borrow(|states| states.get(&key).copied()) else {
        return;
    };
    let hwnd = HWND(key as *mut _);
    let scene = crate::presentation::current_input(key);
    let mut screen = POINT::default();
    // SAFETY: Win32 state reads on local structures.
    let point = unsafe { GetCursorPos(&mut screen) }.ok().map(|()| {
        let mut client = screen;
        let _ = unsafe { ScreenToClient(hwnd, &mut client) };
        (client.x, client.y)
    });
    let cursor = point.map(|(x, y)| (x as f32, y as f32));
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    // The pointer, the window and the frame are those of the last decision: it stands. A still
    // pointer otherwise paid the whole decision at every tick.
    let settled = crate::click_through::Settled {
        cursor: point,
        client: (client.right, client.bottom),
        scene: scene.clone(),
    };
    let unchanged = SETTLED.with_borrow(|known| {
        known
            .get(&key)
            .is_some_and(|previous| previous.same_as(&settled))
    });
    if unchanged {
        return;
    }
    SETTLED.with_borrow_mut(|known| known.insert(key, settled));
    let _decide = crate::frame_trace::span("· click-through decide");
    let mut thread = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let captured =
        unsafe { GetGUIThreadInfo(0, &mut thread) }.is_ok() && thread.hwndCapture == hwnd;
    let probe = crate::click_through::Probe {
        captured,
        cursor,
        client: (client.right as f32, client.bottom as f32),
        scale: scene.as_ref().map(|scene| scene.scale_factor()),
    };
    let reason = crate::click_through::decide(&probe, |x, y| {
        scene.as_ref().is_some_and(|scene| {
            !scene
                .hit_test(gpui::point(gpui::px(x), gpui::px(y)))
                .is_empty()
        })
    });
    nudge_gpui(key, reason, current, point);
    let transparent = reason.transparent();
    if transparent == current {
        return;
    }
    // SAFETY: extended style of the live HWND; FRAMECHANGED invalidates the cached hit-test. On a
    // layered window that is already settled this leaves no update region, even hidden.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let flag = WS_EX_TRANSPARENT.0 as isize;
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            if transparent {
                style | flag
            } else {
                style & !flag
            },
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    CLICK_THROUGH.with_borrow_mut(|states| {
        if let Some(state) = states.get_mut(&key) {
            state.1 = transparent;
        }
    });
}

/// Clears the update region that changing the layered attributes or the extended styles of a
/// **hidden** window leaves behind, and does nothing for a visible one. GPUI answers
/// `WM_PAINT` with `ValidateRect`, which does not clear the region of a hidden window: the message
/// then comes back as soon as it is handled, thousands of times a second, for as long as the window
/// stays hidden. Painting the window, which is what `BeginPaint` and `EndPaint` stand for, does
/// clear it; a window that shows paints itself again. Call it after any such change on a window
/// that can be hidden at that moment.
pub fn settle_hidden(key: isize) {
    use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
    if is_visible(key) {
        return;
    }
    let hwnd = HWND(key as *mut _);
    let mut paint = PAINTSTRUCT::default();
    // SAFETY: the window of this process, on its own thread; nothing is drawn between the two calls.
    unsafe {
        let _ = BeginPaint(hwnd, &mut paint);
        let _ = EndPaint(hwnd, &paint);
    }
}

/// Does the `key` window hold the foreground?
pub fn is_foreground(key: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    // SAFETY: Win32 state read.
    unsafe { GetForegroundWindow() }.0 as isize == key
}

/// Visible top-level windows of every process, top of the Z-order first.
pub fn visible_windows() -> Vec<isize> {
    use windows::Win32::Foundation::{LPARAM, TRUE};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
    unsafe extern "system" fn collect(
        hwnd: HWND,
        found: windows::Win32::Foundation::LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: `found` is the `Vec` handed to `EnumWindows` below, alive during the call.
        let found = unsafe { &mut *(found.0 as *mut Vec<isize>) };
        if unsafe { IsWindowVisible(hwnd) }.as_bool() {
            found.push(hwnd.0 as isize);
        }
        TRUE
    }
    let mut found = Vec::new();
    // SAFETY: synchronous enumeration; the pointer outlives it.
    let _ = unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(&mut found as *mut Vec<isize> as isize),
        )
    };
    found
}

/// Does something that is not in `known` show above the `key` window over its area, or is a menu
/// being tracked (any thread)? What the application of a Flyout icon shows after a right click.
/// Windows of this process do not count.
pub fn covered_by_newcomer(key: isize, known: &[isize]) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GUI_INMENUMODE, GUITHREADINFO, GetGUIThreadInfo, GetWindowRect,
    };
    let mut thread = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Win32 state read on a local structure.
    if unsafe { GetGUIThreadInfo(0, &mut thread) }.is_ok() && thread.flags.0 & GUI_INMENUMODE.0 != 0
    {
        return true;
    }
    let mut mine = RECT::default();
    // SAFETY: Win32 state read; an invalid HWND fails.
    if unsafe { GetWindowRect(HWND(key as *mut _), &mut mine) }.is_err() {
        return false;
    }
    let own = std::process::id();
    for hwnd in visible_windows() {
        if hwnd == key {
            // Everything below this one in the Z-order is under the Flyout.
            return false;
        }
        if known.contains(&hwnd) || process_of(HWND(hwnd as *mut _)) == own {
            continue;
        }
        let mut rect = RECT::default();
        // SAFETY: as above.
        if unsafe { GetWindowRect(HWND(hwnd as *mut _), &mut rect) }.is_ok()
            && rect.left < mine.right
            && rect.right > mine.left
            && rect.top < mine.bottom
            && rect.bottom > mine.top
        {
            return true;
        }
    }
    false
}

/// Sizes of the surface registries, for the tracer's census.
pub fn census() -> [(&'static str, usize); 4] {
    [
        (
            "click-through",
            CLICK_THROUGH.with_borrow(|states| states.len()),
        ),
        ("reaches", REACH.with_borrow(|reaches| reaches.len())),
        ("appbars", APPBARS.with_borrow(|bars| bars.len())),
        (
            "leave echoes",
            LEAVE_ECHO.with_borrow(|surfaces| surfaces.len()),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RECT;

    /// A destroyed surface window leaves nothing keyed by its handle; the other surfaces keep
    /// theirs.
    #[test]
    fn a_destroyed_surface_leaves_nothing_under_its_handle() {
        const KEPT: isize = 0x7141;
        let count = || {
            (
                POINTER_IN.with_borrow(|set| set.len()),
                LEAVE_ECHO.with_borrow(|set| set.len()),
                APPBARS_HIDDEN.with_borrow(|set| set.len()),
                CLICK_THROUGH.with_borrow(|states| states.len()),
                REACH.with_borrow(|reaches| reaches.len()),
            )
        };
        let mark = |key: isize| {
            POINTER_IN.with_borrow_mut(|set| set.insert(key));
            LEAVE_ECHO.with_borrow_mut(|set| set.insert(key));
            APPBARS_HIDDEN.with_borrow_mut(|set| set.insert(key));
            CLICK_THROUGH.with_borrow_mut(|states| states.insert(key, (0, false)));
            set_reach(key, Some((gpui::Bounds::default(), 1.)));
        };
        mark(KEPT);
        let before = count();
        for key in 0x7200..0x7200 + 64 {
            mark(key);
            forget_surface(key);
            assert_eq!(count(), before, "surface {key:#x}");
        }
        assert!(LEAVE_ECHO.with_borrow(|set| set.contains(&KEPT)));
        assert!(REACH.with_borrow(|reaches| reaches.contains_key(&KEPT)));
        forget_surface(KEPT);
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn a_reach_lands_on_the_screen_in_physical_pixels() {
        let reach = gpui::Bounds::from_corners(
            gpui::point(gpui::px(100.), gpui::px(220.)),
            gpui::point(gpui::px(400.), gpui::px(300.)),
        );
        // A Dock window whose client area starts at (0, 630) on a screen scaled 150 %.
        assert_eq!(reach_on_screen((0, 630), reach, 1.5), (150, 960, 600, 1080));
    }

    #[test]
    fn a_hidden_taskbar_no_longer_pushes_the_band_off_the_edge() {
        let screen = rect(0, 0, 2560, 1440);
        let tray = rect(0, 1392, 2560, 1440);
        // The shell moved the band back above the hidden taskbar.
        let pushed = rect(0, 1328, 2560, 1392);
        assert_eq!(
            over_hidden_taskbar(pushed, screen, false, Some((tray, false))),
            rect(0, 1328, 2560, 1440)
        );
        // Taskbar actually visible: the negotiated band is respected.
        assert_eq!(
            over_hidden_taskbar(pushed, screen, false, Some((tray, true))),
            pushed
        );
        // Band that does not touch the taskbar (another AppBar between the two): unchanged.
        let other = rect(0, 1300, 2560, 1350);
        assert_eq!(
            over_hidden_taskbar(other, screen, false, Some((tray, false))),
            other
        );
        assert_eq!(over_hidden_taskbar(pushed, screen, false, None), pushed);
        // Top edge, taskbar hidden at the top.
        let tray_top = rect(0, 0, 2560, 48);
        assert_eq!(
            over_hidden_taskbar(
                rect(0, 48, 2560, 108),
                screen,
                true,
                Some((tray_top, false))
            ),
            rect(0, 0, 2560, 108)
        );
    }

    #[test]
    fn a_band_is_set_again_only_when_it_changes() {
        let band = (0, 1376, 2560, 1440);
        assert!(needs_setpos(None, band), "never set");
        assert!(!needs_setpos(Some(band), band), "the same band: no echo");
        assert!(needs_setpos(Some(band), (0, 1360, 2560, 1440)));
        assert!(
            needs_setpos(Some(band), (2560, 1376, 4480, 1440)),
            "another screen"
        );
    }

    #[test]
    fn notifications_renegotiate_once_until_the_renegotiation_runs() {
        let mut renegotiation = Renegotiation::default();
        assert!(renegotiation.ask(1));
        // Every other notification, to any band, waits for the one posted.
        assert!(!renegotiation.ask(2));
        assert!(!renegotiation.ask(1));
        renegotiation.run();
        assert!(renegotiation.ask(2));
        // The window it was posted to is gone: the message is lost, the next one is posted.
        renegotiation.forget(1);
        assert!(!renegotiation.ask(3), "posted to another window");
        renegotiation.forget(2);
        assert!(renegotiation.ask(3));
    }

    fn after(base: std::time::Instant, ms: u64) -> std::time::Instant {
        base + std::time::Duration::from_millis(ms)
    }

    const CAP: std::time::Duration = std::time::Duration::from_millis(4000);

    #[test]
    fn nothing_is_deferred_outside_the_arrival() {
        let t0 = std::time::Instant::now();
        let mut quiet = Quiet::default();
        assert!(!quiet.note(t0));
        assert_eq!(quiet.end(), None);
    }

    #[test]
    fn the_notifications_of_the_arrival_lead_to_one_renegotiation() {
        let t0 = std::time::Instant::now();
        let mut quiet = Quiet::default();
        quiet.begin(t0, CAP);
        for _ in 0..6 {
            assert!(quiet.note(after(t0, 300)));
        }
        assert_eq!(quiet.end(), Some(6));
        // Once only: the next notification goes its way, and a second end finds nothing.
        assert!(!quiet.note(after(t0, 1500)));
        assert_eq!(quiet.end(), None);
    }

    #[test]
    fn a_quiet_without_notification_asks_for_nothing() {
        let t0 = std::time::Instant::now();
        let mut quiet = Quiet::default();
        quiet.begin(t0, CAP);
        assert_eq!(quiet.end(), None);
    }

    #[test]
    fn the_quiet_is_bounded_by_time() {
        let t0 = std::time::Instant::now();
        let mut quiet = Quiet::default();
        quiet.begin(t0, CAP);
        assert!(quiet.note(after(t0, 3999)));
        // Past the cap the notification renegotiates by itself, which covers the one noted: no
        // second renegotiation is due when the late end comes.
        assert!(!quiet.note(after(t0, 4000)));
        assert_eq!(quiet.end(), None);
    }

    #[test]
    fn the_cap_ends_the_quiet_of_an_entrance_that_never_ends() {
        let t0 = std::time::Instant::now();
        let mut quiet = Quiet::default();
        quiet.begin(t0, CAP);
        assert!(quiet.note(after(t0, 100)));
        // The timer of the cap runs `end` while no notification comes.
        assert_eq!(quiet.end(), Some(1));
        assert!(!quiet.note(after(t0, 100)));
    }

    #[test]
    fn the_entrance_end_after_the_cap_loses_nothing() {
        let t0 = std::time::Instant::now();
        let mut quiet = Quiet::default();
        quiet.begin(t0, CAP);
        assert!(quiet.note(after(t0, 10)));
        assert_eq!(quiet.end(), Some(1), "the first end runs the renegotiation");
        assert_eq!(quiet.end(), None, "the second one finds it done");
    }

    #[test]
    fn the_entrance_removes_the_stale_bands_before_reserving_its_own() {
        assert_eq!(
            burst(&[90, 91], &[3, 5, 1]),
            [
                BandStep::RemoveStale(90),
                BandStep::RemoveStale(91),
                BandStep::Reserve(3),
                BandStep::Reserve(5),
                BandStep::Reserve(1),
            ]
        );
        // A band of this host is never taken for a stale one.
        assert_eq!(burst(&[3], &[3]), [BandStep::Reserve(3)]);
        assert!(burst(&[], &[]).is_empty());
    }

    #[test]
    fn only_the_bands_of_dead_windows_of_a_previous_host_are_stale() {
        let alive = |key: isize| key == 91;
        // 91 still exists, 3 is this host's own band: only 90 and 92 go.
        assert_eq!(dead_stale(&[90, 91, 92, 3], &[3], alive), [90, 92]);
        assert!(dead_stale(&[], &[3], alive).is_empty());
    }

    #[test]
    fn a_late_enter_still_removes_the_dead_bands_of_a_previous_host() {
        let none_alive = |_: isize| false;
        // The fallback reserved first: the late `enter` removes the dead bands on its own.
        assert_eq!(
            late_stale(Hold::Open, &[90, 91], &[3], none_alive),
            [90, 91]
        );
        // Its own bands are never removed, nor a live window's.
        assert_eq!(
            late_stale(Hold::Open, &[3, 90], &[3], |key| key == 90),
            [] as [isize; 0]
        );
        // While the bands gather, the pass removes them itself; once the shell goes, nothing.
        assert!(late_stale(Hold::Gathering, &[90], &[], none_alive).is_empty());
        assert!(late_stale(Hold::Closed, &[90], &[], none_alive).is_empty());
    }

    fn tray(hwnd: isize, pid: u32) -> Option<Tray> {
        Some(Tray { hwnd, pid })
    }

    #[test]
    fn our_own_taskbar_created_keeps_the_band_and_explorer_s_registers_it_again() {
        let t0 = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let explorer = tray(0x10, 100);
        let mut mark = TrayMark::default().registered(explorer);
        // The core's spy broadcasts at its start and two seconds later: the tray is the same one.
        assert!(!mark.taskbar_created(explorer, t0 + s(2)));
        assert!(!mark.taskbar_created(explorer, t0 + s(4)));
        // Explorer restarts: a new tray, the band registers again.
        let reborn = tray(0x20, 200);
        assert!(mark.taskbar_created(reborn, t0 + s(60)));
        mark = mark.registered(reborn);
        // Explorer's own broadcast follows the one that told the change: within the grace it
        // registers again too, whichever of the two came first.
        assert!(mark.taskbar_created(reborn, t0 + s(61)));
        mark = mark.registered(reborn);
        // Past the grace, the spy's broadcasts are ignored again.
        assert!(!mark.taskbar_created(reborn, t0 + s(60) + REBIRTH_GRACE));
    }

    #[test]
    fn explorer_restarting_right_after_our_broadcast_is_not_missed() {
        let t0 = std::time::Instant::now();
        let ms = std::time::Duration::from_millis;
        let mut mark = TrayMark::default().registered(tray(0x10, 100));
        // Our broadcast, Explorer still the same: ignored.
        assert!(!mark.taskbar_created(tray(0x10, 100), t0));
        // Explorer dies 50 ms later; its new tray broadcasts 300 ms after ours.
        assert!(mark.taskbar_created(tray(0x30, 300), t0 + ms(300)));
        // Our broadcast processed late, when Explorer's tray is already gone: cannot tell,
        // registers again.
        let mut late = TrayMark::default().registered(tray(0x10, 100));
        assert!(late.taskbar_created(None, t0));
        // A pid reused with a new window, or a window value reused by a new process: a new tray.
        let mut reused = TrayMark::default().registered(tray(0x10, 100));
        assert!(reused.taskbar_created(tray(0x10, 101), t0));
        let mut moved = TrayMark::default().registered(tray(0x10, 100));
        assert!(moved.taskbar_created(tray(0x11, 100), t0));
    }

    #[test]
    fn a_new_work_area_registers_the_band_again_only_under_a_new_explorer() {
        let t0 = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let explorer = tray(0x10, 100);
        let mut mark = TrayMark::default().registered(explorer);
        // Our own `ABM_SETPOS`, a display change: the tray is the one of the registration.
        assert!(!mark.work_area_changed(explorer, t0));
        // Explorer is gone and not back yet: nothing to register with.
        assert!(!mark.work_area_changed(None, t0 + s(1)));
        // The new Explorer computed the work area without the band: registered again, once.
        let reborn = tray(0x20, 200);
        assert!(mark.work_area_changed(reborn, t0 + s(20)));
        mark = mark.registered(reborn);
        assert!(!mark.work_area_changed(reborn, t0 + s(21)));
        // Its own broadcast, should it come after all, still registers within the grace.
        assert!(mark.taskbar_created(reborn, t0 + s(22)));
        // A band registered before any tray existed registers again when one is there.
        let mut early = TrayMark::default().registered(None);
        assert!(early.work_area_changed(explorer, t0));
    }

    /// The scale handed to GPUI reads as Windows' own `WM_DPICHANGED`, the DPI on both axes.
    #[test]
    fn a_handed_scale_carries_the_dpi_on_both_axes() {
        assert_eq!(scale_wparam(144), 0x0090_0090);
        assert_eq!(scale_wparam(96), 0x0060_0060);
    }

    #[test]
    fn a_band_is_lost_when_the_work_area_covers_it_on_any_edge() {
        // The primary screen, 2560×1440, with a Bar on top, a Dock at the bottom and a lateral
        // Dock on each side between them.
        let screen = (0, 0, 2560, 1440);
        let kept = (48, 43, 2512, 1382);
        let top = (0, 0, 2560, 43);
        let bottom = (0, 1382, 2560, 1440);
        let left = (0, 43, 48, 1382);
        let right = (2512, 43, 2560, 1382);
        for (band, edge) in [
            (top, Edge::Top),
            (bottom, Edge::Bottom),
            (left, Edge::Left),
            (right, Edge::Right),
        ] {
            assert!(!work_area_lost(band, edge, kept, screen), "{edge:?} kept");
            // Explorer forgot every band: the work area is the whole screen again.
            assert!(work_area_lost(band, edge, screen, screen), "{edge:?} lost");
        }
        // Only the band's own edge counts: the top band is kept while the others are lost.
        assert!(!work_area_lost(top, Edge::Top, (0, 43, 2560, 1440), screen));
        // A work area that stops further in (another appbar beside ours) keeps the band too.
        assert!(!work_area_lost(top, Edge::Top, (0, 91, 2560, 1440), screen));
        // Lost by a single row.
        assert!(work_area_lost(top, Edge::Top, (0, 42, 2560, 1440), screen));
    }

    #[test]
    fn a_band_on_a_screen_at_negative_coordinates_is_judged_on_its_own_screen() {
        // A screen left of and above the primary one.
        let screen = (-2560, -300, 0, 1140);
        let kept = (-2512, -257, -48, 1082);
        let top = (-2560, -300, 0, -257);
        let bottom = (-2560, 1082, 0, 1140);
        let left = (-2560, -257, -2512, 1082);
        let right = (-48, -257, 0, 1082);
        for (band, edge) in [
            (top, Edge::Top),
            (bottom, Edge::Bottom),
            (left, Edge::Left),
            (right, Edge::Right),
        ] {
            assert!(!work_area_lost(band, edge, kept, screen), "{edge:?} kept");
            assert!(work_area_lost(band, edge, screen, screen), "{edge:?} lost");
        }
    }

    #[test]
    fn a_band_off_its_screen_or_empty_is_never_taken_for_lost() {
        let screen = (0, 0, 2560, 1440);
        // The band still holds the place of a screen that is going (a display change under way).
        assert!(!work_area_lost(
            (-2560, 0, 0, 43),
            Edge::Top,
            screen,
            screen
        ));
        // A band of no thickness reserves nothing.
        assert!(!work_area_lost((0, 0, 2560, 0), Edge::Top, screen, screen));
        assert!(!work_area_lost(
            (2560, 43, 2560, 1382),
            Edge::Right,
            screen,
            screen
        ));
    }

    #[test]
    fn the_watch_registers_a_lost_band_after_it_settled_and_gives_up_after_three_attempts() {
        let t0 = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let mut watch = WorkAreaWatch::default();
        // A band just registered is left to settle, lost or not.
        watch.registered(t0);
        assert!(!watch.wants_look(t0 + s(2)));
        assert_eq!(watch.look(true, t0 + s(2)), WatchStep::Nothing);
        // In place: nothing.
        assert_eq!(watch.look(false, t0 + s(6)), WatchStep::Nothing);
        // Lost: registered, then not looked at while it settles.
        assert_eq!(watch.look(true, t0 + s(8)), WatchStep::Register);
        assert_eq!(watch.look(true, t0 + s(10)), WatchStep::Nothing);
        // Still lost after each settle: two more attempts, then one give-up and silence.
        assert_eq!(watch.look(true, t0 + s(13)), WatchStep::Register);
        assert_eq!(watch.look(true, t0 + s(18)), WatchStep::Register);
        assert_eq!(watch.look(true, t0 + s(23)), WatchStep::GiveUp);
        assert!(!watch.wants_look(t0 + s(25)));
        assert_eq!(watch.look(true, t0 + s(25)), WatchStep::Nothing);
        assert_eq!(watch.look(true, t0 + s(600)), WatchStep::Nothing);
        // Explorer or the displays change: it starts afresh, after a settle.
        watch.rearm(t0 + s(700));
        assert_eq!(watch.look(true, t0 + s(702)), WatchStep::Nothing);
        assert_eq!(watch.look(true, t0 + s(705)), WatchStep::Register);
    }

    #[test]
    fn the_watch_counts_from_zero_only_once_the_band_stayed_in_place() {
        let t0 = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        // A band lost now and then (Explorer restarted twice): each loss is repaired.
        let mut watch = WorkAreaWatch::default();
        for round in 0..5 {
            let at = t0 + s(round * 120);
            assert_eq!(watch.look(true, at), WatchStep::Register, "round {round}");
            assert_eq!(watch.look(false, at + s(6)), WatchStep::Nothing);
            assert_eq!(watch.look(false, at + s(61)), WatchStep::Nothing);
        }
        // A band that comes back and is lost again within the minute keeps counting: it ends in
        // a give-up, not one registration every few seconds for ever.
        let mut fought = WorkAreaWatch::default();
        let mut at = t0;
        for _ in 0..WORK_AREA_ATTEMPTS {
            assert_eq!(fought.look(true, at), WatchStep::Register);
            assert_eq!(fought.look(false, at + s(6)), WatchStep::Nothing);
            at += s(8);
        }
        assert_eq!(fought.look(true, at), WatchStep::GiveUp);
    }

    #[test]
    fn a_band_registered_without_explorer_registers_again_on_any_broadcast() {
        let t0 = std::time::Instant::now();
        // Registered before Explorer's tray existed (a session start): nothing to compare with.
        let mut mark = TrayMark::default().registered(None);
        assert!(mark.taskbar_created(tray(0x10, 100), t0));
        // Never registered at all: the same.
        assert!(TrayMark::default().taskbar_created(tray(0x10, 100), t0));
        // A registration on another tray ends a grace under way.
        let mut graced = TrayMark::default().registered(tray(0x10, 100));
        assert!(graced.taskbar_created(tray(0x20, 200), t0));
        let other = graced.registered(tray(0x30, 300));
        assert_eq!(other.grace_until, None);
        assert_eq!(
            graced.registered(tray(0x20, 200)).grace_until,
            graced.grace_until
        );
    }

    /// A hidden window of this test, popup style, never shown.
    fn hidden_window() -> HWND {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOPMOST, WS_POPUP,
        };
        use windows::core::w;
        // SAFETY: a window of this test, destroyed by `destroy`.
        unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST,
                w!("STATIC"),
                w!("native test"),
                WS_POPUP,
                0,
                0,
                400,
                300,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a hidden window")
    }

    fn destroy(window: HWND) {
        // SAFETY: the window created by `hidden_window`.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(window) };
    }

    /// Whether the window has an update region waiting for a paint.
    fn has_update_region(window: HWND) -> bool {
        use windows::Win32::Graphics::Gdi::GetUpdateRect;
        let mut rect = RECT::default();
        // SAFETY: a read of the window of this test, on its own thread.
        unsafe { GetUpdateRect(window, Some(&mut rect), false) }.as_bool()
    }

    /// The layered attributes of a hidden window leave an update region that `ValidateRect` (all
    /// GPUI does on `WM_PAINT`) cannot clear: it would come back thousands of times a second. The
    /// other restyling of the host (frame, popup style, region, DWM attributes) was
    /// measured not to leave one.
    #[test]
    fn layered_attributes_of_a_hidden_window_leave_no_update_region_once_settled() {
        use windows::Win32::Foundation::COLORREF;
        use windows::Win32::UI::WindowsAndMessaging::{
            LWA_ALPHA, SetLayeredWindowAttributes, WS_EX_LAYERED,
        };
        let window = hidden_window();
        // SAFETY: the window created above.
        unsafe {
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
            SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
            let _ = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA);
        }
        settle_hidden(window.0 as isize);
        assert!(
            !has_update_region(window),
            "the hidden window waits for a paint"
        );
        destroy(window);
    }

    /// A surface hidden by `presence` still follows the pointer, and `update_click_through` toggles
    /// `WS_EX_TRANSPARENT` with `SWP_FRAMECHANGED` on it: on a layered window that is settled, this
    /// leaves no update region, which is why that path needs no `settle_hidden`.
    #[test]
    fn click_through_toggle_of_a_hidden_surface_leaves_no_update_region() {
        use windows::Win32::Foundation::COLORREF;
        use windows::Win32::UI::WindowsAndMessaging::{
            LWA_ALPHA, SetLayeredWindowAttributes, WS_EX_LAYERED,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
            WS_EX_TRANSPARENT,
        };
        let window = hidden_window();
        // SAFETY: the window created above.
        unsafe {
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
            SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
            let _ = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA);
        }
        settle_hidden(window.0 as isize);
        for transparent in [true, false, true] {
            // SAFETY: the window created above.
            unsafe {
                let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
                let flag = WS_EX_TRANSPARENT.0 as isize;
                SetWindowLongPtrW(
                    window,
                    GWL_EXSTYLE,
                    if transparent {
                        style | flag
                    } else {
                        style & !flag
                    },
                );
                let _ = SetWindowPos(
                    window,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            assert!(
                !has_update_region(window),
                "click-through {transparent}: the hidden window waits for a paint"
            );
        }
        destroy(window);
    }
}
