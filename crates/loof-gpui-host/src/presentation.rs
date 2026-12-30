//! Presentation provider of the surfaces. The maintained bridge removes GPUI's implicit
//! DirectComposition presentation: each window gets one from the host, through the
//! `gpui::loof_presentation` factory, registered on the UI thread before the first window.
//!
//! First provider: GPUI's original DirectComposition tree (HWND target, a visual whose
//! swap chain is the content). The native material will come through the bridge's composition
//! provider, on this same entry point.
//!
//! Cycle as seen from the renderer: `Attach` at creation, then `BeforeResize` → `Attach` at each
//! resize. An HWND accepts only one DirectComposition target: the tree is created once
//! and only the visual's content changes from one attach to the next.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gpui::loof_input_scene::InputScene;
use gpui::loof_presentation::{
    self as presentation, Error, Event, Host, Registration, RendererGeneration, Result,
    SceneSample, Stage, SwapChain, WindowId,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDesktopDevice, IDCompositionTarget,
    IDCompositionVisual2,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::core::{IUnknown, Interface};

/// DirectComposition tree of a window, created at the first attach.
struct Tree {
    device: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual2,
}

struct Surface {
    hwnd: HWND,
    tree: RefCell<Option<Tree>>,
    chain: RefCell<Option<IDXGISwapChain1>>,
    /// Hit areas of the presented frame: decides the click-through.
    input: RefCell<Option<Rc<InputScene>>>,
    /// The copy of the frame for a glass drawn over it, when one wants it.
    bridge: RefCell<crate::content_bridge::Bridge>,
    /// The visual of the tree is hidden: a glass over the window shows its content.
    hidden: std::cell::Cell<bool>,
}

thread_local! {
    static SURFACES: RefCell<HashMap<isize, Weak<Surface>>> = RefCell::new(HashMap::new());
}

/// The swap chain of a window while it is attached: the tests of the content bridge copy from it.
#[cfg(test)]
pub(crate) fn chain_of(hwnd: isize) -> Option<IDXGISwapChain1> {
    let surface = SURFACES.with_borrow(|surfaces| surfaces.get(&hwnd).and_then(Weak::upgrade))?;
    surface.chain.borrow().clone()
}

/// The Direct3D device of the renderer, read from a window that is attached: GPUI draws all its
/// windows on one device. `None` before the first window draws.
pub fn device() -> Option<windows::Win32::Graphics::Direct3D11::ID3D11Device> {
    use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
    SURFACES.with_borrow(|surfaces| {
        surfaces
            .values()
            .filter_map(Weak::upgrade)
            .find_map(|surface| {
                let chain = surface.chain.borrow().clone()?;
                // SAFETY: state reads of a swap chain this thread owns.
                unsafe {
                    chain
                        .GetBuffer::<ID3D11Texture2D>(0)
                        .and_then(|buffer| buffer.GetDevice())
                }
                .ok()
            })
    })
}

/// Hit scene of the last presented frame of a window, as long as it is attached.
pub fn current_input(hwnd: isize) -> Option<Rc<InputScene>> {
    let surface = SURFACES.with_borrow(|surfaces| surfaces.get(&hwnd).and_then(Weak::upgrade))?;
    if surface.chain.borrow().is_none() {
        return None;
    }
    surface.input.borrow().clone()
}

/// Why the device of `chain` was removed, as `GetDeviceRemovedReason` gives it: `S_OK` while it
/// lives, `DXGI_ERROR_DEVICE_HUNG`, `_REMOVED`, `_RESET` or `DRIVER_INTERNAL_ERROR` once lost.
fn removed_reason(chain: &IDXGISwapChain1) -> windows::core::Result<u32> {
    use windows::Win32::Graphics::Direct3D11::ID3D11Device;
    // SAFETY: state reads of a swap chain this thread owns.
    let device: ID3D11Device = unsafe { chain.GetDevice()? };
    // SAFETY: a call any device answers, lost or not.
    Ok(match unsafe { device.GetDeviceRemovedReason() } {
        Ok(()) => 0,
        Err(reason) => reason.code().0 as u32,
    })
}

fn failed(stage: Stage) -> impl Fn(windows::core::Error) -> Error {
    move |error| {
        eprintln!("[loof-gpui-host] presentation {stage:?}: {error}");
        Error {
            stage,
            code: error.code().0,
        }
    }
}

impl Surface {
    fn tree(&self) -> Result<std::cell::RefMut<'_, Tree>> {
        let mut slot = self.tree.borrow_mut();
        if slot.is_none() {
            // SAFETY: DirectComposition calls on the thread that owns the HWND.
            let tree = unsafe {
                let device: IDCompositionDesktopDevice =
                    DCompositionCreateDevice2(None).map_err(failed(Stage::Attach))?;
                let target = device
                    .CreateTargetForHwnd(self.hwnd, true)
                    .map_err(failed(Stage::Attach))?;
                let visual = device.CreateVisual().map_err(failed(Stage::Attach))?;
                target.SetRoot(&visual).map_err(failed(Stage::Attach))?;
                Tree {
                    device,
                    _target: target,
                    visual,
                }
            };
            *slot = Some(tree);
        }
        Ok(std::cell::RefMut::map(slot, |slot| {
            slot.as_mut().expect("tree created above")
        }))
    }

    fn attach(&self, chain: SwapChain) -> Result<()> {
        // ABI boundary: GPUI transfers an IDXGISwapChain1 reference, owned here by from_raw.
        // SAFETY: valid COM pointer transferred only once, consumed on the UI thread.
        let chain = unsafe { IDXGISwapChain1::from_raw(chain.into_owned_abi()) };
        let tree = self.tree()?;
        // SAFETY: DirectComposition objects and swap chain owned by this thread.
        unsafe {
            tree.visual
                .SetContent(&chain)
                .map_err(failed(Stage::Attach))?;
            tree.device.Commit().map_err(failed(Stage::Attach))?;
        }
        *self.chain.borrow_mut() = Some(chain);
        Ok(())
    }

    /// Hides the window's own picture, or shows it again, as the content bridge asks. Done
    /// right before a present, so that the change lands with the frame that was drawn for it.
    fn follow_hidden(&self) {
        let wanted = crate::content_bridge::own_picture_hidden(self.hwnd.0 as isize);
        if wanted == self.hidden.get() {
            return;
        }
        let Some(tree) = self.tree.borrow().as_ref().map(|tree| {
            (
                tree.visual
                    .cast::<windows::Win32::Graphics::DirectComposition::IDCompositionVisual3>(),
                tree.device.clone(),
            )
        }) else {
            return;
        };
        let (Ok(visual), device) = tree else {
            return;
        };
        // SAFETY: DirectComposition objects owned by this thread.
        let done = unsafe { visual.SetVisible(!wanted).and_then(|()| device.Commit()) };
        match done {
            Ok(()) => self.hidden.set(wanted),
            Err(error) => eprintln!("[loof-gpui-host] window picture not hidden ({error})"),
        }
    }

    /// Records the loss of the device this window was drawn on, with the cause Direct3D gives: a
    /// driver update or reset, a hung or faulting GPU, sleep. Read from the swap chain
    /// still held, before it goes back to the renderer.
    fn report_loss(&self) {
        let reason = self.chain.borrow().as_ref().map(removed_reason);
        let reason = match reason {
            Some(Ok(code)) => format!("{code:#010x}"),
            Some(Err(error)) => format!("unreadable: {error}"),
            None => "no swap chain held".to_owned(),
        };
        eprintln!(
            "[loof-gpui-host] graphics device lost for window {:#x}: {reason}",
            self.hwnd.0 as isize
        );
        crate::incidents::record(
            "ui_host_renderer_lost",
            serde_json::json!({
                "hwnd": format!("{:#x}", self.hwnd.0 as isize),
                "reason": reason,
            }),
        );
    }

    /// Gives the swap chain back to the renderer (resize, loss or shutdown).
    fn detach(&self) -> Result<()> {
        self.chain.borrow_mut().take();
        if let Some(tree) = self.tree.borrow().as_ref() {
            // SAFETY: DirectComposition objects owned by this thread.
            unsafe {
                tree.visual
                    .SetContent(None::<&IUnknown>)
                    .map_err(failed(Stage::Detach))?;
                tree.device.Commit().map_err(failed(Stage::Detach))?;
            }
        }
        Ok(())
    }
}

