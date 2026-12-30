//! A surface yields the Z-order to the borderless full screen of its screen (the Bar
//! too): the window stays visible and keeps its state; only the
//! `HWND_BOTTOM` / `HWND_TOPMOST` transitions are applied, on a `foreground` signal.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, HWND_BOTTOM, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
    IsZoomed, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, WS_CAPTION, WS_EX_TOPMOST,
    WS_MAXIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
};

const TOLERANCE_PX: u32 = 2;

fn same_rect(left: RECT, right: RECT) -> bool {
    left.left.abs_diff(right.left) <= TOLERANCE_PX
        && left.top.abs_diff(right.top) <= TOLERANCE_PX
        && left.right.abs_diff(right.right) <= TOLERANCE_PX
        && left.bottom.abs_diff(right.bottom) <= TOLERANCE_PX
}

/// Why a foreground window is not a borderless full-screen window: diagnostic log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// Window closed, invisible or minimized.
    Hidden,
    /// The shell's desktop: frameless and the size of a lone monitor, it is no full screen.
    Desktop,
    /// DWM frame or unreadable screen.
    Unreadable,
    /// Not the size of the monitor.
    Size,
    /// The size of the monitor, but neither on it, nor on the origin of its work area, nor (without
    /// a frame) simply offset by less than a quarter of the screen.
    Position,
    /// Ordinary maximization (classic frame) on a screen without a reservation.
    Maximized,
}

impl Rejection {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Hidden => "window hidden or minimized",
            Self::Desktop => "the shell's desktop",
            Self::Unreadable => "unreadable frame or monitor",
            Self::Size => "size differs from the monitor",
            Self::Position => "monitor-sized but offset too far",
            Self::Maximized => "ordinary maximize on a monitor without a reserved area",
        }
    }
}

/// Geometry read from a window and its screen, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub frame: RECT,
    pub monitor: RECT,
    pub work_area: RECT,
    pub maximized: bool,
    pub framed: bool,
}

/// Maximum share of the screen by which a frameless full screen may be offset (by reservations, or
/// a game that reads a work area from another instant) while still being recognized and realigned.
const MAX_OFFSET_DIVISOR: i32 = 4;

fn width(rect: RECT) -> i32 {
    rect.right - rect.left
}

fn height(rect: RECT) -> i32 {
    rect.bottom - rect.top
}

impl Geometry {
    /// Two edges within the tolerance: the size is within double.
    fn monitor_sized(&self) -> bool {
        width(self.frame).abs_diff(width(self.monitor)) <= 2 * TOLERANCE_PX
            && height(self.frame).abs_diff(height(self.monitor)) <= 2 * TOLERANCE_PX
    }

    /// Covers the whole work area: set on the monitor, or on the origin of the work area when
    /// a Bar reserves an edge (Rocket League at 0,34 under a 34 px Bar).
    fn covers_work_area(&self) -> bool {
        let tolerance = TOLERANCE_PX as i32;
        self.frame.left <= self.work_area.left + tolerance
            && self.frame.top <= self.work_area.top + tolerance
            && self.frame.right >= self.work_area.right - tolerance
            && self.frame.bottom >= self.work_area.bottom - tolerance
    }

    /// Offset from the frame's origin to the monitor's.
    fn offset(&self) -> (i32, i32) {
        (
            self.monitor.left - self.frame.left,
            self.monitor.top - self.frame.top,
        )
    }

    /// Frameless, not maximized, pushed toward the inside of the screen on a single axis, by less
    /// than a quarter of the screen: the shape of the offset that reservations at the top or left
    /// impose.
    fn slightly_offset_frameless(&self) -> bool {
        let (dx, dy) = self.offset();
        let (pushed_x, pushed_y) = (-dx, -dy);
        let still = |delta: i32| delta.unsigned_abs() <= TOLERANCE_PX;
        let pushed = |delta: i32, extent: i32| (0..=extent / MAX_OFFSET_DIVISOR).contains(&delta);
        !self.framed
            && !self.maximized
            && ((still(pushed_x) && pushed(pushed_y, height(self.monitor)))
                || (still(pushed_y) && pushed(pushed_x, width(self.monitor))))
    }

