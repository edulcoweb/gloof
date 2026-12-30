//! The engine of the performance recipe: the phases of recipe v1 as a sequence driven over
//! a [`Driver`], and the [`SystemDriver`] that does it for real on a thread of its own.
//!
//! **Settings drives the recipe because it survives the restart of the shell.** The run goes:
//!
//! 0. *settle*: Settings is minimised, nothing is measured for 3 s;
//! 1. *rest-far*: the pointer is parked in the middle of the primary screen, far from the
//!    surfaces, and the shell is let alone for 3 s before it is measured;
//! 2. *rest-near*: the pointer is put on the Dock (the phase is *skipped* with no Dock), with the
//!    same 3 s;
//! 3. *fullscreen*: a black borderless window covers the primary screen; the chip is hidden;
//! 4. *restart*: the shell restarts through Settings' own path, and the time to ready is read;
//! 5. *rest-after-restart*: the processes are found again, and rest is measured after 3 s;
//! 6. *settings-memory*: Settings is brought back and measures itself.
//!
//! At every moment the run can be cancelled (Esc) and a user input marks the phase *perturbed*.
//! [`run`] holds the sequence and every decision over a [`Driver`] (a fake clock in the tests);
//! [`SystemDriver`] is the Windows side: sampler, pointer, windows, restart handshake.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::channel::mpsc::UnboundedSender;
use loof_settings_model::perf_recipe::{
    ContextInfo, GloofInfo, Journal, Load, MachineInfo, PHASES_V1, Phase, PhaseKind, PhaseRecord,
    RECIPE_VERSION, RawProcess, RawThread, Role, footprint, verdicts,
};
use loof_winsys::hotkey::{Binding, Hotkey, Registration};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

use super::native::{self, BlackWindow};
use super::probe::{
    self, Candidate, InputWatch, Written, dock_names, pick_dock_window, pids_beside,
    ready_ms_from_incidents, ready_or_wall_clock,
};

/// Nothing is measured while Settings gets out of the way.
pub const SETTLE: Duration = Duration::from_secs(3);
/// Once the pointer is parked, the shell is let alone for this long before a rest is measured: what
/// the move and the minimised Settings set off (hover, foreground, a redraw) is over.
const REST_SETTLE: Duration = Duration::from_secs(3);
/// After the restart, the shell is let alone for this long before it is measured.
const REST_AFTER_RESTART_SETTLE: Duration = Duration::from_secs(3);
/// After Settings is brought back, its window is let alone for this long before it is measured.
const SETTINGS_RESTORE_SETTLE: Duration = Duration::from_secs(1);
/// The chip is told to hide this long before the black window opens.
const CHIP_HIDE_LEAD: Duration = Duration::from_millis(300);
/// The granularity at which a wait looks at the cancel and at the user's input.
const SLICE: Duration = Duration::from_millis(100);
/// How often the restart is looked at (each look reads the incident journal).
const RESTART_SLICE: Duration = Duration::from_millis(250);

// ---------------------------------------------------------------------------------------------
// What the engine says to the window
// ---------------------------------------------------------------------------------------------

/// What the chip shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// The step of the six, `None` while Settings settles.
    pub step: Option<usize>,
    pub steps: usize,
    /// Seconds left in the step, rounded up.
    pub remaining_secs: u64,
    /// The chip shows (it hides behind the black window).
    pub chip: bool,
}

/// How a run ended, for the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// Esc (or the loss of the window) stopped the run.
    pub cancelled: bool,
    /// The files written; `Ok(None)` when nothing had been measured, `Err` when writing failed.
    pub written: Result<Option<Written>, String>,
}

/// A message from the engine to the Settings window.
pub enum Message {
    /// Get the Settings window out of the way.
    Minimize,
    /// Bring the Settings window back.
    Restore,
    /// The step and the time left, for the chip.
    Progress(Progress),
    /// Restart the shell through Settings' own path and answer when the core is joined again.
    Restart(mpsc::Sender<Result<(), String>>),
    /// The run is over.
    Finished(Finished),
}

// ---------------------------------------------------------------------------------------------
// The driver
// ---------------------------------------------------------------------------------------------

/// Where the pointer is parked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// The middle of the primary screen.
    Away,
    /// The middle of the Dock.
    Dock,
}

/// How the restart stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restart {
    Pending,
    /// The replacement core is joined again; the surfaces' ready time is not known yet.
    Reconnected {
        wall_clock: Duration,
    },
    /// The surfaces are ready, `ms` after the new core's launch.
    Ready {
        ms: u64,
    },
    Failed(String),
}

/// Everything the engine needs from the world. The real one is [`SystemDriver`]; the tests have a
/// clock that only moves when the engine waits.
pub trait Driver {
    /// A monotonic clock.
    fn now(&mut self) -> Duration;
    fn sleep(&mut self, duration: Duration);
    /// Esc was pressed (or the window is gone).
    fn cancelled(&mut self) -> bool;
    /// The tick of the last user input of the session.
    fn last_input(&mut self) -> Option<u32>;
    fn emit(&mut self, message: Message);
    fn started_utc(&mut self) -> String;
    fn machine(&mut self) -> MachineInfo;
    /// The gloof processes this run measures, one pid per role (Settings included).
    fn discover(&mut self) -> Vec<(Role, u32)>;
    /// One snapshot of the processes; thread names are read only when `names` is set.
    fn sample(&mut self, pids: &[(Role, u32)], names: bool) -> Vec<RawProcess>;
    /// Parks the pointer; `false` when there was nowhere to park it.
    fn park_pointer(&mut self, target: Pointer) -> bool;
    /// Opens the black window; `Ok(true)` when it is the foreground window.
    fn open_fullscreen(&mut self) -> Result<bool, String>;
    fn close_fullscreen(&mut self);
    /// Asks for the restart of the shell.
    fn restart_begin(&mut self);
    fn restart_poll(&mut self) -> Restart;
}

