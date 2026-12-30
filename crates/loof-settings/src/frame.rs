//! The frame of the one window that is both Carve (compact) and Settings (full).
//!
//! Carve is the compact mode of Settings: the same `HWND`, the same GPUI window and the same
//! [`Shell`](crate::app::Shell) entity switch live between
//!
//! - **compact**: a borderless popup (`WS_POPUP`), rounded corners, topmost, shown without
//!   activation, resizable by its edges. It stays an application window (`WS_EX_APPWINDOW`), like the
//!   full one: the Dock lists it in both forms, so its `-` minimizes it and the Dock brings it back
//!   (owner's review, 2026-11-06). A tool window would also hide the switch to `Full` from
//!   the shell: no `EVENT_OBJECT_SHOW` is sent when only the styles change;
//! - **full**: the window GPUI created for Settings (system title bar, resizable, minimizable,
//!   `WS_EX_APPWINDOW`, not topmost), on the taskbar and in Alt+Tab.
//!
//! Nothing is recreated, so the route, the drafts and the focus stay where they are. This module is
//! the Win32 part of the switch ([`Frame::apply`]); the entity's mode and the render branch are in
//! `app.rs`.
//!
//! Rules the spike measured:
//!
//! - the switch runs in a task, **outside any borrow of the GPUI application**: `SetWindowPos`
//!   sends `WM_SIZE` to GPUI synchronously, and GPUI's resize callback borrows the application;
//! - GPUI's `activate_window` is **never** called on this window: on a window created hidden it
//!   first replays the creation placement over the compact frame, and it injects an Alt press with
//!   `SendInput` to take the foreground (which would steal it from a game). The foreground is taken
//!   with [`Frame::raise`], when the user asked for the window;
//! - the taskbar button stays in both forms (`ITaskbarList::AddTab`, in case a style change dropped it);
//! - a maximized full window is restored before going compact, and maximized again when it comes
//!   back ([`Frame::apply`] remembers it);
//! - GPUI fixes the window's minimum size and its frame offsets at creation. A subclass of the
//!   window ([`install_subclass`]) answers `WM_GETMINMAXINFO` for the compact size, removes the
//!   non-client frame and gives the popup its resize edges, so the compact client area is exactly
//!   the window rectangle (no flash, exact size) and GPUI is left untouched.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use gpui::Window;
use loof_ipc::system::{Anchor, Avoid};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint, MonitorFromRect, MonitorFromWindow,
    ScreenToClient,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::Shell::{DefSubclassProc, ITaskbarList, SetWindowSubclass, TaskbarList};
use windows::core::BOOL;

use crate::form_memory::{self, Placed, Saved, Screen};
use crate::ui_prefs;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetCursorPos, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT,
    HTCLOSE, HTLEFT, HTMAXBUTTON, HTMINBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible, IsZoomed, MINMAXINFO, PostMessageW,
    SET_WINDOW_POS_FLAGS, SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN,
    WM_NCLBUTTONUP, WM_SYSCOMMAND, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_MAXIMIZE, WS_MAXIMIZEBOX, WS_MINIMIZE, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_VISIBLE,
};

/// The compact form's opening size, and the size of its off-screen captures, in logical pixels: the
/// size it has the very first time, until the user resizes it ([`compact_size`]). It opens against
/// the object it edits ([`beside`]). The height holds the header (its line and the title of
/// the page) above a page of the mockup's 640; the width already holds its line (`caption`'s tests)
/// and stays above the minimum.
pub const COMPACT_SIZE: (f32, f32) = (520., 640.);
/// Carve's minimum size, in logical pixels. The compact window is resizable down to this; the width
/// keeps the two columns of the color picker whole (476 px).
pub const COMPACT_MIN: (f32, f32) = (480., 440.);
/// The space Carve leaves between itself and the object it must not cover, in logical pixels.
pub(crate) const PLACE_GAP: f32 = 12.;
/// The folded column of a Place: one line, `Placing Dock · Click an edge · Cancel` (the prototype's
/// 340 by 46), and how far down the work area of its screen it sits, as a share of its height (the
/// prototype's 106 of 612): clear of the Bars and the Docks of the top, and of the edges it asks for.
pub const FOLDED_SIZE: (f32, f32) = (340., 46.);
const FOLDED_TOP_SHARE: f32 = 0.17;
/// How long the column takes to fold and to unfold, in milliseconds (`.fold` of the prototype); the
/// curve is `cubic-bezier(.2, 0, 0, 1)`.
pub const FOLD_MS: f32 = 240.;
/// Thickness of the compact window's resize edges, in logical pixels, inside its rectangle.
const RESIZE_EDGE: f32 = 6.;
/// `SC_MOVE | HTCAPTION`: the system move loop, as if the title bar were dragged.
const SC_DRAGMOVE: usize = 0xF012;
const SC_MINIMIZE: usize = 0xF020;
const SC_MAXIMIZE: usize = 0xF030;
const SC_RESTORE: usize = 0xF120;
const SUBCLASS_ID: usize = 0x4C46_0001;

/// The two modes of the one window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Carve, the compact editor.
    Compact,
    /// Settings, the full application.
    Full,
}

/// What an entry (a right-click on a Dock or a Bar, the tray, the Launcher) says of where the compact
/// editor opens, in physical pixels of the virtual desktop. Without an anchor the pointer picks the
/// screen. Not a size: the window keeps its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    /// The point of the call: it picks the screen, and the birth grows from it.
    pub anchor: Option<Anchor>,
    /// A rectangle it must not cover: the window of the Dock or the Bar being edited.
    pub avoid: Option<Avoid>,
}

/// Whether the switch shows the window (it was hidden: created hidden, or hidden by leaving Carve).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Show {
    Keep,
    Reveal,
}

/// How a change of form is carried ([`Frame::carry`], owner's review of 23 Nov).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Carry {
    /// Nothing is played: the change is immediate.
    Still,
    /// The rectangle of the window goes from where it is to where the other form stands, step by
    /// step ([`Morph`]), while the sidebar of the full window comes in or goes out with it.
    Morph,
}

/// The time spent in Win32 by one switch, in total and step by step.
#[derive(Clone, Debug, Default)]
pub struct Timing {
    pub total_us: u64,
    pub phases: Vec<(&'static str, u64)>,
}

/// The window's frame: what a switch reads and writes, apart from the session.
#[derive(Clone, Copy)]
pub struct Frame {
    hwnd: isize,
    /// The mode the frame is in now.
    mode: Mode,
    /// The styles GPUI gave the window at creation: those of full Settings.
    full_style: isize,
    full_ex_style: isize,
    /// The rectangle the compact window had before it folded to one line ([`Frame::fold`]).
    unfolded: Option<RECT>,
}

/// The HWND of a GPUI window.
pub fn hwnd_of(window: &Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(win32)) => win32.hwnd.get(),
        _ => 0,
    }
}

impl Frame {
    /// The frame of `window`, which is in full mode (as GPUI created it), whose client area is
    /// `full_min` logical pixels at least. Subclasses the window for the size rules of both modes.
    pub fn of(window: &Window, full_min: (f32, f32)) -> Self {
        set_full_min(full_min);
        let hwnd = hwnd_of(window);
        // SAFETY: reads the styles of this process's window.
        let (full_style, full_ex_style) = unsafe {
            (
                GetWindowLongPtrW(HWND(hwnd as _), GWL_STYLE),
                GetWindowLongPtrW(HWND(hwnd as _), GWL_EXSTYLE),
            )
        };
        install_subclass(HWND(hwnd as _));
        load_geometry();
        Self {
            hwnd,
            mode: Mode::Full,
            full_style,
            full_ex_style,
            unfolded: None,
        }
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The window's rectangle now, `[left, top, right, bottom]`, physical pixels of the virtual
    /// desktop.
    pub fn rect(&self) -> Option<[i32; 4]> {
        let mut rect = RECT::default();
        // SAFETY: reads the rectangle of this process's window.
        unsafe { GetWindowRect(HWND(self.hwnd as _), &mut rect) }
            .ok()
            .map(|()| [rect.left, rect.top, rect.right, rect.bottom])
    }

    /// The window's client area now, `[left, top, right, bottom]`, physical pixels of the virtual
    /// desktop: what the compositor draws.
    pub fn client_rect(&self) -> Option<[i32; 4]> {
        let hwnd = HWND(self.hwnd as _);
        let mut client = RECT::default();
        let mut origin = POINT::default();
        // SAFETY: reads the client area of this process's window.
        unsafe {
            GetClientRect(hwnd, &mut client).ok()?;
            ClientToScreen(hwnd, &mut origin).as_bool().then_some(())?;
        }
        Some([
            origin.x,
            origin.y,
            origin.x + client.right,
            origin.y + client.bottom,
        ])
    }

    /// Asks the system to compute the window's frame again and GPUI to take the size of its client
    /// area: the frame recomputed in place, then the window one pixel narrower and back, so a
    /// `WM_SIZE` reaches GPUI even when the frame comes out the same. Outside any borrow of the
    /// application: both resizes reach GPUI at once.
    pub fn refit(&self) {
        let hwnd = HWND(self.hwnd as _);
        let Some(rect) = self.window_rect() else {
            return;
        };
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let still = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        // SAFETY: resizes this process's window outside any application borrow.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                still | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
            let _ = SetWindowPos(hwnd, None, 0, 0, (width - 1).max(1), height, still);
            let _ = SetWindowPos(hwnd, None, 0, 0, width, height, still);
        }
    }

    /// The scale of the window's screen (1.0 at 96 dpi).
    pub fn scale(&self) -> f32 {
        // SAFETY: reads the DPI of this process's window.
        unsafe { GetDpiForWindow(HWND(self.hwnd as _)) }.max(96) as f32 / 96.
    }

    pub fn is_visible(&self) -> bool {
        // SAFETY: reads the state of this process's window.
        unsafe { IsWindowVisible(HWND(self.hwnd as _)).as_bool() }
    }

    /// The window is minimized (its `-`): still shown for the system, listed by the Dock.
    pub fn is_minimized(&self) -> bool {
        // SAFETY: reads the state of this process's window.
        unsafe { IsIconic(HWND(self.hwnd as _)).as_bool() }
    }

    /// The window owns the keyboard focus of the system now (`GetForegroundWindow`), which is not
    /// GPUI's notion of activation: `SetWindowPos` without `SWP_NOACTIVATE` makes the window active
    /// in its thread without giving it the keyboard.
    pub fn is_foreground(&self) -> bool {
        // SAFETY: reads the foreground window.
        unsafe { GetForegroundWindow() == HWND(self.hwnd as _) }
    }

