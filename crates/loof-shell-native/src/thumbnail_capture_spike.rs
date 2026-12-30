//! Spike: can the DWM thumbnails registered on a host window be read back as a texture?
//!
//! The window previews show DWM thumbnails, which DWM draws itself over the popup: they are not in
//! the image the glass bends. The way studied here keeps DWM as the source (live, cropped, and the
//! last picture of a minimized window) but registers the thumbnails on a host window nobody sees,
//! and captures that window with Windows.Graphics.Capture: one small texture holding every
//! thumbnail of the popup, which the renderer then draws as content.
//!
//! The one unknown is whether a capture of the host holds the thumbnails DWM composes on it, and
//! for which host: parked beyond every screen, cloaked, or only when it is really on a screen. The
//! test answers per host, and tells how long the first picture takes.
//!
//! Nothing of the desktop is touched: the sources are windows already open, only registered as
//! thumbnail sources (read only); the hosts are tool windows that take no focus.

use std::time::{Duration, Instant};

use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_CLOAK, DWMWA_CLOAKED,
    DwmGetWindowAttribute, DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, MSG,
    PM_REMOVE, PeekMessageW, SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, Interface, w};

/// The host, and where its two thumbnails go in it (the live one, the minimized one), pixels.
const HOST: (i32, i32) = (440, 160);
const LIVE: RECT = RECT {
    left: 20,
    top: 20,
    right: 200,
    bottom: 140,
};
const MINIMIZED: RECT = RECT {
    left: 240,
    top: 20,
    right: 420,
    bottom: 140,
};

/// How long a host is watched, unless `LOOF_THUMBNAIL_SPIKE_WATCH_MS` says: longer leaves the time
/// to look at the screen (the border Windows 10 draws around what is captured).
const WATCH: Duration = Duration::from_millis(1_500);

fn watched() -> Duration {
    std::env::var("LOOF_THUMBNAIL_SPIKE_WATCH_MS")
        .ok()
        .and_then(|text| text.parse().ok())
        .map_or(WATCH, Duration::from_millis)
}

#[derive(Clone, Copy, Debug)]
enum Host {
    /// Shown, beyond every screen.
    Parked,
    /// On the first screen, cloaked: DWM does not show it.
    Cloaked,
    /// Cloaked too, but a plain popup: a tool window that takes no focus is said to give an empty
    /// capture item on Windows 10.
    CloakedPlain,
    /// Shown on the first screen: only when `LOOF_THUMBNAIL_SPIKE_ON_SCREEN` is set.
    OnScreen,
}

/// The windows already open that can be thumbnail sources: (a shown one, a minimized one).
fn sources() -> (Option<HWND>, Option<HWND>) {
    struct Found {
        live: Option<HWND>,
        minimized: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the `Found` of the caller, alive for the enumeration; the rest are
        // state reads of the enumerated window.
        unsafe {
            let found = &mut *(found.0 as *mut Found);
            let mut process = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut process));
            let tool = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize != 0;
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            if process == GetCurrentProcessId()
                || tool
                || cloaked != 0
                || !IsWindowVisible(hwnd).as_bool()
                || GetWindowTextLengthW(hwnd) == 0
            {
                return true.into();
            }
            if IsIconic(hwnd).as_bool() {
                found.minimized.get_or_insert(hwnd);
                return true.into();
            }
            let mut rect = RECT::default();
            let large = GetWindowRect(hwnd, &mut rect).is_ok()
                && rect.right - rect.left >= 300
                && rect.bottom - rect.top >= 200;
            if large {
                found.live.get_or_insert(hwnd);
            }
            true.into()
        }
    }
    let mut found = Found {
        live: None,
        minimized: None,
    };
    // SAFETY: the callback only reads, into `found`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    (found.live, found.minimized)
}

fn thumbnail(host: HWND, source: HWND, at: RECT) -> windows::core::Result<isize> {
    // SAFETY: a window of this thread and a window only registered as a source.
    unsafe {
        let thumb = DwmRegisterThumbnail(host, source)?;
        DwmUpdateThumbnailProperties(
            thumb,
            &DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY
                    | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: at,
                rcSource: RECT::default(),
                opacity: 255,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
            },
        )?;
        Ok(thumb)
    }
}

/// What a capture of a host showed.
#[derive(Debug, Default)]
struct Seen {
    frames: u32,
    first_ms: Option<u128>,
    size: (u32, u32),
    /// The share of each thumbnail's box that is not the host's own background.
    live: f32,
    minimized: Option<f32>,
    /// The same share outside the boxes: what the measure is worth.
    outside: f32,
    /// The alpha of the host's background and of the middle of the live thumbnail.
    alpha: (u8, u8),
}

