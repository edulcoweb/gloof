//! Native materials under GPUI's transparent HWNDs.

use std::{
    cell::RefCell,
    sync::OnceLock,
    time::{Duration, Instant},
};

use loof_style::{GlassMotionPattern, GlassMotionPatterns, GlassMotionTarget, Material, Style};
use windows::{
    System::DispatcherQueueController,
    UI::Composition::{
        Compositor, ContainerVisual, Desktop::DesktopWindowTarget, RectangleClip, SpriteVisual,
    },
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{ClientToScreen, SetWindowRgn},
        System::{
            LibraryLoader::GetModuleHandleW,
            WinRT::{
                Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
                DISPATCHERQUEUE_THREAD_APARTMENTTYPE, DISPATCHERQUEUE_THREAD_TYPE, DQTAT_COM_STA,
                DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
            },
        },
        UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
            GetWindowLongPtrW, GetWindowRect, HTTRANSPARENT, IsWindowVisible, RegisterClassW,
            SPI_GETCLIENTAREAANIMATION, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOZORDER,
            SWP_SHOWWINDOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowLongPtrW, SetWindowPos,
            SystemParametersInfoW, WM_NCHITTEST, WM_WINDOWPOSCHANGED, WNDCLASSW, WS_EX_NOACTIVATE,
            WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_POPUP,
        },
    },
    core::{BOOL, HSTRING, Interface, w},
};
use windows_numerics::{Vector2, Vector3};

use crate::{
    capture,
    material_fade::{Layers, MaterialFade},
    material_geometry::{GlassGeometry, Hill, clip_polygons, raised_geometry, rounded_region},
    material_surface::{
        GlassOver, GlassProbeSettings, MaterialMode, MaterialSurfaceProbe, MaterialSurfaceSpec,
        MotionPattern, MotionPatterns, MotionTarget, SystemVeil,
    },
    system_material::SystemMaterialSurface,
};

thread_local! {
    static DISPATCHER: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
}

fn dispatcher_queue() -> windows::core::Result<DispatcherQueueController> {
    DISPATCHER.with(|slot| {
        if let Some(queue) = slot.borrow().as_ref() {
            return Ok(queue.clone());
        }
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DISPATCHERQUEUE_THREAD_TYPE(DQTYPE_THREAD_CURRENT.0),
                apartmentType: DISPATCHERQUEUE_THREAD_APARTMENTTYPE(DQTAT_COM_STA.0),
            })?
        };
        slot.replace(Some(queue.clone()));
        Ok(queue)
    })
}

/// The window data of a background window that stands over its owner: it lets every click
/// through to the windows of this thread under it, the owner first. Behind its owner, nothing
/// reaches it and the data stays 0.
const OVER_OWNER: isize = 1;

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_NCHITTEST && unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } == OVER_OWNER {
        return LRESULT(HTTRANSPARENT as isize);
    }
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

fn register_class() -> windows::core::Result<()> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    if *REGISTERED.get_or_init(|| {
        let Ok(instance) = (unsafe { GetModuleHandleW(None) }) else {
            return false;
        };
        unsafe {
            RegisterClassW(&WNDCLASSW {
                hInstance: instance.into(),
                lpszClassName: w!("gloof-gpui-material"),
                lpfnWndProc: Some(window_proc),
                ..Default::default()
            }) != 0
        }
    }) {
        Ok(())
    } else {
        Err(windows::core::Error::from_thread())
    }
}

struct UnderlayWindow(HWND);

const MATERIAL_SUBCLASS_ID: usize = 0x43_17;

struct HookState {
    underlay: HWND,
    visible_underlay: bool,
    /// The background window stands right over its owner instead of right behind it.
    over: bool,
    /// The room the background window takes around its owner while it is the stage of a warp: left,
    /// top, right, bottom, pixels.
    stage: [i32; 4],
    system: *mut SystemMaterialSurface,
}

/// A region of the background window in whole pixels, as it is cut: its left, top, right and
/// bottom, then its four radii in the order of `GlassGeometry::radii`.
type PixelRegion = ([i32; 4], [i32; 4]);

/// The region of `geometry` in whole pixels.
fn pixel_region(geometry: &GlassGeometry) -> PixelRegion {
    let (left, top) = (geometry.left.round() as i32, geometry.top.round() as i32);
    let (right, bottom) = (
        geometry.right.round() as i32,
        geometry.bottom.round() as i32,
    );
    let radii = geometry
        .corner_radii((right - left) as f32, (bottom - top) as f32)
        .map(|radius| radius.round() as i32);
    ([left, top, right, bottom], radii)
}

/// Cuts the background window to the material's geometry. Without a region, it would cover the
/// whole GPUI window and catch clicks outside the capsule: `WS_EX_TRANSPARENT` without
/// `WS_EX_LAYERED` does not make a window click-through; the region, on the other hand, removes its
/// input presence.
fn clip_underlay(underlay: HWND, regions: &[PixelRegion]) -> windows::core::Result<()> {
    use windows::Win32::Graphics::Gdi::{CombineRgn, DeleteObject, HRGN, RGN_OR};
    let rounded = |&([left, top, right, bottom], radii): &PixelRegion| {
        rounded_region(left, top, right, bottom, radii)
    };
    let Some((first, rest)) = regions.split_first() else {
        return Ok(());
    };
    let region: HRGN = rounded(first);
    if region.is_invalid() {
        return Err(windows::core::Error::from_thread());
    }
    // Several capsules (Dock zones): a single region, union of the shapes.
    for pixels in rest {
        let part = rounded(pixels);
        unsafe {
            CombineRgn(Some(region), Some(region), Some(part), RGN_OR);
            let _ = DeleteObject(part.into());
        }
    }
    // The window owns the region once set; `true` redraws the cut window.
    if unsafe { SetWindowRgn(underlay, Some(region), true) } == 0 {
        return Err(windows::core::Error::from_thread());
    }
    Ok(())
}

/// The rectangle `rect` with the room `stage` around it, held inside `within` where `rect` is.
fn staged(rect: RECT, stage: [i32; 4], within: Option<RECT>) -> RECT {
    let wide = RECT {
        left: rect.left - stage[0].max(0),
        top: rect.top - stage[1].max(0),
        right: rect.right + stage[2].max(0),
        bottom: rect.bottom + stage[3].max(0),
    };
    let Some(within) = within else { return wide };
    RECT {
        left: wide.left.max(within.left).min(rect.left),
        top: wide.top.max(within.top).min(rect.top),
        right: wide.right.min(within.right).max(rect.right),
        bottom: wide.bottom.min(within.bottom).max(rect.bottom),
    }
}

/// The screen `owner` is on.
fn screen_of(owner: HWND) -> Option<RECT> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let monitor = unsafe { MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(monitor, &mut info) }
        .as_bool()
        .then_some(info.rcMonitor)
}

fn place(
    owner: HWND,
    underlay: HWND,
    visible: bool,
    over: bool,
    stage: [i32; 4],
) -> windows::core::Result<()> {
    let mut bounds = RECT::default();
    unsafe { GetClientRect(owner, &mut bounds)? };
    let mut origin = POINT::default();
    if !unsafe { ClientToScreen(owner, &mut origin) }.as_bool() {
        return Err(windows::core::Error::from_thread());
    }
    let shown = visible && unsafe { IsWindowVisible(owner) }.as_bool();
    let mut rect = RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + (bounds.right - bounds.left).max(1),
        bottom: origin.y + (bounds.bottom - bounds.top).max(1),
    };
    if stage != [0; 4] {
        // The stage of a warp stays on the screen of its owner: the capture it reads is that
        // screen's.
        rect = staged(rect, stage, screen_of(owner));
    }
    let wanted = Placement { shown, rect };
    // Every frame of a surface comes here: a `SetWindowPos` that changes nothing still costs a
    // round of messages and a recomposition of the desktop. Only a real change is sent.
    let stands = || {
        if over {
            over_owner(owner, underlay)
        } else {
            behind(owner, underlay)
        }
    };
    if placed(underlay, &wanted, stands) {
        return Ok(());
    }
    let visibility = if shown {
        SWP_SHOWWINDOW
    } else {
        SWP_HIDEWINDOW
    };
    // Over its owner, the window goes right after what is over the owner now; already there, it only
    // moves or shows.
    let (after, order) = if over {
        if over_owner(owner, underlay) {
            (None, SWP_NOZORDER)
        } else {
            (Some(above_owner(owner)), Default::default())
        }
    } else {
        (Some(owner), Default::default())
    };
    unsafe {
        SetWindowPos(
            underlay,
            after,
            wanted.rect.left,
            wanted.rect.top,
            wanted.rect.right - wanted.rect.left,
            wanted.rect.bottom - wanted.rect.top,
            SWP_NOACTIVATE | visibility | order,
        )?
    };
    Ok(())
}

/// Is the window `hwnd` in the topmost band?
fn topmost(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE;
    // SAFETY: style read of a live HWND.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    style & WS_EX_TOPMOST.0 as isize != 0
}

/// The window after which a window goes to stand right over `owner`, in the band of `owner`: the
/// one over it now, or the top of its band when nothing is.
fn above_owner(owner: HWND) -> HWND {
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GetWindow, HWND_NOTOPMOST, HWND_TOPMOST,
    };
    let band = topmost(owner);
    // SAFETY: Z-order step from a live HWND; a failure means nothing is over it.
    match unsafe { GetWindow(owner, GW_HWNDPREV) } {
        Ok(previous) if topmost(previous) == band => previous,
        _ if band => HWND_TOPMOST,
        _ => HWND_NOTOPMOST,
    }
}

/// Whether `underlay` sits right over `owner`, in the same band. The windows of gloof's own system
/// material may stand between them, nothing else.
fn over_owner(owner: HWND, underlay: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GetWindow, GetWindowThreadProcessId,
    };
    if topmost(owner) != topmost(underlay) {
        return false;
    }
    let ours = |hwnd: HWND| {
        let mut pid = 0;
        // SAFETY: read of a live HWND's process.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        pid == std::process::id()
    };
    let mut next = owner;
    for _ in 0..4 {
        // SAFETY: Z-order walk from a live HWND; a failure ends it.
        match unsafe { GetWindow(next, GW_HWNDPREV) } {
            Ok(window) if window == underlay => return true,
            Ok(window) if ours(window) => next = window,
            _ => return false,
        }
    }
    false
}

/// A single background image on the envelope of the regions; the window's region cuts it.
fn envelope(regions: &[GlassGeometry], first: GlassGeometry) -> GlassGeometry {
    regions
        .iter()
        .skip(1)
        .fold(first, |all, part| GlassGeometry {
            left: all.left.min(part.left),
            top: all.top.min(part.top),
            right: all.right.max(part.right),
            bottom: all.bottom.max(part.bottom),
            ..all
        })
}

/// Where the background window of a surface has to be.
struct Placement {
    shown: bool,
    rect: RECT,
}

/// Whether the background window already is where `wanted` puts it: hidden at the owner's bounds
/// when it has to be hidden, or shown at the same bounds right behind its owner. Hidden, its size
/// still matters: a popup prepares its material before it shows, and the render takes the size of
/// this window then. Left at the bounds of the previous opening, the glass was drawn at that size
/// and covered only part of the next popup until it opened again.
fn placed(underlay: HWND, wanted: &Placement, behind: impl FnOnce() -> bool) -> bool {
    // SAFETY: state reads of a live HWND.
    let shown = unsafe { IsWindowVisible(underlay) }.as_bool();
    let mut rect = RECT::default();
    let rect = unsafe { GetWindowRect(underlay, &mut rect) }
        .ok()
        .map(|()| rect);
    settled(shown, rect, wanted, behind)
}

/// [`placed`] without the reads: the decision alone.
fn settled(
    shown: bool,
    rect: Option<RECT>,
    wanted: &Placement,
    behind: impl FnOnce() -> bool,
) -> bool {
    if !wanted.shown {
        return !shown && rect == Some(wanted.rect);
    }
    shown && rect == Some(wanted.rect) && behind()
}

