//! The crashes of the core: what the UI host, which sees the core die, writes down, and what
//! the next core and Settings read.
//!
//! - [`is_crash`]: an exit code that is a crash (an exception, a fail-fast, a panic), not an end
//!   someone wanted (code 0, `End task`, `Stop-Process`, rescue).
//! - [`note`]: the host appends the crash to [`HISTORY_FILE`] and decides whether the shell starts
//!   again: not past [`LIMIT`] crashes in [`WINDOW`]. It leaves the crash in [`PENDING_FILE`] for the
//!   next core (one incident, one toast) and for Settings (a status line until it is dismissed).
//!
//! Both files are plain text in the profile's log folder, so the diagnostic bundle carries them.

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

/// One line per crash: `<unix ms> <exit code in hex>`.
pub const HISTORY_FILE: &str = "core-crashes.txt";
/// The crash not dismissed yet, one line (see [`Pending`]).
pub const PENDING_FILE: &str = "core-crash-pending.txt";
/// Crashes in this window that stop the shell from starting again ([`LIMIT`]).
pub const WINDOW: Duration = Duration::from_secs(10 * 60);
/// The crash that reaches this count in [`WINDOW`] is not followed by a new start.
pub const LIMIT: usize = 3;
/// Lines the history keeps: enough for the window, and a little memory in the bundle.
const HISTORY_KEPT: usize = 20;

/// `Stop-Process` and `TerminateProcess(-1)`: a kill, not a crash.
const KILLED: u32 = 0xFFFF_FFFF;
/// `STATUS_BREAKPOINT`: an `int 3` left in the code, or a debugger break.
const BREAKPOINT: u32 = 0x8000_0003;
/// The exit code of a Rust panic that unwound out of `main`.
const PANIC: u32 = 101;

/// Whether `code` is the end of a process that crashed: an error NTSTATUS (`0xC0000005` access
/// violation, `0xC0000374` heap corruption, `0xC0000409` fail-fast…), a breakpoint, or a panic.
/// Code 0, `End task` (1), a kill (`0xFFFFFFFF`) and rescue's own code are ends someone wanted.
pub fn is_crash(code: u32) -> bool {
    (code & 0xC000_0000 == 0xC000_0000 && code != KILLED) || code == BREAKPOINT || code == PANIC
}

/// A crash that waits for the user: the toast, then the status line in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    pub unix_ms: u64,
    pub exit_code: u32,
    /// The crash reached [`LIMIT`] in [`WINDOW`]: the shell was not started again.
    pub gave_up: bool,
    /// Crashes in [`WINDOW`], this one included.
    pub in_window: u32,
    /// The next core recorded it and showed its toast.
    pub notified: bool,
    /// A diagnostic bundle was saved since.
    pub saved: bool,
}

impl Pending {
    fn line(&self) -> String {
        format!(
            "{} {:#010x} {} {} {} {}\n",
            self.unix_ms,
            self.exit_code,
            u8::from(self.gave_up),
            self.in_window,
            u8::from(self.notified),
            u8::from(self.saved)
        )
    }

    fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let unix_ms = words.next()?.parse().ok()?;
        let exit_code = parse_code(words.next()?)?;
        let flag = |word: Option<&str>| match word {
            Some("0") => Some(false),
            Some("1") => Some(true),
            _ => None,
        };
        let gave_up = flag(words.next())?;
        let in_window = words.next()?.parse().ok()?;
        let notified = flag(words.next())?;
        let saved = flag(words.next())?;
        Some(Self {
            unix_ms,
            exit_code,
            gave_up,
            in_window,
            notified,
            saved,
        })
    }
}

fn parse_code(word: &str) -> Option<u32> {
    u32::from_str_radix(word.strip_prefix("0x")?, 16).ok()
}

/// The crash times of `history`'s text, oldest first; unreadable lines are skipped.
fn history_times(text: &str) -> Vec<(u64, u32)> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?.parse().ok()?, parse_code(words.next()?)?))
        })
        .collect()
}

/// How many of `times` fall in [`WINDOW`] before `now_ms` (inclusive), and whether the shell is
/// started again after the last of them.
pub fn decide(times: &[u64], now_ms: u64) -> (u32, bool) {
    let window = WINDOW.as_millis() as u64;
    let in_window = times
        .iter()
        .filter(|time| **time <= now_ms && now_ms - **time < window)
        .count();
    (in_window as u32, in_window < LIMIT)
}

/// Writes `text` to `path` through a temporary file, so that a reader never sees half of it.
fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

