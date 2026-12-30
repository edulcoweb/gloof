//! Local contract of the bridge, shared by the renderer patch and the host backend.
//! No Windows call here; the backend only replaces the native operations.
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
    thread::{self, ThreadId},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId {
    pub hwnd: isize,
    pub incarnation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererGeneration(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureGeneration(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Attach,
    Detach,
    Capture,
    Stop,
    Thread,
    Reentrant,
    Stale,
    Stopped,
    Exhausted,
    Pose,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub stage: Stage,
    pub code: i32,
}
impl Error {
    pub fn new(stage: Stage) -> Self {
        Self { stage, code: 0 }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} ({:#x})", self.stage, self.code)
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

pub enum Event<C> {
    Attach {
        generation: RendererGeneration,
        chain: C,
    },
    BeforeResize {
        generation: RendererGeneration,
    },
    RendererLost {
        generation: RendererGeneration,
    },
    CaptureLost {
        generation: CaptureGeneration,
    },
    RecoverCapture {
        generation: CaptureGeneration,
        now_ms: u64,
    },
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Detached,
    Attached,
    Stale,
    Failed,
    Stopped,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub renderer: RendererGeneration,
    pub capture: CaptureGeneration,
    pub capture_state: State,
    pub state: State,
    pub capture_attempts: u8,
    pub retry_at_ms: u64,
}

/// Partial acquisitions are RAII. A failed detach keeps the owners the next
/// cleanup needs; it does not claim to have released the target.
pub trait Backend<C> {
    fn present_input(
        &mut self,
        scene: Option<SceneSample>,
        _input: Option<std::rc::Rc<crate::loof_input_scene::InputScene>>,
    ) -> Result<bool> {
        self.present(scene)
    }
    /// true: the local provider handled the frame, even if saturated; false: DXGI.
    fn present(&mut self, _scene: Option<SceneSample>) -> Result<bool> {
        Ok(false)
    }
    fn frame_probe_enabled(&self) -> bool {
        false
    }
    fn frame_feedback(&mut self, _generation: RendererGeneration, _sample: FrameFeedback) {}
    fn take_renderer_loss(&mut self) -> bool {
        false
    }
    fn capture_running(&self) -> Option<bool> {
        None
    }
    fn attach(&mut self, chain: C) -> Result<()>;
    /// Releases the references to the DXGI buffer, without necessarily removing the image.
    fn before_resize(&mut self) -> Result<()> {
        self.detach()
    }
    /// Called only after a successful BeforeResize, never after RendererLost.
    fn resize(&mut self, chain: C) -> Result<()> {
        self.detach().and_then(|()| self.attach(chain))
    }
    fn detach(&mut self) -> Result<()>;
    fn stop_capture(&mut self) -> Result<()>;
    fn recover_capture(&mut self) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
}

/// Raw DXGI observation, never an acknowledgement of the WUC transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameStatistics {
    pub present_id: u32,
    pub present_refresh: u32,
    pub sync_refresh: u32,
    pub sync_qpc: i64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameFeedback {
    pub scene: Option<SceneSample>,
    pub before_qpc: std::result::Result<i64, i32>,
    pub after_qpc: std::result::Result<i64, i32>,
    pub present_status: i32,
    pub submitted_id: std::result::Result<u32, i32>,
    pub statistics: std::result::Result<FrameStatistics, i32>,
}
/// Marker drawn in the GPUI buffer, distinct from any animated WUC property.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneSample {
    pub serial: u64,
    pub sampled_qpc: i64,
    pub x_logical: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrameCorrelation {
    Unavailable,
    UnknownPresent,
    Historical {
        scene: SceneSample,
        statistics: FrameStatistics,
    },
}
/// Journal bounded by incarnation (owner) and renderer generation.
/// Deliberately provides neither `current_pose` nor interpolation toward the input.
#[derive(Default)]
pub struct FrameJournal {
    generation: Option<RendererGeneration>,
    pending: std::collections::VecDeque<(u32, SceneSample)>,
    last_submitted: Option<u32>,
    last_reported: Option<u32>,
}
impl FrameJournal {
    pub fn observe(
        &mut self,
        generation: RendererGeneration,
        scene: Option<SceneSample>,
        sample: FrameFeedback,
    ) -> FrameCorrelation {
        if self.generation != Some(generation) {
            *self = Self {
                generation: Some(generation),
                ..Self::default()
            };
        }
        // Error/disjoint, invalid clock or Present other than S_OK: no continuity.
        // Positive statuses (occlusion, etc.) are not accepted submissions.
        let valid_clock =
            matches!((sample.before_qpc, sample.after_qpc), (Ok(a), Ok(b)) if a > 0 && b >= a);
        if sample.present_status != 0
            || !valid_clock
            || sample.submitted_id.is_err()
            || sample.statistics.is_err()
        {
            self.pending.clear();
            self.last_submitted = None;
            self.last_reported = None;
            return FrameCorrelation::Unavailable;
        }
        let id = sample.submitted_id.unwrap();
        let stats = sample.statistics.unwrap();
        // A wrap or a step back restarts a sequence: never an alias of an old pose.
        if stats.sync_qpc <= 0
            || stats.sync_qpc > sample.after_qpc.unwrap()
            || self.last_submitted.is_some_and(|previous| id <= previous)
            || self
                .last_reported
                .is_some_and(|previous| stats.present_id < previous)
        {
            self.pending.clear();
            self.last_submitted = None;
            self.last_reported = None;
            return FrameCorrelation::Unavailable;
        }
        self.last_submitted = Some(id);
        self.last_reported = Some(stats.present_id);
        if let Some(scene) = scene {
            self.pending.push_back((id, scene));
        }
        while self.pending.len() > 240 {
            self.pending.pop_front();
        }
        match self.pending.iter().find(|(id, _)| *id == stats.present_id) {
            Some((_, scene)) => FrameCorrelation::Historical {
                scene: *scene,
                statistics: stats,
            },
            None => FrameCorrelation::UnknownPresent,
        }
    }
}

pub struct Adapter<C, B: Backend<C>> {
    pub window: WindowId,
    owner: ThreadId,
    backend: RefCell<B>,
    state: Cell<Snapshot>,
    busy: Cell<bool>,
    stopping: Cell<bool>,
    resize_pending: Cell<bool>,
    cleanup_errors: RefCell<Vec<Error>>,
    marker: PhantomData<(C, Rc<()>)>,
}
impl<C, B: Backend<C>> Adapter<C, B> {
    pub fn new(window: WindowId, backend: B) -> Self {
        Self {
            window,
            owner: thread::current().id(),
            backend: RefCell::new(backend),
            state: Cell::new(Snapshot {
                renderer: RendererGeneration(0),
                capture: CaptureGeneration(0),
                capture_state: State::Detached,
                state: State::Detached,
                capture_attempts: 0,
                retry_at_ms: 0,
            }),
            busy: Cell::new(false),
            stopping: Cell::new(false),
            resize_pending: Cell::new(false),
            cleanup_errors: RefCell::new(Vec::new()),
            marker: PhantomData,
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state.get()
    }
    pub fn present(
        &self,
        generation: RendererGeneration,
        scene: Option<SceneSample>,
    ) -> Result<bool> {
        self.present_input(generation, scene, None)
    }
    pub fn present_input(
        &self,
        generation: RendererGeneration,
        scene: Option<SceneSample>,
        input: Option<std::rc::Rc<crate::loof_input_scene::InputScene>>,
    ) -> Result<bool> {
        if self.snapshot().state != State::Attached || self.snapshot().renderer != generation {
            return Err(Error::new(Stage::Stale));
        }
        self.configure(|backend| backend.present_input(scene, input))
    }
    pub fn frame_feedback(
        &self,
        generation: RendererGeneration,
        sample: FrameFeedback,
    ) -> Result<()> {
        if self.snapshot().state != State::Attached || self.snapshot().renderer != generation {
            return Err(Error::new(Stage::Stale));
        }
        self.configure(|backend| {
            backend.frame_feedback(generation, sample);
            Ok(())
        })
    }
    pub fn capture_running(&self) -> Option<bool> {
        self.configure(|backend| Ok(backend.capture_running()))
            .ok()
            .flatten()
    }
    pub fn take_cleanup_errors(&self) -> Vec<Error> {
        std::mem::take(&mut *self.cleanup_errors.borrow_mut())
    }
    /// Local control of the material, under the same reentrancy exclusion as COM.
    /// The caller does not change the resources or generations of the renderer/capture.
    pub fn configure<T>(&self, operation: impl FnOnce(&mut B) -> Result<T>) -> Result<T> {
        self.check_thread(thread::current().id())?;
        if self.busy.replace(true) {
            return Err(Error::new(Stage::Reentrant));
        }
        struct Reset<'a>(&'a Cell<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _reset = Reset(&self.busy);
        if self.stopping.get() {
            return Err(Error::new(Stage::Stopped));
        }
        operation(&mut self.backend.borrow_mut())
    }
    pub fn check_thread(&self, caller: ThreadId) -> Result<()> {
        if caller != self.owner {
            Err(Error::new(Stage::Thread))
        } else {
            Ok(())
        }
    }
    pub fn handle(&self, event: Event<C>) -> Result<()> {
        self.check_thread(thread::current().id())?;
        if self.busy.replace(true) {
            return Err(Error::new(Stage::Reentrant));
        }
        struct Reset<'a>(&'a Cell<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _reset = Reset(&self.busy);
        let mut s = self.state.get();
        if s.state == State::Stopped {
            return if matches!(event, Event::Stop) {
                Ok(())
            } else {
                Err(Error::new(Stage::Stopped))
            };
        }
        if self.stopping.get() && !matches!(event, Event::Stop) {
            return Err(Error::new(Stage::Stopped));
        }
        let mut b = self.backend.borrow_mut();
        let result = match event {
            Event::Attach { generation, chain } => {
                if generation.0 <= s.renderer.0 {
                    return Err(Error::new(Stage::Stale));
                }
                // Invalidate before any reentrant native operation.
                s.renderer = generation;
                s.state = State::Stale;
                self.state.set(s);
                let attach = if self.resize_pending.replace(false) {
                    b.resize(chain)
                } else {
                    b.detach().and_then(|()| b.attach(chain))
                };
                attach.map(|()| {
                    s.state = State::Attached;
                })
            }
            Event::BeforeResize { generation } => {
                if generation != s.renderer
                    || !(s.state == State::Attached
                        || (s.state == State::Detached && self.resize_pending.get()))
                {
                    return Err(Error::new(Stage::Stale));
                }
                s.state = State::Stale;
                self.state.set(s);
                self.resize_pending.set(false);
                b.before_resize().map(|()| {
                    self.resize_pending.set(true);
                    s.state = State::Detached;
                })
            }
            Event::RendererLost { generation } => {
                if generation != s.renderer {
                    return Err(Error::new(Stage::Stale));
                }
                s.state = State::Stale;
                self.state.set(s);
                self.resize_pending.set(false);
                b.detach().map(|()| {
                    s.state = State::Detached;
                })
            }
            Event::CaptureLost { generation } => {
                if generation != s.capture {
                    return Err(Error::new(Stage::Stale));
                }
                // Do not change renderer generation or remove its brush.
                s.capture = CaptureGeneration(
                    s.capture
                        .0
                        .checked_add(1)
                        .ok_or(Error::new(Stage::Exhausted))?,
                );
                s.capture_attempts = 0;
                s.retry_at_ms = 0;
                s.capture_state = State::Stale;
                self.state.set(s);
                b.stop_capture()
            }
            Event::RecoverCapture { generation, now_ms } => {
                if generation != s.capture {
                    return Err(Error::new(Stage::Stale));
                }
                if s.capture_attempts >= 5 {
                    return Err(Error::new(Stage::Exhausted));
                }
                if now_ms < s.retry_at_ms {
                    return Err(Error::new(Stage::Capture));
                }
                match b.recover_capture() {
                    Ok(()) => {
                        s.capture_attempts = 0;
                        s.retry_at_ms = 0;
                        s.capture_state = State::Attached;
                        Ok(())
                    }
                    Err(error) => {
                        s.capture_attempts += 1;
                        s.capture_state = if s.capture_attempts == 5 {
                            State::Failed
                        } else {
                            State::Stale
                        };
                        s.retry_at_ms = now_ms.saturating_add(250 << (s.capture_attempts - 1));
                        Err(error)
                    }
                }
            }
            Event::Stop => {
                self.stopping.set(true);
                self.resize_pending.set(false);
                s.state = State::Stale;
                self.state.set(s);
                // Always attempt all cleanup stages; retain the first error.
                let capture = b.stop_capture();
                let detach = b.detach();
                let stop = b.stop();
                for result in [&capture, &detach, &stop] {
                    if let Err(error) = result {
                        self.cleanup_errors.borrow_mut().push(error.clone());
                    }
                }
                capture.and(detach).and(stop).map(|()| {
                    s.state = State::Stopped;
                    s.capture_state = State::Stopped;
                })
            }
        };
        self.state.set(s);
        result
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
/// Affine matrix, logical layout -> physical client; the DPI is included once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub matrix: [f64; 6],
    pub version: u64,
    pub screen_origin: Point,
}
impl Pose {
    pub fn validate(self) -> Result<Self> {
        let [a, b, c, d, _, _] = self.matrix;
        if self.matrix.iter().any(|v| !v.is_finite())
            || !self.screen_origin.x.is_finite()
            || !self.screen_origin.y.is_finite()
            || (a * d - b * c).abs() < 1e-12
        {
            return Err(Error::new(Stage::Pose));
        }
        Ok(self)
    }
    pub fn client(self, p: Point) -> Point {
        let [a, b, c, d, x, y] = self.matrix;
        Point {
            x: a * p.x + c * p.y + x,
            y: b * p.x + d * p.y + y,
        }
    }
    pub fn layout(self, p: Point) -> Result<Point> {
        self.validate()?;
        let [a, b, c, d, x, y] = self.matrix;
        let det = a * d - b * c;
        Ok(Point {
            x: (d * (p.x - x) - c * (p.y - y)) / det,
            y: (-b * (p.x - x) + a * (p.y - y)) / det,
        })
    }
    pub fn screen(self, p: Point) -> Point {
        let p = self.client(p);
        Point {
            x: p.x + self.screen_origin.x,
            y: p.y + self.screen_origin.y,
        }
    }
}

/// The target pose is never exposed as the displayed pose.
pub struct DisplayedPose {
    committed: Pose,
}
impl DisplayedPose {
    pub fn new(pose: Pose) -> Result<Self> {
        Ok(Self {
            committed: pose.validate()?,
        })
    }
    pub fn get(&self) -> Pose {
        self.committed
    }
    pub fn acknowledge(&mut self, pose: Pose) -> Result<()> {
        pose.validate()?;
        if pose.version <= self.committed.version {
            return Err(Error::new(Stage::Stale));
        }
        self.committed = pose;
        Ok(())
    }
}

#[derive(Default)]
pub struct Gesture {
    owner: Option<WindowId>,
}
impl Gesture {
    pub fn begin(&mut self, owner: WindowId) -> Result<()> {
        if self.owner.is_some() {
            return Err(Error::new(Stage::Reentrant));
        }
        self.owner = Some(owner);
        Ok(())
    }
    pub fn finish(&mut self, owner: WindowId) -> Result<bool> {
        if self.owner != Some(owner) {
            return Err(Error::new(Stage::Stale));
        }
        self.owner = None;
        Ok(true)
    }
    pub fn cancel(&mut self) {
        self.owner = None;
    }
    pub fn owner(&self) -> Option<WindowId> {
        self.owner
    }
}
