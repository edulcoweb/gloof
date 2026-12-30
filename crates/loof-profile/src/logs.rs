//! Log folder of the session profile: bounded log files, the crash log written by the
//! panic hook of the core, the GPUI host and Settings, and the "Open logs folder" action.
//!
//! The folder comes from [`Profile::logs_dir`] only; no binary rebuilds its path. Every file is
//! bounded to [`MAX_LOG_BYTES`] and keeps one `.previous` generation.

use std::backtrace::{Backtrace, BacktraceStatus};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Profile;

/// Size above which a log file is moved to its `.previous` generation before the next write.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;
/// Panics of the core, the GPUI host and Settings, one entry per panic.
pub const CRASH_LOG: &str = "crash.log";

/// Bounds of one crash entry: a panic message or a backtrace never fills the file on its own.
const MAX_MESSAGE_BYTES: usize = 4 * 1024;
const MAX_BACKTRACE_BYTES: usize = 16 * 1024;

/// Log folder of this process's profile. `None` when the profile is invalid or `%APPDATA%` is
/// unknown: logging is then silently skipped, it never stops a process.
pub fn dir() -> Option<PathBuf> {
    Profile::current().ok()?.logs_dir()
}

/// Opens `path` for appending, creating its folder, after moving an oversized file to its
/// `.previous` generation (`crash.log` -> `crash.log.previous`).
pub fn open_bounded(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    rotate_if_needed(path)?;
    OpenOptions::new().create(true).append(true).open(path)
}

fn rotate_if_needed(path: &Path) -> io::Result<()> {
    if path.metadata().map(|metadata| metadata.len()).unwrap_or(0) < MAX_LOG_BYTES {
        return Ok(());
    }
    let previous = previous_generation(path);
    match fs::remove_file(&previous) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::rename(path, previous)
}

/// [`open_bounded`] for a file that other processes hold open as their error output (the UI host
/// and the auxiliaries share `ui-host.log`). A rename would leave them writing into the `.previous`
/// generation, and the current file empty: the oversized file is copied to its `.previous`
/// generation, then emptied in place. Their append handles go on writing at its end, now in the
/// current file. A line written between the copy and the emptying is lost.
pub fn open_bounded_shared(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if path.metadata().map(|metadata| metadata.len()).unwrap_or(0) >= MAX_LOG_BYTES {
        // Opened with the default sharing, so that the writers' handles do not refuse it.
        let mut current = OpenOptions::new().read(true).write(true).open(path)?;
        let mut previous = File::create(previous_generation(path))?;
        io::copy(&mut current, &mut previous)?;
        current.set_len(0)?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// `name.ext` -> `name.ext.previous`.
pub fn previous_generation(path: &Path) -> PathBuf {
    path.with_extension(match path.extension().and_then(|value| value.to_str()) {
        Some(extension) => format!("{extension}.previous"),
        None => "previous".to_owned(),
    })
}

/// Creates the log folder if needed and shows it in File Explorer. Returns the folder.
pub fn open_folder() -> io::Result<PathBuf> {
    let folder = dir().ok_or_else(|| {
        io::Error::other("log folder unavailable: invalid profile or no roaming application data")
    })?;
    fs::create_dir_all(&folder)?;
    Command::new("explorer.exe").arg(&folder).spawn()?;
    Ok(folder)
}

/// Chains a panic hook that appends the panic to [`CRASH_LOG`] in the log folder, then calls the
/// hook installed before it. The folder is resolved now, never inside the hook.
///
/// Install it before any hook that must run first: a hook installed later wraps this one (the
/// core's taskbar restoration, runs before the write).
pub fn install_panic_hook(process: &'static str, version: &'static str) {
    install_panic_hook_in(dir(), process, version);
}

fn install_panic_hook_in(folder: Option<PathBuf>, process: &'static str, version: &'static str) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(folder) = &folder {
            // Best effort: a failed write is ignored, the previous hook always runs.
            let _ = write_crash(folder, process, version, info);
        }
        previous(info);
    }));
}

/// Nothing here may panic: a panic inside a panic hook aborts the process.
fn write_crash(
    folder: &Path,
    process: &str,
    version: &str,
    info: &PanicHookInfo<'_>,
) -> io::Result<()> {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("Box<dyn Any>");
    let location = info.location().map(|location| {
        format!(
            "{}:{}:{}",
            location.file(),
            location.line(),
            location.column()
        )
    });
    let backtrace = Backtrace::force_capture();
    let backtrace = match backtrace.status() {
        BacktraceStatus::Captured => Some(backtrace.to_string()),
        _ => None,
    };
    let entry = crash_entry(&CrashEntry {
        timestamp: utc_timestamp(SystemTime::now()),
        process,
        version,
        pid: std::process::id(),
        message,
        location: location.as_deref(),
        backtrace: backtrace.as_deref(),
    });
    let mut file = open_bounded(&folder.join(CRASH_LOG))?;
    // One write per entry: entries of concurrent processes do not interleave line by line.
    file.write_all(entry.as_bytes())?;
    file.flush()
}

