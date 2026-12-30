//! Presentation provider of the application windows. gloof's patched GPUI removes GPUI's implicit
//! DirectComposition presentation: each window gets one from the application, through the
//! `gpui::loof_presentation` factory, registered on the UI thread before the first window.
//!
//! Minimal DirectComposition tree (a target, a visual carrying the swap chain), with no hit
//! scene or material: an ordinary application window. Shared by GPUI Settings and the
//! kit gallery. The shell host (`loof-gpui-host`, `presentation.rs`) keeps its own version,
//! richer (hit scene, materials): merging it with this one would touch the shell's
//! render path for no gain, so it is not factored out.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use crate::pose::{self, Bezier};
use gpui::loof_input_scene::InputScene;
use gpui::loof_presentation::{
    self as presentation, Error, Event, Host, Registration, RendererGeneration, Result,
    SceneSample, Stage, SwapChain, WindowId,
};
use windows::Win32::Foundation::{E_FAIL, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext1,
    ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionAnimation, IDCompositionClip,
    IDCompositionDesktopDevice, IDCompositionEffectGroup, IDCompositionScaleTransform,
    IDCompositionTarget, IDCompositionVisual, IDCompositionVisual2,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISwapChain1};
use windows::core::{IUnknown, Interface};

thread_local! {
    /// Number of frames presented per window (key: its HWND): a capture requires fresh
    /// frames, a window that no longer draws (minimized) fails instead of rereading a stale buffer.
    static PRESENTED: RefCell<HashMap<isize, u64>> = RefCell::new(HashMap::new());
    /// The attached swap chain of each window (key: its HWND), to reread it on capture.
    static CHAINS: RefCell<HashMap<isize, IDXGISwapChain1>> = RefCell::new(HashMap::new());
    /// Opaque background color of each window (key: its HWND) and its live surfaces.
    static BACKDROPS: RefCell<HashMap<isize, [u8; 3]>> = RefCell::new(HashMap::new());
    static SURFACES: RefCell<HashMap<isize, std::rc::Weak<Surface>>> = RefCell::new(HashMap::new());
    /// The presentation log, as long as a test has requested it (`trace_start`).
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

/// Presentation log of a resize test: what the screen can show of the window,
/// deduced without ever copying it. A `WS_EX_NOREDIRECTIONBITMAP` window has only its
/// DirectComposition tree: what it does not cover, or a chain that has not yet presented anything,
/// shows the windows behind.
#[derive(Clone, Debug, Default)]
pub struct Trace {
    /// Chain resizes (`BeforeResize`).
    pub resizes: u32,
    /// Frames presented, and among them those that have a pixel with alpha < 255 or are empty.
    pub presents: u32,
    pub presents_with_transparent_pixels: u32,
    pub presents_empty: u32,
    /// Greatest number of pixels with alpha < 255 seen in a presented frame.
    pub max_transparent_pixels: u64,
    /// Commits (`Commit`) that made an empty tree or a chain that had not yet presented
    /// at its current size visible, whereas the window had already shown an image: in the
    /// meantime, the screen shows what is behind.
    pub exposed_commits: u32,
    /// When a resized chain is attached: buffers whose pixels all have alpha 0
    /// (the image that a displayed chain would show before its first presentation).
    pub fresh_buffers_transparent: u32,
    /// Longest wait between a resize and the presented frame that follows it (µs).
    pub max_resize_to_present_us: u64,
    /// The latest events, to read a sequence.
    pub events: Vec<String>,
    /// When each frame was presented (at most [`TRACE_PRESENTS`]): the interval between two frames of
    /// a motion played on the UI thread.
    pub present_times: Vec<Instant>,
}

const TRACE_EVENTS: usize = 300;
const TRACE_PRESENTS: usize = 4_000;

/// Starts the presentation log (UI thread); resets the previous one.
pub fn trace_start() {
    TRACE.with(|trace| *trace.borrow_mut() = Some(Trace::default()));
}

/// Stops the log and returns it.
pub fn trace_take() -> Option<Trace> {
    TRACE.with(|trace| trace.borrow_mut().take())
}

fn trace(update: impl FnOnce(&mut Trace)) {
    TRACE.with(|trace| {
        if let Some(trace) = trace.borrow_mut().as_mut() {
            update(trace);
        }
    });
}

fn trace_event(text: impl FnOnce() -> String) {
    trace(|trace| {
        if trace.events.len() < TRACE_EVENTS {
            trace.events.push(text());
        }
    });
}

fn tracing() -> bool {
    TRACE.with(|trace| trace.borrow().is_some())
}

/// Something the provider repaired on a window, or found it could not show: a window seen
/// once as its frame alone, with no content, must leave a line behind. The application says where
/// the line goes ([`set_incident_sink`]); without a sink it goes to stderr only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incident {
    pub hwnd: isize,
    /// What happened, one word: `renderer_lost`, `pose_reset_on_reveal`…
    pub kind: &'static str,
    pub detail: String,
}

/// Where the incidents go ([`set_incident_sink`]).
type IncidentSink = Rc<dyn Fn(&Incident)>;

thread_local! {
    /// Where the incidents of this thread's windows go.
    static INCIDENT_SINK: RefCell<Option<IncidentSink>> = const { RefCell::new(None) };
}

/// Sends the incidents of the windows of this thread (UI thread) to `sink`, in place of the one set
/// before.
pub fn set_incident_sink(sink: impl Fn(&Incident) + 'static) {
    INCIDENT_SINK.with(|slot| *slot.borrow_mut() = Some(Rc::new(sink)));
}

/// Reports an incident of the `hwnd` window: on stderr, and to the sink if there is one (UI thread).
pub fn report_incident(hwnd: isize, kind: &'static str, detail: String) {
    eprintln!("[loof-gpui-kit] presentation {kind}: {detail}");
    // Out of the borrow before the call: the sink may report in turn.
    let sink = INCIDENT_SINK.with(|slot| slot.borrow().clone());
    if let Some(sink) = sink {
        sink(&Incident { hwnd, kind, detail });
    }
}

/// Opaque background color as long as the application has not given one (the kit's dark
/// background).
const DEFAULT_BACKDROP: [u8; 3] = [0x14, 0x15, 0x17];

