//! Local Windows presentation API. Not an upstream GPUI API.
pub use crate::loof_bridge_contract::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{Win32::Graphics::Dxgi::IDXGISwapChain1, core::Interface};

/// Owned COM reference. Does not cross threads (Rc marker).
pub struct SwapChain {
    chain: IDXGISwapChain1,
    _thread: Rc<()>,
}
impl SwapChain {
    pub(crate) fn owned(chain: &IDXGISwapChain1) -> Self {
        Self {
            chain: chain.clone(),
            _thread: Rc::new(()),
        }
    }
    /// Transfers exactly one COM reference to the host's ABI adapter.
    /// The receiver must consume the pointer with `Interface::from_raw`
    /// on the same thread. It is an IDXGISwapChain1, never a Rust wrapper.
    pub fn into_owned_abi(self) -> *mut std::ffi::c_void {
        self.chain.into_raw()
    }
}
pub trait Host {
    fn present_input(
        &self,
        generation: RendererGeneration,
        scene: Option<SceneSample>,
        _input: Option<Rc<crate::loof_input_scene::InputScene>>,
    ) -> Result<bool> {
        self.present(generation, scene)
    }
    fn present(
        &self,
        _generation: RendererGeneration,
        _scene: Option<SceneSample>,
    ) -> Result<bool> {
        Ok(false)
    }
    fn frame_probe_enabled(&self) -> bool {
        false
    }
    fn frame_feedback(&self, _generation: RendererGeneration, _sample: FrameFeedback) {}
    fn take_renderer_loss(&self) -> bool {
        false
    }
    fn event(&self, event: Event<SwapChain>) -> Result<()>;
}
impl<B: Backend<SwapChain>> Host for Adapter<SwapChain, B> {
    fn present_input(
        &self,
        generation: RendererGeneration,
        scene: Option<SceneSample>,
        input: Option<Rc<crate::loof_input_scene::InputScene>>,
    ) -> Result<bool> {
        Adapter::present_input(self, generation, scene, input)
    }
    fn present(&self, generation: RendererGeneration, scene: Option<SceneSample>) -> Result<bool> {
        Adapter::present(self, generation, scene)
    }
    fn frame_probe_enabled(&self) -> bool {
        self.configure(|backend| Ok(backend.frame_probe_enabled()))
            .unwrap_or(false)
    }
    fn frame_feedback(&self, generation: RendererGeneration, sample: FrameFeedback) {
        let _ = Adapter::frame_feedback(self, generation, sample);
    }
    fn take_renderer_loss(&self) -> bool {
        self.configure(|backend| Ok(backend.take_renderer_loss()))
            .unwrap_or(false)
    }
    fn event(&self, event: Event<SwapChain>) -> Result<()> {
        let result = self.handle(event);
        for error in self.take_cleanup_errors() {
            log::error!("GPUI bridge cleanup {:?}: {error}", self.window);
        }
        result
    }
}
pub type Factory = Rc<dyn Fn(WindowId) -> Result<Rc<dyn Host>>>;
thread_local! { static FACTORY: RefCell<Option<Factory>> = const { RefCell::new(None) }; }

thread_local! { static EVENT_LOOP_HOLDS: Rc<Cell<usize>> = Rc::new(Cell::new(0)); }

/// STA guard: the host must call App::quit after its asynchronous stop.
/// It does not cancel an explicit request to quit.
pub struct EventLoopHold {
    count: Rc<Cell<usize>>,
}

pub fn hold_event_loop() -> EventLoopHold {
    EVENT_LOOP_HOLDS.with(|count| {
        count.set(
            count
                .get()
                .checked_add(1)
                .expect("event loop hold overflow"),
        );
        EventLoopHold {
            count: count.clone(),
        }
    })
}

pub fn event_loop_is_held() -> bool {
    EVENT_LOOP_HOLDS.with(|count| count.get() != 0)
}

impl Drop for EventLoopHold {
    fn drop(&mut self) {
        self.count.set(self.count.get() - 1);
    }
}

