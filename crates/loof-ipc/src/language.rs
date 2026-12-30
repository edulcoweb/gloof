//! The `language` topic: the active keyboard layout, the detail its Flyout reads (the
//! installed layouts), and the names of the `module.language.<name>` commands.
//!
//! Every struct reads with serde defaults, so a host and a core of different versions still
//! understand each other. A payload without a `code` is a Module with nothing to say: its chip is
//! hidden.

use serde::{Deserialize, Serialize};

/// Topic the core publishes [`LanguageState`] on; also the config type of the Module.
pub const TOPIC: &str = "language";

/// The locks the `indicators` option of a Module lists, as (caps, num): none when the option is
/// absent or is not a list, and only the known names of a list.
pub fn indicators(options: &serde_json::Value) -> (bool, bool) {
    let Some(list) = options
        .get("indicators")
        .and_then(serde_json::Value::as_array)
    else {
        return (false, false);
    };
    let has = |name: &str| list.iter().any(|lock| lock.as_str() == Some(name));
    (has("caps"), has("num"))
}

/// The commands of the Module, as `module.language.<name>` ([`crate::bar_modules::module_command`]).
pub mod command {
    /// `{}`: the next layout, in the order of Win + Space, for the window the user is working in.
    pub const NEXT: &str = "next";
    /// `{ "id": "<layout id>" }`: that installed layout, for the same window.
    pub const SELECT: &str = "select";
    /// `{ "on": bool }`: whether the core also follows Caps Lock and Num Lock (a Bar that declares
    /// `indicators` asks), which costs a raw-input registration for as long as it is on.
    pub const WATCH_LOCKS: &str = "watch_locks";
    /// `{}`: opens Language & region in Windows Settings.
    pub const OPEN: &str = "open";
}

/// The same commands as the methods a client sends: `module.language.<name>`. Literals, because a
/// Bar's link takes `&'static str`; the test below ties them to [`module_command`].
///
/// [`module_command`]: crate::bar_modules::module_command
pub mod method {
    pub const NEXT: &str = "module.language.next";
    pub const SELECT: &str = "module.language.select";
    pub const WATCH_LOCKS: &str = "module.language.watch_locks";
    pub const OPEN: &str = "module.language.open";
}

/// Payload of [`TOPIC`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageState {
    /// The code of the active layout (`FR`, `FR-CH`); empty when Windows has none to tell.
    pub code: String,
    /// Its name (`French (France)`).
    pub name: String,
    /// How many layouts are installed: the chip does nothing to switch from one.
    pub layouts: u32,
    /// The longest code and the longest name among the installed layouts, which the chip's box is
    /// as wide as, so that it never moves when the layout changes.
    pub widest_code: String,
    pub widest_name: String,
    /// The core follows the locks (see [`command::WATCH_LOCKS`]); echoed so that a Bar can tell a
    /// core that forgot its request and ask again.
    pub locks: bool,
    /// Caps Lock and Num Lock are on; meaningful only while `locks`.
    pub caps: bool,
    pub num: bool,
    /// Counts every change of what the detail says.
    pub rev: u64,
}

/// One installed layout of the Flyout's list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// What `select` takes back: the layout's handle, in hexadecimal.
    pub id: String,
    pub code: String,
    /// The language (`French (France)`).
    pub name: String,
    /// The layout itself, when it says more than the language does (`US`, `Microsoft IME`).
    pub detail: String,
    pub active: bool,
}

/// What the Flyout reads (`system.module_detail` with `{ "module": "language" }`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageDetail {
    pub state: LanguageState,
    /// The installed layouts, in the order of Win + Space.
    pub layouts: Vec<Layout>,
    /// The locks as they are now, read when the detail is.
    pub caps: bool,
    pub num: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar_modules::{module_command, parse_module_command};
    use crate::module_detail::DetailModule;

    #[test]
    fn the_methods_are_the_commands_of_the_modules_namespace() {
        for (name, method) in [
            (command::NEXT, method::NEXT),
            (command::SELECT, method::SELECT),
            (command::WATCH_LOCKS, method::WATCH_LOCKS),
            (command::OPEN, method::OPEN),
        ] {
            assert_eq!(module_command(TOPIC, name), method);
            assert_eq!(
                parse_module_command(method),
                Some((DetailModule::Language, name))
            );
        }
    }

    #[test]
    fn the_indicators_are_the_known_locks_of_a_list_and_none_by_default() {
        use serde_json::json;
        assert_eq!(indicators(&json!({})), (false, false));
        assert_eq!(indicators(&serde_json::Value::Null), (false, false));
        assert_eq!(indicators(&json!({ "indicators": "caps" })), (false, false));
        assert_eq!(indicators(&json!({ "indicators": ["num"] })), (false, true));
        assert_eq!(
            indicators(&json!({ "indicators": ["caps", "x", "num"] })),
            (true, true)
        );
    }

    #[test]
    fn an_empty_payload_is_a_module_with_nothing_to_say() {
        let state: LanguageState = serde_json::from_str("{}").unwrap();
        assert_eq!(state, LanguageState::default());
        assert!(state.code.is_empty());
    }

    #[test]
    fn a_newer_core_still_reads() {
        let detail: LanguageDetail = serde_json::from_str(
            r#"{"state":{"code":"FR","layouts":2,"later":1},"layouts":[{"id":"40c040c","code":"FR","name":"French (France)","detail":"","active":true,"flag":"x"}],"caps":true,"extra":1}"#,
        )
        .unwrap();
        assert_eq!(detail.state.code, "FR");
        assert!(detail.layouts[0].active && detail.caps && !detail.num);
    }
}