/// Whether `underlay` sits right behind `owner`, in the same band (topmost or not). The windows of
/// gloof's own system material may stand between them (`system_material`), nothing else.
fn behind(owner: HWND, underlay: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_HWNDNEXT, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId,
    };
    let topmost = |hwnd: HWND| {
        // SAFETY: style read of a live HWND.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        style & WS_EX_TOPMOST.0 as isize != 0
    };
    if topmost(owner) != topmost(underlay) {
        return false;
    }
    let ours = |hwnd: HWND| {
        let mut pid = 0;
        // SAFETY: read of a live HWND's process.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        pid == std::process::id()
    };
    let mut next = owner;
    for _ in 0..4 {
        // SAFETY: Z-order walk from a live HWND; a failure ends it.
        match unsafe { GetWindow(next, GW_HWNDNEXT) } {
            Ok(window) if window == underlay => return true,
            Ok(window) if ours(window) => next = window,
            _ => return false,
        }
    }
    false
}

unsafe extern "system" fn owner_proc(
    owner: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let result = unsafe { DefSubclassProc(owner, message, w, l) };
    if message == WM_WINDOWPOSCHANGED {
        let state = unsafe { &mut *(data as *mut HookState) };
        let _ = place(
            owner,
            state.underlay,
            state.visible_underlay,
            state.over,
            state.stage,
        );
        if !state.system.is_null() {
            unsafe {
                (&mut *state.system).maintain();
            }
        }
    }
    result
}

impl Drop for UnderlayWindow {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

struct Wallpaper {
    visual: SpriteVisual,
    clip: RectangleClip,
    /// The clip along the polygons of a hill, made when the first one is needed.
    shaped: Option<loof_shell_native::composition_path::PolygonClip>,
    /// The visual wears `shaped` and not `clip`.
    wears_shaped: bool,
    /// The polygons being built, and those the clip follows, in the pixels of the visual.
    polygons: Vec<Vec<(f32, f32)>>,
    applied: Vec<Vec<(f32, f32)>>,
}

impl Wallpaper {
    fn new(compositor: &Compositor, root: &ContainerVisual) -> windows::core::Result<Self> {
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetBrush(&compositor.TryCreateBlurredWallpaperBackdropBrush()?)?;
        let zero = Vector2 { X: 0., Y: 0. };
        let clip = compositor
            .CreateRectangleClipWithSidesAndRadius(0., 0., 0., 0., zero, zero, zero, zero)?;
        visual.SetClip(&clip)?;
        visual.SetIsVisible(false)?;
        root.Children()?.InsertAtBottom(&visual)?;
        Ok(Self {
            visual,
            clip,
            shaped: None,
            wears_shaped: false,
            polygons: Vec::new(),
            applied: Vec::new(),
        })
    }

    /// The wallpaper under `regions` (capsules): one visual on their envelope, cut along each of
    /// them. The first capsule rises along `hill` when there is one: the visual then
    /// reaches the highest point of the hill and a geometric clip follows the outline, rebuilt only
    /// when a vertex moves by a quarter of a pixel or more. Without a hill it is the rounded
    /// rectangle clip it always was.
    fn set_shape(
        &mut self,
        compositor: &Compositor,
        regions: &[GlassGeometry],
        hill: Option<&Hill>,
    ) -> windows::core::Result<()> {
        let first = regions[0];
        let hill = hill.filter(|hill| hill.raised());
        let Some(hill) = hill else {
            if self.wears_shaped {
                self.visual.SetClip(&self.clip)?;
                self.wears_shaped = false;
            }
            return self.set_geometry(envelope(regions, first));
        };
        let geometry = envelope(regions, raised_geometry(first, hill));
        self.visual.SetOffset(Vector3 {
            X: geometry.left,
            Y: geometry.top,
            Z: 0.,
        })?;
        self.visual.SetSize(Vector2 {
            X: geometry.right - geometry.left,
            Y: geometry.bottom - geometry.top,
        })?;
        clip_polygons(
            regions,
            Some(hill),
            (geometry.left, geometry.top),
            &mut self.polygons,
        );
        if !self.wears_shaped || self.applied != self.polygons {
            match &self.shaped {
                Some(shaped) => shaped.set_polygons(&self.polygons)?,
                None => {
                    self.shaped = Some(loof_shell_native::composition_path::PolygonClip::new(
                        compositor,
                        &self.polygons,
                    )?)
                }
            }
            if !self.wears_shaped {
                if let Some(shaped) = &self.shaped {
                    self.visual.SetClip(shaped.clip())?;
                }
                self.wears_shaped = true;
            }
            self.applied.clone_from(&self.polygons);
        }
        self.visual.SetIsVisible(true)
    }

    fn set_geometry(&self, geometry: GlassGeometry) -> windows::core::Result<()> {
        let width = geometry.right - geometry.left;
        let height = geometry.bottom - geometry.top;
        let radius = |value: f32| Vector2 {
            X: value.min(width / 2.).min(height / 2.),
            Y: value.min(width / 2.).min(height / 2.),
        };
        self.visual.SetOffset(Vector3 {
            X: geometry.left,
            Y: geometry.top,
            Z: 0.,
        })?;
        self.visual.SetSize(Vector2 {
            X: width,
            Y: height,
        })?;
        self.clip.SetLeft(0.)?;
        self.clip.SetTop(0.)?;
        self.clip.SetRight(width)?;
        self.clip.SetBottom(height)?;
        self.clip
            .SetTopLeftRadius(radius(geometry.radius_top_left))?;
        self.clip
            .SetTopRightRadius(radius(geometry.radius_top_right))?;
        self.clip
            .SetBottomRightRadius(radius(geometry.radius_bottom_right))?;
        self.clip
            .SetBottomLeftRadius(radius(geometry.radius_bottom_left))?;
        self.visual.SetIsVisible(true)
    }
}

/// Decoration animation: keyframes (instant, value) of opacity, of zoom around `center` and of
/// offset, in physical pixels, each segment following `easing` (cubic Bézier).
pub(crate) struct Motion {
    pub duration_ms: f32,
    pub easing: (f32, f32, f32, f32),
    pub center: (f32, f32),
    pub opacity: Vec<(f32, f32)>,
    pub scale: Vec<(f32, f32)>,
    pub offset: Vec<(f32, (f32, f32))>,
}

/// A GPUI content / WinUI Composition decoration pair; the content alone keeps the input.
pub(crate) struct Surface {
    owner: HWND,
    underlay: UnderlayWindow,
    hook: Box<HookState>,
    compositor: Compositor,
    _dispatcher: DispatcherQueueController,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    wallpaper: Option<Wallpaper>,
    system: Option<Box<SystemMaterialSurface>>,
    subscription: Option<capture::CaptureSubscription>,
    probe: Option<MaterialSurfaceProbe>,
    _owner_exclusion: capture::CaptureWindowRegistration,
    _underlay_exclusion: capture::CaptureWindowRegistration,
    last_capture_retry: Option<Instant>,
    /// Glass frozen on its last frame, capture stopped (full-screen sleep).
    standing_by: bool,
    /// The region set on the background window, in whole pixels.
    clipped: Option<Vec<PixelRegion>>,
    /// Geometry of the last drawn frame, base of the stretch during a resize.
    drawn: Option<GlassGeometry>,
    /// Cloaked with its owner until the owner's content is painted.
    cloaked: bool,
    /// Opacity of the decoration, following the plate of a Bar or a Dock during its entrance.
    opacity: f32,
    /// Factor of the root's opacity during the cross-fade of `Off` and a composed material.
    fade_root: f32,
    /// The glass is drawn over the content of the owner, with this tint and these shares.
    over: Option<GlassOver>,
    /// The glass was told to go over the content and still stands under it, until the content is
    /// in it ([`Self::set_over_when_shown`]).
    waiting_over: bool,
    /// The stage is kept around a surface back in place: cut to that surface, so that the
    /// room around it neither shows nor catches the pointer.
    stage_rested: bool,
    /// The glass that carried a warp stays over the owner while the real material comes in under
    /// it: setting that material neither stops the capture nor hides the glass.
    keep_capture: bool,
    /// Opacity of the glass that carried a warp while it fades into the real material.
    carrier_alpha: f32,
    /// The hill of the first region's outline, in physical pixels: every material is cut
    /// along it. Its buffer stays from one frame to the next.
    hill: Option<Hill>,
    /// The hills of the other regions: the islands and zones of a Bar, each its own body.
    more_hills: Vec<Option<Hill>>,
    /// Opacity wanted for the capture layer during a Wallpaper cross-fade, and the one its visual has.
    capture_opacity: f32,
    capture_pushed: f32,
    /// The wallpaper is kept drawn under the capture, for a cross-fade between them.
    wallpaper_under: bool,
    /// The wallpaper has been put back under the capture since it came under.
    wallpaper_ordered: bool,
    /// The incoming capture of the running fade has drawn an image: held for the rest of the fade.
    fade_ready: bool,
}

impl Surface {
    pub(crate) fn new(owner: isize) -> windows::core::Result<Self> {
        register_class()?;
        let owner = HWND(owner as *mut _);
        let dispatcher = dispatcher_queue()?;
        let mut bounds = Default::default();
        unsafe { GetWindowRect(owner, &mut bounds)? };
        let instance = unsafe { GetModuleHandleW(None)? };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT,
                w!("gloof-gpui-material"),
                w!("gloof GPUI material"),
                WS_POPUP,
                bounds.left,
                bounds.top,
                (bounds.right - bounds.left).max(1),
                (bounds.bottom - bounds.top).max(1),
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        let underlay = UnderlayWindow(hwnd);
        let owner_exclusion = capture::CaptureWindowRegistration::new(owner)?;
        let underlay_exclusion = capture::CaptureWindowRegistration::new(hwnd)?;
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let mut surface = Self {
            owner,
            underlay,
            hook: Box::new(HookState {
                underlay: hwnd,
                visible_underlay: false,
                over: false,
                stage: [0; 4],
                system: std::ptr::null_mut(),
            }),
            compositor,
            _dispatcher: dispatcher,
            _target: target,
            root,
            wallpaper: None,
            system: None,
            subscription: None,
            probe: None,
            _owner_exclusion: owner_exclusion,
            _underlay_exclusion: underlay_exclusion,
            last_capture_retry: None,
            standing_by: false,
            clipped: None,
            drawn: None,
            cloaked: false,
            over: None,
            waiting_over: false,
            stage_rested: false,
            keep_capture: false,
            carrier_alpha: 1.,
            hill: None,
            more_hills: Vec::new(),
            opacity: 1.,
            fade_root: 1.,
            capture_opacity: 1.,
            capture_pushed: 1.,
            wallpaper_under: false,
            wallpaper_ordered: false,
            fade_ready: false,
        };
        let installed = unsafe {
            SetWindowSubclass(
                owner,
                Some(owner_proc),
                MATERIAL_SUBCLASS_ID,
                (&mut *surface.hook) as *mut HookState as usize,
            )
        };
        if !installed.as_bool() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(surface)
    }

    fn place_underlay(&self, visible: bool) -> windows::core::Result<()> {
        place(
            self.owner,
            self.underlay.0,
            visible,
            self.hook.over,
            self.hook.stage,
        )
    }