struct CrashEntry<'a> {
    timestamp: String,
    process: &'a str,
    version: &'a str,
    pid: u32,
    message: &'a str,
    location: Option<&'a str>,
    backtrace: Option<&'a str>,
}

fn crash_entry(entry: &CrashEntry<'_>) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "=== {} {} {} pid {}",
        entry.timestamp, entry.process, entry.version, entry.pid
    );
    let _ = writeln!(
        text,
        "panicked at {}:",
        entry.location.unwrap_or("<unknown location>")
    );
    let _ = writeln!(text, "{}", bounded(entry.message, MAX_MESSAGE_BYTES));
    if let Some(backtrace) = entry.backtrace {
        let _ = writeln!(text, "stack backtrace:");
        let backtrace = bounded(backtrace, MAX_BACKTRACE_BYTES);
        text.push_str(backtrace.trim_end());
        text.push('\n');
    }
    text.push('\n');
    text
}

/// What [`CRASH_LOG`] says of a panic: where, and its message (bounded, first lines only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanicCause {
    pub location: String,
    pub message: String,
}

/// Bound of the message a [`PanicCause`] carries into an incident record.
const MAX_CAUSE_BYTES: usize = 512;

/// The last panic process `pid` wrote to [`CRASH_LOG`] in `folder` at or after `since`: the
/// core joins it to the record of a UI host that died, so that the incident names its cause. The
/// lower bound keeps an entry of an older process that had the same pid out.
pub fn last_panic_of(folder: &Path, pid: u32, since: SystemTime) -> Option<PanicCause> {
    let text = fs::read_to_string(folder.join(CRASH_LOG)).ok()?;
    last_panic_in(&text, pid, &utc_timestamp(since))
}

fn last_panic_in(text: &str, pid: u32, since: &str) -> Option<PanicCause> {
    let suffix = format!(" pid {pid}");
    let mut found = None;
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(header) = line.strip_prefix("=== ") else {
            continue;
        };
        // `<timestamp> <process> <version> pid <pid>`: the fixed-width UTC timestamps compare as
        // text.
        let timestamp = header.split(' ').next().unwrap_or_default();
        if !header.ends_with(&suffix) || timestamp < since {
            continue;
        }
        let Some(location) = lines
            .next_if(|line| line.starts_with("panicked at "))
            .and_then(|line| line.strip_prefix("panicked at "))
        else {
            continue;
        };
        let mut message = String::new();
        while let Some(line) =
            lines.next_if(|line| !line.starts_with("=== ") && *line != "stack backtrace:")
        {
            if !message.is_empty() {
                message.push('\n');
            }
            message.push_str(line);
        }
        found = Some(PanicCause {
            location: location.strip_suffix(':').unwrap_or(location).to_owned(),
            message: bounded(message.trim_end(), MAX_CAUSE_BYTES),
        });
    }
    found
}

