//! First-party notification-area icon for gloof lifecycle actions.
//!
//! The icon is a regular `Shell_NotifyIcon` owner. The systray spy therefore captures and renders it
//! exactly like third-party icons, while Explorer still receives the relayed registration.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetIconInfo,
    GetMessageW, HICON, ICONINFO, KillTimer, LoadIconW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage, WM_APP, WM_CLOSE, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, PCWSTR, w};

const ICON_ID: u32 = 1;
const WM_TRAY_CALLBACK: u32 = WM_APP + 0x41;
const WM_ICON_CLICK: u32 = WM_APP + 0x42;
const WM_SHOW_MENU: u32 = WM_APP + 0x43;
const WM_READD_ICON: u32 = WM_APP + 0x44;
const WM_CHECK_STOP: u32 = WM_APP + 0x45;
const WM_SET_DOT: u32 = WM_APP + 0x46;
const MENU_CARVE: u32 = 1_006;
const MENU_SETTINGS: u32 = 1_001;
const MENU_RESTART: u32 = 1_002;
const MENU_QUIT: u32 = 1_003;
const MENU_LOGS: u32 = 1_004;
const MENU_UNINSTALL: u32 = 1_005;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ControlAction {
    /// A click on the icon: the product decides what it opens (Carve while the shell runs).
    IconClick,
    /// Opens Carve, the compact editor.
    OpenCarve,
    OpenSettings,
    /// Shows the log folder in File Explorer.
    OpenLogsFolder,
    Restart,
    Quit,
    /// Opens the gloof uninstaller window. Offered by the public install only.
    Uninstall,
}

/// Entries of the icon's menu that depend on the installation.
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub struct MenuOptions {
    /// "Uninstall gloof": only the public Velopack installation can remove itself.
    pub uninstall: bool,
}

/// Closes the Settings window as part of a full shell quit.
///
/// Settings is the GPUI application: GPUI's fixed window class, told apart from the
/// shell surfaces and from the Settings of another profile by its exact `title`
/// (`loof_profile::Profile::settings_window_title`).
pub fn close_settings_window(title: &str) {
    if let Ok(hwnd) = unsafe { FindWindowW(w!("Zed::Window"), &HSTRING::from(title)) } {
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

type ActionSink = Box<dyn FnMut(ControlAction)>;

/// The callback window while [`run`] owns it, for [`wake`].
static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Has the loop check its stop at once, instead of at its next tick: a restart does not wait on
/// it.
pub fn wake() {
    let hwnd = WINDOW.load(Ordering::Acquire);
    if hwnd != 0 {
        let _ = unsafe {
            PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_CHECK_STOP,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

/// The colour of the `warn` dot over the icon, packed `0x01RRGGBB`; `0` is no dot.
static DOT: AtomicU32 = AtomicU32::new(0);

fn pack_dot(color: Option<[u8; 3]>) -> u32 {
    color.map_or(0, |[r, g, b]| {
        0x0100_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
    })
}

fn unpack_dot(value: u32) -> Option<[u8; 3]> {
    (value != 0).then_some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

/// The dot the icon is asked to carry now: Carve is hidden with a draft pending.
pub fn warn_dot() -> Option<[u8; 3]> {
    unpack_dot(DOT.load(Ordering::Acquire))
}

/// Draws (`Some(colour)`) or takes off (`None`) a small dot over the icon. The loop redraws it on its
/// own thread; before the icon exists, or after it is gone, the state is simply kept for the next
/// time it is added.
pub fn set_warn_dot(color: Option<[u8; 3]>) {
    DOT.store(pack_dot(color), Ordering::Release);
    let hwnd = WINDOW.load(Ordering::Acquire);
    if hwnd != 0 {
        let _ =
            unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_SET_DOT, WPARAM(0), LPARAM(0)) };
    }
}

/// Where the dot sits, in the square of an icon `side` pixels wide: bottom right, a fifth of the
/// side in radius, ringed by a dark halo so that it reads on any tray background.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dot {
    centre: f32,
    radius: f32,
    ring: f32,
}

impl Dot {
    fn for_side(side: u32) -> Self {
        let side = side as f32;
        Self {
            centre: side * 0.72,
            radius: (side * 0.2).max(3.),
            ring: (side * 0.05).max(1.),
        }
    }
}

/// The night of the design system (`--bg`), the ring of the dot.
const DOT_RING: [u8; 3] = [0x14, 0x15, 0x17];

/// Composites `rgb` at `alpha` over the straight-alpha BGRA `pixel`.
fn blend(pixel: &mut [u8], rgb: [u8; 3], alpha: f32) {
    let under = f32::from(pixel[3]) / 255.;
    let out = alpha + under * (1. - alpha);
    if out <= 0. {
        return;
    }
    for (slot, channel) in [(0, rgb[2]), (1, rgb[1]), (2, rgb[0])] {
        let mixed =
            (f32::from(channel) * alpha + f32::from(pixel[slot]) * under * (1. - alpha)) / out;
        pixel[slot] = mixed.round().clamp(0., 255.) as u8;
    }
    pixel[3] = (out * 255.).round().clamp(0., 255.) as u8;
}

/// Paints the dot over `pixels`, `side` x `side` BGRA, straight alpha, row by row, anti-aliased.
fn overlay_dot(pixels: &mut [u8], side: u32, color: [u8; 3]) {
    let dot = Dot::for_side(side);
    let coverage = |distance: f32, radius: f32| (radius - distance + 0.5).clamp(0., 1.);
    for row in 0..side {
        for column in 0..side {
            let (dx, dy) = (
                column as f32 + 0.5 - dot.centre,
                row as f32 + 0.5 - dot.centre,
            );
            let distance = (dx * dx + dy * dy).sqrt();
            let ring = coverage(distance, dot.radius + dot.ring);
            if ring <= 0. {
                continue;
            }
            let at = ((row * side + column) * 4) as usize;
            let pixel = &mut pixels[at..at + 4];
            // The ring first, the core over it.
            blend(pixel, DOT_RING, ring);
            blend(pixel, color, coverage(distance, dot.radius));
        }
    }
}

/// A copy of `base` with the dot over it, or `None` when the icon cannot be read.
///
/// # Safety
/// `base` is a valid icon handle; GDI calls on the calling thread.
unsafe fn icon_with_dot(base: HICON, color: [u8; 3]) -> Option<HICON> {
    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(base, &mut info) }.ok()?;
    let (colour_bitmap, mask_bitmap) = (info.hbmColor, info.hbmMask);
    let made = unsafe { dotted_copy(colour_bitmap, color) };
    unsafe {
        if !colour_bitmap.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(colour_bitmap.0));
        }
        if !mask_bitmap.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(mask_bitmap.0));
        }
    }
    made
}

