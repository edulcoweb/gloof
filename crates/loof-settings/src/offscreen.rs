//! Off-screen window for the in-process captures (`LOOF_SETTINGS_GPUI_OFFSCREEN=1`), never active
//! without the variable. The capture reads back the window's swap chain (`capture.rs`): it does not
//! need the window to be on screen. A capture run while the user is working must show nothing and
//! take no focus:
//!
//! - the window is created **hidden** (`show: false`, `focus: false` in `main.rs`): GPUI neither
//!   places nor activates it (under Windows, only `activate_window` would);
//! - before being made visible, it becomes a tool window that does not activate
//!   (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, without `WS_EX_APPWINDOW`): no taskbar button,
//!   no Alt+Tab, no focus;
//! - it is made visible only **at the same time** as it is placed to the left of the whole virtual
//!   desktop (a single `SetWindowPos`): it appears on no screen, at no moment.

use std::time::Duration;

use gpui::{AsyncApp, Render, WindowHandle};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

/// The margin between the window and the left edge of the virtual desktop.
const MARGIN: i32 = 4_000;

/// The variable is set.
pub fn requested() -> bool {
    std::env::var_os("LOOF_SETTINGS_GPUI_OFFSCREEN").is_some()
}

fn hwnd_of<V: 'static + Render>(
    handle: WindowHandle<V>,
    cx: &mut gpui::App,
) -> Option<(HWND, f32)> {
    handle
        .update(cx, |_, window, _| {
            let raw = window.window_handle().ok()?.as_raw();
            match raw {
                RawWindowHandle::Win32(win32) => {
                    Some((HWND(win32.hwnd.get() as *mut _), window.scale_factor()))
                }
                _ => None,
            }
        })
        .ok()
        .flatten()
}

/// The frame (borders, title): what the window rectangle adds to its client area.
fn frame_of(hwnd: HWND) -> (i32, i32) {
    let (mut outer, mut client) = (RECT::default(), RECT::default());
    // SAFETY: `hwnd` is the live window of this process; both calls only read.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut outer);
        let _ = GetClientRect(hwnd, &mut client);
    }
    (
        (outer.right - outer.left) - (client.right - client.left),
        (outer.bottom - outer.top) - (client.bottom - client.top),
    )
}

/// Places the hidden window off any screen, with a client area of `size` logical pixels, then
/// makes it visible in the same gesture. Then fixes the size if the scale of the nearest screen
/// differs from that at creation.
pub fn park<V: 'static + Render>(handle: WindowHandle<V>, size: (f32, f32), cx: &mut gpui::App) {
    let Some((hwnd, scale)) = hwnd_of(handle, cx) else {
        eprintln!("[loof-settings] offscreen: no window handle");
        return;
    };
    let (frame_w, frame_h) = frame_of(hwnd);
    let width = (size.0 * scale).round() as i32 + frame_w;
    let height = (size.1 * scale).round() as i32 + frame_h;
    // SAFETY: window of this process; styles and position only.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let style = (style & !(WS_EX_APPWINDOW.0 as isize))
            | WS_EX_TOOLWINDOW.0 as isize
            | WS_EX_NOACTIVATE.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN) - width - MARGIN;
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let _ = SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        );
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        let _ = cx.update(|cx| {
            let Some((hwnd, scale)) = hwnd_of(handle, cx) else {
                return;
            };
            let (frame_w, frame_h) = frame_of(hwnd);
            let width = (size.0 * scale).round() as i32 + frame_w;
            let height = (size.1 * scale).round() as i32 + frame_h;
            // SAFETY: window of this process; size only, without moving or activating it.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
                );
            }
        });
    })
    .detach();
}
