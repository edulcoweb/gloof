//! Ownership and lifecycle for the core's long-lived background services.
//!
//! Every service runs inside a restart loop owned by [`ServiceSupervisor`]. The service body gets a
//! cooperative [`ServiceContext`] for cancellation, interruptible waits and health heartbeats. An
//! unexpected return or panic is retried with bounded exponential backoff. Shutdown signals all
//! services first and then joins every worker; no registered service is detached, except right
//! before the process exits ([`ServiceSupervisor::shutdown_before_exit`]).

use std::any::Any;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{COINIT, CoIncrementMTAUsage, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadDescription};
use windows::core::PCWSTR;

const BACKOFF_INITIAL: Duration = Duration::from_millis(200);
const BACKOFF_MAX: Duration = Duration::from_secs(5);

pub(crate) fn describe_current_thread(name: &str) {
    let wide = name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let _ = unsafe { SetThreadDescription(GetCurrentThread(), PCWSTR(wide.as_ptr())) };
}

/// Balances one successful `CoInitializeEx` for restartable service generations.
pub struct ComApartment;

impl ComApartment {
    pub fn initialize(mode: COINIT) -> Result<Self, String> {
        keep_com_loaded();
        unsafe { CoInitializeEx(None, mode) }
            .ok()
            .map(|()| Self)
            .map_err(|error| format!("COM apartment initialization failed: {error}"))
    }
}

