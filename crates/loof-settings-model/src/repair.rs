//! What *Repair gloof…* says (System › Repair & recovery): the row, its button through
//! the repair's phases, the dialog that shows the diagnostic before any action, and the outcome of
//! the last repair. All of it is pure, over [`loof_ipc::maintenance`]: the core diagnoses and
//! repairs, this module only describes.
//!
//! It also holds the words and the draft edit of the two tools that bring a broken desktop back:
//! *Reset desktop layout* and *Open configuration file*.

use serde_json::Value;

use loof_ipc::maintenance::{RepairDiagnosis, RepairPhase, RepairProblem};
use loof_ipc::update::{LastState, LastUpdate};

/// Where the setup of gloof is offered, when no package can be trusted or the publisher changed.
pub const DOWNLOAD_URL: &str = "https://gloof.app/download/";

/// The label says the situation; the button (`Repair gloof`, [`button_label`]) says the gesture.
pub const ROW_LABEL: &str = "Damaged installation";

/// The row's description.
pub const ROW_TEXT: &str = "Check gloof's program files, and reinstall this version if one is missing or damaged. Your settings, themes and files are kept.";

/// *Reset desktop layout*: the row and its confirmation.
pub const RESET_LABEL: &str = "Desktop layout";
/// The button of the row names the gesture.
pub const RESET_BUTTON: &str = "Reset layout";
pub const RESET_TEXT: &str = "Put the Bars and Docks back as gloof ships them: one Bar and one Dock with their default Modules. It only makes unsaved changes: nothing changes until you Save, and Discard undoes it. What you set for all bars or all docks, and every setting outside the layout, is kept.";
pub const RESET_TITLE: &str = "Reset the desktop layout?";
pub const RESET_CONFIRM: &str = "Reset layout";
/// What the confirmation says is replaced: the objects of the draft, by count.
pub fn reset_warning(objects: usize) -> String {
    let lead = match objects {
        0 => "Your unsaved changes hold no Bar or Dock.".to_owned(),
        1 => "Your 1 Bar or Dock and its Modules are replaced by the shipped ones.".to_owned(),
        count => format!(
            "Your {count} Bars and Docks and their Modules are replaced by the shipped ones."
        ),
    };
    // The layout comes back by a relaunch of the host alone, not of the shell.
    format!("{lead} When you save, your Bars and Docks reload for a moment.")
}

/// *Open configuration file*: the row. The file opens in the system's editor, so it works with no
/// core: it is the way out when a configuration keeps the desktop from starting.
pub const CONFIG_FILE_LABEL: &str = "Configuration file";
pub const CONFIG_FILE_TEXT: &str = "The file gloof reads at start. Open it to fix a setting by hand when the desktop will not start.";

/// The surfaces `settings.layout.default` answered, if the answer is a usable layout: a non-empty
/// `surface` array.
pub fn default_layout(answer: &Value) -> Option<Vec<Value>> {
    let surfaces = answer.get("surface")?.as_array()?;
    (!surfaces.is_empty()).then(|| surfaces.clone())
}

/// *Reset desktop layout* on the configuration draft: the `surface` array becomes the shipped one.
/// Nothing else moves. Returns whether the draft changed.
pub fn reset_layout(config: &mut Value, default: &[Value]) -> bool {
    let shipped = Value::Array(default.to_vec());
    if config.get("surface") == Some(&shipped) {
        return false;
    }
    if !config.is_object() {
        *config = Value::Object(serde_json::Map::new());
    }
    config["surface"] = shipped;
    true
}

/// The label of the row's button.
pub fn button_label(phase: &RepairPhase, checking: bool) -> String {
    if checking {
        return "Checking\u{2026}".to_owned();
    }
    match phase {
        RepairPhase::Downloading { percent } => format!("Downloading {percent}%"),
        RepairPhase::Verifying => "Verifying\u{2026}".to_owned(),
        RepairPhase::Restarting => "Restarting\u{2026}".to_owned(),
        RepairPhase::Idle | RepairPhase::Failed { .. } => "Repair gloof".to_owned(),
    }
}

/// The row's button may be clicked: connected, and nothing under way.
pub fn button_usable(phase: &RepairPhase, checking: bool, connected: bool) -> bool {
    connected && !checking && !phase.is_busy()
}