    /// Borderless windowed full screen: the window has the size of the monitor, and covers it,
    /// covers its work area, or (without a frame) is only offset from it by one band. A classic
    /// maximization only covers the work area; if this equals the monitor (no reservation), a
    /// maximized window that keeps its frame is not a full screen, whereas a frameless maximized
    /// game is one.
    pub fn classify(&self) -> Result<(), Rejection> {
        if !self.monitor_sized() {
            return Err(Rejection::Size);
        }
        if !self.covers_work_area() && !self.slightly_offset_frameless() {
            return Err(Rejection::Position);
        }
        if self.maximized && self.framed && same_rect(self.work_area, self.monitor) {
            return Err(Rejection::Maximized);
        }
        Ok(())
    }

    /// Offset that brings back to the origin of its monitor a frameless, non-maximized full screen
    /// that is not there: Rocket League sits on the origin of the work area, under the
    /// Bar, at the monitor's size; the Bar's band then stays outside the game and its bottom leaves
    /// the screen. The reservation itself is never modified (299: captures).
    pub fn origin_correction(&self) -> Option<(i32, i32)> {
        let (dx, dy) = self.offset();
        let moved = dx.unsigned_abs() > TOLERANCE_PX || dy.unsigned_abs() > TOLERANCE_PX;
        (moved && self.slightly_offset_frameless() && self.classify().is_ok()).then_some((dx, dy))
    }
}

/// Classic window frame: full title bar or resizable border.
pub fn has_frame(style: u32) -> bool {
    style & WS_CAPTION.0 == WS_CAPTION.0 || style & WS_THICKFRAME.0 != 0
}

/// Window controls: a system menu or a maximize box, which a desktop window keeps even when it
/// draws its own title bar.
fn has_window_controls(style: u32) -> bool {
    style & (WS_SYSMENU.0 | WS_MAXIMIZEBOX.0) != 0
}

/// Whether a window counts as framed for [`Geometry::classify`]: a classic frame, or, once
/// maximized, its window controls. A maximized Chrome drops its caption and thick frame
/// (style 0x170b0000) but keeps its system menu and maximize box: it is an ordinary maximized
/// window, not a game, even on a monitor with no reserved area. A borderless game, maximized or
/// not, carries neither.
pub fn counts_as_framed(style: u32, maximized: bool) -> bool {
    has_frame(style) || (maximized && has_window_controls(style))
}

/// Window classes of the shell's desktop: `Progman`, and the `WorkerW` that hosts the icons once
/// the wallpaper animates or after Win+D.
fn is_desktop_class(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW")
}

/// The shell's desktop window, which takes the foreground when only the desktop is shown.
///
/// # Safety
/// Win32 state reads on `window`.
unsafe fn is_shell_desktop(window: HWND) -> bool {
    if unsafe { GetShellWindow() } == window {
        return true;
    }
    let mut class = [0u16; 16];
    let length = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
    is_desktop_class(&String::from_utf16_lossy(&class[..length]))
}

/// Borderless windowed full screen detected: screen and geometry read.
#[derive(Clone, Copy, Debug)]
pub struct Detected {
    pub monitor: HMONITOR,
    pub geometry: Geometry,
}

