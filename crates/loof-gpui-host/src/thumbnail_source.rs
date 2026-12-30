//! The thumbnails of the window previews, as one texture of the renderer's device.
//!
//! DWM stays the source of the pictures: it has them live, it crops them, and it keeps the last
//! picture of a minimized window, which no capture has. But a thumbnail registered on the popup is
//! drawn by DWM over the window, outside what GPUI draws: the glass that bends and recomposes the
//! popup's content never sees it. So the thumbnails are registered on a host window of this
//! module, cloaked (DWM composes it, nobody sees it), each in its cell of an atlas, and the host is
//! captured by Windows.Graphics.Capture into textures of the renderer's own device. The previews
//! paint the cells as content (`host_texture`).
//!
//! One session, the size of the thumbnails shown, alive only while previews show them. A capture
//! delivers a picture only when the host changed: a still window costs nothing.
//!
//! UI thread, except the arrival of a picture, which only raises a flag.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Bounds, DevicePixels, point, size};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_CLOAK, DwmRegisterThumbnail,
    DwmSetWindowAttribute, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, Interface, w};

/// The room between two cells, pixels: no thumbnail is sampled into its neighbour.
const GUTTER: i32 = 2;
/// The widest the atlas goes before it starts a new row of cells, pixels.
const ATLAS_WIDTH: i32 = 4_096;

/// How long the first picture of a layout may take, 100 ns: past it the capture gives nothing
/// here (a host the capture refuses delivers no picture, without an error).
const PATIENCE: i64 = 2_500_000;
/// How many showings in a row may stay without a picture before the capture is given up for
/// the life of the process: one late picture is not a capture that does not work.
const STRIKES: u32 = 2;
/// Forces DWM's own thumbnails (`dwm`): to compare the two ways on one build.
const WAY_ENV: &str = "LOOF_PREVIEW_THUMBNAILS";

/// A picture arrived since the previews last asked (set by the capture's own thread).
static FRESH: AtomicBool = AtomicBool::new(false);

/// A thumbnail asked for: the window, the part of it that is its visible frame (`None`: all of
/// it), and the size it is shown at, physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wanted {
    pub source: isize,
    pub crop: Option<RECT>,
    pub size: (i32, i32),
}

/// What the source did since it started, for the tests and the log.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Capture sessions started (one per size of atlas).
    pub sessions: u64,
    /// Pictures delivered, and those shown (the others were of an earlier layout).
    pub delivered: u64,
    pub shown: u64,
    /// The atlas, pixels.
    pub extent: (i32, i32),
    /// From the last layout to the first picture of it, microseconds.
    pub first_micros: Option<u64>,
}

struct Cell {
    wanted: Wanted,
    /// Its place in the atlas.
    at: (i32, i32),
    /// The DWM thumbnail registered on the host.
    thumb: isize,
}

/// The capture of the host: its pool, and the picture shown.
struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    arrived: i64,
    /// The picture the slot shows: kept for as long as its texture is drawn.
    shown: Option<Direct3D11CaptureFrame>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        crate::host_texture::set(crate::host_texture::THUMBNAILS, None);
        let _ = self.pool.RemoveFrameArrived(self.arrived);
        if let Some(frame) = self.shown.take() {
            let _ = frame.Close();
        }
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

struct Source {
    host: HWND,
    /// The renderer's device, and its face for the capture.
    device: ID3D11Device,
    winrt: IDirect3DDevice,
    cells: Vec<Cell>,
    extent: (i32, i32),
    capture: Option<Capture>,
    /// When the layout last changed (100 ns of the performance counter): a picture composed
    /// before it shows the earlier layout.
    changed: i64,
    /// The picture shown is of the current layout.
    current: bool,
    stats: Stats,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.capture.take();
        for cell in self.cells.drain(..) {
            unregister(cell.thumb);
        }
        // SAFETY: the window this source made, on its thread.
        unsafe {
            let _ = DestroyWindow(self.host);
        }
    }
}