/// What is wrong with one file, in words.
pub fn problem_text(problem: &RepairProblem) -> String {
    match problem {
        RepairProblem::Missing => "Missing".to_owned(),
        RepairProblem::InvalidSignature { .. } => {
            "Damaged: Windows no longer accepts its signature".to_owned()
        }
        RepairProblem::OtherPublisher {
            found: Some(found),
            expected,
        } => format!("Signed by {found}, not by {expected}"),
        RepairProblem::OtherPublisher {
            found: None,
            expected,
        } => format!("Not signed by {expected}"),
    }
}

/// The tint of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Nothing to do, or nothing possible.
    Info,
    /// A repair is proposed: an action that restarts gloof, safe for the user's data.
    Plain,
}

/// The dialog that shows the diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub tone: Tone,
    pub title: String,
    pub description: String,
    /// The line above the list of damaged files, when there are some.
    pub list_title: Option<String>,
    /// One line per damaged file: its name, then what is wrong.
    pub findings: Vec<(String, String)>,
    /// The label of the button that starts the repair, when one can start.
    pub confirm: Option<&'static str>,
    /// The intact release offers the diagnostic bundle instead.
    pub offers_bundle: bool,
}

pub const CONFIRM_LABEL: &str = "Repair and restart";

/// The dialog for `diagnosis`.
pub fn dialog(diagnosis: &RepairDiagnosis) -> Dialog {
    let version = if diagnosis.version.is_empty() {
        "gloof".to_owned()
    } else {
        format!("gloof {}", diagnosis.version)
    };
    let findings: Vec<(String, String)> = diagnosis
        .findings
        .iter()
        .map(|finding| (finding.file.clone(), problem_text(&finding.problem)))
        .collect();
    if let Some(reason) = &diagnosis.unavailable {
        return Dialog {
            tone: Tone::Info,
            title: "gloof can't be repaired from here".to_owned(),
            description: reason.clone(),
            list_title: (!findings.is_empty()).then(|| damaged_line(&findings, diagnosis)),
            findings,
            confirm: None,
            offers_bundle: false,
        };
    }
    if findings.is_empty() {
        let signed = diagnosis
            .publisher
            .as_deref()
            .map(|publisher| format!(" and signed by {publisher}"))
            .unwrap_or_default();
        return Dialog {
            tone: Tone::Info,
            title: format!("{version} is intact"),
            description: format!(
                "Its {} program files are present{signed}: there is nothing to repair. If gloof still misbehaves, save a diagnostic bundle and attach it to a bug report.",
                diagnosis.checked.len()
            ),
            list_title: None,
            findings,
            confirm: None,
            offers_bundle: true,
        };
    }
    Dialog {
        tone: Tone::Plain,
        title: format!("Repair {version}?"),
        description: "gloof downloads this version again, reinstalls it and restarts. The Windows taskbar stays visible meanwhile. Your settings, themes and files are kept, and if the repair fails, gloof comes back as it is now.".to_owned(),
        list_title: Some(damaged_line(&findings, diagnosis)),
        findings,
        confirm: Some(CONFIRM_LABEL),
        offers_bundle: false,
    }
}

fn damaged_line(findings: &[(String, String)], diagnosis: &RepairDiagnosis) -> String {
    let checked = diagnosis.checked.len().max(findings.len());
    match findings.len() {
        1 => format!("1 of {checked} program files needs repair:"),
        count => format!("{count} of {checked} program files need repair:"),
    }
}

/// The row's line under its description while a repair runs, or after one failed in this session.
pub fn phase_line(phase: &RepairPhase) -> Option<String> {
    match phase {
        RepairPhase::Idle => None,
        RepairPhase::Downloading { .. } => {
            Some("Downloading this version of gloof again\u{2026}".to_owned())
        }
        RepairPhase::Verifying => Some("Checking the downloaded package\u{2026}".to_owned()),
        RepairPhase::Restarting => {
            Some("gloof restarts to finish the repair. This window closes.".to_owned())
        }
        RepairPhase::Failed { message, .. } => Some(format!(
            "The repair did not start. {}. Nothing was changed.",
            message.trim_end_matches('.')
        )),
    }
}

/// A failure only the setup can get past: the row offers it.
pub fn needs_setup(phase: &RepairPhase) -> bool {
    matches!(
        phase,
        RepairPhase::Failed {
            needs_setup: true,
            ..
        }
    )
}

