//! The Win32 half of `Picker`: the window that takes the pointer, the bubble beside it, and the one
//! function that reads the screen. The decisions (what a click, a right click and `Esc` do, the
//! area read, the geometry of the bubble, the rate) are taken over plain values in the parent
//! module and in [`zone`].
//!
//! The eyedropper lives on its own thread, with its own message loop: the windows are created, pump
//! and die there, and the answer leaves through a one-shot channel.
//!
//! **The cover.** One window over the virtual desktop (every screen, Carve's window included),
//! layered at 1/255 so that it takes the pointer (a fully transparent layered window lets it
//! through) and shows nothing. It is excluded from capture, so that the screen is read as the
//! desktop shows it and not through the cover; a layered window is not part of a plain copy of the
//! screen in any case. The cover answers `WM_SETCURSOR` with the cross, takes the click and holds
//! it until its button is released.
//!
//! **The bubble.** A small window that follows the pointer, like the picker of PowerToys: the pixels
//! around the pointer magnified without smoothing, the middle one marked, its code with a swatch,
//! and the hint. It is refreshed when the pointer moves and on the timer of `Esc`, at most about
//! sixty times a second, and repainted only when what it shows changed. It is sized for the screen
//! the pointer is on, takes its colors from the Theme, has rounded corners, and is placed where it
//! stays on that screen and never over the pixels it shows.
//!
//! **Scales.** The thread is per-monitor-v2 aware whatever the process manifest says, so the
//! coordinates of the cover, of the click and of the screen DC are all physical pixels of the
//! virtual desktop, and the pixels read are the ones around the pointer on a screen of any scale.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::Instant;

use futures::channel::oneshot;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BeginPaint, BitBlt, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreateRoundRectRgn, CreateSolidBrush, DC_BRUSH, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW,
    EndPaint, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, FillRect, FrameRect, FrameRgn, GetDC, GetDIBits,
    GetMonitorInfoW, GetStockObject, GetTextExtentPoint32W, HBRUSH, HFONT, HGDIOBJ, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    ReleaseDC, SRCCOPY, SelectObject, SetBkMode, SetDCBrushColor, SetTextColor, SetWindowRgn,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SetCapture, SetFocus, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetClientRect, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HWND_TOPMOST,
    IDC_CROSS, KillTimer, LWA_ALPHA, LoadCursorW, MSG, PostQuitMessage, RegisterClassW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOW,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetCursor, SetForegroundWindow, SetLayeredWindowAttributes,
    SetTimer, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE,
    WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use super::zone::{
    Layout, Rect, SIDE, Texts, Throttle, Zone, layout, place_bubble, scaled, zone_rect,
};
use super::{Gesture, HINT, Input, Picked, Step};

/// The id of the timer that listens to `Esc` when the cover has no keyboard focus, and that
/// refreshes the bubble when the pointer has not moved.
const ESCAPE_TIMER: usize = 1;
const ESCAPE_POLL_MS: u32 = 40;
/// The bubble is refreshed at most once per this many milliseconds (about sixty a second).
const REFRESH_MS: u64 = 16;
/// `HTTRANSPARENT`: the bubble lets the pointer through to the cover under it.
const HTTRANSPARENT: isize = -1;
/// What the bubble says when the pixel under the pointer is not on the desktop.
const NO_COLOR: &str = "No color";

/// The bubble's colors, `COLORREF`s resolved from the Theme.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
    pub background: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
}

/// What the windows share. Shared references only: a message can arrive while another is handled
/// (`SetWindowPos` sends some), so every field that changes is a cell.
struct State {
    style: Style,
    sender: RefCell<Option<oneshot::Sender<Picked>>>,
    gesture: RefCell<Gesture>,
    /// The button whose release ends the cover (its press was taken).
    holding: Cell<Option<Input>>,
    bubble: Cell<HWND>,
    /// The code and the hint.
    fonts: Cell<(HFONT, HFONT)>,
    /// The scale of the screen the bubble was sized for, and its layout there.
    dpi: Cell<u32>,
    layout: Cell<Layout>,
    /// What the bubble shows now. Dropped when the gesture ends.
    zone: RefCell<Option<Zone>>,
    throttle: RefCell<Throttle>,
    started: Instant,
}

