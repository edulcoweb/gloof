//! Hiding of the native taskbar: setting, upkeep, safety net.
//!
//! The native mechanics live in [`loof_winsys::taskbar`] (and its guard: we never touch a
//! `Shell_TrayWnd` that does not belong to `explorer.exe`, on pain of hiding our own
//! spy). Here: the **lifecycle**.
//!
//! **Upkeep rather than reaction.** Explorer recreates its bars on restart, on resolution
//! change and on monitor hot-plug. Rather than listening to `TaskbarCreated` — which the core
//! **emits itself** when the systray spy starts, and which would therefore have to be told apart
//! from ours — an **idempotent and cheap** hide is replayed at a fixed cadence: an already
//! hidden bar only costs an `IsWindowVisible`. A released Explorer reservation is
//! renegotiated only when the work area moves away from what its null band gives, or every 10 s:
//! the AppBar messages, relayed by the systray spy, were most of the cost at rest.
//!
//! Recovery is layered: normal restore, panic/SEH emergency show, durable ABM marker
//! consumed at the next startup, and the standalone `loof-rescue` binary. Restarting Explorer remains
//! the universal last resort because `SW_HIDE` does not survive shell recreation.

use std::io::{Error, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// One hide every 500 ms, the cadence of the systray's topmost timer. The loop sleeps on [`WAKE`]
/// in between, so that it exits at once when the hiding stops instead of waking up every 50 ms to
/// look (20 wake-ups per second at rest).
const ENFORCE_PERIOD: Duration = Duration::from_millis(500);
/// What [`restore`] leaves the upkeep loop to finish a hide in progress before showing the bar.
const RESTORE_GRACE: Duration = Duration::from_millis(100);

/// Is the hiding active? Goes to `false` **before** the restore, so that the upkeep loop does not
/// re-hide the bar we have just given back.
static HIDING: AtomicBool = AtomicBool::new(false);

/// The upkeep loop that may run: a loop started before the last [`spawn_taskbar_hider`] stops even
/// if the hiding came back on before it noticed the pause.
static HIDER_GENERATION: AtomicUsize = AtomicUsize::new(0);

/// Wakes the upkeep loop when the hiding stops.
static WAKE: Condvar = Condvar::new();
static WAKE_LOCK: Mutex<()> = Mutex::new(());

/// Stops the hiding and wakes the upkeep loop. Through [`WAKE_LOCK`], so that a loop about to wait
/// cannot miss the notification.
fn stop_hiding() -> bool {
    let was_hiding = HIDING.swap(false, Ordering::SeqCst);
    drop(WAKE_LOCK.lock());
    WAKE.notify_all();
    was_hiding
}

/// Does the configuration the shell runs ask for the taskbar to be hidden? It is set at launch and
/// by the Save that applies `hide_taskbar` without a restart, never by a preview: a draft
/// must not take the user's taskbar away or give it back. The supervision of the UI session reads it
/// at each poll and acts through [`hiding_step`].
#[cfg_attr(test, allow(dead_code))]
static WANTED: AtomicBool = AtomicBool::new(false);

// Under test, each test thread has its own wish: the tests that save a configuration run in
// parallel, and none of them may decide for another.
#[cfg(test)]
thread_local! {
    static WANTED_IN_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What the supervision does with the taskbar once the surfaces are ready.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum HidingStep {
    /// Hide it and keep it hidden (idempotent: [`spawn_taskbar_hider`] does nothing if already active).
    Hide,
    /// Give it back: the hiding was turned off while it was active.
    Release,
    /// Nothing to do.
    Keep,
}

/// The decision, apart from any native call: a hiding that is wanted is held, one that is not wanted
/// but active is released, and a taskbar that is neither is left alone.
pub fn hiding_step(wanted: bool, hiding: bool) -> HidingStep {
    match (wanted, hiding) {
        (true, _) => HidingStep::Hide,
        (false, true) => HidingStep::Release,
        (false, false) => HidingStep::Keep,
    }
}

/// Records whether the hiding is wanted. A candidate session owns no taskbar and keeps
/// it off. Returns what is now wanted.
pub fn set_wanted(wanted: bool) -> bool {
    let wanted = wanted && crate::candidate::owns_system_effects();
    #[cfg(test)]
    WANTED_IN_TEST.set(wanted);
    #[cfg(not(test))]
    WANTED.store(wanted, Ordering::SeqCst);
    wanted
}

/// See [`WANTED`].
pub fn wanted() -> bool {
    #[cfg(test)]
    return WANTED_IN_TEST.get();
    #[cfg(not(test))]
    WANTED.load(Ordering::SeqCst)
}

/// Is the upkeep loop hiding the taskbar right now?
pub fn is_hiding() -> bool {
    HIDING.load(Ordering::SeqCst)
}

/// The hiding was turned off while the shell runs: gives the taskbar back, marker included
/// ([`restore`] removes it once the state is returned), and forgets the baseline, so that a later
/// hiding records the state the taskbar has then, not the one of the launch.
pub fn release() {
    restore();
    INITIAL_ABM_STATE.store(NO_PREV_STATE, Ordering::SeqCst);
}

/// The previous core left the taskbar hidden for this one through a relaunch: it stays hidden
/// until the surfaces are ready, then [`settle_handoff`] hides it for this session or gives it back.
static INHERITED: AtomicBool = AtomicBool::new(false);

/// This core hands the session to a shell core that takes the taskbar over: it leaves the
/// taskbar hidden and its undo marker in place, and skips every later restore.
static LEFT_HIDDEN: AtomicBool = AtomicBool::new(false);

/// Sentinel: no auto-hide state to give back (either we did not set it, or it is already restored).
const NO_PREV_STATE: usize = usize::MAX;

/// **Previous** ABM state, remembered if — and only if — **we** set the auto-hide.
/// It persists across reboots: leaving it behind us would violate the "no persistent state"
/// criterion of the packaging workstream. If the user already had it, we leave it alone and nothing
/// is remembered.
static PREV_ABM_STATE: AtomicUsize = AtomicUsize::new(NO_PREV_STATE);

/// Pre-UI baseline for the lifetime of this core. UI generations may restore and recreate the
/// durable marker, but they must always reuse this value rather than sampling product-mutated state.
static INITIAL_ABM_STATE: AtomicUsize = AtomicUsize::new(NO_PREV_STATE);

fn recovery_marker_path() -> Option<PathBuf> {
    loof_profile::Profile::current()
        .ok()?
        .taskbar_recovery_marker()
}

fn remove_recovery_marker() {
    if let Some(path) = recovery_marker_path() {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!("[taskbar] could not delete the rescue marker ({error})")
            }
        }
    }
}

