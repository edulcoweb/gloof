//! Bounded diagnostics for failures that happen while the release build has no console, in the
//! profile's log folder (`%APPDATA%\gloof\logs`). Folder and rotation come from
//! [`loof_profile::logs`].

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use loof_profile::logs;
use serde_json::Value;

const INCIDENT_LOG: &str = "shell-incidents.jsonl";
const UI_HOST_LOG: &str = "ui-host.log";

/// Never in a test build: a unit test that saves or restarts would write its fixtures into the
/// incident journal of the real profile of whoever runs it.
fn diagnostics_dir() -> Option<PathBuf> {
    if cfg!(test) { None } else { logs::dir() }
}

fn timestamp_unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn record_at(root: &Path, event: &str, details: Value) -> io::Result<()> {
    let mut file = logs::open_bounded(&root.join(INCIDENT_LOG))?;
    let entry = serde_json::json!({
        "timestamp_unix_ms": timestamp_unix_ms(),
        "event": event,
        "core_pid": std::process::id(),
        "details": details,
    });
    // One write per entry: the old and the new core of a restart append at the same time, and
    // smaller writes would interleave their lines.
    let mut line = serde_json::to_vec(&entry)?;
    line.push(b'\n');
    file.write_all(&line)?;
    file.flush()
}

/// Append one supervisor lifecycle or failure event. Diagnostics must never affect shell liveness.
pub fn record(event: &str, details: Value) {
    note_lifecycle(event, &details);
    let Some(root) = diagnostics_dir() else {
        return;
    };
    if let Err(error) = record_at(&root, event, details) {
        eprintln!("[loof-core] diagnostic journal unavailable ({error})");
    }
}

/// The events that are a restart or a crash of the shell also go to the activity log, with
/// the few scalars that say which generation and how it ended, nothing else.
fn note_lifecycle(event: &str, details: &Value) {
    let kind = match event {
        "core_started" | "ui_host_started" | "ui_host_exited" | "ui_host_degraded"
        | "ui_host_recovered" => event,
        _ => return,
    };
    let kept: serde_json::Map<String, Value> = ["version", "profile", "generation", "exit_code"]
        .into_iter()
        .filter_map(|key| Some((key.to_owned(), details.get(key)?.clone())))
        .collect();
    crate::activity_log::note_now(kind, Value::Object(kept));
}

/// File inherited as the release UI host's stderr, so native clues survive without a console. The
/// host and the auxiliaries hold it open while another opens it: it rotates in place.
pub fn open_ui_host_stderr() -> io::Result<File> {
    let root = diagnostics_dir().ok_or_else(|| io::Error::other("log folder unavailable"))?;
    logs::open_bounded_shared(&root.join(UI_HOST_LOG))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    fn temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "loof-diagnostics-{name}-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn incident_is_one_parseable_json_line() {
        let root = temp_root("jsonl");
        record_at(
            &root,
            "ui_host_degraded",
            serde_json::json!({ "stale": ["main"] }),
        )
        .unwrap();

        let text = fs::read_to_string(root.join(INCIDENT_LOG)).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 1);
        let value: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(value["event"], "ui_host_degraded");
        assert_eq!(value["details"]["stale"][0], "main");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn oversized_log_keeps_one_previous_generation() {
        let root = temp_root("rotation");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(INCIDENT_LOG);
        fs::write(&path, vec![b'x'; logs::MAX_LOG_BYTES as usize]).unwrap();

        record_at(&root, "after_rotation", serde_json::json!({})).unwrap();

        assert!(path.with_extension("jsonl.previous").exists());
        assert!(fs::metadata(&path).unwrap().len() < logs::MAX_LOG_BYTES);
        fs::remove_dir_all(root).unwrap();
    }
}