/// Side, in pixels, to which the opaque background is enlarged: DirectComposition clips the tree to
/// the window, so this background covers the client area at any size, with nothing to recompute on
/// resize (no commit between the `WM_SIZE` and the first frame that follows it).
const BACKDROP_SIDE: f32 = 16_384.;

/// DirectComposition tree of a window, created at the first attach (and again at the attach that
/// follows the loss of the device, [`Surface::lose`]): a root that carries, from bottom to top, the
/// opaque background then the swap chain visual.
struct Tree {
    device: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    /// The root of the target: the content below, and the origin mark above it ([`show_mark`]).
    stage: IDCompositionVisual2,
    /// Between the stage and the content: carries the rounded clip of a pose ([`Rounding`]). It has
    /// no transform, so its clip is in pixels of the window, applied after the content's scale.
    rim: IDCompositionVisual2,
    /// The content of the window; it carries the pose ([`animate_pose`]).
    root: IDCompositionVisual2,
    backdrop: IDCompositionVisual2,
    visual: IDCompositionVisual2,
    /// The swap chain the visual carries (address of the COM object): a chain resized in
    /// place stays the same, and its visual then has nothing to receive.
    content: Cell<*mut std::ffi::c_void>,
    /// The nodes of the pose, made at the first one.
    pose: RefCell<Option<PoseNodes>>,
    /// The origin mark showing, if any.
    mark: RefCell<Option<IDCompositionVisual2>>,
    /// A morph clipped the stage ([`animate_morph`]); the pose set still takes the clip off.
    clipped: Cell<bool>,
    /// The rim carries a rounded clip ([`Rounding`]).
    rounded: Cell<bool>,
}

struct PoseNodes {
    scale: IDCompositionScaleTransform,
    effect: IDCompositionEffectGroup,
}

struct Surface {
    hwnd: HWND,
    tree: RefCell<Option<Tree>>,
    /// The window has already shown an image (the first opening is not a glitch).
    shown: Cell<bool>,
    /// The attached chain has presented a frame since its last resize.
    fresh: Cell<bool>,
    /// Instant of the last resize not yet followed by a presented frame.
    resize_at: Cell<Option<Instant>>,
    /// A self-test asked the renderer to go through the loss of its device ([`inject_renderer_loss`]).
    inject_loss: Cell<bool>,
    /// Trees made for this window ([`trees_made`]).
    trees: Cell<u32>,
}

fn failed(stage: Stage) -> impl Fn(windows::core::Error) -> Error {
    move |error| {
        eprintln!("[loof-gpui-kit] presentation {stage:?}: {error}");
        Error {
            stage,
            code: error.code().0,
        }
    }
}

/// `(pixels, pixels with alpha < 255)` of a reread image.
fn transparent_pixels(pixels: &Pixels) -> (u64, u64) {
    let alpha = pixels.data.chunks_exact(4).map(|pixel| pixel[3]);
    let all = pixels.data.len() as u64 / 4;
    (all, alpha.filter(|alpha| *alpha < 255).count() as u64)
}

/// Paints the opaque background of `tree` in a single color (a 1×1 pixel DirectComposition surface,
/// enlarged by the visual) and commits.
///
/// # Safety
/// DirectComposition and Direct3D 11 calls on the thread that owns the window.
unsafe fn paint_backdrop(tree: &Tree, rgb: [u8; 3]) -> windows::core::Result<()> {
    // SAFETY: see the Safety section; the surface's texture is only used between BeginDraw
    // and EndDraw, on the (1×1) rectangle that DirectComposition allocated to it.
    unsafe {
        let surface =
            tree.device
                .CreateSurface(1, 1, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_IGNORE)?;
        let mut offset = POINT::default();
        let texture: ID3D11Texture2D = surface.BeginDraw(None, &mut offset)?;
        let painted = (|| -> windows::core::Result<()> {
            let device: ID3D11Device = texture.GetDevice()?;
            let context: ID3D11DeviceContext1 = device.GetImmediateContext()?.cast()?;
            let mut view: Option<ID3D11RenderTargetView> = None;
            device.CreateRenderTargetView(&texture, None, Some(&mut view))?;
            let view = view.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            let [red, green, blue] = rgb.map(|channel| f32::from(channel) / 255.);
            let area = RECT {
                left: offset.x,
                top: offset.y,
                right: offset.x + 1,
                bottom: offset.y + 1,
            };
            context.ClearView(&view, &[red, green, blue, 1.], Some(&[area]));
            Ok(())
        })();
        surface.EndDraw()?;
        painted?;
        tree.backdrop.SetContent(&surface)?;
        tree.device.Commit()
    }
}

impl Surface {
    /// Log: is the image about to be presented (buffer 0 of the attached chain) opaque?
    fn trace_frame(&self) {
        let Some(chain) =
            CHAINS.with(|chains| chains.borrow().get(&(self.hwnd.0 as isize)).cloned())
        else {
            return;
        };
        let Ok(pixels) = read_back(&chain) else {
            return;
        };
        let (all, transparent) = transparent_pixels(&pixels);
        let empty = pixels.data.iter().all(|byte| *byte == 0);
        let latency = self
            .resize_at
            .take()
            .map(|at| at.elapsed().as_micros() as u64);
        let now = Instant::now();
        trace(|trace| {
            trace.presents += 1;
            if trace.present_times.len() < TRACE_PRESENTS {
                trace.present_times.push(now);
            }
            if transparent > 0 {
                trace.presents_with_transparent_pixels += 1;
            }
            if empty {
                trace.presents_empty += 1;
            }
            trace.max_transparent_pixels = trace.max_transparent_pixels.max(transparent);
            if let Some(latency) = latency {
                trace.max_resize_to_present_us = trace.max_resize_to_present_us.max(latency);
            }
        });
        trace_event(|| {
            format!(
                "present {}x{}: transparent {transparent}/{all}, empty {empty}{}",
                pixels.width,
                pixels.height,
                latency.map_or(String::new(), |us| format!(", {us} us after the resize"))
            )
        });
        self.shown.set(true);
        self.fresh.set(true);
    }