/// Claim the undo marker without ever replacing an earlier value. The marker is an undo log, not a
/// snapshot of the current mutated state: the first writer owns the pre-loof value until restore
/// consumes it. `create_new` makes that ownership atomic across process launches; contents are synced
/// before the caller is allowed to mutate Explorer.
fn claim_recovery_state(path: &Path, current: usize) -> std::io::Result<(usize, bool)> {
    fn read(path: &Path) -> std::io::Result<usize> {
        let contents = std::fs::read_to_string(path)?;
        loof_winsys::taskbar::parse_recovery_state(&contents).ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidData,
                format!("invalid taskbar recovery marker: {}", path.display()),
            )
        })
    }

    let parent = path
        .parent()
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "recovery marker has no parent"))?;
    std::fs::create_dir_all(parent)?;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => {
            let result = file
                .write_all(loof_winsys::taskbar::encode_recovery_state(current).as_bytes())
                .and_then(|()| file.flush())
                .and_then(|()| file.sync_all());
            if let Err(error) = result {
                drop(file);
                let _ = std::fs::remove_file(path);
                return Err(error);
            }
            Ok((current, true))
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            read(path).map(|previous| (previous, false))
        }
        Err(error) => Err(error),
    }
}

fn restore_marker() {
    let Some(path) = recovery_marker_path() else {
        return;
    };
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return;
    };
    let Some(previous) = loof_winsys::taskbar::parse_recovery_state(&contents) else {
        eprintln!("[taskbar] invalid rescue marker kept: {}", path.display());
        return;
    };
    if loof_winsys::taskbar::restore_autohide(previous) {
        remove_recovery_marker();
        eprintln!("[taskbar] self-repair: ABM state 0x{previous:02x} restored");
    }
}