/// Examines `hwnd`: visible borderless full screen (its screen and its geometry), or the reason for
/// the refusal and the geometry read when it could be read.
pub fn examine(hwnd: isize) -> Result<Detected, (Rejection, Option<Geometry>)> {
    let window = HWND(hwnd as *mut _);
    // SAFETY: Win32 state reads on local structures.
    unsafe {
        if window.is_invalid()
            || !IsWindow(Some(window)).as_bool()
            || !IsWindowVisible(window).as_bool()
            || IsIconic(window).as_bool()
        {
            return Err((Rejection::Hidden, None));
        }
        if is_shell_desktop(window) {
            return Err((Rejection::Desktop, None));
        }
        let mut frame = RECT::default();
        if DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut frame).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            return Err((Rejection::Unreadable, None));
        }
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if monitor.is_invalid() || !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err((Rejection::Unreadable, None));
        }
        let maximized = IsZoomed(window).as_bool();
        let geometry = Geometry {
            frame,
            monitor: info.rcMonitor,
            work_area: info.rcWork,
            maximized,
            framed: counts_as_framed(GetWindowLongPtrW(window, GWL_STYLE) as u32, maximized),
        };
        match geometry.classify() {
            Ok(()) => Ok(Detected { monitor, geometry }),
            Err(rejection) => Err((rejection, Some(geometry))),
        }
    }
}

/// Is `hwnd`, right now, a visible borderless full screen? Returns its screen and its geometry.
pub fn window_fullscreen(hwnd: isize) -> Option<Detected> {
    examine(hwnd).ok()
}

/// Verdict on the foreground window.
#[derive(Clone, Copy, Debug)]
pub enum Foreground {
    /// No window, or a window of the host.
    None,
    Fullscreen(isize, Detected),
    Rejected(isize, Rejection, Option<Geometry>),
}

/// Foreground window of another process: borderless full screen, or the reason for the refusal.
pub fn foreground_verdict() -> Foreground {
    // SAFETY: Win32 state reads.
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_invalid() {
        return Foreground::None;
    }
    let mut pid = 0;
    // SAFETY: Win32 state read into a local variable.
    unsafe { GetWindowThreadProcessId(foreground, Some(&mut pid)) };
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return Foreground::None;
    }
    let hwnd = foreground.0 as isize;
    match examine(hwnd) {
        Ok(detected) => Foreground::Fullscreen(hwnd, detected),
        Err((rejection, examined)) => Foreground::Rejected(hwnd, rejection, examined),
    }
}

/// A refusal deserves a log line: the window covers at least half of its screen, or
/// has no classic frame. Ordinary windows do not clutter it.
pub fn worth_logging(geometry: &Geometry) -> bool {
    let area = |rect: RECT| i64::from(width(rect).max(0)) * i64::from(height(rect).max(0));
    let large = area(geometry.frame) * 2 >= area(geometry.monitor);
    large && (!geometry.framed || geometry.monitor_sized())
}

/// Rectangle readable for the log.
pub fn show_rect(rect: RECT) -> String {
    format!("{},{}-{},{}", rect.left, rect.top, rect.right, rect.bottom)
}

/// Screen of the foreground window; `None` without a window or for an empty window
/// (`ForegroundStaging` during an Alt+Tab), which occupies no screen.
pub fn foreground_monitor() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    // SAFETY: Win32 state reads on local structures.
    unsafe {
        let foreground = GetForegroundWindow();
        let mut rect = RECT::default();
        if foreground.is_invalid()
            || GetWindowRect(foreground, &mut rect).is_err()
            || rect.right <= rect.left
            || rect.bottom <= rect.top
        {
            return None;
        }
        Some(MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST).0 as isize)
    }
}

