//! The preferences of the Settings application itself: `settings-ui.json` in the profile's durable
//! root ([`loof_profile::Profile::settings_ui_file`]), a JSON object with one key per preference
//! (navigation mode, tutorial seen). Outside the shell configuration: no `gloof.toml`, no draft, no
//! Save.
//!
//! Developer mode (`developer_mode`, Advanced › Developer) is a boolean of this file: absent
//! or unreadable, it is `false`, a file from before it stays valid as is.
//!
//! A test session (a test, capture or development-page `LOOF_SETTINGS_GPUI_*` variable) keeps
//! the historical defaults: breadcrumb, no tutorial.

use std::path::PathBuf;

use serde_json::Value;

/// The developer mode key: gloof's development tools in Advanced.
const DEVELOPER_MODE: &str = "developer_mode";
const PREFIX: &str = "LOOF_SETTINGS_GPUI_";
/// The variables that impose a preference without making the session a test.
const PREFERENCE_VARIABLES: [&str; 3] = [
    "LOOF_SETTINGS_GPUI_NAV",
    "LOOF_SETTINGS_GPUI_TOUR",
    "LOOF_SETTINGS_GPUI_KEYS",
];

/// The value saved under `key`, if there is one.
pub fn read(key: &str) -> Option<Value> {
    let text = std::fs::read_to_string(path()?).ok()?;
    value_of(&text, key)
}

/// Saves `value` under `key`, without touching the file's other preferences.
pub fn write(key: &str, value: Value) -> std::io::Result<()> {
    let path = path()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no profile folder"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let previous = std::fs::read_to_string(&path).ok();
    // A file it cannot read is replaced, but kept once beside first: the first copy stays.
    if path.exists() && previous.as_deref().and_then(object_of).is_none() {
        let aside = path.with_extension("json.unreadable.bak");
        if !aside.exists() {
            std::fs::copy(&path, &aside)?;
        }
    }
    // Atomic write: a neighboring file, then a rename over it.
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, merged(previous.as_deref(), key, value))?;
    std::fs::rename(&temporary, &path)
}

/// Developer mode: `false` until it has been enabled (file or key absent).
pub fn developer_mode() -> bool {
    path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .is_some_and(|text| developer_mode_in(&text))
}

/// Saves developer mode, without touching the file's other preferences.
pub fn set_developer_mode(on: bool) -> std::io::Result<()> {
    write(DEVELOPER_MODE, Value::Bool(on))
}

fn developer_mode_in(text: &str) -> bool {
    value_of(text, DEVELOPER_MODE) == Some(Value::Bool(true))
}

/// True during an automatic test, a capture or a development page.
pub fn test_session() -> bool {
    test_session_in(std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()))
}

fn test_session_in(names: impl IntoIterator<Item = String>) -> bool {
    names
        .into_iter()
        .any(|name| name.starts_with(PREFIX) && !PREFERENCE_VARIABLES.contains(&name.as_str()))
}

fn path() -> Option<PathBuf> {
    loof_profile::Profile::current().ok()?.settings_ui_file()
}

fn value_of(text: &str, key: &str) -> Option<Value> {
    object_of(text)?.get(key).cloned()
}

/// The preferences of `text`, a JSON object; a BOM, as an editor may add, is not part of it.
fn object_of(text: &str) -> Option<serde_json::Map<String, Value>> {
    match serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// The file after the write: the other keys stay, an unreadable file starts from zero.
fn merged(previous: Option<&str>, key: &str, value: Value) -> String {
    let mut object = previous.and_then(object_of).unwrap_or_default();
    object.insert(key.to_owned(), value);
    Value::Object(object).to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn writing_a_preference_keeps_the_others() {
        let first = merged(None, "navigation", json!("sidebar"));
        let second = merged(Some(&first), "tour_seen", json!(true));
        assert_eq!(value_of(&second, "navigation"), Some(json!("sidebar")));
        assert_eq!(value_of(&second, "tour_seen"), Some(json!(true)));
        let replaced = merged(Some(&second), "navigation", json!("topbar"));
        assert_eq!(value_of(&replaced, "navigation"), Some(json!("topbar")));
        assert_eq!(value_of(&replaced, "tour_seen"), Some(json!(true)));
        // A damaged file does not block the write.
        let repaired = merged(Some("not json"), "tour_seen", json!(true));
        assert_eq!(value_of(&repaired, "tour_seen"), Some(json!(true)));
    }

    /// A damaged file reads as no preference, without a panic; a BOM is read.
    #[test]
    fn a_damaged_preferences_file_reads_as_no_preference() {
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        let long = format!(r#"{{"navigation":"{}"}}"#, "x".repeat(1 << 20));
        for text in [
            "",
            "   ",
            "{",
            r#"{"navigation":"sid"#,
            "[1,2]",
            "null",
            "42",
            r#"{"navigation":1e999}"#,
            r#"{"navigation":"sidebar","navigation":"topbar"}"#,
            "\u{0}\u{0}",
            deep.as_str(),
        ] {
            assert!(!developer_mode_in(text), "{text:.40}");
            let _ = value_of(text, "navigation");
            let written = merged(Some(text), "tour_seen", json!(true));
            assert_eq!(value_of(&written, "tour_seen"), Some(json!(true)));
        }
        assert!(value_of(&long, "navigation").is_some());
        let bom = "\u{feff}{\"developer_mode\":true,\"navigation\":\"topbar\"}";
        assert!(developer_mode_in(bom));
        let kept = merged(Some(bom), "tour_seen", json!(true));
        assert_eq!(value_of(&kept, "navigation"), Some(json!("topbar")));
    }

    #[test]
    fn the_developer_mode_is_off_unless_the_file_turns_it_on() {
        // A file from before the mode, empty, damaged or of another type: disabled.
        assert!(!developer_mode_in(r#"{"navigation":"sidebar"}"#));
        assert!(!developer_mode_in("{}"));
        assert!(!developer_mode_in("not json"));
        assert!(!developer_mode_in(r#"{"developer_mode":"yes"}"#));
        // Written then reread, without losing the other preferences.
        let before = merged(None, "navigation", json!("topbar"));
        let on = merged(Some(&before), DEVELOPER_MODE, Value::Bool(true));
        assert!(developer_mode_in(&on));
        assert_eq!(value_of(&on, "navigation"), Some(json!("topbar")));
        let off = merged(Some(&on), DEVELOPER_MODE, Value::Bool(false));
        assert!(!developer_mode_in(&off));
    }

    #[test]
    fn a_test_variable_makes_a_test_session_but_a_preference_does_not() {
        let names = |list: &[&str]| {
            list.iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert!(!test_session_in(names(&["PATH", "LOOF_PROFILE"])));
        assert!(!test_session_in(names(&[
            "LOOF_SETTINGS_GPUI_NAV",
            "LOOF_SETTINGS_GPUI_TOUR",
            "LOOF_SETTINGS_GPUI_KEYS"
        ])));
        assert!(test_session_in(names(&["LOOF_SETTINGS_GPUI_OFFLINE"])));
        assert!(test_session_in(names(&["LOOF_SETTINGS_GPUI_PAGE"])));
    }
}