impl Host for Surface {
    fn present_input(
        &self,
        _generation: RendererGeneration,
        _scene: Option<SceneSample>,
        input: Option<Rc<InputScene>>,
    ) -> Result<bool> {
        if input.is_some() {
            *self.input.borrow_mut() = input;
        }
        // Right before the present, the frame GPUI has just drawn goes to the glass over it.
        if crate::content_bridge::wanted(self.hwnd.0 as isize)
            && let Some(chain) = self.chain.borrow().as_ref()
        {
            crate::content_bridge::present(
                self.hwnd.0 as isize,
                &mut self.bridge.borrow_mut(),
                chain,
            );
        }
        self.follow_hidden();
        // The presentation itself stays the renderer's.
        Ok(false)
    }

    fn event(&self, event: Event<SwapChain>) -> Result<()> {
        match event {
            Event::Attach { chain, .. } => self.attach(chain),
            Event::BeforeResize { .. } => self.detach(),
            Event::RendererLost { .. } => {
                self.report_loss();
                // Its device is gone, and with it the texture it shared: a new one at the next
                // present, on the new device.
                *self.bridge.borrow_mut() = Default::default();
                crate::content_bridge::forget(self.hwnd.0 as isize);
                // The thumbnails of the previews are textures of that device too.
                crate::thumbnail_source::renderer_lost();
                self.detach()
            }
            Event::Stop => {
                *self.bridge.borrow_mut() = Default::default();
                // Its sink, its counts and its hidden picture go with it.
                crate::content_bridge::stopped(self.hwnd.0 as isize);
                self.detach()?;
                self.tree.borrow_mut().take();
                self.hidden.set(false);
                self.input.borrow_mut().take();
                SURFACES.with_borrow_mut(|surfaces| surfaces.remove(&(self.hwnd.0 as isize)));
                Ok(())
            }
            // No capture in this provider.
            Event::CaptureLost { .. } | Event::RecoverCapture { .. } => Ok(()),
        }
    }
}

/// Registers the provider for windows created afterwards on this thread. The returned guard
/// must live as long as the application.
pub fn register() -> Result<Registration> {
    presentation::register(Rc::new(|window: WindowId| {
        let surface = Rc::new(Surface {
            hwnd: HWND(window.hwnd as *mut _),
            tree: RefCell::new(None),
            chain: RefCell::new(None),
            input: RefCell::new(None),
            bridge: RefCell::new(Default::default()),
            hidden: std::cell::Cell::new(false),
        });
        SURFACES.with_borrow_mut(|surfaces| {
            surfaces.retain(|_, surface| surface.strong_count() > 0);
            surfaces.insert(window.hwnd, Rc::downgrade(&surface));
        });
        Ok(surface as Rc<dyn Host>)
    }))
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

/// Windows known to the presentation, for the tracer's census.
pub fn surface_count() -> usize {
    SURFACES.with_borrow(|surfaces| surfaces.len())
}
