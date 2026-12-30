//! Phases of the host's start, timed from its launch: one `startup_phase` record each in the
//! core's `shell-incidents.jsonl`, next to the
//! core's own phases.

/// The launch of this host, and the core it belongs to. Called first thing in `main`.
pub fn begin(core_pid: u32) {
    crate::incidents::begin(core_pid);
}

/// `phase` is reached now.
pub fn mark(phase: &str) {
    let Some(ms) = crate::incidents::since_launch_ms() else {
        return;
    };
    eprintln!("[timing] host {phase}: {ms} ms");
    crate::incidents::record(
        "startup_phase",
        serde_json::json!({ "phase": format!("host {phase}"), "since_launch_ms": ms }),
    );
}
