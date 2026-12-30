//! Non-regression of the in-process capture: the capture comes out of the application's
//! render, not out of the screen. A screen copy would photograph whatever covers the window; this
//! one does not.
//!
//! The test launches the `gallery` example (real GPUI window, real swap chain), then, through the
//! `LOOF_GPUI_CAPTURE_WATCH` mode of [`loof_gpui_kit::capture`] (rereading the swap chain):
//!
//! 1. captures the free window (reference);
//! 2. lays over it a window *of ours*, topmost, of a known solid color (magenta), checks by a
//!    hit test (`WindowFromPoint`, no pixel read) that it does cover the window, then
//!    captures: the image must contain no magenta pixel and must be the reference's;
//! 3. moves the window off-screen, then minimizes it: the capture succeeds with the same render, or
//!    fails cleanly (message, no wrong image). A screen copy can do neither.
//!
//! The test opens windows on the desktop for a few seconds (the gallery, the overlay): it is
//! `#[ignore]`, run with `--ignored`. It never reads the screen: the only pixel
//! reader is the PNG decoder of what the application wrote.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, CreateSolidBrush};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetClientRect, GetMessageW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, SW_MINIMIZE, SW_RESTORE, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    WindowFromPoint,
};
use windows::core::{PCWSTR, w};

/// Pure magenta: absent from the gallery (dark tokens and purple accent), hence unambiguous.
const COVER_RGB: [u8; 3] = [255, 0, 255];
const GALLERY_TITLE: &str = "gloof kit gallery";

fn gallery_exe() -> PathBuf {
    // target/<profile>/deps/capture_leak-xxxx.exe -> target/<profile>/examples/gallery.exe
    let exe = std::env::current_exe().expect("test executable path");
    let profile = exe
        .parent()
        .and_then(Path::parent)
        .expect("target profile dir");
    profile.join("examples").join("gallery.exe")
}

/// The running gallery, killed at the end of the test whatever happens.
struct Gallery {
    child: Child,
    watch: PathBuf,
    hwnd: HWND,
}

impl Drop for Gallery {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.watch);
    }
}

struct Search {
    pid: u32,
    found: Option<HWND>,
}

unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    // SAFETY: `lparam` is the `&mut Search` passed by `find_window`, alive during the enumeration.
    let search = unsafe { &mut *(lparam.0 as *mut Search) };
    let mut owner = 0u32;
    // SAFETY: read-only Win32 calls on an HWND supplied by the enumeration.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut owner));
        let mut title = [0u16; 128];
        let len = GetWindowTextW(hwnd, &mut title) as usize;
        if owner == search.pid
            && IsWindowVisible(hwnd).as_bool()
            && String::from_utf16_lossy(&title[..len]) == GALLERY_TITLE
        {
            search.found = Some(hwnd);
            return false.into();
        }
    }
    true.into()
}