/// Keeps COM loaded for the rest of the process, from the first apartment on.
///
/// Shell icon extraction loads shell extensions into the process. When a transient apartment that
/// loaded them is the last one, its `CoUninitialize` tears COM down and unloads those DLLs while
/// their own threads still run: the process dies later with an access violation. An
/// MTA usage reference that is never released keeps COM up, whichever apartments come and go.
fn keep_com_loaded() {
    static KEEP: std::sync::Once = std::sync::Once::new();
    KEEP.call_once(|| match unsafe { CoIncrementMTAUsage() } {
        // The cookie is never passed to `CoDecrementMTAUsage`: the reference lives as long as
        // the process.
        Ok(_) => {}
        Err(error) => eprintln!("[loof-core] COM usage reference unavailable ({error})"),
    });
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ServicePhase {
    Starting,
    Running,
    Unresponsive,
    Backoff,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct ServiceHealth {
    pub phase: ServicePhase,
    pub restarts: u64,
    pub heartbeat_age: Duration,
    pub last_failure: Option<String>,
}

#[derive(Debug)]
struct HealthEntry {
    phase: ServicePhase,
    restarts: u64,
    last_heartbeat: Instant,
    last_failure: Option<String>,
}

#[derive(Default)]
struct StopSignal {
    requested: AtomicBool,
    mutex: Mutex<()>,
    wake: Condvar,
    /// Run once when the stop is requested, for services that block on something a `Condvar`
    /// cannot wake (a Windows message loop).
    callbacks: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl StopSignal {
    fn request(&self) {
        // Hold the paired mutex while signaling: without it, notify_all can fire in the window between
        // wait()'s predicate check and its actual park (wait() holds the mutex there, but a lock-free
        // signaller is not ordered against the park), so the wakeup is lost and the worker sleeps the
        // full interval — stalling cooperative shutdown past the single-instance handoff timeout.
        let guard = self.mutex.lock().unwrap_or_else(|e| e.into_inner());
        self.requested.store(true, Ordering::Release);
        self.wake.notify_all();
        drop(guard);
        let callbacks =
            std::mem::take(&mut *self.callbacks.lock().unwrap_or_else(|e| e.into_inner()));
        for callback in callbacks {
            callback();
        }
    }

    /// Runs `callback` when the stop is requested: at once if it already was.
    fn on_request(&self, callback: Box<dyn FnOnce() + Send>) {
        let mut callbacks = self.callbacks.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_requested() {
            drop(callbacks);
            callback();
        } else {
            callbacks.push(callback);
        }
    }

    fn is_requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    fn wait(&self, duration: Duration) -> bool {
        if self.is_requested() {
            return false;
        }
        let guard = self.mutex.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_requested() {
            return false;
        }
        let _ = self
            .wake
            .wait_timeout_while(guard, duration, |_| !self.is_requested())
            .unwrap_or_else(|e| e.into_inner());
        !self.is_requested()
    }
}

/// Cooperative control handed to one service generation.
#[derive(Clone)]
pub struct ServiceContext {
    stop: Arc<StopSignal>,
    health: Arc<Mutex<HealthEntry>>,
}

impl ServiceContext {
    /// Returns `true` once global shutdown has been requested.
    pub fn is_stopping(&self) -> bool {
        self.stop.is_requested()
    }

    /// Runs `callback`, once, when global shutdown is requested (at once if it already was). For a
    /// service blocked in a Windows message loop: the callback posts the message that ends it, so
    /// that no timer has to wake the loop just to look at [`ServiceContext::is_stopping`].
    pub fn on_stop(&self, callback: impl FnOnce() + Send + 'static) {
        self.stop.on_request(Box::new(callback));
    }

    /// Records progress. Long-lived services should call this at least once per normal poll/timer.
    pub fn heartbeat(&self) {
        let mut health = self.health.lock().unwrap_or_else(|e| e.into_inner());
        health.phase = ServicePhase::Running;
        health.last_heartbeat = Instant::now();
    }

    /// Declares that this service blocks on an event and has nothing to report while it waits (a
    /// message loop): no heartbeat is expected of it, so it is never reported unresponsive.
    pub fn parked(&self) {
        let mut health = self.health.lock().unwrap_or_else(|e| e.into_inner());
        health.phase = ServicePhase::Running;
        let far = Duration::from_secs(30 * 24 * 3600);
        health.last_heartbeat = Instant::now().checked_add(far).unwrap_or_else(Instant::now);
    }

    /// Interruptible replacement for `thread::sleep`. Returns `false` when shutdown was requested.
    ///
    /// A deliberate wait is progress: the next heartbeat is expected at its end, so a slow poll
    /// (disk, every 15 s) is not reported as unresponsive while it sleeps.
    pub fn wait(&self, duration: Duration) -> bool {
        self.expect_wait(duration);
        self.stop.wait(duration)
    }

    /// Declares a deliberate wait this service makes on its own condition variable: the next
    /// heartbeat is expected at its end, as for [`Self::wait`].
    pub fn expect_wait(&self, duration: Duration) {
        let mut health = self.health.lock().unwrap_or_else(|e| e.into_inner());
        let wake = Instant::now() + duration;
        if wake > health.last_heartbeat {
            health.last_heartbeat = wake;
        }
    }
}

/// Owns all registered background services and joins them during shutdown or drop.
pub struct ServiceSupervisor {
    stop: Arc<StopSignal>,
    health: BTreeMap<String, Arc<Mutex<HealthEntry>>>,
    workers: Vec<(String, JoinHandle<()>)>,
}

impl ServiceSupervisor {
    pub fn new() -> Self {
        Self {
            stop: Arc::new(StopSignal::default()),
            health: BTreeMap::new(),
            workers: Vec::new(),
        }
    }

    /// Registers and starts one persistent service.
    pub fn spawn<F>(&mut self, name: impl Into<String>, service: F)
    where
        F: Fn(ServiceContext) -> Result<(), String> + Send + 'static,
    {
        let name = name.into();
        assert!(
            !self.health.contains_key(&name),
            "duplicate service: {name}"
        );
        let health = Arc::new(Mutex::new(HealthEntry {
            phase: ServicePhase::Starting,
            restarts: 0,
            last_heartbeat: Instant::now(),
            last_failure: None,
        }));
        self.health.insert(name.clone(), health.clone());
        let stop = self.stop.clone();
        let thread_health = health.clone();
        let thread_name = name.clone();
        let worker = thread::Builder::new()
            .name(format!("loof-{name}"))
            .spawn(move || {
                describe_current_thread(&format!("loof-{thread_name}"));
                let context = ServiceContext {
                    stop: stop.clone(),
                    health: thread_health.clone(),
                };
                let mut backoff = BACKOFF_INITIAL;
                while !context.is_stopping() {
                    {
                        let mut state = thread_health.lock().unwrap_or_else(|e| e.into_inner());
                        state.phase = ServicePhase::Starting;
                        state.last_heartbeat = Instant::now();
                    }
                    let started = Instant::now();
                    let outcome = catch_unwind(AssertUnwindSafe(|| service(context.clone())));
                    if context.is_stopping() {
                        break;
                    }
                    let failure = match outcome {
                        Ok(Ok(())) => "service exited unexpectedly".to_string(),
                        Ok(Err(error)) => error,
                        Err(payload) => format!("panic: {}", panic_message(payload)),
                    };
                    if started.elapsed() >= Duration::from_secs(30) {
                        backoff = BACKOFF_INITIAL;
                    }
                    {
                        let mut state = thread_health.lock().unwrap_or_else(|e| e.into_inner());
                        state.phase = ServicePhase::Backoff;
                        state.restarts = state.restarts.saturating_add(1);
                        state.last_failure = Some(failure.clone());
                    }
                    eprintln!(
                        "[loof-core] service {thread_name} stopped ({failure}) -> restarting in {backoff:?}"
                    );
                    if !context.wait(backoff) {
                        break;
                    }
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
                thread_health
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .phase = ServicePhase::Stopped;
            })
            .unwrap_or_else(|error| panic!("cannot start service {name}: {error}"));
        self.workers.push((name, worker));
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn health(&self) -> BTreeMap<String, ServiceHealth> {
        let now = Instant::now();
        self.health
            .iter()
            .map(|(name, entry)| {
                let entry = entry.lock().unwrap_or_else(|e| e.into_inner());
                (
                    name.clone(),
                    ServiceHealth {
                        phase: entry.phase,
                        restarts: entry.restarts,
                        heartbeat_age: now.saturating_duration_since(entry.last_heartbeat),
                        last_failure: entry.last_failure.clone(),
                    },
                )
            })
            .collect()
    }

    /// Marks and logs services whose cooperative heartbeat has gone stale. A stalled Rust thread
    /// cannot be killed safely; it remains visible as unresponsive while exits and panics are
    /// restarted by the owning worker.
    pub fn warn_unhealthy(&self, max_age: Duration) {
        let now = Instant::now();
        for (name, entry) in &self.health {
            let mut entry = entry.lock().unwrap_or_else(|e| e.into_inner());
            let age = now.saturating_duration_since(entry.last_heartbeat);
            if entry.phase == ServicePhase::Running && age > max_age {
                entry.phase = ServicePhase::Unresponsive;
                eprintln!(
                    "[loof-core] service {name} without a heartbeat for {age:?} (preemptive kill unsafe)"
                );
            }
        }
    }

    /// Signals every service, then joins every owned worker.
    pub fn shutdown(&mut self) {
        if self.workers.is_empty() {
            return;
        }
        self.report_health();
        self.stop.request();
        for (name, worker) in self.workers.drain(..) {
            if worker.join().is_err() {
                eprintln!("[loof-core] service {name} ended on a panic outside the supervisor");
            }
        }
    }

    /// Signals every service, then joins each one within a `grace` they all share, right before the
    /// process exits. A service caught in a call it cannot interrupt (the notifications read,
    /// seconds of RPC; the icons of the window seed) would otherwise hold a restart for as long: the
    /// process exit ends it, and nothing runs after it.
    pub fn shutdown_before_exit(&mut self, grace: Duration) {
        if self.workers.is_empty() {
            return;
        }
        self.report_health();
        self.stop.request();
        let requested = Instant::now();
        let deadline = requested + grace;
        for (name, worker) in self.workers.drain(..) {
            while !worker.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            let waited = requested.elapsed();
            // The services slow to stop, which the grace is set from.
            if waited > Duration::from_millis(50) {
                crate::diagnostics::record(
                    "service_stop",
                    serde_json::json!({
                        "service": name,
                        "waited_ms": waited.as_millis(),
                        "stopped": worker.is_finished(),
                    }),
                );
            }
            if !worker.is_finished() {
                eprintln!(
                    "[loof-core] service {name} still busy at exit: the process exit ends it"
                );
                crate::diagnostics::record(
                    "service_left_at_exit",
                    serde_json::json!({ "service": name, "grace_ms": grace.as_millis() }),
                );
            } else if worker.join().is_err() {
                eprintln!("[loof-core] service {name} ended on a panic outside the supervisor");
            }
        }
    }

    fn report_health(&self) {
        for (name, health) in self.health() {
            if health.restarts > 0 || health.heartbeat_age > Duration::from_secs(10) {
                eprintln!(
                    "[loof-core] service {name} summary: phase={:?}, restarts={}, heartbeat={:?}, last failure={}",
                    health.phase,
                    health.restarts,
                    health.heartbeat_age,
                    health.last_failure.as_deref().unwrap_or("none")
                );
            }
        }
    }
}

impl Drop for ServiceSupervisor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string payload".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn shutdown_interrupts_wait_and_joins() {
        let started = Arc::new(AtomicBool::new(false));
        let exited = Arc::new(AtomicBool::new(false));
        let worker_started = started.clone();
        let worker_exited = exited.clone();
        let mut supervisor = ServiceSupervisor::new();
        supervisor.spawn("waiter", move |context| {
            worker_started.store(true, Ordering::Release);
            while context.wait(Duration::from_secs(60)) {
                context.heartbeat();
            }
            worker_exited.store(true, Ordering::Release);
            Ok(())
        });
        let deadline = Instant::now() + Duration::from_secs(1);
        while !started.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::yield_now();
        }
        supervisor.shutdown();
        assert!(started.load(Ordering::Acquire));
        assert!(exited.load(Ordering::Acquire));
        assert!(supervisor.workers.is_empty());
    }

    #[test]
    fn a_shutdown_before_exit_waits_no_longer_than_its_grace() {
        let (started, ready) = std::sync::mpsc::channel::<()>();
        let mut supervisor = ServiceSupervisor::new();
        supervisor.spawn("cooperative", |context| {
            while context.wait(Duration::from_secs(60)) {}
            Ok(())
        });
        // Caught in a call it cannot interrupt, like a read of the notifications.
        supervisor.spawn("busy", move |_| {
            let _ = started.send(());
            thread::sleep(Duration::from_secs(3));
            Ok(())
        });
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
        let stopping = Instant::now();
        supervisor.shutdown_before_exit(Duration::from_millis(200));
        assert!(stopping.elapsed() < Duration::from_secs(1));
        assert!(supervisor.workers.is_empty());
        assert_eq!(
            supervisor.health()["cooperative"].phase,
            ServicePhase::Stopped
        );
    }

    #[test]
    fn on_stop_callbacks_run_at_shutdown_and_at_once_when_late() {
        let ran = Arc::new(AtomicUsize::new(0));
        let (started, release) = std::sync::mpsc::channel::<()>();
        let service_ran = ran.clone();
        let mut supervisor = ServiceSupervisor::new();
        supervisor.spawn("blocked", move |context| {
            let counter = service_ran.clone();
            context.on_stop(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            });
            let _ = started.send(());
            // A service blocked on something else than the supervisor's own condvar.
            while context.wait(Duration::from_secs(60)) {}
            Ok(())
        });
        release.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(ran.load(Ordering::SeqCst), 0);
        supervisor.shutdown();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        // After the stop, a late registration runs immediately.
        let late = ran.clone();
        supervisor.stop.on_request(Box::new(move || {
            late.fetch_add(10, Ordering::SeqCst);
        }));
        assert_eq!(ran.load(Ordering::SeqCst), 11);
    }

    #[test]
    fn panic_is_restarted_and_reported() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let service_attempts = attempts.clone();
        let mut supervisor = ServiceSupervisor::new();
        supervisor.spawn("panicker", move |context| {
            let attempt = service_attempts.fetch_add(1, Ordering::SeqCst);
            if attempt == 0 {
                panic!("boom");
            }
            while context.wait(Duration::from_millis(10)) {
                context.heartbeat();
            }
            Ok(())
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while attempts.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let health = supervisor.health();
        assert!(attempts.load(Ordering::SeqCst) >= 2);
        assert_eq!(health["panicker"].restarts, 1);
        assert!(
            health["panicker"]
                .last_failure
                .as_deref()
                .unwrap()
                .contains("boom")
        );
        supervisor.shutdown();
    }

    /// Waits for the service thread to start: a fixed delay is too short on a loaded machine.
    fn wait_running(supervisor: &ServiceSupervisor, name: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while supervisor.health()[name].phase != ServicePhase::Running && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn heartbeat_is_observable() {
        let mut supervisor = ServiceSupervisor::new();
        supervisor.spawn("healthy", move |context| {
            context.heartbeat();
            while context.wait(Duration::from_millis(10)) {}
            Ok(())
        });
        wait_running(&supervisor, "healthy");
        let health = supervisor.health();
        assert_eq!(health["healthy"].phase, ServicePhase::Running);
        assert!(health["healthy"].heartbeat_age < Duration::from_secs(1));
        supervisor.shutdown();
    }

    #[test]
    fn an_expected_wait_is_not_a_stall() {
        let mut supervisor = ServiceSupervisor::new();
        let (release, released) = std::sync::mpsc::channel::<()>();
        supervisor.spawn("own-wait", move |context| {
            context.heartbeat();
            context.expect_wait(Duration::from_secs(60));
            let _ = released.recv();
            Ok(())
        });
        wait_running(&supervisor, "own-wait");
        let deadline = Instant::now() + Duration::from_secs(5);
        while supervisor.health()["own-wait"].heartbeat_age > Duration::ZERO
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
        supervisor.warn_unhealthy(Duration::ZERO);
        assert_eq!(supervisor.health()["own-wait"].phase, ServicePhase::Running);
        drop(release);
        supervisor.shutdown();
    }

    #[test]
    fn a_long_wait_is_not_a_stall() {
        let mut supervisor = ServiceSupervisor::new();
        supervisor.spawn("slow", move |context| {
            context.heartbeat();
            while context.wait(Duration::from_secs(60)) {}
            Ok(())
        });
        wait_running(&supervisor, "slow");
        supervisor.warn_unhealthy(Duration::ZERO);
        assert_eq!(supervisor.health()["slow"].phase, ServicePhase::Running);
        supervisor.shutdown();
    }
}
