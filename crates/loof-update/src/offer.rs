//! The release whose Bar element the user hid, kept in `update\dismissed.json` so that the
//! choice survives a restart. The hidden version only silences the Bar: Settings keeps showing the
//! update, and a more recent release is offered again because the comparison is on the version.

use std::io;
use std::path::Path;

use loof_profile::install::update;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Dismissed {
    version: String,
}

/// The dismissed version of an install root. Absent, unreadable or damaged, nothing is dismissed:
/// the Bar shows the offer once more, which is the harmless side of a lost file.
pub fn load_dismissed(root: &Path) -> Option<String> {
    let body = std::fs::read_to_string(update::dismissed_file(root)).ok()?;
    let dismissed: Dismissed = serde_json::from_str(&body).ok()?;
    Some(dismissed.version).filter(|version| !version.is_empty())
}

/// Remembers that the Bar's element for `version` was hidden, replacing any earlier choice.
pub fn save_dismissed(root: &Path, version: &str) -> io::Result<()> {
    let body = serde_json::to_vec_pretty(&Dismissed {
        version: version.to_owned(),
    })
    .map_err(io::Error::other)?;
    crate::write_atomic(&update::dismissed_file(root), &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;

    #[test]
    fn the_dismissed_version_survives_a_round_trip_and_the_last_one_wins() {
        let root = Root::new("offer-round-trip");
        assert_eq!(load_dismissed(root.path()), None);
        save_dismissed(root.path(), "0.2.0").unwrap();
        assert_eq!(load_dismissed(root.path()).as_deref(), Some("0.2.0"));
        save_dismissed(root.path(), "0.3.0-beta.1").unwrap();
        assert_eq!(load_dismissed(root.path()).as_deref(), Some("0.3.0-beta.1"));
        let body = std::fs::read_to_string(update::dismissed_file(root.path())).unwrap();
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["version"], "0.3.0-beta.1");
    }

    #[test]
    fn a_damaged_or_empty_file_dismisses_nothing() {
        let root = Root::new("offer-damaged");
        let file = update::dismissed_file(root.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for body in [
            "{ not json",
            "",
            "{}",
            r#"{"version":""}"#,
            r#"{"version":3}"#,
        ] {
            std::fs::write(&file, body).unwrap();
            assert_eq!(load_dismissed(root.path()), None, "{body:?}");
        }
        // A damaged file does not stop the next dismissal from being saved.
        save_dismissed(root.path(), "0.2.0").unwrap();
        assert_eq!(load_dismissed(root.path()).as_deref(), Some("0.2.0"));
    }
}