    /// Gives the glass the room `stage` around its owner (left, top, right, bottom, pixels) to
    /// play a warp in, or takes it back (`None`). The room stays on the owner's screen. The
    /// glass over the content draws the warped surface anywhere in it; nothing else is drawn
    /// there, so a stage is set only with a warp, and taken back before the warp is.
    pub(crate) fn set_stage(&mut self, stage: Option<[i32; 4]>) {
        let stage = stage.unwrap_or([0; 4]).map(|room| room.max(0));
        if self.hook.stage == stage {
            if self.stage_rested && stage != [0; 4] {
                // Played again: the whole stage shows.
                self.stage_rested = false;
                unsafe { SetWindowRgn(self.underlay.0, None, false) };
                self.clipped = None;
            }
            return;
        }
        self.stage_rested = false;
        let was = self.hook.stage != [0; 4];
        self.hook.stage = stage;
        let staged = stage != [0; 4];
        if let Some(probe) = &self.probe {
            probe.set_stage_owner(staged.then_some(self.owner.0 as isize));
        }
        if staged && !was {
            // The whole stage shows: the cut to the surface comes back with the next shape.
            unsafe { SetWindowRgn(self.underlay.0, None, false) };
            self.clipped = None;
        }
        let _ = self.place_underlay(self.hook.visible_underlay);
        if let Some(probe) = &self.probe {
            let _ = probe.refresh_size();
            // A resize empties the drawing surface: it is drawn again before anything else is
            // shown, or the popup was seen through for a frame as its stage came and went.
            probe.draw_now();
        }
    }

    /// Draws the glass over the content of the owner (`Some`: the tint the content lies on, and how
    /// the content takes the lens), or behind it as it always did (`None`). The owner's
    /// frames go to the glass (`content_bridge`) as long as it is over them.
    pub(crate) fn set_over(&mut self, over: Option<GlassOver>) {
        if self.over == over {
            return;
        }
        // A glass that waited under the owner is where it has to be.
        let was = self.over.is_some() && !self.waiting_over;
        self.over = over;
        self.waiting_over = false;
        if was != over.is_some() {
            self.hook.over = over.is_some();
            // SAFETY: data of a window of this thread, read by its own procedure.
            unsafe {
                SetWindowLongPtrW(
                    self.underlay.0,
                    GWLP_USERDATA,
                    if over.is_some() { OVER_OWNER } else { 0 },
                );
            }
            if self.hook.visible_underlay {
                let _ = self.place_underlay(true);
            }
        }
        self.sync_over();
    }

    /// [`Self::set_over`] for a surface that is seen as it goes over (a popup about to
    /// leave): the glass stays under the owner, drawn as it is there, until an image of the content
    /// is in it, then goes over with it ([`Self::content_shown`], asked at each frame). Over at
    /// once, it drew nothing until the content came: the popup lost its material for a frame.
    pub(crate) fn set_over_when_shown(&mut self, over: GlassOver) {
        if self.over == Some(over) {
            return;
        }
        let Some(probe) = &self.probe else {
            return self.set_over(Some(over));
        };
        if self.over.is_some() {
            self.over = Some(over);
            probe.set_over(Some(over));
            return;
        }
        self.over = Some(over);
        self.waiting_over = true;
        probe.arm_over(over);
        crate::content_bridge::register(self.owner.0 as isize, probe.content_sink());
    }

    /// Is the glass over the content of the owner, not waiting under it to be?
    pub(crate) fn over_raised(&self) -> bool {
        self.over.is_some() && !self.waiting_over
    }

    /// The glass goes over the owner, drawn with its content on this thread first: the image and
    /// the order of the two windows change together.
    fn raise_over(&mut self) {
        let Some(probe) = &self.probe else {
            return;
        };
        if !probe.over_ready() || !probe.raise_over() {
            return;
        }
        self.waiting_over = false;
        self.hook.over = true;
        // SAFETY: data of a window of this thread, read by its own procedure.
        unsafe { SetWindowLongPtrW(self.underlay.0, GWLP_USERDATA, OVER_OWNER) };
        if self.hook.visible_underlay {
            let _ = self.place_underlay(true);
        }
    }

    /// The glass goes back under the owner, in place and unwarped, its stage taken back:
    /// drawn so on this thread first, then lowered, so that the owner is neither seen without its
    /// material nor with its content twice in between.
    ///
    /// `keep_stage`: the stage stays around the surface, cut to it. Taking it back moves and
    /// resizes the window, which is never seen together with its new image: the surface jumped
    /// for a frame at the end of every warp that played beyond its popup.
    pub(crate) fn leave_over(&mut self, keep_stage: bool) {
        if !self.over_raised() {
            self.set_stage(None);
            self.set_warp(None);
            self.set_over(None);
            return;
        }
        if let Some(probe) = &self.probe {
            probe.lower_over();
        }
        let staged = self.hook.stage != [0; 4];
        if keep_stage && staged {
            self.stage_rested = true;
        } else {
            self.set_stage(None);
        }
        if (self.stage_rested || !staged)
            && let Some(probe) = &self.probe
        {
            probe.draw_now();
        }
        self.over = None;
        self.hook.over = false;
        // SAFETY: data of a window of this thread, read by its own procedure.
        unsafe { SetWindowLongPtrW(self.underlay.0, GWLP_USERDATA, 0) };
        if self.hook.visible_underlay {
            let _ = self.place_underlay(true);
        }
        crate::content_bridge::unregister(self.owner.0 as isize);
    }

    /// Has the glass over the content warped toward an origin, or drawn in place again.
    pub(crate) fn set_warp(&self, warp: Option<crate::material_geometry::Warp>) {
        if let Some(probe) = &self.probe {
            probe.set_warp(warp);
        }
    }

    /// Which image of the content of the owner the glass shows over it, as the content
    /// bridge numbers them (`content_bridge::Stats::copied`); `None` while it shows none: the
    /// owner's own picture is then all there is of its content.
    pub(crate) fn content_shown(&mut self) -> Option<u64> {
        self.over?;
        if self.waiting_over {
            self.raise_over();
        }
        if self.waiting_over {
            return None;
        }
        self.probe.as_ref()?.over_frame()
    }

    /// Tells the glass what it draws over, and where the content of the owner goes.
    fn sync_over(&self) {
        let key = self.owner.0 as isize;
        match (&self.probe, self.over) {
            (Some(probe), Some(over)) => {
                probe.set_over(Some(over));
                crate::content_bridge::register(key, probe.content_sink());
            }
            (Some(probe), None) => {
                probe.set_over(None);
                crate::content_bridge::unregister(key);
            }
            (None, _) => {}
        }
    }

    /// Raises the outline of the first region into a hill (`Some`: the edge that rises, and its
    /// heights in physical pixels, from one end of the region to the other) or leaves it as it is
    /// (`None`). Takes effect with the next [`Self::set_regions_fading`], which samples it
    /// together with the geometry of the regions. Every material follows it: the glass of Blur and
    /// Custom Glass, the wallpaper (a geometric clip) and the windows of Acrylic, Thin and Mica (a
    /// polygon region).
    /// With a liquid body, `hill.body` is the whole outline and every material follows its
    /// ring instead.
    pub(crate) fn set_hill(&mut self, hill: Option<&Hill>) {
        match (hill, &mut self.hill) {
            (Some(hill), Some(kept)) => kept.copy_from(hill),
            (Some(hill), kept) => *kept = Some(hill.clone()),
            (None, kept) => *kept = None,
        }
    }

    /// The hills of the regions after the first, in their order: `None` leaves a region as
    /// it is. The glass of Blur and Custom Glass and the windows of the system materials follow
    /// them; the wallpaper follows the first region's hill only.
    pub(crate) fn set_more_hills<'a>(&mut self, hills: impl Iterator<Item = Option<&'a Hill>>) {
        let mut count = 0;
        for (index, hill) in hills.enumerate() {
            count = index + 1;
            if self.more_hills.len() <= index {
                self.more_hills.push(None);
            }
            match (hill, &mut self.more_hills[index]) {
                (Some(hill), Some(kept)) => kept.copy_from(hill),
                (Some(hill), kept) => *kept = Some(hill.clone()),
                (None, kept) => *kept = None,
            }
        }
        self.more_hills.truncate(count);
        while self.more_hills.last().is_some_and(Option::is_none) {
            self.more_hills.pop();
        }
    }

    /// Cloaks the background window with its owner: set before the first [`Self::set`], the
    /// decoration never shows ahead of the content it lies under.
    pub(crate) fn set_cloaked(&mut self, cloaked: bool) {
        if self.cloaked != cloaked {
            self.cloaked = cloaked;
            crate::native::cloak(self.underlay.0.0 as isize, cloaked);
        }
    }

    /// Opacity of the decoration, for the fade of the plate it lies under.
    pub(crate) fn set_opacity(&mut self, opacity: f32) {
        let opacity = opacity.clamp(0., 1.);
        if self.opacity != opacity {
            self.opacity = opacity;
            let _ = self
                .root
                .SetOpacity(opacity * self.fade_root * self.carrier_alpha);
        }
    }

    /// The glass that carried a warp stays shown over the owner while the material set next comes
    /// in under it (`true`), until it has faded into it (`false`).
    pub(crate) fn keep_carrier(&mut self, keep: bool) {
        self.keep_capture = keep;
    }

    /// Opacity of the glass that carried a warp, as it fades into the real material under it.
    pub(crate) fn set_carrier_opacity(&mut self, opacity: f32) {
        let opacity = opacity.clamp(0., 1.);
        if self.carrier_alpha != opacity {
            self.carrier_alpha = opacity;
            let _ = self
                .root
                .SetOpacity(self.opacity * self.fade_root * opacity);
        }
    }

    /// Where the owner's client area starts in the underlay's, px: the room a stage leaves at its
    /// left and top, as it stands on screen.
    fn stage_offset(&self) -> (i32, i32) {
        let (mut owner, mut underlay) = (POINT::default(), POINT::default());
        // SAFETY: two live windows of this thread.
        unsafe {
            let _ = ClientToScreen(self.owner, &mut owner);
            let _ = ClientToScreen(self.underlay.0, &mut underlay);
        }
        (owner.x - underlay.x, owner.y - underlay.y)
    }

    /// Cross-fade of the decoration with nothing (an `Off` pair), under the entrance's opacity.
    fn set_fade_root(&mut self, fade: f32) {
        let fade = fade.clamp(0., 1.);
        if self.fade_root != fade {
            self.fade_root = fade;
            let _ = self
                .root
                .SetOpacity(self.opacity * fade * self.carrier_alpha);
        }
    }

    /// Opacity of the capture layer (a Wallpaper pair), once there is a capture to set.
    fn set_capture_opacity(&mut self, opacity: f32) {
        self.capture_opacity = opacity.clamp(0., 1.);
        if let Some(probe) = &self.probe
            && self.capture_pushed != self.capture_opacity
        {
            let _ = probe.set_opacity(self.capture_opacity);
            self.capture_pushed = self.capture_opacity;
        }
    }

    /// Keeps the wallpaper under the capture while they cross-fade: the capture attaches itself at
    /// the bottom of the tree, wherever the wallpaper was before.
    fn keep_wallpaper_under(&mut self, under: bool) {
        self.wallpaper_under = under;
        if !under {
            self.wallpaper_ordered = false;
            return;
        }
        if !self.wallpaper_ordered
            && let Some(wallpaper) = &self.wallpaper
            && let Ok(children) = self.root.Children()
        {
            let _ = children.Remove(&wallpaper.visual);
            let _ = children.InsertAtBottom(&wallpaper.visual);
            self.wallpaper_ordered = true;
        }
    }

    /// A system material lives in windows of its own whose opacity cannot be set: it stays away
    /// while cloaked, and shows once the plate is half faded in.
    fn system_veiled(&self) -> bool {
        system_veiled(self.cloaked, self.opacity)
    }

    pub(crate) fn set(
        &mut self,
        material: Material,
        blur_radius: f32,
        veil: SystemVeil,
        glass: GlassProbeSettings,
        scale: f32,
        geometry: GlassGeometry,
    ) -> windows::core::Result<()> {
        self.set_regions(material, blur_radius, veil, glass, scale, &[geometry])
    }

    /// Like [`Self::set`], under several shapes at once (capsules of the Dock zones).
    pub(crate) fn set_regions(
        &mut self,
        material: Material,
        blur_radius: f32,
        veil: SystemVeil,
        glass: GlassProbeSettings,
        scale: f32,
        regions: &[GlassGeometry],
    ) -> windows::core::Result<()> {
        self.set_regions_fading(None, material, blur_radius, veil, glass, scale, regions)
    }

