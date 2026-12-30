//! The `media` topic: the media session Windows shows for the playing app (Global System
//! Media Transport Controls), the detail its Flyout reads, and the names of the
//! `module.media.<name>` commands.
//!
//! The topic stays small: no image and no timeline travel in it. The cover is a file of the icon
//! cache, named by URL (`https://loof.icons/<file>`, like every icon of the shell) and replaced when
//! the track changes; the position comes with the detail, which the host interpolates. Every struct
//! reads with serde defaults, so a host and a core of different versions still understand each other.

use serde::{Deserialize, Serialize};

/// Topic the core publishes [`MediaState`] on; also the config type of the Module.
pub const TOPIC: &str = "media";

/// The commands of the Module, as `module.media.<name>` ([`crate::bar_modules::module_command`]).
pub mod command {
    /// `{}`: plays the followed session if it is paused, pauses it if it plays.
    pub const PLAY_PAUSE: &str = "play_pause";
    /// `{}`: the next track of the followed session.
    pub const NEXT: &str = "next";
    /// `{}`: the previous track of the followed session.
    pub const PREVIOUS: &str = "previous";
    /// `{ "id": "<session id>" | null }`: follows that session until it closes; `null` is
    /// Automatic, which follows the session Windows' media keys control.
    pub const SELECT_SESSION: &str = "select_session";
    /// `{}`: opens the application of the followed session.
    pub const OPEN_APP: &str = "open_app";
}

/// The same commands as the methods a client sends: `module.media.<name>`. Literals, because a
/// Bar's link takes `&'static str`; the test below ties them to [`module_command`].
///
/// [`module_command`]: crate::bar_modules::module_command
pub mod method {
    pub const PLAY_PAUSE: &str = "module.media.play_pause";
    pub const NEXT: &str = "module.media.next";
    pub const PREVIOUS: &str = "module.media.previous";
    pub const SELECT_SESSION: &str = "module.media.select_session";
    pub const OPEN_APP: &str = "module.media.open_app";
}

/// What a session is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Playback {
    Playing,
    Paused,
    /// Stopped, closed, changing, or a state unknown to this version.
    #[default]
    #[serde(other)]
    Stopped,
}

/// Payload of [`TOPIC`]: the session the Module follows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaState {
    /// There is a session. Without one the chip is hidden.
    pub present: bool,
    /// Counts every change of the followed session, the timeline's included: the Flyout asks for its
    /// detail again when it moves, and never polls.
    pub rev: u64,
    /// Id of the followed session (the application's user model id), which `select_session` takes.
    pub session: String,
    /// The application's name, as the Flyout's header says it.
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playback: Playback,
    /// Cover of the track: an icon-cache URL, `None` without artwork.
    pub cover: Option<String>,
    /// Icon of the application: an icon-cache URL, `None` when Windows gave none.
    pub app_icon: Option<String>,
    /// What the app lets the controls do.
    pub can_play_pause: bool,
    pub can_previous: bool,
    pub can_next: bool,
    /// How many sessions Windows has: the Flyout lists them from two.
    pub sessions: u32,
}

/// One session of the Flyout's list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSession {
    pub id: String,
    pub name: String,
    pub playback: Playback,
    pub icon: Option<String>,
}

/// What the Flyout reads (`system.module_detail` with `{ "module": "media" }`), when it opens and
/// whenever `rev` moves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaDetail {
    pub state: MediaState,
    pub album: String,
    /// The sessions Windows has, in its order.
    pub sessions: Vec<MediaSession>,
    /// The Module follows the session of `state.session` until it closes, instead of Windows' own
    /// choice.
    pub pinned: bool,
    /// Position and length of the track, `None` for a live stream or an app without a timeline: the
    /// Flyout then draws no progress.
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    /// Playback rate (1 is normal).
    pub rate: f64,
    /// When `position_ms` was true, in milliseconds since the Unix epoch. Both ends of the pipe are
    /// the same machine's clock, so the host interpolates from it.
    pub at_ms: u64,
    /// The Flyout can ask the application to open.
    pub can_open: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar_modules::{module_command, parse_module_command};
    use crate::module_detail::DetailModule;

    #[test]
    fn the_methods_are_the_commands_of_the_modules_namespace() {
        for (name, method) in [
            (command::PLAY_PAUSE, method::PLAY_PAUSE),
            (command::NEXT, method::NEXT),
            (command::PREVIOUS, method::PREVIOUS),
            (command::SELECT_SESSION, method::SELECT_SESSION),
            (command::OPEN_APP, method::OPEN_APP),
        ] {
            assert_eq!(module_command(TOPIC, name), method);
            assert_eq!(
                parse_module_command(method),
                Some((DetailModule::Media, name))
            );
        }
    }

    #[test]
    fn an_empty_payload_is_no_session() {
        let state: MediaState = serde_json::from_str("{}").unwrap();
        assert_eq!(state, MediaState::default());
        assert!(!state.present);
        assert_eq!(state.playback, Playback::Stopped);
    }

    #[test]
    fn a_playback_unknown_to_this_version_is_stopped() {
        let state: MediaState =
            serde_json::from_str(r#"{"present":true,"playback":"buffering","later":1}"#).unwrap();
        assert_eq!(state.playback, Playback::Stopped);
        let playing: MediaState = serde_json::from_str(r#"{"playback":"playing"}"#).unwrap();
        assert_eq!(playing.playback, Playback::Playing);
    }

    #[test]
    fn the_topic_carries_no_timeline_and_no_image() {
        let json = serde_json::to_value(MediaState::default()).unwrap();
        let keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for forbidden in ["position_ms", "duration_ms", "thumbnail", "image"] {
            assert!(!keys.contains(&forbidden), "{forbidden}");
        }
    }
}
