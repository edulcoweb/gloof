//! The shell's lifecycle seen from the core.
//!
//! **Arrival.** The host opens its Bars and Docks cloaked and only declares their bands. Once they
//! are painted it says `shell.ready`; at the first Healthy status after that, or [`ENTER_TIMEOUT`]
//! after the first Healthy one at the latest, the supervision hides the taskbar (when it may) and
//! sends `enter`: the host reserves every band in one pass and the surfaces come in. Every change of
//! the work area thus happens in one short burst, while the surfaces are still invisible.
//! [`Arrival`] decides when; the probation and the hiding itself are unchanged.
//!
//! **Exit.** Before the core stops its UI host, the Bars and the Docks play their entrance
//! backwards, then the host answers `shell.left`. [`leave`] only adds a bounded wait in front of
//! paths that already exist: whatever the host does, the core goes on after the budget exactly as
//! it did before. The caller decides whether the host may be asked at all: never a degraded,
//! crashed or exited host, which may be frozen.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use loof_ipc::shell::{ShellEvent, TOPIC};
use loof_ipc::{SurfaceId, ToUi};

use crate::publisher::Publisher;
use crate::taskbar::HidingStep;

/// Past this delay after the first Healthy status, the shell enters without the host's
/// `shell.ready`: the taskbar is handled as before, a few seconds late at worst.
pub(crate) const ENTER_TIMEOUT: Duration = Duration::from_secs(3);
/// Pace of the supervision until the shell has entered, so that a `shell.ready` is acted on within
/// a frame or three rather than half a second.
pub(crate) const ENTER_POLL: Duration = Duration::from_millis(50);
/// The short poll lasts this long at most for one host generation.
pub(crate) const ENTER_POLL_FOR: Duration = Duration::from_secs(20);

/// Where a host generation stands on its way in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Not entered yet: the taskbar is left as it is, the host's bands stay declared only.
    Waiting,
    /// This poll enters: the taskbar is handled, then the host is told `enter`.
    Enter,
    /// Entered: each poll handles the taskbar as before (a Save may turn the hiding on or off).
    Entered,
}

/// When one host generation enters: built afresh for each one, so it enters once.
#[derive(Debug, Default)]
pub(crate) struct Arrival {
    healthy_since: Option<Instant>,
    entered: bool,
    /// The first poll of this generation: the short poll counts from there.
    born: Option<Instant>,
}

impl Arrival {
    /// A Healthy poll at `now`; `ready`, the host said its surfaces are warm. Enters on the first
    /// Healthy poll that finds the host ready, or [`ENTER_TIMEOUT`] after the first Healthy one.
    pub(crate) fn healthy(&mut self, ready: bool, now: Instant) -> Phase {
        let since = *self.healthy_since.get_or_insert(now);
        if self.entered {
            Phase::Entered
        } else if ready || now.saturating_duration_since(since) >= ENTER_TIMEOUT {
            self.entered = true;
            Phase::Enter
        } else {
            Phase::Waiting
        }
    }

    /// How long the supervision sleeps between two polls: briefly until the shell has entered, and
    /// for [`ENTER_POLL_FOR`] at most. A host that never gets Healthy must not keep the core
    /// waking twenty times a second.
    pub(crate) fn poll(&mut self, watch: Duration, now: Instant) -> Duration {
        let born = *self.born.get_or_insert(now);
        if self.entered || now.saturating_duration_since(born) >= ENTER_POLL_FOR {
            watch
        } else {
            ENTER_POLL.min(watch)
        }
    }
}

/// What a Healthy poll does with the taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TaskbarMove {
    /// The shell has not entered: nothing yet.
    Wait,
    Hide,
    /// Hiding is wanted but refused (an update on probation, a fallback session).
    Refused,
    Release,
    Keep,
}

/// The taskbar's move at a Healthy poll: none before the shell enters, then the step
/// [`crate::taskbar::hiding_step`] asks for, the hiding subject to `may_hide` (read only when
/// hiding is due, as before: it may look at the update's transaction on disk).
pub(crate) fn taskbar_move(
    phase: Phase,
    step: HidingStep,
    may_hide: impl FnOnce() -> bool,
) -> TaskbarMove {
    match (phase, step) {
        (Phase::Waiting, _) => TaskbarMove::Wait,
        (_, HidingStep::Hide) if may_hide() => TaskbarMove::Hide,
        (_, HidingStep::Hide) => TaskbarMove::Refused,
        (_, HidingStep::Release) => TaskbarMove::Release,
        (_, HidingStep::Keep) => TaskbarMove::Keep,
    }
}