    fn tree(&self, chain: &IDXGISwapChain1) -> Result<std::cell::RefMut<'_, Tree>> {
        let mut slot = self.tree.borrow_mut();
        if slot.is_none() {
            let rgb = BACKDROPS.with(|colors| {
                colors
                    .borrow()
                    .get(&(self.hwnd.0 as isize))
                    .copied()
                    .unwrap_or(DEFAULT_BACKDROP)
            });
            // SAFETY: DirectComposition calls on the thread that owns the HWND.
            let tree = unsafe {
                // The opaque background is a DirectComposition surface: the composition device must
                // know a rendering device, that of the swap chain.
                let rendering: IDXGIDevice = chain.GetDevice().map_err(failed(Stage::Attach))?;
                let device: IDCompositionDesktopDevice =
                    DCompositionCreateDevice2(&rendering).map_err(failed(Stage::Attach))?;
                let target = device
                    .CreateTargetForHwnd(self.hwnd, true)
                    .map_err(failed(Stage::Attach))?;
                let root = device.CreateVisual().map_err(failed(Stage::Attach))?;
                let backdrop = device.CreateVisual().map_err(failed(Stage::Attach))?;
                let visual = device.CreateVisual().map_err(failed(Stage::Attach))?;
                let scale = device
                    .CreateScaleTransform()
                    .map_err(failed(Stage::Attach))?;
                scale
                    .SetScaleX2(BACKDROP_SIDE)
                    .and_then(|()| scale.SetScaleY2(BACKDROP_SIDE))
                    .and_then(|()| backdrop.SetTransform(&scale))
                    .map_err(failed(Stage::Attach))?;
                root.AddVisual(&backdrop, false, None::<&IDCompositionVisual>)
                    .and_then(|()| root.AddVisual(&visual, true, &backdrop))
                    .map_err(failed(Stage::Attach))?;
                let stage = device.CreateVisual().map_err(failed(Stage::Attach))?;
                let rim = device.CreateVisual().map_err(failed(Stage::Attach))?;
                rim.AddVisual(&root, false, None::<&IDCompositionVisual>)
                    .map_err(failed(Stage::Attach))?;
                stage
                    .AddVisual(&rim, false, None::<&IDCompositionVisual>)
                    .map_err(failed(Stage::Attach))?;
                target.SetRoot(&stage).map_err(failed(Stage::Attach))?;
                let tree = Tree {
                    device,
                    _target: target,
                    stage,
                    rim,
                    root,
                    backdrop,
                    visual,
                    content: Cell::new(std::ptr::null_mut()),
                    pose: RefCell::new(None),
                    mark: RefCell::new(None),
                    clipped: Cell::new(false),
                    rounded: Cell::new(false),
                };
                paint_backdrop(&tree, rgb).map_err(failed(Stage::Attach))?;
                tree
            };
            *slot = Some(tree);
            self.trees.set(self.trees.get() + 1);
        }
        Ok(std::cell::RefMut::map(slot, |slot| {
            slot.as_mut().expect("tree created above")
        }))
    }

    fn attach(&self, chain: SwapChain) -> Result<()> {
        // ABI boundary: GPUI transfers an IDXGISwapChain1 reference, owned here by from_raw.
        // SAFETY: valid COM pointer transferred only once, consumed on the UI thread.
        let chain = unsafe { IDXGISwapChain1::from_raw(chain.into_owned_abi()) };
        CHAINS.with(|chains| {
            chains
                .borrow_mut()
                .insert(self.hwnd.0 as isize, chain.clone())
        });
        let tree = self.tree(&chain)?;
        // Resizing a chain keeps it: it stays the visual's content, which DWM keeps
        // showing (last presented frame) until the next. Detaching then reattaching it
        // (what this provider used to do) committed an empty visual, then a chain whose buffer is
        // entirely transparent, until the first frame: the window became transparent.
        let same = tree.content.get() == chain.as_raw();
        let mut committed = false;
        if !same {
            // SAFETY: DirectComposition objects and swap chain owned by this thread.
            unsafe {
                tree.visual
                    .SetContent(&chain)
                    .map_err(failed(Stage::Attach))?;
                tree.device.Commit().map_err(failed(Stage::Attach))?;
            }
            tree.content.set(chain.as_raw());
            committed = true;
        }
        self.fresh.set(false);
        if tracing() {
            let transparent = read_back(&chain).map(|pixels| transparent_pixels(&pixels));
            // Only a commit that shows a chain without an image after an image already shown
            // is an exposure; the window's first attach is not one.
            let exposed = committed && self.shown.get();
            trace(|trace| {
                if exposed {
                    trace.exposed_commits += 1;
                }
                if let Ok((all, count)) = transparent
                    && count == all
                {
                    trace.fresh_buffers_transparent += 1;
                }
            });
            trace_event(|| {
                format!(
                    "attach: {} (buffer fully transparent until its first present: {:?})",
                    if committed {
                        "new chain, visual committed"
                    } else {
                        "same chain resized in place, no commit"
                    },
                    transparent.map(|(all, count)| count == all)
                )
            });
        }
        Ok(())
    }

    /// Gives the swap chain back to the renderer (renderer loss or shutdown): the visual is emptied
    /// (the opaque background stays).
    fn detach(&self) -> Result<()> {
        CHAINS.with(|chains| chains.borrow_mut().remove(&(self.hwnd.0 as isize)));
        if let Some(tree) = self.tree.borrow().as_ref() {
            // SAFETY: DirectComposition objects owned by this thread.
            unsafe {
                tree.visual
                    .SetContent(None::<&IUnknown>)
                    .map_err(failed(Stage::Detach))?;
                tree.device.Commit().map_err(failed(Stage::Detach))?;
            }
            tree.content.set(std::ptr::null_mut());
            if self.shown.get() {
                trace(|trace| trace.exposed_commits += 1);
            }
            trace_event(|| "detach: empty visual committed".to_owned());
        }
        Ok(())
    }

    /// The renderer lost its Direct3D device: its next chain comes from a new one. The tree was
    /// made on the lost device (its composition device and the opaque background's surface depend
    /// on it), so keeping it would leave the window showing nothing over its frame while GPUI draws
    /// into a chain no live tree shows. It goes whole, and the next attach makes a new tree on the
    /// new device, as GPUI did before the bridge. Emptying a dead tree may fail: that never stops
    /// the renderer's recovery.
    fn lose(&self) {
        let detached = self.detach();
        let dropped = match self.tree.try_borrow_mut() {
            Ok(mut tree) => tree.take().is_some(),
            Err(_) => false,
        };
        let key = self.hwnd.0 as isize;
        // A new tree has no pose: the content shows as it is drawn.
        RESTING.with(|resting| resting.borrow_mut().remove(&key));
        report_incident(
            key,
            "renderer_lost",
            format!(
                "the device was lost; tree dropped to be made again at the next attach: {dropped}; \
                 emptying it: {}",
                match &detached {
                    Ok(()) => "ok".to_owned(),
                    Err(error) => format!("failed, {error}"),
                }
            ),
        );
    }
}

