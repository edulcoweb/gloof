//! The `privacy` topic: whether an app uses the microphone or the camera right now, the
//! detail its Flyout reads, and the names of the `module.privacy.<name>` commands.
//!
//! Every struct reads with serde defaults, so a host and a core of different versions still
//! understand each other. A payload where neither device is in use is a Module with nothing to say:
//! its chip is hidden.

use serde::{Deserialize, Serialize};

use crate::windows_update::LocalTime;

/// Topic the core publishes [`PrivacyState`] on; also the config type of the Module.
pub const TOPIC: &str = "privacy";

/// The devices the Module watches, as the `devices` option names them.
pub const DEVICES: [&str; 2] = ["microphone", "camera"];

/// Which devices the `devices` option of a Module watches, as (microphone, camera): both when the
/// option is absent or is not a list, and only the known names of a list.
pub fn watched(options: &serde_json::Value) -> (bool, bool) {
    let Some(list) = options.get("devices").and_then(serde_json::Value::as_array) else {
        return (true, true);
    };
    let has = |name: &str| list.iter().any(|device| device.as_str() == Some(name));
    (has(DEVICES[0]), has(DEVICES[1]))
}

/// The commands of the Module, as `module.privacy.<name>` ([`crate::bar_modules::module_command`]).
pub mod command {
    /// `{ "device": "microphone" | "camera" }`: opens the privacy settings of that device.
    pub const OPEN: &str = "open";
}

/// The same commands as the methods a client sends: `module.privacy.<name>`. Literals, because a
/// Bar's link takes `&'static str`; the test below ties them to [`module_command`].
///
/// [`module_command`]: crate::bar_modules::module_command
pub mod method {
    pub const OPEN: &str = "module.privacy.open";
}

/// Payload of [`TOPIC`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyState {
    /// An app uses the microphone.
    pub microphone: bool,
    /// An app uses the camera.
    pub camera: bool,
    /// The app that started using the microphone last, for `label = "app"`; empty when none does.
    pub microphone_app: String,
    /// The same for the camera.
    pub camera_app: String,
    /// Counts every change of who uses what: the Flyout asks for its detail again when it moves.
    pub rev: u64,
}

/// One app using a device.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyApp {
    /// A name a person knows: the application's, else its file's.
    pub name: String,
    /// When it started, by the clock of the user's time zone; `None` when Windows did not say.
    pub since: Option<LocalTime>,
}

/// What the Flyout reads (`system.module_detail` with `{ "module": "privacy" }`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyDetail {
    pub state: PrivacyState,
    /// The apps using the microphone, the first to start first.
    pub microphone: Vec<PrivacyApp>,
    /// The apps using the camera, the first to start first.
    pub camera: Vec<PrivacyApp>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar_modules::{module_command, parse_module_command};
    use crate::module_detail::DetailModule;

    #[test]
    fn the_methods_are_the_commands_of_the_modules_namespace() {
        assert_eq!(module_command(TOPIC, command::OPEN), method::OPEN);
        assert_eq!(
            parse_module_command(method::OPEN),
            Some((DetailModule::Privacy, command::OPEN))
        );
    }

    #[test]
    fn the_devices_option_is_both_unless_a_list_says_otherwise() {
        use serde_json::json;
        assert_eq!(watched(&json!({})), (true, true));
        assert_eq!(watched(&serde_json::Value::Null), (true, true));
        assert_eq!(watched(&json!({ "devices": "camera" })), (true, true));
        assert_eq!(watched(&json!({ "devices": ["camera"] })), (false, true));
        assert_eq!(
            watched(&json!({ "devices": ["microphone", "x"] })),
            (true, false)
        );
        assert_eq!(watched(&json!({ "devices": [] })), (false, false));
    }

    #[test]
    fn an_empty_payload_is_a_module_with_nothing_to_say() {
        let state: PrivacyState = serde_json::from_str("{}").unwrap();
        assert_eq!(state, PrivacyState::default());
        assert!(!state.microphone && !state.camera);
    }

    #[test]
    fn a_newer_core_still_reads() {
        let detail: PrivacyDetail = serde_json::from_str(
            r#"{"state":{"camera":true,"camera_app":"Teams","later":1},"camera":[{"name":"Teams","since":{"year":2026,"month":10,"day":29,"hour":14,"minute":5},"pid":4}],"location":[],"extra":1}"#,
        )
        .unwrap();
        assert!(detail.state.camera && !detail.state.microphone);
        assert_eq!(detail.camera[0].since.unwrap().clock(), "14:05");
        assert!(detail.microphone.is_empty());
    }
}