/// Whether a borderless full screen of another process is in front on the screen `bounds` (left,
/// top, right, bottom, physical pixels): the first ordinary window that shows on that screen, from
/// the top of the order, is a full screen of exactly that screen (the veil of `Select on
/// desktop` never covers it). The topmost windows (the shell, the editor's column), the
/// windows of this process, hidden, minimized and cloaked ones are passed over.
pub fn fullscreen_in_front_on(bounds: (i32, i32, i32, i32)) -> bool {
    use windows::Win32::Graphics::Dwm::DWMWA_CLOAKED;
    use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetTopWindow, GetWindow};
    let (left, top, right, bottom) = bounds;
    // SAFETY: Win32 state reads by handle, on local structures; a window that goes meanwhile ends
    // the walk or fails its reads.
    unsafe {
        let own = GetCurrentProcessId();
        let mut at = GetTopWindow(None).ok();
        while let Some(window) = at {
            at = GetWindow(window, GW_HWNDNEXT).ok();
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
            if !IsWindowVisible(window).as_bool()
                || IsIconic(window).as_bool()
                || style & WS_EX_TOPMOST.0 != 0
            {
                continue;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            if pid == own || cloaked != 0 {
                continue;
            }
            let mut frame = RECT::default();
            if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(window, &mut frame).is_err()
                || frame.left >= right
                || frame.right <= left
                || frame.top >= bottom
                || frame.bottom <= top
            {
                continue;
            }
            // The first ordinary window of that screen decides.
            return examine(window.0 as isize).is_ok_and(|detected| {
                let monitor = detected.geometry.monitor;
                (monitor.left, monitor.top, monitor.right, monitor.bottom) == bounds
            });
        }
    }
    false
}

/// Process of a window.
pub fn process_of(hwnd: isize) -> u32 {
    let mut pid = 0;
    // SAFETY: Win32 state read into a local variable.
    unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid)) };
    pid
}

/// Brings back to the origin of its monitor a full screen offset by a reservation
/// ([`origin_correction`]): move only, asynchronous (a busy game does not block the host), without
/// activation or Z-order change. Returns the offset applied.
pub fn align_to_monitor(hwnd: isize, detected: &Detected) -> Option<(i32, i32)> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SWP_ASYNCWINDOWPOS, SWP_NOOWNERZORDER, SWP_NOZORDER,
    };
    let (dx, dy) = detected.geometry.origin_correction()?;
    let window = HWND(hwnd as *mut _);
    let mut rect = RECT::default();
    // SAFETY: reading the rectangle then moving the window only, without activation.
    unsafe {
        GetWindowRect(window, &mut rect).ok()?;
        SetWindowPos(
            window,
            None,
            rect.left + dx,
            rect.top + dy,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
        .ok()?;
    }
    Some((dx, dy))
}

/// Foreground window, for the decision log: handle, class, process, frame and
/// maximization.
pub fn describe_foreground() -> String {
    // SAFETY: Win32 state reads on local structures.
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_invalid() {
            return "no foreground window".to_owned();
        }
        let mut pid = 0;
        GetWindowThreadProcessId(foreground, Some(&mut pid));
        let mut class = [0u16; 128];
        let length = GetClassNameW(foreground, &mut class).max(0) as usize;
        let mut frame = RECT::default();
        let _ = DwmGetWindowAttribute(
            foreground,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut frame).cast(),
            std::mem::size_of::<RECT>() as u32,
        );
        let style = GetWindowLongPtrW(foreground, GWL_STYLE) as u32;
        format!(
            "window {:#x} [{}] pid {pid}, frame {},{}-{},{}{}, style {style:#x}{}",
            foreground.0 as usize,
            String::from_utf16_lossy(&class[..length]),
            frame.left,
            frame.top,
            frame.right,
            frame.bottom,
            if IsZoomed(foreground).as_bool() {
                ", maximized"
            } else {
                ""
            },
            if counts_as_framed(style, IsZoomed(foreground).as_bool()) {
                ""
            } else {
                " frameless"
            }
        )
    }
}

/// How an uncovered surface had lost the foreground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// Its topmost style was removed (another window moved it, or a resume signal was missed).
    Topmost,
    /// Still styled topmost, but ranked under this ordinary window of another process: Windows
    /// sometimes splits the topmost band and leaves the flag alone.
    Buried(isize),
}

