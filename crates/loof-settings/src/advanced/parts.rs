//! What a folded part of System says: what it holds, or what is set in it. Pure, so that the
//! words are tested without a window.
//!
//! ```text
//! > Troubleshooting    Restart · Repair · Configuration · Logs · Activity · Diagnostic
//! > Windows            Starts with Windows · Taskbar hidden · Economy
//! > About              0.1.0-alpha.8 · Public release
//! > Developer          Off
//! > Reset and remove   Reset · Reset layout · Uninstall gloof
//! ```

/// The key of `settings-ui.json` that remembers the open part.
pub(super) const KEY: &str = "system_part";
/// The part that is open the first time.
pub(super) const DEFAULT: &str = "troubleshooting";
/// What `Windows` says while there is no core to read its settings from, and why it does not unfold.
pub(crate) const NEEDS_CORE: &str = "Needs the core";

/// The separator of the pieces of a summary.
const SEPARATOR: &str = " \u{b7} ";

/// What the page knows of the state a summary reads. A piece the page does not know yet (the core
/// has not answered) is left out rather than guessed.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// Whether gloof starts with Windows.
    pub autostart: Option<bool>,
    /// The draft value of the taskbar setting: hidden or not.
    pub taskbar_hidden: Option<bool>,
    /// The label of the fullscreen choice (`Economy`).
    pub saving: Option<String>,
    pub version: Option<String>,
    pub installation: Option<String>,
    pub developer: bool,
}

/// The summary of the part `id`, `None` for a part that has none.
pub(crate) fn summary(id: &str, facts: &Facts) -> Option<String> {
    let text = match id {
        // The first words of each row, short enough to stay on one line at the opening width.
        "troubleshooting" => [
            "Restart",
            "Repair",
            "Configuration",
            "Logs",
            "Activity",
            "Diagnostic",
        ]
        .join(SEPARATOR),
        "windows" => join(
            windows_state(facts.autostart, facts.taskbar_hidden)
                .into_iter()
                .chain(facts.saving.clone()),
        ),
        "about" => join(
            [facts.version.clone(), facts.installation.clone()]
                .into_iter()
                .flatten(),
        ),
        "developer" => if facts.developer { "On" } else { "Off" }.to_owned(),
        "reset-and-remove" => ["Reset", "Reset layout", "Uninstall gloof"].join(SEPARATOR),
        _ => return None,
    };
    Some(text).filter(|text| !text.is_empty())
}

/// What `Windows` says of the two settings that decide how gloof lives with it: the pieces are
/// left out while they are unknown. Home states the saved ones in the same words.
pub(crate) fn windows_state(autostart: Option<bool>, taskbar_hidden: Option<bool>) -> Vec<String> {
    let autostart = autostart.map(|on| {
        if on {
            "Starts with Windows"
        } else {
            "Doesn't start with Windows"
        }
    });
    let taskbar = taskbar_hidden.map(|hidden| {
        if hidden {
            "Taskbar hidden"
        } else {
            "Taskbar shown"
        }
    });
    autostart
        .into_iter()
        .chain(taskbar)
        .map(str::to_owned)
        .collect()
}

/// The pieces of a summary, joined by the separator ([`SEPARATOR`]).
pub(crate) fn join(pieces: impl IntoIterator<Item = String>) -> String {
    pieces.into_iter().collect::<Vec<_>>().join(SEPARATOR)
}

#[cfg(test)]
mod tests {
    use super::super::SECTIONS;
    use super::*;

    fn facts() -> Facts {
        Facts {
            autostart: Some(true),
            taskbar_hidden: Some(true),
            saving: Some("Economy".into()),
            version: Some("0.1.0-alpha.8".into()),
            installation: Some("Public release".into()),
            developer: false,
        }
    }

    #[test]
    fn a_folded_part_says_what_the_schema_of_the_issue_says() {
        let facts = facts();
        assert_eq!(
            summary("windows", &facts).as_deref(),
            Some("Starts with Windows \u{b7} Taskbar hidden \u{b7} Economy")
        );
        assert_eq!(
            summary("about", &facts).as_deref(),
            Some("0.1.0-alpha.8 \u{b7} Public release")
        );
        assert_eq!(summary("developer", &facts).as_deref(), Some("Off"));
        assert_eq!(
            summary("reset-and-remove", &facts).as_deref(),
            Some("Reset \u{b7} Reset layout \u{b7} Uninstall gloof")
        );
        // Every word of the Troubleshooting summary starts the label of a line of the part.
        let text = summary("troubleshooting", &facts).unwrap();
        for word in ["Restart", "Repair", "Configuration", "Logs", "Diagnostic"] {
            assert!(text.contains(word), "{word}");
        }
    }

    #[test]
    fn the_summary_follows_the_state() {
        let off = Facts {
            autostart: Some(false),
            taskbar_hidden: Some(false),
            saving: Some("Pause".into()),
            developer: true,
            ..facts()
        };
        assert_eq!(
            summary("windows", &off).as_deref(),
            Some("Doesn't start with Windows \u{b7} Taskbar shown \u{b7} Pause")
        );
        assert_eq!(summary("developer", &off).as_deref(), Some("On"));
    }

    #[test]
    fn what_the_page_does_not_know_yet_is_left_out() {
        let nothing = Facts::default();
        assert_eq!(summary("windows", &nothing), None);
        assert_eq!(summary("about", &nothing), None);
        let partial = Facts {
            taskbar_hidden: Some(true),
            ..Facts::default()
        };
        assert_eq!(
            summary("windows", &partial).as_deref(),
            Some("Taskbar hidden")
        );
        // A part that does not exist has none.
        assert_eq!(summary("elsewhere", &facts()), None);
    }

    #[test]
    fn every_part_of_the_page_has_a_summary() {
        for section in &SECTIONS {
            assert!(summary(section.id, &facts()).is_some(), "{}", section.id);
        }
    }

    #[test]
    fn the_first_opening_is_a_part_of_the_page() {
        assert!(SECTIONS.iter().any(|section| section.id == DEFAULT));
        assert_eq!(SECTIONS[0].id, DEFAULT);
    }
}