    /// [`Self::set_regions`] during the cross-fade of one material into another: the material
    /// the fade applies is drawn from its start and each layer takes its opacity; the outgoing one
    /// goes when the fade is over (`fade` is `None` again). The first image of an incoming capture is
    /// awaited: until then it stays transparent.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_regions_fading(
        &mut self,
        fade: Option<MaterialFade>,
        material: Material,
        blur_radius: f32,
        veil: SystemVeil,
        glass: GlassProbeSettings,
        scale: f32,
        regions: &[GlassGeometry],
    ) -> windows::core::Result<()> {
        let material = fade.map_or(material, |fade| fade.applied());
        // Before anything is shown: the layers a fade starts from, so that the incoming one never
        // shows at full opacity for a frame.
        let layers = fade.map_or(Layers::REST, |fade| fade.layers(self.fade_ready));
        self.wallpaper_under = layers.wallpaper_under;
        self.set_fade_root(layers.root);
        self.set_capture_opacity(layers.capture);
        let result = self.apply_regions(material, blur_radius, veil, glass, scale, regions);
        match fade {
            Some(fade) => {
                self.fade_ready |= self.is_ready();
                let layers = fade.layers(self.fade_ready);
                self.set_fade_root(layers.root);
                self.keep_wallpaper_under(layers.wallpaper_under);
                self.set_capture_opacity(layers.capture);
            }
            None => {
                self.fade_ready = false;
                self.keep_wallpaper_under(false);
            }
        }
        result
    }

    fn apply_regions(
        &mut self,
        material: Material,
        blur_radius: f32,
        veil: SystemVeil,
        glass: GlassProbeSettings,
        scale: f32,
        regions: &[GlassGeometry],
    ) -> windows::core::Result<()> {
        let material = available(material);
        let regions: Vec<GlassGeometry> = regions
            .iter()
            .copied()
            .filter(|region| region.is_valid())
            .collect();
        let Some(&geometry) = regions.first() else {
            return self.hide();
        };
        let mode = match material {
            Material::Off => MaterialMode::Off,
            Material::Wallpaper => MaterialMode::Wallpaper,
            Material::Blur => MaterialMode::Blur,
            Material::CustomGlass => MaterialMode::CustomGlass,
            Material::Acrylic => MaterialMode::Acrylic,
            Material::Thin => MaterialMode::Thin,
            Material::Mica => MaterialMode::Mica,
            Material::MicaAlt => MaterialMode::MicaAlt,
        };
        let mut glass = glass;
        glass.blur_radius = (blur_radius * scale).clamp(0., 250.);
        // Every length of the lens is set in the Theme's pixels and drawn in the screen's.
        glass.refraction = (glass.refraction * scale).clamp(0., 60.);
        glass.lens.depth = (glass.lens.depth * scale).clamp(0., 60.);
        glass.lens.outer_ring = (glass.lens.outer_ring * scale).clamp(0., 20.);
        glass.lens.rim_width = (glass.lens.rim_width * scale).clamp(0.5, 6.);
        glass.motion_amount = (glass.motion_amount * scale).clamp(0., 40.);
        glass.neon_softness = (glass.neon_softness * scale).clamp(0., 5.);
        glass.neon_separation = (glass.neon_separation * scale).clamp(0., 8.);
        let spec = MaterialSurfaceSpec {
            mode,
            blur_radius: glass.blur_radius,
            // Windy frosts a Custom Blur, and Rainy and Lightning fall on it: the shader pass
            // draws it with a plain lens.
            glass: match material {
                Material::CustomGlass => Some(glass),
                Material::Blur
                    if (glass.wind.is_on() || glass.weather.is_on())
                        && loof_shell_native::glass_pass_working() =>
                {
                    Some(GlassProbeSettings {
                        weather: glass.weather,
                        ..GlassProbeSettings::frosted(glass.blur_radius, glass.wind)
                    })
                }
                _ => None,
            },
            regions: regions.clone(),
            // The first region rises, whatever the material draws it: the glass of the surface's
            // own, the wallpaper, and the windows of the system materials.
            hill: self.hill.clone(),
            more_hills: self.more_hills.clone(),
            veil,
        };
        if material == Material::Off {
            return self.hide();
        }
        if mode.is_system() && self.system_veiled() {
            self.stop_capture()?;
            if let Some(system) = &mut self.system {
                system.set_spec(&MaterialSurfaceSpec::off())?;
            }
            self.hook.visible_underlay = false;
            self.place_underlay(false)?;
        } else if mode.is_system() {
            if !self.keep_capture {
                self.stop_capture()?;
            }
            if self.system.is_none() {
                self.system = Some(Box::new(SystemMaterialSurface::new(
                    self.owner,
                    &self.compositor,
                )?));
                self.hook.system =
                    self.system.as_deref_mut().unwrap() as *mut SystemMaterialSurface;
            }
            self.system.as_mut().unwrap().set_spec(&spec)?;
            self.system.as_mut().unwrap().maintain();
            if !self.keep_capture {
                self.hook.visible_underlay = false;
                self.place_underlay(false)?;
            }
        } else {
            if let Some(system) = &mut self.system {
                system.set_spec(&MaterialSurfaceSpec::off())?;
            }
            match material {
                Material::Wallpaper => {
                    self.stop_capture()?;
                    if self.wallpaper.is_none() {
                        self.wallpaper = Some(Wallpaper::new(&self.compositor, &self.root)?);
                    }
                    self.wallpaper.as_mut().unwrap().set_shape(
                        &self.compositor,
                        &regions,
                        spec.hill.as_ref(),
                    )?;
                }
                Material::Blur | Material::CustomGlass => {
                    if self.wallpaper_under {
                        // Cross-fade with the wallpaper: it stays drawn under the capture.
                        if self.wallpaper.is_none() {
                            self.wallpaper = Some(Wallpaper::new(&self.compositor, &self.root)?);
                            self.wallpaper_ordered = false;
                        }
                        self.wallpaper.as_mut().unwrap().set_shape(
                            &self.compositor,
                            &regions,
                            spec.hill.as_ref(),
                        )?;
                    } else if let Some(wallpaper) = &self.wallpaper {
                        wallpaper.visual.SetIsVisible(false)?;
                    }
                    if self.probe.is_none() {
                        let device = capture::graphics_device()?;
                        self.probe = Some(MaterialSurfaceProbe::attach(
                            self.underlay.0,
                            &self.compositor,
                            &self.root.Children()?,
                            &device,
                            false,
                            false,
                        )?);
                    }
                    self.sync_over();
                    let probe = self.probe.as_ref().unwrap();
                    probe.set_stage_owner(
                        (self.hook.stage != [0; 4]).then_some(self.owner.0 as isize),
                    );
                    probe.hold(false);
                    // Full-screen application elsewhere: in sleep mode, the glass keeps
                    // its last frame and the capture stops; in saving mode, it slows down, and its
                    // glass is calm: at 4 frames/s the wind's ripples and crests read as a
                    // still milky veil that comes and goes.
                    let saving = crate::foreground::saving();
                    if saving == crate::foreground::Saving::Economy {
                        probe.set_spec(&spec.clone().calmed())?;
                    } else {
                        probe.set_spec(&spec)?;
                    }
                    let standby = saving == crate::foreground::Saving::Standby
                        && (self.standing_by || self.subscription.is_some() && probe.is_ready());
                    if standby && !self.standing_by {
                        self.standing_by = true;
                        self.subscription = None;
                        if crate::frame_trace::FrameTrace::enabled() {
                            eprintln!(
                                "[loof-gpui-host] glass standing by: {}",
                                crate::frame_trace::window_title(self.owner)
                            );
                        }
                    }
                    if !standby {
                        self.standing_by = false;
                    }
                    let needs_capture = self.subscription.as_ref().is_none_or(|s| !s.is_running());
                    // Locked or sleeping session: no capture before the resume.
                    let retry_now = self
                        .last_capture_retry
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
                    if !standby && needs_capture && !capture::system_is_suspended() && !retry_now {
                        // Too early to retry: the surface, possibly inactive, will be redrawn
                        // later so that its capture restarts.
                        crate::system_events::signal(crate::system_events::Change::Session);
                    }
                    if !standby && needs_capture && !capture::system_is_suspended() && retry_now {
                        self.subscription = None;
                        self.last_capture_retry = Some(Instant::now());
                        let started = (|| {
                            // Device rebuilt as needed and render attached just before
                            // the subscription: capture and render always share the same device.
                            probe.ensure_device(&capture::graphics_device()?)?;
                            capture::subscribe(self.underlay.0, probe.consumer())
                        })();
                        self.subscription = match started {
                            Ok(subscription) => Some(subscription),
                            Err(error) => {
                                loof_shell_native::glass_log::line(&format!(
                                    "capture not restarted for {:#x}: {error}",
                                    self.owner.0 as usize
                                ));
                                crate::system_events::signal(crate::system_events::Change::Session);
                                return Err(error);
                            }
                        };
                        if crate::frame_trace::FrameTrace::enabled() {
                            eprintln!(
                                "[loof-gpui-host] glass capture started: {}",
                                crate::frame_trace::window_title(self.owner)
                            );
                        }
                    }
                    if let Some(subscription) = &self.subscription {
                        subscription.set_economy(saving == crate::foreground::Saving::Economy);
                    }
                }
                _ => {}
            }
            // Only a region that changes in whole pixels is set: during a Dock wave the shape
            // moves by fractions of a pixel on every frame, and `SetWindowRgn` redraws the window.
            let mut pixels: Vec<PixelRegion> = regions.iter().map(pixel_region).collect();
            let hills = std::iter::once(&spec.hill).chain(&spec.more_hills);
            for (region, hill) in regions.iter().zip(hills) {
                let Some(hill) = hill else { continue };
                // The window reaches the highest point of the hill: its box, over the capsule.
                let bounds = hill.bounds([region.left, region.top, region.right, region.bottom]);
                pixels.push((
                    [
                        bounds[0].round() as i32,
                        bounds[1].round() as i32,
                        bounds[2].round() as i32,
                        bounds[3].round() as i32,
                    ],
                    [0; 4],
                ));
            }
            if self.hook.stage != [0; 4] && self.stage_rested {
                // A stage kept around a surface in place: cut to it, where it stands in the stage.
                let (x, y) = self.stage_offset();
                let pixels: Vec<PixelRegion> = pixels
                    .iter()
                    .map(|&([left, top, right, bottom], radii)| {
                        ([left + x, top + y, right + x, bottom + y], radii)
                    })
                    .collect();
                if self.clipped.as_ref() != Some(&pixels) {
                    clip_underlay(self.underlay.0, &pixels)?;
                    self.clipped = Some(pixels);
                }
            } else if self.hook.stage != [0; 4] {
                // A stage is not cut: the warped surface is drawn anywhere in it.
                self.clipped = None;
            } else if self.clipped.as_ref() != Some(&pixels) {
                clip_underlay(self.underlay.0, &pixels)?;
                self.clipped = Some(pixels);
            }
            let revealed = !self.hook.visible_underlay;
            self.hook.visible_underlay = true;
            self.place_underlay(true)?;
            if let Some(probe) = &self.probe {
                // A reused window (popups) changes size and screen: the render follows the
                // background window, the capture follows its screen.
                probe.refresh_size()?;
                if !capture::system_is_suspended()
                    && self
                        .subscription
                        .as_ref()
                        .is_some_and(|subscription| !subscription.matches_window(self.underlay.0))
                {
                    probe.ensure_device(&capture::graphics_device()?)?;
                    self.subscription =
                        Some(capture::subscribe(self.underlay.0, probe.consumer())?);
                }
            }
            if revealed {
                // The capture exclusion set on still-hidden windows does not hold for
                // their display: without this reminder, the material would capture its own render.
                capture::refresh_window_exclusions()?;
            }
            // End of a stretch: the decoration returns to its own size.
            if self.drawn.is_some_and(|drawn| drawn != geometry) {
                self.root.SetScale(Vector3 {
                    X: 1.,
                    Y: 1.,
                    Z: 1.,
                })?;
            }
            self.drawn = Some(geometry);
        }
        Ok(())
    }

    /// During a resize: the last frame stretches to `geometry` without redrawing anything;
    /// only the cut follows. [`Self::set`] then redraws at the exact size.
    pub(crate) fn stretch(&mut self, geometry: GlassGeometry) -> windows::core::Result<()> {
        let Some(drawn) = self.drawn else {
            return Ok(());
        };
        let (width, height) = (drawn.right - drawn.left, drawn.bottom - drawn.top);
        if width <= 0. || height <= 0. {
            return Ok(());
        }
        let (x, y) = (
            (geometry.right - geometry.left) / width,
            (geometry.bottom - geometry.top) / height,
        );
        // The image no longer moves: dragged from the left or the top, the window moves and a
        // redraw would reframe it elsewhere in the middle of the deformation.
        if let Some(probe) = &self.probe {
            probe.hold(true);
        }
        self.root.SetCenterPoint(Vector3::default())?;
        self.root.SetScale(Vector3 { X: x, Y: y, Z: 1. })?;
        let pixels = vec![pixel_region(&geometry)];
        if self.clipped.as_ref() != Some(&pixels) {
            clip_underlay(self.underlay.0, &pixels)?;
            self.clipped = Some(pixels);
        }
        Ok(())
    }

    fn stop_capture(&mut self) -> windows::core::Result<()> {
        if self.subscription.take().is_some() && crate::frame_trace::FrameTrace::enabled() {
            eprintln!(
                "[loof-gpui-host] glass capture stopped: {}",
                crate::frame_trace::window_title(self.owner)
            );
        }
        if let Some(probe) = &self.probe {
            probe.set_spec(&MaterialSurfaceSpec::off())?;
        }
        if let Some(wallpaper) = &self.wallpaper {
            wallpaper.visual.SetIsVisible(false)?;
        }
        Ok(())
    }

    /// Hides the decoration without cutting its capture: the next opening already has its image.
    /// Hidden, it only wants a recent one: capture in saving mode, and stopped as long as a
    /// full-screen application has the foreground. Without this, a closed popup recorded
    /// the screen at full cadence, game included.
    pub(crate) fn conceal(&mut self) -> windows::core::Result<()> {
        if crate::foreground::saving() != crate::foreground::Saving::Normal {
            if self.subscription.take().is_some() && crate::frame_trace::FrameTrace::enabled() {
                eprintln!(
                    "[loof-gpui-host] glass capture stopped under fullscreen: {}",
                    crate::frame_trace::window_title(self.owner)
                );
            }
        } else if let Some(subscription) = &self.subscription {
            subscription.set_economy(true);
        }
        if let Some(system) = &mut self.system {
            system.set_spec(&MaterialSurfaceSpec::off())?;
        }
        self.hook.visible_underlay = false;
        self.place_underlay(false)
    }

    /// Decoration set but transparent, its last capture redrawn at the current size: ready to
    /// appear with its content, without waiting for a new image of the screen.
    pub(crate) fn prime(&self) {
        self.settle();
        let _ = self.root.SetOpacity(0.);
        if let Some(probe) = &self.probe {
            probe.redraw();
        }
    }

    /// Immediately redraws the last capture at the current size: a resize empties the drawing
    /// surface, which would otherwise stay empty until the next capture.
    pub(crate) fn redraw(&self) {
        if let Some(probe) = &self.probe {
            probe.redraw();
        }
    }

    /// Does the captured decoration have its image at the current shape? Always true without a
    /// capture.
    pub(crate) fn is_ready(&self) -> bool {
        self.probe
            .as_ref()
            .is_none_or(|probe| self.subscription.is_none() || probe.is_ready())
    }

    /// Returns the decoration to its rest pose, animations stopped.
    pub(crate) fn settle(&self) {
        self.settle_pose();
        let _ = self.root.SetOpacity(1.);
    }

    /// [`Self::settle`], the opacity left as it is.
    fn settle_pose(&self) {
        for property in ["Opacity", "Scale", "Offset"] {
            let _ = self.root.StopAnimation(&HSTRING::from(property));
        }
        if let Some(probe) = &self.probe {
            probe.unlock_content_from_window();
        }
        let _ = self.root.SetScale(Vector3 {
            X: 1.,
            Y: 1.,
            Z: 1.,
        });
        let _ = self.root.SetOffset(Vector3::default());
    }

    /// Keeps the decoration out of sight until its entrance starts ([`Self::animate`], which begins
    /// by [`Self::settle`]): it is drawn and displayed a frame or two before the content's first
    /// frame, and would otherwise stand there at its rest pose, whole, before an entrance that
    /// starts from a point or without a fade.
    pub(crate) fn hold(&self) {
        let _ = self.root.SetOpacity(0.);
    }

    /// Plays `motion` on the decoration, through Windows Composition, at the same time as the GPUI
    /// content; the captured image stays locked to the screen during the zoom
    /// (`lock_content_to_window`).
    pub(crate) fn animate(&self, motion: &Motion) -> windows::core::Result<()> {
        if motion.duration_ms <= 0. {
            self.settle();
            return Ok(());
        }
        // The decoration was held out of sight ([`Self::hold`]). It takes the first pose of its
        // entrance before it shows again: at rest and opaque in between, it stood whole for a
        // frame before an entrance without a fade.
        let _ = self.root.SetOpacity(0.);
        self.settle_pose();
        if let Some(&(_, first)) = motion.scale.first() {
            self.root.SetScale(Vector3 {
                X: first,
                Y: first,
                Z: 1.,
            })?;
        }
        if let Some(&(_, (x, y))) = motion.offset.first() {
            self.root.SetOffset(Vector3 { X: x, Y: y, Z: 0. })?;
        }
        self.root
            .SetOpacity(motion.opacity.first().map_or(1., |&(_, first)| first))?;
        let center = Vector2 {
            X: motion.center.0,
            Y: motion.center.1,
        };
        self.root.SetCenterPoint(Vector3 {
            X: center.X,
            Y: center.Y,
            Z: 0.,
        })?;
        if let Some(probe) = &self.probe {
            probe.lock_content_to_window(&self.compositor, &self.root, center)?;
        }
        let duration = windows::Foundation::TimeSpan {
            Duration: (motion.duration_ms * 10_000.) as i64,
        };
        let (x1, y1, x2, y2) = motion.easing;
        let easing = self
            .compositor
            .CreateCubicBezierEasingFunction(Vector2 { X: x1, Y: y1 }, Vector2 { X: x2, Y: y2 })?;
        if !motion.opacity.is_empty() {
            let animation = self.compositor.CreateScalarKeyFrameAnimation()?;
            animation.SetDuration(duration)?;
            for (index, &(at, value)) in motion.opacity.iter().enumerate() {
                if index == 0 {
                    animation.InsertKeyFrame(at, value)?;
                } else {
                    animation.InsertKeyFrameWithEasingFunction(at, value, &easing)?;
                }
            }
            self.root
                .StartAnimation(&HSTRING::from("Opacity"), &animation)?;
        }
        let vector = |(x, y, z): (f32, f32, f32)| Vector3 { X: x, Y: y, Z: z };
        for (property, frames) in [
            (
                "Scale",
                motion
                    .scale
                    .iter()
                    .map(|&(at, value)| (at, vector((value, value, 1.))))
                    .collect::<Vec<_>>(),
            ),
            (
                "Offset",
                motion
                    .offset
                    .iter()
                    .map(|&(at, (x, y))| (at, vector((x, y, 0.))))
                    .collect(),
            ),
        ] {
            if frames.is_empty() {
                continue;
            }
            let animation = self.compositor.CreateVector3KeyFrameAnimation()?;
            animation.SetDuration(duration)?;
            for (index, &(at, value)) in frames.iter().enumerate() {
                if index == 0 {
                    animation.InsertKeyFrame(at, value)?;
                } else {
                    animation.InsertKeyFrameWithEasingFunction(at, value, &easing)?;
                }
            }
            self.root
                .StartAnimation(&HSTRING::from(property), &animation)?;
        }
        Ok(())
    }

    pub(crate) fn hide(&mut self) -> windows::core::Result<()> {
        self.standing_by = false;
        if self.over.is_some() {
            // Nothing shows the glass: its owner's frames are not copied for it.
            crate::content_bridge::unregister(self.owner.0 as isize);
        }
        self.stop_capture()?;
        if let Some(system) = &mut self.system {
            system.set_spec(&MaterialSurfaceSpec::off())?;
        }
        self.hook.visible_underlay = false;
        self.place_underlay(false)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.owner, Some(owner_proc), MATERIAL_SUBCLASS_ID);
        }
        let _ = self.hide();
        self.subscription = None;
        self.probe = None;
        self.system = None;
        self.wallpaper = None;
        unsafe {
            let _ = DestroyWindow(self.underlay.0);
        }
        self.underlay.0 = HWND::default();
    }
}

