//! The `mic` topic: the level and mute state of the default capture endpoint, the detail
//! its Flyout reads, and the names of the `module.mic.<name>` commands.
//!
//! Every struct reads with serde defaults, so a host and a core of different versions still
//! understand each other. A payload without `present` is a Module with nothing to say: its chip is
//! hidden.

use serde::{Deserialize, Serialize};

/// Topic the core publishes [`MicState`] on; also the config type of the Module.
pub const TOPIC: &str = "mic";

/// Level change of one wheel notch over the chip, in percent.
pub const WHEEL_STEP: i64 = 2;

/// The commands of the Module, as `module.mic.<name>` ([`crate::bar_modules::module_command`]).
pub mod command {
    /// `{}`: mutes the default input, or unmutes it.
    pub const TOGGLE_MUTE: &str = "toggle_mute";
    /// `{ "muted": bool }`.
    pub const SET_MUTE: &str = "set_mute";
    /// `{ "pct": 0..=100 }`: the level of the default input.
    pub const SET_LEVEL: &str = "set_level";
    /// `{ "delta": -100..=100 }`: the level moves by `delta` percent, from the level the core reads.
    pub const ADJUST_LEVEL: &str = "adjust_level";
    /// `{ "id": "<endpoint id>" }`: makes an active input the default one.
    pub const SET_INPUT: &str = "set_input";
}

/// The same commands as the methods a client sends: `module.mic.<name>`. Literals, because a
/// Bar's link takes `&'static str`; the test below ties them to [`module_command`].
///
/// [`module_command`]: crate::bar_modules::module_command
pub mod method {
    pub const TOGGLE_MUTE: &str = "module.mic.toggle_mute";
    pub const SET_MUTE: &str = "module.mic.set_mute";
    pub const SET_LEVEL: &str = "module.mic.set_level";
    pub const ADJUST_LEVEL: &str = "module.mic.adjust_level";
    pub const SET_INPUT: &str = "module.mic.set_input";
}

/// Payload of [`TOPIC`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicState {
    /// There is a default input device. Without one the chip is hidden.
    pub present: bool,
    /// Level of the default input, 0 to 100.
    pub pct: i64,
    pub muted: bool,
}

/// One active input of the Flyout's list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicInput {
    /// The endpoint id, which `set_input` takes back.
    pub id: String,
    pub name: String,
    /// The default input.
    pub default: bool,
}

/// What the Flyout reads (`system.module_detail` with `{ "module": "mic" }`), at its own cadence
/// while it is open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicDetail {
    /// The state of the topic, read again so that the meter and the level agree.
    pub state: MicState,
    /// The active inputs, in the order Windows lists them.
    pub inputs: Vec<MicInput>,
    /// Windows lets gloof change the default input; otherwise the list is read-only.
    pub switchable: bool,
    /// Peak level of the default input over the last instant, 0 to 1 (Core Audio's own meter,
    /// not a capture stream: nothing is recorded).
    pub peak: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar_modules::{module_command, parse_module_command};
    use crate::module_detail::DetailModule;

    #[test]
    fn the_methods_are_the_commands_of_the_modules_namespace() {
        for (name, method) in [
            (command::TOGGLE_MUTE, method::TOGGLE_MUTE),
            (command::SET_MUTE, method::SET_MUTE),
            (command::SET_LEVEL, method::SET_LEVEL),
            (command::ADJUST_LEVEL, method::ADJUST_LEVEL),
            (command::SET_INPUT, method::SET_INPUT),
        ] {
            assert_eq!(module_command(TOPIC, name), method);
            assert_eq!(
                parse_module_command(method),
                Some((DetailModule::Mic, name))
            );
        }
    }

    #[test]
    fn an_empty_payload_is_a_module_with_nothing_to_say() {
        let state: MicState = serde_json::from_str("{}").unwrap();
        assert_eq!(state, MicState::default());
        assert!(!state.present);
    }

    #[test]
    fn a_newer_core_still_reads() {
        let detail: MicDetail = serde_json::from_str(
            r#"{"state":{"present":true,"pct":62,"muted":false,"later":1},"inputs":[{"id":"a","name":"Array","default":true,"x":0}],"peak":0.5,"extra":1}"#,
        )
        .unwrap();
        assert_eq!(detail.state.pct, 62);
        assert_eq!(detail.inputs.len(), 1);
        assert!(!detail.switchable);
        assert!((detail.peak - 0.5).abs() < f32::EPSILON);
    }
}