impl Host for Surface {
    fn present_input(
        &self,
        _generation: RendererGeneration,
        _scene: Option<SceneSample>,
        _input: Option<Rc<InputScene>>,
    ) -> Result<bool> {
        if tracing() {
            self.trace_frame();
        }
        PRESENTED.with(|presented| {
            *presented
                .borrow_mut()
                .entry(self.hwnd.0 as isize)
                .or_default() += 1;
        });
        // The presentation itself stays the renderer's.
        Ok(false)
    }

    fn take_renderer_loss(&self) -> bool {
        self.inject_loss.replace(false)
    }

    fn event(&self, event: Event<SwapChain>) -> Result<()> {
        match event {
            Event::Attach { chain, .. } => self.attach(chain),
            // The renderer is going to resize the chain: it stays attached (see `attach`).
            Event::BeforeResize { .. } => {
                trace(|trace| trace.resizes += 1);
                self.resize_at.set(Some(Instant::now()));
                trace_event(|| "before resize: the chain stays attached".to_owned());
                Ok(())
            }
            Event::RendererLost { .. } => {
                self.lose();
                Ok(())
            }
            Event::Stop => {
                self.detach()?;
                self.tree.borrow_mut().take();
                forget_window(self.hwnd.0 as isize);
                Ok(())
            }
            // Shell screen-capture events: irrelevant here (the in-process capture,
            // `capture_png`, rereads the swap chain and depends on no session).
            Event::CaptureLost { .. } | Event::RecoverCapture { .. } => Ok(()),
        }
    }
}

/// Forgets what the presentation knew of the window `hwnd`, which stops: its presents, its pose
/// and its counters, its backdrop. A window handle is reused by Windows once the window is gone;
/// kept, the counters of a closed window grew with every window the process ever posed and read
/// as the next one's.
fn forget_window(key: isize) {
    PRESENTED.with(|presented| presented.borrow_mut().remove(&key));
    RESTING.with(|resting| resting.borrow_mut().remove(&key));
    POSES.with(|poses| poses.borrow_mut().remove(&key));
    BACKDROPS.with(|colors| colors.borrow_mut().remove(&key));
    SURFACES.with(|surfaces| surfaces.borrow_mut().remove(&key));
}

/// The opaque background color of the `hwnd` window, if its DirectComposition tree painted it.
pub fn backdrop_color(hwnd: isize) -> Option<[u8; 3]> {
    let surface =
        SURFACES.with(|surfaces| surfaces.borrow().get(&hwnd).and_then(|w| w.upgrade()))?;
    let painted = surface.tree.try_borrow().ok()?.is_some();
    painted
        .then(|| BACKDROPS.with(|colors| colors.borrow().get(&hwnd).copied()))
        .flatten()
        .or(painted.then_some(DEFAULT_BACKDROP))
}

/// Gives the `hwnd` window the color of its opaque background: what the screen shows where the swap
/// chain has (yet) presented nothing, for example in the interval between a resize and the frame
/// that follows it. An application window has no transparency to show: without this background,
/// this hole would show the windows behind. To be called with the window's background color (UI
/// thread); without a call, it is the kit's dark background.
pub fn set_backdrop(hwnd: isize, rgb: [u8; 3]) {
    let changed = BACKDROPS.with(|colors| colors.borrow_mut().insert(hwnd, rgb) != Some(rgb));
    if !changed {
        return;
    }
    let surface =
        SURFACES.with(|surfaces| surfaces.borrow().get(&hwnd).and_then(|weak| weak.upgrade()));
    let Some(surface) = surface else {
        return;
    };
    let Ok(tree) = surface.tree.try_borrow() else {
        return;
    };
    if let Some(tree) = tree.as_ref() {
        // SAFETY: DirectComposition objects owned by this thread.
        if let Err(error) = unsafe { paint_backdrop(tree, rgb) } {
            eprintln!("[loof-gpui-kit] opaque background: {error}");
        }
    }
}

fn surface_of(hwnd: isize) -> Option<Rc<Surface>> {
    SURFACES.with(|surfaces| surfaces.borrow().get(&hwnd).and_then(|weak| weak.upgrade()))
}

/// Has the renderer of `hwnd` go through the loss of its device at its next draw, on new Direct3D
/// objects, as after a sleep or a driver reset (self-tests, UI thread). The draw that takes it
/// draws nothing; the next one draws on the new device. `false` when the window has no presentation.
pub fn inject_renderer_loss(hwnd: isize) -> bool {
    surface_of(hwnd).is_some_and(|surface| {
        surface.inject_loss.set(true);
        true
    })
}

/// How many composition trees were made for `hwnd` (UI thread): one at its first attach, one more
/// after each loss of the device.
pub fn trees_made(hwnd: isize) -> u32 {
    surface_of(hwnd).map_or(0, |surface| surface.trees.get())
}

/// Registers the provider for windows created afterwards on this thread. The returned guard
/// must live as long as the application.
pub fn register() -> Result<Registration> {
    presentation::register(Rc::new(|window: WindowId| {
        let surface = Rc::new(Surface {
            hwnd: HWND(window.hwnd as *mut _),
            tree: RefCell::new(None),
            shown: Cell::new(false),
            fresh: Cell::new(false),
            resize_at: Cell::new(None),
            inject_loss: Cell::new(false),
            trees: Cell::new(0),
        });
        SURFACES.with(|surfaces| {
            surfaces
                .borrow_mut()
                .insert(window.hwnd, Rc::downgrade(&surface))
        });
        Ok(surface as Rc<dyn Host>)
    }))
}

// --- The pose of a window: scale and opacity of its whole content, carried by the compositor -----