impl State {
    /// The answer, once. Nothing read from the screen outlives it.
    fn finish(&self, picked: Picked) {
        self.zone.borrow_mut().take();
        if let Some(sender) = self.sender.borrow_mut().take() {
            let _ = sender.send(picked);
        }
    }
}

/// Starts the eyedropper on its own thread. `sender` gets the one outcome; if the mode cannot start
/// it gets a [`Picked::Failed`], and if even the thread cannot, it is dropped (the receiver says so).
pub(crate) fn start(style: Style, sender: oneshot::Sender<Picked>) {
    let _ = std::thread::Builder::new()
        .name("gloof-eyedropper".to_owned())
        .spawn(move || run(style, sender));
}

fn run(style: Style, sender: oneshot::Sender<Picked>) {
    let state = Box::into_raw(Box::new(State {
        style,
        sender: RefCell::new(Some(sender)),
        gesture: RefCell::new(Gesture::default()),
        holding: Cell::new(None),
        bubble: Cell::new(HWND::default()),
        fonts: Cell::new((HFONT::default(), HFONT::default())),
        dpi: Cell::new(0),
        layout: Cell::new(layout(
            96,
            Texts {
                hex: (1, 1),
                hint: (1, 1),
            },
        )),
        zone: RefCell::new(None),
        throttle: RefCell::new(Throttle::default()),
        started: Instant::now(),
    }));
    // SAFETY: the thread owns the windows it creates and pumps their messages; `state` outlives
    // every window (it is freed after the loop, once they are destroyed) and is only read through
    // shared references. All arguments are locals or static strings.
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        match open(state) {
            Ok(()) => {
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            Err(text) => (*state).finish(Picked::Failed(text)),
        }
        let state = Box::from_raw(state);
        let (code, hint) = state.fonts.get();
        for font in [code, hint] {
            if !font.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
        }
        // A cover destroyed from outside before any answer is a cancel.
        state.finish(Picked::Cancelled);
    }
}

/// The virtual desktop: every screen, in physical pixels.
fn virtual_desktop() -> Rect {
    // SAFETY: plain queries of the system.
    unsafe {
        Rect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn win_rect(rect: Rect) -> RECT {
    RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

/// Registers the classes, covers the desktop and shows the bubble.
///
/// # Safety
/// `state` is valid for as long as the windows it creates exist.
unsafe fn open(state: *const State) -> Result<(), String> {
    const FAILED: &str = "The desktop could not be covered to pick a color.";
    // SAFETY: standard window creation on this thread; see `run` for the lifetime of `state`.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|_| FAILED.to_owned())?;
        let cover_class = w!("gloof.eyedropper.cover");
        let bubble_class = w!("gloof.eyedropper.bubble");
        // A second run registers them again: it fails harmlessly while the first stands.
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(cover_proc),
            hInstance: instance.into(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: cover_class,
            ..Default::default()
        });
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(bubble_proc),
            hInstance: instance.into(),
            lpszClassName: bubble_class,
            ..Default::default()
        });
        let desktop = virtual_desktop();
        let cover = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            cover_class,
            w!("gloof eyedropper"),
            WS_POPUP,
            desktop.left,
            desktop.top,
            desktop.right - desktop.left,
            desktop.bottom - desktop.top,
            None,
            None,
            Some(instance.into()),
            Some(state.cast::<c_void>()),
        )
        .map_err(|_| FAILED.to_owned())?;
        let _ = SetLayeredWindowAttributes(cover, COLORREF(0), 1, LWA_ALPHA);
        let _ = SetWindowDisplayAffinity(cover, WDA_EXCLUDEFROMCAPTURE);
        let bubble = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            bubble_class,
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            Some(state.cast::<c_void>()),
        );
        let Ok(bubble) = bubble else {
            let _ = DestroyWindow(cover);
            return Err(FAILED.to_owned());
        };
        let _ = SetWindowDisplayAffinity(bubble, WDA_EXCLUDEFROMCAPTURE);
        (*state).bubble.set(bubble);
        let _ = ShowWindow(cover, SW_SHOW);
        let _ = SetForegroundWindow(cover);
        let _ = SetFocus(Some(cover));
        refresh(&*state, true);
        let _ = SetTimer(Some(cover), ESCAPE_TIMER, ESCAPE_POLL_MS, None);
    }
    Ok(())
}

