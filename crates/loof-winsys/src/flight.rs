//! Minimize toward, and restore from, the application's icon in a gloof surface.
//!
//! Windows animates a minimize toward the button of the native taskbar, which gloof hides.
//! The shell's own hook cannot move that target: a `RegisterShellHookWindow` window does
//! receive `HSHELL_GETMINRECT` while explorer runs, but the rectangle it answers is not followed
//! (measured on Windows 10.0.28020: any answered rectangle turns the flight into a fade in place),
//! and `SetTaskmanWindow` is refused while explorer holds the role.
//!
//! So the native transitions of the windows gloof shows an icon for are switched off ahead of time
//! (`DWMWA_TRANSITIONS_FORCEDISABLED`), and a DWM thumbnail of the window flies between the window
//! and the icon, on a click-through overlay that has no surface of its own
//! (`WS_EX_NOREDIRECTIONBITMAP`). DWM keeps the last picture of a minimized window, so the same
//! thumbnail serves both ways.
//!
//! - The surfaces tell where they show the icons of which windows (`dock.icons`, [`set_icons`]).
//!   A window with an icon, not minimized, has its transitions off; the others keep Windows' own.
//! - Any minimize of such a window (its own button, Win+Down, a click on its icon) flies into the
//!   icon: the click gives the icon it came from, the others take the icon on the window's monitor,
//!   else one on another monitor (a Dock that lists the applications of every screen).
//! - A restore asked from an icon flies out of it, then a still picture of the window, taken from
//!   the screen as the flight lands, holds its place while the window is restored under it and
//!   paints itself again, and fades into it. A minimized window keeps Windows' own transition: a
//!   restore asked elsewhere (Alt+Tab, Win+Up) plays the native one.
//! - The picture flies with the window's drop shadow, DWM's own measured ([`shadow`]): whole at
//!   the window's end, so that the real one neither pops in under a restored window nor goes at once
//!   with a minimized one.
//! - The transitions come back when the window loses its icon, when gloof stops
//!   ([`release_all`]), and in the rescue after a crash ([`restore_everywhere`], which finds the
//!   windows by a mark gloof leaves on them).
//!
//! What showed as a flash, measured frame by frame (Notepad):
//! - The thumbnail is live: a restored window first shows its minimized caption stretched to its
//!   size, then an empty frame until it has painted (about 120 ms). Hence the still picture, and
//!   the wait for the window to look again as it did (`PrintWindow` of a cloaked thumbnail,
//!   compared with the same print made before the restore).
//! - A minimize by the window's own button is seen by an out-of-context hook once the window is
//!   already gone: creating, placing and showing an overlay then cost 2 to 3 frames without either.
//!   A station thread keeps an overlay ready over the whole desktop (cloaked, empty), so the
//!   thumbnail shows about 3 ms after the event: one frame without the window remains, the DWM
//!   pipeline's. Closing it would need the minimize before it happens: an in-context `WH_CBT`
//!   hook (`HCBT_MINMAX`), a DLL loaded into every application, which gloof refuses.
//! - The thumbnail stands where DWM draws the window (`DWMWA_EXTENDED_FRAME_BOUNDS`, or the
//!   thumbnail's source size), not its rectangle with the invisible resize borders.
//!
//! Cost: nothing between flights but one attribute write when a window gains or loses its icon and
//! one idle station thread with a cloaked overlay (made once a surface shows an icon); one
//! short-lived thread per flight, about 13 frames paced by `DwmFlush`, and for a restore a screen
//! duplication and a few window prints (tens of milliseconds, during the flight and the wait).
//! Native behavior stays when the system animations are off, when the window has no icon on a
//! screen, or when its transitions cannot be switched off (a window of a higher integrity level).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
    DWM_TNP_VISIBLE, DWMWA_CLOAK, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_NCRENDERING_ENABLED,
    DWMWA_TRANSITIONS_FORCEDISABLED, DwmFlush, DwmGetWindowAttribute, DwmQueryThumbnailSourceSize,
    DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ANIMATIONINFO, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows,
    GWL_EXSTYLE, GWL_STYLE, GetForegroundWindow, GetMessageW, GetPropW, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, HWND_TOPMOST, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, LWA_ALPHA, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    RegisterClassW, RemovePropW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SPI_GETANIMATION, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SetLayeredWindowAttributes, SetPropW, SetWindowPos, ShowWindow, ShowWindowAsync,
    SystemParametersInfoW, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WINDOWPLACEMENT,
    WM_APP, WNDCLASSW, WPF_RESTORETOMAXIMIZED, WS_CAPTION, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    WS_THICKFRAME,
};
use windows::core::{BOOL, PCWSTR, w};

#[doc(hidden)]
pub mod shadow;

/// How long a flight lasts: about the native minimize.
const FLIGHT: Duration = Duration::from_millis(220);
/// The longest the window may take to reach its new state once asked (`ShowWindowAsync`): past
/// it, the overlay goes and the transitions come back anyway.
const SETTLE: Duration = Duration::from_millis(400);
/// Opacity of the thumbnail at the icon's end of the flight.
const FADED: f32 = 90.;
/// The largest icon a flight aims at, pixels: past it the rectangle is not an icon.
const MAX_ICON: i32 = 1_024;
/// Composed frames the thumbnail stays whole over the restored window, for the window's own
/// picture to be presented: the hand-back of the warped popup entrances (`HANDBACK_FRAMES`).
const HANDBACK_FRAMES: u8 = 2;
/// How long the thumbnail takes to fade into the restored window: the fade of the glass that
/// carried a warped popup into the popup's own material (`CARRIER_FADE_MS`).
const HANDOVER: Duration = Duration::from_millis(120);
/// The longest a restored window is waited for to paint itself again under its still picture:
/// past it, the picture fades anyway.
const PAINT_WAIT: Duration = Duration::from_millis(300);
/// Share of the sampled pixels that may differ from the still picture in a window that renders
/// the same twice in a row: the picture was made while the window was minimized, so inactive, and
/// the window comes back active (title bar, caption buttons, backdrop material). Waiting for a
/// match there held the inactive picture over the active window until the wait ran out, then
/// faded it: the window seemed dimmed for half a second (owner's recipe: 3.6% apart on
/// every render).
const CLOSE: f32 = 0.08;
/// Renders in a row the same that count as painted however far from the still picture: a window
/// whose content changed while it was minimized never matches it (about 100 ms at 60 Hz; the
/// empty frame of a window that has not painted yet is over before the wait starts).
const STEADY_RENDERS: u32 = 6;
/// Renders of the restored window looked at before one may count as painted: right after the
/// restore, DWM may still show the picture it kept of the minimized window.
const MIN_RENDERS: u32 = 3;
/// Share of the sampled pixels that may differ between two pictures of the same look: a caret,
/// not missing content.
const SAME: f32 = 0.01;
/// The opacity of the flight's shadow over the compositions from the one the restored window is
/// placed back in, while DWM brings the window's own shadow in: partly there in that frame, whole
/// in the next. Measured on Notepad: dropped at once, the shadow went lighter for one frame (60%);
/// at 96 first, 78% for one frame and never drawn twice.
const SHADOW_HANDOVER: [u8; 2] = [96, 0];
/// The mark left on a window whose transitions gloof switched off, for the rescue to find it.
const MARK: PCWSTR = w!("gloof.flight.transitions");

/// A rectangle in physical screen pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    fn width(self) -> i32 {
        self.right - self.left
    }

    fn height(self) -> i32 {
        self.bottom - self.top
    }

    fn is_empty(self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    fn center(self) -> (i32, i32) {
        (self.left + self.width() / 2, self.top + self.height() / 2)
    }

    fn contains(self, (x, y): (i32, i32)) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    fn union(self, other: Rect) -> Rect {
        Rect::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    fn offset(self, dx: i32, dy: i32) -> Rect {
        Rect::new(
            self.left + dx,
            self.top + dy,
            self.right + dx,
            self.bottom + dy,
        )
    }
}

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Rect::new(r.left, r.top, r.right, r.bottom)
    }
}