    /// Brings the window to the foreground (restoring it if minimized), when the user asked for
    /// it. Never GPUI's `activate_window`; Windows may refuse, then the window stays where it is.
    pub fn raise(&self) {
        let hwnd = HWND(self.hwnd as _);
        // SAFETY: asks the shell to bring this process's window forward.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    /// Minimizes the window (the column's `-`, `H`). It sends `WM_SIZE` to GPUI synchronously: call it
    /// from a task, outside any borrow of the application. The Dock lists the window, a click on it
    /// brings the column back where it was.
    pub fn minimize(hwnd: isize) {
        // SAFETY: visibility of this process's window, outside any application borrow.
        unsafe {
            let _ = ShowWindow(HWND(hwnd as _), SW_MINIMIZE);
        }
    }

    /// Hides the window (leaving Carve with nothing to save), remembering its rectangle.
    pub fn hide(&mut self) {
        let hwnd = HWND(self.hwnd as _);
        // SAFETY: placement and visibility of this process's window, outside any application borrow
        // (hiding resizes nothing, but keep the rule).
        unsafe {
            if self.mode == Mode::Compact && IsWindowVisible(hwnd).as_bool() {
                let mut rect = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rect);
                let column = self.unfolded.take().unwrap_or(rect);
                update_geometry(|geometry| geometry.compact_rect = Some(column));
                FOLDED.store(false, Ordering::Release);
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        persist_geometry();
    }

    /// Applies `mode`'s frame in a single `SetWindowPos` (styles, z-order, rectangle, frame
    /// recomputed), plus the taskbar button and the maximized state. Must run outside any borrow
    /// of the application: `SetWindowPos` sends `WM_SIZE` to GPUI right away, which updates the
    /// window through it.
    ///
    /// `placement`: Carve was asked for by an entry, so it opens in its column on the screen of the
    /// call ([`column`]), unless where it was last is still good ([`remembered_fits`]).
    pub fn apply(&mut self, mode: Mode, show: Show, placement: Option<&Placement>) -> Timing {
        self.apply_with(mode, show, placement, true)
    }

    /// [`Frame::apply`], and whether the rectangle being left is remembered (a slide that closes
    /// remembered it when it began, and the window is the same one, only clipped).
    fn apply_with(
        &mut self,
        mode: Mode,
        show: Show,
        placement: Option<&Placement>,
        remember: bool,
    ) -> Timing {
        let hwnd = HWND(self.hwnd as _);
        let started = Instant::now();
        let mut phases = Vec::new();
        let mut mark = Instant::now();
        let mut lap = |step: &'static str| {
            phases.push((step, mark.elapsed().as_micros() as u64));
            mark = Instant::now();
        };
        // A motion that did not end (a later request took over) leaves no small minimum behind.
        MORPHING.store(false, Ordering::Release);
        // SAFETY: styles, position and taskbar button of this process's window, on its UI thread,
        // outside any borrow of the application (see above).
        unsafe {
            if remember && self.mode != mode && IsWindowVisible(hwnd).as_bool() {
                self.remember_leaving(hwnd, &mut lap);
            }
            let current = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let (style, ex) = self.styles_for(mode, current);
            let (rect, from_column) = self.target_rect(mode, style, ex, placement);
            note_target(mode, rect, from_column);
            lap("compute");
            self.restyle(mode, show, (style, ex), rect, &mut lap);
            self.land_form(mode, true, &mut lap);
        }
        persist_geometry();
        Timing {
            total_us: started.elapsed().as_micros() as u64,
            phases,
        }
    }

    /// The styles of `mode` (`styles`), its corners, its place in the order of the windows and the
    /// rectangle `rect`, in one `SetWindowPos`. The frame is in `mode` from here.
    ///
    /// # Safety
    /// This process's window, on its UI thread, outside any borrow of the application.
    unsafe fn restyle(
        &mut self,
        mode: Mode,
        show: Show,
        (style, ex): (isize, isize),
        rect: RECT,
        lap: &mut impl FnMut(&'static str),
    ) {
        let hwnd = HWND(self.hwnd as _);
        // SAFETY: see the Safety section.
        unsafe {
            // The subclass answers the compact frame's messages from the moment the style says so.
            COMPACT_FRAME.store(mode == Mode::Compact, Ordering::Release);
            SetWindowLongPtrW(hwnd, GWL_STYLE, style);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            lap("styles");
            let corners: DWM_WINDOW_CORNER_PREFERENCE = match mode {
                Mode::Compact => DWMWCP_ROUND,
                Mode::Full => DWMWCP_DEFAULT,
            };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corners as *const _ as *const _,
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
            lap("corners");
            let after = match mode {
                Mode::Compact => HWND_TOPMOST,
                Mode::Full => HWND_NOTOPMOST,
            };
            // The compact editor never takes the focus by itself; full Settings keeps the
            // activation it already has (the user asked for it from the editor), or takes it when
            // it is shown (the user asked for it from outside).
            let mut flags: SET_WINDOW_POS_FLAGS = SWP_FRAMECHANGED;
            if mode == Mode::Compact {
                flags |= SWP_NOACTIVATE;
            }
            if show == Show::Reveal {
                flags |= SWP_SHOWWINDOW;
            }
            if let Err(error) = SetWindowPos(
                hwnd,
                Some(after),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                flags,
            ) {
                eprintln!("[loof-settings] frame: SetWindowPos: {error}");
            }
            lap("set_window_pos");
        }
        self.mode = mode;
    }

    /// What follows the rectangle of `mode`: the full window maximized again if it was (`maximize`),
    /// and the taskbar button.
    ///
    /// # Safety
    /// This process's window, on its UI thread, outside any borrow of the application.
    unsafe fn land_form(&self, mode: Mode, maximize: bool, lap: &mut impl FnMut(&'static str)) {
        let hwnd = HWND(self.hwnd as _);
        // SAFETY: see the Safety section.
        unsafe {
            if maximize && mode == Mode::Full && geometry().full_maximized {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                lap("maximize");
            }
        }
        TABS.with(|tabs| {
            if let Some(tabs) = tabs {
                // Both forms keep their button: the shell lists the window whatever its form.
                // SAFETY: the taskbar list of this thread, on this process's window.
                if let Err(error) = unsafe { tabs.AddTab(hwnd) } {
                    eprintln!("[loof-settings] frame: taskbar tab: {error}");
                }
            }
        });
        lap("taskbar_tab");
    }

    /// `Expand`: the column becomes the whole of Settings. The rectangle is the column and the
    /// sidebar on its left, same right edge, same top and same height ([`expand_rect`]), unless the
    /// user placed the full window himself before, or it opened at its default size: that
    /// rectangle is kept ([`FullOrigin`]). One `SetWindowPos`, like [`Frame::apply`] (which it
    /// calls), and the same rule: outside any borrow of the application.
    pub fn expand(&mut self, show: Show) -> Timing {
        self.apply(Mode::Full, show, None)
    }

    /// `Compact`: the whole of Settings becomes the column again, exactly where it was (the pixel
    /// of the rectangle it had, [`Geometry::compact_rect`]), whatever happened to the full window
    /// in between. A maximized full window is restored first and maximized again by the next
    /// `Expand`.
    pub fn compact(&mut self, show: Show, placement: Option<&Placement>) -> Timing {
        self.apply(Mode::Compact, show, placement)
    }

    /// How a change to `target` is carried, decided from the window as it is now. Nothing
    /// is moved. [`Carry::Still`] when there is nothing to play: the window is hidden or being shown,
    /// maximized or minimized, on no screen, already in `target`, or goes to a full window that comes
    /// back maximized. Otherwise [`Carry::Morph`]: [`Frame::begin_morph`] may still find nothing to
    /// play (the other form on another screen), and the change is then immediate.
    pub fn carry(&self, target: Mode, show: Show) -> Carry {
        let hwnd = HWND(self.hwnd as _);
        if self.mode == target || show == Show::Reveal || !self.is_visible() {
            return Carry::Still;
        }
        // SAFETY: reads the state of this process's window.
        if unsafe { IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() } {
            return Carry::Still;
        }
        if self.window_rect().filter(on_a_screen).is_none()
            || (target == Mode::Full && geometry().full_maximized)
        {
            return Carry::Still;
        }
        Carry::Morph
    }

    /// The change to `target` played as a motion of the rectangle (owner's review of 23 Nov): the
    /// rectangle being left is remembered, the destination is the one an immediate change would give
    /// ([`Frame::apply`], `placement` included: the compact form against its object), and the window
    /// keeps the frame of the full window while it moves, so `Expand` takes it now and `Compact` at the
    /// end ([`Frame::end_morph`]). The window has not moved yet: [`Morph::apply`] moves it. `None`
    /// when nothing can be played: the window is as it was. Outside any borrow of the application.
    pub fn begin_morph(
        &mut self,
        target: Mode,
        show: Show,
        placement: Option<&Placement>,
    ) -> Option<Morph> {
        let hwnd = HWND(self.hwnd as _);
        if self.carry(target, show) != Carry::Morph {
            return None;
        }
        let from = self.client_rect()?;
        let from_outer = self.window_rect()?;
        // SAFETY: reads the styles of this process's window.
        let current = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
        let (style, ex) = self.styles_for(target, current);
        let full = self.styles_for(Mode::Full, current);
        // What the window would leave and where it would go, without moving it: the other form on
        // another screen (another scale) is not played.
        let interrupted = MORPHING.load(Ordering::Acquire);
        let remembered = geometry();
        if !interrupted {
            // SAFETY: remembers the rectangle of this process's window outside any application borrow.
            unsafe { self.remember_leaving(hwnd, &mut |_| {}) };
        }
        let (landing, from_column) = self.target_rect(target, style, ex, placement);
        let (from_work, from_dpi) = monitor_at(centre(&from_outer));
        let (to_work, to_dpi) = monitor_at(centre(&landing));
        if from_dpi != to_dpi || !same_rect(&from_work, &to_work) {
            update_geometry(|geometry| *geometry = remembered);
            return None;
        }
        note_target(target, landing, from_column);
        let insets = frame_insets(full.0, full.1, from_dpi);
        let (to, column, whole) = match target {
            Mode::Full => (deflate(landing, insets), from_outer, landing),
            // No frame around the compact form: its client area is its rectangle.
            Mode::Compact => (landing, landing, from_outer),
        };
        let morph = Morph {
            hwnd: self.hwnd,
            target,
            from,
            to: [to.left, to.top, to.right, to.bottom],
            insets,
            duration_ms: crate::form_motion::duration_for(slides(column, whole, insets)),
        };
        // The window may be as small as the compact form, whatever its style, while it moves.
        MORPHING.store(true, Ordering::Release);
        if target == Mode::Full && self.mode == Mode::Compact {
            // The frame of the full window around the client area the column has now: nothing of the
            // page moves on the screen.
            // SAFETY: this process's window, outside any application borrow.
            unsafe { self.restyle(Mode::Full, show, full, morph.outer_at(0.), &mut |_| {}) };
        }
        Some(morph)
    }

    /// The motion is over, the window on the destination of `morph` (its last step): the compact form
    /// takes its styles on the same pixels; either form gets its taskbar button and is remembered.
    pub fn end_morph(&mut self, morph: &Morph) -> Timing {
        let started = Instant::now();
        let hwnd = HWND(self.hwnd as _);
        MORPHING.store(false, Ordering::Release);
        // SAFETY: this process's window, on its UI thread, outside any application borrow.
        unsafe {
            if morph.target == Mode::Compact {
                let current = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let styles = self.styles_for(Mode::Compact, current);
                let rect = RECT {
                    left: morph.to[0],
                    top: morph.to[1],
                    right: morph.to[2],
                    bottom: morph.to[3],
                };
                self.restyle(Mode::Compact, Show::Keep, styles, rect, &mut |_| {});
            }
            self.land_form(morph.target, false, &mut |_| {});
        }
        self.mode = morph.target;
        persist_geometry();
        Timing {
            total_us: started.elapsed().as_micros() as u64,
            phases: Vec::new(),
        }
    }

    /// The window opened in `Full`, as GPUI created it (900 by 644, centered): puts it where the
    /// last session left it and maximizes it if it was. Nothing when that is not remembered.
    pub fn restore_full_start(&self) {
        let hwnd = HWND(self.hwnd as _);
        let geometry = geometry();
        if self.mode != Mode::Full || !self.is_visible() {
            return;
        }
        // SAFETY: placement of this process's window, outside any borrow of the application.
        unsafe {
            if let Some(rect) = geometry.full_rect.filter(on_a_screen) {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if geometry.full_maximized {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            }
        }
    }

    /// Remembers the rectangle being left, so the next switch comes back to it. A maximized or
    /// minimized full window is restored first (it keeps its placement otherwise), and remembered
    /// as maximized.
    ///
    /// # Safety
    /// `hwnd` is this process's window; called on its UI thread outside any application borrow.
    unsafe fn remember_leaving(&mut self, hwnd: HWND, lap: &mut impl FnMut(&'static str)) {
        unsafe {
            if self.mode == Mode::Full {
                let zoomed = IsZoomed(hwnd).as_bool();
                if zoomed || IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    lap("restore");
                }
                let mut rect = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rect);
                update_geometry(|geometry| {
                    geometry.full_rect = Some(rect);
                    geometry.full_maximized = zoomed;
                    geometry.full_origin = origin_after_leaving(geometry.full_origin, zoomed);
                });
            } else {
                let mut rect = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rect);
                let column = self.unfolded.take().unwrap_or(rect);
                update_geometry(|geometry| geometry.compact_rect = Some(column));
                FOLDED.store(false, Ordering::Release);
            }
        }
    }

    /// The compact window folds to one line, in the middle of its screen's work area. The motion is
    /// the caller's ([`Fold::at`]); this makes the window able to be that small and remembers where
    /// it unfolds to (a fold that interrupts an unfolding keeps the column it was unfolding to).
    /// `None` when it is not the shown compact window.
    pub fn fold(&mut self) -> Option<Fold> {
        if self.mode != Mode::Compact || !self.is_visible() {
            return None;
        }
        let from = self.window_rect()?;
        // A window parked beyond every screen (the in-process captures) stays where it is.
        if !on_a_screen(&from) {
            return None;
        }
        let (work, dpi) = monitor_at(centre(&from));
        let scale = dpi as f32 / 96.;
        let (width, height) = (
            (FOLDED_SIZE.0 * scale).round() as i32,
            (FOLDED_SIZE.1 * scale).round() as i32,
        );
        let left = work.left + ((work.right - work.left) - width) / 2;
        let top = work.top + ((work.bottom - work.top) as f32 * FOLDED_TOP_SHARE).round() as i32;
        self.unfolded = Some(self.unfolded.unwrap_or(from));
        FOLDED.store(true, Ordering::Release);
        Some(Fold {
            hwnd: self.hwnd,
            from,
            to: RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
        })
    }

    /// The folded window unfolds to where it was. `None` when it is not folded.
    pub fn unfold(&self) -> Option<Fold> {
        let to = self.unfolded?;
        let from = self.window_rect()?;
        Some(Fold {
            hwnd: self.hwnd,
            from,
            to,
        })
    }

    /// A fold or an unfolding has played to its end: an unfolded window is the column again, and can
    /// no longer be as small as the line.
    pub fn settle_fold(&mut self, folded: bool) {
        if !folded {
            self.unfolded = None;
            FOLDED.store(false, Ordering::Release);
        }
    }

    fn window_rect(&self) -> Option<RECT> {
        let mut rect = RECT::default();
        // SAFETY: reads the rectangle of this process's window.
        unsafe { GetWindowRect(HWND(self.hwnd as _), &mut rect) }
            .ok()
            .map(|()| rect)
    }

    /// The styles of `mode`, derived from those GPUI gave the full window. Visibility and the
    /// minimized/maximized bits stay those of the window now.
    fn styles_for(&self, mode: Mode, current: isize) -> (isize, isize) {
        styles_for(self.full_style, self.full_ex_style, mode, current)
    }

    /// Moves the shown compact window against the object or the point of a new entry ([`beside`]), at
    /// the size it has. Nothing else changes. Runs outside any borrow of the application, like
    /// [`Frame::apply`].
    pub fn place(&mut self, placement: &Placement) {
        let hwnd = HWND(self.hwnd as _);
        let mut current = RECT::default();
        // SAFETY: reads the rectangle of this process's window.
        if unsafe { GetWindowRect(hwnd, &mut current) }.is_err() {
            return;
        }
        let Some(rect) = self.entry_rect(placement, Some(current)) else {
            return;
        };
        if (rect.left, rect.top, rect.right, rect.bottom)
            == (current.left, current.top, current.right, current.bottom)
        {
            return;
        }
        update_geometry(|geometry| geometry.compact_rect = Some(rect));
        // SAFETY: moves this process's window outside any application borrow.
        let moved = unsafe {
            SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        if let Err(error) = moved {
            eprintln!("[loof-settings] frame: SetWindowPos: {error}");
        }
    }

    /// The rectangle of the compact form for an entry from the desktop: its own size (`remembered`,
    /// or the last one, [`compact_size`]), against the object the entry names, at the point of the
    /// call ([`beside`]), each time. The screen is the anchor's, or the pointer's when there is none
    /// (tray, Launcher). `None` when no point is known: the caller keeps the remembered place.
    fn entry_rect(&self, placement: &Placement, remembered: Option<RECT>) -> Option<RECT> {
        let point = placement
            .anchor
            .map(|anchor| (anchor.x, anchor.y))
            .or_else(cursor_position)?;
        let (work, dpi) = monitor_at(point);
        let gap = (PLACE_GAP * dpi as f32 / 96.).round() as i32;
        let avoid = placement.avoid.as_ref().map(avoid_rect);
        let size = compact_size(remembered.or(geometry().compact_rect), dpi);
        Some(beside(work, size, point, avoid, gap))
    }

    /// The outer rectangle of `mode` on the window's screen (for Carve: the screen of the entry, or
    /// of the pointer when nothing says otherwise), and whether it was computed from the column
    /// ([`FullOrigin::Column`]).
    ///
    /// `Full` is the rectangle the user left ([`FullOrigin::User`], [`FullOrigin::Default`]) or, when
    /// there is none or it came from the column, the column and the sidebar on its left
    /// ([`expand_rect`]), from the column as it is now.
    fn target_rect(
        &self,
        mode: Mode,
        style: isize,
        ex: isize,
        placement: Option<&Placement>,
    ) -> (RECT, bool) {
        let hwnd = HWND(self.hwnd as _);
        let (work, dpi) = monitor_of(hwnd);
        let scale = dpi as f32 / 96.;
        let px = |logical: f32| (logical * scale).round() as i32;
        let geometry = geometry();
        match mode {
            Mode::Compact => {
                let rect = placement
                    .and_then(|placement| self.entry_rect(placement, None))
                    .unwrap_or_else(|| {
                        geometry
                            .compact_rect
                            .filter(on_a_screen)
                            .unwrap_or_else(|| {
                                // Nothing remembered and nothing named: the opening size, beside the
                                // pointer.
                                let point = cursor_position().unwrap_or_else(|| centre(&work));
                                let (work, dpi) = monitor_at(point);
                                let size = compact_size(None, dpi);
                                beside(work, size, point, None, px(PLACE_GAP))
                            })
                    });
                (rect, false)
            }
            Mode::Full => {
                let remembered = geometry.full_rect.filter(on_a_screen);
                let column = geometry.compact_rect.filter(on_a_screen);
                match (full_choice(geometry.full_origin, remembered), column) {
                    (FullChoice::Remembered(rect), _) => (rect, false),
                    (FullChoice::FromColumn, Some(column)) => {
                        (expand_from_column(column, style, ex), true)
                    }
                    (FullChoice::FromColumn, None) => {
                        // The opening size, the one `main.rs` opens the window at (the minimum
                        // for a host that did not say).
                        let (width, height) = full_open().or_else(full_min).unwrap_or(COMPACT_SIZE);
                        let insets = frame_insets(style, ex, dpi);
                        let rect = RECT {
                            left: 0,
                            top: 0,
                            right: px(width) + insets.left + insets.right,
                            bottom: px(height) + insets.top + insets.bottom,
                        };
                        (centered(work, rect), false)
                    }
                }
            }
        }
    }
}

// --- The two forms' rectangles ------------------------------------------------------------------

/// Where the rectangle of `Full` comes from, which says whether the next `Expand` recomputes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FullOrigin {
    /// Computed from the column ([`expand_rect`]), and not touched since: the next `Expand`
    /// computes it again, from the column of that moment.
    Column,
    /// Moved or resized by the user (`WM_EXITSIZEMOVE`), or maximized: kept.
    User,
    /// The opening size of Settings, 900 by 644: kept.
    Default,
}

/// What the window remembers of its two rectangles, outer rectangles in physical pixels of the
/// virtual desktop. One per process, like the window: the proc of the window writes it too (the end
/// of a move), where no `Frame` can be reached. Read and written by [`Frame`], persisted by
/// [`persist_geometry`] (`form_memory`).
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    /// The compact window's rectangle the last time it was shown, moved or resized: `Compact` gives
    /// it back as it was, to the pixel.
    pub compact_rect: Option<RECT>,
    /// The outer rectangle the last time the window was full and normal.
    pub full_rect: Option<RECT>,
    pub full_origin: FullOrigin,
    /// The full window was maximized when it left: it is maximized again when it comes back.
    pub full_maximized: bool,
}

impl Geometry {
    const EMPTY: Self = Self {
        compact_rect: None,
        full_rect: None,
        full_origin: FullOrigin::Default,
        full_maximized: false,
    };
}

static GEOMETRY: Mutex<Geometry> = Mutex::new(Geometry::EMPTY);

fn lock_geometry() -> MutexGuard<'static, Geometry> {
    GEOMETRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Forgets the rectangle of the full window, as if the window had never been `Full` by itself: the
/// next `Expand` is computed from the column. For the form test, which starts from a window that
/// opened as Settings.
pub fn forget_full_rectangle() {
    update_geometry(|geometry| {
        geometry.full_rect = None;
        geometry.full_origin = FullOrigin::Default;
        geometry.full_maximized = false;
    });
}

/// The rectangles now.
pub fn geometry() -> Geometry {
    *lock_geometry()
}

fn update_geometry(change: impl FnOnce(&mut Geometry)) {
    change(&mut lock_geometry());
}

/// What `Full` opens at.
#[derive(Clone, Copy, PartialEq, Debug)]
enum FullChoice {
    /// The rectangle the user left, or the opening one.
    Remembered(RECT),
    /// The column and the sidebar on its left.
    FromColumn,
}

/// The rectangle `Full` opens at: the remembered one, unless it came from the column (it is then
/// recomputed from the column of the moment) or there is none.
fn full_choice(origin: FullOrigin, remembered: Option<RECT>) -> FullChoice {
    match (origin, remembered) {
        (FullOrigin::User | FullOrigin::Default, Some(rect)) => FullChoice::Remembered(rect),
        _ => FullChoice::FromColumn,
    }
}

/// The origin of the rectangle a full window leaves behind: a maximized window is the user's.
fn origin_after_leaving(origin: FullOrigin, zoomed: bool) -> FullOrigin {
    if zoomed { FullOrigin::User } else { origin }
}

/// The column and the full window it was computed from ([`expand_rect`]) share their right edge and
/// their bottom, and the full window is wider: its client area starts at the top of the column or
/// below it by at most the title bar. `full` is an outer rectangle, `insets` its frame. The change
/// between them is the shorter one (`form_motion::EXPAND_MS`): only the left edge moves.
fn slides(column: RECT, full: RECT, insets: Insets) -> bool {
    let client = RECT {
        left: full.left + insets.left,
        top: full.top + insets.top,
        right: full.right - insets.right,
        bottom: full.bottom - insets.bottom,
    };
    client.right == column.right
        && client.bottom == column.bottom
        && client.left < column.left
        && client.top >= column.top
        && client.top - column.top <= insets.top
}

/// What the frame of a window takes around its client area, in physical pixels: the sizes
/// `AdjustWindowRectExForDpi` adds, the invisible borders included. All zero for a frameless
/// window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The insets of a window of these styles at this DPI: the frame GPUI leaves around the client area
/// of a window with no title bar ([`frameless_insets`]), or what `AdjustWindowRectExForDpi` adds around
/// the client area of a window with the native one (`LOOF_SETTINGS_NATIVE_TITLE_BAR=1`).
pub fn frame_insets(style: isize, ex: isize, dpi: u32) -> Insets {
    if frameless() {
        return frameless_insets(dpi);
    }
    let mut rect = RECT::default();
    // SAFETY: computes a rectangle; no window is touched.
    let _ = unsafe {
        AdjustWindowRectExForDpi(
            &mut rect,
            WINDOW_STYLE(style as u32),
            false,
            WINDOW_EX_STYLE(ex as u32),
            dpi,
        )
    };
    Insets {
        left: -rect.left,
        top: -rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

/// The outer rectangle of `Full` for a column, on the screen the column is on: the **client area**
/// of the window is the column and `side` pixels more on its left (the sidebar), with the same right
/// edge, the same top and the same bottom. The frame is added around it (`insets`): with the native
/// title bar the client area starts below it, so the window keeps its top at the column's, and the
/// title bar takes the first rows of the column's height; frameless, the client area is the column.
///
/// Folded into the work area `work` with as little change as possible: not enough room on the left
/// of the column shifts the window to the right just enough (never to the other side of the
/// column), a column already against the top lets the title bar start at the top of the work area.
/// `min_client` is the smallest client area the window accepts, which the system would otherwise
/// apply by moving the right edge.
#[cfg(test)]
fn expand_rect(
    column: RECT,
    work: RECT,
    side: i32,
    min_client: (i32, i32),
    insets: Insets,
) -> RECT {
    expand_rect_hanging(column, work, side, min_client, insets, 0)
}

/// [`expand_rect`] where the top of the frame may hang `hang` pixels above the work area. The frameless
/// window has no title bar to keep inside it: its top is the one row GPUI leaves for the system's
/// border, and the client area stands exactly where the column's was (`hang` = that row), so a toggle
/// that does not move on the screen does not move by one pixel either. With the native title bar
/// `hang` is 0 and the bar takes the first rows of the column.
pub fn expand_rect_hanging(
    column: RECT,
    work: RECT,
    side: i32,
    min_client: (i32, i32),
    insets: Insets,
    hang: i32,
) -> RECT {
    let (work_width, work_height) = (work.right - work.left, work.bottom - work.top);
    let width = (column.right - column.left + side)
        .max(min_client.0)
        .min(work_width);
    let mut right = column.right.min(work.right);
    let mut left = right - width;
    if left < work.left {
        left = work.left;
        right = left + width;
    }
    // The title bar stays inside the work area.
    let mut top = column.top.max(work.top + insets.top - hang);
    let mut bottom = column.bottom.min(work.bottom);
    let min_height = min_client.1.min(work_height - insets.top + hang);
    if bottom - top < min_height {
        bottom = top + min_height;
        if bottom > work.bottom {
            bottom = work.bottom;
            top = bottom - min_height;
        }
    }
    RECT {
        left: left - insets.left,
        top: top - insets.top,
        right: right + insets.right,
        bottom: bottom + insets.bottom,
    }
}

/// [`expand_rect`] for the column `column`, on its screen, with the real frame of `Full`.
fn expand_from_column(column: RECT, style: isize, ex: isize) -> RECT {
    let (work, dpi) = monitor_at(centre(&column));
    let scale = dpi as f32 / 96.;
    let px = |logical: f32| (logical * scale).round() as i32;
    let min = full_min().map_or((0, 0), |(width, height)| (px(width), px(height)));
    let insets = frame_insets(style, ex, dpi);
    let hang = if frameless() { insets.top } else { 0 };
    expand_rect_hanging(column, work, px(sidebar_width()), min, insets, hang)
}

// --- Remembering them from one session to the next ----------------------------------------------

/// The screens now, with their rectangle and DPI.
fn screens() -> Vec<Screen> {
    unsafe extern "system" fn each(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Vec` `screens` passes, alive during the enumeration.
        let list = unsafe { &mut *(data.0 as *mut Vec<Screen>) };
        let (_, dpi) = monitor_info(handle);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a local structure whose `cbSize` is its size.
        if unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool() {
            let area = info.rcMonitor;
            list.push(Screen {
                monitor: [area.left, area.top, area.right, area.bottom],
                dpi,
            });
        }
        BOOL(1)
    }
    let mut list: Vec<Screen> = Vec::new();
    // SAFETY: the callback only touches `list`, which outlives the synchronous call.
    let _ = unsafe {
        EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut list as *mut _ as isize))
    };
    list
}

/// A rectangle with its screen, `None` when it is on none.
fn placed(rect: Option<RECT>) -> Option<Placed> {
    let rect = rect?;
    // SAFETY: plain query on a rectangle.
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) };
    if monitor.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a local structure whose `cbSize` is its size.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let area = info.rcMonitor;
    Some(Placed {
        rect: [rect.left, rect.top, rect.right, rect.bottom],
        dpi: monitor_info(monitor).1,
        monitor: [area.left, area.top, area.right, area.bottom],
    })
}

/// The rectangles as they would be saved now: a rectangle on no screen is left out.
pub fn saved_now() -> Saved {
    let geometry = geometry();
    Saved {
        compact: placed(geometry.compact_rect),
        full: placed(geometry.full_rect),
        origin: geometry.full_origin,
        maximized: geometry.full_maximized,
    }
}

/// Writes the rectangles to `settings-ui.json` (nothing in a test session). Called at the end of a
/// move or a resize and when the form changes or the window leaves, never for every pixel.
fn persist_geometry() {
    if ui_prefs::test_session() {
        return;
    }
    if let Err(error) = form_memory::store(&saved_now()) {
        eprintln!("[loof-settings] frame: the rectangles are not saved: {error}");
    }
}

/// Reads the rectangles of the last session. What no screen has any more (unplugged, another
/// resolution or scale) is forgotten and computed again, without a word.
fn load_geometry() {
    if let Some(saved) = form_memory::load() {
        restore_saved(&saved, &screens());
    }
}

/// Makes `saved` the rectangles of the window, as the last session left them, except what none of
/// `screens` still holds.
pub fn restore_saved(saved: &Saved, screens: &[Screen]) {
    let keep = |placed: Option<Placed>| {
        placed
            .filter(|placed| form_memory::usable(placed, screens))
            .map(|placed| RECT {
                left: placed.rect[0],
                top: placed.rect[1],
                right: placed.rect[2],
                bottom: placed.rect[3],
            })
    };
    let full = keep(saved.full);
    update_geometry(|geometry| {
        geometry.compact_rect = keep(saved.compact);
        geometry.full_rect = full;
        geometry.full_origin = if full.is_some() {
            saved.origin
        } else {
            FullOrigin::Default
        };
        geometry.full_maximized = saved.maximized;
    });
}

/// The screens now, for [`restore_saved`].
pub fn current_screens() -> Vec<Screen> {
    screens()
}

/// The full window above the Docks and the Bars (`on`), or back among the ordinary windows, without
/// moving it, resizing it or activating it. The full window is not topmost, and the layer
/// of the desktop that a Place needs (`pick_layer`) lies just beneath the editor: it can cover the
/// Docks and the Bars only if the editor is itself above them, and it must stay beneath the editor so
/// that `Cancel` can be clicked. Outside any borrow of the application, like [`Fold::apply`].
pub fn pin_on_top(hwnd: isize, on: bool) {
    // SAFETY: places this process's window in the order of the windows, outside any application
    // borrow; nothing moves.
    let placed = unsafe {
        SetWindowPos(
            HWND(hwnd as _),
            Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
    if let Err(error) = placed {
        eprintln!("[loof-settings] frame: pin on top: {error}");
    }
}

/// What a change of form remembers of the rectangle it goes to (`rect`, outer): a full window computed
/// from the column says so, and is recomputed at the next `Expand` from the column of that moment; the
/// compact form remembers where it opened, `Compact` from the window gives it back.
fn note_target(mode: Mode, rect: RECT, from_column: bool) {
    if from_column {
        update_geometry(|geometry| {
            geometry.full_origin = FullOrigin::Column;
            geometry.full_rect = Some(rect);
            geometry.full_maximized = false;
        });
    }
    if mode == Mode::Compact {
        update_geometry(|geometry| geometry.compact_rect = Some(rect));
    }
}

/// `rect` less the frame `insets` around it: the client area of an outer rectangle.
fn deflate(rect: RECT, insets: Insets) -> RECT {
    RECT {
        left: rect.left + insets.left,
        top: rect.top + insets.top,
        right: rect.right - insets.right,
        bottom: rect.bottom - insets.bottom,
    }
}

fn same_rect(a: &RECT, b: &RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

/// A change of form is playing ([`Morph`]): the window may be as small as the compact form whatever
/// its style ([`min_track_size`]).
static MORPHING: AtomicBool = AtomicBool::new(false);

/// A change of form played as the motion of the window's rectangle (owner's review of 23 Nov): the
/// client area goes from where it is (`from`) to where the other form stands (`to`), both in physical
/// pixels of the virtual desktop, every edge along the same curve, so an edge the two forms share does
/// not move. The window keeps the frame of the full window (`insets`) while it moves.
#[derive(Clone, Copy, Debug)]
pub struct Morph {
    hwnd: isize,
    target: Mode,
    from: [i32; 4],
    to: [i32; 4],
    insets: Insets,
    duration_ms: f32,
}

impl Morph {
    /// How long it plays, in milliseconds (`form_motion::duration_for`).
    pub fn duration_ms(&self) -> f32 {
        self.duration_ms
    }

    /// The outer rectangle `progress` of the way (0 to 1, already eased): its last one is the
    /// destination to the pixel.
    pub fn outer_at(&self, progress: f32) -> RECT {
        let client = crate::form_motion::mix_rect(self.from, self.to, progress);
        RECT {
            left: client[0] - self.insets.left,
            top: client[1] - self.insets.top,
            right: client[2] + self.insets.right,
            bottom: client[3] + self.insets.bottom,
        }
    }

    /// Puts the window on the rectangle `progress` of the way, without moving it in the order of the
    /// windows or activating it. Outside any borrow of the application: the resize reaches GPUI at
    /// once, which draws the window at that size.
    pub fn apply(&self, progress: f32) {
        let rect = self.outer_at(progress);
        // SAFETY: moves this process's window outside any application borrow.
        let moved = unsafe {
            SetWindowPos(
                HWND(self.hwnd as _),
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        if let Err(error) = moved {
            eprintln!("[loof-settings] frame: form motion: {error}");
        }
    }
}

/// The motion of the compact window between its column and its folded line: the rectangles it goes
/// between, `from` and `to`, in physical pixels of the virtual desktop.
#[derive(Clone, Copy, Debug)]
pub struct Fold {
    hwnd: isize,
    from: RECT,
    to: RECT,
}

impl Fold {
    /// The rectangle `progress` of the way (0 to 1, already eased).
    pub fn at(&self, progress: f32) -> RECT {
        let mix = |a: i32, b: i32| a + ((b - a) as f32 * progress).round() as i32;
        RECT {
            left: mix(self.from.left, self.to.left),
            top: mix(self.from.top, self.to.top),
            right: mix(self.from.right, self.to.right),
            bottom: mix(self.from.bottom, self.to.bottom),
        }
    }

    /// Puts the window on the rectangle `progress` of the way, without moving it in the order of the
    /// windows or activating it. Outside any borrow of the application: the resize reaches GPUI at
    /// once.
    pub fn apply(&self, progress: f32) {
        let rect = self.at(progress);
        // SAFETY: moves this process's window outside any application borrow.
        let moved = unsafe {
            SetWindowPos(
                HWND(self.hwnd as _),
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        if let Err(error) = moved {
            eprintln!("[loof-settings] frame: fold: {error}");
        }
    }
}

/// The window is folded to one line: it may be smaller than the column and has no resize edges.
static FOLDED: AtomicBool = AtomicBool::new(false);

const STATE_BITS: u32 = WS_VISIBLE.0 | WS_MINIMIZE.0 | WS_MAXIMIZE.0;

fn styles_for(
    full_style: isize,
    full_ex_style: isize,
    mode: Mode,
    current: isize,
) -> (isize, isize) {
    let keep = current & STATE_BITS as isize;
    let base = full_style & !(STATE_BITS as isize);
    match mode {
        Mode::Full => (base | keep, full_ex_style & !(WS_EX_TOPMOST.0 as isize)),
        Mode::Compact => {
            // No caption, no system menu, no minimize or maximize: a popup. `WS_THICKFRAME` stays
            // (without it the system refuses to size the window); the subclass removes its
            // non-client area, so the frame is invisible and the client area is the rectangle.
            let chrome = WS_CAPTION.0 | WS_SYSMENU.0 | WS_MAXIMIZEBOX.0 | WS_MINIMIZEBOX.0;
            let style = (base & !(chrome as isize)) | WS_POPUP.0 as isize | keep;
            // An application window in both forms: the shell lists it, so it can be minimized and
            // brought back. Never a tool window, which the shell never lists.
            let ex = (full_ex_style & !(WS_EX_TOOLWINDOW.0 as isize)) | WS_EX_APPWINDOW.0 as isize;
            (style, ex)
        }
    }
}

/// The work area and DPI of the screen the window is on.
fn monitor_of(hwnd: HWND) -> (RECT, u32) {
    // SAFETY: plain query on this process's window.
    monitor_info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
}

/// The work area and DPI of the screen a point is on (the nearest one if it is on none).
fn monitor_at(point: (i32, i32)) -> (RECT, u32) {
    // SAFETY: plain query on a point.
    monitor_info(unsafe {
        MonitorFromPoint(
            POINT {
                x: point.0,
                y: point.1,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    })
}

fn monitor_info(monitor: HMONITOR) -> (RECT, u32) {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi_x, mut dpi_y) = (96, 96);
    // SAFETY: plain queries on a monitor handle; a stale one fails without effect.
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut info);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    }
    (info.rcWork, dpi_x)
}

/// Where the pointer is, in physical pixels of the virtual desktop.
pub fn cursor_position() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    // SAFETY: writes the pointer position into a local.
    unsafe { GetCursorPos(&mut point) }
        .ok()
        .map(|()| (point.x, point.y))
}

fn avoid_rect(avoid: &Avoid) -> RECT {
    RECT {
        left: avoid[0],
        top: avoid[1],
        right: avoid[2],
        bottom: avoid[3],
    }
}

fn centre(rect: &RECT) -> (i32, i32) {
    ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)
}

#[cfg(test)]
fn overlaps(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// The compact form's size in physical pixels on a screen of `dpi`: the size it was last given
/// (`remembered`, carried over from the scale of its own screen), or [`COMPACT_SIZE`] the very first
/// time.
fn compact_size(remembered: Option<RECT>, dpi: u32) -> (i32, i32) {
    let logical = remembered.filter(on_a_screen).map_or(COMPACT_SIZE, |rect| {
        let from = monitor_at(centre(&rect)).1.max(1) as f32 / 96.;
        (
            (rect.right - rect.left) as f32 / from,
            (rect.bottom - rect.top) as f32 / from,
        )
    });
    sized(logical, dpi)
}

/// A logical size in physical pixels at `dpi`, never under [`COMPACT_MIN`].
fn sized(logical: (f32, f32), dpi: u32) -> (i32, i32) {
    let scale = dpi as f32 / 96.;
    (
        (logical.0.max(COMPACT_MIN.0) * scale).round() as i32,
        (logical.1.max(COMPACT_MIN.1) * scale).round() as i32,
    )
}

/// Where the compact form stands for a call from the desktop, on the screen whose work area is `work`:
/// a window of `size`, against the object it edits (`avoid`), `gap` pixels from it, centred on the
/// point of the call (`point`) along the object: above or below a Bar or a Dock of the top or the
/// bottom, beside a Dock of the left or the right, toward the middle of the screen. Without an object,
/// the point is the corner of the window that opens toward the middle of the screen. Always inside the
/// work area, and brought down to it.
fn beside(work: RECT, size: (i32, i32), point: (i32, i32), avoid: Option<RECT>, gap: i32) -> RECT {
    let width = size.0.min(work.right - work.left).max(0);
    let height = size.1.min(work.bottom - work.top).max(0);
    let clamp_x = |left: i32| left.clamp(work.left, (work.right - width).max(work.left));
    let clamp_y = |top: i32| top.clamp(work.top, (work.bottom - height).max(work.top));
    let middle = centre(&work);
    let (left, top) = match avoid {
        Some(object) if object.right - object.left >= object.bottom - object.top => {
            let top = if centre(&object).1 > middle.1 {
                object.top - gap - height
            } else {
                object.bottom + gap
            };
            (clamp_x(point.0 - width / 2), clamp_y(top))
        }
        Some(object) => {
            let left = if centre(&object).0 > middle.0 {
                object.left - gap - width
            } else {
                object.right + gap
            };
            (clamp_x(left), clamp_y(point.1 - height / 2))
        }
        None => {
            let left = if point.0 > middle.0 {
                point.0 - gap - width
            } else {
                point.0 + gap
            };
            let top = if point.1 > middle.1 {
                point.1 - gap - height
            } else {
                point.1 + gap
            };
            (clamp_x(left), clamp_y(top))
        }
    };
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// A saved rectangle still touches a screen (a screen may have been unplugged since).
fn on_a_screen(rect: &RECT) -> bool {
    // SAFETY: plain query on a rectangle.
    !unsafe { MonitorFromRect(rect, MONITOR_DEFAULTTONULL) }.is_invalid()
}

/// `rect` centered in `work`, brought down to the work area's size.
fn centered(work: RECT, rect: RECT) -> RECT {
    let (work_w, work_h) = (work.right - work.left, work.bottom - work.top);
    let width = (rect.right - rect.left).min(work_w);
    let height = (rect.bottom - rect.top).min(work_h);
    let left = work.left + (work_w - width) / 2;
    let top = work.top + (work_h - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

thread_local! {
    /// The taskbar list, created once on the UI thread (GPUI initialized OLE there).
    static TABS: Option<ITaskbarList> = {
        // SAFETY: COM object created and initialized on the thread that owns the window.
        let list: windows::core::Result<ITaskbarList> =
            unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) };
        list.and_then(|list| unsafe { list.HrInit() }.map(|()| list))
            .map_err(|error| eprintln!("[loof-settings] frame: ITaskbarList: {error}"))
            .ok()
    };
}

/// Starts the system move loop, as if the title bar were dragged. Posted, so it begins after the
/// mouse-down listener that asked for it returns; GPUI's own drag areas only work with a title bar
/// drawn by GPUI.
pub fn start_move(hwnd: isize) {
    // SAFETY: messages to this process's window.
    unsafe {
        let _ = ReleaseCapture();
        let _ = PostMessageW(
            Some(HWND(hwnd as _)),
            WM_SYSCOMMAND,
            WPARAM(SC_DRAGMOVE),
            LPARAM(0),
        );
    }
}

// --- Full with no native title bar ---------------------------------------

/// Full Settings has no native title bar: the window keeps every style Windows needs for Snap,
/// `Win+←` and the maximize animation, GPUI removes the non-client area (`appears_transparent`), and
/// gloof draws the header with its own three buttons ([`header_hit`]). A spike measured that
/// nothing is lost (`frame_selftest`). `LOOF_SETTINGS_NATIVE_TITLE_BAR=1` gives the system's bar back,
/// for whoever sees a defect.
pub fn frameless() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    !*ON.get_or_init(|| {
        std::env::var("LOOF_SETTINGS_NATIVE_TITLE_BAR").is_ok_and(|value| value == "1")
    })
}

/// The width of one of the buttons at the right end of the header (`-`, `□`, `x`), in logical pixels.
pub const CAPTION_BUTTON_WIDTH: f32 = 46.;

/// The button of the header that was pressed (`HTMINBUTTON`, `HTMAXBUTTON`, `HTCLOSE`), 0 for none.
static CAPTION_PRESSED: AtomicU32 = AtomicU32::new(0);

/// A rectangle of the client area, `[left, top, right, bottom]` in logical pixels from its top-left
/// corner.
pub type Bounds4 = [f32; 4];

/// The parts of the header the render publishes for `WM_NCHITTEST`, which the system asks when the
/// pointer moves, with no frame of GPUI in between: the header, the controls inside it that must reach
/// GPUI (`Go to…`, `Pick`, the toggle, `‹`), and the three buttons of the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeaderHits {
    /// The whole header: what is neither a control nor a button moves the window.
    pub caption: Option<Bounds4>,
    /// The controls, which are the client's.
    pub controls: Vec<Bounds4>,
    /// `-`, `□` and `x`, in that order.
    pub buttons: [Option<Bounds4>; 3],
}

/// What a published rectangle is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Caption,
    Control,
    Minimize,
    Maximize,
    Close,
}

static HEADER_HITS: Mutex<HeaderHits> = Mutex::new(HeaderHits {
    caption: None,
    controls: Vec::new(),
    buttons: [None; 3],
});

fn lock_hits() -> MutexGuard<'static, HeaderHits> {
    HEADER_HITS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Forgets what the last frame published: the render calls it before it draws the header, which
/// publishes again (the rectangles are known when the frame is laid out, not before).
pub fn clear_header_hits() {
    *lock_hits() = HeaderHits::default();
}

/// Publishes a rectangle of the header.
pub fn publish_header_hit(zone: Zone, bounds: Bounds4) {
    let mut hits = lock_hits();
    match zone {
        Zone::Caption => hits.caption = Some(bounds),
        Zone::Control => hits.controls.push(bounds),
        Zone::Minimize => hits.buttons[0] = Some(bounds),
        Zone::Maximize => hits.buttons[1] = Some(bounds),
        Zone::Close => hits.buttons[2] = Some(bounds),
    }
}

/// What the last frame published.
pub fn header_hits() -> HeaderHits {
    lock_hits().clone()
}

fn inside(bounds: &Bounds4, x: f32, y: f32) -> bool {
    x >= bounds[0] && x < bounds[2] && y >= bounds[1] && y < bounds[3]
}

/// What a point of the client area is, as a hit-test code, in logical pixels from the client's
/// top-left corner. The buttons first (their top rows are buttons, not the resize edge: Windows 11
/// shows the Snap Layouts of `□` there), then the top resize band (`edge`, not when maximized: the
/// screen's edge is the stop), the controls, the rest of the header, then the page.
pub fn header_hit(hits: &HeaderHits, x: f32, y: f32, maximized: bool, edge: f32) -> u32 {
    for (code, bounds) in [HTMINBUTTON, HTMAXBUTTON, HTCLOSE]
        .into_iter()
        .zip(&hits.buttons)
    {
        if bounds.as_ref().is_some_and(|bounds| inside(bounds, x, y)) {
            return code;
        }
    }
    if !maximized && (0. ..=edge).contains(&y) {
        return HTTOP;
    }
    if hits.controls.iter().any(|bounds| inside(bounds, x, y)) {
        return HTCLIENT;
    }
    if hits
        .caption
        .as_ref()
        .is_some_and(|bounds| inside(bounds, x, y))
    {
        return HTCAPTION;
    }
    HTCLIENT
}

/// The frame GPUI leaves around the client area of a window with no title bar, in pixels: the resize
/// frame on the left, right and bottom, one pixel (per 96 dpi) on top (Windows 11). The same numbers as
/// GPUI's `WM_NCCALCSIZE` (`get_client_area_insets`), which computes the client area, so a size asked
/// for here is the one it ends with.
fn frameless_insets(dpi: u32) -> Insets {
    // SAFETY: plain system metrics.
    let thickness = unsafe {
        GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    };
    Insets {
        left: thickness,
        top: (dpi as f32 / 96.).round() as i32,
        right: thickness,
        bottom: thickness,
    }
}

/// The answer of the frameless Full window to `WM_NCHITTEST`: the system's own edges and corners (it
/// knows the frame it laid out), then the header as the render published it.
fn frameless_hit(hwnd: HWND, lparam: LPARAM) -> u32 {
    // SAFETY: the default procedure and plain queries on the window being hit-tested.
    unsafe {
        let hit = DefWindowProcW(hwnd, WM_NCHITTEST, WPARAM(0), lparam).0 as u32;
        if is_resize_edge(hit) {
            return hit;
        }
        let dpi = GetDpiForWindow(hwnd);
        let scale = dpi.max(96) as f32 / 96.;
        let mut point = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        };
        let _ = ScreenToClient(hwnd, &mut point);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        // The one row of non-client area on top is the top resize edge, as GPUI also answers.
        if point.y < 0 && !IsZoomed(hwnd).as_bool() {
            return HTTOP;
        }
        if point.x < 0 || point.y < 0 || point.x >= client.right || point.y >= client.bottom {
            return hit;
        }
        header_hit(
            &lock_hits(),
            point.x as f32 / scale,
            point.y as f32 / scale,
            IsZoomed(hwnd).as_bool(),
            frameless_insets(dpi).left as f32 / scale,
        )
    }
}

/// The release of a header button: the system command the title bar's own button would send, posted
/// so that it runs after the mouse message returns (GPUI's resize callback borrows the application).
fn press_caption_button(hwnd: HWND, hit: u32) {
    // SAFETY: reads the state of this process's window and posts a message to it.
    unsafe {
        let (message, command) = match hit {
            HTMINBUTTON => (WM_SYSCOMMAND, SC_MINIMIZE),
            HTMAXBUTTON if IsZoomed(hwnd).as_bool() => (WM_SYSCOMMAND, SC_RESTORE),
            HTMAXBUTTON => (WM_SYSCOMMAND, SC_MAXIMIZE),
            _ => (WM_CLOSE, 0),
        };
        let _ = PostMessageW(Some(hwnd), message, WPARAM(command), LPARAM(0));
    }
}

// --- The compact window's size rules ----------------------------------------------------------

/// The window is in compact mode: the subclass answers its frame messages.
static COMPACT_FRAME: AtomicBool = AtomicBool::new(false);

/// Makes the window answer the compact frame messages without switching its styles: the
/// in-process captures of Carve draw it in an off-screen window (`carve::demo`).
pub fn force_compact_rules(on: bool) {
    COMPACT_FRAME.store(on, Ordering::Release);
}

/// Lets the window be as small as a folded column without folding it: the in-process capture of the
/// folded column draws it in an off-screen window, which is never moved onto a screen.
pub fn force_folded_rules(on: bool) {
    FOLDED.store(on, Ordering::Release);
}

/// Sizes the window so that its client area is `size` logical pixels (compact rules: the client
/// area is the whole rectangle), without moving or activating it.
pub fn resize_client(hwnd: isize, size: (f32, f32), scale: f32) {
    // SAFETY: resizes this process's window outside any application borrow.
    unsafe {
        let _ = SetWindowPos(
            HWND(hwnd as _),
            None,
            0,
            0,
            (size.0 * scale).round() as i32,
            (size.1 * scale).round() as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Subclasses the window once. GPUI does not know the compact mode: it keeps the minimum size
/// and the frame offsets of the full window it created.
fn install_subclass(hwnd: HWND) {
    // SAFETY: live HWND of this thread; static procedure, with no attached data.
    let installed = unsafe { SetWindowSubclass(hwnd, Some(frame_proc), SUBCLASS_ID, 0) };
    if !installed.as_bool() {
        eprintln!("[loof-settings] frame: the compact size rules are not installed");
    }
}

unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let compact = COMPACT_FRAME.load(Ordering::Acquire);
    let folded = FOLDED.load(Ordering::Acquire);
    let frameless = frameless() && !compact;
    match message {
        // No non-client area: the client area is the whole rectangle.
        WM_NCCALCSIZE if compact => return LRESULT(0),
        // A press on a resize edge goes to the system, not to GPUI: the edges lie inside the client
        // area, so GPUI hands the press to the view, whose root takes the focus and marks it handled,
        // and the system would never start the size loop.
        WM_NCLBUTTONDOWN if compact && is_resize_edge(wparam.0 as u32) && !folded => {
            // SAFETY: the default procedure, with the message as it came.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        WM_NCHITTEST if compact && !folded => {
            // SAFETY: reads the rectangle of the window being hit-tested.
            let mut rect = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
            // SAFETY: reads the window's DPI.
            let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.;
            // The cursor position, in screen coordinates: two signed 16-bit halves.
            let point = (
                (lparam.0 & 0xFFFF) as i16 as i32,
                ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            );
            let edge = (RESIZE_EDGE * scale).round() as i32;
            if let Some(hit) = edge_hit(point, rect, edge) {
                return LRESULT(hit as isize);
            }
        }
        // Full with no native title bar: the header is gloof's, and Windows is told what each part of
        // it is. The answer is computed from the point of the message, never from GPUI's last pointer
        // position, so it can be probed.
        WM_NCHITTEST if frameless => {
            return LRESULT(frameless_hit(hwnd, lparam) as isize);
        }
        // The header drag, its double click and the edges go to the system; the three buttons are
        // pressed here and released here, so the root of the view, which takes the focus and marks
        // the press handled, cannot swallow them.
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if frameless => {
            let hit = wparam.0 as u32;
            if hit == HTCAPTION || is_resize_edge(hit) {
                // SAFETY: the default procedure, with the message as it came: the move loop, or the
                // maximize / restore of a double click.
                return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            }
            if matches!(hit, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) {
                CAPTION_PRESSED.store(hit, Ordering::Release);
                return LRESULT(0);
            }
        }
        WM_NCLBUTTONUP if frameless => {
            let pressed = CAPTION_PRESSED.swap(0, Ordering::AcqRel);
            let hit = wparam.0 as u32;
            if pressed != 0 && pressed == hit {
                press_caption_button(hwnd, hit);
                return LRESULT(0);
            }
        }
        // The end of a move or of a resize loop: the user placed the window. Written here, with
        // the window and nothing of GPUI (the procedure never borrows the application).
        WM_EXITSIZEMOVE => note_placed(hwnd, compact, folded),
        // The window goes: the rectangle it leaves is the one to come back to.
        WM_DESTROY => note_closing(hwnd, compact, folded),
        // A screen was plugged in, out, or changed: Home asks the core for the screens again.
        // A top-level window receives it even hidden.
        WM_DISPLAYCHANGE => displays_changed(),
        WM_GETMINMAXINFO => {
            // SAFETY: the system hands a `MINMAXINFO` and expects it filled.
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            // SAFETY: `lparam` points to the `MINMAXINFO` of this message.
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            if let Some((width, height)) = min_track_size(hwnd, compact, folded) {
                info.ptMinTrackSize.x = width;
                info.ptMinTrackSize.y = height;
            }
            return result;
        }
        _ => {}
    }
    // SAFETY: standard relay of the subclass.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// The user moved or resized the window (`WM_EXITSIZEMOVE`): its rectangle is what `Compact` gives
/// back, or what `Full` keeps ([`FullOrigin::User`]). Written to the file, once per gesture.
fn note_placed(hwnd: HWND, compact: bool, folded: bool) {
    let mut rect = RECT::default();
    // SAFETY: reads the state and the rectangle of the window being messaged.
    unsafe {
        if folded && compact || IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }
        if !compact && IsZoomed(hwnd).as_bool() {
            return;
        }
    }
    update_geometry(|geometry| {
        if compact {
            // The size the user gives the compact form is its size from now on ([`compact_size`]).
            geometry.compact_rect = Some(rect);
        } else {
            geometry.full_rect = Some(rect);
            geometry.full_origin = FullOrigin::User;
            geometry.full_maximized = false;
        }
    });
    persist_geometry();
}

thread_local! {
    /// Where [`displays_changed`] tells the shell, on the UI thread of the window ([`watch_displays`]).
    static DISPLAYS: std::cell::RefCell<Option<futures::channel::mpsc::UnboundedSender<()>>> =
        const { std::cell::RefCell::new(None) };
}

/// The screens changed (`WM_DISPLAYCHANGE`): the shell is told, outside the procedure.
fn displays_changed() {
    DISPLAYS.with(|sink| {
        if let Some(sink) = sink.borrow().as_ref() {
            let _ = sink.unbounded_send(());
        }
    });
}

/// What [`displays_changed`] sends: one `()` per change of the screens. Called once, on the UI thread.
pub fn watch_displays() -> futures::channel::mpsc::UnboundedReceiver<()> {
    let (sink, stream) = futures::channel::mpsc::unbounded();
    DISPLAYS.with(|slot| *slot.borrow_mut() = Some(sink));
    stream
}

/// The window is being destroyed: saves what is shown (a hidden window already saved itself when it
/// hid or switched).
fn note_closing(hwnd: HWND, compact: bool, folded: bool) {
    // SAFETY: reads the state and the rectangle of the window being destroyed.
    let (zoomed, rect) = unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return;
        }
        let mut rect = RECT::default();
        (
            IsZoomed(hwnd).as_bool(),
            GetWindowRect(hwnd, &mut rect).ok().map(|()| rect),
        )
    };
    update_geometry(|geometry| {
        if compact {
            if !folded && let Some(rect) = rect {
                geometry.compact_rect = Some(rect);
            }
        } else if zoomed {
            // The rectangle it restores to is the last one seen; the maximized one is no rectangle
            // to come back to.
            geometry.full_maximized = true;
            geometry.full_origin = FullOrigin::User;
        } else if let Some(rect) = rect {
            geometry.full_rect = Some(rect);
            geometry.full_maximized = false;
        }
    });
    persist_geometry();
}

/// The hit-test code is one of the resize edges or corners of [`edge_hit`].
fn is_resize_edge(hit: u32) -> bool {
    matches!(
        hit,
        HTLEFT | HTRIGHT | HTTOP | HTBOTTOM | HTTOPLEFT | HTTOPRIGHT | HTBOTTOMLEFT | HTBOTTOMRIGHT
    )
}

/// The minimum outer size of the window in its mode, in pixels. GPUI answers this message with the
/// frame offsets it measured at creation and refreshes them only on DPI or setting changes; the
/// frame has changed with the mode since, so the size is computed from the styles the window has
/// now (the compact window has no frame at all).
fn min_track_size(hwnd: HWND, compact: bool, folded: bool) -> Option<(i32, i32)> {
    // SAFETY: reads the DPI and the styles of the window being measured.
    let (dpi, style, ex) = unsafe {
        (
            GetDpiForWindow(hwnd),
            GetWindowLongPtrW(hwnd, GWL_STYLE),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
        )
    };
    let scale = dpi as f32 / 96.;
    // A folded column is as small as its line.
    let (min_width, min_height) = match (compact, folded) {
        (true, true) => FOLDED_SIZE,
        (true, false) => COMPACT_MIN,
        // Between the two forms the full window goes through the compact form's size.
        (false, _) if MORPHING.load(Ordering::Acquire) => COMPACT_MIN,
        (false, _) => full_min()?,
    };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: (min_width * scale).round() as i32,
        bottom: (min_height * scale).round() as i32,
    };
    if !compact {
        let insets = frame_insets(style, ex, dpi);
        rect.right += insets.left + insets.right;
        rect.bottom += insets.top + insets.bottom;
    }
    Some((rect.right - rect.left, rect.bottom - rect.top))
}

/// The client size at which full Settings opens (`layout::opening_size`), in logical pixels, bits of
/// two `f32`: where a window with no saved placement goes. It is told, not computed here, so that
/// the sizes live in one place.
static FULL_OPEN: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// Tells the frame the size at which full Settings opens.
pub fn set_full_open(size: (f32, f32)) {
    FULL_OPEN[0].store(size.0.to_bits(), Ordering::Release);
    FULL_OPEN[1].store(size.1.to_bits(), Ordering::Release);
}

/// The width of the sidebar of full Settings (`nav_mode::SIDEBAR_WIDTH`), in logical pixels, bits of
/// an `f32`: what `Full` adds to the column on its left. Told, like the other sizes, so that it lives
/// in one place.
static SIDEBAR: AtomicU32 = AtomicU32::new(0);

/// Tells the frame the width of the sidebar.
pub fn set_sidebar_width(width: f32) {
    SIDEBAR.store(width.to_bits(), Ordering::Release);
}

fn sidebar_width() -> f32 {
    f32::from_bits(SIDEBAR.load(Ordering::Acquire))
}

fn full_open() -> Option<(f32, f32)> {
    let width = f32::from_bits(FULL_OPEN[0].load(Ordering::Acquire));
    let height = f32::from_bits(FULL_OPEN[1].load(Ordering::Acquire));
    (width > 0. && height > 0.).then_some((width, height))
}

/// The minimum client size of full Settings (`main.rs`: its navigation mode decides the width),
/// in logical pixels, bits of two `f32`.
static FULL_MIN: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

fn set_full_min(size: (f32, f32)) {
    FULL_MIN[0].store(size.0.to_bits(), Ordering::Release);
    FULL_MIN[1].store(size.1.to_bits(), Ordering::Release);
}

/// The minimum client size of full Settings, in logical pixels, once known.
pub fn full_min() -> Option<(f32, f32)> {
    let width = f32::from_bits(FULL_MIN[0].load(Ordering::Acquire));
    let height = f32::from_bits(FULL_MIN[1].load(Ordering::Acquire));
    (width > 0. && height > 0.).then_some((width, height))
}

/// The resize edge or corner of `rect` that `point` is on, `edge` pixels thick, as a hit-test code.
fn edge_hit(point: (i32, i32), rect: RECT, edge: i32) -> Option<u32> {
    let (x, y) = point;
    if x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom {
        return None;
    }
    let left = x < rect.left + edge;
    let right = x >= rect.right - edge;
    let top = y < rect.top + edge;
    let bottom = y >= rect.bottom - edge;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(HTTOPLEFT),
        (_, true, true, _) => Some(HTTOPRIGHT),
        (true, _, _, true) => Some(HTBOTTOMLEFT),
        (_, true, _, true) => Some(HTBOTTOMRIGHT),
        (true, ..) => Some(HTLEFT),
        (_, true, ..) => Some(HTRIGHT),
        (_, _, true, _) => Some(HTTOP),
        (_, _, _, true) => Some(HTBOTTOM),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    // What GPUI gives Settings: an overlapped window with every chrome bit.
    fn full_style() -> isize {
        (windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0) as isize
    }

    #[test]
    fn compact_is_a_resizable_popup_and_both_forms_are_application_windows() {
        let ex = WS_EX_APPWINDOW.0 as isize;
        let (style, ex_style) = styles_for(full_style(), ex, Mode::Compact, full_style());
        let has = |bits: u32| style & bits as isize == bits as isize;
        assert!(has(WS_POPUP.0));
        assert!(has(windows::Win32::UI::WindowsAndMessaging::WS_THICKFRAME.0));
        assert!(!has(WS_CAPTION.0) && !has(WS_SYSMENU.0));
        assert!(!has(WS_MAXIMIZEBOX.0) && !has(WS_MINIMIZEBOX.0));
        // The shell lists the column as it lists the window (review).
        assert!(ex_style & WS_EX_TOOLWINDOW.0 as isize == 0);
        assert!(ex_style & WS_EX_APPWINDOW.0 as isize != 0);

        let (back, back_ex) = styles_for(full_style(), ex, Mode::Full, style);
        // Visibility stays the window's own; the rest is GPUI's creation style again.
        assert_eq!(back, full_style());
        assert_eq!(back_ex, ex);
    }

    #[test]
    fn a_hidden_window_stays_hidden_through_a_style_change() {
        let hidden = full_style() & !(WS_VISIBLE.0 as isize);
        let (style, _) = styles_for(full_style(), 0, Mode::Compact, hidden);
        assert_eq!(style & WS_VISIBLE.0 as isize, 0);
    }

    #[test]
    fn the_compact_form_opens_against_the_object_at_the_point_of_the_call() {
        let work = rect(0, 0, 1_920, 1_040);
        // A Dock at the bottom: above it, `gap` from it, centred on the click.
        let dock = rect(560, 960, 1_360, 1_040);
        let placed = beside(work, (520, 640), (900, 1_000), Some(dock), 12);
        assert_eq!(placed, rect(640, 308, 1_160, 948));
        assert!(!overlaps(&placed, &dock));
        // A Bar at the top: under it.
        let bar = rect(0, 0, 1_920, 40);
        assert_eq!(
            beside(work, (520, 640), (300, 20), Some(bar), 12),
            rect(40, 52, 560, 692)
        );
        // A Dock of the left edge: on its right, centred on the click vertically.
        let side = rect(0, 300, 72, 800);
        assert_eq!(
            beside(work, (520, 640), (36, 500), Some(side), 12),
            rect(84, 180, 604, 820)
        );
        // A Dock of the right edge: on its left.
        let right = rect(1_848, 300, 1_920, 800);
        assert_eq!(
            beside(work, (520, 640), (1_880, 500), Some(right), 12),
            rect(1_316, 180, 1_836, 820)
        );
    }

    #[test]
    fn the_compact_form_stays_inside_the_work_area() {
        let work = rect(0, 0, 1_920, 1_040);
        // A click at the far right of a bottom Dock: the window stops at the edge of the screen.
        let dock = rect(0, 980, 1_920, 1_040);
        assert_eq!(
            beside(work, (520, 640), (1_910, 1_000), Some(dock), 12),
            rect(1_400, 328, 1_920, 968)
        );
        // Larger than the work area: brought down to it.
        let small = rect(0, 0, 400, 500);
        assert_eq!(beside(small, (520, 640), (10, 10), None, 12), small);
        // No object: the point is a corner, the window opens toward the middle.
        assert_eq!(
            beside(work, (520, 640), (1_800, 900), None, 12),
            rect(1_268, 248, 1_788, 888)
        );
        assert_eq!(
            beside(work, (520, 640), (100, 100), None, 12),
            rect(112, 112, 632, 752)
        );
        // On a screen with a negative origin.
        let left = rect(-1_920, 0, 0, 1_040);
        let placed = beside(left, (520, 640), (-10, 500), None, 12);
        assert!(placed.left >= -1_920 && placed.right <= 0);
    }

    #[test]
    fn the_compact_form_opens_at_its_default_size_until_it_is_resized() {
        assert_eq!(compact_size(None, 96), (520, 640));
        assert_eq!(compact_size(None, 144), (780, 960));
        // Never under the minimum.
        assert_eq!(sized((100., 100.), 96), (480, 440));
    }
    #[test]
    fn only_the_resize_edges_go_straight_to_the_system() {
        for hit in [
            HTLEFT,
            HTRIGHT,
            HTTOP,
            HTBOTTOM,
            HTTOPLEFT,
            HTTOPRIGHT,
            HTBOTTOMLEFT,
            HTBOTTOMRIGHT,
        ] {
            assert!(is_resize_edge(hit));
        }
        // `HTCLIENT`, `HTCAPTION`, `HTCLOSE`: GPUI's.
        for hit in [1, 2, 20] {
            assert!(!is_resize_edge(hit));
        }
    }

    #[test]
    fn full_comes_back_centered_and_never_larger_than_the_work_area() {
        let work = rect(100, 50, 1_100, 650);
        let placed = centered(work, rect(0, 0, 1_200, 400));
        assert_eq!((placed.left, placed.right), (100, 1_100));
        assert_eq!((placed.top, placed.bottom), (150, 550));
    }

    #[test]
    fn the_edges_of_the_compact_window_are_resize_handles() {
        let window = rect(100, 100, 500, 660);
        assert_eq!(edge_hit((300, 300), window, 6), None);
        assert_eq!(edge_hit((101, 300), window, 6), Some(HTLEFT));
        assert_eq!(edge_hit((499, 300), window, 6), Some(HTRIGHT));
        assert_eq!(edge_hit((300, 101), window, 6), Some(HTTOP));
        assert_eq!(edge_hit((300, 659), window, 6), Some(HTBOTTOM));
        assert_eq!(edge_hit((101, 101), window, 6), Some(HTTOPLEFT));
        assert_eq!(edge_hit((499, 101), window, 6), Some(HTTOPRIGHT));
        assert_eq!(edge_hit((101, 659), window, 6), Some(HTBOTTOMLEFT));
        assert_eq!(edge_hit((499, 659), window, 6), Some(HTBOTTOMRIGHT));
        // Outside the window, nothing.
        assert_eq!(edge_hit((99, 300), window, 6), None);
        assert_eq!(edge_hit((500, 300), window, 6), None);
    }

    // --- Expand and Compact --------------------------------------------------------

    /// What GPUI's overlapped window takes around its client area at 100 %, the invisible borders
    /// included (measured by `AdjustWindowRectExForDpi`; the selftest reads the real ones).
    const NATIVE: Insets = Insets {
        left: 8,
        top: 31,
        right: 8,
        bottom: 8,
    };
    const FRAMELESS: Insets = Insets {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    /// Carve's minimum client area (704 by 480 logical pixels) at 100 %.
    const MIN: (i32, i32) = (704, 480);
    const SIDE: i32 = 184;

    /// The client area of the window `outer` with the frame `insets`.
    fn client_of(outer: RECT, insets: Insets) -> RECT {
        rect(
            outer.left + insets.left,
            outer.top + insets.top,
            outer.right - insets.right,
            outer.bottom - insets.bottom,
        )
    }

    /// The three screens of `compact.md` at 100 %: (work area, the column against its right edge).
    fn screens_of_the_table() -> [(RECT, RECT); 3] {
        [
            // 1 366 by 768, a work area of 728.
            (rect(0, 0, 1_366, 728), rect(846, 0, 1_366, 728)),
            (rect(0, 0, 1_920, 1_032), rect(1_400, 0, 1_920, 1_032)),
            (rect(0, 0, 2_560, 1_392), rect(2_040, 0, 2_560, 1_392)),
        ]
    }

    #[test]
    fn expand_adds_the_sidebar_on_the_left_of_the_column_and_keeps_the_right_edge() {
        let table = [(662, 846), (1_216, 1_400), (1_856, 2_040)];
        for ((work, column), (left, column_left)) in screens_of_the_table().into_iter().zip(table) {
            assert_eq!(column.left, column_left);
            // Frameless: the window is the column and 184 px more on its left, nothing else.
            let full = expand_rect(column, work, SIDE, MIN, FRAMELESS);
            assert_eq!(
                full,
                rect(left, column.top, column.right, column.bottom),
                "work {work:?}"
            );
            assert_eq!(full.right - full.left, 704);
        }
    }

    #[test]
    fn with_the_native_frame_the_client_area_keeps_the_right_edge_and_the_title_bar_is_in_the_work_area()
     {
        for (work, column) in screens_of_the_table() {
            let full = expand_rect(column, work, SIDE, MIN, NATIVE);
            let client = client_of(full, NATIVE);
            // Same right edge, same bottom, 704 wide.
            assert_eq!(client.right, column.right);
            assert_eq!(client.bottom, column.bottom);
            assert_eq!(client.right - client.left, 704);
            // The column starts at the top of the work area: the title bar takes its first rows,
            // the window starts there.
            assert_eq!(full.top, work.top);
            assert_eq!(client.top, work.top + NATIVE.top);
            // The client area is inside the work area; only the invisible borders hang out.
            assert!(client.left >= work.left && client.right <= work.right);
            assert!(client.top >= work.top && client.bottom <= work.bottom);
        }
    }

    #[test]
    fn a_column_under_a_bar_keeps_its_top_and_the_title_bar_goes_above_it() {
        // A Bar object across the top: the column starts 60 px down (`column` with `avoid`).
        let work = rect(0, 0, 1_920, 1_040);
        let column = rect(1_400, 60, 1_920, 1_040);
        let full = expand_rect(column, work, SIDE, MIN, NATIVE);
        let client = client_of(full, NATIVE);
        assert_eq!((client.top, client.right), (60, 1_920));
        assert_eq!(full.top, 60 - NATIVE.top);
    }

    #[test]
    fn a_column_against_the_left_edge_folds_the_window_to_the_right_as_little_as_needed() {
        let work = rect(0, 0, 1_920, 1_032);
        // No room on the left at all: the window stands against the left edge, 704 wide.
        let column = rect(0, 0, 520, 1_032);
        let full = expand_rect(column, work, SIDE, MIN, FRAMELESS);
        assert_eq!(full, rect(0, 0, 704, 1_032));
        // 100 px of room: 84 px short, so 84 px to the right and not a pixel more.
        let column = rect(100, 0, 620, 1_032);
        let full = expand_rect(column, work, SIDE, MIN, FRAMELESS);
        assert_eq!(full, rect(0, 0, 704, 1_032));
        let column = rect(200, 0, 720, 1_032);
        let full = expand_rect(column, work, SIDE, MIN, FRAMELESS);
        assert_eq!(full, rect(16, 0, 720, 1_032));
        // A screen with a negative origin: the work area is the reference, not zero.
        let work = rect(-1_920, 0, 0, 1_032);
        let column = rect(-1_920, 0, -1_400, 1_032);
        let full = expand_rect(column, work, SIDE, MIN, FRAMELESS);
        assert_eq!(full, rect(-1_920, 0, -1_216, 1_032));
        // Never to the other side of the column: the right edge only moves for want of room.
        assert!(full.right > column.right);
    }

    #[test]
    fn at_150_percent_the_sidebar_is_276_px_and_the_window_follows_the_column() {
        let work = rect(0, 0, 1_920, 1_040);
        let column = rect(1_140, 0, 1_920, 1_040);
        let full = expand_rect(column, work, 276, (1_056, 720), FRAMELESS);
        assert_eq!(full, rect(864, 0, 1_920, 1_040));
        // A column at 150 % on a 2 880 px screen, the table's 1 920 by 1 080 at 150 % is the same.
        let work = rect(0, 0, 2_880, 1_548);
        let column = rect(2_100, 0, 2_880, 1_548);
        assert_eq!(
            expand_rect(column, work, 276, (1_056, 720), FRAMELESS),
            rect(1_824, 0, 2_880, 1_548)
        );
    }

    #[test]
    fn a_column_the_user_made_narrow_does_not_make_the_window_smaller_than_its_minimum() {
        // The column was resized down to 480: 480 + 184 is under the 704 the window accepts; the
        // system would clamp it by moving the right edge, so the sum does it on the left.
        let work = rect(0, 0, 1_920, 1_032);
        let column = rect(1_440, 0, 1_920, 1_032);
        let full = expand_rect(column, work, SIDE, MIN, FRAMELESS);
        assert_eq!(full, rect(1_216, 0, 1_920, 1_032));
        // A short column grows downwards from its top to the minimum height.
        let column = rect(1_400, 100, 1_920, 400);
        let full = expand_rect(column, work, SIDE, MIN, FRAMELESS);
        assert_eq!((full.top, full.bottom), (100, 580));
        // And up when the work area is not deep enough below it.
        let column = rect(1_400, 900, 1_920, 1_000);
        let full = expand_rect(column, work, SIDE, MIN, FRAMELESS);
        assert_eq!((full.top, full.bottom), (552, 1_032));
    }

    #[test]
    fn nothing_the_window_shows_goes_beyond_a_small_work_area() {
        // A work area narrower than the window: the window is brought down to it.
        let work = rect(0, 0, 640, 480);
        let column = rect(120, 0, 640, 480);
        let full = expand_rect(column, work, SIDE, MIN, NATIVE);
        let client = client_of(full, NATIVE);
        assert!(client.left >= work.left && client.right <= work.right);
        assert!(client.top >= work.top && client.bottom <= work.bottom);
        assert!(full.top >= work.top);
    }

    /// The sequence the window follows, without Win32: what `Frame` keeps and how `Expand` and
    /// `Compact` use it.
    struct Session {
        geometry: Geometry,
        work: RECT,
    }

    impl Session {
        fn new(work: RECT) -> Self {
            Self {
                geometry: Geometry::EMPTY,
                work,
            }
        }

        /// `Expand`: the rectangle `Full` gets, the way `Frame::target_rect` picks it.
        fn expand(&mut self, insets: Insets) -> RECT {
            let column = self.geometry.compact_rect.expect("a column");
            match full_choice(self.geometry.full_origin, self.geometry.full_rect) {
                FullChoice::Remembered(rect) => rect,
                FullChoice::FromColumn => {
                    let rect = expand_rect(column, self.work, SIDE, MIN, insets);
                    self.geometry.full_origin = FullOrigin::Column;
                    self.geometry.full_rect = Some(rect);
                    rect
                }
            }
        }

        /// `Compact`: the column, as it was.
        fn compact(&self) -> RECT {
            self.geometry.compact_rect.expect("a column")
        }

        /// The user moved the full window (`WM_EXITSIZEMOVE`).
        fn user_places_full(&mut self, rect: RECT) {
            self.geometry.full_rect = Some(rect);
            self.geometry.full_origin = FullOrigin::User;
        }

        /// The user moved the column.
        fn user_places_column(&mut self, rect: RECT) {
            self.geometry.compact_rect = Some(rect);
        }
    }

    #[test]
    fn column_to_expanded_to_column_gives_the_same_pixels() {
        for (work, column) in screens_of_the_table() {
            for insets in [FRAMELESS, NATIVE] {
                let mut session = Session::new(work);
                session.user_places_column(column);
                let full = session.expand(insets);
                assert_ne!(full, column);
                assert_eq!(session.compact(), column, "work {work:?}");
                // And again, and again: nothing drifts.
                for _ in 0..5 {
                    assert_eq!(session.expand(insets), full);
                    assert_eq!(session.compact(), column);
                }
            }
        }
    }

    #[test]
    fn an_expanded_window_nobody_touched_is_recomputed_from_the_column_of_the_moment() {
        let work = rect(0, 0, 1_920, 1_032);
        let mut session = Session::new(work);
        session.user_places_column(rect(1_400, 0, 1_920, 1_032));
        let first = session.expand(NATIVE);
        // The user moved the column elsewhere in the meantime.
        session.user_places_column(rect(800, 0, 1_320, 1_032));
        let second = session.expand(NATIVE);
        assert_ne!(first, second);
        assert_eq!(client_of(second, NATIVE).right, 1_320);
        assert_eq!(session.compact(), rect(800, 0, 1_320, 1_032));
    }

    #[test]
    fn a_rectangle_the_user_placed_is_kept_and_the_column_still_comes_back_as_it_was() {
        let work = rect(0, 0, 1_920, 1_032);
        let mut session = Session::new(work);
        let column = rect(1_400, 0, 1_920, 1_032);
        session.user_places_column(column);
        session.expand(NATIVE);
        let moved = rect(300, 120, 1_200, 764);
        session.user_places_full(moved);
        for _ in 0..3 {
            assert_eq!(session.compact(), column);
            assert_eq!(session.expand(NATIVE), moved);
        }
        // Even if the column moved: the user's rectangle is kept, not a 704.
        session.user_places_column(rect(100, 0, 620, 1_032));
        assert_eq!(session.expand(NATIVE), moved);
    }

    #[test]
    fn the_opening_rectangle_of_settings_is_kept_too() {
        let work = rect(0, 0, 1_920, 1_032);
        let mut session = Session::new(work);
        // Settings opened at 900 by 644 (`Default`), then went to the column and came back.
        let opening = rect(510, 210, 1_410, 886);
        session.geometry.full_rect = Some(opening);
        session.user_places_column(rect(1_400, 0, 1_920, 1_032));
        assert_eq!(session.expand(NATIVE), opening);
        assert_eq!(session.geometry.full_origin, FullOrigin::Default);
        // Nothing remembered: the column makes it.
        let mut fresh = Session::new(work);
        fresh.user_places_column(rect(1_400, 0, 1_920, 1_032));
        assert_eq!(
            full_choice(fresh.geometry.full_origin, fresh.geometry.full_rect),
            FullChoice::FromColumn
        );
        assert_eq!(fresh.expand(NATIVE).right - NATIVE.right, 1_920);
    }

    #[test]
    fn a_maximized_window_is_the_users_and_leaving_it_keeps_the_origin_otherwise() {
        assert_eq!(
            origin_after_leaving(FullOrigin::Column, true),
            FullOrigin::User
        );
        assert_eq!(
            origin_after_leaving(FullOrigin::Default, true),
            FullOrigin::User
        );
        for origin in [FullOrigin::Column, FullOrigin::User, FullOrigin::Default] {
            assert_eq!(origin_after_leaving(origin, false), origin);
        }
    }

    #[test]
    fn the_origin_decides_whether_a_remembered_rectangle_is_used() {
        let remembered = Some(rect(10, 10, 910, 654));
        assert_eq!(
            full_choice(FullOrigin::User, remembered),
            FullChoice::Remembered(rect(10, 10, 910, 654))
        );
        assert_eq!(
            full_choice(FullOrigin::Default, remembered),
            FullChoice::Remembered(rect(10, 10, 910, 654))
        );
        // From the column: always recomputed, whatever was kept.
        assert_eq!(
            full_choice(FullOrigin::Column, remembered),
            FullChoice::FromColumn
        );
        // Nothing kept, nothing to use (or the screen it was on is gone).
        for origin in [FullOrigin::Column, FullOrigin::User, FullOrigin::Default] {
            assert_eq!(full_choice(origin, None), FullChoice::FromColumn);
        }
    }

    // --- The header of the window with no native title bar ---------------------------

    /// A header of 1 000 by 62 as the render publishes it: the whole header, `Go to…` and `Pick` and the
    /// toggle as controls, the three buttons at the right end.
    fn published() -> HeaderHits {
        HeaderHits {
            caption: Some([0., 0., 1_000., 62.]),
            controls: vec![
                [560., 16., 780., 46.],
                [790., 16., 850., 46.],
                [858., 16., 886., 46.],
            ],
            buttons: [
                Some([862., 0., 908., 62.]),
                Some([908., 0., 954., 62.]),
                Some([954., 0., 1_000., 62.]),
            ],
        }
    }

    #[test]
    fn the_buttons_are_where_they_were_drawn_and_not_where_a_constant_says() {
        let hits = published();
        assert_eq!(header_hit(&hits, 975., 30., false, 8.), HTCLOSE);
        assert_eq!(header_hit(&hits, 930., 30., false, 8.), HTMAXBUTTON);
        assert_eq!(header_hit(&hits, 880., 30., false, 8.), HTMINBUTTON);
        // Move the buttons and the answer follows.
        let mut moved = published();
        moved.buttons = [None, None, Some([900., 0., 1_000., 62.])];
        assert_eq!(header_hit(&moved, 930., 30., false, 8.), HTCLOSE);
        assert_eq!(header_hit(&moved, 855., 30., false, 8.), HTCAPTION);
    }

    #[test]
    fn a_control_is_the_clients_and_the_rest_of_the_header_moves_the_window() {
        let hits = published();
        assert_eq!(header_hit(&hits, 600., 30., false, 8.), HTCLIENT);
        assert_eq!(header_hit(&hits, 820., 30., false, 8.), HTCLIENT);
        assert_eq!(header_hit(&hits, 100., 30., false, 8.), HTCAPTION);
        assert_eq!(header_hit(&hits, 785., 30., false, 8.), HTCAPTION);
        // Under the header, the page.
        assert_eq!(header_hit(&hits, 100., 62., false, 8.), HTCLIENT);
        // Nothing published (a development page, the first frame): the page.
        assert_eq!(
            header_hit(&HeaderHits::default(), 100., 30., false, 8.),
            HTCLIENT
        );
    }

    #[test]
    fn the_top_rows_are_the_resize_edge_except_over_a_button_and_when_maximized() {
        let hits = published();
        // Windows 11 shows the Snap Layouts of `□` from its top row: it must be the button.
        assert_eq!(header_hit(&hits, 930., 1., false, 8.), HTMAXBUTTON);
        assert_eq!(header_hit(&hits, 975., 0., false, 8.), HTCLOSE);
        assert_eq!(header_hit(&hits, 100., 1., false, 8.), HTTOP);
        assert_eq!(header_hit(&hits, 600., 6., false, 8.), HTTOP);
        assert_eq!(header_hit(&hits, 600., 9., false, 8.), HTCAPTION);
        // Maximized, the screen's edge is a stop, not an edge to pull.
        assert_eq!(header_hit(&hits, 100., 1., true, 8.), HTCAPTION);
        assert_eq!(header_hit(&hits, 600., 1., true, 8.), HTCAPTION);
    }

    #[test]
    fn the_frameless_window_stands_exactly_where_the_column_was() {
        // The row of border GPUI leaves on top of the client area hangs above the work area, so the
        // client area has the top of the column, to the pixel: what the toggle needs to not move.
        let work = rect(0, 0, 1_920, 1_032);
        let column = rect(1_400, 0, 1_920, 1_032);
        let insets = Insets {
            left: 8,
            top: 1,
            right: 8,
            bottom: 8,
        };
        let full = expand_rect_hanging(column, work, SIDE, MIN, insets, insets.top);
        let client = client_of(full, insets);
        assert_eq!(client, rect(1_216, 0, 1_920, 1_032));
        assert_eq!(full.top, -1);
        // Not against the top: the same, the border is above the column's top.
        let column = rect(1_400, 60, 1_920, 1_032);
        let full = expand_rect_hanging(column, work, SIDE, MIN, insets, insets.top);
        assert_eq!(client_of(full, insets).top, 60);
        // The native title bar never hangs: it stays inside the work area.
        let native = expand_rect_hanging(column, work, SIDE, MIN, NATIVE, 0);
        assert_eq!(native, expand_rect(column, work, SIDE, MIN, NATIVE));
    }

    /// The motion between the two forms (owner's review of 23 Nov) for the compact form against an
    /// object on each edge of the screen and a full window where the user left it: it starts on the
    /// rectangle the window has, lands on the one the form settles on to the pixel (nothing moves after
    /// the last step) and stays on the screen.
    #[test]
    fn the_change_of_form_moves_from_one_rectangle_to_the_other_whatever_the_edge_of_the_object() {
        let work = rect(0, 0, 1920, 1032);
        let full_client = rect(510, 194, 1410, 838);
        let insets = Insets {
            left: 8,
            top: 1,
            right: 8,
            bottom: 8,
        };
        let size = (520, 640);
        let gap = 12;
        // A Bar at the top, a Dock at the bottom, a Dock on the left, a Dock on the right.
        let objects = [
            (rect(0, 0, 1920, 32), (960, 16)),
            (rect(560, 980, 1360, 1032), (960, 1000)),
            (rect(0, 300, 64, 732), (32, 516)),
            (rect(1856, 300, 1920, 732), (1888, 516)),
        ];
        let as_array = |r: RECT| [r.left, r.top, r.right, r.bottom];
        for (object, point) in objects {
            let compact = beside(work, size, point, Some(object), gap);
            for target in [Mode::Full, Mode::Compact] {
                let (from, to) = match target {
                    Mode::Full => (as_array(compact), as_array(full_client)),
                    Mode::Compact => (as_array(full_client), as_array(compact)),
                };
                let morph = Morph {
                    hwnd: 0,
                    target,
                    from,
                    to,
                    insets,
                    duration_ms: crate::form_motion::MORPH_MS,
                };
                // The first step is where the window is: its client area does not move.
                assert_eq!(as_array(deflate(morph.outer_at(0.), insets)), from);
                // The last is the destination: for `Full` the outer rectangle an immediate change
                // gives, for `Compact` the compact form's own, which then takes its style in place.
                let landing = morph.outer_at(1.);
                assert_eq!(as_array(deflate(landing, insets)), to, "{target:?}");
                if target == Mode::Full {
                    let full_outer = RECT {
                        left: full_client.left - insets.left,
                        top: full_client.top - insets.top,
                        right: full_client.right + insets.right,
                        bottom: full_client.bottom + insets.bottom,
                    };
                    assert!(same_rect(&landing, &full_outer));
                }
                // Every step is inside the work area, give or take the invisible frame.
                for step in 0..=20 {
                    let client = deflate(morph.outer_at(step as f32 / 20.), insets);
                    assert!(client.left >= work.left && client.right <= work.right);
                    assert!(client.top >= work.top && client.bottom <= work.bottom);
                    assert!(client.right - client.left >= size.0.min(900));
                }
            }
            // The compact form is never over its object, at either end.
            assert!(!overlaps(&compact, &object));
        }
    }

    #[test]
    fn a_full_window_computed_from_the_column_slides_and_any_other_one_morphs() {
        let work = rect(0, 0, 1920, 1032);
        let framed = Insets {
            left: 8,
            top: 31,
            right: 8,
            bottom: 8,
        };
        for insets in [framed, Insets::default()] {
            // The column on the right of the screen, at the top: the window issued from it slides.
            let column = rect(1400, 0, 1920, 1032);
            let full = expand_rect(column, work, 184, (704, 440), insets);
            assert!(slides(column, full, insets), "{insets:?}");
            // A column lower than the title bar: the client area starts at its top.
            let low = rect(1400, 100, 1920, 1032);
            let full = expand_rect(low, work, 184, (704, 440), insets);
            assert!(slides(low, full, insets), "{insets:?}");
            // The opening rectangle of Settings, in the middle, has nothing of the column's.
            assert!(!slides(column, rect(510, 194, 1410, 838), insets));
            // A column against the left edge: the window is shifted to the right of it, the right
            // edges are not the same.
            let left = rect(0, 0, 520, 1032);
            let full = expand_rect(left, work, 184, (704, 440), insets);
            assert!(!slides(left, full, insets), "{insets:?}");
            // Not wider than the column: no sidebar to slide.
            assert!(!slides(
                column,
                rect(1400, 0, 1920, 1032),
                Insets::default()
            ));
        }
    }
}