/// Snapshot the durable ABM state before an installer handoff. The resident core may consume and
/// remove the marker during its cooperative shutdown, so the callback must carry this value to the
/// final rescue pass instead of trying to read the marker afterwards.
pub fn pending_recovery_state() -> Option<usize> {
    let path = recovery_marker_path()?;
    pending_recovery_state_from(&path)
}

fn pending_recovery_state_from(path: &Path) -> Option<usize> {
    let contents = std::fs::read_to_string(path).ok()?;
    loof_winsys::taskbar::parse_recovery_state(&contents)
}

/// Persist the pre-loof ABM state before UI startup can register product AppBars. The actual hide
/// remains readiness-gated; this only writes the undo record required to make that later mutation
/// reversible.
pub fn prepare_recovery_marker() -> std::io::Result<()> {
    if !crate::candidate::owns_system_effects() {
        return Err(std::io::Error::other("candidate session owns no taskbar"));
    }
    let current = loof_winsys::taskbar::recovery_state_to_restore()
        .ok_or_else(|| std::io::Error::other("Explorer taskbar is unavailable"))?;
    let marker = recovery_marker_path()
        .ok_or_else(|| std::io::Error::other("local data directory is unavailable"))?;
    let (previous, created) = claim_recovery_state(&marker, current)?;
    INITIAL_ABM_STATE.store(previous, Ordering::SeqCst);
    if created {
        eprintln!("[taskbar] initial ABM state 0x{previous:02x} recorded before the UI");
    }
    Ok(())
}

/// How long the core waits for Explorer's taskbar before giving up hiding for the session. At
/// logon, Windows starts the Startup folder after Explorer, but a slow or restarting
/// Explorer can still be late.
const EXPLORER_WAIT: Duration = Duration::from_secs(30);
const EXPLORER_FIRST_RETRY: Duration = Duration::from_millis(250);
const EXPLORER_MAX_RETRY: Duration = Duration::from_secs(4);

/// One step of the wait for Explorer.
#[derive(Debug, PartialEq, Eq)]
enum WaitStep {
    Ready,
    Sleep(Duration),
    GiveUp,
}

/// The bounded wait: a probe at once, then retries at growing intervals (250 ms doubling up to
/// 4 s), never sleeping past the budget.
struct ExplorerWait {
    budget: Duration,
    next: Duration,
}

impl ExplorerWait {
    fn new(budget: Duration) -> Self {
        Self {
            budget,
            next: EXPLORER_FIRST_RETRY,
        }
    }

    fn step(&mut self, elapsed: Duration, ready: bool) -> WaitStep {
        if ready {
            return WaitStep::Ready;
        }
        let Some(left) = self
            .budget
            .checked_sub(elapsed)
            .filter(|left| !left.is_zero())
        else {
            return WaitStep::GiveUp;
        };
        let sleep = self.next.min(left);
        self.next = (self.next * 2).min(EXPLORER_MAX_RETRY);
        WaitStep::Sleep(sleep)
    }
}

/// Runs the wait with an injected probe, clock and sleep. `Ok(waited)` once the probe succeeds,
/// `Err(waited)` when the budget is spent.
fn wait_with(
    budget: Duration,
    mut ready: impl FnMut() -> bool,
    mut elapsed: impl FnMut() -> Duration,
    mut sleep: impl FnMut(Duration),
) -> Result<Duration, Duration> {
    let mut wait = ExplorerWait::new(budget);
    loop {
        let ready_now = ready();
        let now = elapsed();
        match wait.step(now, ready_now) {
            WaitStep::Ready => return Ok(now),
            WaitStep::GiveUp => return Err(now),
            WaitStep::Sleep(duration) => sleep(duration),
        }
    }
}