/// The share of the pixels of `area` (frame pixels) that differ from `reference`.
fn share(pixels: &[u8], pitch: usize, area: RECT, reference: [u8; 3]) -> f32 {
    let (mut differing, mut all) = (0u32, 0u32);
    for y in area.top.max(0)..area.bottom {
        for x in area.left.max(0)..area.right {
            let at = y as usize * pitch + x as usize * 4;
            let Some(pixel) = pixels.get(at..at + 3) else {
                continue;
            };
            all += 1;
            if pixel
                .iter()
                .zip(reference)
                .any(|(value, wanted)| value.abs_diff(wanted) > 8)
            {
                differing += 1;
            }
        }
    }
    if all == 0 {
        0.
    } else {
        differing as f32 / all as f32
    }
}

fn pump() {
    let mut message = MSG::default();
    // SAFETY: the message loop of this thread's own windows.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn watch(
    kind: Host,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    winrt: &IDirect3DDevice,
    live: HWND,
    minimized: Option<HWND>,
) -> windows::core::Result<Seen> {
    let origin = match kind {
        Host::Parked => (-32_000, -32_000),
        Host::Cloaked | Host::CloakedPlain | Host::OnScreen => (40, 40),
    };
    let style = match kind {
        Host::CloakedPlain => Default::default(),
        _ => WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
    };
    // SAFETY: a window of this thread, shown without focus, destroyed below.
    let host = unsafe {
        CreateWindowExW(
            style,
            w!("STATIC"),
            w!("gloof thumbnail spike host"),
            WS_POPUP,
            origin.0,
            origin.1,
            HOST.0,
            HOST.1,
            None,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )?
    };
    let outcome = (|| -> windows::core::Result<Seen> {
        // SAFETY: attributes and thumbnails of this thread's own window.
        unsafe {
            if matches!(kind, Host::Cloaked | Host::CloakedPlain) {
                let cloak = BOOL::from(true);
                DwmSetWindowAttribute(
                    host,
                    DWMWA_CLOAK,
                    (&raw const cloak).cast(),
                    std::mem::size_of::<BOOL>() as u32,
                )?;
            }
            let _ = ShowWindow(host, SW_SHOWNOACTIVATE);
        }
        let thumbs = [
            Some(thumbnail(host, live, LIVE)?),
            minimized.and_then(|source| thumbnail(host, source, MINIMIZED).ok()),
        ];
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: the item of this thread's own window.
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(host)? };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            item.Size()?,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        // Neither exists on the oldest Windows 10 this runs on: left as they are there.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let borderless = session.SetIsBorderRequired(false).is_ok();
        let started = Instant::now();
        session.StartCapture()?;
        let mut seen = Seen::default();
        let mut last: Option<ID3D11Texture2D> = None;
        let watched = watched();
        while started.elapsed() < watched {
            pump();
            while let Ok(frame) = pool.TryGetNextFrame() {
                seen.frames += 1;
                seen.first_ms
                    .get_or_insert_with(|| started.elapsed().as_millis());
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                // SAFETY: the texture of a frame this pool just delivered.
                last = Some(unsafe { access.GetInterface()? });
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        eprintln!("[thumbnail spike] {kind:?}: borderless {borderless}");
        if let Some(texture) = last {
            let mut description = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: Direct3D 11 calls on the device made for this test, on this thread.
            unsafe {
                texture.GetDesc(&mut description);
                let mut staging = None;
                device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                        ..description
                    },
                    None,
                    Some(&mut staging),
                )?;
                let staging: ID3D11Texture2D = staging.expect("a staging texture");
                context.CopyResource(&staging, &texture);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                let pitch = mapped.RowPitch as usize;
                let pixels = std::slice::from_raw_parts(
                    mapped.pData.cast::<u8>(),
                    pitch * description.Height as usize,
                );
                // The process may be scaled by the system: the boxes follow the frame.
                let ratio = description.Width as f32 / HOST.0 as f32;
                let scaled = |rect: RECT| RECT {
                    left: (rect.left as f32 * ratio) as i32 + 2,
                    top: (rect.top as f32 * ratio) as i32 + 2,
                    right: ((rect.right as f32 * ratio) as i32 - 2).min(description.Width as i32),
                    bottom: ((rect.bottom as f32 * ratio) as i32 - 2)
                        .min(description.Height as i32),
                };
                // The host's own background, read between its edge and the first box.
                let corner = (4. * ratio) as usize;
                let at = corner * pitch + corner * 4;
                let reference = [pixels[at], pixels[at + 1], pixels[at + 2]];
                seen.size = (description.Width, description.Height);
                // The alpha the capture gives: of the host's background, and inside a thumbnail.
                let inside = scaled(LIVE);
                let centre = ((inside.top + inside.bottom) / 2) as usize * pitch
                    + ((inside.left + inside.right) / 2) as usize * 4;
                seen.alpha = (pixels[at + 3], pixels[centre + 3]);
                seen.live = share(pixels, pitch, scaled(LIVE), reference);
                seen.minimized =
                    thumbs[1].map(|_| share(pixels, pitch, scaled(MINIMIZED), reference));
                seen.outside = share(
                    pixels,
                    pitch,
                    scaled(RECT {
                        left: 0,
                        top: 0,
                        right: HOST.0,
                        bottom: LIVE.top,
                    }),
                    reference,
                );
                if let Some(folder) = std::env::var_os("LOOF_THUMBNAIL_SPIKE_OUT") {
                    let path = std::path::Path::new(&folder).join(format!("{kind:?}.png"));
                    let mut rgba = Vec::with_capacity(
                        description.Width as usize * description.Height as usize * 4,
                    );
                    for row in 0..description.Height as usize {
                        for pixel in
                            pixels[row * pitch..][..description.Width as usize * 4].chunks_exact(4)
                        {
                            rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
                        }
                    }
                    if let Ok(file) = std::fs::File::create(&path) {
                        let mut encoder =
                            png::Encoder::new(file, description.Width, description.Height);
                        encoder.set_color(png::ColorType::Rgba);
                        encoder.set_depth(png::BitDepth::Eight);
                        if let Ok(mut writer) = encoder.write_header() {
                            let _ = writer.write_image_data(&rgba);
                        }
                    }
                }
                context.Unmap(&staging, 0);
            }
        }
        session.Close()?;
        pool.Close()?;
        for thumb in thumbs.into_iter().flatten() {
            // SAFETY: a thumbnail registered above.
            let _ = unsafe { DwmUnregisterThumbnail(thumb) };
        }
        Ok(seen)
    })();
    // SAFETY: the window made above.
    unsafe {
        let _ = DestroyWindow(host);
    }
    outcome
}