thread_local! {
    static SOURCE: RefCell<Option<Source>> = const { RefCell::new(None) };
    /// The class of the host is registered.
    static CLASS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The capture failed on this computer: the previews keep DWM's own thumbnails.
    static UNAVAILABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Showings in a row that got no picture in time.
    static STALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The showing the cells belong to: previews replaced by others do not release theirs.
    static SHOWING: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn unregister(thumb: isize) {
    // SAFETY: a thumbnail this module registered.
    let _ = unsafe { DwmUnregisterThumbnail(thumb) };
}

/// Now, in the unit of a picture's `SystemRelativeTime`.
fn now() -> i64 {
    let (mut count, mut frequency) = (0, 0);
    // SAFETY: two reads into locals.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut frequency);
    }
    (count as i128 * 10_000_000 / frequency.max(1) as i128) as i64
}

/// Lays `sizes` out in rows no wider than `width`: where each goes, and the extent of the whole.
fn pack(sizes: &[(i32, i32)], width: i32) -> (Vec<(i32, i32)>, (i32, i32)) {
    let (mut x, mut y, mut row, mut extent) = (0, 0, 0, (0, 0));
    let mut places = Vec::with_capacity(sizes.len());
    for &(w, h) in sizes {
        if x > 0 && x + w > width {
            y += row + GUTTER;
            (x, row) = (0, 0);
        }
        places.push((x, y));
        extent = (extent.0.max(x + w), extent.1.max(y + h));
        x += w + GUTTER;
        row = row.max(h);
    }
    (places, extent)
}

unsafe extern "system" fn host_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the default procedure, for a window of this module.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// The host window: a black popup DWM composes without showing it, which takes no focus and is in
/// no list of windows.
fn host() -> windows::core::Result<HWND> {
    let class = w!("gloof-thumbnail-source");
    // SAFETY: a window class and a window of this thread; the window is cloaked before it shows.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        if !CLASS.get() {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(host_procedure),
                hInstance: instance.into(),
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                lpszClassName: class,
                ..Default::default()
            });
            CLASS.set(true);
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("gloof thumbnails"),
            WS_POPUP,
            0,
            0,
            16,
            16,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let cloak = BOOL::from(true);
        if let Err(error) = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            (&raw const cloak).cast(),
            std::mem::size_of::<BOOL>() as u32,
        ) {
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
        Ok(hwnd)
    }
}

impl Source {
    fn new(device: ID3D11Device) -> windows::core::Result<Self> {
        let dxgi: IDXGIDevice = device.cast()?;
        // SAFETY: the WinRT face of the renderer's device.
        let winrt: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?.cast()?;
        Ok(Self {
            host: host()?,
            device,
            winrt,
            cells: Vec::new(),
            extent: (0, 0),
            capture: None,
            changed: 0,
            current: false,
            stats: Stats::default(),
        })
    }

