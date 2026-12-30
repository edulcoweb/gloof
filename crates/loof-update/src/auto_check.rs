//! *Check automatically*, kept in `update\auto_check.json` so that the choice survives a
//! restart, a swap and a rollback, like the channel. On by default: an absent, unreadable or damaged
//! file reads as on, the side where an update is not missed.

use std::io;
use std::path::Path;

use loof_profile::install::update;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct AutoCheck {
    enabled: bool,
}

/// Whether the core of `root` checks the feed on its own.
pub fn load(root: &Path) -> bool {
    std::fs::read_to_string(update::auto_check_file(root))
        .ok()
        .and_then(|body| serde_json::from_str::<AutoCheck>(&body).ok())
        .is_none_or(|choice| choice.enabled)
}

/// Remembers the user's choice, replacing any earlier one.
pub fn save(root: &Path, enabled: bool) -> io::Result<()> {
    let body = serde_json::to_vec_pretty(&AutoCheck { enabled }).map_err(io::Error::other)?;
    crate::write_atomic(&update::auto_check_file(root), &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;

    #[test]
    fn on_by_default_and_the_choice_survives_a_round_trip() {
        let root = Root::new("auto-check-round-trip");
        assert!(load(root.path()));
        save(root.path(), false).unwrap();
        assert!(!load(root.path()));
        save(root.path(), true).unwrap();
        assert!(load(root.path()));
        let body = std::fs::read_to_string(update::auto_check_file(root.path())).unwrap();
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["enabled"], true);
    }

    #[test]
    fn a_damaged_file_reads_as_on() {
        let root = Root::new("auto-check-damaged");
        let file = update::auto_check_file(root.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for body in ["{ not json", "", "{}", r#"{"enabled":"no"}"#] {
            std::fs::write(&file, body).unwrap();
            assert!(load(root.path()), "{body:?}");
        }
        std::fs::write(&file, r#"{"enabled":false}"#).unwrap();
        assert!(!load(root.path()));
    }
}