thread_local! {
    /// What each window's pose was asked to do (key: its HWND), for the tests that check that a
    /// reduced-motion run starts nothing.
    static POSES: RefCell<HashMap<isize, PoseCounters>> = RefCell::new(HashMap::new());
    /// The opacity each window's content rests at once its motions are over (key: its HWND): the
    /// value of the last still pose, or the end of the last animation. No entry: as it is drawn.
    static RESTING: RefCell<HashMap<isize, f32>> = RefCell::new(HashMap::new());
}

/// The opacity the content of `hwnd` rests at once the motions started on it are over (UI thread):
/// `1` as it is drawn, `0` invisible over its frame. The compositor's value is not read back:
/// this is what was asked of it.
pub fn resting_opacity(hwnd: isize) -> f32 {
    RESTING.with(|resting| resting.borrow().get(&hwnd).copied().unwrap_or(1.))
}

fn rest_at(hwnd: isize, opacity: f32) {
    RESTING.with(|resting| resting.borrow_mut().insert(hwnd, opacity));
}

/// How often a window's pose was animated and set still ([`pose_counters`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoseCounters {
    pub animations: u32,
    pub still: u32,
    pub marks: u32,
}

/// How often the pose of `hwnd` was animated, set still, and its mark shown (UI thread).
pub fn pose_counters(hwnd: isize) -> PoseCounters {
    POSES.with(|poses| poses.borrow().get(&hwnd).copied().unwrap_or_default())
}

fn count_pose(hwnd: isize, update: impl FnOnce(&mut PoseCounters)) {
    POSES.with(|poses| update(poses.borrow_mut().entry(hwnd).or_default()));
}

/// An animation of the pose of a window: its content scales about `pivot` and fades, in the
/// compositor, so the UI thread may be busy (the first frame of a view) without a frame dropping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseMotion {
    /// The fixed point of the scale, in pixels of the window (its client area). Inside the window:
    /// the content shrinks towards it and so never leaves the window's rectangle, which clips it.
    pub pivot: (f32, f32),
    pub duration_ms: f32,
    pub ease: Bezier,
    /// Scale at the start and at the end.
    pub scale: (f32, f32),
    /// Opacity at the start and at the end, and the share of the duration it takes (`0..=1`): the
    /// end value holds for the rest.
    pub opacity: (f32, f32),
    pub opacity_share: f32,
    /// Round the corners of the scaled content while it plays, `None` to leave them square.
    pub rounding: Option<Rounding>,
}

/// The rounded corners of a window while its content is scaled. DWM rounds the window's rectangle,
/// not the content scaled inside it, so the compositor clips the content to the rectangle it has at
/// each instant, with corners of the DWM radius scaled the same way ([`pose::scaled_rect`]). The
/// clip is exact when `radius` is the radius DWM gives the window (8 px at 96 dpi for the round
/// preference of Windows 11), so at full scale it coincides with the window's own corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rounding {
    /// The window's size, in pixels.
    pub size: (f32, f32),
    /// The corner radius at full scale, in pixels.
    pub radius: f32,
}

/// Rounds the corners of the pose motion on the rim: the rectangle and the radius follow the scale,
/// along the same ease (the edges are linear in the scale).
///
/// # Safety
/// DirectComposition calls on the thread that owns the window.
unsafe fn round_corners(
    tree: &Tree,
    motion: &PoseMotion,
    rounding: Rounding,
    seconds: f32,
) -> windows::core::Result<()> {
    // SAFETY: see the Safety section.
    unsafe {
        let from = pose::scaled_rect(rounding.size, motion.pivot, motion.scale.0);
        let to = pose::scaled_rect(rounding.size, motion.pivot, motion.scale.1);
        let clip = tree.device.CreateRectangleClip()?;
        let edge = |from: f32, to: f32| animation(tree, motion.ease, from, to, seconds);
        clip.SetLeft(&edge(from[0], to[0])?)?;
        clip.SetTop(&edge(from[1], to[1])?)?;
        clip.SetRight(&edge(from[2], to[2])?)?;
        clip.SetBottom(&edge(from[3], to[3])?)?;
        let radius = || {
            edge(
                rounding.radius * motion.scale.0,
                rounding.radius * motion.scale.1,
            )
        };
        clip.SetTopLeftRadiusX(&radius()?)?;
        clip.SetTopLeftRadiusY(&radius()?)?;
        clip.SetTopRightRadiusX(&radius()?)?;
        clip.SetTopRightRadiusY(&radius()?)?;
        clip.SetBottomLeftRadiusX(&radius()?)?;
        clip.SetBottomLeftRadiusY(&radius()?)?;
        clip.SetBottomRightRadiusX(&radius()?)?;
        clip.SetBottomRightRadiusY(&radius()?)?;
        tree.rim.SetClip(&clip)?;
        tree.rounded.set(true);
        Ok(())
    }
}

/// Takes the rounded clip off the rim, if any (no commit).
///
/// # Safety
/// DirectComposition calls on the thread that owns the window.
unsafe fn unround(tree: &Tree) -> windows::core::Result<()> {
    if tree.rounded.replace(false) {
        // SAFETY: see the Safety section.
        unsafe { tree.rim.SetClip(None::<&IDCompositionClip>)? };
    }
    Ok(())
}

/// Whether the `hwnd` window's content carries a rounded clip now (UI thread): what was asked of the
/// compositor, which cannot be read back. For the self-tests.
pub fn is_rounded(hwnd: isize) -> bool {
    with_tree(hwnd, |tree| Ok(tree.rounded.get())).unwrap_or(false)
}

/// Takes the rounded clip of a finished pose motion off the `hwnd` window (UI thread): the clip is
/// the window's rectangle at the motion's end, which a later resize would leave behind.
pub fn clear_rounding(hwnd: isize) -> std::result::Result<(), String> {
    with_tree(hwnd, |tree| {
        if !tree.rounded.get() {
            return Ok(());
        }
        // SAFETY: DirectComposition objects owned by this thread.
        unsafe {
            unround(tree)?;
            tree.device.Commit()
        }
    })
}

/// The window `hwnd`'s tree, for a call that changes it.
fn with_tree<R>(
    hwnd: isize,
    work: impl FnOnce(&Tree) -> windows::core::Result<R>,
) -> std::result::Result<R, String> {
    let surface = SURFACES
        .with(|surfaces| surfaces.borrow().get(&hwnd).and_then(|weak| weak.upgrade()))
        .ok_or_else(|| "this window has no presentation".to_owned())?;
    let tree = surface
        .tree
        .try_borrow()
        .map_err(|error| error.to_string())?;
    let tree = tree
        .as_ref()
        .ok_or_else(|| "the window has not attached a swap chain yet".to_owned())?;
    work(tree).map_err(|error| error.to_string())
}

