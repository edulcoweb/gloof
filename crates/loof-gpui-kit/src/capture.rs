//! In-process capture driver for a GPUI window: the application rereads **its own
//! render** ([`crate::presentation::capture_png`]), never the screen. Shared by GPUI Settings and
//! the kit gallery.
//!
//! **Repository rule: no screen copy** (`CopyFromScreen`, `BitBlt`/`StretchBlt` from a screen or
//! window DC, `PrintWindow`, Graphics Capture on a window or a monitor, external
//! tool). The window is a DirectComposition surface: `PrintWindow` does not see it, and a copy
//! of the screen area photographs whatever covers it, that is the user's desktop. The one exception
//! is the `Picker` of `Accent color`, on the user's gesture and for a few pixels.
//!
//! | Variable | Effect |
//! | --- | --- |
//! | `LOOF_SETTINGS_GPUI_CAPTURE=<image.png>` (or `LOOF_GPUI_CAPTURE`) | captures once after the delay, writes the PNG, quits; exit code 1 on failure |
//! | `LOOF_SETTINGS_GPUI_CAPTURE_DELAY_MS` | wait before the capture, window open (2,000 by default) |
//! | `LOOF_SETTINGS_GPUI_CAPTURE_HOVER=<x>,<y>` | before the capture, feeds the window one pointer move to that point (logical px in the client area), posted to its own window: the hover styles under it are painted, the system pointer does not move |
//! | `LOOF_GPUI_CAPTURE_WATCH=<folder>` | on-demand mode: a script writes the PNG path into `<folder>/request.txt` (write then rename), the application captures then writes `<folder>/response.txt` (`ok path` or `error message`); it does not quit |
//!
//! A capture requires **fresh frames**: the window is redrawn several times and must have
//! presented at least two, otherwise the capture fails ([`NO_FRAME`]) instead of rereading a
//! stale buffer (minimized window, for example).

use std::path::Path;
use std::time::Duration;

use gpui::{App, AsyncApp, WindowHandle};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const DEFAULT_DELAY_MS: u64 = 2_000;
/// As many redraws as the chain has buffers, plus one.
const REDRAWS: usize = 4;
const REDRAW_PAUSE: Duration = Duration::from_millis(250);
/// Frames that a capture requires of the window during its redraws.
const MIN_FRESH_FRAMES: u64 = 2;

/// Failure message of a window that no longer presents a frame.
pub const NO_FRAME: &str = "the window presented no fresh frame (minimized or hidden?)";

/// Starts the capture requested by the environment (see the module); without a variable, does
/// nothing.
pub fn spawn_if_requested<V: 'static + gpui::Render>(handle: WindowHandle<V>, cx: &mut App) {
    let delay = Duration::from_millis(
        std::env::var("LOOF_SETTINGS_GPUI_CAPTURE_DELAY_MS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_DELAY_MS),
    );
    if let Some(watch) = std::env::var_os("LOOF_GPUI_CAPTURE_WATCH") {
        let watch = std::path::PathBuf::from(watch);
        cx.spawn(async move |cx| watch_requests(handle, cx, &watch, delay).await)
            .detach();
        return;
    }
    let Some(path) = std::env::var("LOOF_SETTINGS_GPUI_CAPTURE")
        .or_else(|_| std::env::var("LOOF_GPUI_CAPTURE"))
        .ok()
    else {
        return;
    };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        if let Some(position) = hover_requested() {
            hover_at(handle, cx, position).await;
        }
        let outcome = capture_to(handle, cx, Path::new(&path)).await;
        match &outcome {
            Ok(()) => eprintln!("[capture] wrote {path}"),
            Err(error) => eprintln!("[capture] FAILED: {error}"),
        }
        let _ = cx.update(|cx| cx.quit());
        std::process::exit(i32::from(outcome.is_err()));
    })
    .detach();
}