impl From<Rect> for RECT {
    fn from(r: Rect) -> Self {
        RECT {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

/// The monitor (of `monitors`) that holds the center of `rect`.
fn monitor_of(rect: Rect, monitors: &[Rect]) -> Option<usize> {
    monitors.iter().position(|m| m.contains(rect.center()))
}

/// Whether a flight between the window at `window` and the icon at `icon` can be played: a real
/// icon and a real window, each on a screen (not necessarily the same one: a Dock may list the
/// applications of every screen).
pub fn accepts(window: Rect, icon: Rect, monitors: &[Rect]) -> bool {
    if window.is_empty() || icon.is_empty() {
        return false;
    }
    if icon.width() > MAX_ICON || icon.height() > MAX_ICON {
        return false;
    }
    monitor_of(window, monitors).is_some() && monitor_of(icon, monitors).is_some()
}

/// The icon a window flies into or out of, among those the surfaces show for it: the first on the
/// window's own screen, else the first on another one. `None` when none can be flown to.
pub fn choose(window: Rect, icons: &[Rect], monitors: &[Rect]) -> Option<Rect> {
    let home = monitor_of(window, monitors)?;
    let mut usable = icons
        .iter()
        .copied()
        .filter(|icon| accepts(window, *icon, monitors));
    let first = usable.next()?;
    if monitor_of(first, monitors) == Some(home) {
        return Some(first);
    }
    Some(
        usable
            .find(|icon| monitor_of(*icon, monitors) == Some(home))
            .unwrap_or(first),
    )
}

/// Where the window lands in the icon: scaled as a whole (never stretched) to fit the icon,
/// centered in it.
pub fn fit(window: Rect, icon: Rect) -> Rect {
    if window.is_empty() || icon.is_empty() {
        return icon;
    }
    let scale = (icon.width() as f32 / window.width() as f32)
        .min(icon.height() as f32 / window.height() as f32);
    let w = (window.width() as f32 * scale).round().max(1.) as i32;
    let h = (window.height() as f32 * scale).round().max(1.) as i32;
    let (cx, cy) = icon.center();
    Rect::new(cx - w / 2, cy - h / 2, cx - w / 2 + w, cy - h / 2 + h)
}

/// The part of a window's rectangle that DWM draws, without its invisible resize borders, given
/// the size of the window's thumbnail source: as wide as it and centered, the bottom border as
/// thick as the side ones (a window rectangle without borders, a maximized window, stays whole).
pub fn visible_part(rect: Rect, (cx, cy): (i32, i32)) -> Rect {
    if cx <= 0 || cy <= 0 || cx > rect.width() || cy > rect.height() {
        return rect;
    }
    let side = (rect.width() - cx) / 2;
    let top = (rect.height() - cy - side).max(0);
    Rect::new(
        rect.left + side,
        rect.top + top,
        rect.left + side + cx,
        rect.top + top + cy,
    )
}

/// A picture, top-down rows of `0xAARRGGBB` pixels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

/// The share (0 → 1) of the sampled pixels of `a` and `b` that differ visibly: any channel by
/// more than 48. Pictures of different sizes differ entirely.
pub fn differing(a: &Picture, b: &Picture) -> f32 {
    const STEP: usize = 3;
    const VISIBLE: i32 = 48;
    if a.width != b.width || a.height != b.height || a.pixels.len() != b.pixels.len() {
        return 1.;
    }
    let (mut seen, mut differ) = (0u32, 0u32);
    for (p, q) in a.pixels.iter().zip(&b.pixels).step_by(STEP) {
        seen += 1;
        let far = [16u32, 8, 0]
            .iter()
            .any(|s| (((p >> s) & 0xff) as i32 - ((q >> s) & 0xff) as i32).abs() > VISIBLE);
        differ += u32::from(far);
    }
    if seen == 0 {
        return 0.;
    }
    differ as f32 / seen as f32
}

/// The still picture of a window as it is shown: opaque, except the pure black of its rounded
/// corners (the thumbnail does not paint them), which lets the desktop through.
pub fn still_pixels(picture: &Picture) -> Vec<u32> {
    const CORNER: i32 = 24;
    let (w, h) = (picture.width, picture.height);
    let corner = CORNER.min(w / 4).min(h / 4);
    picture
        .pixels
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (x, y) = (i as i32 % w.max(1), i as i32 / w.max(1));
            let in_corner = (x < corner || x >= w - corner) && (y < corner || y >= h - corner);
            if in_corner && p & 0x00ff_ffff == 0 {
                0
            } else {
                p | 0xff00_0000
            }
        })
        .collect()
}

/// The rectangle and opacity of the thumbnail at `t` (0 → 1) of a flight from `from` to `to`.
/// Toward the icon the flight accelerates and fades; out of it, it decelerates and lights up.
pub fn frame(from: Rect, to: Rect, t: f32, toward_icon: bool) -> (Rect, u8) {
    let t = t.clamp(0., 1.);
    let k = if toward_icon {
        t * t
    } else {
        1. - (1. - t) * (1. - t)
    };
    let at_icon = at_icon(t, toward_icon);
    let lerp = |a: i32, b: i32| (a as f32 + (b - a) as f32 * k).round() as i32;
    let rect = Rect::new(
        lerp(from.left, to.left),
        lerp(from.top, to.top),
        lerp(from.right, to.right),
        lerp(from.bottom, to.bottom),
    );
    let opacity = 255. - (255. - FADED) * at_icon;
    (rect, opacity.round() as u8)
}

/// How near the icon (0 → 1) the picture is at `t` (0 → 1) of a flight: toward the icon the
/// flight accelerates, out of it it decelerates.
fn at_icon(t: f32, toward_icon: bool) -> f32 {
    let t = t.clamp(0., 1.);
    if toward_icon {
        t * t
    } else {
        (1. - t) * (1. - t)
    }
}

/// The opacity of the thumbnail at `t` (0 → 1) of its fade into the restored window: it leaves
/// fast, then lets the last of it go gently.
pub fn handover(t: f32) -> u8 {
    let t = t.clamp(0., 1.);
    let left = (1. - t) * (1. - t);
    (255. * left).round() as u8
}

/// Where a minimized window comes back to, in screen pixels. `normal` is its restored rectangle in
/// workspace coordinates (`WINDOWPLACEMENT::rcNormalPosition`): offset by the work area of its
/// monitor, which `monitor` and `work` describe (to verify on a screen whose work area does not
/// start at its top-left corner: a Dock or Bar on the left or at the top). A window minimized from
/// maximized comes back maximized, over the work area.
pub fn restored_place(normal: Rect, monitor: Rect, work: Rect, to_maximized: bool) -> Rect {
    if to_maximized {
        return work;
    }
    normal.offset(work.left - monitor.left, work.top - monitor.top)
}

/// Whether the native transitions of a window are kept off: it has an icon to fly into, it is not
/// minimized (a restore asked elsewhere keeps Windows' own), and the user keeps the animations on.
fn wants_off(has_icon: bool, iconic: bool, animates: bool) -> bool {
    has_icon && !iconic && animates
}

/// Whether the user keeps the minimize and maximize animations of Windows on.
fn system_animates() -> bool {
    let mut info = ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        iMinAnimate: 1,
    };
    // SAFETY: documented read into a local structure of the announced size.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETANIMATION,
            info.cbSize,
            Some(&mut info as *mut _ as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || info.iMinAnimate != 0
}

/// The monitor rectangle and work area holding `rect`, if one does.
fn monitor_at(rect: Rect, nearest: bool) -> Option<(Rect, Rect)> {
    let flags = if nearest {
        MONITOR_DEFAULTTONEAREST
    } else {
        MONITOR_DEFAULTTONULL
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries on a local rectangle and structure.
    unsafe {
        let monitor = MonitorFromRect(&RECT::from(rect), flags);
        if monitor.is_invalid() || !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
    }
    Some((info.rcMonitor.into(), info.rcWork.into()))
}

/// The rectangles of every monitor, physical pixels (the flight threads are per-monitor aware).
fn all_monitors() -> Vec<Rect> {
    extern "system" fn each(_: HMONITOR, _: HDC, rect: *mut RECT, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the vector passed below, alive for the whole enumeration; `rect` is
        // the monitor's rectangle, given by the system for this call.
        unsafe {
            if let Some(rect) = rect.as_ref() {
                (*(found.0 as *mut Vec<Rect>)).push((*rect).into());
            }
        }
        true.into()
    }
    let mut found: Vec<Rect> = Vec::new();
    // SAFETY: synchronous enumeration; the callback only writes into `found`.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(each),
            LPARAM(&mut found as *mut Vec<Rect> as isize),
        );
    }
    found
}

/// Prints what a flight does, with `LOOF_FLIGHT_TRACE` set:
/// on the error output, or appended to the file it names when it holds a path (a shell started
/// from Explorer has no error output to read).
pub(crate) fn trace(what: impl FnOnce() -> String) {
    static ON: OnceLock<Option<Option<std::path::PathBuf>>> = OnceLock::new();
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let on = ON.get_or_init(|| {
        let value = std::env::var_os("LOOF_FLIGHT_TRACE")?;
        let path = std::path::PathBuf::from(&value);
        Some((path.components().count() > 1 || path.extension().is_some()).then_some(path))
    });
    let Some(file) = on else {
        return;
    };
    let at = EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64() * 1_000.;
    let line = format!("[flight {at:>9.1} ms] {}", what());
    match file {
        Some(path) => {
            use std::io::Write;
            if let Ok(mut out) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(out, "{line}");
            }
        }
        None => eprintln!("{line}"),
    }
}

/// One picture of `rect` (physical pixels, on one monitor) as composed now, in the SDR values DWM
/// was given: what the still picture of a restore is taken with. For the bench
/// that measures the drop shadows with it.
#[doc(hidden)]
pub fn grab(rect: Rect) -> Option<Picture> {
    crate::screen_grab::Grab::prepare(rect)?.take()
}

/// The part of the shown `window` that DWM draws, physical pixels.
fn frame_bounds(window: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: documented attribute read into a local RECT of the announced size.
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut core::ffi::c_void,
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    Some(rect.into()).filter(|r: &Rect| !r.is_empty())
}