/// Admission limited to the current thread, installed before the windows are created.
pub struct Registration {
    _thread: Rc<()>,
}
pub fn register(factory: Factory) -> Result<Registration> {
    FACTORY.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_some() {
            return Err(Error::new(Stage::Attach));
        }
        *slot = Some(factory);
        Ok(Registration {
            _thread: Rc::new(()),
        })
    })
}
impl Drop for Registration {
    fn drop(&mut self) {
        FACTORY.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}

pub struct Session {
    host: Rc<dyn Host>,
    generation: Cell<RendererGeneration>,
    stopped: Cell<bool>,
    stopping: Cell<bool>,
    attached: Cell<bool>,
}
impl Session {
    pub fn present_input(
        &self,
        scene: Option<SceneSample>,
        input: Option<Rc<crate::loof_input_scene::InputScene>>,
    ) -> Result<bool> {
        if self.stopping.get() || !self.attached.get() {
            return Err(Error::new(Stage::Stale));
        }
        self.host.present_input(self.generation.get(), scene, input)
    }
    pub fn present(&self, scene: Option<SceneSample>) -> Result<bool> {
        self.present_input(scene, None)
    }
    pub fn frame_probe_enabled(&self) -> bool {
        !self.stopping.get() && self.attached.get() && self.host.frame_probe_enabled()
    }
    /// Also called by the tests; no native operation in the routing.
    pub fn frame_feedback(&self, sample: FrameFeedback) {
        if self.frame_probe_enabled() {
            self.host.frame_feedback(self.generation.get(), sample);
        }
    }
    pub(crate) fn observe_present(
        &self,
        chain: &IDXGISwapChain1,
        status: i32,
        before: std::result::Result<i64, i32>,
        scene: Option<SceneSample>,
    ) {
        let submitted_id = unsafe { chain.GetLastPresentCount() }.map_err(|e| e.code().0);
        let mut statistics = windows::Win32::Graphics::Dxgi::DXGI_FRAME_STATISTICS::default();
        let statistics = unsafe { chain.GetFrameStatistics(&mut statistics) }
            .map(|()| FrameStatistics {
                present_id: statistics.PresentCount,
                present_refresh: statistics.PresentRefreshCount,
                sync_refresh: statistics.SyncRefreshCount,
                sync_qpc: statistics.SyncQPCTime,
            })
            .map_err(|e| e.code().0);
        self.frame_feedback(FrameFeedback {
            scene,
            before_qpc: before,
            after_qpc: qpc(),
            present_status: status,
            submitted_id,
            statistics,
        });
    }
    /// Local injection consumed once by the real renderer, before draw.
    pub fn take_renderer_loss(&self) -> bool {
        !self.stopping.get() && self.host.take_renderer_loss()
    }
    pub fn open(hwnd: isize) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let incarnation = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| Error::new(Stage::Exhausted))?;
        // Release the registry borrow BEFORE entering host code (COM can reenter).
        let factory = FACTORY
            .with(|slot| slot.borrow().clone())
            .ok_or(Error::new(Stage::Attach))?;
        let host = factory(WindowId { hwnd, incarnation })?;
        Ok(Self {
            host,
            generation: Cell::new(RendererGeneration(0)),
            stopped: Cell::new(false),
            stopping: Cell::new(false),
            attached: Cell::new(false),
        })
    }
    pub(crate) fn attach(&self, chain: &IDXGISwapChain1) -> Result<()> {
        if self.stopping.get() {
            return Err(Error::new(Stage::Stopped));
        }
        let generation = RendererGeneration(
            self.generation
                .get()
                .0
                .checked_add(1)
                .ok_or(Error::new(Stage::Exhausted))?,
        );
        self.generation.set(generation);
        self.attached.set(false);
        self.host.event(Event::Attach {
            generation,
            chain: SwapChain::owned(chain),
        })?;
        self.attached.set(true);
        Ok(())
    }
    pub fn is_attached(&self) -> bool {
        self.attached.get()
    }
    pub fn before_resize(&self) -> Result<()> {
        if self.stopping.get() {
            return Err(Error::new(Stage::Stopped));
        }
        self.attached.set(false);
        self.host.event(Event::BeforeResize {
            generation: self.generation.get(),
        })
    }
    pub fn renderer_lost(&self) -> Result<()> {
        if self.stopping.get() {
            return Err(Error::new(Stage::Stopped));
        }
        self.attached.set(false);
        self.host.event(Event::RendererLost {
            generation: self.generation.get(),
        })
    }
    pub fn stop(&self) -> Result<()> {
        if self.stopped.get() {
            return Ok(());
        }
        self.stopping.set(true);
        self.attached.set(false);
        self.host.event(Event::Stop)?;
        self.stopped.set(true);
        Ok(())
    }
}

/// Native QPC clock shared by the submissions, the statistics and the scene markers.
pub fn qpc() -> std::result::Result<i64, i32> {
    let mut value = 0;
    unsafe { windows::Win32::System::Performance::QueryPerformanceCounter(&mut value) }
        .map(|()| value)
        .map_err(|e| e.code().0)
}
pub fn qpc_frequency() -> std::result::Result<i64, i32> {
    let mut value = 0;
    unsafe { windows::Win32::System::Performance::QueryPerformanceFrequency(&mut value) }
        .map(|()| value)
        .map_err(|e| e.code().0)
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            log::error!("GPUI bridge cleanup failed: {error}");
        }
    }
}