/// An uncovered, visible surface that lost the foreground takes it again. Returns how it had lost
/// it.
pub fn ensure_topmost(hwnd: isize) -> Option<Lost> {
    let window = HWND(hwnd as *mut _);
    // SAFETY: state reads of our window.
    let (visible, style) = unsafe {
        (
            IsWindowVisible(window).as_bool(),
            GetWindowLongPtrW(window, GWL_EXSTYLE) as u32,
        )
    };
    if !visible {
        return None;
    }
    let lost = if style & WS_EX_TOPMOST.0 == 0 {
        Lost::Topmost
    } else {
        Lost::Buried(ordinary_window_above(hwnd)?)
    };
    yield_to_fullscreen(hwnd, false);
    Some(lost)
}

/// What the Z-order walk needs to know of a window ranked above a surface.
#[derive(Clone, Copy, Debug)]
struct Above {
    visible: bool,
    topmost: bool,
    foreign: bool,
}

impl Above {
    /// An ordinary window of another process: it has no business above a topmost surface.
    fn ordinary(self) -> bool {
        self.visible && !self.topmost && self.foreign
    }
}

/// Bound of the walk: the topmost band holds a few dozen windows, hidden ones included.
const MAX_ABOVE: usize = 1_024;

/// First visible, non-topmost window of another process ranked above `hwnd`. The walk stops at the
/// top of the Z-order: only the topmost band is crossed when everything is in order.
pub fn ordinary_window_above(hwnd: isize) -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDPREV, GetWindow};
    // SAFETY: process id read, no side effect.
    let own = unsafe { GetCurrentProcessId() };
    let mut at = HWND(hwnd as *mut _);
    let above = std::iter::from_fn(|| {
        // SAFETY: Z-order walk from a live HWND; a failure (top reached) ends it.
        at = unsafe { GetWindow(at, GW_HWNDPREV) }.ok()?;
        // SAFETY: state reads of a window that may vanish meanwhile: they then read as hidden.
        let facts = unsafe {
            Above {
                visible: IsWindowVisible(at).as_bool(),
                topmost: GetWindowLongPtrW(at, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0,
                foreign: process_of(at.0 as isize) != own,
            }
        };
        Some((at.0 as isize, facts))
    });
    first_ordinary(above.take(MAX_ABOVE))
}

fn first_ordinary(above: impl IntoIterator<Item = (isize, Above)>) -> Option<isize> {
    above
        .into_iter()
        .find(|(_, facts)| facts.ordinary())
        .map(|(window, _)| window)
}

/// A covered, visible surface found topmost again (raised behind its back) yields once more.
/// Returns `true` if it had been raised.
pub fn ensure_yielded(hwnd: isize) -> bool {
    let window = HWND(hwnd as *mut _);
    // SAFETY: state reads of our own window.
    let (visible, style) = unsafe {
        (
            IsWindowVisible(window).as_bool(),
            GetWindowLongPtrW(window, GWL_EXSTYLE) as u32,
        )
    };
    if !visible || style & WS_EX_TOPMOST.0 == 0 {
        return false;
    }
    yield_to_fullscreen(hwnd, true);
    true
}

/// Screen of a host window.
pub fn monitor_of(hwnd: isize) -> HMONITOR {
    // SAFETY: reading the monitor of our window.
    unsafe { MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST) }
}