/// Switches the native transitions of `window` off (`true`) or back on. `false` when DWM refuses
/// (a window of a higher integrity level).
fn transitions_off(window: HWND, off: bool) -> bool {
    let value: BOOL = off.into();
    // SAFETY: documented attribute, a local BOOL of the announced size.
    unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &value as *const BOOL as *const core::ffi::c_void,
            size_of::<BOOL>() as u32,
        )
    }
    .is_ok()
}

/// [`transitions_off`], with the mark the rescue looks for set or taken back.
fn mark_transitions(window: HWND, off: bool) -> bool {
    if !transitions_off(window, off) {
        return false;
    }
    // SAFETY: a property of the window, named by a static string; best effort.
    unsafe {
        if off {
            let _ = SetPropW(
                window,
                MARK,
                Some(HANDLE(std::ptr::without_provenance_mut(1))),
            );
        } else {
            let _ = RemovePropW(window, MARK);
        }
    }
    true
}

/// What gloof knows of the windows it flies.
#[derive(Default)]
struct Registry {
    /// The icons the surfaces show for each window, merged.
    icons: HashMap<i64, Vec<Rect>>,
    /// The windows whose transitions gloof switched off.
    off: HashSet<i64>,
    /// The windows in a flight: their own events belong to it.
    flying: HashSet<i64>,
}

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Puts the transitions of the window `id` where its state wants them. A window in a flight is
/// left to it.
fn refresh(registry: &mut Registry, id: i64, animates: bool) {
    if registry.flying.contains(&id) {
        return;
    }
    let window = hwnd(id);
    // SAFETY: read-only state queries on a window handle.
    let (alive, iconic) = unsafe { (IsWindow(Some(window)).as_bool(), IsIconic(window).as_bool()) };
    if !alive {
        registry.off.remove(&id);
        return;
    }
    let off = wants_off(registry.icons.contains_key(&id), iconic, animates);
    if off == registry.off.contains(&id) {
        return;
    }
    if off {
        if mark_transitions(window, true) {
            registry.off.insert(id);
        }
    } else {
        mark_transitions(window, false);
        registry.off.remove(&id);
    }
}

/// The icons the surfaces show, by window (physical pixels), replacing what was known. Switches
/// the transitions of the windows that gain or lose an icon.
pub fn set_icons(icons: HashMap<i64, Vec<Rect>>) {
    let animates = system_animates();
    if !icons.is_empty() && animates {
        static WARM: std::sync::Once = std::sync::Once::new();
        WARM.call_once(warm_up);
    }
    let mut registry = registry();
    let mut touched: HashSet<i64> = registry.off.clone();
    touched.extend(icons.keys().copied());
    registry.icons = icons;
    for id in touched {
        refresh(&mut registry, id, animates);
    }
}

/// gloof stops: every transition it switched off comes back, and the icons are forgotten. Never
/// blocks (the panic path calls it): when the registry is held, the rescue does it.
pub fn release_all() {
    let Some(lock) = REGISTRY.get() else {
        return;
    };
    let mut registry = match lock.try_lock() {
        Ok(registry) => registry,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return,
    };
    registry.icons.clear();
    for id in std::mem::take(&mut registry.off) {
        mark_transitions(hwnd(id), false);
    }
}

/// After a crash of gloof (the rescue): gives their transitions back to the windows marked as
/// switched off. Returns how many.
pub fn restore_everywhere() -> usize {
    extern "system" fn each(window: HWND, count: LPARAM) -> BOOL {
        // SAFETY: `count` is the counter passed below, alive for the whole enumeration; the
        // window is given by the system for this call.
        unsafe {
            if !GetPropW(window, MARK).is_invalid() && mark_transitions(window, false) {
                *(count.0 as *mut usize) += 1;
            }
        }
        true.into()
    }
    let mut count = 0usize;
    // SAFETY: synchronous enumeration; the callback only writes into `count`.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut count as *mut usize as isize));
    }
    count
}

/// Waits (bounded) for the window to reach the state asked with `ShowWindowAsync`.
fn settle(window: HWND, iconic: bool) {
    let start = Instant::now();
    // SAFETY: read-only state query.
    while unsafe { IsIconic(window) }.as_bool() != iconic && start.elapsed() < SETTLE {
        compose();
    }
}

/// Waits (bounded) for a minimized `window` asked to restore to be placed back on the screen: its
/// rectangle leaves the minimized windows' place (-32000) before the window counts as restored.
/// Looked at every half millisecond, not once per composition: what follows must reach DWM in the
/// frame the window comes back in.
fn placed_back(window: HWND) {
    let start = Instant::now();
    loop {
        let mut rect = RECT::default();
        // SAFETY: read-only queries on a window handle into a local RECT.
        let back = unsafe {
            !IsIconic(window).as_bool()
                || GetWindowRect(window, &mut rect).is_ok_and(|()| rect.left > -32_000)
        };
        if back || start.elapsed() > SETTLE {
            return;
        }
        std::thread::sleep(Duration::from_micros(500));
    }
}

/// Waits for the next composition.
fn compose() {
    // SAFETY: waits for the next composition, no state.
    if unsafe { DwmFlush() }.is_err() {
        std::thread::sleep(Duration::from_millis(8));
    }
}

extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: standard delegation.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Registers the window class of the flight's windows once.
fn class(name: PCWSTR) -> Option<windows::Win32::Foundation::HINSTANCE> {
    static OVERLAY: OnceLock<()> = OnceLock::new();
    static STILL: OnceLock<()> = OnceLock::new();
    // SAFETY: class registration with a static name and procedure.
    unsafe {
        let instance: windows::Win32::Foundation::HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let once = if name == OVERLAY_CLASS {
            &OVERLAY
        } else {
            &STILL
        };
        once.get_or_init(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(overlay_proc),
                hInstance: instance,
                lpszClassName: name,
                ..Default::default()
            });
        });
        Some(instance)
    }
}

const OVERLAY_CLASS: PCWSTR = w!("gloof.flight.overlay");
const STILL_CLASS: PCWSTR = w!("gloof.flight.still");

/// A click-through window with no surface of its own, holding one DWM thumbnail, and under it the
/// tiles of its drop shadow.
struct Overlay {
    window: HWND,
    thumbnail: isize,
    origin: (i32, i32),
    size: (i32, i32),
    shadow: Option<Shade>,
}

/// How a window's drop shadow looks on its monitor.
#[derive(Clone, Copy, Debug)]
struct Look {
    /// The monitor's DPI over 96.
    scale: f32,
    /// An HDR monitor: DWM blends the texture differently there.
    hdr: bool,
}

/// The drop shadow of an overlay's window ([`shadow`]): one thumbnail per tile of the texture.
struct Shade {
    tiles: [isize; 8],
    look: Look,
}

impl Overlay {
    /// An overlay holding a thumbnail of `source` not shown yet, covering `bounds`; nobody sees
    /// it until [`Overlay::appear`]. Taken ready-made from the station, over the whole desktop:
    /// no window to create or move on the way of a flight (placing a topmost window costs about
    /// 7 ms, a composition). With `shadow` ([`shadow_look`]), it draws the window's drop shadow
    /// too.
    fn new(source: HWND, bounds: Rect, shadow: Option<Look>) -> Option<Self> {
        Self::take(source, bounds, false, shadow)
    }

    /// An overlay nobody sees (it stays cloaked), showing the whole of `source` over exactly
    /// `rect`: what it renders is the picture DWM has of the window, minimized or not.
    fn cloaked(source: HWND, rect: Rect) -> Option<Self> {
        let overlay = Self::take(source, rect, true, None)?;
        overlay.show(rect, 255);
        compose();
        Some(overlay)
    }

    fn take(source: HWND, bounds: Rect, exact: bool, shadow: Option<Look>) -> Option<Self> {
        let source = source.0 as isize;
        on_station(move || {
            let window = standby()?;
            // The shadow's tiles first: DWM draws an overlay's thumbnails in the order they were
            // registered.
            let shadow = shadow.and_then(|look| {
                let tiles = shade_tiles(window, look.hdr)?;
                Some(Shade { tiles, look })
            });
            let desktop = virtual_screen();
            let place = if exact {
                Some(bounds)
            } else if desktop.union(bounds) != desktop {
                Some(desktop.union(bounds))
            } else {
                None
            };
            let at = place.unwrap_or(desktop);
            // SAFETY: a window of the station (this thread); every failure frees it.
            unsafe {
                let placed = match place {
                    Some(at) => SetWindowPos(
                        window,
                        Some(HWND_TOPMOST),
                        at.left,
                        at.top,
                        at.width(),
                        at.height(),
                        SWP_NOACTIVATE,
                    ),
                    None => Ok(()),
                };
                let thumbnail = DwmRegisterThumbnail(window, hwnd(source as i64));
                match (placed, thumbnail) {
                    (Ok(()), Ok(thumbnail)) => Some(Self {
                        window,
                        thumbnail,
                        origin: (at.left, at.top),
                        size: (at.width(), at.height()),
                        shadow,
                    }),
                    (_, thumbnail) => {
                        if let Ok(thumbnail) = thumbnail {
                            let _ = DwmUnregisterThumbnail(thumbnail);
                        }
                        for tile in shadow.iter().flat_map(|shade| shade.tiles) {
                            let _ = DwmUnregisterThumbnail(tile);
                        }
                        let _ = DestroyWindow(window);
                        None
                    }
                }
            }
        })
        .flatten()
    }

