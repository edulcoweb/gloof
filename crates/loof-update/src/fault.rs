//! Test knobs of the fault matrix: faults injected
//! at every boundary of the update transaction, and the switch that keeps the releases the guardian
//! starts in candidate sessions.
//!
//! - `LOOF_UPDATE_FAULT=<point>` arms one point at a time (K1). Each caller decides what the point
//!   does: die at once ([`crash`], the way a power cut looks to the rest of the system), fail with a
//!   full disk ([`disk_full`]), or linger. An unknown point arms nothing.
//! - `LOOF_UPDATE_LAUNCH_CANDIDATE=1` makes the guardian start every release as a candidate session:
//!   the harness never gets a real shell from it.
//! - `LOOF_UPDATE_PROBATION_S` shortens the probation.
//! - The core's `LOOF_UPDATE_NO_LAUNCH=1` goes through [`switch`] too.
//!
//! All of them are ignored on the public install root (`%LOCALAPPDATA%\gloof`). The guardian runs from
//! `%TEMP%`, so the guard compares the transaction's install root, never the running executable.

use std::io;
use std::path::Path;
use std::time::Duration;

use loof_profile::install;

pub const ENV: &str = "LOOF_UPDATE_FAULT";
/// K2: the releases the guardian starts are candidate sessions.
pub const LAUNCH_CANDIDATE_ENV: &str = "LOOF_UPDATE_LAUNCH_CANDIDATE";
/// The probation in seconds, instead of the default.
pub const PROBATION_ENV: &str = "LOOF_UPDATE_PROBATION_S";
/// The exit code of a process killed by a fault point.
pub const CRASH_EXIT: i32 = 97;

/// Every point a build knows, for the harness and the tests.
pub const POINTS: [&str; 18] = [
    "core.prepared",
    "core.quiescing",
    "core.linger",
    "core.prepare_enospc",
    "core.migration",
    "guardian.start",
    "guardian.copied",
    "guardian.applied",
    "guardian.swapped",
    "guardian.probing",
    "guardian.launched",
    "guardian.rollback",
    "guardian.rollback_data",
    "guardian.rollback_applied",
    "guardian.rollback_recorded",
    "guardian.copy_enospc",
    // A swap torn the way an `Update.exe` killed at `APPLY_TIMEOUT` leaves it: `current\sq.version`
    // gone after the apply.
    "guardian.apply_torn",
    // A full disk once N−1 is re-applied: the rollback can be neither counted nor closed.
    "guardian.rollback_enospc",
];

/// Whether `point` is armed for the install root `root`.
pub fn armed(install_root: &Path, point: &str) -> bool {
    armed_with(
        std::env::var(ENV).ok().as_deref(),
        install::is_public_install_root(install_root),
        point,
    )
}

fn armed_with(value: Option<&str>, public: bool, point: &str) -> bool {
    !public && value.is_some_and(|value| value.trim() == point) && POINTS.contains(&point)
}

/// Whether a test switch set to `1` applies to `install_root` (never on the public install).
pub fn switch(install_root: &Path, name: &str) -> bool {
    switch_with(
        std::env::var(name).ok().as_deref(),
        install::is_public_install_root(install_root),
    )
}

fn switch_with(value: Option<&str>, public: bool) -> bool {
    !public && value == Some("1")
}

/// The probation of `install_root`: [`PROBATION_ENV`] off the public install, else `default`.
pub fn probation(install_root: &Path, default: Duration) -> Duration {
    probation_with(
        std::env::var(PROBATION_ENV).ok().as_deref(),
        install::is_public_install_root(install_root),
        default,
    )
}

fn probation_with(value: Option<&str>, public: bool, default: Duration) -> Duration {
    if public {
        return default;
    }
    value
        .and_then(|seconds| seconds.trim().parse().ok())
        .map_or(default, Duration::from_secs)
}

/// The error of a full disk (`ERROR_DISK_FULL`, os error 112).
pub fn disk_full() -> io::Error {
    io::Error::from_raw_os_error(112)
}

/// Dies at `point` with [`CRASH_EXIT`]: no destructor, no cleanup, what a power cut leaves.
pub fn crash(point: &str) -> ! {
    eprintln!("[fault] crash at {point}");
    std::process::exit(CRASH_EXIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_is_armed_only_by_its_own_name_off_the_public_install() {
        assert!(armed_with(
            Some("guardian.applied"),
            false,
            "guardian.applied"
        ));
        assert!(armed_with(Some(" core.prepared "), false, "core.prepared"));
        // Another point, no value, or the public install: nothing.
        assert!(!armed_with(
            Some("guardian.applied"),
            false,
            "guardian.swapped"
        ));
        assert!(!armed_with(None, false, "guardian.applied"));
        assert!(!armed_with(
            Some("guardian.applied"),
            true,
            "guardian.applied"
        ));
        // An unknown point is ignored, even when asked for by name.
        assert!(!armed_with(
            Some("guardian.nowhere"),
            false,
            "guardian.nowhere"
        ));
    }

    #[test]
    fn the_probation_knob_is_ignored_on_the_public_install() {
        let default = Duration::from_secs(120);
        assert_eq!(
            probation_with(Some("15"), false, default),
            Duration::from_secs(15)
        );
        assert_eq!(probation_with(Some("15"), true, default), default);
        assert_eq!(probation_with(Some("soon"), false, default), default);
        assert_eq!(probation_with(None, false, default), default);
    }

    #[test]
    fn a_switch_is_on_only_at_1_off_the_public_install() {
        assert!(switch_with(Some("1"), false));
        // LOOF_UPDATE_NO_LAUNCH on the public install would leave the user without a shell.
        assert!(!switch_with(Some("1"), true));
        for other in [None, Some("0"), Some(""), Some("true")] {
            assert!(!switch_with(other, false), "{other:?}");
        }
    }

    #[test]
    fn a_full_disk_is_os_error_112() {
        assert_eq!(disk_full().raw_os_error(), Some(112));
        assert!(disk_full().to_string().contains("112"));
    }
}
