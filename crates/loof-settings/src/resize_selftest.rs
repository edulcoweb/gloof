//! Resize test (`LOOF_SETTINGS_GPUI_RESIZE_SELFTEST=<report.json>`),
//! never active without the variable. It resizes **its own window** with `SetWindowPos` (in
//! bursts and at varied intervals, enlargements then reductions: the same `WM_SIZE` path as
//! the user's handle) and reads the kit's presentation log
//! ([`loof_gpui_kit::presentation::Trace`]).
//!
//! No screen copy: the log reads back the buffer of the window's **own swap chain** at each
//! presented frame, and reconstructs from the DirectComposition tree what the screen could show of
//! it. The test fails (exit code 1) if a presented frame has a pixel with alpha < 255 or is empty,
//! if a DirectComposition validation made visible an empty tree or a chain that presented nothing
//! at its size, or if the window presented no frame.
//!
//! Then the renderer goes through the loss of its device ([`presentation::
//! inject_renderer_loss`]): the window must get a new composition tree and draw in it again.

use std::time::Duration;

use gpui::{App, WindowHandle};
use loof_gpui_kit::presentation::{self, Trace};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::json;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
};

use crate::app::Shell;

/// Number of successive sizes of the test.
const STEPS: u32 = 90;

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var("LOOF_SETTINGS_GPUI_RESIZE_SELFTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(3)).await;
        let hwnd = handle
            .update(cx, |_, window, _| match window.window_handle() {
                Ok(found) => match found.as_raw() {
                    RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
                    _ => None,
                },
                Err(_) => None,
            })
            .ok()
            .flatten();
        let Some(hwnd) = hwnd else {
            eprintln!("[resize-selftest] no window handle");
            std::process::exit(1);
        };
        presentation::trace_start();
        for step in 0..STEPS {
            // Outer sizes (frame included) that go up and down, from 720×520 (the window stops at
            // its minimum, 704×480 of client area, whatever it is asked) to 1520×940.
            let width = 720 + (step * 137 % 800) as i32;
            let height = 520 + (step * 89 % 420) as i32;
            // SAFETY: resizes the window of this process, from its UI thread, outside any
            // borrow of the application: the `WM_SIZE` follows the path of a real resize.
            let resized = unsafe {
                SetWindowPos(
                    HWND(hwnd as *mut _),
                    None,
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            if let Err(error) = resized {
                eprintln!("[resize-selftest] SetWindowPos failed: {error}");
            }
            // One burst out of three: the window has no time to repaint between two sizes.
            let pause = match step % 3 {
                0 => 0,
                1 => 6,
                _ => 35,
            };
            if pause > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(pause))
                    .await;
            }
        }
        cx.background_executor()
            .timer(Duration::from_millis(600))
            .await;
        let trace = presentation::trace_take().unwrap_or_default();
        let backdrop = presentation::backdrop_color(hwnd);
        // The loss of the device: the window gets a new composition tree on the new device
        // and draws again in it, never its frame alone.
        let trees_before = presentation::trees_made(hwnd);
        let frames_before = presentation::frames_presented(hwnd);
        let injected = presentation::inject_renderer_loss(hwnd);
        // The draw that takes the loss draws nothing; the ones after draw on the new device.
        for _ in 0..4 {
            let _ = handle.update(cx, |_, window, _| window.refresh());
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
        }
        let trees_after = presentation::trees_made(hwnd);
        let frames_after = presentation::frames_presented(hwnd);
        let backdrop_after = presentation::backdrop_color(hwnd);
        let drawn = presentation::capture_frame(hwnd)
            .is_ok_and(|frame| frame.rgb.iter().any(|&channel| channel != 0));
        let recovered = injected
            && trees_after == trees_before + 1
            && frames_after > frames_before
            && backdrop_after.is_some()
            && drawn;
        let ok = verdict(&trace) && backdrop.is_some() && recovered;
        let report = json!({
            "ok": ok,
            "renderer_loss": {
                "ok": recovered,
                "injected": injected,
                "trees": [trees_before, trees_after],
                "frames_presented_after": frames_after.saturating_sub(frames_before),
                "backdrop_after": backdrop_after,
                "drawn_after": drawn,
            },
            "steps": STEPS,
            "resizes": trace.resizes,
            "presents": trace.presents,
            "presents_with_transparent_pixels": trace.presents_with_transparent_pixels,
            "presents_empty": trace.presents_empty,
            "max_transparent_pixels": trace.max_transparent_pixels,
            "exposed_commits": trace.exposed_commits,
            "backdrop": backdrop,
            "fresh_buffers_transparent": trace.fresh_buffers_transparent,
            "max_resize_to_present_ms": trace.max_resize_to_present_us as f64 / 1000.,
            "events": trace.events,
        });
        let text = serde_json::to_string_pretty(&report).unwrap_or_default();
        let _ = std::fs::write(&report_path, &text);
        eprintln!("[resize-selftest] {}", if ok { "OK" } else { "FAILED" });
        std::process::exit(i32::from(!ok));
    })
    .detach();
}

/// The invariants of the opaque window (see the module).
fn verdict(trace: &Trace) -> bool {
    trace.resizes > 0
        && trace.presents > 0
        && trace.presents_with_transparent_pixels == 0
        && trace.presents_empty == 0
        && trace.exposed_commits == 0
}