/// Yields (`HWND_BOTTOM`) or takes back (`HWND_TOPMOST`) the foreground, without moving the window
/// nor touching a Bar's reservation; thumbnails close when yielding. A surface that sits
/// under the windows by choice (a Dock windows can cover) takes back its place just above the
/// desktop instead, never the topmost band.
pub fn yield_to_fullscreen(hwnd: isize, covered: bool) {
    if !covered && crate::foreground::is_under(hwnd) {
        crate::native::yielding(hwnd, || {
            crate::native::seat_under_the_windows(hwnd, crate::foreground::is_under)
        });
        return;
    }
    let after = if covered { HWND_BOTTOM } else { HWND_TOPMOST };
    let place = || {
        // SAFETY: Z-order only of our window, without moving or activating it.
        let _ = crate::native::yielding(hwnd, || unsafe {
            SetWindowPos(
                HWND(hwnd as *mut _),
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        });
    };
    place();
    if !covered && !crate::native::is_topmost(hwnd) {
        // Windows keeps a window out of the band while one it owns sits in it without its owner.
        let released = crate::native::release_stray_topmost_owned(hwnd);
        place();
        eprintln!(
            "[loof-gpui-host] surface {hwnd:#x} refused the topmost band; {released} owned \
             window(s) taken out of it, {}",
            if crate::native::is_topmost(hwnd) {
                "back in the band"
            } else {
                "still out of it"
            }
        );
    }
    if covered {
        crate::preview::hide();
    } else {
        // A Bar that comes back to the top of the band went over the Dock of its edge.
        crate::seating::keep_docks_above_bars();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test shortcut for [`Geometry::classify`].
    fn looks_borderless(
        frame: RECT,
        monitor: RECT,
        work_area: RECT,
        maximized: bool,
        framed: bool,
    ) -> bool {
        Geometry {
            frame,
            monitor,
            work_area,
            maximized,
            framed,
        }
        .classify()
        .is_ok()
    }

    /// Test shortcut for [`Geometry::origin_correction`].
    fn origin_correction(
        frame: RECT,
        monitor: RECT,
        work_area: RECT,
        maximized: bool,
        framed: bool,
    ) -> Option<(i32, i32)> {
        Geometry {
            frame,
            monitor,
            work_area,
            maximized,
            framed,
        }
        .origin_correction()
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
    fn borderless_covers_the_monitor_but_a_maximized_window_only_the_work_area() {
        let monitor = rect(0, 0, 1920, 1080);
        let work = rect(0, 0, 1920, 1040);
        assert!(looks_borderless(
            rect(0, 0, 1920, 1080),
            monitor,
            work,
            false,
            false
        ));
        assert!(looks_borderless(
            rect(1, -1, 1921, 1082),
            monitor,
            work,
            false,
            false
        ));
        assert!(!looks_borderless(
            rect(0, 0, 1920, 1040),
            monitor,
            work,
            true,
            true
        ));
        // Work area equal to the monitor: a maximized window with its frame is not a full
        // screen; frameless (a game marked maximized), it is.
        assert!(!looks_borderless(monitor, monitor, monitor, true, true));
        assert!(looks_borderless(monitor, monitor, monitor, true, false));
        assert!(looks_borderless(monitor, monitor, monitor, false, false));
        // A game marked maximized that overflows a reduced work area is still recognized.
        assert!(looks_borderless(monitor, monitor, work, true, true));
    }

    #[test]
    fn a_maximized_chrome_on_a_monitor_without_reservation_is_no_full_screen() {
        // Chrome maximized: no caption nor thick frame, but a system menu and a maximize box.
        const CHROME_MAXIMIZED: u32 = 0x170b_0000;
        assert!(!has_frame(CHROME_MAXIMIZED));
        assert!(counts_as_framed(CHROME_MAXIMIZED, true));
        let monitor = rect(0, 0, 2560, 1440);
        let chrome = Geometry {
            frame: monitor,
            monitor,
            work_area: monitor,
            maximized: true,
            framed: counts_as_framed(CHROME_MAXIMIZED, true),
        };
        assert_eq!(chrome.classify(), Err(Rejection::Maximized));
        // A borderless game (WS_POPUP | WS_VISIBLE), zoomed or not, stays recognized.
        const GAME: u32 = 0x9000_0000;
        for maximized in [false, true] {
            let game = Geometry {
                frame: monitor,
                monitor,
                work_area: monitor,
                maximized,
                framed: counts_as_framed(GAME, maximized),
            };
            assert_eq!(game.classify(), Ok(()));
        }
        // Not zoomed, window controls alone do not make a frame: a borderless game keeping its
        // system menu is still a full screen.
        assert!(!counts_as_framed(GAME | WS_SYSMENU.0, false));
    }

    /// Case found in `ui-host.log`: Rocket League in borderless windowed full screen
    /// on a 2560 × 1440 screen whose Bar reserves 34 px at the top and the Dock 48 px at the
    /// bottom. The game sits at the origin of the work area, at the monitor's size: frame
    /// 0,34-2560,1474.
    #[test]
    fn a_borderless_game_offset_by_a_reserved_bar_still_covers_the_screen() {
        let monitor = rect(0, 0, 2560, 1440);
        let work = rect(0, 34, 2560, 1392);
        let game = rect(0, 34, 2560, 1474);
        assert!(looks_borderless(game, monitor, work, false, false));
        assert!(looks_borderless(game, monitor, work, true, false));
        // Bar on the left or right: same offset on the other axis.
        let work = rect(48, 0, 2560, 1440);
        assert!(looks_borderless(
            rect(48, 0, 2608, 1440),
            monitor,
            work,
            false,
            false
        ));
        // An ordinary maximized window stays on the work area, smaller than the monitor.
        let work = rect(0, 34, 2560, 1392);
        assert!(!looks_borderless(work, monitor, work, true, true));
        // The monitor's size but moved off the work area: not a full screen.
        assert!(!looks_borderless(
            rect(400, 300, 2960, 1740),
            monitor,
            work,
            false,
            false
        ));
        // Smaller than the monitor, even set on the work area: not a full screen.
        assert!(!looks_borderless(
            rect(0, 34, 2560, 1430),
            monitor,
            work,
            false,
            false
        ));
    }

    /// The game set on the origin of the work area is brought back to the monitor's: it then covers
    /// the Bar's band and the Dock, without the reservation changing.
    #[test]
    fn a_game_offset_by_the_work_area_is_moved_back_to_the_monitor_origin() {
        let monitor = rect(0, 0, 2560, 1440);
        let work = rect(0, 34, 2560, 1392);
        let game = rect(0, 34, 2560, 1474);
        assert_eq!(
            origin_correction(game, monitor, work, false, false),
            Some((0, -34))
        );
        // Bar on the left, second screen to the right of the first.
        let monitor = rect(2560, 0, 5120, 1440);
        let work = rect(2608, 0, 5120, 1440);
        assert_eq!(
            origin_correction(rect(2608, 0, 5168, 1440), monitor, work, false, false),
            Some((-48, 0))
        );
    }

    #[test]
    fn only_a_frameless_monitor_sized_window_at_the_work_area_origin_is_moved() {
        let monitor = rect(0, 0, 2560, 1440);
        let work = rect(0, 34, 2560, 1392);
        let game = rect(0, 34, 2560, 1474);
        // Already on the monitor's origin: nothing to do.
        assert_eq!(
            origin_correction(monitor, monitor, work, false, false),
            None
        );
        // No reservation: the work area is the monitor.
        assert_eq!(
            origin_correction(monitor, monitor, monitor, false, false),
            None
        );
        // Maximized window or with a frame: never moved.
        assert_eq!(origin_correction(game, monitor, work, true, false), None);
        assert_eq!(origin_correction(game, monitor, work, false, true), None);
        // Size different from the monitor (ordinary window on the work area): never moved.
        assert_eq!(origin_correction(work, monitor, work, false, false), None);
        // Offset on both axes or by more than a quarter of the screen: this is no longer the shape
        // of a reservation, nor a full screen.
        for frame in [rect(10, 20, 2570, 1460), rect(0, 400, 2560, 1840)] {
            assert_eq!(origin_correction(frame, monitor, work, false, false), None);
            assert!(!looks_borderless(frame, monitor, work, false, false));
        }
        // Moved up above the screen: it covers the work area (full screen), but is not
        // moved, a reservation never pushes outward.
        let above = rect(0, -40, 2560, 1400);
        assert!(looks_borderless(above, monitor, work, false, false));
        assert_eq!(origin_correction(above, monitor, work, false, false), None);
    }

    /// Capture of October 6, 10:40: the frameless game moved down by two bands (0,68) while the
    /// work area starts at 34. It is still recognized and moves up by 68 px; with a classic frame,
    /// such a window is neither recognized nor moved.
    #[test]
    fn a_frameless_game_pushed_below_the_work_area_origin_is_still_recognised() {
        let monitor = rect(0, 0, 2560, 1440);
        let work = rect(0, 34, 2560, 1392);
        let game = rect(0, 68, 2560, 1508);
        assert!(looks_borderless(game, monitor, work, false, false));
        assert_eq!(
            origin_correction(game, monitor, work, false, false),
            Some((0, -68))
        );
        assert!(!looks_borderless(game, monitor, work, false, true));
        assert_eq!(origin_correction(game, monitor, work, false, true), None);
        // Same offset on a screen without a reservation (floating Bar): recognized and moved up.
        assert_eq!(
            origin_correction(game, monitor, monitor, false, false),
            Some((0, -68))
        );
    }

    #[test]
    fn only_an_ordinary_foreign_window_above_buries_a_surface() {
        let above = |visible, topmost, foreign| Above {
            visible,
            topmost,
            foreign,
        };
        // The topmost band in order: hidden windows, other topmost windows, our own popups.
        let band = [
            (1, above(false, false, true)),
            (2, above(true, true, true)),
            (3, above(true, false, false)),
        ];
        assert_eq!(first_ordinary(band), None);
        // The band split under ordinary windows: the first one is named.
        let split = [
            (1, above(true, true, true)),
            (4, above(true, false, true)),
            (5, above(true, false, true)),
        ];
        assert_eq!(first_ordinary(split), Some(4));
    }

    #[test]
    fn rejections_are_named_for_the_diagnostic_log() {
        let monitor = rect(0, 0, 2560, 1440);
        let work = rect(0, 34, 2560, 1392);
        let geometry = |frame, maximized, framed| Geometry {
            frame,
            monitor,
            work_area: work,
            maximized,
            framed,
        };
        assert_eq!(
            geometry(rect(0, 34, 2560, 1392), true, true).classify(),
            Err(Rejection::Size)
        );
        assert_eq!(
            geometry(rect(0, 68, 2560, 1508), false, true).classify(),
            Err(Rejection::Position)
        );
        assert_eq!(
            Geometry {
                work_area: monitor,
                ..geometry(monitor, true, true)
            }
            .classify(),
            Err(Rejection::Maximized)
        );
        // An ordinary window does not clutter the log; a large borderless frame does.
        assert!(!worth_logging(&geometry(
            rect(100, 100, 900, 700),
            false,
            true
        )));
        assert!(!worth_logging(&geometry(
            rect(0, 34, 2560, 1392),
            true,
            true
        )));
        assert!(worth_logging(&geometry(
            rect(0, 34, 2560, 1430),
            false,
            false
        )));
    }

    /// Laptop with a single screen: only the desktop shown, its `Progman` or `WorkerW` window holds
    /// the foreground, frameless and the size of the monitor. Its geometry alone reads as a full
    /// screen, so the class decides.
    #[test]
    fn the_shell_desktop_is_never_a_full_screen() {
        let monitor = rect(0, 0, 1920, 1080);
        assert!(looks_borderless(monitor, monitor, monitor, false, false));
        assert!(is_desktop_class("Progman"));
        assert!(is_desktop_class("WorkerW"));
        assert!(!is_desktop_class("UnrealWindow"));
        assert!(!is_desktop_class("Chrome_WidgetWin_1"));
    }

    #[test]
    fn a_classic_frame_has_a_caption_or_a_resizable_border() {
        assert!(has_frame((WS_CAPTION | WS_THICKFRAME).0));
        assert!(has_frame(WS_CAPTION.0));
        assert!(has_frame(WS_THICKFRAME.0));
        // `WS_POPUP` of a borderless game; `WS_BORDER` alone is only half of `WS_CAPTION`.
        assert!(!has_frame(0x8000_0000));
        assert!(!has_frame(0x0080_0000));
    }
}