    /// The cells become `wanted`, in that order: thumbnails registered or let go, the atlas laid
    /// out again, and a capture of its new size when it changed.
    fn lay_out(&mut self, wanted: &[Wanted]) -> windows::core::Result<()> {
        let same = self.cells.len() == wanted.len()
            && self
                .cells
                .iter()
                .zip(wanted)
                .all(|(cell, wanted)| cell.wanted == *wanted);
        if same && self.capture.is_some() {
            return Ok(());
        }
        let mut kept: Vec<Cell> = std::mem::take(&mut self.cells);
        let sizes: Vec<(i32, i32)> = wanted.iter().map(|wanted| wanted.size).collect();
        let (places, extent) = pack(&sizes, ATLAS_WIDTH);
        for (wanted, at) in wanted.iter().zip(places) {
            let thumb = match kept
                .iter()
                .position(|cell| cell.wanted.source == wanted.source)
            {
                Some(index) => kept.swap_remove(index).thumb,
                // SAFETY: this module's own window and a window resolved by the core, only
                // registered as a source.
                None => unsafe { DwmRegisterThumbnail(self.host, HWND(wanted.source as *mut _))? },
            };
            self.cells.push(Cell {
                wanted: *wanted,
                at,
                thumb,
            });
        }
        for cell in kept {
            unregister(cell.thumb);
        }
        let resized = extent != self.extent;
        if resized {
            // A capture is of one size: the earlier one goes with its pictures.
            self.capture = None;
            self.extent = extent;
            // SAFETY: this module's own window.
            unsafe {
                SetWindowPos(
                    self.host,
                    None,
                    0,
                    0,
                    extent.0.max(1),
                    extent.1.max(1),
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )?;
                let _ = ShowWindow(self.host, SW_SHOWNOACTIVATE);
            }
        }
        for cell in &self.cells {
            let (width, height) = cell.wanted.size;
            let mut flags = DWM_TNP_RECTDESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY;
            if cell.wanted.crop.is_some() {
                flags |= DWM_TNP_RECTSOURCE;
            }
            // SAFETY: a thumbnail this module registered on its own window.
            unsafe {
                DwmUpdateThumbnailProperties(
                    cell.thumb,
                    &DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: flags,
                        rcDestination: RECT {
                            left: cell.at.0,
                            top: cell.at.1,
                            right: cell.at.0 + width,
                            bottom: cell.at.1 + height,
                        },
                        rcSource: cell.wanted.crop.unwrap_or_default(),
                        opacity: 255,
                        fVisible: true.into(),
                        fSourceClientAreaOnly: false.into(),
                    },
                )?;
            }
        }
        self.changed = now();
        self.current = false;
        self.stats.extent = extent;
        self.stats.first_micros = None;
        if self.capture.is_none() && !self.cells.is_empty() {
            self.capture = Some(self.start()?);
            self.stats.sessions += 1;
        }
        Ok(())
    }

    fn start(&self) -> windows::core::Result<Capture> {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: the item of this module's own window.
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(self.host)? };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &self.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            SizeInt32 {
                Width: self.extent.0.max(1),
                Height: self.extent.1.max(1),
            },
        )?;
        let arrived = pool.FrameArrived(&TypedEventHandler::new(|_, _| {
            FRESH.store(true, Ordering::Release);
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        // Neither exists on the oldest Windows 10 this runs on; the host is cloaked, so its
        // border and the pointer are not seen there either.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture()?;
        Ok(Capture {
            pool,
            session,
            arrived,
            shown: None,
        })
    }

    /// Takes the pictures that arrived: the last one of the current layout is shown.
    fn take(&mut self) {
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        let mut latest = None;
        while let Ok(frame) = capture.pool.TryGetNextFrame() {
            self.stats.delivered += 1;
            if let Some(earlier) = latest.replace(frame) {
                let _ = earlier.Close();
            }
        }
        let Some(frame) = latest else {
            return;
        };
        let fits = frame
            .ContentSize()
            .is_ok_and(|size| (size.Width, size.Height) == self.extent)
            && frame
                .SystemRelativeTime()
                .is_ok_and(|time| time.Duration > self.changed);
        let view = fits
            .then(|| view_of(&self.device, &frame))
            .and_then(Result::ok);
        let Some(view) = view else {
            let _ = frame.Close();
            return;
        };
        crate::host_texture::set(crate::host_texture::THUMBNAILS, Some(&view));
        if let Some(earlier) = capture.shown.replace(frame) {
            let _ = earlier.Close();
        }
        self.stats.shown += 1;
        if !self.current {
            STALLS.set(0);
            self.current = true;
            self.stats.first_micros = Some(((now() - self.changed).max(0) / 10) as u64);
        }
    }
}

/// A view of the texture of `frame`, on the renderer's device.
fn view_of(
    device: &ID3D11Device,
    frame: &Direct3D11CaptureFrame,
) -> windows::core::Result<ID3D11ShaderResourceView> {
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    let mut view = None;
    // SAFETY: the texture of a picture this pool delivered, made on `device`.
    unsafe {
        let texture: ID3D11Texture2D = access.GetInterface()?;
        device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
    }
    view.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}

/// The previews show the thumbnails `wanted`, in that order, from now on: their cells are laid
/// out and the capture runs. Gives the showing they now belong to, which [`release`] takes;
/// `None` when the capture cannot be had (no device yet, an API that is missing, a refusal): the
/// previews then keep DWM's own thumbnails.
pub fn show(wanted: &[Wanted]) -> Option<u64> {
    if UNAVAILABLE.get() || wanted.is_empty() || forced_out() {
        return None;
    }
    let device = crate::presentation::device()?;
    let shown = SOURCE.with_borrow_mut(|slot| {
        // A renderer that lost its device made another: the textures are of the earlier one.
        if slot.as_ref().is_some_and(|source| source.device != device) {
            *slot = None;
        }
        let made = match slot.take() {
            Some(source) => Ok(source),
            None => Source::new(device),
        }
        .and_then(|mut source| source.lay_out(wanted).map(|()| source));
        match made {
            Ok(source) => {
                *slot = Some(source);
                true
            }
            Err(error) => {
                eprintln!(
                    "[loof-gpui-host] previews: thumbnails not captured, DWM draws them ({error})"
                );
                UNAVAILABLE.set(true);
                false
            }
        }
    });
    shown.then(|| {
        SHOWING.set(SHOWING.get() + 1);
        SHOWING.get()
    })
}

/// The previews of `showing` no longer show thumbnails: the capture stops and the thumbnails are
/// let go, unless other previews took the cells since. The host window stays, hidden, for the
/// next ones.
pub fn release(showing: u64) {
    if SHOWING.get() != showing {
        return;
    }
    SOURCE.with_borrow_mut(|slot| {
        let Some(source) = slot.as_mut() else {
            return;
        };
        source.capture = None;
        for cell in source.cells.drain(..) {
            unregister(cell.thumb);
        }
        source.extent = (0, 0);
        source.current = false;
        // SAFETY: this module's own window.
        unsafe {
            let _ = ShowWindow(source.host, SW_HIDE);
        }
    });
    FRESH.store(false, Ordering::Release);
}

/// Is the capture turned off by `LOOF_PREVIEW_THUMBNAILS=dwm`?
fn forced_out() -> bool {
    std::env::var(WAY_ENV).is_ok_and(|way| way.eq_ignore_ascii_case("dwm"))
}

/// Did the capture run for longer than a first picture takes without giving one of the current
/// layout? The previews then give these thumbnails back to DWM ([`give_up`]).
pub fn stalled() -> bool {
    SOURCE.with_borrow_mut(|slot| {
        slot.as_mut().is_some_and(|source| {
            // A picture that arrived while the previews did not paint counts.
            source.take();
            source.capture.is_some() && !source.current && now() - source.changed > PATIENCE
        })
    })
}

/// The capture gave no picture: it stops, DWM draws the thumbnails of these previews, and after
/// several showings in a row without a picture, those of every previews to come.
pub fn give_up() {
    let stalls = STALLS.get() + 1;
    STALLS.set(stalls);
    let stats = stats();
    eprintln!(
        "[loof-gpui-host] previews: no picture of the thumbnails in time ({} delivered, atlas {}x{}), DWM draws them{}",
        stats.delivered,
        stats.extent.0,
        stats.extent.1,
        if stalls >= STRIKES {
            " from now on"
        } else {
            ""
        }
    );
    if stalls >= STRIKES {
        UNAVAILABLE.set(true);
    }
    SOURCE.with_borrow_mut(|slot| *slot = None);
}

/// The renderer lost its device: every texture of it is gone, and the next previews start over.
pub fn renderer_lost() {
    SOURCE.with_borrow_mut(|slot| *slot = None);
}

/// Where the thumbnail of the window `source` is in the texture of the thumbnails' slot, once a
/// picture of the current layout holds it; `None` until then. Takes the pictures that arrived:
/// called at each paint of a thumbnail.
pub fn cell(source: isize) -> Option<Bounds<DevicePixels>> {
    SOURCE.with_borrow_mut(|slot| {
        let state = slot.as_mut()?;
        state.take();
        if !state.current {
            return None;
        }
        let cell = state
            .cells
            .iter()
            .find(|cell| cell.wanted.source == source)?;
        Some(Bounds::new(
            point(DevicePixels(cell.at.0), DevicePixels(cell.at.1)),
            size(
                DevicePixels(cell.wanted.size.0),
                DevicePixels(cell.wanted.size.1),
            ),
        ))
    })
}

/// Are the thumbnails captured right now? Read by the tests only.
#[cfg(test)]
pub fn active() -> bool {
    SOURCE.with_borrow(|slot| slot.as_ref().is_some_and(|source| source.capture.is_some()))
}

/// Did a picture arrive since this was last asked? The previews draw again when one did.
pub fn take_fresh() -> bool {
    FRESH.swap(false, Ordering::AcqRel)
}

pub fn stats() -> Stats {
    SOURCE.with_borrow(|slot| slot.as_ref().map(|source| source.stats).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cells_are_packed_in_rows_with_room_between_them() {
        let (places, extent) = pack(&[(100, 60), (80, 50), (120, 70)], 250);
        assert_eq!(places, vec![(0, 0), (102, 0), (0, 62)]);
        assert_eq!(extent, (182, 132));
        // One row when it fits; nothing asked, nothing laid out.
        let (places, extent) = pack(&[(100, 60), (80, 50)], ATLAS_WIDTH);
        assert_eq!(places, vec![(0, 0), (102, 0)]);
        assert_eq!(extent, (182, 60));
        assert_eq!(pack(&[], ATLAS_WIDTH), (Vec::new(), (0, 0)));
    }

    #[test]
    fn a_cell_wider_than_the_atlas_still_gets_its_row() {
        let (places, extent) = pack(&[(300, 60), (300, 40)], 250);
        assert_eq!(places, vec![(0, 0), (0, 62)]);
        assert_eq!(extent, (300, 102));
    }
    use std::rc::Rc;
    use std::time::Duration;

    use gpui::{
        AppContext, Application, Context, Corners, IntoElement, ParentElement, Render, Styled,
        Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, canvas, div,
        px, rgb,
    };

    /// The window whose thumbnail is taken: one flat colour.
    struct Subject;

    impl Render for Subject {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(rgb(0xff8000))
        }
    }

    /// Where the viewer paints the thumbnail, logical pixels.
    const BOX: (f32, f32, f32, f32) = (20., 20., 120., 75.);

    /// The window that shows the thumbnail of `subject`, as the previews do.
    struct Viewer {
        subject: isize,
    }

    impl Render for Viewer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let subject = self.subject;
            div().size_full().bg(rgb(0x000000)).child(
                canvas(
                    |bounds, _, _| bounds,
                    move |_, bounds, window, _| {
                        if let Some(cell) = cell(subject) {
                            crate::host_texture::paint(
                                window,
                                bounds,
                                Corners::default(),
                                crate::host_texture::THUMBNAILS,
                                cell,
                            );
                        }
                    },
                )
                .absolute()
                .left(px(BOX.0))
                .top(px(BOX.1))
                .w(px(BOX.2))
                .h(px(BOX.3)),
            )
        }
    }

    /// The thumbnail of a window, captured from the cloaked host, is in the frame GPUI draws for
    /// the window that paints it; a new size starts a new capture; released, nothing is painted;
    /// and the source starts over after the renderer lost its device.
    #[test]
    #[ignore = "opens two GPUI windows outside every screen and a cloaked host; one per process"]
    fn the_thumbnail_of_a_window_is_painted_from_the_capture_of_the_cloaked_host() {
        type Seen = Vec<(String, [u8; 3], Stats)>;
        let report: Rc<RefCell<Seen>> = Rc::default();
        let seen = report.clone();
        Application::new().run(move |cx| {
            std::mem::forget(crate::presentation::register().expect("presentation"));
            let options = || WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(200.), px(120.)),
                ))),
                titlebar: None,
                focus: false,
                show: false,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let subject = cx
                .open_window(options(), |_, cx| cx.new(|_| Subject))
                .expect("subject");
            let subject_hwnd = subject
                .update(cx, |_, window, _| {
                    crate::native::hwnd_of(window).expect("hwnd") as isize
                })
                .expect("subject");
            let viewer = cx
                .open_window(options(), |_, cx| {
                    cx.new(|_| Viewer {
                        subject: subject_hwnd,
                    })
                })
                .expect("viewer");
            cx.spawn(async move |cx| {
                let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                };
                for _ in 0..2 {
                    let _ = subject.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, (200., 120.))
                    });
                    let _ = viewer.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, (200., 120.))
                    });
                    wait(cx, 300).await;
                }
                let (hwnd, scale) = viewer
                    .update(cx, |_, window, _| {
                        (
                            crate::native::hwnd_of(window).expect("hwnd") as isize,
                            window.scale_factor(),
                        )
                    })
                    .expect("viewer");
                let draw = async |cx: &mut gpui::AsyncApp| {
                    for _ in 0..6 {
                        let _ = subject.update(cx, |_, window, _| window.refresh());
                        let _ = viewer.update(cx, |_, window, _| window.refresh());
                        wait(cx, 120).await;
                    }
                };
                let middle = || {
                    let (width, _, pixels) = crate::host_texture::frame(hwnd);
                    let index = (((BOX.1 + BOX.3 / 2.) * scale) as usize * width as usize
                        + ((BOX.0 + BOX.2 / 2.) * scale) as usize)
                        * 4;
                    [pixels[index + 2], pixels[index + 1], pixels[index]]
                };
                let wanted = |width: f32| Wanted {
                    source: subject_hwnd,
                    crop: None,
                    size: ((width * scale) as i32, (width * 0.6 * scale) as i32),
                };
                let note = |name: &str| {
                    seen.borrow_mut().push((name.into(), middle(), stats()));
                };
                let first = show(&[wanted(120.)]).expect("the capture starts");
                draw(cx).await;
                note("shown");
                let second = show(&[wanted(160.)]).expect("the capture takes its new size");
                draw(cx).await;
                note("resized");
                // Previews replaced by others let nothing go.
                release(first);
                assert!(active(), "the cells belong to the second showing");
                release(second);
                draw(cx).await;
                note("released");
                show(&[wanted(120.)]).expect("the capture starts again");
                draw(cx).await;
                note("again");
                renderer_lost();
                let last = show(&[wanted(120.)]).expect("the source starts over");
                draw(cx).await;
                note("after a loss");
                release(last);
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let seen = report.borrow().clone();
        for line in &seen {
            eprintln!("[thumbnail source] {line:?}");
        }
        let of = |name: &str| {
            seen.iter()
                .find(|(label, _, _)| label == name)
                .unwrap_or_else(|| panic!("the scenario did not reach `{name}`"))
                .clone()
        };
        let orange =
            |pixel: [u8; 3]| pixel[0] > 240 && pixel[1].abs_diff(128) < 12 && pixel[2] < 12;
        let (_, pixel, stats) = of("shown");
        assert!(orange(pixel), "the thumbnail is painted: {pixel:?}");
        assert_eq!(stats.sessions, 1);
        assert!(
            stats.shown >= 1 && stats.first_micros.is_some(),
            "{stats:?}"
        );
        let (_, pixel, stats) = of("resized");
        assert!(orange(pixel), "the thumbnail at its new size: {pixel:?}");
        assert_eq!(stats.sessions, 2, "a new size is a new capture");
        assert_eq!(of("released").1, [0, 0, 0], "released, nothing is painted");
        let (_, pixel, stats) = of("again");
        assert!(orange(pixel), "the thumbnail again: {pixel:?}");
        assert_eq!(stats.sessions, 3);
        let (_, pixel, stats) = of("after a loss");
        assert!(orange(pixel), "the thumbnail after a loss: {pixel:?}");
        assert_eq!(stats.sessions, 1, "a source of its own after the loss");
    }
}