fn find_window(pid: u32, timeout: Duration) -> Option<HWND> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let mut search = Search { pid, found: None };
        // SAFETY: the pointer to `search` does not outlive the synchronous call.
        let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut search as *mut _ as isize)) };
        if search.found.is_some() {
            return search.found;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

fn start_gallery(tag: &str) -> Gallery {
    let exe = gallery_exe();
    if !exe.exists() {
        // `cargo test --test capture_leak` does not build the examples: we build the gallery.
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let status = Command::new(cargo)
            .args(["build", "-p", "loof-gpui-kit", "--example", "gallery"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .expect("run cargo build");
        assert!(
            status.success() && exe.exists(),
            "{} cannot be built",
            exe.display()
        );
    }
    let watch =
        std::env::temp_dir().join(format!("loof-capture-leak-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&watch);
    let child = Command::new(&exe)
        .args(["--page", "buttons"])
        .env("LOOF_GPUI_CAPTURE_WATCH", &watch)
        .env("LOOF_SETTINGS_GPUI_CAPTURE_DELAY_MS", "0")
        .spawn()
        .expect("spawn the gallery");
    let pid = child.id();
    let mut gallery = Gallery {
        child,
        watch,
        hwnd: HWND::default(),
    };
    gallery.hwnd = find_window(pid, Duration::from_secs(30)).expect("the gallery window opens");
    // Lets the first frame be drawn before the first request.
    std::thread::sleep(Duration::from_millis(1_500));
    gallery
}

impl Gallery {
    /// Requests a capture and waits for the driver's answer: `Ok(PNG path)` or `Err(message)`.
    fn capture(&self, name: &str) -> Result<PathBuf, String> {
        let png = self.watch.join(name);
        let (request, response) = (
            self.watch.join("request.txt"),
            self.watch.join("response.txt"),
        );
        let _ = std::fs::remove_file(&response);
        let staging = self.watch.join("request.tmp");
        std::fs::write(&staging, png.to_string_lossy().as_bytes()).expect("write the request");
        std::fs::rename(&staging, &request).expect("publish the request");
        let deadline = Instant::now() + Duration::from_secs(45);
        while Instant::now() < deadline {
            if let Ok(text) = std::fs::read_to_string(&response) {
                return match text.strip_prefix("ok ") {
                    Some(_) => Ok(png),
                    None => Err(text),
                };
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("no response from the capture driver".to_owned())
    }

    fn client_size(&self) -> (u32, u32) {
        let mut rect = RECT::default();
        // SAFETY: reading the geometry of a live window.
        unsafe { GetClientRect(self.hwnd, &mut rect).expect("GetClientRect") };
        (
            (rect.right - rect.left) as u32,
            (rect.bottom - rect.top) as u32,
        )
    }

    fn rect(&self) -> RECT {
        let mut rect = RECT::default();
        // SAFETY: reading the geometry of a live window.
        unsafe { GetWindowRect(self.hwnd, &mut rect).expect("GetWindowRect") };
        rect
    }
}

/// Decoded image of a PNG written by the application (RGB).
struct Decoded {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

fn decode(path: &Path) -> Decoded {
    let file = std::fs::File::open(path).expect("open the capture");
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .expect("PNG header");
    let mut rgb = vec![0; reader.output_buffer_size().expect("PNG size")];
    let info = reader.next_frame(&mut rgb).expect("PNG frame");
    assert_eq!(info.color_type, png::ColorType::Rgb);
    rgb.truncate(info.buffer_size());
    Decoded {
        width: info.width,
        height: info.height,
        rgb,
    }
}

impl Decoded {
    fn count_rgb(&self, rgb: [u8; 3]) -> usize {
        self.rgb.chunks_exact(3).filter(|px| **px == rgb).count()
    }

    fn distinct(&self) -> usize {
        let mut seen = std::collections::HashSet::new();
        for px in self.rgb.chunks_exact(3) {
            seen.insert([px[0], px[1], px[2]]);
        }
        seen.len()
    }

    /// Proportion of pixels different from `other` (same dimensions).
    fn difference(&self, other: &Self) -> f64 {
        assert_eq!((self.width, self.height), (other.width, other.height));
        let different = self
            .rgb
            .chunks_exact(3)
            .zip(other.rgb.chunks_exact(3))
            .filter(|(a, b)| a != b)
            .count();
        different as f64 / (self.width * self.height) as f64
    }
}

unsafe extern "system" fn cover_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        // SAFETY: end of the overlay window's message thread.
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // SAFETY: default handling of the messages of our own window.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Solid-color window, topmost, set on a screen rectangle; closed on destruction.
struct Cover {
    hwnd: HWND,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Cover {
    fn over(area: RECT) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel::<isize>();
        let thread = std::thread::spawn(move || {
            // SAFETY: class and window created and pumped on this same thread.
            unsafe {
                let instance = GetModuleHandleW(None).expect("module handle");
                let class = w!("LoofCaptureLeakCover");
                let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(
                    u32::from(COVER_RGB[0])
                        | u32::from(COVER_RGB[1]) << 8
                        | u32::from(COVER_RGB[2]) << 16,
                ));
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(cover_proc),
                    hInstance: instance.into(),
                    lpszClassName: class,
                    hbrBackground: brush,
                    ..Default::default()
                });
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class,
                    PCWSTR::null(),
                    WS_POPUP | WS_VISIBLE,
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                )
                .expect("create the cover window");
                sender.send(hwnd.0 as isize).expect("send the cover handle");
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        });
        let hwnd = HWND(receiver.recv().expect("cover handle") as *mut _);
        Self {
            hwnd,
            thread: Some(thread),
        }
    }
}

impl Drop for Cover {
    fn drop(&mut self) {
        // SAFETY: close request for our own window.
        let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// True if the window that receives a click at the screen point `(x, y)` is `hwnd`: a
/// hit test, which reads no pixel.
fn topmost_at(x: i32, y: i32, hwnd: HWND) -> bool {
    // SAFETY: query of the window manager, without side effects.
    unsafe { WindowFromPoint(POINT { x, y }) == hwnd }
}

#[test]
#[ignore = "opens windows on the desktop: run with --ignored"]
fn capture_comes_from_the_renderer_not_from_the_screen() {
    // Physical coordinates, like the gallery (DPI manifest): the overlay targets the right pixels.
    // SAFETY: test process setting, before any window; a failure (already set) has no effect.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let gallery = start_gallery("main");
    let (width, height) = gallery.client_size();

    // 1. Reference: free window.
    let reference = decode(&gallery.capture("reference.png").expect("reference capture"));
    assert_eq!((reference.width, reference.height), (width, height));
    assert!(
        reference.distinct() > 50,
        "the capture is a flat fill ({} colors): not a rendering",
        reference.distinct()
    );
    assert_eq!(
        reference.count_rgb(COVER_RGB),
        0,
        "the cover color must be absent from the gallery"
    );

    // 2. A magenta window covers the whole gallery window, frame included.
    {
        let area = gallery.rect();
        let cover = Cover::over(area);
        std::thread::sleep(Duration::from_millis(500));
        // Proof that the overlay is real: at several points of the client area, it is the
        // magenta window that receives the mouse, not the gallery.
        let mut origin = POINT::default();
        // SAFETY: coordinate conversion of a live window.
        unsafe {
            ClientToScreen(gallery.hwnd, &mut origin)
                .ok()
                .expect("ClientToScreen")
        };
        for (dx, dy) in [
            (10, 10),
            (width as i32 / 2, height as i32 / 2),
            (width as i32 - 10, height as i32 - 10),
        ] {
            assert!(
                topmost_at(origin.x + dx, origin.y + dy, cover.hwnd),
                "the cover window does not hide the gallery at ({dx}, {dy})"
            );
        }
        let covered = decode(
            &gallery
                .capture("covered.png")
                .expect("capture under the cover"),
        );
        assert_eq!((covered.width, covered.height), (width, height));
        assert_eq!(
            covered.count_rgb(COVER_RGB),
            0,
            "the capture contains pixels of the window that covers the application: it leaked from the screen"
        );
        assert!(
            covered.distinct() > 50,
            "the covered capture is not the application rendering"
        );
        let difference = covered.difference(&reference);
        assert!(
            difference < 0.01,
            "the covered capture differs from the reference on {:.2}% of the pixels",
            difference * 100.
        );
    }

    // 3a. Off-screen: still rendered by the GPU, hence capturable.
    // SAFETY: move of the gallery window, specific to the test.
    unsafe {
        SetWindowPos(
            gallery.hwnd,
            None,
            -30_000,
            -30_000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .expect("move off screen");
    }
    std::thread::sleep(Duration::from_millis(500));
    let offscreen = gallery.capture("offscreen.png");
    match &offscreen {
        Ok(path) => {
            let image = decode(path);
            assert!(
                image.distinct() > 50,
                "off-screen capture is not a rendering"
            );
            assert_eq!(image.count_rgb(COVER_RGB), 0);
        }
        Err(message) => assert!(
            message.starts_with("error "),
            "unexpected response: {message}"
        ),
    }

    // 3b. Minimized: the image is rendered, or the request fails cleanly (never a false image).
    // SAFETY: minimizing the gallery window, specific to the test.
    unsafe {
        let _ = ShowWindow(gallery.hwnd, SW_MINIMIZE);
    }
    std::thread::sleep(Duration::from_millis(800));
    // SAFETY: reading the window's state.
    assert!(
        unsafe { IsIconic(gallery.hwnd).as_bool() },
        "the gallery is not minimized"
    );
    let minimized = gallery.capture("minimized.png");
    match &minimized {
        Ok(path) => {
            let image = decode(path);
            assert!(
                image.distinct() > 50,
                "minimized capture is not a rendering"
            );
            assert_eq!(image.count_rgb(COVER_RGB), 0);
        }
        Err(message) => assert!(
            message.starts_with("error ") && message.contains(loof_gpui_kit::capture::NO_FRAME),
            "unexpected response: {message}"
        ),
    }
    eprintln!("off-screen capture: {offscreen:?}");
    eprintln!("minimized capture: {minimized:?}");

    // The restored window can be captured again (the failed request jammed nothing).
    // SAFETY: restoration of the gallery window, specific to the test.
    unsafe {
        let _ = ShowWindow(gallery.hwnd, SW_RESTORE);
    }
    std::thread::sleep(Duration::from_millis(800));
    let restored = decode(
        &gallery
            .capture("restored.png")
            .expect("capture after restore"),
    );
    assert!(restored.distinct() > 50);
}