/// The icon made from the colour bitmap `source` with the dot over it.
///
/// # Safety
/// `source` is a valid bitmap; GDI calls on the calling thread.
unsafe fn dotted_copy(source: HBITMAP, color: [u8; 3]) -> Option<HICON> {
    if source.is_invalid() {
        return None;
    }
    let mut bitmap = BITMAP::default();
    let read = unsafe {
        GetObjectW(
            HGDIOBJ(source.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bitmap as *mut BITMAP).cast()),
        )
    };
    let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
    if read == 0 || width <= 0 || width != height {
        return None;
    }
    let side = width as u32;
    let header = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        // Negative: top-down rows.
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut info = BITMAPINFO {
        bmiHeader: header,
        ..Default::default()
    };
    let mut pixels = vec![0_u8; (side * side * 4) as usize];
    let screen = unsafe { GetDC(None) };
    let rows = unsafe {
        GetDIBits(
            screen,
            source,
            0,
            side,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    if rows == 0 {
        unsafe { ReleaseDC(None, screen) };
        return None;
    }
    // An icon with no alpha at all (legacy, drawn through its mask) is made opaque where it has
    // colour, so the dot does not turn the rest of the square on.
    if pixels.chunks_exact(4).all(|pixel| pixel[3] == 0) {
        for pixel in pixels.chunks_exact_mut(4) {
            if pixel[..3].iter().any(|channel| *channel != 0) {
                pixel[3] = 255;
            }
        }
    }
    overlay_dot(&mut pixels, side, color);
    let mut bits = std::ptr::null_mut();
    let colour =
        unsafe { CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) };
    unsafe { ReleaseDC(None, screen) };
    let Ok(colour) = colour else {
        return None;
    };
    if bits.is_null() {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(colour.0));
        }
        return None;
    }
    // SAFETY: `bits` is the section's `side * side * 4` bytes.
    unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len()) };
    // The alpha channel carries the shape: the mask is all zeros.
    let mask = unsafe { CreateBitmap(width, height, 1, 1, None) };
    let icon_info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: colour,
    };
    let icon = unsafe { CreateIconIndirect(&icon_info) }.ok();
    unsafe {
        let _ = DeleteObject(HGDIOBJ(colour.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
    }
    icon
}

thread_local! {
    static ACTION_SINK: RefCell<Option<ActionSink>> = const { RefCell::new(None) };
}

/// Owns the hidden callback window and notification icon until cooperative shutdown.
pub fn run(
    options: MenuOptions,
    on_action: impl FnMut(ControlAction) + 'static,
    mut is_captured: impl FnMut(i64, u32) -> bool,
    should_stop: impl Fn() -> bool,
    mut on_tick: impl FnMut(),
) -> Result<(), String> {
    ACTION_SINK.with(|slot| *slot.borrow_mut() = Some(Box::new(on_action)));
    let outcome = unsafe { run_message_loop(options, &mut is_captured, should_stop, &mut on_tick) };
    ACTION_SINK.with(|slot| *slot.borrow_mut() = None);
    outcome
}

unsafe fn run_message_loop(
    options: MenuOptions,
    is_captured: &mut impl FnMut(i64, u32) -> bool,
    should_stop: impl Fn() -> bool,
    on_tick: &mut impl FnMut(),
) -> Result<(), String> {
    let hinstance = unsafe { GetModuleHandleW(None) }
        .map_err(|error| format!("control tray module handle unavailable: {error}"))?;
    let class_name = w!("gloof.control.tray");
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassW(&class) };
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            class_name,
            w!("gloof control tray"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .map_err(|error| format!("control tray window creation failed: {error}"))?;

    let icon_resource = PCWSTR(std::ptr::without_provenance::<u16>(1));
    let icon = unsafe { LoadIconW(Some(hinstance.into()), icon_resource) }
        .map_err(|error| format!("gloof tray icon resource unavailable: {error}"))?;
    let mut icon_data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: icon,
        ..Default::default()
    };
    write_wide_buffer(&mut icon_data.szTip, "gloof");

    let taskbar_created = taskbar_created_message();
    WINDOW.store(hwnd.0 as isize, Ordering::Release);
    let timer = unsafe { SetTimer(Some(hwnd), 1, 500, None) };
    let mut icon_added = false;
    // The icon with its dot, while there is one; the plain icon is `icon`.
    let mut dotted: Option<HICON> = None;
    let mut message = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) }.0;
        if result <= 0 {
            break;
        }
        if message.message == WM_TIMER {
            on_tick();
            if should_stop() {
                break;
            }
            if registration_needs_retry(icon_added, is_captured(hwnd.0 as i64, ICON_ID)) {
                icon_added = false;
            }
            if !icon_added && systray_host_ready() {
                // A dot asked for before the icon existed (or while Explorer was away) is drawn now.
                if dotted.is_none()
                    && let Some(color) = warn_dot()
                {
                    dotted = unsafe { icon_with_dot(icon, color) };
                    icon_data.hIcon = dotted.unwrap_or(icon);
                }
                icon_added = unsafe { Shell_NotifyIconW(NIM_ADD, &icon_data) }.as_bool();
            }
            continue;
        }
        if message.message == WM_CHECK_STOP {
            if should_stop() {
                break;
            }
            continue;
        }
        if message.message == WM_SET_DOT {
            let next = warn_dot().and_then(|color| unsafe { icon_with_dot(icon, color) });
            icon_data.hIcon = next.unwrap_or(icon);
            if icon_added {
                let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &icon_data) };
            }
            if let Some(previous) = std::mem::replace(&mut dotted, next) {
                let _ = unsafe { DestroyIcon(previous) };
            }
            continue;
        }
        if message.message == taskbar_created || message.message == WM_READD_ICON {
            icon_added = false;
            continue;
        }
        if message.message == WM_ICON_CLICK {
            dispatch(ControlAction::IconClick);
            continue;
        }
        if message.message == WM_SHOW_MENU {
            if let Some(action) = unsafe { show_menu(hwnd, options) } {
                dispatch(action);
            }
            continue;
        }
        let _ = unsafe { TranslateMessage(&message) };
        unsafe { DispatchMessageW(&message) };
    }

    WINDOW.store(0, Ordering::Release);
    if icon_added {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data) };
    }
    if let Some(previous) = dotted.take() {
        let _ = unsafe { DestroyIcon(previous) };
    }
    if timer != 0 {
        let _ = unsafe { KillTimer(Some(hwnd), timer) };
    }
    let _ = unsafe { DestroyWindow(hwnd) };
    Ok(())
}