/// The material this Windows can draw. Below build 28000 Custom Blur and Custom Glass cannot
/// capture the screen: Windows Blur stands in for them, so a tint chosen for a blur (Daylight's
/// milky glass) never lands on the sharp desktop.
pub(crate) fn available(material: Material) -> Material {
    match material {
        Material::Blur | Material::CustomGlass if !capture::custom_blur_supported() => {
            Material::Wallpaper
        }
        other => other,
    }
}

/// What carries a popup of `material` while it plays a warp: the blur, the glass and the
/// colour laid under the content (opacity in the fourth). Only the glass pass draws a surface and
/// its content warped as one, so every material is played by it: Custom Glass as the Theme sets
/// it, the others by a flat glass that looks like them (a blur, the veil of a system material; the
/// screen as it is where the material draws nothing), until the popup is in place and its own
/// material takes over. `None` where the pass cannot draw.
pub(crate) fn carrier(
    material: Material,
    blur_radius: f32,
    veil: SystemVeil,
    theme: GlassProbeSettings,
) -> Option<(f32, GlassProbeSettings, [f32; 4])> {
    if !capture::custom_blur_supported() || !loof_shell_native::glass_pass_working() {
        return None;
    }
    let flat = GlassProbeSettings {
        refraction: 0.,
        lens: loof_shell_native::material_surface::GlassLens {
            depth: 0.,
            dispersion: 0.,
            rim: 0.,
            dark_edge: 0.,
            inner_glow: 0.,
            inner_shade: 0.,
            ..loof_shell_native::material_surface::GlassLens::DEFAULT
        },
        neon: false,
        motion_enabled: false,
        motion_animated: false,
        ..GlassProbeSettings::DEFAULT
    };
    let ((red, green, blue), strength, _) = veil.controller_values();
    let veiled = |share: f32| {
        [
            f32::from(red) / 255.,
            f32::from(green) / 255.,
            f32::from(blue) / 255.,
            strength * share,
        ]
    };
    Some(match material {
        Material::CustomGlass => (blur_radius, theme, [0.; 4]),
        // Windy frosts a Custom Blur, and Rainy and Lightning fall on it.
        Material::Blur if theme.wind.is_on() || theme.weather.is_on() => (
            blur_radius,
            GlassProbeSettings {
                weather: theme.weather,
                ..GlassProbeSettings::frosted(blur_radius, theme.wind)
            },
            [0.; 4],
        ),
        Material::Blur => (blur_radius, flat, [0.; 4]),
        Material::Off | Material::Wallpaper => (0., flat, [0.; 4]),
        Material::Acrylic => (30., flat, veiled(1.)),
        Material::Thin => (18., flat, veiled(0.6)),
        // Mica takes no veil: Windows' own dark one, a tint that leaves little of what is behind.
        Material::Mica => (90., flat, MICA_TINT),
        Material::MicaAlt => (90., flat, MICA_ALT_TINT),
    })
}