/// What a run needs to know beyond the driver: Settings' own view of gloof.
pub struct Setup {
    pub gloof: GloofInfo,
    pub context: ContextInfo,
}

/// What a run produced.
pub struct Outcome {
    pub journal: Journal,
    pub cancelled: bool,
}

/// The processes a phase measures.
fn roles_of(kind: PhaseKind) -> &'static [Role] {
    match kind {
        PhaseKind::SettingsMemory => &[Role::Settings],
        _ => &[Role::Core, Role::Host],
    }
}

fn blank(phase: &Phase) -> PhaseRecord {
    PhaseRecord {
        id: phase.id.to_owned(),
        duration_ms: 0,
        perturbed: false,
        cancelled: false,
        skipped: false,
        ready_ms: None,
        processes: Vec::new(),
        verdicts: Vec::new(),
    }
}

struct Engine<'a, D: Driver> {
    driver: &'a mut D,
    /// What the shell shows: the rests' budgets scale with it.
    load: Load,
    /// The last progress told to the chip: a settle that ends where its measure starts does not
    /// tell the same second twice.
    told: Option<Progress>,
    watch: InputWatch,
    /// The step of the six that runs, `None` while settling.
    step: Option<usize>,
    chip: bool,
    cancelled: bool,
    perturbed: bool,
    restored: bool,
}

impl<D: Driver> Engine<'_, D> {
    /// One look at the world: the cancel, and the user's input. `false` once cancelled.
    fn check(&mut self) -> bool {
        if self.driver.cancelled() {
            self.cancelled = true;
            return false;
        }
        let tick = self.driver.last_input();
        if self.watch.disturbed(tick) {
            self.perturbed = true;
        }
        true
    }

    /// Whatever input happened until now is not the user's (the recipe has just moved the pointer).
    fn rebase(&mut self) {
        let tick = self.driver.last_input();
        self.watch.rebase(tick);
    }

    fn show(&mut self, left: Duration) {
        let progress = Progress {
            step: self.step,
            steps: PHASES_V1.len(),
            remaining_secs: left.as_secs_f64().ceil() as u64,
            chip: self.chip,
        };
        if self.told == Some(progress) {
            return;
        }
        self.told = Some(progress);
        self.driver.emit(Message::Progress(progress));
    }

    /// Waits `duration` (and tells the chip `duration + after` is left), looking at the cancel and
    /// at the input every slice. `false` when cancelled.
    fn wait(&mut self, duration: Duration, after: Duration) -> bool {
        let started = self.driver.now();
        let mut shown: Option<u64> = None;
        loop {
            let left = duration.saturating_sub(self.driver.now().saturating_sub(started));
            let seconds = (left + after).as_secs_f64().ceil() as u64;
            if shown != Some(seconds) {
                shown = Some(seconds);
                self.show(left + after);
            }
            if !self.check() {
                return false;
            }
            if left.is_zero() {
                return true;
            }
            self.driver.sleep(SLICE.min(left));
        }
    }

    /// Measures the processes of `phase` over its duration: a snapshot, the wait, a snapshot.
    /// `preroll` is waited first, unmeasured. `perturbed` marks the phase before it starts.
    fn measured(&mut self, phase: &Phase, preroll: Duration, perturbed: bool) -> PhaseRecord {
        let mut record = blank(phase);
        if !preroll.is_zero() && !self.wait(preroll, phase.duration) {
            record.cancelled = true;
            return record;
        }
        let roles = roles_of(phase.kind);
        let pids: Vec<(Role, u32)> = self
            .driver
            .discover()
            .into_iter()
            .filter(|(role, _)| roles.contains(role))
            .collect();
        let before = self.driver.sample(&pids, false);
        let started = self.driver.now();
        self.rebase();
        self.perturbed = perturbed;
        let completed = self.wait(phase.duration, Duration::ZERO);
        // Thread names are read after the interval: their cost is not the processes' to bear.
        let after = self.driver.sample(&pids, true);
        let elapsed = self.driver.now().saturating_sub(started);
        record.duration_ms = elapsed.as_millis() as u64;
        record.perturbed = self.perturbed;
        record.cancelled = !completed;
        record.processes = roles
            .iter()
            .filter_map(|role| {
                let first = before.iter().find(|process| process.role == *role)?;
                let last = after.iter().find(|process| process.role == *role)?;
                Some(footprint(*role, first, last, elapsed))
            })
            .collect();
        // A phase cut short measured too little to be judged.
        if completed {
            record.verdicts = verdicts(phase, &self.load, &record.processes, None);
        }
        record
    }

    fn skipped(phase: &Phase) -> PhaseRecord {
        PhaseRecord {
            skipped: true,
            ..blank(phase)
        }
    }

    fn restart(&mut self, phase: &Phase) -> PhaseRecord {
        let mut record = blank(phase);
        self.rebase();
        self.perturbed = false;
        self.driver.restart_begin();
        let started = self.driver.now();
        let mut reconnected: Option<Duration> = None;
        let mut ready: Option<u64> = None;
        let mut shown: Option<u64> = None;
        loop {
            let elapsed = self.driver.now().saturating_sub(started);
            if elapsed >= phase.duration {
                break;
            }
            let left = phase.duration - elapsed;
            if shown != Some(left.as_secs()) {
                shown = Some(left.as_secs());
                self.show(left);
            }
            if !self.check() {
                break;
            }
            match self.driver.restart_poll() {
                Restart::Pending => {}
                Restart::Reconnected { wall_clock } => {
                    reconnected.get_or_insert(wall_clock);
                }
                Restart::Ready { ms } => {
                    ready = Some(ms);
                    break;
                }
                Restart::Failed(reason) => {
                    log::warn!("performance recipe: the restart failed: {reason}");
                    break;
                }
            }
            self.driver.sleep(RESTART_SLICE.min(left));
        }
        // A core that answered but left no `surfaces_ready` record keeps the wall-clock time.
        if ready.is_none()
            && let Some(wall_clock) = reconnected
        {
            ready = Some(ready_or_wall_clock(None, wall_clock));
        }
        record.duration_ms = self.driver.now().saturating_sub(started).as_millis() as u64;
        record.perturbed = self.perturbed;
        record.cancelled = self.cancelled;
        record.ready_ms = ready;
        if !self.cancelled {
            record.verdicts = verdicts(phase, &self.load, &[], ready);
        }
        record
    }

    fn phase(&mut self, phase: &Phase) -> PhaseRecord {
        match phase.kind {
            PhaseKind::RestFar => {
                self.driver.park_pointer(Pointer::Away);
                self.measured(phase, REST_SETTLE, false)
            }
            PhaseKind::RestNear => {
                if !self.driver.park_pointer(Pointer::Dock) {
                    return Self::skipped(phase);
                }
                self.measured(phase, REST_SETTLE, false)
            }
            PhaseKind::Fullscreen => {
                // Same start as the first phase: the pointer in the middle of the screen.
                self.driver.park_pointer(Pointer::Away);
                self.chip = false;
                self.show(phase.duration);
                self.driver.sleep(CHIP_HIDE_LEAD);
                match self.driver.open_fullscreen() {
                    Ok(foreground) => {
                        if !foreground {
                            log::warn!(
                                "performance recipe: the black window did not take the foreground"
                            );
                        }
                        // A window that is not the foreground one is not seen as a full screen.
                        let record = self.measured(phase, Duration::ZERO, !foreground);
                        self.driver.close_fullscreen();
                        self.chip = true;
                        record
                    }
                    Err(reason) => {
                        log::warn!("performance recipe: no full-screen window: {reason}");
                        self.chip = true;
                        Self::skipped(phase)
                    }
                }
            }
            PhaseKind::Restart => self.restart(phase),
            PhaseKind::RestAfterRestart => self.measured(phase, REST_AFTER_RESTART_SETTLE, false),
            PhaseKind::SettingsMemory => {
                self.restored = true;
                self.driver.emit(Message::Restore);
                self.measured(phase, SETTINGS_RESTORE_SETTLE, false)
            }
        }
    }
}