/// Hooks the pose nodes to the content root, once.
fn pose_nodes(tree: &Tree) -> windows::core::Result<std::cell::Ref<'_, PoseNodes>> {
    if tree.pose.borrow().is_none() {
        // SAFETY: DirectComposition objects owned by this thread.
        let nodes = unsafe {
            let scale = tree.device.CreateScaleTransform()?;
            let effect = tree.device.CreateEffectGroup()?;
            scale.SetScaleX2(1.)?;
            scale.SetScaleY2(1.)?;
            effect.SetOpacity2(1.)?;
            tree.root.SetTransform(&scale)?;
            tree.root.SetEffect(&effect)?;
            PoseNodes { scale, effect }
        };
        *tree.pose.borrow_mut() = Some(nodes);
    }
    Ok(std::cell::Ref::map(tree.pose.borrow(), |nodes| {
        nodes.as_ref().expect("pose nodes made above")
    }))
}

/// A compositor animation from `from` to `to` along `ease` in `seconds`, holding `to` after.
///
/// # Safety
/// DirectComposition calls on the thread that owns the window.
unsafe fn animation(
    tree: &Tree,
    ease: Bezier,
    from: f32,
    to: f32,
    seconds: f32,
) -> windows::core::Result<IDCompositionAnimation> {
    // SAFETY: see the Safety section.
    unsafe {
        let animation = tree.device.CreateAnimation()?;
        for piece in pose::pieces(ease, from, to, seconds) {
            animation.AddCubic(
                piece.begin_s,
                piece.c[0],
                piece.c[1],
                piece.c[2],
                piece.c[3],
            )?;
        }
        animation.End(f64::from(seconds), to)?;
        Ok(animation)
    }
}

/// Plays `motion` on the pose of the `hwnd` window (UI thread). The animation starts at the commit
/// made here; nothing more is asked of the UI thread while it runs. `Err` when the window has no
/// tree yet or DirectComposition refuses: the caller shows the window without the motion.
pub fn animate_pose(hwnd: isize, motion: &PoseMotion) -> std::result::Result<(), String> {
    with_tree(hwnd, |tree| {
        let nodes = pose_nodes(tree)?;
        let seconds = motion.duration_ms.max(1.) / 1_000.;
        let share = motion.opacity_share.clamp(0.01, 1.);
        // SAFETY: DirectComposition objects owned by this thread.
        unsafe {
            nodes.scale.SetCenterX2(motion.pivot.0)?;
            nodes.scale.SetCenterY2(motion.pivot.1)?;
            let scale_x = animation(tree, motion.ease, motion.scale.0, motion.scale.1, seconds)?;
            let scale_y = animation(tree, motion.ease, motion.scale.0, motion.scale.1, seconds)?;
            let opacity = animation(
                tree,
                motion.ease,
                motion.opacity.0,
                motion.opacity.1,
                seconds * share,
            )?;
            nodes.scale.SetScaleX(&scale_x)?;
            nodes.scale.SetScaleY(&scale_y)?;
            nodes.effect.SetOpacity(&opacity)?;
            match motion.rounding {
                Some(rounding) => round_corners(tree, motion, rounding, seconds)?,
                None => unround(tree)?,
            }
            tree.device.Commit()
        }
    })?;
    count_pose(hwnd, |counters| counters.animations += 1);
    rest_at(hwnd, motion.opacity.1);
    Ok(())
}

/// Sets the pose of the `hwnd` window still (UI thread), ending any animation: `scale` about
/// `pivot`, `opacity`. `(1, 1)` is the window as it is drawn.
pub fn set_pose(
    hwnd: isize,
    pivot: (f32, f32),
    scale: f32,
    opacity: f32,
) -> std::result::Result<(), String> {
    with_tree(hwnd, |tree| {
        let nodes = pose_nodes(tree)?;
        // SAFETY: DirectComposition objects owned by this thread.
        unsafe {
            nodes.scale.SetCenterX2(pivot.0)?;
            nodes.scale.SetCenterY2(pivot.1)?;
            nodes.scale.SetScaleX2(scale)?;
            nodes.scale.SetScaleY2(scale)?;
            nodes.effect.SetOpacity2(opacity)?;
            // A morph ([`animate_morph`]) leaves nothing behind once the pose is set still.
            tree.root.SetOffsetX2(0.)?;
            tree.root.SetOffsetY2(0.)?;
            unround(tree)?;
            if tree.clipped.replace(false) {
                tree.stage.SetClip(None::<&IDCompositionClip>)?;
            }
            tree.device.Commit()
        }
    })?;
    count_pose(hwnd, |counters| counters.still += 1);
    rest_at(hwnd, opacity);
    Ok(())
}

/// What a window that has already taken its final rectangle shows while it changes form:
/// the part of it that is visible goes from `from` to `to` along `ease`, and the content either goes
/// with it ([`Content::Grow`]) or stays where it is ([`Content::Fixed`]). Played by the compositor, like
/// [`PoseMotion`], so nothing runs on the UI thread while it plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MorphMotion {
    /// The visible rectangle at the start, `[left, top, right, bottom]`, in pixels of the window.
    pub from: [f32; 4],
    /// The visible rectangle at the end, in pixels of the window.
    pub to: [f32; 4],
    /// The size of the window, in pixels.
    pub size: (f32, f32),
    pub duration_ms: f32,
    pub ease: Bezier,
    pub content: Content,
}

/// What the content of a window does while its visible part changes ([`MorphMotion`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Content {
    /// The content that fills the window at the end fills `from` at the start: it is scaled and moved
    /// with the visible part, and fades in over `fade_share` of the duration (`0..=1`).
    Grow { fade_share: f32 },
    /// The content stays as it is drawn and the visible part uncovers it (or covers it): a page that
    /// keeps its width while the edge of the window slides over it.
    Fixed,
}