/// What Windows lays over the blurred wallpaper for a dark Mica and a dark Mica Alt (its tints
/// `#202020` and `#0A0A0A`, at full luminosity): the glass that carries a popup of these materials
/// through a warp is tinted so.
const MICA_TINT: [f32; 4] = [32. / 255., 32. / 255., 32. / 255., 0.88];
const MICA_ALT_TINT: [f32; 4] = [10. / 255., 10. / 255., 10. / 255., 0.88];

/// The wind of the Effect Windy that blows over a surface: its settings where the Effect
/// applies (`loof_style::windy`), none without them or when Windows reduces motion.
pub(crate) fn wind_of(windy: Option<loof_style::windy::Windy>) -> loof_shell_native::wind::Wind {
    match windy {
        Some(windy) if !reduced_motion() => loof_shell_native::wind::Wind {
            intensity: windy.intensity,
            frequency: windy.frequency,
            variability: windy.variability,
        },
        _ => loof_shell_native::wind::Wind::OFF,
    }
}

/// The drops of Rainy and the flashes of Lightning over a surface, as the Effects that apply
/// there make them (`loof_style::weather`); clear when Windows reduces motion.
pub(crate) fn weather_of(weather: loof_style::weather::Weather) -> loof_style::weather::Weather {
    if reduced_motion() {
        loof_style::weather::Weather::CLEAR
    } else {
        weather
    }
}

/// The weather of Rainy and Lightning over a Bar or a Dock drawn with `style` (see [`weather_of`]).
pub(crate) fn weather_from_style(style: &Style) -> loof_style::weather::Weather {
    weather_of(loof_style::weather::Weather::from_style(style))
}

/// The wind of Windy over a Bar or a Dock drawn with `style` (see [`wind_of`]).
pub(crate) fn wind_from_style(style: &Style) -> loof_shell_native::wind::Wind {
    wind_of(loof_style::windy::Windy::from_style(style))
}

pub(crate) fn default_glass() -> GlassProbeSettings {
    GlassProbeSettings::DEFAULT
}

/// The ids a surface reads its Neon contours and Chromatic motion from. The Shell's own are the
/// default for the Bar and the popups; the Dock reads its own override, which defaults to the Shell's
/// value (`dock.background.neon.*`, `dock.background.chromatic-motion.*`).
pub(crate) struct GlassIds {
    neon_enabled: &'static str,
    neon_intensity: &'static str,
    neon_sensitivity: &'static str,
    neon_softness: &'static str,
    neon_separation: &'static str,
    neon_primary: &'static str,
    neon_secondary: &'static str,
    motion_enabled: &'static str,
    motion_patterns: &'static str,
    motion_target: &'static str,
    motion_amount: &'static str,
    motion_speed: &'static str,
    motion_frequency: &'static str,
    motion_intensity: &'static str,
    motion_scale: &'static str,
    motion_fluidity: &'static str,
    motion_mix: &'static str,
    motion_image_preservation: &'static str,
    motion_primary: &'static str,
    motion_secondary: &'static str,
}

const SHELL_GLASS: GlassIds = GlassIds {
    neon_enabled: loof_registry::ids::SHELL_NEON_ENABLED,
    neon_intensity: loof_registry::ids::SHELL_NEON_INTENSITY,
    neon_sensitivity: loof_registry::ids::SHELL_NEON_SENSITIVITY,
    neon_softness: loof_registry::ids::SHELL_NEON_SOFTNESS,
    neon_separation: loof_registry::ids::SHELL_NEON_SEPARATION,
    neon_primary: loof_registry::ids::SHELL_NEON_PRIMARY,
    neon_secondary: loof_registry::ids::SHELL_NEON_SECONDARY,
    motion_enabled: loof_registry::ids::SHELL_CHROMATIC_MOTION_ENABLED,
    motion_patterns: loof_registry::ids::SHELL_CHROMATIC_MOTION_PATTERN,
    motion_target: loof_registry::ids::SHELL_CHROMATIC_MOTION_TARGET,
    motion_amount: loof_registry::ids::SHELL_CHROMATIC_MOTION_AMOUNT,
    motion_speed: loof_registry::ids::SHELL_CHROMATIC_MOTION_SPEED,
    motion_frequency: loof_registry::ids::SHELL_CHROMATIC_MOTION_FREQUENCY,
    motion_intensity: loof_registry::ids::SHELL_CHROMATIC_MOTION_INTENSITY,
    motion_scale: loof_registry::ids::SHELL_CHROMATIC_MOTION_SCALE,
    motion_fluidity: loof_registry::ids::SHELL_CHROMATIC_MOTION_FLUIDITY,
    motion_mix: loof_registry::ids::SHELL_CHROMATIC_MOTION_MIX,
    motion_image_preservation: loof_registry::ids::SHELL_CHROMATIC_MOTION_IMAGE_PRESERVATION,
    motion_primary: loof_registry::ids::SHELL_CHROMATIC_MOTION_PRIMARY,
    motion_secondary: loof_registry::ids::SHELL_CHROMATIC_MOTION_SECONDARY,
};

const DOCK_GLASS: GlassIds = GlassIds {
    neon_enabled: loof_registry::ids::DOCK_BACKGROUND_NEON_ENABLED,
    neon_intensity: loof_registry::ids::DOCK_BACKGROUND_NEON_INTENSITY,
    neon_sensitivity: loof_registry::ids::DOCK_BACKGROUND_NEON_SENSITIVITY,
    neon_softness: loof_registry::ids::DOCK_BACKGROUND_NEON_SOFTNESS,
    neon_separation: loof_registry::ids::DOCK_BACKGROUND_NEON_SEPARATION,
    neon_primary: loof_registry::ids::DOCK_BACKGROUND_NEON_PRIMARY,
    neon_secondary: loof_registry::ids::DOCK_BACKGROUND_NEON_SECONDARY,
    motion_enabled: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_ENABLED,
    motion_patterns: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_PATTERN,
    motion_target: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_TARGET,
    motion_amount: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_AMOUNT,
    motion_speed: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_SPEED,
    motion_frequency: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_FREQUENCY,
    motion_intensity: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_INTENSITY,
    motion_scale: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_SCALE,
    motion_fluidity: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_FLUIDITY,
    motion_mix: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_MIX,
    motion_image_preservation:
        loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_IMAGE_PRESERVATION,
    motion_primary: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_PRIMARY,
    motion_secondary: loof_registry::ids::DOCK_BACKGROUND_CHROMATIC_MOTION_SECONDARY,
};

/// The glass recipe a Bar or a popup reads: the Shell's Custom Glass, Neon contours and Chromatic motion.
pub(crate) fn glass_from_style(style: &Style) -> GlassProbeSettings {
    glass_from_style_with(style, &SHELL_GLASS)
}

/// The glass recipe the Dock reads: the shared Custom Glass recipe of the Shell, and the Dock's own
/// Neon contours and Chromatic motion (each is the Shell's value until the Dock overrides it).
pub(crate) fn dock_glass_from_style(style: &Style) -> GlassProbeSettings {
    glass_from_style_with(style, &DOCK_GLASS)
}

fn glass_from_style_with(style: &Style, ids: &GlassIds) -> GlassProbeSettings {
    let mut glass = default_glass();
    // `Style` is indexed by canonical id; the shared `Reader` records the
    // ids read in tests, for the "declared ⇔ read" test.
    let read = crate::style_reader::Reader::new(style);
    let number = |id: &str, fallback: f32| read.number(id, fallback);
    let length = |id: &str, fallback: f32| read.length(id, fallback);
    let color = |id: &str, fallback: [f32; 3]| {
        let rgba = read.color(
            id,
            loof_style::Rgba::new(fallback[0], fallback[1], fallback[2], 1.),
        );
        [rgba.r, rgba.g, rgba.b]
    };
    glass.refraction = number(
        loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_REFRACTION,
        glass.refraction,
    );
    glass.neon = number(ids.neon_enabled, 0.) >= 0.5;
    glass.neon_intensity = number(ids.neon_intensity, glass.neon_intensity);
    glass.neon_sensitivity = number(ids.neon_sensitivity, glass.neon_sensitivity);
    glass.neon_softness = length(ids.neon_softness, glass.neon_softness);
    glass.neon_separation = length(ids.neon_separation, glass.neon_separation);
    glass.neon_primary = color(ids.neon_primary, glass.neon_primary);
    glass.neon_secondary = color(ids.neon_secondary, glass.neon_secondary);
    glass.motion_enabled = number(ids.motion_enabled, 0.) >= 0.5;
    glass.motion_animated = glass.motion_enabled && !reduced_motion();
    let patterns = read.glass_motion_patterns(
        ids.motion_patterns,
        GlassMotionPatterns::only(GlassMotionPattern::Orbit),
    );
    glass.motion_patterns = if patterns.is_empty() {
        MotionPatterns::only(MotionPattern::Orbit)
    } else {
        patterns
            .iter()
            .map(|pattern| match pattern {
                GlassMotionPattern::Drift => MotionPattern::Drift,
                GlassMotionPattern::Orbit => MotionPattern::Orbit,
                GlassMotionPattern::Flow => MotionPattern::Flow,
                GlassMotionPattern::Random => MotionPattern::Random,
                GlassMotionPattern::Zap => MotionPattern::Zap,
                GlassMotionPattern::Depth => MotionPattern::Depth,
                GlassMotionPattern::Flicker => MotionPattern::Flicker,
                GlassMotionPattern::Lightning => MotionPattern::Lightning,
            })
            .collect()
    };
    glass.motion_target = match read.glass_motion_target(ids.motion_target, GlassMotionTarget::Both)
    {
        GlassMotionTarget::Background => MotionTarget::Background,
        GlassMotionTarget::Neon => MotionTarget::Neon,
        GlassMotionTarget::Both => MotionTarget::Both,
    };
    glass.motion_amount = length(ids.motion_amount, glass.motion_amount);
    glass.motion_speed = number(ids.motion_speed, glass.motion_speed);
    glass.motion_frequency = number(ids.motion_frequency, glass.motion_frequency);
    glass.motion_intensity = number(ids.motion_intensity, glass.motion_intensity);
    glass.motion_scale = number(ids.motion_scale, glass.motion_scale * 100.) / 100.;
    glass.motion_fluidity = number(ids.motion_fluidity, glass.motion_fluidity * 100.) / 100.;
    glass.motion_mix = number(ids.motion_mix, glass.motion_mix * 100.) / 100.;
    glass.motion_image_preservation = number(
        ids.motion_image_preservation,
        glass.motion_image_preservation * 100.,
    ) / 100.;
    glass.motion_primary = color(ids.motion_primary, glass.motion_primary);
    glass.motion_secondary = color(ids.motion_secondary, glass.motion_secondary);
    // The native contract refuses a whole spec out of range; an excessive user setting
    // must stay local to the slider concerned.
    let bounded = |value: f32, fallback: f32, min: f32, max: f32| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            fallback
        }
    };
    let defaults = default_glass();
    glass.refraction = bounded(glass.refraction, defaults.refraction, 0., 60.);
    glass.lens.depth = bounded(
        length(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_DEPTH,
            defaults.lens.depth,
        ),
        defaults.lens.depth,
        0.0,
        60.0,
    );
    glass.lens.curve = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_CURVE,
            defaults.lens.curve,
        ),
        defaults.lens.curve,
        0.0,
        1.0,
    );
    glass.lens.outer_ring = bounded(
        length(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_OUTER_RING,
            defaults.lens.outer_ring,
        ),
        defaults.lens.outer_ring,
        0.0,
        20.0,
    );
    glass.lens.dispersion = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_DISPERSION,
            defaults.lens.dispersion,
        ),
        defaults.lens.dispersion,
        0.0,
        1.0,
    );
    glass.lens.magnify = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_MAGNIFY,
            defaults.lens.magnify,
        ),
        defaults.lens.magnify,
        1.0,
        2.0,
    );
    // The Theme gives it in percent.
    glass.lens.thickness = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_THICKNESS,
            defaults.lens.thickness * 100.,
        ),
        defaults.lens.thickness * 100.,
        0.0,
        50.0,
    ) / 100.;
    glass.lens.saturation = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_SATURATION,
            defaults.lens.saturation,
        ),
        defaults.lens.saturation,
        0.0,
        2.0,
    );
    glass.lens.light_floor = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_LIGHT_FLOOR,
            defaults.lens.light_floor,
        ),
        defaults.lens.light_floor,
        0.0,
        1.0,
    );
    glass.lens.rim = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_RIM,
            defaults.lens.rim,
        ),
        defaults.lens.rim,
        0.0,
        1.0,
    );
    glass.lens.rim_width = bounded(
        length(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_RIM_WIDTH,
            defaults.lens.rim_width,
        ),
        defaults.lens.rim_width,
        0.5,
        6.0,
    );
    glass.lens.dark_edge = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_DARK_EDGE,
            defaults.lens.dark_edge,
        ),
        defaults.lens.dark_edge,
        0.0,
        1.0,
    );
    glass.lens.light_spill = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_LIGHT_SPILL,
            defaults.lens.light_spill,
        ),
        defaults.lens.light_spill,
        0.0,
        1.0,
    );
    glass.lens.inner_glow = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_INNER_GLOW,
            defaults.lens.inner_glow,
        ),
        defaults.lens.inner_glow,
        0.0,
        1.0,
    );
    glass.lens.inner_shade = bounded(
        number(
            loof_registry::ids::SHELL_BACKGROUND_CUSTOM_GLASS_INNER_SHADE,
            defaults.lens.inner_shade,
        ),
        defaults.lens.inner_shade,
        0.0,
        1.0,
    );
    glass.neon_intensity = bounded(glass.neon_intensity, defaults.neon_intensity, 0., 2.);
    glass.neon_sensitivity = bounded(glass.neon_sensitivity, defaults.neon_sensitivity, 0., 2.);
    glass.neon_softness = bounded(glass.neon_softness, defaults.neon_softness, 0., 5.);
    glass.neon_separation = bounded(glass.neon_separation, defaults.neon_separation, 0., 8.);
    glass.motion_amount = bounded(glass.motion_amount, defaults.motion_amount, 0., 40.);
    glass.motion_speed = bounded(glass.motion_speed, defaults.motion_speed, 0., 5.);
    glass.motion_frequency = bounded(glass.motion_frequency, defaults.motion_frequency, 0., 1.);
    glass.motion_intensity = bounded(glass.motion_intensity, defaults.motion_intensity, 0., 2.);
    glass.motion_scale = bounded(glass.motion_scale, defaults.motion_scale, 0., 1.);
    glass.motion_fluidity = bounded(glass.motion_fluidity, defaults.motion_fluidity, 0., 1.);
    glass.motion_mix = bounded(glass.motion_mix, defaults.motion_mix, 0., 1.);
    glass.motion_image_preservation = bounded(
        glass.motion_image_preservation,
        defaults.motion_image_preservation,
        0.,
        1.,
    );
    glass
}