    /// The size of the picture DWM draws of the source window (its thumbnail source).
    fn source_size(&self) -> Option<(i32, i32)> {
        // SAFETY: live thumbnail of this overlay.
        let size = unsafe { DwmQueryThumbnailSourceSize(self.thumbnail) }.ok()?;
        Some((size.cx, size.cy))
    }

    /// Shows the overlay, its thumbnail at `first`, and waits for the composition.
    fn appear(&self, first: Rect, shaded: bool) {
        self.uncover(first, shaded);
        compose();
    }

    /// Shows the overlay, its thumbnail at `first` (with its whole shadow when `shaded`: the
    /// window's place), from the next composition on.
    fn uncover(&self, first: Rect, shaded: bool) {
        self.show(first, 255);
        if shaded {
            self.shade(first, first, 255);
        }
        cloak(self.window, false);
        // Above the topmost windows shown since it was made (a Dock), once it is on screen.
        let window = self.window.0 as isize;
        let _ = on_station_later(move || {
            // SAFETY: a window of the station (this thread); z-order only.
            unsafe {
                let _ = SetWindowPos(
                    hwnd(window as i64),
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        });
    }

    fn show(&self, rect: Rect, opacity: u8) {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: rect.offset(-self.origin.0, -self.origin.1).into(),
            opacity,
            fVisible: true.into(),
            ..Default::default()
        };
        // SAFETY: live thumbnail of this overlay; local properties.
        let _ = unsafe { DwmUpdateThumbnailProperties(self.thumbnail, &props) };
    }

    /// Hides the window's thumbnail (its shadow stays).
    fn hide(&self) {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE,
            fVisible: false.into(),
            ..Default::default()
        };
        // SAFETY: live thumbnail of this overlay; local properties.
        let _ = unsafe { DwmUpdateThumbnailProperties(self.thumbnail, &props) };
    }

    /// Lays the shadow around `rect`, the picture of a window whose whole size is `full`, at
    /// `opacity` (0 hides it).
    fn shade(&self, rect: Rect, full: Rect, opacity: u8) {
        let Some(shade) = &self.shadow else {
            return;
        };
        let zoom = rect.width() as f32 / full.width().max(1) as f32;
        let slices = shadow::slices(rect, shade.look.scale * zoom);
        for (tile, (source, shown)) in shade.tiles.iter().zip(slices) {
            let visible = opacity > 0 && !shown.is_empty();
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_RECTSOURCE
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY,
                rcDestination: shown.offset(-self.origin.0, -self.origin.1).into(),
                rcSource: source.into(),
                opacity,
                fVisible: visible.into(),
                ..Default::default()
            };
            // SAFETY: live thumbnail of this overlay; local properties.
            let _ = unsafe { DwmUpdateThumbnailProperties(*tile, &props) };
        }
    }

    /// What the overlay shows, rendered by DWM (`PW_RENDERFULLCONTENT`), cloaked or not.
    fn render(&self) -> Option<Picture> {
        let (width, height) = self.size;
        if width <= 0 || height <= 0 {
            return None;
        }
        let mut dib = Dib::new(width, height)?;
        // SAFETY: our own window printed into the DIB selected in `dib.dc`.
        let printed = unsafe { PrintWindow(self.window, dib.dc, PRINT_WINDOW_FLAGS(2)) };
        if !printed.as_bool() {
            return None;
        }
        Some(Picture {
            width,
            height,
            pixels: dib.pixels_mut().to_vec(),
        })
    }

    /// Plays the flight from `from` to `to`, one step per composed frame. With `leaving`, a window
    /// still on screen with its own shadow: the flight's shadow waits for it to be gone.
    fn fly(&self, from: Rect, to: Rect, toward_icon: bool, leaving: Option<HWND>) {
        let start = Instant::now();
        let full = if toward_icon { from } else { to };
        let mut gone = leaving.is_none();
        let mut frames = 0u32;
        loop {
            let t = start.elapsed().as_secs_f32() / FLIGHT.as_secs_f32();
            let (rect, opacity) = frame(from, to, t, toward_icon);
            self.show(rect, opacity);
            frames += 1;
            if !gone {
                // SAFETY: read-only state query.
                gone = leaving.is_some_and(|window| unsafe { IsIconic(window) }.as_bool());
                if gone {
                    trace(|| {
                        format!(
                            "minimize: window gone at frame {frames}, {:.1} ms",
                            ms(start)
                        )
                    });
                }
            }
            // Half while the window may still be there: neither drawn twice nor missing for the
            // frame it goes in.
            let shadow = shadow::opacity(t, toward_icon) / if gone { 1 } else { 2 };
            self.shade(rect, full, shadow);
            compose();
            if t >= 1. {
                break;
            }
        }
        if toward_icon {
            trace(|| {
                format!(
                    "minimize: flight over in {frames} frames, {:.1} ms",
                    ms(start)
                )
            });
        }
    }

    /// Fades the thumbnail, standing at `at`, into the window under it (when no still picture
    /// could be made).
    fn hand_over(&self, at: Rect) {
        self.show(at, 255);
        for _ in 0..HANDBACK_FRAMES {
            compose();
        }
        // The window is back with its own shadow.
        self.shade(at, at, 0);
        fade(|opacity| self.show(at, opacity));
    }
}

// SAFETY: the handles are used from the flight's thread only for thread-agnostic calls (DWM
// thumbnail properties, cloaking, printing); the window is destroyed by its own thread.
unsafe impl Send for Overlay {}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: the thumbnails made by `new`, freed once; the window goes on its own thread.
        unsafe {
            let _ = DwmUnregisterThumbnail(self.thumbnail);
            for tile in self.shadow.iter().flat_map(|shade| shade.tiles) {
                let _ = DwmUnregisterThumbnail(tile);
            }
        }
        cloak(self.window, true);
        let window = self.window.0 as isize;
        if on_station_later(move || {
            // SAFETY: a window of the station (this thread), destroyed once.
            unsafe {
                let _ = DestroyWindow(hwnd(window as i64));
            }
        })
        .is_err()
        {
            // SAFETY: no station: a window it no longer pumps, destroyed from here at worst.
            unsafe {
                let _ = DestroyWindow(self.window);
            }
        }
    }
}

/// Cloaks (`true`) or uncloaks one of the flight's own windows.
fn cloak(window: HWND, cloaked: bool) {
    let value: BOOL = cloaked.into();
    // SAFETY: documented attribute of our own window, a local BOOL of the announced size.
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_CLOAK,
            &value as *const BOOL as *const core::ffi::c_void,
            size_of::<BOOL>() as u32,
        );
    }
}

type StationJob = Box<dyn FnOnce() + Send>;

/// The thread that owns the overlays: it keeps one ready (shown, cloaked, empty) so that a flight
/// starts in the composition that hides its window, and pumps their messages for their whole life.
struct Station {
    thread: u32,
    jobs: Mutex<Sender<StationJob>>,
}

const WM_STATION_JOB: u32 = WM_APP + 0x774;

/// How long a flight waits for the station to hand it an overlay.
const STATION_WAIT: Duration = Duration::from_millis(100);

thread_local! {
    /// The overlays ready on the station's thread.
    static STANDBY: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn station() -> Option<&'static Station> {
    static STATION: OnceLock<Option<Station>> = OnceLock::new();
    STATION
        .get_or_init(|| {
            let (jobs, queue) = channel::<StationJob>();
            let (ready, started) = channel::<u32>();
            std::thread::Builder::new()
                .name("gloof-flight-station".into())
                .spawn(move || {
                    physical_thread();
                    let mut msg = MSG::default();
                    // SAFETY: the station's own message queue, made by the first peek, then
                    // pumped for the life of the process.
                    unsafe {
                        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                        let _ = ready.send(GetCurrentThreadId());
                        refill();
                        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                            if msg.hwnd.is_invalid() && msg.message == WM_STATION_JOB {
                                while let Ok(job) = queue.try_recv() {
                                    job();
                                }
                                refill();
                                continue;
                            }
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                })
                .ok()?;
            let thread = started.recv_timeout(Duration::from_secs(2)).ok()?;
            Some(Station {
                thread,
                jobs: Mutex::new(jobs),
            })
        })
        .as_ref()
}

/// Queues `job` on the station's thread.
fn on_station_later(job: impl FnOnce() + Send + 'static) -> Result<(), ()> {
    let station = station().ok_or(())?;
    station
        .jobs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .send(Box::new(job))
        .map_err(|_| ())?;
    // SAFETY: wakes the station's message loop.
    unsafe { PostThreadMessageW(station.thread, WM_STATION_JOB, WPARAM(0), LPARAM(0)) }
        .map_err(|_| ())
}

/// Runs `job` on the station's thread and waits (bounded) for its result. What a late result
/// holds is dropped there.
fn on_station<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (result, wait) = channel::<T>();
    on_station_later(move || {
        let _ = result.send(job());
    })
    .ok()?;
    wait.recv_timeout(STATION_WAIT).ok()
}