/// Captures a host window carrying DWM thumbnails, per kind of host, and tells whether the
/// thumbnails are in the picture. Needs a window open on the desktop to take as a source; a
/// minimized one is measured too when there is one. `LOOF_THUMBNAIL_SPIKE_OUT` (a folder) keeps
/// the pictures; `LOOF_THUMBNAIL_SPIKE_ON_SCREEN` adds a host really shown, for a second and a
/// half, at the top left of the first screen.
#[test]
#[ignore = "spike: opens tool windows (parked, cloaked) and captures them; ask the owner first"]
fn a_capture_of_a_host_window_holds_the_dwm_thumbnails_registered_on_it() {
    // SAFETY: the Windows Runtime on this test thread; already initialized is fine.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let (Some(live), minimized) = sources() else {
        eprintln!("[thumbnail spike] no window open to take as a source: nothing checked");
        return;
    };
    let (mut device, mut context) = (None, None);
    // SAFETY: a device of this test's own.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .expect("a Direct3D 11 device");
    }
    let (device, context) = (device.expect("a device"), context.expect("a context"));
    let dxgi: IDXGIDevice = device.cast().expect("a DXGI device");
    // SAFETY: the WinRT face of the device above.
    let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .and_then(|device| device.cast())
        .expect("a WinRT device");
    let mut hosts = vec![Host::Parked, Host::Cloaked, Host::CloakedPlain];
    if std::env::var_os("LOOF_THUMBNAIL_SPIKE_ON_SCREEN").is_some() {
        hosts.push(Host::OnScreen);
    }
    let mut held = false;
    for kind in hosts {
        match watch(kind, &device, &context, &winrt, live, minimized) {
            Ok(seen) => {
                eprintln!("[thumbnail spike] {kind:?}: {seen:?}");
                // A thumbnail in the picture fills most of its box with something else than the
                // host's background, which the strip above the boxes still shows.
                held |= seen.live > 0.5 && seen.outside < 0.1;
            }
            Err(error) => eprintln!("[thumbnail spike] {kind:?}: failed ({error})"),
        }
    }
    assert!(
        held,
        "no host showed its thumbnails in its capture: see the lines above"
    );
}
