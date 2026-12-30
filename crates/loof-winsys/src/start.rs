//! What tells that an application is starting, from the creation of one of its top-level windows
//! (Dock app response): the pure rules, apart from the shell hook that feeds them
//! ([`crate::attention`]).
//!
//! The shell hook window the core already holds for the flash requests receives `HSHELL_WINDOWCREATED`
//! for every top-level, unowned window, visible or not, at the very moment it exists: before the
//! `SHOW` that the window tracking ([`crate::watch`]) waits for, which may be seconds away for an
//! application with a splash screen or a slow first paint. Handling that message adds no hook and no
//! wake-up: the message is delivered whether it is handled or not. What costs is resolving an
//! identity, so it is paid at most once per process, and only for a process that started a moment
//! ago: a window that an old process opens (an application in the tray showing itself) is not a
//! launch.

use std::collections::VecDeque;
use std::time::SystemTime;

/// A process younger than this started the window that is created: the window belongs to a launch.
/// An application that opens its main window later than this after its process began is not told
/// apart from one that was already running.
pub const YOUNG_PROCESS_MS: u64 = 15_000;

/// Processes remembered so that their next windows cost nothing.
const SEEN_CAPACITY: usize = 256;

/// Classes of the invisible windows that nearly every graphical process creates for itself (input
/// methods, GDI+): they say nothing about an application starting.
const HELPER_CLASSES: [&str; 5] = [
    "IME",
    "MSCTFIME UI",
    "GDI+ Hook Window Class",
    "CicMarshalWnd",
    "CiceroUIWndFrame",
];

/// Is `class` the one of a window that every process creates for its own needs?
pub fn is_helper_class(class: &str) -> bool {
    HELPER_CLASSES.contains(&class)
}

/// 100-nanosecond ticks between 1601-01-01 (the `FILETIME` epoch) and 1970-01-01.
const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

/// The current time as a `FILETIME` (100 ns ticks since 1601), comparable with the creation time
/// of a process.
pub fn filetime_now() -> u64 {
    let since_unix = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    UNIX_EPOCH_TICKS + (since_unix.as_nanos() / 100) as u64
}

/// Did a process created at `started` (a `FILETIME`) begin less than [`YOUNG_PROCESS_MS`] before
/// `now`? A creation time of zero (unknown) never counts: nothing is known of that process.
pub fn is_young(started: u64, now: u64) -> bool {
    started != 0 && now.saturating_sub(started) < YOUNG_PROCESS_MS * 10_000
}

/// The processes whose first window has been looked at, to look at it once: the identity of a
/// process (its pid and its creation time, so that a recycled pid is another process) is
/// remembered, the oldest forgotten first.
#[derive(Debug, Default)]
pub struct Seen {
    order: VecDeque<(u32, u64)>,
}

impl Seen {
    /// Is this the first time the process `pid`, created at `started`, is looked at? It is
    /// remembered either way.
    pub fn first(&mut self, pid: u32, started: u64) -> bool {
        if self.order.contains(&(pid, started)) {
            return false;
        }
        if self.order.len() >= SEEN_CAPACITY {
            self.order.pop_front();
        }
        self.order.push_back((pid, started));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_younger_than_fifteen_seconds_is_starting_and_an_unknown_one_never() {
        let now = 200_000_000_000;
        let ticks = |ms: u64| ms * 10_000;
        assert!(is_young(now - ticks(500), now));
        assert!(is_young(now - ticks(14_999), now));
        assert!(!is_young(now - ticks(15_000), now));
        assert!(!is_young(now - ticks(3_600_000), now));
        assert!(!is_young(0, now), "no creation time: nothing known of it");
        // A clock that reads a little behind the process: still young, never an overflow.
        assert!(is_young(now + ticks(5), now));
    }

    #[test]
    fn the_clock_reads_a_filetime_after_the_year_2020() {
        // 2020-01-01 as a FILETIME: 132_223_104_000_000_000.
        assert!(filetime_now() > 132_223_104_000_000_000);
    }

    #[test]
    fn a_process_is_looked_at_once_and_a_recycled_pid_is_another_process() {
        let mut seen = Seen::default();
        assert!(seen.first(10, 1_000));
        assert!(!seen.first(10, 1_000), "its next windows cost nothing");
        assert!(
            seen.first(10, 2_000),
            "the pid was recycled by another process"
        );
        assert!(seen.first(11, 1_000));
    }

    #[test]
    fn the_memory_of_processes_is_bounded_and_forgets_the_oldest() {
        let mut seen = Seen::default();
        for pid in 0..SEEN_CAPACITY as u32 {
            assert!(seen.first(pid, 1));
        }
        assert!(!seen.first(1, 1));
        assert!(seen.first(9_999, 1), "one more pushes the oldest out");
        assert!(seen.first(0, 1), "the oldest is forgotten");
        assert!(seen.order.len() <= SEEN_CAPACITY);
    }

    #[test]
    fn the_helper_windows_of_every_process_say_nothing() {
        assert!(is_helper_class("IME"));
        assert!(is_helper_class("MSCTFIME UI"));
        assert!(is_helper_class("GDI+ Hook Window Class"));
        assert!(!is_helper_class("Chrome_WidgetWin_1"));
        assert!(!is_helper_class("ApplicationFrameWindow"));
    }
}