/// `text` cut to at most `max` bytes on a character boundary, with a marker when cut.
fn bounded(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut cut = text.get(..end).unwrap_or_default().to_owned();
    cut.push_str("\n[truncated]");
    cut
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` in UTC, without a date library.
pub fn utc_timestamp(time: SystemTime) -> String {
    let since_epoch = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = since_epoch.as_secs();
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60,
        since_epoch.subsec_millis()
    )
}

/// Proleptic Gregorian date of a day count since 1970-01-01 (H. Hinnant's `civil_from_days`).
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    fn temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "loof-logs-{name}-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn oversized_file_keeps_one_previous_generation() {
        let root = temp_root("rotation");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(CRASH_LOG);
        fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize]).unwrap();
        fs::write(previous_generation(&path), b"older").unwrap();

        let mut file = open_bounded(&path).unwrap();
        file.write_all(b"fresh").unwrap();
        drop(file);

        assert_eq!(previous_generation(&path), root.join("crash.log.previous"));
        assert_eq!(
            fs::metadata(previous_generation(&path)).unwrap().len(),
            MAX_LOG_BYTES
        );
        assert_eq!(fs::read(&path).unwrap(), b"fresh");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_shared_file_rotates_in_place_and_its_writers_follow() {
        let root = temp_root("shared");
        let path = root.join("ui-host.log");
        // The UI host's error output, opened before the rotation and kept open across it.
        let mut host = open_bounded_shared(&path).unwrap();
        host.write_all(&vec![b'x'; MAX_LOG_BYTES as usize]).unwrap();
        fs::write(previous_generation(&path), b"older").unwrap();

        // An auxiliary starts: its own handle rotates the file.
        let mut auxiliary = open_bounded_shared(&path).unwrap();
        assert_eq!(
            fs::metadata(previous_generation(&path)).unwrap().len(),
            MAX_LOG_BYTES
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);

        // Both write into the current file, the previous generation no longer grows.
        host.write_all(b"host").unwrap();
        auxiliary.write_all(b"aux").unwrap();
        drop((host, auxiliary));
        assert_eq!(fs::read(&path).unwrap(), b"hostaux");
        assert_eq!(
            fs::metadata(previous_generation(&path)).unwrap().len(),
            MAX_LOG_BYTES
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn small_file_is_appended_and_its_folder_created() {
        let root = temp_root("append").join("nested");
        let path = root.join("ui-host.log");
        open_bounded(&path).unwrap().write_all(b"a").unwrap();
        open_bounded(&path).unwrap().write_all(b"b").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"ab");
        assert!(!previous_generation(&path).exists());
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn timestamps_are_utc_iso_8601() {
        assert_eq!(utc_timestamp(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            utc_timestamp(UNIX_EPOCH + Duration::from_millis(951_868_800_000)),
            "2000-03-01T00:00:00.000Z"
        );
        assert_eq!(
            utc_timestamp(UNIX_EPOCH + Duration::from_millis(1_709_210_096_789)),
            "2024-02-29T12:34:56.789Z"
        );
        assert_eq!(
            utc_timestamp(UNIX_EPOCH + Duration::from_secs(1_798_761_599)),
            "2026-12-31T23:59:59.000Z"
        );
    }

    #[test]
    fn entry_names_process_version_cause_and_place() {
        let text = crash_entry(&CrashEntry {
            timestamp: "2026-10-05T12:00:00.000Z".to_owned(),
            process: "gloof-core",
            version: "0.1.0",
            pid: 42,
            message: "boom",
            location: Some("src/main.rs:1:2"),
            backtrace: Some("   0: frame\n"),
        });
        assert_eq!(
            text,
            "=== 2026-10-05T12:00:00.000Z gloof-core 0.1.0 pid 42\n\
             panicked at src/main.rs:1:2:\nboom\nstack backtrace:\n   0: frame\n\n"
        );
    }

    /// The cause of a dead host is its own last entry, never one of an older process that had
    /// the same pid, nor one of another pid.
    #[test]
    fn the_last_panic_of_a_process_is_found_by_pid_and_time() {
        let entry = |timestamp: &str, pid: u32, message: &str, backtrace: Option<&str>| {
            crash_entry(&CrashEntry {
                timestamp: timestamp.to_owned(),
                process: "gloof-gpui-host",
                version: "0.1.0",
                pid,
                message,
                location: Some("src/surface.rs:10:5"),
                backtrace,
            })
        };
        let text = [
            entry("2026-12-01T10:00:00.000Z", 42, "old process", None),
            entry("2026-12-05T10:00:01.000Z", 142, "other pid", None),
            entry(
                "2026-12-05T10:00:02.000Z",
                42,
                "first\nsecond line",
                Some("   0: frame"),
            ),
            entry("2026-12-05T10:00:03.000Z", 7, "after", None),
        ]
        .concat();
        assert_eq!(
            last_panic_in(&text, 42, "2026-12-05T09:59:59.000Z"),
            Some(PanicCause {
                location: "src/surface.rs:10:5".to_owned(),
                message: "first\nsecond line".to_owned(),
            })
        );
        assert_eq!(
            last_panic_in(&text, 42, "2026-12-05T10:00:05.000Z"),
            None,
            "an entry before the launch belongs to an older process"
        );
        assert_eq!(last_panic_in(&text, 4, "2026-01-01T00:00:00.000Z"), None);
        assert_eq!(
            last_panic_in(&text, 7, "2026-01-01T00:00:00.000Z").map(|cause| cause.message),
            Some("after".to_owned())
        );
        assert_eq!(
            last_panic_of(&temp_root("absent"), 42, UNIX_EPOCH),
            None,
            "no crash log, no cause"
        );
    }

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let text = "é".repeat(10);
        let cut = bounded(&text, 5);
        assert_eq!(cut, "éé\n[truncated]");
        assert_eq!(bounded("short", 5), "short");
    }

    /// The only test that installs a hook: the hook is global to the test binary.
    #[test]
    fn panic_is_logged_then_the_previous_hook_runs() {
        let root = temp_root("hook");
        let previous_ran = Arc::new(AtomicBool::new(false));
        let flag = previous_ran.clone();
        let original = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |_| flag.store(true, Ordering::SeqCst)));
        install_panic_hook_in(Some(root.clone()), "loof-test", "9.9.9");

        let outcome = std::thread::spawn(|| panic!("provoked panic {}", 7)).join();

        std::panic::set_hook(original);
        assert!(outcome.is_err());
        assert!(previous_ran.load(Ordering::SeqCst), "previous hook chained");
        let text = fs::read_to_string(root.join(CRASH_LOG)).unwrap();
        assert!(text.starts_with("=== "), "{text}");
        assert!(text.contains(" loof-test 9.9.9 pid "), "{text}");
        assert!(text.contains("provoked panic 7"), "{text}");
        assert!(text.contains("logs.rs:"), "{text}");
        fs::remove_dir_all(root).unwrap();
    }
}