/// Waits, bounded, until Explorer's taskbar exists, leaving it untouched (visible) meanwhile. Only
/// logs and records the wait; [`prepare_recovery_marker`] then decides whether hiding goes on.
pub fn wait_for_explorer() {
    if !crate::candidate::owns_system_effects() {
        return;
    }
    let start = std::time::Instant::now();
    let outcome = wait_with(
        EXPLORER_WAIT,
        || loof_winsys::taskbar::recovery_state_to_restore().is_some(),
        || start.elapsed(),
        std::thread::sleep,
    );
    match outcome {
        Ok(waited) if waited < EXPLORER_FIRST_RETRY => {}
        Ok(waited) => {
            eprintln!("[taskbar] Explorer ready after {} ms", waited.as_millis());
            crate::diagnostics::record(
                "explorer_wait",
                serde_json::json!({ "ready": true, "waited_ms": waited.as_millis() }),
            );
        }
        Err(waited) => {
            eprintln!(
                "[taskbar] Explorer absent after {} ms: the taskbar stays visible",
                waited.as_millis()
            );
            crate::diagnostics::record(
                "explorer_wait",
                serde_json::json!({ "ready": false, "waited_ms": waited.as_millis() }),
            );
        }
    }
}

/// After a handoff from a shell core that took the taskbar over: is it still hidden, its undo
/// marker in place? Then it is kept so, instead of the startup repair showing it for the few seconds
/// until the surfaces are ready.
pub fn keep_inherited_hidden() -> bool {
    let inherited = crate::candidate::owns_system_effects()
        && recovery_marker_path().is_some_and(|path| path.is_file())
        && loof_winsys::taskbar::native_hidden();
    INHERITED.store(inherited, Ordering::SeqCst);
    if inherited {
        eprintln!("[taskbar] kept hidden through the handoff");
    }
    inherited
}

/// The surfaces are ready: a taskbar inherited hidden that this session does not hide itself (on
/// probation, hiding refused) is given back, once.
pub fn settle_handoff() {
    if INHERITED.swap(false, Ordering::SeqCst) && !HIDING.load(Ordering::SeqCst) {
        restore();
    }
}

/// See [`LEFT_HIDDEN`].
pub fn leave_hidden() {
    LEFT_HIDDEN.store(true, Ordering::SeqCst);
    eprintln!("[taskbar] left hidden for the replacement core");
}

/// Level 3: every core launch repairs a previous unclean termination before starting services.
pub fn startup_repair() {
    if !crate::candidate::owns_system_effects() {
        return;
    }
    INHERITED.store(false, Ordering::SeqCst);
    stop_hiding();
    PREV_ABM_STATE.store(NO_PREV_STATE, Ordering::SeqCst);
    INITIAL_ABM_STATE.store(NO_PREV_STATE, Ordering::SeqCst);
    let repaired = recovery_marker_path()
        .is_some_and(|path| path.is_file())
        .then(loof_winsys::taskbar::repair_native_reservations)
        .unwrap_or(0);
    let shown = loof_winsys::taskbar::show_native();
    restore_marker();
    loof_winsys::taskbar::refresh_layout();
    if repaired > 0 {
        eprintln!("[taskbar] self-repair: {repaired} Explorer reservation(s) handed back");
    }
    if shown > 0 {
        eprintln!("[taskbar] self-repair: {shown} bar(s) shown again");
    }
}

/// Level 2: minimal best-effort operation suitable for panic/SEH paths. Persistent ABM recovery is
/// deliberately left to the durable marker consumed by the next launch or `loof-rescue`.
pub fn emergency_restore() {
    if !crate::candidate::owns_system_effects() {
        return;
    }
    // No lock on the panic path: a loop that misses the notification sees the flag within 500 ms.
    HIDING.store(false, Ordering::SeqCst);
    WAKE.notify_all();
    let _ = loof_winsys::taskbar::emergency_show_native();
    // The windows get their own minimize animation back.
    loof_winsys::flight::release_all();
}

/// Shows the taskbar first, then runs the hook installed before (the crash log, then the
/// default report): `main` installs this hook last so that nothing precedes the restoration.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        emergency_restore();
        previous(info);
    }));
}