/// The generation whose host last said `shell.ready`.
static READY: Mutex<Option<u64>> = Mutex::new(None);

/// The host's `shell.ready`, received on its Popup connection: `{ "session": <generation> }`.
/// Without a generation it is ignored: an answer cannot be told from a previous host's.
pub(crate) fn note_ready(params: &serde_json::Value) {
    if let Some(generation) = params.get("session").and_then(serde_json::Value::as_u64) {
        *READY.lock().unwrap_or_else(PoisonError::into_inner) = Some(generation);
        eprintln!("[loof-core] host ready (generation {generation})");
    }
}

/// Whether the host of `generation` said its surfaces are warm.
pub(crate) fn ready_for(generation: u64) -> bool {
    *READY.lock().unwrap_or_else(PoisonError::into_inner) == Some(generation)
}

/// Bands a relaunched host left reserved, by window, for the next one to remove.
static STALE: Mutex<Vec<i64>> = Mutex::new(Vec::new());

/// The bands named in a `shell.left`: kept for the next host's `enter`.
fn keep_stale(params: &serde_json::Value) {
    let bands: Vec<i64> = params
        .get("bands")
        .and_then(serde_json::Value::as_array)
        .map(|bands| bands.iter().filter_map(serde_json::Value::as_i64).collect())
        .unwrap_or_default();
    if !bands.is_empty() {
        let mut stale = STALE.lock().unwrap_or_else(PoisonError::into_inner);
        stale.extend(bands);
        stale.sort_unstable();
        stale.dedup();
    }
}

/// Tells the host to reserve its bands and enter, with the stale bands of a previous host. `false`
/// when its Popup connection is not there: the host then reserves on its own after its delay.
fn enter(publisher: &Publisher) -> bool {
    let popup = SurfaceId::internal_popup();
    if !publisher.has_surface(&popup) {
        eprintln!("[loof-core] no Popup connection: the host enters on its own");
        return false;
    }
    let stale = std::mem::take(&mut *STALE.lock().unwrap_or_else(PoisonError::into_inner));
    eprintln!(
        "[loof-core] the shell enters ({} stale band(s))",
        stale.len()
    );
    let payload = serde_json::to_value(ShellEvent::Enter { stale }).unwrap_or_default();
    publisher.broadcast_to_surface(&popup, &ToUi::event(TOPIC, 0, payload));
    true
}

/// Items of a large surface: past eight items the Cascade's stagger tightens, so its exit lasts
/// the same for any larger count.
const LARGE_SURFACE_ITEMS: usize = 20;
/// Room for the host past its exit: the shared start, the last frame, the cloak and the answer.
const MARGIN: Duration = Duration::from_millis(400);
/// The wait never exceeds this, whatever the Cascade becomes.
const CAP: Duration = Duration::from_secs(2);

/// How long the core waits for the host's `shell.left`: the exit of a large surface (755 ms
/// today) plus [`MARGIN`], capped at [`CAP`].
pub(crate) fn budget() -> Duration {
    let exit = loof_style::entrance::exit_ms(LARGE_SURFACE_ITEMS).max(0.);
    (Duration::from_secs_f32(exit / 1000.) + MARGIN).min(CAP)
}

#[derive(Debug, Default)]
struct State {
    /// A leave is waiting for its answer.
    armed: bool,
    acknowledged: bool,
}

/// The host's answer to a leave, waited for on a condition variable.
#[derive(Debug)]
pub(crate) struct Acknowledgement {
    state: Mutex<State>,
    changed: Condvar,
}

