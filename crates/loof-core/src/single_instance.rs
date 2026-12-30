//! Session-scoped single-instance handoff for the native core.
//!
//! A second launch signals the running core, waits for its cooperative shutdown and acquires the
//! same named mutex before it can initialize any shell state. The replacement therefore reloads
//! configuration without ever overlapping providers, hooks or taskbar ownership.

use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, SetEvent,
    WaitForSingleObject,
};
use windows::core::PCWSTR;

const MUTEX_OBJECT: &str = loof_profile::CORE_INSTANCE_OBJECT;
const RESTART_EVENT_OBJECT: &str = "core.restart";
const TASKBAR_TAKEOVER_OBJECT: &str = "core.taskbar-takeover";
const HANDOFF_TIMEOUT: Duration = Duration::from_secs(20);

/// Instance names of the session profile, then the same names of the `loof` era: two profiles
/// never hand off to each other.
fn profile_names() -> std::io::Result<[(String, String); 2]> {
    let profile = loof_profile::Profile::current()
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
    Ok([
        (
            profile.object_name(MUTEX_OBJECT),
            profile.object_name(RESTART_EVENT_OBJECT),
        ),
        (
            profile.legacy_object_name(MUTEX_OBJECT),
            profile.legacy_object_name(RESTART_EVENT_OBJECT),
        ),
    ])
}

pub struct InstanceGuard {
    mutex: HANDLE,
    restart_event: HANDLE,
    owns_mutex: bool,
    /// Acquired from a running core that stopped for this one, not from an idle session.
    handed_over: bool,
    /// The instance of the `loof` era, held for the whole session: a core of that era
    /// still running hands over to this one through its own restart event, and one started later
    /// finds it taken and never runs next to this one. Always taken after the gloof instance, so
    /// two launchers acquire both in the same order.
    legacy: Option<Box<InstanceGuard>>,
}

impl InstanceGuard {
    pub fn acquire() -> std::io::Result<Self> {
        Self::acquire_both(HANDOFF_TIMEOUT)
    }

    /// Ask an existing core to stop and wait a bounded time for ownership. Velopack's fast
    /// callbacks use a shorter budget than an interactive restart because the updater terminates
    /// the callback after fifteen seconds.
    pub fn acquire_for_handoff(timeout: Duration) -> std::io::Result<Self> {
        Self::acquire_both(timeout)
    }

    /// Both instances within one `timeout`.
    fn acquire_both(timeout: Duration) -> std::io::Result<Self> {
        let deadline = std::time::Instant::now() + timeout;
        let [(mutex, event), (legacy_mutex, legacy_event)] = profile_names()?;
        let mut guard = Self::acquire_named(&mutex, &event, timeout)?;
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        guard.legacy = Some(Box::new(Self::acquire_named(
            &legacy_mutex,
            &legacy_event,
            remaining,
        )?));
        Ok(guard)
    }

    fn acquire_named(
        mutex_name: &str,
        event_name: &str,
        handoff_timeout: Duration,
    ) -> std::io::Result<Self> {
        let event_name = wide(event_name);
        // SAFETY: names are stable null-terminated buffers; handles are owned by the returned guard.
        // Auto-reset makes one request consumable by exactly one running owner and avoids a
        // reset-vs-signal race while two launchers establish their handles.
        let restart_event =
            unsafe { CreateEventW(None, false, false, PCWSTR(event_name.as_ptr())) }?;
        let mutex_name = wide(mutex_name);
        let mutex = match unsafe { CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) } {
            Ok(mutex) => mutex,
            Err(error) => {
                unsafe {
                    let _ = CloseHandle(restart_event);
                }
                return Err(error.into());
            }
        };
        let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

        let mut guard = Self {
            mutex,
            restart_event,
            owns_mutex: !already_running,
            handed_over: false,
            legacy: None,
        };
        if !already_running {
            return Ok(guard);
        }

        eprintln!("[loof-core] active instance detected -> cooperative handoff requested");
        unsafe { SetEvent(guard.restart_event) }?;
        let wait = unsafe { WaitForSingleObject(guard.mutex, duration_ms(handoff_timeout)) };
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            guard.owns_mutex = true;
            guard.handed_over = true;
            eprintln!("[loof-core] handoff acquired -> starting the replacement instance");
            Ok(guard)
        } else {
            let message = if wait == WAIT_TIMEOUT {
                format!(
                    "existing core did not complete cooperative handoff within {} seconds",
                    handoff_timeout.as_secs()
                )
            } else {
                format!("waiting for the existing core failed: {wait:?}")
            };
            Err(std::io::Error::other(message))
        }
    }

    /// This core replaces a running one, which stopped for it.
    pub fn handed_over(&self) -> bool {
        self.handed_over
    }

    pub fn restart_requested(&self) -> bool {
        (unsafe { WaitForSingleObject(self.restart_event, 0) }) == WAIT_OBJECT_0
    }

    pub fn wait_for_restart(&self, timeout: Duration) -> bool {
        (unsafe { WaitForSingleObject(self.restart_event, duration_ms(timeout)) }) == WAIT_OBJECT_0
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: only the acquiring thread owns/releases the mutex. Both handles are then closed
        // exactly once, after taskbar restoration and service shutdown in `main`.
        unsafe {
            if self.owns_mutex {
                let _ = ReleaseMutex(self.mutex);
            }
            let _ = CloseHandle(self.mutex);
            let _ = CloseHandle(self.restart_event);
        }
    }
}