/// Hides the taskbar and **keeps** it hidden. Dedicated thread, independent of UI restarts.
/// No effect if already started.
pub fn spawn_taskbar_hider() -> std::io::Result<()> {
    if !crate::candidate::owns_system_effects() {
        return Err(std::io::Error::other("candidate session owns no taskbar"));
    }
    if HIDING.swap(true, Ordering::SeqCst) {
        return Ok(()); // already active
    }
    // Apply the first transition synchronously. The supervisor may detect degradation immediately
    // after readiness; returning before the worker touched Explorer would create a restore/hide race.
    let sampled_state = loof_winsys::taskbar::recovery_state_to_restore();
    let initial_state = INITIAL_ABM_STATE.load(Ordering::SeqCst);
    let current_state = if initial_state != NO_PREV_STATE {
        initial_state
    } else if let Some(current) = sampled_state {
        current
    } else {
        HIDING.store(false, Ordering::SeqCst);
        return Err(std::io::Error::other("Explorer taskbar is unavailable"));
    };
    let Some(marker) = recovery_marker_path() else {
        HIDING.store(false, Ordering::SeqCst);
        return Err(std::io::Error::other("local data directory is unavailable"));
    };
    let (_, marker_created) = claim_recovery_state(&marker, current_state).inspect_err(|_| {
        HIDING.store(false, Ordering::SeqCst);
    })?;
    if let Some(prev) = loof_winsys::taskbar::autohide_state_to_restore() {
        if !loof_winsys::taskbar::enable_autohide() {
            HIDING.store(false, Ordering::SeqCst);
            if marker_created {
                remove_recovery_marker();
            }
            return Err(std::io::Error::other("Explorer taskbar is unavailable"));
        }
        PREV_ABM_STATE.store(prev, Ordering::SeqCst);
        eprintln!("[taskbar] auto-hide set (work area freed) — previous state remembered");
    }
    let released = loof_winsys::taskbar::release_native_reservations();
    if released > 0 {
        eprintln!("[taskbar] {released} leftover Explorer reservation(s) released");
    }
    let hidden = loof_winsys::taskbar::hide_native();
    if hidden > 0 {
        eprintln!("[taskbar] {hidden} native bar(s) hidden");
    }
    let generation = HIDER_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let active = move || {
        HIDING.load(Ordering::SeqCst) && HIDER_GENERATION.load(Ordering::SeqCst) == generation
    };
    std::thread::spawn(move || {
        crate::service_supervisor::describe_current_thread("loof-taskbar-hider");
        loof_winsys::watch_trace::name_thread("taskbar-hider");
        loop {
            if !active() {
                return;
            }
            // One turn per wake-up; the AppBar messages each turn sends are on the same line.
            loof_winsys::watch_trace::tick("upkeep turn");
            loof_winsys::watch_trace::report_if_due();
            let released = loof_winsys::watch_trace::measure(
                "release reservations",
                loof_winsys::taskbar::release_native_reservations,
            );
            if released > 0 {
                eprintln!(
                    "[taskbar] {released} leftover Explorer reservation(s) released after rebuild"
                );
            }
            let n = loof_winsys::taskbar::hide_native();
            if n > 0 {
                eprintln!("[taskbar] {n} native bar(s) hidden");
            }
            let guard = WAKE_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let _ = WAKE.wait_timeout_while(guard, ENFORCE_PERIOD, |_| active());
        }
    });
    Ok(())
}