/// Runs the recipe over `driver`. Always ends with the black window closed and Settings asked to
/// come back; a run cancelled before any phase gave a journal without phases.
pub fn run(driver: &mut impl Driver, setup: Setup) -> Outcome {
    let started_utc = driver.started_utc();
    let machine = driver.machine();
    let mut engine = Engine {
        driver,
        load: Load::of(&setup.context),
        told: None,
        watch: InputWatch::default(),
        step: None,
        chip: true,
        cancelled: false,
        perturbed: false,
        restored: false,
    };
    engine.driver.emit(Message::Minimize);
    let mut phases = Vec::new();
    if engine.wait(SETTLE, Duration::ZERO) {
        for (index, phase) in PHASES_V1.iter().enumerate() {
            engine.step = Some(index + 1);
            engine.perturbed = false;
            phases.push(engine.phase(phase));
            if engine.cancelled {
                break;
            }
        }
    }
    engine.driver.close_fullscreen();
    if !engine.restored {
        engine.driver.emit(Message::Restore);
    }
    Outcome {
        cancelled: engine.cancelled,
        journal: Journal {
            recipe: RECIPE_VERSION,
            started_utc,
            gloof: setup.gloof,
            machine,
            context: setup.context,
            phases,
        },
    }
}

// ---------------------------------------------------------------------------------------------
// The real driver
// ---------------------------------------------------------------------------------------------

/// The global Esc key, held for the length of the run and released on every way out.
struct EscapeHotkey {
    hotkey: Hotkey,
    thread: Option<JoinHandle<()>>,
}

impl EscapeHotkey {
    /// Registers Esc (no modifier) on a thread of its own; pressing it sets `cancel`.
    fn start(cancel: Arc<AtomicBool>) -> Result<Self, String> {
        let hotkey = Hotkey::new(Some(Binding {
            modifiers: 0,
            virtual_key: u32::from(VK_ESCAPE.0),
        }));
        let (states, answers) = mpsc::channel();
        let service = hotkey.clone();
        let thread = std::thread::Builder::new()
            .name("perf-recipe-escape".to_owned())
            .spawn(move || {
                let outcome = service.run(
                    || cancel.store(true, Ordering::SeqCst),
                    |state| {
                        let _ = states.send(state.clone());
                    },
                );
                if let Err(error) = outcome {
                    log::warn!("performance recipe: the Esc service stopped: {error}");
                }
            })
            .map_err(|error| format!("cannot start the Esc service: {error}"))?;
        // Dropping the guard on an error below stops the service again.
        let guard = Self {
            hotkey,
            thread: Some(thread),
        };
        match answers.recv_timeout(Duration::from_secs(2)) {
            Ok(Registration::Registered) => Ok(guard),
            Ok(Registration::Failed(reason)) => Err(reason),
            Ok(Registration::Idle) | Err(_) => Err("the Esc key was not registered".to_owned()),
        }
    }
}

