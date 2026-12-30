//! The release channel the user chose, kept in `update\channel.json`: it outlives the
//! channel inscribed in whichever package is applied (a promoted package still says `beta`), and a
//! rollback, which restores the configuration but never `update\`, keeps it too.
//!
//! This module only stores a well-formed channel name. Which names an installation may follow, and
//! what an absent or rejected file falls back to, is the core's decision.

use std::io;
use std::path::Path;

use loof_profile::install::update;
use serde::{Deserialize, Serialize};

/// Longest channel name accepted, far above any real one.
const MAX_NAME: usize = 64;

#[derive(Serialize, Deserialize)]
struct Chosen {
    channel: String,
    #[serde(default)]
    set_unix_ms: u64,
}

/// Whether `name` can name a channel: what Velopack puts in `releases.<name>.json`, kept to ASCII
/// letters, digits, `-`, `_` and `.`, without a leading dot.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// The chosen channel of an install root. `Ok(None)` when no choice was made; an error when the
/// file exists but cannot be read or does not name a channel, for the caller to log and ignore.
pub fn load_channel(root: &Path) -> io::Result<Option<String>> {
    let body = match std::fs::read_to_string(update::channel_file(root)) {
        Ok(body) => body,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let chosen: Chosen = serde_json::from_str(&body).map_err(io::Error::other)?;
    if !is_valid_name(&chosen.channel) {
        return Err(io::Error::other(format!(
            "{:?} is not a channel name",
            chosen.channel
        )));
    }
    Ok(Some(chosen.channel))
}

/// Remembers `channel`, replacing any earlier choice, atomically.
pub fn save_channel(root: &Path, channel: &str) -> io::Result<()> {
    if !is_valid_name(channel) {
        return Err(io::Error::other(format!(
            "{channel:?} is not a channel name"
        )));
    }
    let body = serde_json::to_vec_pretty(&Chosen {
        channel: channel.to_owned(),
        set_unix_ms: crate::unix_ms(),
    })
    .map_err(io::Error::other)?;
    crate::write_atomic(&update::channel_file(root), &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;

    #[test]
    fn the_chosen_channel_survives_a_round_trip_and_the_last_one_wins() {
        let root = Root::new("channel-round-trip");
        assert_eq!(load_channel(root.path()).unwrap(), None);
        save_channel(root.path(), "beta").unwrap();
        assert_eq!(load_channel(root.path()).unwrap().as_deref(), Some("beta"));
        save_channel(root.path(), "stable").unwrap();
        assert_eq!(
            load_channel(root.path()).unwrap().as_deref(),
            Some("stable")
        );
        let body = std::fs::read_to_string(update::channel_file(root.path())).unwrap();
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["channel"], "stable");
        assert!(json["set_unix_ms"].as_u64().unwrap() > 0);
        // No temporary file left next to it.
        let names: Vec<_> = std::fs::read_dir(update::dir(root.path()))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["channel.json"]);
    }

    #[test]
    fn a_damaged_file_is_an_error_and_does_not_stop_the_next_choice() {
        let root = Root::new("channel-damaged");
        let file = update::channel_file(root.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for body in [
            "{ not json",
            "",
            "{}",
            r#"{"channel":""}"#,
            r#"{"channel":3}"#,
            r#"{"channel":"../stable"}"#,
            r#"{"channel":".hidden"}"#,
        ] {
            std::fs::write(&file, body).unwrap();
            assert!(load_channel(root.path()).is_err(), "{body:?}");
        }
        // Written by an older core: no date.
        std::fs::write(&file, r#"{"channel":"alpha"}"#).unwrap();
        assert_eq!(load_channel(root.path()).unwrap().as_deref(), Some("alpha"));
        save_channel(root.path(), "beta").unwrap();
        assert_eq!(load_channel(root.path()).unwrap().as_deref(), Some("beta"));
    }

    #[test]
    fn only_a_well_formed_name_is_saved() {
        let root = Root::new("channel-names");
        for valid in ["alpha", "beta", "stable", "b1", "win", "a.b-c_d"] {
            assert!(is_valid_name(valid), "{valid}");
        }
        for invalid in ["", ".", "a/b", "a\\b", "a b", "é", "..", &"x".repeat(65)] {
            assert!(!is_valid_name(invalid), "{invalid}");
            assert!(save_channel(root.path(), invalid).is_err(), "{invalid}");
        }
        assert_eq!(load_channel(root.path()).unwrap(), None);
    }
}