impl MorphMotion {
    /// The scale of the content at the start, per axis, and where its corner starts, for
    /// [`Content::Grow`]: the content that fills the window at the end fills `from` at the start.
    pub fn start(&self) -> ((f32, f32), (f32, f32)) {
        let width = (self.from[2] - self.from[0]).max(1.);
        let height = (self.from[3] - self.from[1]).max(1.);
        (
            (width / self.size.0.max(1.), height / self.size.1.max(1.)),
            (self.from[0], self.from[1]),
        )
    }
}

/// Plays `morph` on the window `hwnd` (UI thread). The visible part is clipped on the stage, which has
/// no transform, so the clip is in pixels of the window; the content (scale and offset) is the root's.
/// `Err` when the window has no tree yet or DirectComposition refuses: the caller shows the window
/// as it is.
pub fn animate_morph(hwnd: isize, morph: &MorphMotion) -> std::result::Result<(), String> {
    with_tree(hwnd, |tree| {
        let nodes = pose_nodes(tree)?;
        let seconds = morph.duration_ms.max(1.) / 1_000.;
        // SAFETY: DirectComposition objects owned by this thread.
        unsafe {
            nodes.scale.SetCenterX2(0.)?;
            nodes.scale.SetCenterY2(0.)?;
            match morph.content {
                Content::Grow { fade_share } => {
                    let (scale, offset) = morph.start();
                    let share = fade_share.clamp(0.01, 1.);
                    nodes
                        .scale
                        .SetScaleX(&animation(tree, morph.ease, scale.0, 1., seconds)?)?;
                    nodes
                        .scale
                        .SetScaleY(&animation(tree, morph.ease, scale.1, 1., seconds)?)?;
                    tree.root
                        .SetOffsetX(&animation(tree, morph.ease, offset.0, 0., seconds)?)?;
                    tree.root
                        .SetOffsetY(&animation(tree, morph.ease, offset.1, 0., seconds)?)?;
                    nodes.effect.SetOpacity(&animation(
                        tree,
                        morph.ease,
                        0.,
                        1.,
                        seconds * share,
                    )?)?;
                }
                Content::Fixed => {
                    nodes.scale.SetScaleX2(1.)?;
                    nodes.scale.SetScaleY2(1.)?;
                    tree.root.SetOffsetX2(0.)?;
                    tree.root.SetOffsetY2(0.)?;
                    nodes.effect.SetOpacity2(1.)?;
                }
            }
            let clip = tree.device.CreateRectangleClip()?;
            let edge = |from: f32, to: f32| animation(tree, morph.ease, from, to, seconds);
            clip.SetLeft(&edge(morph.from[0], morph.to[0])?)?;
            clip.SetTop(&edge(morph.from[1], morph.to[1])?)?;
            clip.SetRight(&edge(morph.from[2], morph.to[2])?)?;
            clip.SetBottom(&edge(morph.from[3], morph.to[3])?)?;
            tree.stage.SetClip(&clip)?;
            tree.clipped.set(true);
            tree.device.Commit()
        }
    })?;
    count_pose(hwnd, |counters| counters.animations += 1);
    // Either content ends as it is drawn.
    rest_at(hwnd, 1.);
    Ok(())
}

/// A round mark over the content of a window, which does not take its pose: the origin of a birth
/// ([`show_mark`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// Where its middle is, in pixels of the window.
    pub center: (f32, f32),
    pub diameter: u32,
    pub halo: u32,
    pub color: [u8; 3],
    pub halo_color: [u8; 3],
    pub halo_alpha: f32,
    /// It fades out in that time, from the commit made here.
    pub fade_ms: f32,
}