/// The pointer position (logical pixels, from the top left of the window's client area) that the
/// capture simulates, from `LOOF_SETTINGS_GPUI_CAPTURE_HOVER=<x>,<y>`.
fn hover_requested() -> Option<(f32, f32)> {
    let value = std::env::var("LOOF_SETTINGS_GPUI_CAPTURE_HOVER").ok()?;
    let (x, y) = value.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Posts the window **its own** `WM_MOUSEMOVE` at `position` (a message queued to this process's
/// window, handled by GPUI like a real pointer move): GPUI then paints the hover styles under that
/// point. The system pointer does not move, no other window is touched, nothing is copied from the
/// screen. Lets a capture show a hover state.
async fn hover_at<V: 'static + gpui::Render>(
    handle: WindowHandle<V>,
    cx: &mut AsyncApp,
    position: (f32, f32),
) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEMOVE};

    let Some(hwnd) = hwnd_of(handle, cx) else {
        return;
    };
    let scale = handle
        .update(cx, |_, window, _| window.scale_factor())
        .unwrap_or(1.);
    // Client coordinates in physical pixels, packed as the system does (low word x, high word y).
    let (x, y) = (
        (position.0 * scale).round() as i32,
        (position.1 * scale).round() as i32,
    );
    let packed = ((y as u32 & 0xffff) << 16) | (x as u32 & 0xffff);
    // SAFETY: `hwnd` is the live window of this process; the message only carries a position.
    let posted = unsafe {
        PostMessageW(
            Some(HWND(hwnd as *mut _)),
            WM_MOUSEMOVE,
            WPARAM(0),
            LPARAM(packed as isize),
        )
    };
    if let Err(error) = posted {
        eprintln!("[capture] hover not posted: {error}");
    }
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
}

/// On-demand mode: one capture per `request.txt`, answer in `response.txt`.
async fn watch_requests<V: 'static + gpui::Render>(
    handle: WindowHandle<V>,
    cx: &mut AsyncApp,
    watch: &Path,
    delay: Duration,
) {
    let _ = std::fs::create_dir_all(watch);
    let (request, response) = (watch.join("request.txt"), watch.join("response.txt"));
    cx.background_executor().timer(delay).await;
    loop {
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        let Ok(text) = std::fs::read_to_string(&request) else {
            continue;
        };
        let target = text.lines().next().unwrap_or("").trim().to_owned();
        if target.is_empty() {
            continue;
        }
        let _ = std::fs::remove_file(&request);
        let line = match capture_to(handle, cx, Path::new(&target)).await {
            Ok(()) => format!("ok {target}"),
            Err(error) => format!("error {error}"),
        };
        eprintln!("[capture] {line}");
        let _ = std::fs::write(&response, line);
    }
}

fn hwnd_of<V: 'static + gpui::Render>(handle: WindowHandle<V>, cx: &mut AsyncApp) -> Option<isize> {
    handle
        .update(cx, |_, window, _| match window.window_handle() {
            Ok(handle) => match handle.as_raw() {
                RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
                _ => None,
            },
            Err(_) => None,
        })
        .ok()
        .flatten()
}

/// Redraws the window a few times (the chain's buffers then all carry the same image),
/// checks that it presented fresh frames, rereads its swap chain and writes the PNG. Also serves
/// the tests that photograph several states of the same process.
pub async fn capture_to<V: 'static + gpui::Render>(
    handle: WindowHandle<V>,
    cx: &mut AsyncApp,
    path: &Path,
) -> Result<(), String> {
    let hwnd = hwnd_of(handle, cx).ok_or("the window handle is not available")?;
    let before = crate::presentation::frames_presented(hwnd);
    for _ in 0..REDRAWS {
        let _ = handle.update(cx, |_, window, _| window.refresh());
        cx.background_executor().timer(REDRAW_PAUSE).await;
    }
    if crate::presentation::frames_presented(hwnd) < before + MIN_FRESH_FRAMES {
        return Err(NO_FRAME.to_owned());
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    crate::presentation::capture_png(hwnd)
        .and_then(|png| std::fs::write(path, png).map_err(|error| error.to_string()))
}
