//! What the status row of Home says: two lines, `gloof` and `Windows`, in the anatomy of the
//! list under the map. Pure, so that the words are tested without a window. Nothing here edits.
//!
//! ```text
//! gloof 0.1.0-alpha.8   Up to date · checked 2 min ago          >
//! Windows               Starts with Windows · Taskbar hidden    >
//! ```
//!
//! `gloof` leads to Updates, `Windows` to the part of System of the same name. Both say the state
//! that is real: the update status the core sent, the logon entry Windows holds and the taskbar
//! setting as it is saved, not the draft being edited (the folded part of System reads the draft).

use loof_ipc::update::{Phase, UpdateStatus};
use loof_settings_model::update::{self as words, Tone as UpdateTone};

use crate::advanced::parts;

/// What `gloof` says between the core joining and its first answer about the updates.
const NOT_CHECKED: &str = "Not checked yet";

/// How the second line of a row reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    /// A release waits: the orchid of what answers to a gesture.
    Offer,
    Warn,
}

/// A row of the status: its name, and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StatusRow {
    pub name: String,
    pub text: String,
    pub tone: Tone,
}

impl StatusRow {
    fn new(name: impl Into<String>, text: impl Into<String>, tone: Tone) -> Self {
        Self {
            name: name.into(),
            text: text.into(),
            tone,
        }
    }
}

/// The `gloof` row: the installed version, then the state of the updates. Without the update status
/// it claims nothing: the core is not there to give it, or it is `joined` and has not answered yet.
pub(crate) fn gloof_row(
    version: Option<&str>,
    update: Option<&UpdateStatus>,
    joined: bool,
    now_ms: u64,
    utc_offset_secs: i64,
) -> StatusRow {
    let name = match version {
        Some(version) => format!("gloof {}", words::version_label(version)),
        None => "gloof".to_owned(),
    };
    let Some(status) = update else {
        let text = if joined {
            NOT_CHECKED
        } else {
            parts::NEEDS_CORE
        };
        return StatusRow::new(name, text, Tone::Plain);
    };
    let hero = words::hero(status, now_ms, utc_offset_secs);
    let (text, tone) = match hero.tone {
        UpdateTone::Ok => {
            let when = if status.phase == Phase::Checking {
                Some("checking\u{2026}".to_owned())
            } else {
                status.checked_unix_ms.map(|checked| {
                    format!(
                        "checked {}",
                        words::when_text(checked, now_ms, utc_offset_secs)
                    )
                })
            };
            let text = parts::join(std::iter::once("Up to date".to_owned()).chain(when));
            (text, Tone::Plain)
        }
        UpdateTone::Offer => (hero.title, Tone::Offer),
        UpdateTone::Warn => (hero.title, Tone::Warn),
        UpdateTone::Motion => (hero.title, Tone::Plain),
        // Never checked, or checking for the first time: the line says it. Updates off for this
        // installation: the title does.
        UpdateTone::Muted if status.blocked.is_none() => {
            (hero.line.unwrap_or(hero.title), Tone::Plain)
        }
        UpdateTone::Muted => (hero.title, Tone::Plain),
    };
    StatusRow::new(name, text, tone)
}

/// The `Windows` row, in the words of the part of System: whether gloof starts with Windows, and
/// whether the taskbar is hidden, **as saved**. `ready` is whether the core gave its settings; while
/// it has not, the row says `Needs the core`, like the part it leads to.
pub(crate) fn windows_row(
    ready: bool,
    autostart: Option<bool>,
    saved_taskbar_hidden: Option<bool>,
) -> StatusRow {
    let text = if ready {
        let pieces = parts::windows_state(autostart, saved_taskbar_hidden);
        if pieces.is_empty() {
            "Reading\u{2026}".to_owned()
        } else {
            parts::join(pieces)
        }
    } else {
        parts::NEEDS_CORE.to_owned()
    };
    StatusRow::new("Windows", text, Tone::Plain)
}

#[cfg(test)]
mod tests {
    use loof_ipc::update::{Available, Channel};

    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn status() -> UpdateStatus {
        UpdateStatus {
            current_version: "0.1.0-alpha.8".to_owned(),
            blocked: None,
            phase: Phase::Idle,
            available: None,
            checked_unix_ms: Some(NOW - 2 * 3_600_000),
            history: Vec::new(),
            channel: Some(Channel::Beta),
            channel_latest: Some("0.1.0-alpha.8".to_owned()),
            empty_channels: Vec::new(),
            auto_check: true,
            installed_notes_markdown: String::new(),
        }
    }