fn taskbar_created_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

fn registration_needs_retry(shell_accepted: bool, provider_captured: bool) -> bool {
    shell_accepted && !provider_captured
}

fn systray_host_ready() -> bool {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), w!("gloof systray host")) }.is_ok()
}

fn dispatch(action: ControlAction) {
    ACTION_SINK.with(|slot| {
        if let Some(sink) = slot.borrow_mut().as_mut() {
            sink(action);
        }
    });
}

/// One line of the icon's menu: an action id and its label, or a separator (`None`).
type MenuLine = Option<(u32, PCWSTR)>;

/// The menu, top to bottom. "Uninstall gloof" sits last, apart from Quit, so that a hurried
/// Quit never lands on it; it only opens a confirmation window anyway.
fn menu_lines(options: MenuOptions) -> Vec<MenuLine> {
    let mut lines = vec![
        Some((MENU_CARVE, w!("Customize"))),
        Some((MENU_SETTINGS, w!("Open Settings"))),
        Some((MENU_LOGS, w!("Open logs folder"))),
        None,
        Some((MENU_RESTART, w!("Restart gloof"))),
        Some((MENU_QUIT, w!("Quit gloof"))),
    ];
    if options.uninstall {
        lines.push(None);
        lines.push(Some((MENU_UNINSTALL, w!("Uninstall gloof"))));
    }
    lines
}

