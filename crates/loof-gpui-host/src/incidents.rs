//! The host's records in the core's `shell-incidents.jsonl`, under the core's pid, so that they lie
//! on the same timeline as the core's own: the phases of its start and the loss of its
//! graphics device.

use std::io::Write;
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const INCIDENT_LOG: &str = "shell-incidents.jsonl";

static LAUNCH: OnceLock<(Instant, u32)> = OnceLock::new();

/// The launch of this host, and the core it belongs to. Called first thing in `main`.
pub fn begin(core_pid: u32) {
    LAUNCH.get_or_init(|| (Instant::now(), core_pid));
}

/// How long ago this host was launched, when a core launched it.
pub fn since_launch_ms() -> Option<u128> {
    LAUNCH.get().map(|(launch, _)| launch.elapsed().as_millis())
}

/// Appends one `event` record with its `details`. Nothing without a core, nor in unit tests, which
/// never write into the owner's journal.
pub fn record(event: &str, details: serde_json::Value) {
    let Some((_, core_pid)) = LAUNCH.get() else {
        return;
    };
    if cfg!(test) {
        return;
    }
    let Some(root) = loof_profile::logs::dir() else {
        return;
    };
    let mut line = match serde_json::to_vec(&entry(event, *core_pid, details)) {
        Ok(line) => line,
        Err(_) => return,
    };
    line.push(b'\n');
    // One write per entry: the cores append to the same journal at the same time.
    if let Ok(mut file) = loof_profile::logs::open_bounded(&root.join(INCIDENT_LOG)) {
        let _ = file.write_all(&line);
    }
}

fn entry(event: &str, core_pid: u32, details: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "timestamp_unix_ms": SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
        "event": event,
        "core_pid": core_pid,
        "details": details,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_carries_its_event_the_core_and_its_details() {
        let entry = entry(
            "ui_host_renderer_lost",
            42,
            serde_json::json!({ "hwnd": "0x10" }),
        );
        assert_eq!(entry["event"], "ui_host_renderer_lost");
        assert_eq!(entry["core_pid"], 42);
        assert_eq!(entry["details"]["hwnd"], "0x10");
        assert!(entry["timestamp_unix_ms"].as_u64().is_some_and(|ms| ms > 0));
    }
}