/// The state a window was created with.
///
/// # Safety
/// `hwnd` is a window of this module, created with `state` as its parameter.
unsafe fn state_of<'a>(hwnd: HWND) -> Option<&'a State> {
    // SAFETY: the pointer was stored by `WM_NCCREATE` from the creation parameter, which `open`
    // keeps alive until the loop ends.
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() }
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// A Segoe UI font of `height` pixels at 96 dpi, scaled to `dpi`.
///
/// # Safety
/// The font is the caller's to delete.
unsafe fn make_font(height: i32, weight: i32, dpi: u32) -> HFONT {
    // SAFETY: plain call with static arguments.
    unsafe {
        CreateFontW(
            -scaled(height, dpi),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Segoe UI"),
        )
    }
}

/// The widest of `samples` in `font`, and the height of the line.
///
/// # Safety
/// `bubble` is a window of this thread.
unsafe fn measure(bubble: HWND, font: HFONT, samples: &[&str]) -> (i32, i32) {
    // SAFETY: the device context is taken, used and released here.
    unsafe {
        let device = GetDC(Some(bubble));
        let previous = SelectObject(device, HGDIOBJ(font.0));
        let mut widest = (0, 0);
        for sample in samples {
            let mut extent = SIZE::default();
            let _ = GetTextExtentPoint32W(device, &utf16(sample), &mut extent);
            widest = (widest.0.max(extent.cx), widest.1.max(extent.cy));
        }
        SelectObject(device, previous);
        ReleaseDC(Some(bubble), device);
        widest
    }
}