unsafe fn show_menu(hwnd: HWND, options: MenuOptions) -> Option<ControlAction> {
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    let built = menu_lines(options)
        .into_iter()
        .try_for_each(|line| match line {
            Some((id, label)) => unsafe { AppendMenuW(menu, MF_STRING, id as usize, label) },
            None => unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) },
        });
    if built.is_err() {
        let _ = unsafe { DestroyMenu(menu) };
        return None;
    }
    let mut cursor = POINT::default();
    let _ = unsafe { GetCursorPos(&mut cursor) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    let selected = unsafe {
        TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            cursor.x,
            cursor.y,
            hwnd,
            None,
        )
    }
    .0 as u32;
    let _ = unsafe { DestroyMenu(menu) };
    let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
    action_for_menu_id(selected)
}

fn action_for_menu_id(id: u32) -> Option<ControlAction> {
    match id {
        MENU_CARVE => Some(ControlAction::OpenCarve),
        MENU_SETTINGS => Some(ControlAction::OpenSettings),
        MENU_LOGS => Some(ControlAction::OpenLogsFolder),
        MENU_RESTART => Some(ControlAction::Restart),
        MENU_QUIT => Some(ControlAction::Quit),
        MENU_UNINSTALL => Some(ControlAction::Uninstall),
        _ => None,
    }
}