impl Acknowledgement {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                armed: false,
                acknowledged: false,
            }),
            changed: Condvar::new(),
        }
    }

    /// A leave starts: an answer from before it does not count.
    fn arm(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.armed = true;
        state.acknowledged = false;
    }

    /// The host answered. Without a leave waiting, nothing happens.
    pub(crate) fn acknowledge(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.armed {
            state.acknowledged = true;
            self.changed.notify_all();
        }
    }

    /// Waits for the answer at most `budget`; whether it came.
    fn wait(&self, budget: Duration) -> bool {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, budget, |state| !state.acknowledged)
            .unwrap_or_else(PoisonError::into_inner);
        state.armed = false;
        state.acknowledged
    }
}

static ACKNOWLEDGEMENT: Acknowledgement = Acknowledgement::new();

/// The host's `shell.left`, received on its Popup connection, with the bands it leaves reserved
/// for its successor on a relaunch.
pub(crate) fn acknowledge(params: &serde_json::Value) {
    keep_stale(params);
    ACKNOWLEDGEMENT.acknowledge();
}

/// Asks the host to play the exit, then waits for its answer at most `budget`. `release`: the
/// surfaces give their bands back as they go (a stop, a hand-over), not on a relaunch. Whether the
/// host answered in time; `false` at once when its Popup connection is not there.
pub(crate) fn leave(publisher: &Publisher, release: bool, budget: Duration) -> bool {
    leave_with(&ACKNOWLEDGEMENT, publisher, release, budget)
}

fn leave_with(
    acknowledgement: &Acknowledgement,
    publisher: &Publisher,
    release: bool,
    budget: Duration,
) -> bool {
    let popup = SurfaceId::internal_popup();
    if !publisher.has_surface(&popup) {
        return false;
    }
    let started = Instant::now();
    acknowledgement.arm();
    let payload = serde_json::to_value(ShellEvent::Leave { release }).unwrap_or_default();
    publisher.broadcast_to_surface(&popup, &ToUi::event(TOPIC, 0, payload));
    let left = acknowledgement.wait(budget);
    if left {
        eprintln!("[loof-core] the surfaces left in {:?}", started.elapsed());
    } else {
        eprintln!("[loof-core] the host did not answer its exit within {budget:?}");
    }
    left
}

/// What the supervision needs to ask the host to leave.
pub(crate) struct Lifecycle {
    publisher: Arc<Publisher>,
}

impl Lifecycle {
    pub(crate) fn new(publisher: Arc<Publisher>) -> Self {
        Self { publisher }
    }

    /// [`leave`] within [`budget`].
    pub(crate) fn leave(&self, release: bool) -> bool {
        leave(&self.publisher, release, budget())
    }