/// An overlay window ready on the station: shown, cloaked, empty. Station's thread only.
fn standby() -> Option<HWND> {
    match STANDBY.with(|ready| ready.borrow_mut().pop()) {
        Some(window) => Some(hwnd(window as i64)),
        None => make_standby(),
    }
}

/// Keeps one overlay ready on the station, and the HDR state of the outputs fresh. Station's
/// thread only.
fn refill() {
    refresh_hdr();
    if STANDBY.with(|ready| ready.borrow().is_empty())
        && let Some(window) = make_standby()
    {
        STANDBY.with(|ready| ready.borrow_mut().push(window.0 as isize));
    }
}

/// The rectangle of the whole desktop, every monitor, physical pixels (station's thread).
fn virtual_screen() -> Rect {
    // SAFETY: plain metrics queries.
    let (x, y, w, h) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    Rect::new(x, y, x + w, y + h)
}

fn make_standby() -> Option<HWND> {
    let instance = class(OVERLAY_CLASS)?;
    let desktop = virtual_screen();
    // SAFETY: a top-level popup owned by the station's thread, cloaked before it is shown.
    unsafe {
        let window = CreateWindowExW(
            WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TRANSPARENT
                | WS_EX_LAYERED
                | WS_EX_NOREDIRECTIONBITMAP,
            OVERLAY_CLASS,
            w!("gloof flight"),
            WS_POPUP,
            desktop.left,
            desktop.top,
            desktop.width(),
            desktop.height(),
            None,
            None,
            Some(instance),
            None,
        )
        .ok()?;
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA);
        cloak(window, true);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Some(window)
    }
}

thread_local! {
    /// The windows holding the shadow's textures (SDR, HDR), on the station's thread (`None`: not
    /// made yet; `Some(0)`: could not be made).
    static SHADOW_SOURCES: std::cell::Cell<[Option<isize>; 2]> =
        const { std::cell::Cell::new([None; 2]) };
}

/// The cloaked layered window holding the shadow's texture for an SDR or an `hdr` screen, made
/// once. Station's thread only.
fn shadow_source(hdr: bool) -> Option<HWND> {
    let mut sources = SHADOW_SOURCES.with(|sources| sources.get());
    let source = *sources[usize::from(hdr)]
        .get_or_insert_with(|| make_shadow_source(hdr).map_or(0, |window| window.0 as isize));
    SHADOW_SOURCES.with(|cell| cell.set(sources));
    (source != 0).then(|| hwnd(source as i64))
}

fn make_shadow_source(hdr: bool) -> Option<HWND> {
    let pixels = shadow::pixels(hdr)?;
    let (width, height) = shadow::texture_size();
    let instance = class(STILL_CLASS)?;
    let mut dib = Dib::new(width, height)?;
    dib.pixels_mut().copy_from_slice(&pixels);
    // SAFETY: a top-level layered popup owned by the station's thread, cloaked before it is
    // shown, painted once from the DIB (which may go once painted: the window keeps its copy).
    unsafe {
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            STILL_CLASS,
            w!("gloof flight shadow"),
            WS_POPUP,
            0,
            0,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )
        .ok()?;
        cloak(window, true);
        let painted = UpdateLayeredWindow(
            window,
            None,
            Some(&POINT::default()),
            Some(&SIZE {
                cx: width,
                cy: height,
            }),
            Some(dib.dc),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend(255)),
            ULW_ALPHA,
        );
        if painted.is_err() {
            let _ = DestroyWindow(window);
            return None;
        }
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Some(window)
    }
}

/// The eight thumbnails of the shadow's texture in the overlay `window`, hidden. Station's thread
/// only.
fn shade_tiles(window: HWND, hdr: bool) -> Option<[isize; 8]> {
    let source = shadow_source(hdr)?;
    let mut tiles = [0isize; 8];
    for n in 0..tiles.len() {
        // SAFETY: two windows of this thread; a failure frees what was registered.
        match unsafe { DwmRegisterThumbnail(window, source) } {
            Ok(tile) => tiles[n] = tile,
            Err(_) => {
                for tile in &tiles[..n] {
                    // SAFETY: thumbnails registered just above, freed once.
                    let _ = unsafe { DwmUnregisterThumbnail(*tile) };
                }
                return None;
            }
        }
    }
    let hidden = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_VISIBLE,
        fVisible: false.into(),
        ..Default::default()
    };
    for tile in tiles {
        // SAFETY: live thumbnails; local properties.
        let _ = unsafe { DwmUpdateThumbnailProperties(tile, &hidden) };
    }
    Some(tiles)
}

/// How the drop shadow DWM draws around `window`, shown at `place`, looks, or `None` when it
/// draws none: a maximized window, or one without a frame of Windows' own (no caption nor sizing
/// border, or no non-client rendering). A tool window has a smaller shadow, not measured: none is
/// drawn for it (its own appears at once, as before).
fn shadow_look(window: HWND, place: Rect, maximized: bool) -> Option<Look> {
    if maximized {
        return None;
    }
    // SAFETY: read-only style query.
    let ex = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    if ex & WS_EX_TOOLWINDOW.0 != 0 {
        return None;
    }
    // SAFETY: read-only style query.
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32;
    if style & (WS_CAPTION.0 | WS_THICKFRAME.0) == 0 {
        return None;
    }
    let mut rendered = BOOL::default();
    // SAFETY: documented attribute read into a local BOOL of the announced size.
    let read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_NCRENDERING_ENABLED,
            &mut rendered as *mut BOOL as *mut core::ffi::c_void,
            size_of::<BOOL>() as u32,
        )
    };
    if read.is_ok() && !rendered.as_bool() {
        return None;
    }
    let (mut x, mut y) = (0u32, 0u32);
    // SAFETY: plain queries on a local rectangle; the DPI is written into locals.
    let dpi = unsafe {
        let monitor = MonitorFromRect(&RECT::from(place), MONITOR_DEFAULTTONEAREST);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).map(|()| x)
    };
    Some(Look {
        scale: dpi.unwrap_or(96).max(48) as f32 / 96.,
        hdr: hdr_at(place),
    })
}

/// The outputs and whether each is HDR, as read at an instant.
type HdrState = (Instant, Vec<(Rect, bool)>);

/// What is known of the HDR state of the outputs, and when it was read.
static HDR: Mutex<Option<HdrState>> = Mutex::new(None);

/// How old the HDR state may get before the station reads it again (between flights).
const HDR_REFRESH: Duration = Duration::from_secs(5);

/// Whether the output holding the center of `rect` is HDR, from what was last read ([`refresh_hdr`]):
/// nothing to query on a flight's way.
fn hdr_at(rect: Rect) -> bool {
    let known = HDR.lock().unwrap_or_else(|e| e.into_inner());
    let outputs = known
        .as_ref()
        .map(|(_, outputs)| outputs.as_slice())
        .unwrap_or(&[]);
    let monitors: Vec<Rect> = outputs.iter().map(|(at, _)| *at).collect();
    monitor_of(rect, &monitors).is_some_and(|n| outputs[n].1)
}

/// Reads the HDR state of the outputs again when it is older than [`HDR_REFRESH`]. Station's
/// thread, between flights.
fn refresh_hdr() {
    let stale = HDR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_none_or(|(at, _)| at.elapsed() > HDR_REFRESH);
    if stale {
        let outputs = crate::screen_grab::hdr_outputs();
        *HDR.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), outputs));
    }
}

/// Shows the shadow a flight draws around `frame` (physical pixels) at `dpi`, with no window, for
/// the bench that measures it against DWM's own. `source` is any window
/// the overlay may hold (not shown). Goes when the result is dropped.
#[doc(hidden)]
pub fn shadow_preview(source: i64, frame: Rect, dpi: u32) -> Option<impl Drop> {
    let _ = on_station(refresh_hdr);
    let look = Look {
        scale: dpi as f32 / 96.,
        hdr: hdr_at(frame),
    };
    let overlay = Overlay::new(hwnd(source), frame, Some(look))?;
    overlay.hide();
    overlay.shade(frame, frame, 255);
    cloak(overlay.window, false);
    compose();
    Some(overlay)
}

/// Starts the station (and its ready overlay) ahead of the first flight.
fn warm_up() {
    std::thread::spawn(|| {
        let _ = station();
    });
}

/// Plays the fade of a still picture or a thumbnail into the window under it.
fn fade(opacity: impl Fn(u8)) {
    let start = Instant::now();
    loop {
        let t = start.elapsed().as_secs_f32() / HANDOVER.as_secs_f32();
        opacity(handover(t));
        compose();
        if t >= 1. {
            break;
        }
    }
}

/// A 32-bit top-down DIB section selected in a memory DC.
struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    len: usize,
}

impl Dib {
    fn new(width: i32, height: i32) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: a memory DC and a DIB section made here, freed by Drop (or here on failure).
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            if bits.is_null() {
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap.into());
            Some(Self {
                dc,
                bitmap,
                old,
                bits: bits as *mut u32,
                len: (width * height) as usize,
            })
        }
    }

    fn pixels_mut(&mut self) -> &mut [u32] {
        // SAFETY: the DIB's own memory, `len` pixels, alive as long as `self`.
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.len) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        // SAFETY: the objects made by `new`, freed once.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// A click-through window showing a still picture of a window, over it: it hides the restored
/// window while that one paints itself again, then fades into it.
struct Still {
    window: HWND,
    dib: Dib,
}