    fn offered() -> UpdateStatus {
        UpdateStatus {
            available: Some(Available {
                version: "0.1.0-alpha.9".to_owned(),
                notes_markdown: String::new(),
                size_bytes: 44_400_000,
                rollbacks: 0,
                needs_explicit_choice: false,
                manual_download: false,
            }),
            channel_latest: None,
            ..status()
        }
    }

    fn row(update: Option<&UpdateStatus>) -> StatusRow {
        gloof_row(Some("0.1.0-alpha.8"), update, false, NOW, 0)
    }

    #[test]
    fn gloof_says_up_to_date_with_the_hour_of_the_check() {
        let row = row(Some(&UpdateStatus {
            checked_unix_ms: Some(NOW - 2 * 60_000),
            ..status()
        }));
        assert_eq!(row.name, "gloof 0.1.0-alpha.8");
        assert_eq!(row.text, "Up to date \u{b7} checked 2 min ago");
        assert_eq!(row.tone, Tone::Plain);
        // Further back, the clock time of the check, as the Updates page says it.
        let row = self::row(Some(&status()));
        assert!(
            row.text.starts_with("Up to date \u{b7} checked "),
            "{}",
            row.text
        );
    }

    #[test]
    fn gloof_names_the_release_on_offer_in_the_orchid() {
        let row = row(Some(&offered()));
        assert_eq!(row.name, "gloof 0.1.0-alpha.8");
        assert_eq!(row.text, "0.1.0-alpha.9 is available");
        assert_eq!(row.tone, Tone::Offer);
    }

    #[test]
    fn gloof_without_the_core_claims_nothing() {
        let row = row(None);
        assert_eq!(row.name, "gloof 0.1.0-alpha.8");
        assert_eq!(row.text, "Needs the core");
        // The version is not known either: the name is the product's.
        assert_eq!(gloof_row(None, None, false, NOW, 0).name, "gloof");
    }

    #[test]
    fn a_core_that_has_joined_and_not_answered_yet_is_not_a_missing_core() {
        let row = gloof_row(Some("0.1.0-alpha.8"), None, true, NOW, 0);
        assert_eq!(row.text, NOT_CHECKED);
        assert_ne!(row.text, parts::NEEDS_CORE);
    }

    #[test]
    fn gloof_keeps_the_other_states_short() {
        let checking = UpdateStatus {
            phase: Phase::Checking,
            ..status()
        };
        assert_eq!(
            row(Some(&checking)).text,
            "Up to date \u{b7} checking\u{2026}"
        );
        let never = UpdateStatus {
            checked_unix_ms: None,
            ..status()
        };
        assert_eq!(row(Some(&never)).text, "Not checked yet");
        let blocked = UpdateStatus {
            blocked: Some("Development build.".to_owned()),
            checked_unix_ms: None,
            ..status()
        };
        assert_eq!(
            row(Some(&blocked)).text,
            "Updates are off for this installation"
        );
        let downloading = UpdateStatus {
            phase: Phase::Downloading { percent: 40 },
            ..offered()
        };
        assert_eq!(row(Some(&downloading)).text, "Downloading 0.1.0-alpha.9");
    }

    #[test]
    fn windows_says_the_saved_state_in_the_words_of_the_part() {
        assert_eq!(
            windows_row(true, Some(true), Some(true)).text,
            "Starts with Windows \u{b7} Taskbar hidden"
        );
        assert_eq!(
            windows_row(true, Some(false), Some(false)).text,
            "Doesn't start with Windows \u{b7} Taskbar shown"
        );
        assert_eq!(windows_row(true, Some(true), Some(true)).name, "Windows");
        assert_eq!(windows_row(false, Some(true), Some(true)).tone, Tone::Plain);
    }

    #[test]
    fn windows_without_the_core_needs_it_and_does_not_guess() {
        assert_eq!(windows_row(false, None, None).text, "Needs the core");
        // Even a stale answer is not repeated while the settings are missing.
        assert_eq!(
            windows_row(false, Some(true), Some(true)).text,
            "Needs the core"
        );
        // The settings are there, Windows has not answered: only what is known is said.
        assert_eq!(windows_row(true, None, Some(true)).text, "Taskbar hidden");
        assert_eq!(windows_row(true, None, None).text, "Reading\u{2026}");
    }

    #[test]
    fn the_words_are_the_ones_of_the_folded_part() {
        // One source: the part of System and the row of Home cannot drift apart.
        let facts = parts::Facts {
            autostart: Some(true),
            taskbar_hidden: Some(false),
            ..parts::Facts::default()
        };
        assert_eq!(
            parts::summary("windows", &facts).as_deref(),
            Some(windows_row(true, Some(true), Some(false)).text.as_str())
        );
    }
}