    /// The taskbar is handled: the host reserves its bands and its surfaces enter.
    pub(crate) fn enter(&self) -> bool {
        enter(&self.publisher)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publisher::Outbox;

    /// A publisher with the host's Popup connection.
    fn with_popup() -> Publisher {
        let publisher = Publisher::new();
        publisher.add_connection(1, Arc::new(Outbox::new()));
        publisher.set_surface(1, &SurfaceId::internal_popup());
        publisher
    }

    #[test]
    fn the_budget_covers_a_large_exit_and_stays_bounded() {
        let budget = budget();
        assert!(budget >= Duration::from_millis(444 + 400), "{budget:?}");
        assert!(budget <= CAP);
    }

    #[test]
    fn a_host_that_does_not_answer_is_waited_for_its_budget_only() {
        let acknowledgement = Acknowledgement::new();
        let publisher = with_popup();
        let started = Instant::now();
        assert!(!leave_with(
            &acknowledgement,
            &publisher,
            true,
            Duration::from_millis(50)
        ));
        assert!(started.elapsed() >= Duration::from_millis(50));
    }

    #[test]
    fn an_answer_from_another_thread_ends_the_wait() {
        let acknowledgement = Arc::new(Acknowledgement::new());
        let publisher = with_popup();
        let answering = acknowledgement.clone();
        let host = std::thread::spawn(move || {
            // Answers as soon as a leave is waiting for it.
            loop {
                let armed = answering
                    .state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .armed;
                if armed {
                    answering.acknowledge();
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let started = Instant::now();
        assert!(leave_with(
            &acknowledgement,
            &publisher,
            false,
            Duration::from_secs(10)
        ));
        assert!(started.elapsed() < Duration::from_secs(10));
        host.join().unwrap();
    }

    #[test]
    fn an_answer_before_the_leave_does_not_count() {
        let acknowledgement = Acknowledgement::new();
        acknowledgement.acknowledge();
        let publisher = with_popup();
        assert!(!leave_with(
            &acknowledgement,
            &publisher,
            true,
            Duration::from_millis(10)
        ));
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn a_ready_host_enters_at_the_first_healthy_poll() {
        let t0 = Instant::now();
        let mut arrival = Arrival::default();
        assert_eq!(arrival.healthy(false, t0), Phase::Waiting);
        assert_eq!(arrival.healthy(true, t0 + ms(400)), Phase::Enter);
        // Once per generation: every later poll handles the taskbar as before.
        assert_eq!(arrival.healthy(true, t0 + ms(450)), Phase::Entered);
        assert_eq!(arrival.healthy(false, t0 + ms(9000)), Phase::Entered);
    }

    #[test]
    fn a_host_ready_before_the_session_is_healthy_enters_at_once() {
        let mut arrival = Arrival::default();
        assert_eq!(arrival.healthy(true, Instant::now()), Phase::Enter);
    }

    #[test]
    fn a_silent_host_enters_after_the_timeout_counted_from_the_first_healthy_poll() {
        let t0 = Instant::now();
        let mut arrival = Arrival::default();
        assert_eq!(arrival.healthy(false, t0), Phase::Waiting);
        assert_eq!(
            arrival.healthy(false, t0 + ENTER_TIMEOUT - ms(1)),
            Phase::Waiting
        );
        assert_eq!(arrival.healthy(false, t0 + ENTER_TIMEOUT), Phase::Enter);
        assert_eq!(arrival.healthy(false, t0 + ENTER_TIMEOUT), Phase::Entered);
    }

    #[test]
    fn the_supervision_polls_briefly_until_the_shell_entered() {
        let watch = ms(500);
        let t0 = Instant::now();
        let mut arrival = Arrival::default();
        assert_eq!(arrival.poll(watch, t0), ENTER_POLL);
        arrival.healthy(true, t0);
        assert_eq!(arrival.poll(watch, t0), watch);
    }

    #[test]
    fn a_host_that_never_enters_does_not_keep_the_short_poll() {
        let watch = ms(500);
        let t0 = Instant::now();
        let mut arrival = Arrival::default();
        assert_eq!(arrival.poll(watch, t0), ENTER_POLL);
        assert_eq!(arrival.poll(watch, t0 + ENTER_POLL_FOR), watch);
    }

    #[test]
    fn the_taskbar_waits_for_the_entrance_then_follows_the_hiding() {
        let never = || -> bool { panic!("not asked before the hiding is due") };
        assert_eq!(
            taskbar_move(Phase::Waiting, HidingStep::Hide, never),
            TaskbarMove::Wait
        );
        assert_eq!(
            taskbar_move(Phase::Enter, HidingStep::Hide, || true),
            TaskbarMove::Hide
        );
        // On probation the hiding is refused, the shell enters all the same.
        assert_eq!(
            taskbar_move(Phase::Enter, HidingStep::Hide, || false),
            TaskbarMove::Refused
        );
        // A Save turns the hiding off, then on again, while the shell runs.
        assert_eq!(
            taskbar_move(Phase::Entered, HidingStep::Release, never),
            TaskbarMove::Release
        );
        assert_eq!(
            taskbar_move(Phase::Entered, HidingStep::Keep, never),
            TaskbarMove::Keep
        );
        assert_eq!(
            taskbar_move(Phase::Entered, HidingStep::Hide, || true),
            TaskbarMove::Hide
        );
    }

    #[test]
    fn a_ready_counts_for_its_own_generation_only() {
        // A generation no other test uses: the record is shared by the whole process.
        note_ready(&serde_json::json!({ "session": 90_001 }));
        assert!(ready_for(90_001));
        assert!(!ready_for(90_002));
        note_ready(&serde_json::json!({}));
        assert!(ready_for(90_001), "a ready without a generation is ignored");
    }

    #[test]
    fn without_the_popup_connection_nothing_is_waited_for() {
        let acknowledgement = Acknowledgement::new();
        let started = Instant::now();
        assert!(!leave_with(
            &acknowledgement,
            &Publisher::new(),
            true,
            Duration::from_secs(10)
        ));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