impl Still {
    fn new(at: Rect, picture: &Picture) -> Option<Self> {
        if picture.width != at.width() || picture.height != at.height() {
            return None;
        }
        let instance = class(STILL_CLASS)?;
        let mut dib = Dib::new(at.width(), at.height())?;
        dib.pixels_mut().copy_from_slice(&still_pixels(picture));
        // SAFETY: a top-level popup owned by this thread, freed by Drop.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                STILL_CLASS,
                w!("gloof flight still"),
                WS_POPUP,
                at.left,
                at.top,
                at.width(),
                at.height(),
                None,
                None,
                Some(instance),
                None,
            )
            .ok()?
        };
        let still = Self { window, dib };
        let size = SIZE {
            cx: at.width(),
            cy: at.height(),
        };
        // SAFETY: our own layered window, the DIB selected in its DC.
        unsafe {
            UpdateLayeredWindow(
                window,
                None,
                Some(&POINT {
                    x: at.left,
                    y: at.top,
                }),
                Some(&size),
                Some(still.dib.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend(255)),
                ULW_ALPHA,
            )
            .ok()?;
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        Some(still)
    }

    fn opacity(&self, opacity: u8) {
        // SAFETY: our own layered window, the DIB selected in its DC.
        unsafe {
            let _ = UpdateLayeredWindow(
                self.window,
                None,
                None,
                None,
                Some(self.dib.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend(opacity)),
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for Still {
    fn drop(&mut self) {
        // SAFETY: the window made by `new`, destroyed once (the DIB goes after it).
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

fn blend(opacity: u8) -> BLENDFUNCTION {
    BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: opacity,
        AlphaFormat: AC_SRC_ALPHA as u8,
    }
}

/// Physical coordinates on the flight's thread, whatever the awareness of the process.
fn physical_thread() {
    // SAFETY: changes the DPI awareness of the calling thread only.
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn hwnd(id: i64) -> HWND {
    HWND(id as *mut core::ffi::c_void)
}

/// Starts a flight of the window `id` on its own thread, marked as flying until it lands; its
/// transitions are then put back where the window's state wants them. `false` when no flight
/// could start (nothing done, nothing marked).
fn take_off(id: i64, flight: impl FnOnce(HWND) + Send + 'static) -> bool {
    registry().flying.insert(id);
    let spawned = std::thread::Builder::new()
        .name("gloof-flight".into())
        .spawn(move || {
            physical_thread();
            flight(hwnd(id));
            land(id);
        });
    if spawned.is_err() {
        registry().flying.remove(&id);
        return false;
    }
    true
}

/// The flight of `id` is over: its transitions follow its state again.
fn land(id: i64) {
    let animates = system_animates();
    let mut registry = registry();
    registry.flying.remove(&id);
    // Whatever the flight left, the attribute is written again from the state.
    let window = hwnd(id);
    let off = registry.off.remove(&id);
    if off {
        mark_transitions(window, false);
    } else {
        transitions_off(window, false);
    }
    refresh(&mut registry, id, animates);
}

/// The icons of the window `id`: the one a click came from, else those the surfaces show.
fn icons_of(id: i64, clicked: Option<Rect>) -> Vec<Rect> {
    match clicked {
        Some(icon) => vec![icon],
        None => registry().icons.get(&id).cloned().unwrap_or_default(),
    }
}

/// Minimizes the window `id`, flying it into `icon` (the one a click came from) or into one the
/// surfaces show for it; otherwise the native minimize. Never blocks the caller.
pub fn minimize(id: i64, icon: Option<Rect>) {
    let icons = icons_of(id, icon);
    if icons.is_empty() || !system_animates() {
        return crate::commands::minimize(id);
    }
    let started = take_off(id, move |window| {
        if !minimize_toward(window, &icons) {
            // Native: its transitions on first, then wait for it to be minimized, so that its
            // event does not start a flight once this one has landed.
            transitions_off(window, false);
            crate::commands::minimize(id);
            settle(window, true);
        }
    });
    if !started {
        crate::commands::minimize(id);
    }
}

/// The flight of a minimize asked by gloof; `false` when it does not apply (nothing done).
fn minimize_toward(window: HWND, icons: &[Rect]) -> bool {
    let mut rect = RECT::default();
    // SAFETY: read-only queries on a window handle.
    let visible = unsafe {
        IsWindowVisible(window).as_bool()
            && !IsIconic(window).as_bool()
            && GetWindowRect(window, &mut rect).is_ok()
    };
    if !visible {
        return false;
    }
    let from = frame_bounds(window).unwrap_or(Rect::from(rect));
    let Some(icon) = choose(from, icons, &all_monitors()) else {
        return false;
    };
    if !transitions_off(window, true) {
        return false;
    }
    let to = fit(from, icon);
    // SAFETY: read-only state query.
    let maximized = unsafe { IsZoomed(window) }.as_bool();
    let shadow = shadow_look(window, from, maximized);
    let Some(overlay) = Overlay::new(window, Rect::from(rect).union(icon), shadow) else {
        return false;
    };
    // Its shadow comes with the first step of the flight, as the window goes ([`Overlay::fly`]).
    overlay.appear(from, false);
    trace(|| "minimize: thumbnail over the window, minimize asked".to_owned());
    // The thumbnail now stands where the window is: the window can go.
    // SAFETY: asynchronous command, a frozen application does not block.
    unsafe {
        let _ = ShowWindowAsync(window, SW_MINIMIZE);
    }
    overlay.fly(from, to, true, Some(window));
    drop(overlay);
    settle(window, true);
    true
}

/// A window has just been minimized, whoever asked (its own button, Win+Down): when gloof had its
/// transitions off, it is already gone without one, and flies into its icon. Called from the
/// window events' hook: never blocks.
pub fn minimized(id: i64) {
    let icons = {
        let registry = registry();
        if registry.flying.contains(&id) || !registry.off.contains(&id) {
            return;
        }
        registry.icons.get(&id).cloned().unwrap_or_default()
    };
    // The window is already gone: the thumbnail takes its place from this thread, so that it
    // shows in the composition that hides the window or the next one, then the flight goes on.
    let Some((overlay, from, icon)) = stand_in(hwnd(id), &icons) else {
        return;
    };
    take_off(id, move |_| {
        overlay.fly(from, fit(from, icon), true, None);
    });
}

/// The thumbnail of a window already minimized without a transition, shown where it stood.
fn stand_in(window: HWND, icons: &[Rect]) -> Option<(Overlay, Rect, Rect)> {
    let start = Instant::now();
    let (place, maximized) = restored_rect(window)?;
    let icon = choose(place, icons, &all_monitors())?;
    let shadow = shadow_look(window, place, maximized);
    let overlay = Overlay::new(window, place.union(icon), shadow)?;
    let from = overlay
        .source_size()
        .map_or(place, |size| visible_part(place, size));
    overlay.uncover(from, true);
    trace(|| format!("minimized: thumbnail shown in {:.1} ms", ms(start)));
    Some((overlay, from, icon))
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1_000.
}

/// A window has just been restored, whoever asked: its transitions go off again while it has an
/// icon. Called from the window events' hook: never blocks.
pub fn restored(id: i64) {
    let animates = system_animates();
    let mut registry = registry();
    if registry.icons.contains_key(&id) || registry.off.contains(&id) {
        refresh(&mut registry, id, animates);
    }
}

/// Where the minimized `window` comes back to, in screen pixels, and whether it comes back
/// maximized.
fn restored_rect(window: HWND) -> Option<(Rect, bool)> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: read-only query into a local structure of the announced size.
    unsafe { GetWindowPlacement(window, &mut placement) }.ok()?;
    let normal = Rect::from(placement.rcNormalPosition);
    let (monitor, work) = monitor_at(normal, true)?;
    let to_maximized = placement.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0;
    // SAFETY: read-only style query.
    let tool = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } & WS_EX_TOOLWINDOW.0 as isize != 0;
    if tool && !to_maximized {
        // A tool window's placement is in screen coordinates already.
        return Some((normal, false));
    }
    Some((
        restored_place(normal, monitor, work, to_maximized),
        to_maximized,
    ))
}

type Job = Box<dyn FnOnce() + Send>;

/// Window commands that must keep their order behind a restore in flight: a click that brings
/// back several windows focuses the main one last, and a flight delays the focus of its window.
struct Lane {
    jobs: Sender<Job>,
}

/// Jobs queued or running in the lane: while none is, a command runs at once on its caller.
static PENDING: AtomicUsize = AtomicUsize::new(0);

fn lane() -> Option<&'static Mutex<Lane>> {
    static LANE: OnceLock<Option<Mutex<Lane>>> = OnceLock::new();
    LANE.get_or_init(|| {
        let (jobs, queue) = channel::<Job>();
        std::thread::Builder::new()
            .name("gloof-flight-lane".into())
            .spawn(move || {
                // Blocks on the queue: no wake-up between flights.
                for job in queue {
                    job();
                    PENDING.fetch_sub(1, Ordering::AcqRel);
                }
            })
            .ok()?;
        Some(Mutex::new(Lane { jobs }))
    })
    .as_ref()
}

/// Queues `job` behind the flights in progress; gives it back when there is no lane (the caller
/// runs it).
fn enqueue(job: Job) -> Result<(), Job> {
    let Some(lane) = lane() else {
        return Err(job);
    };
    let lane = lane.lock().unwrap_or_else(|e| e.into_inner());
    PENDING.fetch_add(1, Ordering::AcqRel);
    lane.jobs.send(job).map_err(|returned| {
        PENDING.fetch_sub(1, Ordering::AcqRel);
        returned.0
    })
}

/// Queues `job`, or runs it at once when it cannot be queued. `true` when it ran at once.
fn queue_or_run(job: Job) -> bool {
    match enqueue(job) {
        Ok(()) => false,
        Err(job) => {
            job();
            true
        }
    }
}

/// Runs `job` at once when no flight is in progress, else after them, in the order asked. `true`
/// when it ran at once.
pub fn in_order(job: impl FnOnce() + Send + 'static) -> bool {
    if PENDING.load(Ordering::Acquire) == 0 {
        job();
        return true;
    }
    queue_or_run(Box::new(job))
}

/// Brings the window `id` back from `icon` (the one a click came from) or from one the surfaces
/// show for it, when it is minimized and the flight applies, then runs `then` (the focus);
/// otherwise runs `then` at once or behind the flights in progress. `true` when `then` already
/// ran.
pub fn restore(id: i64, icon: Option<Rect>, then: impl FnOnce() + Send + 'static) -> bool {
    // SAFETY: read-only state query.
    let iconic = unsafe { IsIconic(hwnd(id)) }.as_bool();
    let icons = if iconic && system_animates() {
        icons_of(id, icon)
    } else {
        Vec::new()
    };
    if icons.is_empty() {
        return in_order(then);
    }
    // The foreground right comes with the click on the surface: handed over now, on
    // the command, to the window's process. At the landing, a few hundred milliseconds later, the
    // core no longer held it in the real shell: the window came back inactive and turned active
    // only with the forced focus, about a second after the click.
    crate::commands::allow_foreground(hwnd(id));
    // The flight starts now, in parallel with any other; the restore and the focus wait for it
    // in the lane, in the order of the clicks.
    let (landed, wait) = channel::<()>();
    let started = take_off(id, move |window| restore_from(window, &icons, landed));
    if !started {
        return in_order(then);
    }
    let job = move || {
        // The flight thread signals once the window is back (or the flight did not apply).
        let _ = wait.recv_timeout(FLIGHT + SETTLE * 2);
        then();
    };
    queue_or_run(Box::new(job))
}

/// The flight of a restore: plays it, then holds a still picture of the window over its place,
/// restores the window under it, says so on `landed`, waits for the window to paint itself again
/// and fades the picture into it. Without a still picture, the thumbnail fades into the window
/// (it shows what the window shows while it repaints). When the flight does not apply, says so at
/// once (the focus restores natively).
fn restore_from(window: HWND, icons: &[Rect], landed: Sender<()>) {
    let start = Instant::now();
    let give_up = |landed: Sender<()>| {
        transitions_off(window, false);
        let _ = landed.send(());
    };
    let Some((place, maximized)) = restored_rect(window) else {
        let _ = landed.send(());
        return;
    };
    let icon = choose(place, icons, &all_monitors());
    let Some(icon) = icon.filter(|_| transitions_off(window, true)) else {
        return give_up(landed);
    };
    let shadow = shadow_look(window, place, maximized);
    let Some(overlay) = Overlay::new(window, place.union(icon), shadow) else {
        return give_up(landed);
    };
    let to = overlay
        .source_size()
        .map_or(place, |size| visible_part(place, size));
    // The picture DWM keeps of the minimized window, frozen: the thumbnail follows the window
    // live, and a restoring window first shows its minimized caption stretched, then an empty
    // frame until it has painted (measured on Notepad: about 120 ms).
    // Made during the flight, on a thread of its own (tens of milliseconds): the picture DWM
    // has of the minimized window, printed (what the restored window is compared with), and a
    // duplication of the screen, which takes the still picture once the flight has landed, in
    // the colors seen on screen (a print draws backdrop materials lighter).
    let source = window.0 as isize;
    let (land, landing) = channel::<()>();
    let printing = std::thread::Builder::new()
        .name("gloof-flight-still".into())
        .spawn(move || {
            physical_thread();
            let grab = crate::screen_grab::Grab::prepare(to);
            trace(|| format!("restore: screen duplication ready: {}", grab.is_some()));
            let probe = Overlay::cloaked(hwnd(source as i64), to)?;
            let picture = probe.render()?;
            trace(|| format!("restore: still picture ready in {:.1} ms", ms(start)));
            landing.recv().ok()?;
            let seen = grab.and_then(|grab| grab.take());
            trace(|| format!("restore: screen taken: {}", seen.is_some()));
            Some((probe, picture, seen))
        })
        .ok();
    let from = fit(to, icon);
    overlay.appear(from, false);
    overlay.fly(from, to, false, None);
    let _ = land.send(());
    let (probe, picture, seen) = match printing.and_then(|printing| printing.join().ok()).flatten()
    {
        Some((probe, picture, seen)) => (Some(probe), Some(picture), seen),
        None => (None, None, None),
    };
    let still = seen
        .as_ref()
        .or(picture.as_ref())
        .and_then(|shown| Still::new(to, shown));
    if still.is_some() {
        // The still stands over the thumbnail before the thumbnail goes; the shadow stays until
        // the window is back with its own.
        compose();
        overlay.hide();
    }
    trace(|| format!("restore: landed in {:.1} ms", ms(start)));
    // The window comes back under the picture, in front and active: it lands in its final look
    // and with the shadow of an active window, the one ours copies. The restore runs on the
    // window's own thread, which the foreground lock refuses right after a click on a surface
    // unless it is handed the right: the window then came back inactive (a smaller shadow, the
    // inactive caption) and turned active only with the focus that follows the flight, forced
    // 300 ms later, after the still picture had faded (measured with the lock held).
    crate::commands::allow_foreground(window);
    // SAFETY: asynchronous command, a frozen application does not block.
    unsafe {
        let _ = ShowWindowAsync(window, SW_RESTORE);
    }
    // DWM composes the window's own shadow partly in the frame its thread places it back, whole
    // from the next one: ours hands over from that very frame ([`SHADOW_HANDOVER`]), before the
    // calls that bring the window in front, which may cost a frame (measured:
    // a handover started after them drew both shadows over four to six frames, the dark
    // flash of the owner's recipe). Placed back by another thread (activated while
    // minimized), the window showed no shadow for 85 ms: it is brought in front, when it did not
    // take the foreground itself, only once back.
    placed_back(window);
    for opacity in SHADOW_HANDOVER {
        overlay.shade(to, to, opacity);
        compose();
    }
    // SAFETY: read-only query.
    let already = unsafe { GetForegroundWindow() } == window;
    let mut active = already || crate::commands::foreground_now(window);
    if !active {
        // Neither right reached the window: it is brought in front now, under its still picture,
        // rather than by the focus that follows the flight, which waits before forcing it and
        // turned it active only after the picture had faded.
        crate::commands::force_front(window);
        active = crate::commands::foreground_now(window);
        trace(|| format!("restore: forced in front: {active}"));
    }
    trace(|| {
        format!(
            "restore: placed back in {:.1} ms, in front: {active} (by itself: {already})",
            ms(start)
        )
    });
    settle(window, false);
    trace(|| format!("restore: window back in {:.1} ms", ms(start)));
    let _ = landed.send(());
    match (still, probe, picture) {
        (Some(still), Some(probe), Some(picture)) => {
            drop(overlay);
            wait_painted(&probe, &picture, start);
            fade(|opacity| still.opacity(opacity));
        }
        (None, ..) => {
            // The thumbnail fades into the window where it really stands.
            let at = frame_bounds(window).unwrap_or(to);
            overlay.hand_over(at);
        }
        _ => {}
    }
    trace(|| format!("restore: done in {:.1} ms", ms(start)));
}

/// Waits (bounded) for the restored window to show again the picture it had: what `probe`
/// renders of it is compared with `picture`, once per composition.
fn wait_painted(probe: &Overlay, picture: &Picture, start: Instant) {
    let waiting = Instant::now();
    let mut renders = 0;
    let mut previous: Option<Picture> = None;
    let mut steady = 0;
    while waiting.elapsed() < PAINT_WAIT {
        compose();
        let Some(now) = probe.render() else {
            return;
        };
        renders += 1;
        let apart = differing(picture, &now);
        steady = match &previous {
            Some(previous) if differing(previous, &now) < SAME => steady + 1,
            _ => 0,
        };
        trace(|| {
            format!(
                "restore: {:.1} ms, {:.2}% apart, steady {steady}",
                ms(start),
                apart * 100.
            )
        });
        if renders >= MIN_RENDERS && painted(apart, steady) {
            return;
        }
        previous = Some(now);
    }
}

/// Whether a restored window that renders `apart` from its picture before the restore, the same
/// over `steady` renders in a row, has painted itself again.
fn painted(apart: f32, steady: u32) -> bool {
    apart < SAME || (apart < CLOSE && steady >= 1) || steady >= STEADY_RENDERS
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Rect = Rect::new(-1920, 0, 0, 1080);
    const MAIN: Rect = Rect::new(0, 0, 2560, 1440);

    #[test]
    fn a_restored_window_counts_as_painted_once_it_holds_still() {
        // The owner's recipe: active again, 3.58% from its inactive picture on every render.
        assert!(!painted(0.0358, 0));
        assert!(painted(0.0358, 1));
        assert!(painted(0.005, 0));
        // Still repainting, or another content: waited for until it holds still longer.
        assert!(!painted(0.5776, 1));
        assert!(!painted(0.5776, STEADY_RENDERS - 1));
        assert!(painted(0.5776, STEADY_RENDERS));
    }

    #[test]
    fn a_flight_goes_to_an_icon_of_any_screen() {
        let window = Rect::new(500, 300, 980, 620);
        let icon = Rect::new(1200, 1380, 1248, 1428);
        assert!(accepts(window, icon, &[LEFT, MAIN]));
        // The icon of a Dock on the other screen, which lists every screen's applications.
        let elsewhere = Rect::new(-1000, 1030, -952, 1078);
        assert!(accepts(window, elsewhere, &[LEFT, MAIN]));
        // Off every screen: no flight.
        assert!(!accepts(
            window,
            Rect::new(9000, 0, 9048, 48),
            &[LEFT, MAIN]
        ));
    }

    #[test]
    fn the_icon_of_the_window_s_screen_comes_first() {
        let window = Rect::new(500, 300, 980, 620);
        let here = Rect::new(1200, 1380, 1248, 1428);
        let elsewhere = Rect::new(-1000, 1030, -952, 1078);
        let monitors = [LEFT, MAIN];
        assert_eq!(choose(window, &[elsewhere, here], &monitors), Some(here));
        assert_eq!(choose(window, &[here, elsewhere], &monitors), Some(here));
        // No icon on its screen: the one of the Dock that lists every screen.
        assert_eq!(choose(window, &[elsewhere], &monitors), Some(elsewhere));
        // A window astride two screens belongs to the one holding its center.
        let astride = Rect::new(-1500, 200, 300, 800);
        assert_eq!(
            choose(astride, &[here, elsewhere], &monitors),
            Some(elsewhere)
        );
        // Nothing to fly to.
        assert_eq!(choose(window, &[], &monitors), None);
        assert_eq!(choose(window, &[Rect::default()], &monitors), None);
    }

    #[test]
    fn no_flight_without_a_real_icon_or_window() {
        let window = Rect::new(500, 300, 980, 620);
        assert!(!accepts(window, Rect::default(), &[MAIN]));
        assert!(!accepts(
            Rect::default(),
            Rect::new(10, 10, 58, 58),
            &[MAIN]
        ));
        // Not an icon: a whole surface.
        assert!(!accepts(window, Rect::new(0, 0, 2560, 1440), &[MAIN]));
        // Off every screen (a minimized window's parking place).
        let parked = Rect::new(-32000, -32000, -31840, -31972);
        assert!(!accepts(parked, Rect::new(10, 10, 58, 58), &[MAIN]));
        // No monitor known.
        assert!(!accepts(window, Rect::new(10, 10, 58, 58), &[]));
    }

    #[test]
    fn transitions_are_off_only_for_a_shown_window_with_an_icon() {
        assert!(wants_off(true, false, true));
        // Minimized: a restore asked elsewhere keeps Windows' own transition.
        assert!(!wants_off(true, true, true));
        // No icon in any surface: native.
        assert!(!wants_off(false, false, true));
        // The user turned the animations off: nothing to replace.
        assert!(!wants_off(true, false, false));
    }

    #[test]
    fn the_window_lands_in_the_icon_without_being_stretched() {
        let icon = Rect::new(1000, 1380, 1048, 1428);
        let wide = fit(Rect::new(0, 0, 800, 400), icon);
        assert_eq!(wide, Rect::new(1000, 1392, 1048, 1416));
        let tall = fit(Rect::new(0, 0, 300, 600), icon);
        assert_eq!(tall, Rect::new(1012, 1380, 1036, 1428));
        assert_eq!(fit(Rect::default(), icon), icon);
    }

    #[test]
    fn a_flight_starts_and_ends_on_its_rectangles() {
        let window = Rect::new(500, 300, 980, 620);
        let icon = Rect::new(1200, 1380, 1248, 1428);
        assert_eq!(frame(window, icon, 0., true), (window, 255));
        assert_eq!(frame(window, icon, 1., true), (icon, FADED as u8));
        assert_eq!(frame(icon, window, 0., false), (icon, FADED as u8));
        assert_eq!(frame(icon, window, 1., false), (window, 255));
        // Toward the icon it starts slowly, out of it it starts fast.
        let (slow, _) = frame(window, icon, 0.25, true);
        let (fast, _) = frame(icon, window, 0.25, false);
        assert!(slow.left - window.left < (fast.left - icon.left).abs());
        // Out of range is clamped.
        assert_eq!(frame(window, icon, 3., true).0, icon);
    }

    #[test]
    fn the_thumbnail_fades_into_the_restored_window() {
        assert_eq!(handover(0.), 255);
        assert_eq!(handover(1.), 0);
        assert_eq!(handover(2.), 0);
        // It goes fast first: past half of it at a third of the time.
        assert!(handover(1. / 3.) < 128);
        assert!(handover(0.5) > handover(0.75));
    }

    #[test]
    fn the_thumbnail_stands_where_dwm_draws_the_window() {
        // Notepad, measured: window rectangle 1024 x 576, thumbnail source 1014 x 571, frame
        // bounds (645, 240, 1659, 811).
        let window = Rect::new(640, 240, 1664, 816);
        assert_eq!(
            visible_part(window, (1014, 571)),
            Rect::new(645, 240, 1659, 811)
        );
        // Maximized, or no invisible border: whole.
        assert_eq!(visible_part(window, (1024, 576)), window);
        // A source size that cannot be: whole.
        assert_eq!(visible_part(window, (0, 0)), window);
        assert_eq!(visible_part(window, (2000, 571)), window);
    }

    fn picture(width: i32, height: i32, pixel: impl Fn(i32, i32) -> u32) -> Picture {
        Picture {
            width,
            height,
            pixels: (0..width * height)
                .map(|i| pixel(i % width, i / width))
                .collect(),
        }
    }

    #[test]
    fn a_window_that_lost_its_content_differs_from_its_picture() {
        let grey = 0xff20_2020;
        let painted = picture(90, 60, |x, y| {
            if y < 6 && x % 4 == 0 {
                0xffff_ffff
            } else {
                grey
            }
        });
        let empty = picture(90, 60, |_, _| grey);
        assert_eq!(differing(&painted, &painted), 0.);
        let apart = differing(&painted, &empty);
        assert!(apart > SAME, "{apart}");
        // An active title bar a little darker: the same picture.
        let active = picture(90, 60, |x, y| {
            if y < 6 && x % 4 == 0 {
                0xffff_ffff
            } else if y < 3 {
                0xff18_1818
            } else {
                grey
            }
        });
        assert!(differing(&painted, &active) < SAME);
        // Not the same size: apart.
        assert_eq!(differing(&painted, &picture(10, 10, |_, _| grey)), 1.);
    }

    #[test]
    fn the_still_picture_is_opaque_but_its_unpainted_corners() {
        let shown = picture(100, 80, |x, y| {
            if !(3..97).contains(&x) && !(3..77).contains(&y) {
                0
            } else {
                0x0020_2020
            }
        });
        let still = still_pixels(&shown);
        assert_eq!(still[0], 0);
        assert_eq!(still[99], 0);
        assert_eq!(still[100 * 79 + 99], 0);
        assert_eq!(still[100 * 40 + 50], 0xff20_2020);
        // Black inside the picture stays black and opaque.
        let dark = picture(100, 80, |_, _| 0);
        assert_eq!(still_pixels(&dark)[100 * 40 + 50], 0xff00_0000);
    }

    #[test]
    fn the_restored_rectangle_is_in_screen_pixels() {
        // A Dock reserved 80 pixels at the left of the work area: workspace (0, 0) is (80, 0).
        let monitor = MAIN;
        let work = Rect::new(80, 0, 2560, 1440);
        let normal = Rect::new(420, 300, 900, 620);
        assert_eq!(
            restored_place(normal, monitor, work, false),
            Rect::new(500, 300, 980, 620)
        );
        // Minimized from maximized: back over the work area.
        assert_eq!(restored_place(normal, monitor, work, true), work);
        // A second screen: the offset is that of its own work area.
        let right = Rect::new(2560, 0, 4480, 1080);
        let right_work = Rect::new(2560, 40, 4480, 1080);
        assert_eq!(
            restored_place(Rect::new(2660, 100, 3160, 500), right, right_work, false),
            Rect::new(2660, 140, 3160, 540)
        );
    }
}
