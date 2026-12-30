//! The registry side of the Windows Update Module: the two keys Windows creates while it
//! waits for a restart, watched without a timer, and the active hours.
//!
//! `RebootRequired` (Windows Update) and `RebootPending` (Component Based Servicing) exist only
//! while a restart is due. Creating or deleting a key is a change of NAME of its parent, which
//! `RegNotifyChangeKeyValue` reports to an event: the provider sleeps on those events and costs
//! nothing between two changes.

use std::sync::Arc;

use loof_ipc::windows_update::ActiveHours;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_QUERY_VALUE, REG_DWORD, REG_NOTIFY_CHANGE_NAME,
    REG_NOTIFY_THREAD_AGNOSTIC, REG_VALUE_TYPE, RegCloseKey, RegNotifyChangeKeyValue,
    RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::core::{PCWSTR, w};

/// The key that exists while Windows Update waits for a restart, and its parent.
const UPDATE_PARENT: PCWSTR =
    w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update");
const UPDATE_KEY: PCWSTR =
    w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired");
/// The same for servicing (cumulative updates, features, drivers).
const SERVICING_PARENT: PCWSTR =
    w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing");
const SERVICING_KEY: PCWSTR =
    w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending");
/// Where Windows keeps the active hours (`ActiveHoursStart`, `ActiveHoursEnd`).
const UX_SETTINGS: PCWSTR = w!(r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings");

/// An event handle, closed with its last owner.
pub(super) struct Event(HANDLE);

// SAFETY: an event handle may be signalled and waited on from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    /// An auto-reset event, not signalled.
    pub(super) fn new() -> Result<Arc<Self>, String> {
        unsafe { CreateEventW(None, false, false, None) }
            .map(|handle| Arc::new(Self(handle)))
            .map_err(|error| format!("event unavailable: {error}"))
    }

    pub(super) fn signal(&self) {
        // SAFETY: the handle is owned by `self`.
        unsafe {
            let _ = SetEvent(self.0);
        }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by `self` and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Whether the key `path` of the local machine exists.
fn exists(path: PCWSTR) -> bool {
    let mut key = HKEY::default();
    // SAFETY: `path` is a constant NUL-terminated string; the key is closed right away.
    let opened =
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, None, KEY_QUERY_VALUE, &mut key) };
    if opened.is_ok() {
        unsafe {
            let _ = RegCloseKey(key);
        }
        true
    } else {
        false
    }
}

/// Whether Windows waits for a restart now: either key exists.
pub(super) fn restart_required() -> bool {
    exists(UPDATE_KEY) || exists(SERVICING_KEY)
}

/// A DWORD value of the key `path`, `None` when it is absent or of another type.
fn dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut key = HKEY::default();
    // SAFETY: constant strings and local buffers; the key is closed before returning.
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, None, KEY_QUERY_VALUE, &mut key).is_err() {
            return None;
        }
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        let mut kind = REG_VALUE_TYPE::default();
        let read = RegQueryValueExW(
            key,
            name,
            None,
            Some(&mut kind),
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        );
        let _ = RegCloseKey(key);
        (read.is_ok() && kind == REG_DWORD && size == 4).then_some(value)
    }
}

/// The active hours of the user, `None` when Windows has none stored.
pub(super) fn active_hours() -> Option<ActiveHours> {
    hours_of(
        dword(UX_SETTINGS, w!("ActiveHoursStart")),
        dword(UX_SETTINGS, w!("ActiveHoursEnd")),
    )
}

/// The active hours from the two values: whole hours of the day, and not the same hour twice.
pub(super) fn hours_of(start: Option<u32>, end: Option<u32>) -> Option<ActiveHours> {
    let (start, end) = (start?, end?);
    (start < 24 && end < 24 && start != end).then_some(ActiveHours {
        start: start as u8,
        end: end as u8,
    })
}

/// A key watched for the creation and deletion of its children.
struct Watch {
    key: HKEY,
    event: Arc<Event>,
}

