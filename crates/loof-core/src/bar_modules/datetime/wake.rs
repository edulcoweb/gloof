//! What the timer's thread sleeps on: a waitable timer set to an absolute instant, and an event
//! that a command or the stop signals. Nothing else wakes it.
//!
//! The timer is set on a wall-clock instant, not on a delay: Windows signals it when the computer
//! wakes up from a sleep that went past the instant, where a delay counted in awake time would run
//! late by the length of the sleep. It does not wake the computer up.

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    CancelWaitableTimer, CreateEventW, CreateWaitableTimerExW, INFINITE, SetEvent,
    SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects,
};
use windows::core::PCWSTR;

/// Milliseconds from 1601-01-01, the epoch of a `FILETIME`, to 1970-01-01.
const FILETIME_EPOCH_MS: i64 = 11_644_473_600_000;

pub(super) struct Wake {
    event: HANDLE,
    timer: HANDLE,
}

// SAFETY: both are kernel handles, which any thread may signal, set or wait on.
unsafe impl Send for Wake {}
// SAFETY: as above.
unsafe impl Sync for Wake {}

impl Wake {
    pub(super) fn new() -> Result<Self, String> {
        // SAFETY: two unnamed objects; the handles are closed on drop.
        unsafe {
            let event = CreateEventW(None, false, false, PCWSTR::null())
                .map_err(|error| format!("event: {error}"))?;
            match CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0) {
                Ok(timer) => Ok(Self { event, timer }),
                Err(error) => {
                    let _ = CloseHandle(event);
                    Err(format!("waitable timer: {error}"))
                }
            }
        }
    }

    /// Sets the timer to `deadline` (milliseconds since 1970), or cancels it. An instant that has
    /// passed signals at once.
    pub(super) fn arm(&self, deadline: Option<i64>) {
        // SAFETY: the timer is ours; the due time is read during the call.
        unsafe {
            match deadline {
                Some(ms) => {
                    // 100 ns units; an absolute time is positive.
                    let due = (ms + FILETIME_EPOCH_MS).max(1) * 10_000;
                    if SetWaitableTimer(self.timer, &due, 0, None, None, false).is_err() {
                        eprintln!("[loof-core] datetime: the timer could not be set");
                    }
                }
                None => {
                    let _ = CancelWaitableTimer(self.timer);
                }
            }
        }
    }

    /// Wakes whoever waits, or the next wait: a command changed the state, or the core stops.
    pub(super) fn kick(&self) {
        // SAFETY: the event is ours.
        let _ = unsafe { SetEvent(self.event) };
    }

    /// Sleeps until the timer's instant or a kick, with no timeout.
    pub(super) fn wait(&self) {
        let handles = [self.event, self.timer];
        // SAFETY: two handles that live as long as `self`.
        unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        // SAFETY: closed once, here.
        unsafe {
            let _ = CloseHandle(self.event);
            let _ = CloseHandle(self.timer);
        }
    }
}
