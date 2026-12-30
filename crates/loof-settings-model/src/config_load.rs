//! How the core read `gloof.toml`: the safe fallback for a file it could not read, the
//! values it set aside while the rest of the file applies, or the file it leaves as
//! it is because a development build runs on the installed release's profile. Settings tells
//! it in a banner under the header, which lives as long as the core runs on that reading.

use loof_ipc::settings::ConfigLoad;

/// What the banner reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigLoadSeverity {
    /// The whole file was not loaded: the core runs on its safe defaults.
    Fallback,
    /// The file is left as it is: Settings does not save the configuration.
    ReadOnly,
    /// Some values were set aside: they use their defaults.
    SetAside,
}

/// The banner's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigLoadNotice {
    pub severity: ConfigLoadSeverity,
    pub title: String,
    pub text: String,
}

/// The banner for `load`; `None` when the file loaded whole.
pub fn notice(load: &ConfigLoad) -> Option<ConfigLoadNotice> {
    if let Some(reason) = &load.fallback {
        return Some(ConfigLoadNotice {
            severity: ConfigLoadSeverity::Fallback,
            title: "gloof.toml was not loaded.".to_owned(),
            text: format!(
                "gloof runs on safe defaults ({reason}). The file is kept as it is and Settings will not save over it: fix or restore it, then restart gloof."
            ),
        });
    }
    if let Some(reason) = &load.read_only {
        let mut lines = vec![format!(
            "{reason}. Settings does not save the configuration here; run this build with a named profile (dev-run.ps1 -Profile <name>) to edit one."
        )];
        if !load.set_aside.is_empty() {
            lines.push("Values set aside, using their defaults:".to_owned());
            lines.extend(load.set_aside.iter().map(|entry| format!("• {entry}")));
        }
        return Some(ConfigLoadNotice {
            severity: ConfigLoadSeverity::ReadOnly,
            title: "gloof.toml is read-only for this development build.".to_owned(),
            text: lines.join("\n"),
        });
    }
    if load.set_aside.is_empty() {
        return None;
    }
    let (title, subject) = match load.set_aside.len() {
        1 => (
            "A value of gloof.toml was set aside.",
            "It uses its default",
        ),
        _ => (
            "Some values of gloof.toml were set aside.",
            "They use their defaults",
        ),
    };
    let mut lines = vec![format!("{subject} until the file is fixed:")];
    lines.extend(load.set_aside.iter().map(|entry| format!("• {entry}")));
    lines.push(
        "Saving the configuration here replaces the file; a copy of it is kept first in gloof.toml.set-aside.bak."
            .to_owned(),
    );
    Some(ConfigLoadNotice {
        severity: ConfigLoadSeverity::SetAside,
        title: title.to_owned(),
        text: lines.join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_load_has_no_notice() {
        assert_eq!(notice(&ConfigLoad::default()), None);
    }

    #[test]
    fn a_fallback_says_the_file_is_preserved() {
        let notice = notice(&ConfigLoad {
            fallback: Some("unreadable `version`".to_owned()),
            ..ConfigLoad::default()
        })
        .unwrap();
        assert_eq!(notice.severity, ConfigLoadSeverity::Fallback);
        assert!(notice.text.contains("unreadable `version`"));
        assert!(notice.text.contains("will not save over it"));
    }

    #[test]
    fn values_set_aside_are_listed_with_the_backup() {
        let notice = notice(&ConfigLoad {
            set_aside: vec![
                "surface[0].monitor (surface \"main\"): invalid type".to_owned(),
                "fullscreen_saving: invalid type".to_owned(),
            ],
            ..ConfigLoad::default()
        })
        .unwrap();
        assert_eq!(notice.severity, ConfigLoadSeverity::SetAside);
        assert_eq!(notice.title, "Some values of gloof.toml were set aside.");
        assert!(
            notice
                .text
                .contains("• surface[0].monitor (surface \"main\"): invalid type")
        );
        assert!(notice.text.contains("• fullscreen_saving: invalid type"));
        assert!(notice.text.contains("gloof.toml.set-aside.bak"));
    }

    /// A read-only file is never said to be replaced by a save, even with values set aside.
    #[test]
    fn a_read_only_file_tells_how_to_edit_a_configuration() {
        let notice = notice(&ConfigLoad {
            set_aside: vec!["fullscreen_saving: invalid type".to_owned()],
            read_only: Some("gloof.toml is at schema v11".to_owned()),
            ..ConfigLoad::default()
        })
        .unwrap();
        assert_eq!(notice.severity, ConfigLoadSeverity::ReadOnly);
        assert!(notice.text.starts_with("gloof.toml is at schema v11."));
        assert!(notice.text.contains("-Profile"));
        assert!(notice.text.contains("• fullscreen_saving: invalid type"));
        assert!(!notice.text.contains("set-aside.bak"));
    }
}