impl Watch {
    fn open(path: PCWSTR) -> Result<Self, String> {
        let event = Event::new()?;
        let mut key = HKEY::default();
        // SAFETY: a constant NUL-terminated path and a local key handle.
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, None, KEY_NOTIFY, &mut key) }
            .ok()
            .map_err(|error| format!("registry key unavailable: {error}"))?;
        let watch = Self { key, event };
        watch.arm()?;
        Ok(watch)
    }

    /// Asks Windows to signal the event at the next change of name. A signal is consumed by one
    /// change: this is called again before the state is read, so that nothing falls in between.
    fn arm(&self) -> Result<(), String> {
        // SAFETY: the key and the event are owned by `self`; the registration is not tied to the
        // thread (REG_NOTIFY_THREAD_AGNOSTIC), so it outlives a restarted service generation.
        unsafe {
            RegNotifyChangeKeyValue(
                self.key,
                false,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_THREAD_AGNOSTIC,
                Some(self.event.0),
                true,
            )
        }
        .ok()
        .map_err(|error| format!("registry watch refused: {error}"))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: closing the key also cancels its registration; the event is released after.
        unsafe {
            let _ = RegCloseKey(self.key);
        }
    }
}

/// What the provider slept on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Woken {
    /// A key was created or deleted under one of the two parents.
    Changed,
    /// The core is stopping.
    Stop,
    /// The time ran out.
    Timeout,
}

/// The two parents, watched while a Bar declares the Module.
pub(super) struct Watches {
    watches: [Watch; 2],
    stop: Arc<Event>,
}

impl Watches {
    /// Opens and arms both parents; `stop` is the event that ends the wait.
    pub(super) fn start(stop: Arc<Event>) -> Result<Self, String> {
        Ok(Self {
            watches: [Watch::open(UPDATE_PARENT)?, Watch::open(SERVICING_PARENT)?],
            stop,
        })
    }

    /// Sleeps until a key changes, the core stops, or `timeout_ms` passes. A change is re-armed
    /// before it is returned, so that the state the caller then reads is never older than the
    /// registration.
    pub(super) fn wait(&self, timeout_ms: u32) -> Woken {
        let handles = [
            self.stop.0,
            self.watches[0].event.0,
            self.watches[1].event.0,
        ];
        // SAFETY: the handles are owned by the events this value keeps alive.
        let woken = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
        if woken == WAIT_FAILED {
            return Woken::Timeout;
        }
        match woken.0.wrapping_sub(WAIT_OBJECT_0.0) {
            0 => Woken::Stop,
            at @ 1..=2 => {
                if let Err(error) = self.watches[at as usize - 1].arm() {
                    eprintln!("[windows_update] {error}");
                }
                Woken::Changed
            }
            _ => Woken::Timeout,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_active_hours_are_two_different_hours_of_the_day() {
        assert_eq!(
            hours_of(Some(8), Some(18)),
            Some(ActiveHours { start: 8, end: 18 })
        );
        // Over midnight, as this machine has them: 06:00 to 00:00.
        assert_eq!(
            hours_of(Some(6), Some(0)),
            Some(ActiveHours { start: 6, end: 0 })
        );
        assert_eq!(hours_of(Some(8), Some(8)), None);
        assert_eq!(hours_of(Some(24), Some(3)), None);
        assert_eq!(hours_of(Some(8), None), None);
        assert_eq!(hours_of(None, None), None);
    }

    #[test]
    fn a_key_that_does_not_exist_is_not_a_restart() {
        assert!(!exists(w!(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\gloof-no-such-key"
        )));
        assert_eq!(dword(w!(r"SOFTWARE\gloof-no-such-key"), w!("x")), None);
    }

    #[test]
    fn a_watch_arms_on_the_real_parents_and_a_stop_ends_the_wait() {
        let stop = Event::new().unwrap();
        let watches = Watches::start(stop.clone()).expect("the parents are readable");
        assert_eq!(watches.wait(20), Woken::Timeout);
        stop.signal();
        assert_eq!(watches.wait(5_000), Woken::Stop);
    }
}