/// Writes the crash down in `dir` (the profile's log folder) and decides: the pending crash, whose
/// [`Pending::gave_up`] says whether the shell may start again.
pub fn note(dir: &Path, now_ms: u64, exit_code: u32) -> io::Result<Pending> {
    fs::create_dir_all(dir)?;
    let history_path = dir.join(HISTORY_FILE);
    let mut history = history_times(&fs::read_to_string(&history_path).unwrap_or_default());
    history.push((now_ms, exit_code));
    let start = history.len().saturating_sub(HISTORY_KEPT);
    let history = &history[start..];
    let text: String = history
        .iter()
        .map(|(time, code)| format!("{time} {code:#010x}\n"))
        .collect();
    write_atomic(&history_path, &text)?;
    let times: Vec<u64> = history.iter().map(|(time, _)| *time).collect();
    let (in_window, start_again) = decide(&times, now_ms);
    let pending = Pending {
        unix_ms: now_ms,
        exit_code,
        gave_up: !start_again,
        in_window,
        notified: false,
        saved: false,
    };
    write_pending(dir, &pending)?;
    Ok(pending)
}

/// The crash waiting in `dir`, if any.
pub fn read_pending(dir: &Path) -> Option<Pending> {
    Pending::parse(&fs::read_to_string(dir.join(PENDING_FILE)).ok()?)
}

/// Replaces the crash waiting in `dir` (a flag changed).
pub fn write_pending(dir: &Path, pending: &Pending) -> io::Result<()> {
    write_atomic(&dir.join(PENDING_FILE), &pending.line())
}

/// Forgets the crash waiting in `dir`: the user dismissed it. The history stays.
pub fn clear_pending(dir: &Path) -> io::Result<()> {
    match fs::remove_file(dir.join(PENDING_FILE)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60_000;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("loof-crashes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_crash_is_an_exception_a_fail_fast_or_a_panic_not_a_wanted_end() {
        for crash in [
            0xC000_0374,
            0xC000_0005,
            0xC000_0409,
            0xC000_001D,
            BREAKPOINT,
            PANIC,
        ] {
            assert!(is_crash(crash), "{crash:#x}");
        }
        // Normal exit, End task, Stop-Process, rescue's code, an ordinary error code.
        for wanted in [0, 1, KILLED, 0x4c4f_4f46, 2, 0x8000_0005 + 1] {
            assert!(!is_crash(wanted), "{wanted:#x}");
        }
    }

    #[test]
    fn the_third_crash_in_ten_minutes_stops_the_restarts() {
        let now = 100 * MINUTE;
        assert_eq!(decide(&[now], now), (1, true));
        assert_eq!(decide(&[now - 5 * MINUTE, now], now), (2, true));
        assert_eq!(
            decide(&[now - 9 * MINUTE, now - 5 * MINUTE, now], now),
            (3, false)
        );
        // Older than the window: forgotten.
        assert_eq!(
            decide(&[now - 11 * MINUTE, now - 5 * MINUTE, now], now),
            (2, true)
        );
        // A clock that went back does not count a crash of the future.
        assert_eq!(decide(&[now + MINUTE, now], now), (1, true));
    }

    #[test]
    fn noting_keeps_a_bounded_history_and_one_pending_crash() {
        let dir = temp_dir("note");
        let now = 1_000 * MINUTE;
        let first = note(&dir, now - 20 * MINUTE, 0xC000_0374).unwrap();
        assert!(!first.gave_up);
        assert_eq!(first.in_window, 1);
        note(&dir, now - 4 * MINUTE, 0xC000_0005).unwrap();
        note(&dir, now - 2 * MINUTE, 0xC000_0005).unwrap();
        let third = note(&dir, now, 0xC000_0409).unwrap();
        assert!(third.gave_up);
        assert_eq!(third.in_window, 3);
        assert_eq!(read_pending(&dir), Some(third));
        for i in 0..30 {
            note(&dir, now + i * 60 * MINUTE, 0xC000_0005).unwrap();
        }
        let history = fs::read_to_string(dir.join(HISTORY_FILE)).unwrap();
        assert_eq!(history.lines().count(), HISTORY_KEPT);
        assert!(history.lines().all(|line| line.ends_with("0xc0000005")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pending_crash_reads_back_its_flags_and_is_cleared_once() {
        let dir = temp_dir("pending");
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_pending(&dir), None);
        let pending = Pending {
            unix_ms: 1_794_841_969_231,
            exit_code: 0xC000_0374,
            gave_up: false,
            in_window: 1,
            notified: true,
            saved: true,
        };
        write_pending(&dir, &pending).unwrap();
        assert_eq!(read_pending(&dir), Some(pending));
        clear_pending(&dir).unwrap();
        assert_eq!(read_pending(&dir), None);
        // Nothing left to clear is not an error.
        clear_pending(&dir).unwrap();
        // A damaged file is no crash.
        fs::write(dir.join(PENDING_FILE), "garbage").unwrap();
        assert_eq!(read_pending(&dir), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