/// The last repair of the install's history, as the row says it: when, and how it ended.
pub fn last_repair_line(history: &[LastUpdate], when: impl Fn(u64) -> String) -> Option<String> {
    let last = history.iter().find(|entry| entry.repair)?;
    let outcome = match last.state {
        LastState::Committed => "repaired",
        LastState::RolledBack => "undone, gloof came back as it was",
        LastState::Aborted => "stopped before changing anything",
        LastState::InProgress => "in progress",
    };
    Some(format!(
        "Last repair: {}, {outcome}.",
        when(last.updated_unix_ms)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_ipc::maintenance::RepairFinding;

    fn diagnosis(findings: Vec<RepairFinding>) -> RepairDiagnosis {
        RepairDiagnosis {
            version: "0.2.0".into(),
            publisher: Some("Yann Mithieux".into()),
            checked: vec!["a.exe".into(), "b.exe".into(), "c.dll".into()],
            findings,
            ..RepairDiagnosis::default()
        }
    }

    fn missing(file: &str) -> RepairFinding {
        RepairFinding {
            file: file.into(),
            problem: RepairProblem::Missing,
        }
    }

    #[test]
    fn the_shipped_layout_replaces_the_surfaces_and_nothing_else() {
        let shipped = serde_json::json!([{ "type": "bar", "name": "bar" }, { "type": "dock", "name": "dock" }]);
        let default = default_layout(&serde_json::json!({ "surface": shipped })).unwrap();
        assert_eq!(default.len(), 2);

        let mut config = serde_json::json!({
            "version": 4,
            "hide_taskbar": false,
            "surface": [{ "type": "dock", "name": "dock-main", "edge": "left" }],
        });
        assert!(reset_layout(&mut config, &default));
        assert_eq!(config["surface"], shipped);
        assert_eq!(config["hide_taskbar"], false);
        assert_eq!(config["version"], 4);
        // A second reset finds the layout already shipped: the draft does not move.
        assert!(!reset_layout(&mut config, &default));

        // A configuration without a layout gets one.
        let mut empty = serde_json::json!({});
        assert!(reset_layout(&mut empty, &default));
        assert_eq!(empty["surface"], shipped);
    }

    #[test]
    fn an_unusable_answer_is_not_a_layout() {
        for answer in [
            serde_json::json!({}),
            serde_json::json!({ "surface": [] }),
            serde_json::json!({ "surface": "bar" }),
            serde_json::json!(null),
        ] {
            assert_eq!(default_layout(&answer), None, "{answer}");
        }
    }

    #[test]
    fn the_confirmation_counts_what_is_replaced() {
        assert!(reset_warning(1).starts_with("Your 1 Bar or Dock "));
        assert!(reset_warning(3).starts_with("Your 3 Bars and Docks "));
        assert!(reset_warning(0).starts_with("Your unsaved changes hold no Bar or Dock"));
        assert!(!reset_warning(2).contains("restart"));
    }

    #[test]
    fn the_button_follows_the_phases_and_waits_for_the_core() {
        assert_eq!(button_label(&RepairPhase::Idle, false), "Repair gloof");
        assert_eq!(button_label(&RepairPhase::Idle, true), "Checking\u{2026}");
        assert_eq!(
            button_label(&RepairPhase::Downloading { percent: 42 }, false),
            "Downloading 42%"
        );
        assert_eq!(
            button_label(&RepairPhase::Restarting, false),
            "Restarting\u{2026}"
        );
        let failed = RepairPhase::Failed {
            message: "Offline".into(),
            needs_setup: true,
        };
        assert_eq!(button_label(&failed, false), "Repair gloof");
        assert!(button_usable(&failed, false, true));
        assert!(!button_usable(&RepairPhase::Idle, false, false));
        assert!(!button_usable(&RepairPhase::Idle, true, true));
        assert!(!button_usable(&RepairPhase::Verifying, false, true));
        assert!(needs_setup(&failed));
        assert!(!needs_setup(&RepairPhase::Idle));
    }

    #[test]
    fn every_problem_has_its_words() {
        assert_eq!(problem_text(&RepairProblem::Missing), "Missing");
        assert!(
            problem_text(&RepairProblem::InvalidSignature { status: -1 }).starts_with("Damaged")
        );
        assert_eq!(
            problem_text(&RepairProblem::OtherPublisher {
                found: Some("Someone".into()),
                expected: "Yann Mithieux".into(),
            }),
            "Signed by Someone, not by Yann Mithieux"
        );
        assert_eq!(
            problem_text(&RepairProblem::OtherPublisher {
                found: None,
                expected: "Yann Mithieux".into(),
            }),
            "Not signed by Yann Mithieux"
        );
    }

    #[test]
    fn an_intact_release_offers_the_bundle_and_no_repair() {
        let shown = dialog(&diagnosis(Vec::new()));
        assert_eq!(shown.tone, Tone::Info);
        assert_eq!(shown.title, "gloof 0.2.0 is intact");
        assert!(
            shown
                .description
                .contains("3 program files are present and signed by Yann Mithieux")
        );
        assert!(shown.offers_bundle && shown.confirm.is_none());
        // Unsigned (a probe build): no publisher named.
        let unsigned = RepairDiagnosis {
            publisher: None,
            ..diagnosis(Vec::new())
        };
        assert!(
            dialog(&unsigned)
                .description
                .contains("files are present: there")
        );
    }

    #[test]
    fn a_damaged_release_lists_its_files_and_asks_before_repairing() {
        let shown = dialog(&diagnosis(vec![
            missing("b.exe"),
            RepairFinding {
                file: "c.dll".into(),
                problem: RepairProblem::InvalidSignature { status: -1 },
            },
        ]));
        assert_eq!(shown.tone, Tone::Plain);
        assert_eq!(shown.title, "Repair gloof 0.2.0?");
        assert!(shown.description.contains("taskbar stays visible"));
        assert!(
            shown
                .description
                .contains("settings, themes and files are kept")
        );
        assert_eq!(
            shown.list_title.as_deref(),
            Some("2 of 3 program files need repair:")
        );
        assert_eq!(
            shown.findings[0],
            ("b.exe".to_owned(), "Missing".to_owned())
        );
        assert_eq!(shown.confirm, Some(CONFIRM_LABEL));
        let one = dialog(&diagnosis(vec![missing("a.exe")]));
        assert_eq!(
            one.list_title.as_deref(),
            Some("1 of 3 program files needs repair:")
        );
    }

    #[test]
    fn a_core_that_cannot_repair_says_why_and_offers_nothing() {
        let shown = dialog(&RepairDiagnosis {
            unavailable: Some("An update is in progress: repair gloof when it ends.".into()),
            ..diagnosis(vec![missing("a.exe")])
        });
        assert_eq!(shown.title, "gloof can't be repaired from here");
        assert!(shown.description.starts_with("An update is in progress"));
        assert!(shown.confirm.is_none() && !shown.offers_bundle);
        // The damage is still shown, for the user to know.
        assert_eq!(shown.findings.len(), 1);
    }

    #[test]
    fn the_row_says_the_phase_and_the_last_repair() {
        assert_eq!(phase_line(&RepairPhase::Idle), None);
        let failed = phase_line(&RepairPhase::Failed {
            message: "No trusted copy of this version could be found.".into(),
            needs_setup: true,
        })
        .unwrap();
        assert_eq!(
            failed,
            "The repair did not start. No trusted copy of this version could be found. Nothing was changed."
        );
        assert!(
            phase_line(&RepairPhase::Restarting)
                .unwrap()
                .contains("closes")
        );
        let entry = |repair: bool, state: LastState| LastUpdate {
            transaction_id: "t".into(),
            state,
            source_version: "0.2.0".into(),
            target_version: "0.2.0".into(),
            reason: None,
            unproven: false,
            updated_unix_ms: 7,
            acknowledged: true,
            log_tail: Vec::new(),
            repair,
        };
        let when = |ms: u64| format!("at {ms}");
        assert_eq!(
            last_repair_line(&[entry(false, LastState::Committed)], when),
            None
        );
        assert_eq!(
            last_repair_line(
                &[
                    entry(false, LastState::Committed),
                    entry(true, LastState::RolledBack)
                ],
                when
            )
            .as_deref(),
            Some("Last repair: at 7, undone, gloof came back as it was.")
        );
        assert_eq!(
            last_repair_line(&[entry(true, LastState::Committed)], when).as_deref(),
            Some("Last repair: at 7, repaired.")
        );
    }
}