/// **Safety net**: gives back the native taskbar **and its auto-hide setting**. To be called on
/// the core's clean shutdown. No effect if the hiding was never enabled.
///
/// The auto-hide is only removed **if we are the ones who set it**: if it pre-existed, it is the
/// user's setting and it survives us intact.
pub fn restore() {
    if !crate::candidate::owns_system_effects() || LEFT_HIDDEN.load(Ordering::SeqCst) {
        return;
    }
    INHERITED.store(false, Ordering::SeqCst);
    let was_hiding = stop_hiding();
    // Lets a hide in progress in the upkeep loop finish: without this grace period, it could
    // re-hide the bar between our `show_native` and its own exit.
    if was_hiding {
        std::thread::sleep(RESTORE_GRACE);
    }
    let restored_reservations = loof_winsys::taskbar::restore_native_reservations();
    let n = loof_winsys::taskbar::show_native();
    eprintln!("[taskbar] restore: {n} native bar(s) shown again");
    if restored_reservations > 0 {
        eprintln!("[taskbar] restore: {restored_reservations} Explorer reservation(s) handed back");
    }

    // `swap`: the restore of the ABM state happens only once, even if `restore` is replayed.
    let prev = PREV_ABM_STATE.swap(NO_PREV_STATE, Ordering::SeqCst);
    if prev != NO_PREV_STATE {
        if loof_winsys::taskbar::restore_autohide(prev) {
            remove_recovery_marker();
            eprintln!("[taskbar] auto-hide returned to its original state (0x{prev:02x})");
        }
    } else {
        restore_marker();
    }
    loof_winsys::taskbar::refresh_layout();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The decision of the supervision: what is wanted is held, what is no longer wanted is given
    /// back once, and nothing is touched when neither applies.
    #[test]
    fn the_hiding_follows_what_is_wanted() {
        assert_eq!(hiding_step(true, false), HidingStep::Hide);
        assert_eq!(hiding_step(true, true), HidingStep::Hide);
        assert_eq!(hiding_step(false, true), HidingStep::Release);
        assert_eq!(hiding_step(false, false), HidingStep::Keep);
    }

    /// An unconditional restore keeps the state machine inactive when no hide was requested.
    #[test]
    fn restore_keeps_hiding_disabled_when_never_hidden() {
        assert!(!HIDING.load(Ordering::SeqCst));
        restore(); // must not call show_native (no bar touched)
        assert!(!HIDING.load(Ordering::SeqCst));
    }

    /// A **pre-existing** auto-hide must never be removed: it is the user's setting.
    /// The sentinel is the invariant that expresses it — nothing remembered, hence nothing to undo.
    #[test]
    fn nothing_to_restore_when_autohide_was_already_set() {
        assert_eq!(
            PREV_ABM_STATE.load(Ordering::SeqCst),
            NO_PREV_STATE,
            "no ABM state may be remembered until we set auto-hide ourselves"
        );
    }

    /// Runs [`wait_with`] on a fake clock: the probe turns ready at `ready_at` (never if `None`).
    fn simulate(
        budget: Duration,
        ready_at: Option<Duration>,
    ) -> (Result<Duration, Duration>, Vec<Duration>) {
        let clock = std::cell::Cell::new(Duration::ZERO);
        let mut sleeps = Vec::new();
        let outcome = wait_with(
            budget,
            || ready_at.is_some_and(|at| clock.get() >= at),
            || clock.get(),
            |duration| {
                sleeps.push(duration);
                clock.set(clock.get() + duration);
            },
        );
        (outcome, sleeps)
    }

    #[test]
    fn a_present_explorer_costs_no_wait() {
        assert_eq!(
            simulate(EXPLORER_WAIT, Some(Duration::ZERO)),
            (Ok(Duration::ZERO), Vec::new())
        );
    }

    #[test]
    fn a_late_explorer_is_found_by_the_backoff() {
        let (outcome, sleeps) = simulate(EXPLORER_WAIT, Some(Duration::from_secs(5)));
        let ms = Duration::from_millis;
        assert_eq!(sleeps, [ms(250), ms(500), ms(1000), ms(2000), ms(4000)]);
        assert_eq!(outcome, Ok(ms(7750)));
    }

    #[test]
    fn an_absent_explorer_is_given_up_exactly_at_the_budget() {
        let (outcome, sleeps) = simulate(EXPLORER_WAIT, None);
        assert_eq!(outcome, Err(EXPLORER_WAIT));
        assert!(sleeps.iter().all(|sleep| *sleep <= EXPLORER_MAX_RETRY));
        assert_eq!(sleeps.iter().sum::<Duration>(), EXPLORER_WAIT);
        // The last sleep is cut to the budget instead of overshooting it.
        let (outcome, sleeps) = simulate(Duration::from_millis(600), None);
        assert_eq!(outcome, Err(Duration::from_millis(600)));
        assert_eq!(
            sleeps,
            [Duration::from_millis(250), Duration::from_millis(350)]
        );
        // No budget: one probe, no sleep.
        assert_eq!(
            simulate(Duration::ZERO, None),
            (Err(Duration::ZERO), Vec::new())
        );
    }

    #[test]
    fn recovery_marker_keeps_the_first_pre_mutation_state() {
        let directory =
            std::env::temp_dir().join(format!("loof-taskbar-first-writer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let marker = directory.join(loof_profile::TASKBAR_RECOVERY_MARKER_FILE);

        assert_eq!(claim_recovery_state(&marker, 0).unwrap(), (0, true));
        assert_eq!(claim_recovery_state(&marker, 1).unwrap(), (0, false));
        assert_eq!(pending_recovery_state_from(&marker), Some(0));

        std::fs::remove_dir_all(directory).unwrap();
    }
}