/// Windows "Effets d'animation" setting turned off: the equivalent of `prefers-reduced-motion:
/// reduce`.
/// Whether a system material stays hidden: cloaked, or under a plate less than half faded in. Its
/// windows cannot take an opacity, so it shows at once at the middle of the fade.
fn system_veiled(cloaked: bool, opacity: f32) -> bool {
    cloaked || opacity < 0.5
}

pub(crate) fn reduced_motion() -> bool {
    let mut enabled = BOOL::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && !enabled.as_bool()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_style::{Origin, Resolved, Rgba, Value};

    /// The wallpaper under a capsule with a hill: a geometric clip along the outline of the
    /// first capsule, the others kept rounded, and the rounded rectangle clip again when it is flat.
    /// It makes a compositor but no window and shows nothing, so the composed result is not seen: what
    /// is proved is the clip Composition is given, the number of times it is rebuilt along a sweep and
    /// what that costs. `LOOF_WALLPAPER_CLIP_OUT=<folder>` writes the polygons it was given as pictures.
    #[test]
    #[ignore = "makes a Windows Composition compositor on the thread (no window)"]
    fn the_wallpaper_is_clipped_along_the_hill_and_rebuilt_only_when_it_moves() {
        use loof_shell_native::composition_path::geometry_requests;
        use std::time::Instant;
        use windows::UI::Composition::{CompositionGeometricClip, RectangleClip};

        let _queue = dispatcher_queue().expect("a dispatcher queue");
        let compositor = Compositor::new().expect("a compositor");
        let root = compositor.CreateContainerVisual().expect("a root");
        let mut wallpaper = Wallpaper::new(&compositor, &root).expect("the wallpaper brush");
        let capsule = |left: f32, width: f32| GlassGeometry {
            left,
            top: 120.0,
            right: left + width,
            bottom: 160.0,
            radius_top_left: 20.0,
            radius_top_right: 20.0,
            radius_bottom_right: 20.0,
            radius_bottom_left: 20.0,
        };
        let regions = [
            capsule(400.0, 628.0),
            capsule(40.0, 200.0),
            capsule(1300.0, 200.0),
        ];
        let bump = |centre: f32, peak: f32| Hill {
            edge: crate::material_geometry::HillEdge::Top,
            heights: (0..316)
                .map(|index| peak * (-((index as f32 - centre) / 24.0).powi(2)).exp())
                .collect(),
            body: None,
        };

        // Flat: the clip it always had.
        wallpaper
            .set_shape(&compositor, &regions, None)
            .expect("flat");
        assert!(
            wallpaper
                .visual
                .Clip()
                .unwrap()
                .cast::<RectangleClip>()
                .is_ok()
        );
        let before = geometry_requests();

        // Raised: a geometric clip, and the visual reaches the top of the hill.
        wallpaper
            .set_shape(&compositor, &regions, Some(&bump(150.0, 35.0)))
            .expect("raised");
        let clip = wallpaper.visual.Clip().unwrap();
        assert!(
            clip.cast::<CompositionGeometricClip>().is_ok(),
            "not a geometric clip"
        );
        let offset = wallpaper.visual.Offset().unwrap();
        assert!(
            offset.Y < 120.0 - 35.0,
            "the visual stops at {} under the hill",
            offset.Y
        );
        assert_eq!(wallpaper.polygons.len(), 3, "a polygon for each capsule");
        let asked = geometry_requests() - before;
        eprintln!("Composition asked for {asked} geometries after the first clip");

        // The same hill again: nothing is rebuilt.
        let polygons = wallpaper.applied.clone();
        wallpaper
            .set_shape(&compositor, &regions, Some(&bump(150.0, 35.0)))
            .expect("same");
        assert_eq!(wallpaper.applied, polygons);
        assert_eq!(
            geometry_requests() - before,
            asked,
            "the same hill rebuilt the clip"
        );

        // A sweep of the hill along the capsule, 2 px of the row at a time.
        let (mut rebuilt, mut spent) = (0, std::time::Duration::ZERO);
        let mut last = wallpaper.applied.clone();
        let steps = 150;
        for step in 0..steps {
            let hill = bump(20.0 + step as f32 * 2.0, 35.0);
            let started = Instant::now();
            wallpaper
                .set_shape(&compositor, &regions, Some(&hill))
                .expect("sweep");
            let took = started.elapsed();
            if wallpaper.applied != last {
                rebuilt += 1;
                spent += took;
                last = wallpaper.applied.clone();
            }
        }
        eprintln!(
            "sweep: {steps} positions, {rebuilt} clips rebuilt, {:?} each (debug build); \
             Composition has asked for {} geometries in all",
            spent / rebuilt.max(1),
            geometry_requests() - before
        );

        // Flat again: back to the rounded rectangle clip, nothing kept raised.
        wallpaper
            .set_shape(&compositor, &regions, None)
            .expect("flat again");
        assert!(
            wallpaper
                .visual
                .Clip()
                .unwrap()
                .cast::<RectangleClip>()
                .is_ok()
        );

        if let Some(folder) = std::env::var_os("LOOF_WALLPAPER_CLIP_OUT") {
            let folder = std::path::PathBuf::from(folder);
            std::fs::create_dir_all(&folder).expect("output folder");
            wallpaper
                .set_shape(&compositor, &regions, Some(&bump(150.0, 35.0)))
                .expect("raised for the picture");
            let origin = wallpaper.visual.Offset().unwrap();
            let size = wallpaper.visual.Size().unwrap();
            let (width, height) = (size.X as usize, size.Y as usize);
            // 4x4 samples a pixel: the clip is anti-aliased, a coverage shows it.
            let mut rgba = vec![255u8; width * height * 4];
            for y in 0..height {
                for x in 0..width {
                    let mut hits = 0;
                    for sy in 0..4 {
                        for sx in 0..4 {
                            let p = (
                                x as f32 + (sx as f32 + 0.5) / 4.0,
                                y as f32 + (sy as f32 + 0.5) / 4.0,
                            );
                            let inside = wallpaper.polygons.iter().any(|polygon| {
                                let mut inside = false;
                                for (index, a) in polygon.iter().enumerate() {
                                    let b = polygon[(index + 1) % polygon.len()];
                                    if (a.1 > p.1) != (b.1 > p.1)
                                        && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0)
                                    {
                                        inside = !inside;
                                    }
                                }
                                inside
                            });
                            hits += usize::from(inside);
                        }
                    }
                    let at = (y * width + x) * 4;
                    let value = 235 - (hits * 175 / 16) as u8;
                    rgba[at..at + 3].copy_from_slice(&[value, value, value + 10]);
                }
            }
            let file = std::fs::File::create(folder.join("wallpaper-clip.png")).expect("picture");
            let mut encoder =
                png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .expect("png header")
                .write_image_data(&rgba)
                .expect("png data");
            eprintln!("visual at {origin:?}, {size:?}");
        }
    }

    #[test]
    fn a_system_material_shows_from_half_the_fade_and_never_cloaked() {
        assert!(system_veiled(true, 1.));
        assert!(system_veiled(false, 0.));
        assert!(system_veiled(false, 0.49));
        assert!(!system_veiled(false, 0.5));
        assert!(!system_veiled(false, 1.));
    }

    fn wanted(shown: bool) -> Placement {
        Placement {
            shown,
            rect: RECT {
                left: 10,
                top: 20,
                right: 310,
                bottom: 70,
            },
        }
    }

    /// A frame that changes nothing sends no `SetWindowPos` to the background window.
    #[test]
    fn a_background_window_already_in_place_is_left_alone() {
        let place = wanted(true);
        assert!(settled(true, Some(place.rect), &place, || true));
    }

    #[test]
    fn a_background_window_that_moved_or_slipped_down_the_z_order_is_placed_again() {
        let place = wanted(true);
        let moved = RECT {
            left: 11,
            ..place.rect
        };
        assert!(!settled(true, Some(moved), &place, || true));
        assert!(!settled(true, Some(place.rect), &place, || false));
        assert!(!settled(true, None, &place, || true));
    }

    /// Windows of the class `STATIC`, never shown: the Z-order of hidden windows is what the test
    /// reads and sets.
    fn hidden_windows<const N: usize>() -> [HWND; N] {
        std::array::from_fn(|_| unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("gloof z-order test"),
                WS_POPUP,
                -32_000,
                -32_000,
                10,
                10,
                None,
                None,
                None,
                None,
            )
            .expect("a hidden window")
        })
    }

    /// The glass stands right over its owner, and finds its place again when the owner is
    /// raised over it; behind is still what it was.
    #[test]
    #[ignore = "the Z-order is shared with the windows of the other tests of the process: run it alone"]
    fn a_background_window_goes_right_over_its_owner_and_comes_back_after_a_raise() {
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_BOTTOM, HWND_TOP, SWP_NOMOVE, SWP_NOSIZE,
        };
        let [owner, other, underlay] = hidden_windows::<3>();
        let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        // SAFETY: windows of this thread, hidden, destroyed at the end.
        unsafe {
            SetWindowPos(other, Some(HWND_TOP), 0, 0, 0, 0, flags).unwrap();
            SetWindowPos(owner, Some(HWND_TOP), 0, 0, 0, 0, flags).unwrap();
            // The glass starts at the bottom, behind the owner.
            SetWindowPos(underlay, Some(HWND_BOTTOM), 0, 0, 0, 0, flags).unwrap();
            // Other tests of the process create windows at the same time: the test reads the rank in
            // the Z-order (windows above), not the neighbours.
            let rank = |hwnd: HWND| {
                use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDPREV, GetWindow};
                let (mut count, mut next) = (0, hwnd);
                while let Ok(previous) = GetWindow(next, GW_HWNDPREV) {
                    count += 1;
                    next = previous;
                }
                count
            };
            assert!(rank(underlay) > rank(owner));
            SetWindowPos(underlay, Some(above_owner(owner)), 0, 0, 0, 0, flags).unwrap();
            assert!(rank(underlay) < rank(owner));
            // Raised over the glass, the owner is over it: it has to be placed again. Not by
            // `HWND_TOP`: Windows does not raise a window of a process in the background that far.
            SetWindowPos(owner, Some(above_owner(underlay)), 0, 0, 0, 0, flags).unwrap();
            assert!(rank(underlay) > rank(owner));
            SetWindowPos(underlay, Some(above_owner(owner)), 0, 0, 0, 0, flags).unwrap();
            assert!(rank(underlay) < rank(owner));
            for window in [owner, other, underlay] {
                let _ = DestroyWindow(window);
            }
        }
    }

    #[test]
    fn a_background_window_is_shown_or_hidden_when_asked() {
        assert!(!settled(
            false,
            Some(wanted(true).rect),
            &wanted(true),
            || true
        ));
        assert!(!settled(
            true,
            Some(wanted(false).rect),
            &wanted(false),
            || true
        ));
        // Hidden and to stay hidden, at the owner's bounds: the Z-order is not even read.
        assert!(settled(
            false,
            Some(wanted(false).rect),
            &wanted(false),
            || panic!("no Z-order walk for a hidden window")
        ));
    }

    /// A popup prepares its material hidden, and the render takes the size of the background
    /// window then. Hidden at the bounds of the previous opening, it is placed again.
    #[test]
    fn a_hidden_background_window_follows_the_owner_bounds() {
        let place = wanted(false);
        let previous = RECT {
            right: 110,
            bottom: 40,
            ..place.rect
        };
        assert!(!settled(false, Some(previous), &place, || panic!(
            "no Z-order walk for a hidden window"
        )));
        assert!(!settled(false, None, &place, || true));
    }

    /// The Z-order is read last: a window shown at other bounds is placed without walking it.
    #[test]
    fn the_z_order_is_read_only_when_the_rest_already_matches() {
        let place = wanted(true);
        let moved = RECT {
            top: 0,
            ..place.rect
        };
        assert!(!settled(true, Some(moved), &place, || panic!(
            "no Z-order walk for a window that moved"
        )));
    }

    #[test]
    fn custom_glass_style_reaches_native_probe() {
        let values = [
            ("--shell-custom-glass-refraction", Value::Number(7.)),
            ("--shell-custom-glass-neon-enabled", Value::Number(1.)),
            (
                "--shell-custom-glass-neon-primary",
                Value::Color(Rgba::new(0.2, 0.4, 0.6, 1.)),
            ),
            ("--shell-custom-glass-motion-enabled", Value::Number(1.)),
            (
                "--shell-custom-glass-motion-pattern",
                Value::GlassMotionPattern(
                    GlassMotionPatterns::only(GlassMotionPattern::Flow)
                        .with(GlassMotionPattern::Depth),
                ),
            ),
            (
                "--shell-custom-glass-motion-target",
                Value::GlassMotionTarget(GlassMotionTarget::Neon),
            ),
            ("--shell-custom-glass-motion-scale", Value::Number(25.)),
        ];
        // `Style` is indexed by canonical id: translates each inherited CSS
        // name via `Registry::by_alias`, as `css::extract` + `resolve()` would.
        let registry = loof_registry::Registry;
        let style = Style {
            values: values
                .into_iter()
                .map(|(name, value)| {
                    let id = registry
                        .by_alias(name)
                        .unwrap_or_else(|| panic!("unknown alias: {name}"))
                        .id;
                    (
                        id.to_owned(),
                        Resolved {
                            value,
                            origin: Origin::Theme,
                        },
                    )
                })
                .collect(),
            issues: Vec::new(),
        };
        let glass = glass_from_style(&style);
        assert_eq!(glass.refraction, 7.);
        assert!(glass.neon);
        assert_eq!(glass.neon_primary, [0.2, 0.4, 0.6]);
        assert!(glass.motion_enabled);
        assert_eq!(
            glass.motion_patterns,
            MotionPatterns::only(MotionPattern::Flow).with(MotionPattern::Depth)
        );
        assert_eq!(glass.motion_target, MotionTarget::Neon);
        assert_eq!(glass.motion_scale, 0.25);
    }

    /// A Dock `Style` resolved the way the core resolves it: the registry's defaults, then a Theme layer
    /// holding `(css name or id, raw value)` declarations.
    fn dock_style(theme: &[(&str, &str)]) -> Style {
        let tokens = loof_style::dock::tokens();
        let layers = [
            loof_style::derive::registry_layer(tokens),
            loof_style::Layer {
                origin: Origin::Theme,
                declarations: theme
                    .iter()
                    .map(|(name, raw)| loof_style::Declaration {
                        name: (*name).to_owned(),
                        raw: (*raw).to_owned(),
                    })
                    .collect(),
            },
        ];
        loof_style::resolve(tokens, &layers)
    }

    /// With no Dock override, the Dock reads the Shell's Neon contours and Chromatic
    /// motion: the Dock draws what it drew before the override existed.
    #[test]
    fn the_dock_glass_is_the_shell_glass_until_the_dock_overrides_it() {
        let theme = [
            ("--shell-custom-glass-refraction", "7"),
            ("--shell-custom-glass-neon-enabled", "1"),
            ("--shell-custom-glass-neon-intensity", "1.6"),
            ("--shell-custom-glass-neon-primary", "#336699"),
            ("--shell-custom-glass-motion-enabled", "1"),
            ("--shell-custom-glass-motion-pattern", "flow,depth"),
            ("--shell-custom-glass-motion-target", "neon"),
            ("--shell-custom-glass-motion-speed", "2"),
            ("--shell-custom-glass-motion-scale", "25"),
        ];
        let style = dock_style(&theme);
        let dock = dock_glass_from_style(&style);
        let shell = glass_from_style(&style);
        // The Shell's ids are not in the Dock slice any more, only reachable through the Dock's own
        // defaults: what the Dock reads is the Shell's value all the same.
        assert!(dock.neon);
        assert_eq!(dock.neon_intensity, 1.6);
        assert!(dock.motion_enabled);
        assert_eq!(
            dock.motion_patterns,
            MotionPatterns::only(MotionPattern::Flow).with(MotionPattern::Depth)
        );
        assert_eq!(dock.motion_target, MotionTarget::Neon);
        assert_eq!(dock.motion_speed, 2.);
        assert_eq!(dock.motion_scale, 0.25);
        assert_eq!(dock.refraction, 7.);
        assert_eq!(dock.neon_primary, [0.2, 0.4, 0.6]);
        // The Shell's reader finds nothing of the Shell's neon in a Dock slice: it falls back to its
        // defaults, which is why the Dock never uses it.
        assert!(!shell.neon);
    }

    #[test]
    fn a_dock_override_changes_the_dock_glass_alone() {
        let style = dock_style(&[
            ("--shell-custom-glass-neon-enabled", "1"),
            ("--shell-custom-glass-neon-intensity", "1.6"),
            ("--shell-custom-glass-motion-enabled", "1"),
            ("--shell-custom-glass-motion-speed", "2"),
            ("dock.background.neon.intensity", "0.4"),
            ("dock.background.neon.enabled", "0"),
            ("dock.background.chromatic-motion.speed", "0.5"),
            ("dock.background.chromatic-motion.target", "background"),
        ]);
        let dock = dock_glass_from_style(&style);
        assert!(
            !dock.neon,
            "the Dock turned Neon off while the Shell has it on"
        );
        assert_eq!(dock.neon_intensity, 0.4);
        assert!(dock.motion_enabled, "not overridden: the Shell's value");
        assert_eq!(dock.motion_speed, 0.5);
        assert_eq!(dock.motion_target, MotionTarget::Background);
        // A Bar slice resolved from the same Theme keeps the Shell's values.
        let tokens = loof_style::bar::tokens();
        let layers = [
            loof_style::derive::registry_layer(tokens),
            loof_style::Layer {
                origin: Origin::Theme,
                declarations: [
                    ("--shell-custom-glass-neon-enabled", "1"),
                    ("--shell-custom-glass-neon-intensity", "1.6"),
                    ("dock.background.neon.intensity", "0.4"),
                ]
                .iter()
                .map(|(name, raw)| loof_style::Declaration {
                    name: (*name).to_owned(),
                    raw: (*raw).to_owned(),
                })
                .collect(),
            },
        ];
        let bar = glass_from_style(&loof_style::resolve(tokens, &layers));
        assert!(bar.neon);
        assert_eq!(bar.neon_intensity, 1.6);
    }

    /// A Dock capsule during its wave: 406 to 446 pixels wide, one swell a second, 67 high give or
    /// take 0.4, centered in a window 900 wide, at 185 shapes a second.
    fn wave_capsule(frame: usize) -> GlassGeometry {
        let t = frame as f32 / 185.;
        let swell = 0.5 - 0.5 * (std::f32::consts::TAU * t).cos();
        let width = 406. + 40. * swell + 0.3 * (t * 17.3).sin();
        let height = 67. + 0.4 * (std::f32::consts::TAU * 0.7 * t).sin();
        let (left, top) = ((900. - width) / 2., 140. - 8. - height);
        GlassGeometry {
            left,
            top,
            right: left + width,
            bottom: top + height,
            radius_top_left: 20.,
            radius_top_right: 20.,
            radius_bottom_right: 20.,
            radius_bottom_left: 20.,
        }
    }

    #[test]
    fn a_shape_that_moves_by_a_fraction_of_a_pixel_keeps_the_region_of_its_window() {
        let shape = wave_capsule(0);
        let nudged = GlassGeometry {
            left: shape.left + 0.1,
            right: shape.right + 0.1,
            bottom: shape.bottom - 0.1,
            ..shape
        };
        assert_ne!(shape, nudged);
        assert_eq!(pixel_region(&shape), pixel_region(&nudged));
        let moved = GlassGeometry {
            right: shape.right + 1.,
            ..shape
        };
        assert_ne!(pixel_region(&shape), pixel_region(&moved));
    }

    /// During the wave the shape changes on every frame, its region in whole pixels on a fraction
    /// of them only: the frames that still call `SetWindowRgn`.
    #[test]
    fn a_dock_wave_sets_its_window_region_only_when_it_changes_in_whole_pixels() {
        const FRAMES: usize = 1200;
        let (mut exact, mut whole) = (0, 0);
        for frame in 1..FRAMES {
            let (before, now) = (wave_capsule(frame - 1), wave_capsule(frame));
            exact += usize::from(before != now);
            whole += usize::from(pixel_region(&before) != pixel_region(&now));
        }
        assert_eq!(exact, FRAMES - 1, "the shape moves on every frame");
        assert!(whole > 0);
        // 260 regions for 1199 shapes: the whole pixels change on fewer than one frame in three.
        assert!(whole * 3 < exact, "{whole} regions for {exact} shapes");
    }
}