impl Drop for EscapeHotkey {
    fn drop(&mut self) {
        self.hotkey.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A restart in progress: the answer of Settings' restart path and when it started.
struct RestartWatch {
    replies: mpsc::Receiver<Result<(), String>>,
    since_unix_ms: u64,
    started: Instant,
    reconnected: Option<Duration>,
    failed: Option<String>,
}

fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// The Windows side of a run.
pub struct SystemDriver {
    messages: UnboundedSender<Message>,
    cancel: Arc<AtomicBool>,
    /// The folder of the Settings executable: the processes beside it are the ones measured.
    directory: PathBuf,
    docks: Vec<String>,
    origin: Instant,
    black: Option<BlackWindow>,
    restart: Option<RestartWatch>,
    /// The core that was running at the last discovery (the one the restart replaces).
    core_pid: u32,
    incident_log: Option<PathBuf>,
    /// The Esc hotkey could not be registered: the key state is polled instead.
    escape_polled: bool,
    _escape: Option<EscapeHotkey>,
}

impl SystemDriver {
    pub fn new(
        messages: UnboundedSender<Message>,
        cancel: Arc<AtomicBool>,
        directory: PathBuf,
        docks: Vec<String>,
    ) -> Self {
        let escape = match EscapeHotkey::start(cancel.clone()) {
            Ok(escape) => Some(escape),
            Err(reason) => {
                log::warn!("performance recipe: Esc is polled, not registered: {reason}");
                None
            }
        };
        Self {
            messages,
            cancel,
            directory,
            docks,
            origin: Instant::now(),
            black: None,
            restart: None,
            core_pid: 0,
            incident_log: loof_profile::logs::dir().map(|logs| logs.join(probe::INCIDENT_LOG)),
            escape_polled: escape.is_none(),
            _escape: escape,
        }
    }

    /// The processes of `role` that run from the folder of this Settings.
    fn pids_of(&self, role: Role) -> Vec<u32> {
        let named = loof_winsys::perf::pids_named(role.exe_name()).unwrap_or_default();
        let candidates: Vec<Candidate> = named
            .into_iter()
            .map(|pid| Candidate {
                pid,
                image: loof_winsys::perf::image_path(pid),
            })
            .collect();
        pids_beside(&candidates, &self.directory)
    }
}

impl Driver for SystemDriver {
    fn now(&mut self) -> Duration {
        self.origin.elapsed()
    }

    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }

    fn cancelled(&mut self) -> bool {
        self.cancel.load(Ordering::SeqCst) || (self.escape_polled && native::escape_down())
    }

    fn last_input(&mut self) -> Option<u32> {
        native::last_input_tick()
    }

    fn emit(&mut self, message: Message) {
        // The window is gone (Settings was closed): nobody is left to see the run.
        if self.messages.unbounded_send(message).is_err() {
            self.cancel.store(true, Ordering::SeqCst);
        }
    }

    fn started_utc(&mut self) -> String {
        probe::utc_stamp(SystemTime::now())
    }

    fn machine(&mut self) -> MachineInfo {
        native::machine_info()
    }

    fn discover(&mut self) -> Vec<(Role, u32)> {
        let mut found = Vec::new();
        for role in [Role::Core, Role::Host] {
            if let Some(pid) = self.pids_of(role).first() {
                found.push((role, *pid));
            }
        }
        if let Some((_, core)) = found.iter().find(|(role, _)| *role == Role::Core) {
            self.core_pid = *core;
        }
        found.push((Role::Settings, std::process::id()));
        found
    }

    fn sample(&mut self, pids: &[(Role, u32)], names: bool) -> Vec<RawProcess> {
        let ids: Vec<u32> = pids.iter().map(|(_, pid)| *pid).collect();
        let samples = match loof_winsys::perf::snapshot(&ids) {
            Ok(samples) => samples,
            Err(error) => {
                log::warn!("performance recipe: the sampler failed: {error}");
                return Vec::new();
            }
        };
        samples
            .into_iter()
            .filter_map(|sample| {
                let (role, _) = pids.iter().find(|(_, pid)| *pid == sample.pid)?;
                let (gdi, user) = loof_winsys::perf::gui_resources(sample.pid).unwrap_or((0, 0));
                Some(RawProcess {
                    role: *role,
                    pid: sample.pid,
                    cpu_100ns: sample.cpu_100ns,
                    context_switches: sample.context_switches,
                    working_set: sample.working_set,
                    private_bytes: sample.private_bytes,
                    private_working_set: sample.private_working_set,
                    gdi,
                    user,
                    threads: sample
                        .threads
                        .iter()
                        .map(|thread| RawThread {
                            tid: thread.tid,
                            name: names
                                .then(|| loof_winsys::perf::thread_name(thread.tid))
                                .flatten(),
                            cpu_100ns: thread.cpu_100ns,
                            context_switches: u64::from(thread.context_switches),
                        })
                        .collect(),
                })
            })
            .collect()
    }

    fn park_pointer(&mut self, target: Pointer) -> bool {
        let spot = match target {
            Pointer::Away => native::primary_monitor_rect().map(|monitor| monitor.centre()),
            Pointer::Dock => {
                let hosts = self.pids_of(Role::Host);
                let windows = native::list_windows();
                pick_dock_window(&windows, &hosts, &self.docks).map(|window| window.rect.centre())
            }
        };
        spot.is_some_and(|(x, y)| native::set_cursor(x, y))
    }

    fn open_fullscreen(&mut self) -> Result<bool, String> {
        let monitor = native::primary_monitor_rect().ok_or("no primary monitor")?;
        let window = BlackWindow::open(monitor)?;
        let foreground = window.was_foreground();
        self.black = Some(window);
        Ok(foreground)
    }

    fn close_fullscreen(&mut self) {
        if let Some(mut window) = self.black.take() {
            window.close();
        }
    }

    fn restart_begin(&mut self) {
        let (reply, replies) = mpsc::channel();
        self.restart = Some(RestartWatch {
            replies,
            since_unix_ms: unix_ms_now(),
            started: Instant::now(),
            reconnected: None,
            failed: None,
        });
        self.emit(Message::Restart(reply));
    }

    fn restart_poll(&mut self) -> Restart {
        let Some(watch) = self.restart.as_mut() else {
            return Restart::Failed("the restart was not requested".to_owned());
        };
        if watch.reconnected.is_none() && watch.failed.is_none() {
            match watch.replies.try_recv() {
                Ok(Ok(())) => watch.reconnected = Some(watch.started.elapsed()),
                Ok(Err(reason)) => watch.failed = Some(reason),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    watch.failed = Some("the Settings window dropped the restart".to_owned());
                }
            }
        }
        if let Some(reason) = &watch.failed {
            return Restart::Failed(reason.clone());
        }
        let Some(wall_clock) = watch.reconnected else {
            return Restart::Pending;
        };
        let ready = self
            .incident_log
            .as_deref()
            .and_then(|log| std::fs::read_to_string(log).ok())
            .and_then(|text| ready_ms_from_incidents(&text, watch.since_unix_ms, self.core_pid));
        match ready {
            Some(ms) => Restart::Ready { ms },
            None => Restart::Reconnected { wall_clock },
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The thread
// ---------------------------------------------------------------------------------------------

/// Starts the run on a thread of its own: the messages go to `messages`, Esc or a closed window
/// sets `cancel`. The journal is written when the run ends; the last message is
/// [`Message::Finished`], whatever happens on the way.
pub fn spawn(
    setup: Setup,
    messages: UnboundedSender<Message>,
    cancel: Arc<AtomicBool>,
) -> std::io::Result<()> {
    let directory = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .unwrap_or_default();
    let docks = dock_names(&setup.context);
    std::thread::Builder::new()
        .name("perf-recipe".to_owned())
        .spawn(move || {
            let finished = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut driver = SystemDriver::new(messages.clone(), cancel, directory, docks);
                let outcome = run(&mut driver, setup);
                // The black window and the Esc key are released before the journal is written.
                drop(driver);
                let written = if outcome.journal.phases.is_empty() {
                    Ok(None)
                } else {
                    probe::perf_dir()
                        .ok_or_else(|| "the log folder is unavailable".to_owned())
                        .and_then(|folder| {
                            probe::write_journal(&folder, &outcome.journal)
                                .map(Some)
                                .map_err(|error| format!("cannot write the journal: {error}"))
                        })
                };
                Finished {
                    cancelled: outcome.cancelled,
                    written,
                }
            }))
            .unwrap_or_else(|_| Finished {
                cancelled: true,
                written: Err("the performance recipe stopped unexpectedly".to_owned()),
            });
            let _ = messages.unbounded_send(Message::Finished(finished));
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::perf_recipe::Metric;

    /// A world whose clock moves only when the engine waits, and where the pointer, the black
    /// window and the restart are scripted.
    #[derive(Default)]
    struct Fake {
        clock: Duration,
        cancel_at: Option<Duration>,
        /// Instants at which the user touches the keyboard or the mouse.
        user_inputs: Vec<Duration>,
        /// Moving the pointer refreshes the input tick (the case to guard against).
        pointer_ticks: bool,
        own_moves: u32,
        no_dock: bool,
        fullscreen: FullscreenScript,
        restart: RestartScript,
        restart_polls: usize,
        messages: Vec<Message>,
        pointer: Vec<Pointer>,
        fullscreen_open: bool,
        fullscreen_opened: u32,
        events: Vec<(Duration, &'static str)>,
    }

    #[derive(Default, Clone, Copy)]
    enum FullscreenScript {
        #[default]
        Foreground,
        Background,
        Fails,
    }

    #[derive(Default, Clone, Copy)]
    enum RestartScript {
        /// Reconnected after 6 looks, ready after 16.
        #[default]
        Normal,
        /// Reconnected, but no `surfaces_ready` record ever comes.
        NoRecord,
        Failed,
        /// Never answers.
        Silent,
    }

    impl Fake {
        fn at(&self, name: &'static str) -> Vec<(Duration, &'static str)> {
            self.events
                .iter()
                .filter(|(_, event)| *event == name)
                .copied()
                .collect()
        }
    }

    impl Driver for Fake {
        fn now(&mut self) -> Duration {
            self.clock
        }

        fn sleep(&mut self, duration: Duration) {
            self.clock += duration;
        }

        fn cancelled(&mut self) -> bool {
            self.cancel_at.is_some_and(|at| self.clock >= at)
        }

        fn last_input(&mut self) -> Option<u32> {
            let user = self
                .user_inputs
                .iter()
                .filter(|at| **at <= self.clock)
                .count() as u32;
            Some(
                1_000
                    + user * 10
                    + if self.pointer_ticks {
                        self.own_moves
                    } else {
                        0
                    },
            )
        }

        fn emit(&mut self, message: Message) {
            let now = self.clock;
            match &message {
                Message::Minimize => self.events.push((now, "minimize")),
                Message::Restore => self.events.push((now, "restore")),
                Message::Progress(_) | Message::Restart(_) | Message::Finished(_) => {}
            }
            self.messages.push(message);
        }

        fn started_utc(&mut self) -> String {
            "2026-10-28T14:32:05Z".to_owned()
        }

        fn machine(&mut self) -> MachineInfo {
            crate::perf_recipe::demo::machine()
        }

        fn discover(&mut self) -> Vec<(Role, u32)> {
            vec![(Role::Core, 10), (Role::Host, 20), (Role::Settings, 30)]
        }

        fn sample(&mut self, pids: &[(Role, u32)], names: bool) -> Vec<RawProcess> {
            let seconds = self.clock.as_secs();
            pids.iter()
                .map(|(role, pid)| RawProcess {
                    role: *role,
                    pid: *pid,
                    // 5 ms of CPU and 20 context switches per second, for every process.
                    cpu_100ns: seconds * 50_000,
                    context_switches: seconds * 20,
                    working_set: 80 << 20,
                    private_bytes: 60 << 20,
                    private_working_set: 30 << 20,
                    gdi: 10,
                    user: 5,
                    threads: vec![RawThread {
                        tid: 7,
                        name: names.then(|| "worker".to_owned()),
                        cpu_100ns: seconds * 50_000,
                        context_switches: seconds * 20,
                    }],
                })
                .collect()
        }

        fn park_pointer(&mut self, target: Pointer) -> bool {
            self.events.push((self.clock, "park"));
            if target == Pointer::Dock && self.no_dock {
                return false;
            }
            self.pointer.push(target);
            self.own_moves += 1;
            true
        }

        fn open_fullscreen(&mut self) -> Result<bool, String> {
            self.events.push((self.clock, "fullscreen-open"));
            match self.fullscreen {
                FullscreenScript::Fails => Err("no window".to_owned()),
                script => {
                    self.fullscreen_open = true;
                    self.fullscreen_opened += 1;
                    Ok(matches!(script, FullscreenScript::Foreground))
                }
            }
        }

        fn close_fullscreen(&mut self) {
            if self.fullscreen_open {
                self.events.push((self.clock, "fullscreen-close"));
            }
            self.fullscreen_open = false;
        }

        fn restart_begin(&mut self) {
            self.events.push((self.clock, "restart"));
            self.restart_polls = 0;
        }

        fn restart_poll(&mut self) -> Restart {
            self.restart_polls += 1;
            match self.restart {
                RestartScript::Normal if self.restart_polls >= 16 => Restart::Ready { ms: 1_120 },
                RestartScript::Normal | RestartScript::NoRecord if self.restart_polls >= 6 => {
                    Restart::Reconnected {
                        wall_clock: Duration::from_millis(1_500),
                    }
                }
                RestartScript::Failed if self.restart_polls >= 3 => {
                    Restart::Failed("the core cannot be restarted from here".to_owned())
                }
                _ => Restart::Pending,
            }
        }
    }

    fn setup() -> Setup {
        let journal =
            crate::perf_recipe::demo::journal("0.9.0-beta.3", "2026-10-28T14:32:05Z", 1., 1.);
        Setup {
            gloof: journal.gloof,
            context: journal.context,
        }
    }

    fn progress(fake: &Fake) -> Vec<Progress> {
        fake.messages
            .iter()
            .filter_map(|message| match message {
                Message::Progress(progress) => Some(*progress),
                _ => None,
            })
            .collect()
    }

    fn ids(outcome: &Outcome) -> Vec<&str> {
        outcome
            .journal
            .phases
            .iter()
            .map(|phase| phase.id.as_str())
            .collect()
    }

    #[test]
    fn a_whole_run_goes_through_the_six_phases_in_order() {
        let mut fake = Fake::default();
        let outcome = run(&mut fake, setup());
        assert!(!outcome.cancelled);
        assert_eq!(
            ids(&outcome),
            [
                "rest-far",
                "rest-near",
                "fullscreen",
                "restart",
                "rest-after-restart",
                "settings-memory"
            ]
        );
        let journal = &outcome.journal;
        assert_eq!(journal.recipe, RECIPE_VERSION);
        assert_eq!(journal.started_utc, "2026-10-28T14:32:05Z");
        // The pointer: the middle, the Dock, the middle again for the black window.
        assert_eq!(fake.pointer, [Pointer::Away, Pointer::Dock, Pointer::Away]);
        // Settings steps aside first and comes back for its own phase, once.
        assert_eq!(fake.at("minimize"), [(Duration::ZERO, "minimize")]);
        assert_eq!(fake.at("restore").len(), 1);
        assert!(fake.at("restore")[0].0 >= Duration::from_secs(3 + 3 + 30 + 3 + 10 + 20));
        // The black window opens and closes inside the third phase.
        assert_eq!(fake.fullscreen_opened, 1);
        assert!(!fake.fullscreen_open);
        let (opened, closed) = (
            fake.at("fullscreen-open")[0].0,
            fake.at("fullscreen-close")[0].0,
        );
        assert_eq!(closed - opened, Duration::from_secs(20));

        let by_id = |id: &str| journal.phases.iter().find(|p| p.id == id).unwrap();
        let rest = by_id("rest-far");
        assert_eq!(rest.duration_ms, 30_000);
        let roles: Vec<Role> = rest.processes.iter().map(|p| p.role).collect();
        assert_eq!(roles, [Role::Core, Role::Host]);
        // 5 ms of CPU and 20 wake-ups per second, as the fake world gives.
        assert_eq!(rest.processes[1].cpu_ms_per_s, 5.0);
        assert_eq!(rest.processes[1].wakeups_per_s, 20.0);
        assert_eq!(rest.processes[1].threads[0].name.as_deref(), Some("worker"));
        assert!(!rest.perturbed && !rest.cancelled && !rest.skipped);
        assert_eq!(rest.verdicts.len(), 4);
        assert!(rest.verdicts.iter().all(|v| v.ok));
        assert_eq!(by_id("rest-near").duration_ms, 10_000);
        assert_eq!(by_id("fullscreen").duration_ms, 20_000);
        let restart = by_id("restart");
        assert_eq!(restart.ready_ms, Some(1_120));
        assert!(restart.processes.is_empty());
        assert!(restart.verdicts[0].ok);
        assert_eq!(by_id("rest-after-restart").duration_ms, 15_000);
        let memory = by_id("settings-memory");
        assert_eq!(memory.processes.len(), 1);
        assert_eq!(memory.processes[0].role, Role::Settings);
        assert_eq!(memory.duration_ms, 5_000);
        // Setting up, then the phases: 3 + (3 + 30) + (3 + 10) + 20 + restart + 3 + 15 + 1 + 5
        // seconds.
        let restart_secs = Duration::from_millis(restart.duration_ms);
        assert_eq!(
            fake.clock,
            Duration::from_secs(3 + 3 + 30 + 3 + 10 + 20 + 3 + 15 + 1 + 5)
                + restart_secs
                + Duration::from_millis(300)
        );
    }

    #[test]
    fn the_chip_follows_the_steps_and_hides_behind_the_black_window() {
        let mut fake = Fake::default();
        run(&mut fake, setup());
        let shown = progress(&fake);
        // First the settling, then step 1 of 6.
        assert_eq!(shown[0].step, None);
        assert_eq!(shown[0].remaining_secs, 3);
        let first_step = shown.iter().find(|p| p.step == Some(1)).unwrap();
        // The 3 s the shell is let alone count in the step.
        assert_eq!((first_step.remaining_secs, first_step.steps), (33, 6));
        // Once per second at most inside a step: the countdown never repeats a value.
        let rest: Vec<u64> = shown
            .iter()
            .filter(|p| p.step == Some(1))
            .map(|p| p.remaining_secs)
            .collect();
        assert_eq!(rest, (0..=33).rev().collect::<Vec<u64>>());
        // The chip is hidden for the third step and only for it.
        let hidden: Vec<Option<usize>> = shown.iter().filter(|p| !p.chip).map(|p| p.step).collect();
        assert!(!hidden.is_empty());
        assert!(hidden.iter().all(|step| *step == Some(3)));
        assert!(shown.iter().filter(|p| p.step == Some(3)).all(|p| !p.chip));
        assert!(shown.iter().filter(|p| p.step == Some(4)).all(|p| p.chip));
    }

    #[test]
    fn without_a_dock_the_pointer_phase_is_recorded_as_skipped() {
        let mut fake = Fake {
            no_dock: true,
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        let near = &outcome.journal.phases[1];
        assert_eq!(near.id, "rest-near");
        assert!(near.skipped && near.processes.is_empty() && near.verdicts.is_empty());
        assert_eq!(near.duration_ms, 0);
        // The recipe goes on, and no time was spent waiting for the skipped phase.
        assert_eq!(outcome.journal.phases.len(), 6);
        assert!(fake.clock < Duration::from_secs(3 + 3 + 30 + 20 + 3 + 15 + 1 + 5 + 30));
    }

    #[test]
    fn esc_during_a_phase_keeps_what_was_measured_and_stops() {
        let mut fake = Fake {
            // 3 s settling, 33 s of rest-far, then 4 s into the measure of rest-near.
            cancel_at: Some(Duration::from_secs(3 + 3 + 30 + 3 + 4)),
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        assert!(outcome.cancelled);
        assert_eq!(ids(&outcome), ["rest-far", "rest-near"]);
        let far = &outcome.journal.phases[0];
        assert!(!far.cancelled && !far.verdicts.is_empty());
        let near = &outcome.journal.phases[1];
        assert!(near.cancelled && near.verdicts.is_empty());
        assert_eq!(near.duration_ms, 4_000);
        assert_eq!(near.processes.len(), 2, "what was measured is kept");
        // Settings is asked to come back, and the black window never opened.
        assert_eq!(fake.at("restore").len(), 1);
        assert_eq!(fake.fullscreen_opened, 0);
    }

    #[test]
    fn esc_while_settling_leaves_a_journal_without_phases() {
        let mut fake = Fake {
            cancel_at: Some(Duration::from_secs(1)),
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        assert!(outcome.cancelled && outcome.journal.phases.is_empty());
        assert_eq!(fake.at("restore").len(), 1);
        assert!(fake.pointer.is_empty());
    }

    #[test]
    fn esc_behind_the_black_window_closes_it() {
        let mut fake = Fake {
            cancel_at: Some(Duration::from_secs(3 + 3 + 30 + 3 + 10 + 5)),
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        assert_eq!(ids(&outcome), ["rest-far", "rest-near", "fullscreen"]);
        assert!(outcome.journal.phases[2].cancelled);
        assert_eq!(fake.fullscreen_opened, 1);
        assert!(
            !fake.fullscreen_open,
            "the black window is closed on the way out"
        );
        assert_eq!(fake.at("restore").len(), 1);
    }

    #[test]
    fn esc_during_the_restart_stops_the_wait_and_keeps_the_phase() {
        let mut fake = Fake {
            cancel_at: Some(Duration::from_secs(3 + 3 + 30 + 3 + 10 + 20 + 1)),
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        assert_eq!(outcome.journal.phases.last().unwrap().id, "restart");
        let restart = outcome.journal.phases.last().unwrap();
        assert!(restart.cancelled && restart.verdicts.is_empty());
    }

    #[test]
    fn a_user_input_marks_the_phase_perturbed_and_the_pointer_moves_do_not() {
        let mut fake = Fake {
            // The pointer moves of the recipe refresh the tick; the user types 12 s into rest-far
            // and again while the black window is up.
            pointer_ticks: true,
            user_inputs: vec![
                Duration::from_secs(3 + 3 + 12),
                Duration::from_secs(3 + 3 + 30 + 3 + 10 + 7),
            ],
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        let perturbed: Vec<(&str, bool)> = outcome
            .journal
            .phases
            .iter()
            .map(|phase| (phase.id.as_str(), phase.perturbed))
            .collect();
        assert_eq!(
            perturbed,
            [
                ("rest-far", true),
                ("rest-near", false),
                ("fullscreen", true),
                ("restart", false),
                ("rest-after-restart", false),
                ("settings-memory", false),
            ]
        );
        // The phase is marked, not cancelled: the run went on to the end.
        assert!(!outcome.cancelled);
        assert_eq!(outcome.journal.phases.len(), 6);
    }

    #[test]
    fn a_black_window_that_is_not_in_front_perturbs_the_phase() {
        let mut fake = Fake {
            fullscreen: FullscreenScript::Background,
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        let phase = &outcome.journal.phases[2];
        assert!(phase.perturbed && !phase.skipped);
        assert!(!phase.processes.is_empty());
    }

    #[test]
    fn a_black_window_that_cannot_open_skips_the_phase_and_the_chip_comes_back() {
        let mut fake = Fake {
            fullscreen: FullscreenScript::Fails,
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        assert!(outcome.journal.phases[2].skipped);
        assert_eq!(outcome.journal.phases.len(), 6);
        assert!(
            progress(&fake)
                .iter()
                .filter(|p| p.step == Some(4))
                .all(|p| p.chip)
        );
    }

    #[test]
    fn a_restart_without_a_record_keeps_the_wall_clock_time() {
        let mut fake = Fake {
            restart: RestartScript::NoRecord,
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        let restart = &outcome.journal.phases[3];
        assert_eq!(restart.ready_ms, Some(1_500));
        // The wait lasted the whole timeout of the phase.
        assert_eq!(restart.duration_ms, 30_000);
        assert!(restart.verdicts[0].ok);
    }

    #[test]
    fn a_failed_restart_has_no_ready_time_and_the_recipe_goes_on() {
        let mut fake = Fake {
            restart: RestartScript::Failed,
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        let restart = &outcome.journal.phases[3];
        assert_eq!(restart.ready_ms, None);
        assert!(!restart.cancelled);
        assert!(
            !restart.verdicts[0].ok,
            "a restart that never got ready fails its budget"
        );
        assert_eq!(restart.verdicts[0].metric, Metric::ReadyMs);
        assert!(restart.duration_ms < 2_000);
        assert_eq!(outcome.journal.phases.len(), 6);
    }

    #[test]
    fn a_restart_that_never_answers_times_out() {
        let mut fake = Fake {
            restart: RestartScript::Silent,
            ..Fake::default()
        };
        let outcome = run(&mut fake, setup());
        let restart = &outcome.journal.phases[3];
        assert_eq!(restart.ready_ms, None);
        assert_eq!(restart.duration_ms, 30_000);
        assert_eq!(outcome.journal.phases.len(), 6);
    }

    #[test]
    fn the_journal_of_a_run_reads_back_and_summarises() {
        let mut fake = Fake::default();
        let outcome = run(&mut fake, setup());
        let text = serde_json::to_string_pretty(&outcome.journal).unwrap();
        let back: Journal = serde_json::from_str(&text).unwrap();
        assert_eq!(back, outcome.journal);
        let summary = loof_settings_model::perf_recipe::summary_text(&outcome.journal, None);
        assert!(summary.contains("== settings-memory (5.0 s)"), "{summary}");
        assert!(summary.contains("Ready after 1120 ms"), "{summary}");
        // The Task Manager figures: 30 MB of private working set for each of the two processes.
        assert!(summary.contains("Task Manager: gloof "), "{summary}");
        assert!(summary.contains(", 60 MB memory (Core "), "{summary}");
    }
}
