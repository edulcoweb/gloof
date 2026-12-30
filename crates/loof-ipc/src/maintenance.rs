//! IPC vocabulary of the Windows integration and maintenance tools of Settings → Advanced
//! ("Start with Windows", "Save a diagnostic bundle" and "Repair gloof". Settings
//! asks, the core executes: the core alone writes the Startup shortcut, its persisted choice and the
//! bundle, and the core alone diagnoses `current\` and hands the repair to the guardian.
//!
//! Every method is reserved for the Settings role. Only the repair has a topic ([`REPAIR_TOPIC`]),
//! pushed to the Settings connection without a subscription, like the update's.

use serde::{Deserialize, Serialize};

/// Settings-to-core command methods.
pub mod method {
    /// `{}` gives [`AutostartStatus`](super::AutostartStatus): what Windows will do at the next
    /// logon, read from the Startup folder and Windows' own switch.
    pub const AUTOSTART: &str = "settings.system.autostart";
    /// [`SetAutostart`](super::SetAutostart): creates or removes the Startup shortcut, remembers the
    /// choice so that updates and a new setup keep it, and gives the new
    /// [`AutostartStatus`](super::AutostartStatus). Refused where the status is unavailable.
    pub const AUTOSTART_SET: &str = "settings.system.autostart.set";
    /// [`ExportDiagnostics`](super::ExportDiagnostics): writes a zip of the logs and update records
    /// in the core's own temporary folder and gives
    /// [`DiagnosticsExported`](super::DiagnosticsExported). Never touches the network.
    pub const DIAGNOSTICS_EXPORT: &str = "settings.system.diagnostics.export";
    /// `{}` gives [`RepairDiagnosis`](super::RepairDiagnosis): what is wrong with the installed
    /// release, read from `current\`. No effect at all: Settings shows it before any repair.
    pub const REPAIR_DIAGNOSE: &str = "settings.system.repair.diagnose";
    /// [`RepairRequest`](super::RepairRequest) starts the repair of the installed version: the
    /// diagnostic again, the package from the feed (else the verified local one), then the guardian
    /// and the session stops. Gives [`RepairStatus`](super::RepairStatus), progress on
    /// [`REPAIR_TOPIC`](super::REPAIR_TOPIC). Refused when nothing is wrong, while an update runs, or
    /// while a transaction is open.
    pub const REPAIR_START: &str = "settings.system.repair.start";
    /// `{}` gives [`RepairStatus`](super::RepairStatus).
    pub const REPAIR_STATUS: &str = "settings.system.repair.status";
    /// `{}` gives the crash of the core the user has not dismissed yet, a
    /// [`CrashReport`](super::CrashReport), or `null`.
    pub const CRASH: &str = "settings.system.crash";
    /// `{}` forgets that crash: its banner leaves Home. Gives `null`.
    pub const CRASH_DISMISS: &str = "settings.system.crash.dismiss";
}

/// Topic of the pushed [`RepairStatus`].
pub const REPAIR_TOPIC: &str = "repair";

/// Whether gloof starts with Windows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutostartStatus {
    /// Why this copy of gloof cannot manage it, for the user: development build, disposable
    /// identity, daily installation, profile. `None` for the public installation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// Windows will start gloof at the next logon: the shortcut exists and Windows has not turned
    /// it off.
    pub enabled: bool,
    /// The shortcut exists but Windows' Startup apps (Task Manager, Settings > Apps > Startup) turned
    /// it off. Switching it on from Settings turns it back on.
    #[serde(default)]
    pub disabled_by_windows: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAutostart {
    pub enabled: bool,
}

/// No parameter: no path crosses the IPC. The core writes the zip in a folder
/// of its own; Settings copies it where the user chose.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportDiagnostics {}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsExported {
    /// The zip, in the core's own folder (`%TEMP%\gloof-diagnostics\`), named
    /// `gloof-diagnostics-<UTC time>.zip`. Settings copies it, then removes it.
    pub path: String,
    /// The entries of the zip, in order, `summary.txt` first.
    pub files: Vec<String>,
}

/// A crash of the core that waits for the user: written down by the UI host, which saw the
/// core die, and kept until the user dismisses it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashReport {
    /// When the core died, in milliseconds since the Unix epoch.
    pub unix_ms: u64,
    /// The exit code as Windows writes it, `0xC0000374`.
    pub exit_code: String,
    /// Crashes in the last ten minutes, this one included.
    pub in_window: u32,
    /// The crash was one too many: gloof was not started again.
    pub gave_up: bool,
    /// A diagnostic bundle was saved since.
    pub saved: bool,
}

/// The diagnostic of *Repair gloof…*.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairDiagnosis {
    /// Why this copy of gloof cannot be repaired from here, for the user: development build,
    /// candidate session, profile, a transaction still open. `None` when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// The installed version, the one a repair re-applies; empty outside an installation.
    #[serde(default)]
    pub version: String,
    /// The publisher the files were checked against; `None` for an unsigned build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    /// The files checked, in order.
    #[serde(default)]
    pub checked: Vec<String>,
    /// What is wrong, in the order of `checked`; empty when the release is intact.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<RepairFinding>,
}

impl RepairDiagnosis {
    /// A repair would do something: the release has damage and the core can repair it.
    pub fn repairable(&self) -> bool {
        self.unavailable.is_none() && !self.findings.is_empty()
    }
}