/// Shows `mark` on the `hwnd` window and fades it out (UI thread). It replaces the mark showing.
pub fn show_mark(hwnd: isize, mark: &Mark) -> std::result::Result<(), String> {
    with_tree(hwnd, |tree| {
        let (side, pixels) = pose::dot_pixels(
            mark.diameter,
            mark.halo,
            mark.color,
            mark.halo_color,
            mark.halo_alpha,
        );
        // SAFETY: DirectComposition and Direct3D 11 calls on the thread that owns the window; the
        // surface's texture is only written between BeginDraw and EndDraw, inside the rectangle
        // DirectComposition allocated to it.
        unsafe {
            if let Some(old) = tree.mark.borrow_mut().take() {
                let _ = tree.stage.RemoveVisual(&old);
            }
            let surface = tree.device.CreateSurface(
                side,
                side,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?;
            let mut offset = POINT::default();
            let texture: ID3D11Texture2D = surface.BeginDraw(None, &mut offset)?;
            let written = (|| -> windows::core::Result<()> {
                let device: ID3D11Device = texture.GetDevice()?;
                let context: ID3D11DeviceContext1 = device.GetImmediateContext()?.cast()?;
                let area = D3D11_BOX {
                    left: offset.x as u32,
                    top: offset.y as u32,
                    front: 0,
                    right: offset.x as u32 + side,
                    bottom: offset.y as u32 + side,
                    back: 1,
                };
                context.UpdateSubresource(
                    &texture,
                    0,
                    Some(&area),
                    pixels.as_ptr().cast(),
                    side * 4,
                    0,
                );
                Ok(())
            })();
            surface.EndDraw()?;
            written?;
            let visual = tree.device.CreateVisual()?;
            visual.SetContent(&surface)?;
            visual.SetOffsetX2((mark.center.0 - side as f32 / 2.).round())?;
            visual.SetOffsetY2((mark.center.1 - side as f32 / 2.).round())?;
            let effect = tree.device.CreateEffectGroup()?;
            let fade = animation(tree, Bezier::LINEAR, 1., 0., mark.fade_ms.max(1.) / 1_000.)?;
            effect.SetOpacity(&fade)?;
            visual.SetEffect(&effect)?;
            tree.stage
                .AddVisual(&visual, true, None::<&IDCompositionVisual>)?;
            *tree.mark.borrow_mut() = Some(visual);
            tree.device.Commit()
        }
    })?;
    count_pose(hwnd, |counters| counters.marks += 1);
    Ok(())
}

/// Takes the mark off the `hwnd` window, if one shows (UI thread).
pub fn hide_mark(hwnd: isize) {
    let _ = with_tree(hwnd, |tree| {
        if let Some(old) = tree.mark.borrow_mut().take() {
            // SAFETY: DirectComposition objects owned by this thread.
            unsafe {
                tree.stage.RemoveVisual(&old)?;
                tree.device.Commit()?;
            }
        }
        Ok(())
    });
}

/// Number of frames that the `hwnd` window has presented since it opened (UI thread).
pub fn frames_presented(hwnd: isize) -> u64 {
    PRESENTED.with(|presented| presented.borrow().get(&hwnd).copied().unwrap_or(0))
}

/// An image read from the swap chain: `width × height` RGB pixels, row by row.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// The current buffer of a swap chain reread as is: 4 bytes per pixel, contiguous rows.
struct Pixels {
    width: u32,
    height: u32,
    /// Bytes in B, G, R, A order (otherwise R, G, B, A).
    bgra: bool,
    data: Vec<u8>,
}

/// Rereads buffer 0 of `chain` (readback texture created, mapped then released here).
fn read_back(chain: &IDXGISwapChain1) -> std::result::Result<Pixels, String> {
    let describe =
        |what: &'static str| move |error: windows::core::Error| format!("{what}: {error}");
    // SAFETY: Direct3D 11 calls on the UI thread that owns the renderer and the swap chain; the
    // readback texture is created, mapped then released here.
    unsafe {
        let texture: ID3D11Texture2D = chain.GetBuffer(0).map_err(describe("GetBuffer"))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        let device: ID3D11Device = texture.GetDevice().map_err(describe("GetDevice"))?;
        let context = device
            .GetImmediateContext()
            .map_err(describe("GetImmediateContext"))?;
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..desc
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .map_err(describe("CreateTexture2D"))?;
        let staging = staging.ok_or_else(|| "no staging texture".to_owned())?;
        context.CopyResource(&staging, &texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(describe("Map"))?;
        let bgra = desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM;
        if !bgra && desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM {
            context.Unmap(&staging, 0);
            return Err(format!("unsupported back buffer format {:?}", desc.Format));
        }
        let (width, height) = (desc.Width as usize, desc.Height as usize);
        let mut data = Vec::with_capacity(width * height * 4);
        for row in 0..height {
            data.extend_from_slice(std::slice::from_raw_parts(
                (mapped.pData as *const u8).add(row * mapped.RowPitch as usize),
                width * 4,
            ));
        }
        context.Unmap(&staging, 0);
        Ok(Pixels {
            width: desc.Width,
            height: desc.Height,
            bgra,
            data,
        })
    }
}

/// Rereads the image the application has just drawn into **its own** swap chain (never a copy of
/// the screen: neither the other windows nor the desktop appear in it). To be called on the UI
/// thread, after the window has been redrawn **twice or more** (the chain is in sequential flip:
/// buffer 0 is the one preceding the presented image, identical if nothing moved between two
/// frames).
pub fn capture_frame(hwnd: isize) -> std::result::Result<Frame, String> {
    let chain = CHAINS
        .with(|chains| chains.borrow().get(&hwnd).cloned())
        .ok_or_else(|| "this window has no attached swap chain yet".to_owned())?;
    let pixels = read_back(&chain)?;
    let mut rgb = Vec::with_capacity(pixels.data.len() / 4 * 3);
    for pixel in pixels.data.chunks_exact(4) {
        if pixels.bgra {
            rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
        } else {
            rgb.extend_from_slice(&pixel[..3]);
        }
    }
    Ok(Frame {
        width: pixels.width,
        height: pixels.height,
        rgb,
    })
}

/// [`capture_frame`] encoded as PNG.
pub fn capture_png(hwnd: isize) -> std::result::Result<Vec<u8>, String> {
    let frame = capture_frame(hwnd)?;
    Ok(crate::png::encode_rgb(
        frame.width,
        frame.height,
        &frame.rgb,
    ))
}

/// GPUI log on stderr (warnings and errors): without it, a drawing failure is silent.
pub fn install_logger() {
    struct Stderr;
    impl log::Log for Stderr {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.level() <= log::Level::Warn
        }
        fn log(&self, record: &log::Record<'_>) {
            if self.enabled(record.metadata()) {
                eprintln!("[gpui {}] {}", record.level(), record.args());
            }
        }
        fn flush(&self) {}
    }
    static LOGGER: Stderr = Stderr;
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_rests_as_it_is_drawn_until_a_pose_says_otherwise() {
        let hwnd = 0x5440;
        assert_eq!(resting_opacity(hwnd), 1.);
        // A birth starts invisible, an exit ends invisible: what the content rests at is the end.
        rest_at(hwnd, 0.);
        assert_eq!(resting_opacity(hwnd), 0.);
        rest_at(hwnd, 1.);
        assert_eq!(resting_opacity(hwnd), 1.);
        // Another window is not touched.
        assert_eq!(resting_opacity(hwnd + 1), 1.);
    }

    /// A window that stops leaves no counter, pose or backdrop behind, for a later window
    /// that Windows gives the same handle to read as its own.
    #[test]
    fn a_stopped_window_leaves_nothing_behind() {
        for hwnd in 0x7140..0x7140 + 1_000 {
            count_pose(hwnd, |counters| counters.animations += 1);
            rest_at(hwnd, 0.);
            BACKDROPS.with(|colors| colors.borrow_mut().insert(hwnd, [1, 2, 3]));
            PRESENTED.with(|presented| presented.borrow_mut().insert(hwnd, 1));
            forget_window(hwnd);
        }
        assert_eq!(pose_counters(0x7140), PoseCounters::default());
        assert_eq!(resting_opacity(0x7140), 1.);
        assert_eq!(frames_presented(0x7140), 0);
        let held = POSES.with(|poses| poses.borrow().len())
            + RESTING.with(|resting| resting.borrow().len())
            + BACKDROPS.with(|colors| colors.borrow().len())
            + PRESENTED.with(|presented| presented.borrow().len());
        assert_eq!(held, 0);
    }

    #[test]
    fn an_incident_reaches_the_sink_of_its_thread() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let kept = seen.clone();
        set_incident_sink(move |incident| kept.borrow_mut().push(incident.clone()));
        report_incident(0x544, "renderer_lost", "tree dropped".to_owned());
        assert_eq!(
            *seen.borrow(),
            vec![Incident {
                hwnd: 0x544,
                kind: "renderer_lost",
                detail: "tree dropped".to_owned(),
            }]
        );
    }
}