/// Sizes the bubble for the screen the pointer is on: the fonts, the layout and the corners.
///
/// # Safety
/// The bubble exists.
unsafe fn resize_for(state: &State, dpi: u32) {
    // SAFETY: fonts and regions are created here and owned by the state and the window.
    unsafe {
        let bubble = state.bubble.get();
        let code = make_font(13, FW_SEMIBOLD.0 as i32, dpi);
        let hint = make_font(11, FW_NORMAL.0 as i32, dpi);
        let (old_code, old_hint) = state.fonts.replace((code, hint));
        for old in [old_code, old_hint] {
            if !old.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
        let texts = Texts {
            hex: measure(bubble, code, &["#000000", "#ffffff", "#bbbbbb", NO_COLOR]),
            hint: measure(bubble, hint, &[HINT]),
        };
        state.layout.set(layout(dpi, texts));
        state.dpi.set(dpi);
    }
}

/// Reads the area around the pointer, moves the bubble beside it, and repaints it if what it shows
/// changed. `force`: whatever the rate. Does nothing once the gesture has decided (the bubble is
/// hidden then, and the pointer may still be moving over the held cover).
///
/// # Safety
/// The windows of `state` exist.
unsafe fn refresh(state: &State, force: bool) {
    if state.gesture.borrow().is_over() {
        return;
    }
    let now = state.started.elapsed().as_millis() as u64;
    let due = state
        .throttle
        .borrow_mut()
        .due(now, if force { 0 } else { REFRESH_MS });
    if !due {
        return;
    }
    let mut pointer = POINT::default();
    // SAFETY: plain queries and a window move on windows this thread owns.
    unsafe {
        if GetCursorPos(&mut pointer).is_err() {
            return;
        }
        let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
        let (mut dpi_x, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let dpi = dpi_x.max(96);
        let resized = dpi != state.dpi.get();
        if resized {
            resize_for(state, dpi);
        }
        let layout = state.layout.get();
        let zone = read_zone(pointer.x, pointer.y);
        let changed = *state.zone.borrow() != zone || resized;
        *state.zone.borrow_mut() = zone;

        let mut screen = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut screen);
        let bounds = Rect {
            left: screen.rcMonitor.left,
            top: screen.rcMonitor.top,
            right: screen.rcMonitor.right,
            bottom: screen.rcMonitor.bottom,
        };
        let (x, y) = place_bubble(
            (pointer.x, pointer.y),
            layout.size,
            bounds,
            layout.offset,
            layout.flip_gap,
        );
        let bubble = state.bubble.get();
        let _ = SetWindowPos(
            bubble,
            Some(HWND_TOPMOST),
            x,
            y,
            layout.size.0,
            layout.size.1,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if resized {
            // Rounded corners: the window takes the region.
            let region = CreateRoundRectRgn(
                0,
                0,
                layout.size.0 + 1,
                layout.size.1 + 1,
                2 * layout.radius,
                2 * layout.radius,
            );
            let _ = SetWindowRgn(bubble, Some(region), true);
        }
        if changed {
            let _ = InvalidateRect(Some(bubble), None, false);
        }
    }
}

/// A press or `Esc` reaches the gesture. `lparam` is the click's position in the cover, if it is one.
///
/// # Safety
/// `hwnd` is the cover.
unsafe fn on_input(hwnd: HWND, state: &State, input: Input, lparam: LPARAM) {
    let step = state.gesture.borrow_mut().press(input);
    // SAFETY: windows this thread owns.
    unsafe {
        match step {
            Step::Ignore => {}
            Step::Cancel => {
                state.finish(Picked::Cancelled);
                let _ = ShowWindow(state.bubble.get(), SW_HIDE);
                if input == Input::Escape {
                    let _ = DestroyWindow(hwnd);
                } else {
                    hold(hwnd, state, input);
                }
            }
            Step::Read => {
                let mut at = POINT {
                    x: i32::from(lparam.0 as u16 as i16),
                    y: i32::from((lparam.0 >> 16) as u16 as i16),
                };
                let _ = ClientToScreen(hwnd, &mut at);
                // The color of the middle of a reading of the one function that reads the screen.
                let picked = match read_zone(at.x, at.y).and_then(|zone| zone.center_hex()) {
                    Some(hex) => Picked::Color(hex),
                    None => {
                        Picked::Failed("The color under the pointer could not be read.".to_owned())
                    }
                };
                state.finish(picked);
                let _ = ShowWindow(state.bubble.get(), SW_HIDE);
                hold(hwnd, state, input);
            }
        }
    }
}

/// The press was taken: the cover keeps the mouse until the button goes up, wherever the pointer
/// went, so that no release can leave it standing over the desktop, taking every click.
///
/// # Safety
/// `hwnd` is the cover.
unsafe fn hold(hwnd: HWND, state: &State, button: Input) {
    state.holding.set(Some(button));
    // SAFETY: the cover is this thread's, and a button of it is down.
    unsafe { SetCapture(hwnd) };
}

/// A button went up: if it is the one whose press was taken, the cover has done its work.
///
/// # Safety
/// `hwnd` is the cover.
unsafe fn on_release(hwnd: HWND, state: &State, button: Input) {
    if state.holding.get() == Some(button) {
        state.holding.set(None);
        // SAFETY: the cover is this thread's.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

extern "system" fn cover_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the state is the one `open` passed at creation; see `state_of`.
    unsafe {
        if message == WM_NCCREATE {
            let create = lparam.0 as *const CREATESTRUCTW;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*create).lpCreateParams as isize);
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        let Some(state) = state_of(hwnd) else {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        };
        match message {
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(None, IDC_CROSS).ok());
                LRESULT(1)
            }
            WM_MOUSEMOVE => {
                refresh(state, false);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                on_input(hwnd, state, Input::Click, lparam);
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                on_input(hwnd, state, Input::RightClick, lparam);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                on_release(hwnd, state, Input::Click);
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                on_release(hwnd, state, Input::RightClick);
                LRESULT(0)
            }
            // The system took the mouse from the held cover: the release will never come here.
            WM_CAPTURECHANGED => {
                if state.holding.take().is_some() {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == usize::from(VK_ESCAPE.0) => {
                on_input(hwnd, state, Input::Escape, lparam);
                LRESULT(0)
            }
            // Esc when the cover has no keyboard focus (the system may refuse it the foreground);
            // and the bubble follows a desktop that changes under a pointer that does not move.
            WM_TIMER if wparam.0 == ESCAPE_TIMER => {
                if GetAsyncKeyState(i32::from(VK_ESCAPE.0)) as u16 & 0x8000 != 0 {
                    on_input(hwnd, state, Input::Escape, LPARAM(0));
                } else {
                    refresh(state, false);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), ESCAPE_TIMER);
                let _ = DestroyWindow(state.bubble.get());
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

extern "system" fn bubble_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: as `cover_proc`; the paint uses the device context `BeginPaint` gives, and the GDI
    // objects it creates are deleted before it ends.
    unsafe {
        if message == WM_NCCREATE {
            let create = lparam.0 as *const CREATESTRUCTW;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*create).lpCreateParams as isize);
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        match (message, state_of(hwnd)) {
            // The pointer never stops on the bubble: whatever is under it is the cover.
            (WM_NCHITTEST, _) => LRESULT(HTTRANSPARENT),
            // Everything is painted over, in one go, so that nothing flickers.
            (WM_ERASEBKGND, _) => LRESULT(1),
            (WM_PAINT, Some(state)) => {
                let mut paint = PAINTSTRUCT::default();
                let device = BeginPaint(hwnd, &mut paint);
                let mut area = RECT::default();
                let _ = GetClientRect(hwnd, &mut area);
                let (width, height) = (area.right - area.left, area.bottom - area.top);
                let memory = CreateCompatibleDC(Some(device));
                let canvas = CreateCompatibleBitmap(device, width, height);
                if memory.is_invalid() || canvas.is_invalid() {
                    paint_bubble(device, state);
                } else {
                    let previous = SelectObject(memory, HGDIOBJ(canvas.0));
                    paint_bubble(memory, state);
                    let _ = BitBlt(device, 0, 0, width, height, Some(memory), 0, 0, SRCCOPY);
                    SelectObject(memory, previous);
                }
                if !canvas.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(canvas.0));
                }
                if !memory.is_invalid() {
                    let _ = DeleteDC(memory);
                }
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

/// Draws the bubble on `device`: the magnified area with its middle marked, the swatch and the code,
/// the hint, and the rounded border.
///
/// # Safety
/// `device` is a device context of at least the size of the layout.
unsafe fn paint_bubble(device: windows::Win32::Graphics::Gdi::HDC, state: &State) {
    let layout = state.layout.get();
    let style = state.style;
    // SAFETY: the brushes are created here and deleted at the end; the stock brush is not owned.
    unsafe {
        let everything = win_rect(Rect::new(0, 0, layout.size.0, layout.size.1));
        let background = CreateSolidBrush(COLORREF(style.background));
        let border = CreateSolidBrush(COLORREF(style.border));
        let text = CreateSolidBrush(COLORREF(style.text));
        let muted = CreateSolidBrush(COLORREF(style.muted));
        let flat = HBRUSH(GetStockObject(DC_BRUSH).0);
        FillRect(device, &everything, background);

        let zone = state.zone.borrow();
        for row in 0..SIDE {
            for column in 0..SIDE {
                let cell = win_rect(layout.cell_rect(column, row));
                match zone.as_ref().and_then(|zone| zone.cell(column, row)) {
                    Some([red, green, blue]) => {
                        SetDCBrushColor(device, rgb(red, green, blue));
                        FillRect(device, &cell, flat);
                    }
                    // A pixel the desktop does not have: an empty cell, never a color.
                    None => {
                        FrameRect(device, &cell, muted);
                    }
                }
            }
        }
        // The middle pixel, ringed twice so that it reads on any color.
        let middle = layout.cell_rect(super::zone::CENTER, super::zone::CENTER);
        let outer = win_rect(middle);
        let inner = win_rect(Rect {
            left: middle.left + 1,
            top: middle.top + 1,
            right: middle.right - 1,
            bottom: middle.bottom - 1,
        });
        FrameRect(device, &outer, text);
        FrameRect(device, &inner, background);
        // The edge of the magnified area.
        let edge = win_rect(Rect {
            left: layout.grid.left - 1,
            top: layout.grid.top - 1,
            right: layout.grid.right + 1,
            bottom: layout.grid.bottom + 1,
        });
        FrameRect(device, &edge, border);

        // The swatch and the code of the middle pixel.
        let center = zone.as_ref().and_then(Zone::center);
        let chip = win_rect(layout.chip);
        match center {
            Some([red, green, blue]) => {
                SetDCBrushColor(device, rgb(red, green, blue));
                FillRect(device, &chip, flat);
                FrameRect(device, &chip, border);
            }
            None => {
                FrameRect(device, &chip, muted);
            }
        }
        let (code_font, hint_font) = state.fonts.get();
        let previous = SelectObject(device, HGDIOBJ(code_font.0));
        SetBkMode(device, TRANSPARENT);
        SetTextColor(device, COLORREF(style.text));
        let label = center.map_or_else(|| NO_COLOR.to_owned(), loof_color::to_hex);
        let mut code = win_rect(layout.code);
        DrawTextW(
            device,
            &mut utf16(&label),
            &mut code,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(device, HGDIOBJ(hint_font.0));
        SetTextColor(device, COLORREF(style.muted));
        let mut hint = win_rect(layout.hint);
        DrawTextW(
            device,
            &mut utf16(HINT),
            &mut hint,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(device, previous);

        // The rounded border, on the same region as the window's corners.
        let outline = CreateRoundRectRgn(
            0,
            0,
            layout.size.0 + 1,
            layout.size.1 + 1,
            2 * layout.radius,
            2 * layout.radius,
        );
        let _ = FrameRgn(device, outline, border, 1, 1);
        let _ = DeleteObject(HGDIOBJ(outline.0));
        for brush in [background, border, text, muted] {
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
    }
}

/// A `COLORREF` from three channels.
fn rgb(red: u8, green: u8, blue: u8) -> COLORREF {
    COLORREF(u32::from(red) | (u32::from(green) << 8) | (u32::from(blue) << 16))
}

/// Reads the small area of the screen around `(x, y)`, physical pixels of the virtual desktop: 11
/// by 11 pixels, the one at `(x, y)` in the middle, as a [`Zone`]. `None` if the screen could not be
/// read.
///
/// **This is the only place gloof reads the screen**, and the limit is written
/// here: it runs only during the gesture of `Picker` (when the pointer moves, on its timer, and
/// once for the click that takes the color of the middle), it reads only this small area around the
/// pointer, it keeps nothing after the gesture (the buffer is freed before the function returns, and
/// the zone the bubble shows is dropped when the gesture ends), and it logs nothing. Do not add
/// another reader.
fn read_zone(x: i32, y: i32) -> Option<Zone> {
    let area = zone_rect((x, y));
    let side = SIDE as i32;
    // SAFETY: the device context of the whole screen is taken, the area is copied into a bitmap of
    // our own and read out of it, and everything taken is released before returning.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, side, side);
        let mut zone = None;
        if !memory.is_invalid() && !bitmap.is_invalid() {
            let previous = SelectObject(memory, HGDIOBJ(bitmap.0));
            let copied = BitBlt(
                memory,
                0,
                0,
                side,
                side,
                Some(screen),
                area.left,
                area.top,
                SRCCOPY,
            )
            .is_ok();
            // `GetDIBits` wants the bitmap out of the device context.
            SelectObject(memory, previous);
            if copied {
                let mut info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: side,
                        // Negative: rows from the top, as the zone reads them.
                        biHeight: -side,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut buffer = vec![0u8; SIDE * SIDE * 4];
                let rows = GetDIBits(
                    memory,
                    bitmap,
                    0,
                    SIDE as u32,
                    Some(buffer.as_mut_ptr().cast::<c_void>()),
                    &mut info,
                    DIB_RGB_COLORS,
                );
                if rows == side {
                    zone = Zone::from_bgra(area, &buffer, virtual_desktop());
                }
            }
        }
        if !bitmap.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
        }
        if !memory.is_invalid() {
            let _ = DeleteDC(memory);
        }
        ReleaseDC(None, screen);
        zone
    }
}