/// One damaged file of `current\`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairFinding {
    /// Its name in `current\` (never a full path: no path crosses the IPC).
    pub file: String,
    #[serde(flatten)]
    pub problem: RepairProblem,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "problem", rename_all = "snake_case")]
pub enum RepairProblem {
    Missing,
    /// Windows refuses its signature: the file was altered or truncated (`status`, the `HRESULT`).
    InvalidSignature {
        status: i32,
    },
    /// Signed by someone else (`found`), or not signed at all (`None`), where the installation is
    /// signed by `expected`.
    OtherPublisher {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        found: Option<String>,
        expected: String,
    },
}

/// No parameter: the core repairs the version that is installed, from the source it trusts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairRequest {}

/// Where the repair stands.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairStatus {
    pub phase: RepairPhase,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RepairPhase {
    #[default]
    Idle,
    /// The package of the installed version being downloaded, from 0 to 100.
    Downloading { percent: u8 },
    /// The package is checked against its SHA-256 and set aside.
    Verifying,
    /// The guardian took over: the session stops, gloof comes back repaired.
    Restarting,
    /// Nothing was changed. `message` is the cause, short, for the user.
    Failed {
        message: String,
        /// No package could be trusted (offline, and no local package with a known SHA-256):
        /// Settings offers the download page of the setup.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        needs_setup: bool,
    },
}

impl RepairPhase {
    /// A repair is under way: nothing else starts.
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Downloading { .. } | Self::Verifying | Self::Restarting
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_reads_without_its_optional_fields() {
        let status: AutostartStatus = serde_json::from_str(r#"{ "enabled": true }"#).unwrap();
        assert_eq!(
            status,
            AutostartStatus {
                unavailable: None,
                enabled: true,
                disabled_by_windows: false,
            }
        );
        let text = serde_json::to_string(&status).unwrap();
        assert!(!text.contains("unavailable"), "{text}");
    }

    #[test]
    fn the_methods_are_settings_methods() {
        for name in [
            method::AUTOSTART,
            method::AUTOSTART_SET,
            method::DIAGNOSTICS_EXPORT,
            method::REPAIR_DIAGNOSE,
            method::REPAIR_START,
            method::REPAIR_STATUS,
        ] {
            assert!(name.starts_with("settings.system."), "{name}");
        }
        let request: ExportDiagnostics = serde_json::from_str("{}").unwrap();
        assert_eq!(request, ExportDiagnostics {});
        // A path from the renderer is refused, never followed.
        assert!(serde_json::from_str::<ExportDiagnostics>(r#"{ "path": "C:\\x.zip" }"#).is_err());
    }

    #[test]
    fn the_repair_speaks_files_and_problems_never_paths() {
        let diagnosis = RepairDiagnosis {
            version: "0.2.0".into(),
            publisher: Some("Yann Mithieux".into()),
            checked: vec!["gloof-core.exe".into(), "gloof-settings.exe".into()],
            findings: vec![
                RepairFinding {
                    file: "gloof-settings.exe".into(),
                    problem: RepairProblem::Missing,
                },
                RepairFinding {
                    file: "gloof-core.exe".into(),
                    problem: RepairProblem::OtherPublisher {
                        found: None,
                        expected: "Yann Mithieux".into(),
                    },
                },
            ],
            ..RepairDiagnosis::default()
        };
        assert!(diagnosis.repairable());
        let text = serde_json::to_string(&diagnosis).unwrap();
        assert!(
            text.contains(r#"{"file":"gloof-settings.exe","problem":"missing"}"#),
            "{text}"
        );
        assert!(
            !text.contains("unavailable") && !text.contains("found"),
            "{text}"
        );
        assert_eq!(
            serde_json::from_str::<RepairDiagnosis>(&text).unwrap(),
            diagnosis
        );
        // Intact, or not repairable from here: nothing to start.
        assert!(!RepairDiagnosis::default().repairable());
        let elsewhere = RepairDiagnosis {
            unavailable: Some("Development build.".into()),
            ..diagnosis
        };
        assert!(!elsewhere.repairable());
        // The request names nothing: a version or a path from the renderer is refused.
        assert!(serde_json::from_str::<RepairRequest>("{}").is_ok());
        assert!(serde_json::from_str::<RepairRequest>(r#"{ "version": "0.1.0" }"#).is_err());
    }

    #[test]
    fn the_repair_status_says_when_only_the_setup_can_help() {
        let failed = RepairStatus {
            phase: RepairPhase::Failed {
                message: "Offline".into(),
                needs_setup: true,
            },
        };
        let text = serde_json::to_string(&failed).unwrap();
        assert_eq!(
            text,
            r#"{"phase":{"kind":"failed","message":"Offline","needs_setup":true}}"#
        );
        let plain: RepairStatus =
            serde_json::from_str(r#"{"phase":{"kind":"failed","message":"x"}}"#).unwrap();
        assert_eq!(
            plain.phase,
            RepairPhase::Failed {
                message: "x".into(),
                needs_setup: false
            }
        );
        assert!(RepairPhase::Downloading { percent: 3 }.is_busy());
        assert!(RepairPhase::Restarting.is_busy());
        assert!(!RepairPhase::Idle.is_busy() && !plain.phase.is_busy());
    }
}
