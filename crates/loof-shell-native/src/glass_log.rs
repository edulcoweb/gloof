//! Glass log: session, graphics device and captures, in a short timestamped file, apart from
//! stderr. Consecutive identical lines are grouped; the file is bounded and keeps its previous
//! version.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_BYTES: u64 = 512 * 1024;

struct Log {
    path: PathBuf,
    file: File,
    written: u64,
    last: String,
    repeats: u32,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Opens the log at `path`; without this call, [`line`] writes nothing.
pub fn open(path: PathBuf) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let written = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    *LOG.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(Log {
        path,
        file,
        written,
        last: String::new(),
        repeats: 0,
    });
    line(&format!("log opened, PID {}", std::process::id()));
}

/// Appends `message`, timestamped; an exact repetition is only counted at the next line.
pub fn line(message: &str) {
    let mut guard = LOG.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(log) = guard.as_mut() else {
        return;
    };
    if log.last == message {
        log.repeats += 1;
        return;
    }
    let mut text = String::new();
    if log.repeats > 0 {
        text.push_str(&format!("{}   (repeated {} times)\n", stamp(), log.repeats));
    }
    text.push_str(&format!("{} {message}\n", stamp()));
    log.last = message.to_owned();
    log.repeats = 0;
    if log.written + text.len() as u64 > MAX_BYTES {
        let previous = log.path.with_extension("log.previous");
        let _ = fs::remove_file(&previous);
        let _ = fs::rename(&log.path, &previous);
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(&log.path) {
            log.file = file;
            log.written = 0;
        }
    }
    if log.file.write_all(text.as_bytes()).is_ok() {
        log.written += text.len() as u64;
        let _ = log.file.flush();
    }
}

/// Local time `HH:MM:SS.mmm`.
fn stamp() -> String {
    // SAFETY: reading the system clock into a structure returned by value.
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        now.wHour, now.wMinute, now.wSecond, now.wMilliseconds
    )
}