fn write_wide_buffer<const N: usize>(target: &mut [u16; N], value: &str) {
    target.fill(0);
    for (slot, code_unit) in target
        .iter_mut()
        .take(N.saturating_sub(1))
        .zip(value.encode_utf16())
    {
        *slot = code_unit;
    }
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == taskbar_created_message() {
        let _ = unsafe { PostMessageW(Some(hwnd), WM_READD_ICON, WPARAM(0), LPARAM(0)) };
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    if message == WM_TRAY_CALLBACK && wparam.0 as u32 == ICON_ID {
        let mouse_message = lparam.0 as u32;
        let internal = match mouse_message {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => Some(WM_ICON_CLICK),
            WM_RBUTTONUP => Some(WM_SHOW_MENU),
            _ => None,
        };
        if let Some(internal) = internal {
            let _ = unsafe { PostMessageW(Some(hwnd), internal, WPARAM(0), LPARAM(0)) };
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids_are_closed_over_product_actions() {
        assert_eq!(
            action_for_menu_id(MENU_SETTINGS),
            Some(ControlAction::OpenSettings)
        );
        assert_eq!(
            action_for_menu_id(MENU_CARVE),
            Some(ControlAction::OpenCarve)
        );
        assert_eq!(
            action_for_menu_id(MENU_RESTART),
            Some(ControlAction::Restart)
        );
        assert_eq!(action_for_menu_id(MENU_QUIT), Some(ControlAction::Quit));
        assert_eq!(
            action_for_menu_id(MENU_LOGS),
            Some(ControlAction::OpenLogsFolder)
        );
        assert_eq!(
            action_for_menu_id(MENU_UNINSTALL),
            Some(ControlAction::Uninstall)
        );
        assert_eq!(action_for_menu_id(0), None);
        assert_eq!(action_for_menu_id(999_999), None);
    }

    #[test]
    fn the_menu_offers_carve_and_settings_both() {
        let ids: Vec<u32> = menu_lines(MenuOptions::default())
            .into_iter()
            .flatten()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(&ids[..2], &[MENU_CARVE, MENU_SETTINGS]);
    }

    #[test]
    fn uninstall_is_listed_last_and_only_when_offered() {
        let ids = |options| -> Vec<Option<u32>> {
            menu_lines(options)
                .into_iter()
                .map(|line| line.map(|(id, _)| id))
                .collect()
        };
        let without = ids(MenuOptions::default());
        assert!(!without.contains(&Some(MENU_UNINSTALL)));
        assert_eq!(without.last(), Some(&Some(MENU_QUIT)));
        let with = ids(MenuOptions { uninstall: true });
        assert_eq!(&with[..without.len()], &without[..]);
        assert_eq!(&with[without.len()..], &[None, Some(MENU_UNINSTALL)]);
    }

    #[test]
    fn the_dot_is_kept_as_asked_and_taken_off() {
        // The only test that touches the process-wide state.
        assert_eq!(warn_dot(), None);
        set_warn_dot(Some([0xe8, 0xb3, 0x4b]));
        assert_eq!(warn_dot(), Some([0xe8, 0xb3, 0x4b]));
        set_warn_dot(None);
        assert_eq!(warn_dot(), None);
        // Black is a colour, not "no dot".
        assert_eq!(unpack_dot(pack_dot(Some([0, 0, 0]))), Some([0, 0, 0]));
    }

    fn pixel(pixels: &[u8], side: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * side + x) * 4) as usize;
        [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
    }

    #[test]
    fn the_dot_paints_the_bottom_right_corner_and_leaves_the_rest_alone() {
        let side = 32;
        let mut pixels = vec![0_u8; (side * side * 4) as usize];
        overlay_dot(&mut pixels, side, [0xe8, 0xb3, 0x4b]);
        // The middle of the dot is the colour, opaque (BGRA).
        let middle = Dot::for_side(side).centre as u32;
        assert_eq!(
            pixel(&pixels, side, middle, middle),
            [0x4b, 0xb3, 0xe8, 255]
        );
        // Just outside the colour, the dark ring.
        let dot = Dot::for_side(side);
        let ring_x = (dot.centre + dot.radius + dot.ring * 0.5) as u32;
        let ring = pixel(&pixels, side, ring_x, middle);
        assert!(ring[3] > 128, "{ring:?}");
        assert!(
            ring[0] < 0x40 && ring[1] < 0x40 && ring[2] < 0x40,
            "{ring:?}"
        );
        // The top left of the icon is untouched.
        assert_eq!(pixel(&pixels, side, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, side, 5, 5), [0, 0, 0, 0]);
        // Anything the dot did not reach is the same bytes as before.
        let touched = pixels.chunks_exact(4).filter(|p| p[3] != 0).count();
        assert!(touched > 40 && touched < 250, "{touched} pixels touched");
    }

    #[test]
    fn the_dot_over_an_opaque_icon_keeps_it_opaque_and_scales_with_the_icon() {
        for side in [16_u32, 24, 32, 48] {
            let mut pixels = [0x80, 0x40, 0x20, 255].repeat((side * side) as usize);
            overlay_dot(&mut pixels, side, [0xe8, 0xb3, 0x4b]);
            assert!(pixels.chunks_exact(4).all(|p| p[3] == 255), "{side}");
            let dot = Dot::for_side(side);
            let middle = dot.centre as u32;
            assert_eq!(
                pixel(&pixels, side, middle, middle),
                [0x4b, 0xb3, 0xe8, 255],
                "{side}"
            );
            assert!(dot.radius >= 3. && dot.centre + dot.radius + dot.ring <= side as f32 + 1.);
        }
    }

    #[test]
    fn tooltip_buffer_is_terminated_and_bounded() {
        let mut buffer = [0xffff; 5];
        write_wide_buffer(&mut buffer, "gloofy");
        assert_eq!(buffer, ['g' as u16, 'l' as u16, 'o' as u16, 'o' as u16, 0]);
    }

    #[test]
    fn shell_success_is_not_registration_until_our_provider_captures_the_icon() {
        assert!(registration_needs_retry(true, false));
        assert!(!registration_needs_retry(true, true));
        assert!(!registration_needs_retry(false, false));
    }
}
