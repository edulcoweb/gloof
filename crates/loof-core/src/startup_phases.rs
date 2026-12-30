//! Phases of a start and of a handoff, timed from this core's launch: one console line and
//! one `startup_phase` record each in `shell-incidents.jsonl`. The records of the old and the new
//! core of a restart share the wall clock (`timestamp_unix_ms`), which lays both on one timeline,
//! to measure where a restart spends its time before and after a gain.

use std::sync::OnceLock;
use std::time::Instant;

static LAUNCH: OnceLock<Instant> = OnceLock::new();

/// The launch of this core: the origin of every phase. Called first thing in `main`.
pub fn begin() {
    LAUNCH.get_or_init(Instant::now);
}

/// `phase` is reached now.
pub fn mark(phase: &str) {
    let ms = LAUNCH.get_or_init(Instant::now).elapsed().as_millis();
    eprintln!("[timing] {phase}: {ms} ms");
    crate::diagnostics::record(
        "startup_phase",
        serde_json::json!({ "phase": phase, "since_launch_ms": ms }),
    );
}