/// A shell core about to replace the running one says it takes the taskbar over: held until
/// it owns the instance, this event tells the running core to leave the taskbar hidden through the
/// handoff. Any other requester (an update, a repair) announces nothing and gets it back as before.
pub struct TaskbarTakeover(HANDLE);

impl TaskbarTakeover {
    pub fn announce() -> Option<Self> {
        let profile = loof_profile::Profile::current().ok()?;
        Self::announce_named(&profile.object_name(TASKBAR_TAKEOVER_OBJECT))
    }

    fn announce_named(name: &str) -> Option<Self> {
        let name = wide(name);
        // SAFETY: stable null-terminated name; the handle is owned by the returned value.
        unsafe { CreateEventW(None, true, false, PCWSTR(name.as_ptr())) }
            .ok()
            .map(Self)
    }
}

impl Drop for TaskbarTakeover {
    fn drop(&mut self) {
        // SAFETY: handle owned by this value.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Is the core that asked this one to stop a shell core taking the taskbar over?
pub fn taskbar_taken_over() -> bool {
    loof_profile::Profile::current()
        .is_ok_and(|profile| taken_over_named(&profile.object_name(TASKBAR_TAKEOVER_OBJECT)))
}

fn taken_over_named(name: &str) -> bool {
    let name = wide(name);
    // SAFETY: stable null-terminated name; the handle is closed at once.
    match unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) } {
        Ok(handle) => {
            let _ = unsafe { CloseHandle(handle) };
            true
        }
        Err(_) => false,
    }
}

fn duration_ms(duration: Duration) -> u32 {
    duration.as_millis().min(u128::from(u32::MAX)) as u32
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_taskbar_takeover_is_seen_while_announced() {
        let name = format!("Local\\loof.core.test.takeover.{}", std::process::id());
        assert!(!taken_over_named(&name));
        let takeover = TaskbarTakeover::announce_named(&name).unwrap();
        assert!(taken_over_named(&name));
        drop(takeover);
        assert!(!taken_over_named(&name));
    }

    #[test]
    fn second_launch_signals_then_takes_ownership_after_clean_release() {
        let suffix = std::process::id();
        let mutex = format!("Local\\loof.core.test.mutex.{suffix}");
        let event = format!("Local\\loof.core.test.event.{suffix}");
        let first = InstanceGuard::acquire_named(&mutex, &event, Duration::from_secs(2)).unwrap();
        let (acquired_tx, acquired_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let second =
                InstanceGuard::acquire_named(&mutex, &event, Duration::from_secs(2)).unwrap();
            acquired_tx.send(()).unwrap();
            drop(second);
        });

        let mut restart_requested = false;
        for _ in 0..100 {
            if first.restart_requested() {
                restart_requested = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(restart_requested);
        assert!(
            acquired_rx.try_recv().is_err(),
            "replacement overlapped the owner"
        );
        drop(first);
        acquired_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        thread.join().unwrap();
    }

    /// A gloof core takes over from a core of the `loof` era through the legacy names,
    /// and keeps them so that such a core started later cannot run next to it.
    #[test]
    fn a_core_of_the_loof_era_hands_over_and_cannot_come_back() {
        let suffix = std::process::id();
        let legacy_mutex = format!("Local\\loof.core.test.legacy.mutex.{suffix}");
        let legacy_event = format!("Local\\loof.core.test.legacy.event.{suffix}");
        // A mutex belongs to the thread that acquired it: the old core runs on its own thread.
        let (ready_tx, ready_rx) = mpsc::channel();
        let (mutex, event) = (legacy_mutex.clone(), legacy_event.clone());
        let old = std::thread::spawn(move || {
            let guard =
                InstanceGuard::acquire_named(&mutex, &event, Duration::from_secs(2)).unwrap();
            ready_tx.send(()).unwrap();
            assert!(guard.wait_for_restart(Duration::from_secs(2)));
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let held =
            InstanceGuard::acquire_named(&legacy_mutex, &legacy_event, Duration::from_secs(2))
                .unwrap();
        old.join().unwrap();
        // An old core launched now signals an event nobody serves and gives up.
        let late = std::thread::spawn(move || {
            InstanceGuard::acquire_named(&legacy_mutex, &legacy_event, Duration::from_millis(100))
                .is_err()
        });
        assert!(late.join().unwrap());
        drop(held);
    }
}
