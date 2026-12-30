//! IPC vocabulary of the keyboard Launcher.
//!
//! The core owns the catalog, the ranking, the history and the launching; the GPUI host only
//! draws and relays. Everything the host sees is an **opaque id of the last result**:
//! no path, no argument, no executable. An id from an older result is refused.
//!
//! - Core to host: an event on [`LAUNCHER_TOPIC`], sent to the Popup connection only, carrying a
//!   [`LauncherEvent`]. It is sent when the global shortcut fires, and when a Bar or Dock module
//!   asks with [`method::TOGGLE`].
//! - Host to core (Popup role): [`method::HOME`], [`method::QUERY`], [`method::ICONS`],
//!   [`method::ACTIVATE`], [`method::FAVORITE`].
//! - Settings role: [`method::SETTINGS_STATUS`], [`method::SETTINGS_CHECK_SHORTCUT`],
//!   [`method::SETTINGS_HISTORY_CLEAR`].

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// RPC methods of the Launcher.
pub mod method {
    /// What the Launcher shows before the first keystroke: `{}` gives [`Home`](super::Home).
    pub const HOME: &str = "launcher.home";
    /// Ranked results for the typed text: [`QueryParams`](super::QueryParams) gives
    /// [`QueryResult`](super::QueryResult). The latest request wins; an older one may be dropped.
    pub const QUERY: &str = "launcher.query";
    /// Icons of listed items: [`IconsParams`](super::IconsParams) gives
    /// [`IconsResult`](super::IconsResult).
    pub const ICONS: &str = "launcher.icons";
    /// Launches an item of the last result: [`ActivateParams`](super::ActivateParams) gives
    /// [`ActivateResult`](super::ActivateResult). An unknown or stale id is refused (`-32602`).
    pub const ACTIVATE: &str = "launcher.activate";
    /// Pins or unpins an item of the last result: [`FavoriteParams`](super::FavoriteParams)
    /// gives `{}`.
    pub const FAVORITE: &str = "launcher.favorite";
    /// Opens the Launcher if closed and closes it if open (the Bar and Dock `start` module with
    /// `click = "launcher"`). Same effect as the shortcut: the core publishes the event.
    pub const TOGGLE: &str = "launcher.toggle";
    /// State of the Launcher for Settings: `{}` gives [`Status`](super::Status).
    pub const SETTINGS_STATUS: &str = "settings.launcher.status";
    /// Whether a shortcut text can be registered: [`CheckShortcutParams`](super::CheckShortcutParams)
    /// gives [`CheckShortcutResult`](super::CheckShortcutResult).
    pub const SETTINGS_CHECK_SHORTCUT: &str = "settings.launcher.check_shortcut";
    /// Forgets the launch history and the favorites: `{}` gives `{}`.
    pub const SETTINGS_HISTORY_CLEAR: &str = "settings.launcher.history.clear";
}

/// Topic of the event the core sends to the Popup connection to open or close the Launcher.
pub const LAUNCHER_TOPIC: &str = "launcher";

/// Most results one `launcher.query` returns.
pub const MAX_RESULTS: usize = 50;
/// Most items one `launcher.home` row holds.
pub const HOME_ROW: usize = 5;
/// Most icons one `launcher.icons` asks for.
pub const MAX_ICON_REQUEST: usize = 32;
/// Longest typed text the core reads, in characters.
pub const MAX_QUERY_CHARS: usize = 256;

/// How the Launcher is presented (`launcher.presentation`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Presentation {
    /// A card on the desktop, no veil (the Flyout surface).
    #[default]
    Flyout,
    /// The Overlay surface.
    Fullscreen,
}

/// What the shortcut does when an application is fullscreen (`launcher.fullscreen`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FullscreenPolicy {
    /// Ignore the shortcut, like every surface.
    #[default]
    Ignore,
    /// Open anyway.
    Open,
}

/// What the event asks of the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LauncherAction {
    /// Open if closed, close if open.
    Toggle,
    /// Close if open.
    Close,
}

/// Payload of the event on [`LAUNCHER_TOPIC`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherEvent {
    pub action: LauncherAction,
    pub presentation: Presentation,
    /// Width of the Flyout card, in logical pixels.
    pub width: u32,
    pub fullscreen_policy: FullscreenPolicy,
}

/// What an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Application,
    Command,
}

/// One row or tile. `id` is opaque and valid until the next `launcher.home` or `launcher.query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub kind: ItemKind,
    /// Name of a built-in icon, for a command. An application's icon comes from
    /// [`method::ICONS`]; when it is missing the tile stays blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Whether launching it needs the user's confirmation first.
    #[serde(default)]
    pub confirm: bool,
    /// Whether the item is a favorite.
    #[serde(default)]
    pub favorite: bool,
}

/// Answer of [`method::HOME`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Home {
    /// The most recently launched, newest first, at most [`HOME_ROW`].
    pub recent: Vec<Item>,
    /// The favorites, at most [`HOME_ROW`].
    pub favorites: Vec<Item>,
}

/// Parameters of [`method::QUERY`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryParams {
    pub query: String,
    /// Echoed in the answer, so the host can tell the answers apart and drop the stale ones.
    pub seq: u64,
}

/// Answer of [`method::QUERY`]: at most [`MAX_RESULTS`], best first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryResult {
    pub seq: u64,
    pub results: Vec<Item>,
    /// A newer query arrived before this one ran: `results` is empty on purpose and the host
    /// waits for the answer of the newer `seq`. Absent otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub superseded: bool,
}

/// Parameters of [`method::ICONS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconsParams {
    pub ids: Vec<String>,
}

/// Answer of [`method::ICONS`]: an id missing from `icons` has no icon (yet).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconsResult {
    pub icons: std::collections::BTreeMap<String, String>,
}

/// Parameters of [`method::ACTIVATE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivateParams {
    pub id: String,
    /// Set once the user confirmed a command whose item says `confirm`.
    #[serde(default)]
    pub confirmed: bool,
}

/// Answer of [`method::ACTIVATE`]. With `needs_confirmation` nothing ran: ask, then call again
/// with `confirmed`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivateResult {
    pub needs_confirmation: bool,
}

/// Parameters of [`method::FAVORITE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FavoriteParams {
    pub id: String,
    pub pinned: bool,
}

/// Answer of [`method::SETTINGS_STATUS`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// `launcher.enabled`.
    pub enabled: bool,
    /// `launcher.shortcut`, as configured (may be empty).
    pub shortcut: String,
    /// Whether the system accepted the shortcut: the Launcher answers it.
    pub registered: bool,
    /// Why not, when `enabled` with a shortcut and `registered` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Parameters of [`method::SETTINGS_CHECK_SHORTCUT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckShortcutParams {
    pub shortcut: String,
}

/// Answer of [`method::SETTINGS_CHECK_SHORTCUT`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckShortcutResult {
    pub ok: bool,
    /// Why not: the text is not a valid shortcut, or another program holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Shortcut
// ---------------------------------------------------------------------------------------------

/// `RegisterHotKey` modifier bits (`MOD_*`).
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

/// The key of a [`Shortcut`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// `A` to `Z`, stored uppercase.
    Letter(char),
    /// `0` to `9`.
    Digit(char),
    /// `F1` to `F24`, except `F12`, which Windows keeps for debuggers.
    Function(u8),
    Space,
    Tab,
    Enter,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
}

impl Key {
    /// The Windows virtual-key code.
    pub fn virtual_key(self) -> u32 {
        match self {
            Key::Letter(c) | Key::Digit(c) => c as u32,
            Key::Function(n) => 0x70 + u32::from(n) - 1,
            Key::Space => 0x20,
            Key::Tab => 0x09,
            Key::Enter => 0x0D,
            Key::Left => 0x25,
            Key::Up => 0x26,
            Key::Right => 0x27,
            Key::Down => 0x28,
            Key::PageUp => 0x21,
            Key::PageDown => 0x22,
            Key::End => 0x23,
            Key::Home => 0x24,
            Key::Insert => 0x2D,
            Key::Delete => 0x2E,
        }
    }

    fn parse(token: &str) -> Option<Self> {
        let mut chars = token.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_alphabetic() {
                return Some(Key::Letter(c.to_ascii_uppercase()));
            }
            if c.is_ascii_digit() {
                return Some(Key::Digit(c));
            }
        }
        let lower = token.to_ascii_lowercase();
        if let Some(number) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
            return (1..=24)
                .contains(&number)
                .then_some(Key::Function(number))
                .filter(|_| number != 12);
        }
        Some(match lower.as_str() {
            "space" => Key::Space,
            "tab" => Key::Tab,
            "enter" | "return" => Key::Enter,
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" | "pgup" => Key::PageUp,
            "pagedown" | "pgdn" => Key::PageDown,
            "insert" | "ins" => Key::Insert,
            "delete" | "del" => Key::Delete,
            _ => return None,
        })
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Letter(c) | Key::Digit(c) => write!(f, "{c}"),
            Key::Function(n) => write!(f, "F{n}"),
            Key::Space => f.write_str("Space"),
            Key::Tab => f.write_str("Tab"),
            Key::Enter => f.write_str("Enter"),
            Key::Up => f.write_str("Up"),
            Key::Down => f.write_str("Down"),
            Key::Left => f.write_str("Left"),
            Key::Right => f.write_str("Right"),
            Key::Home => f.write_str("Home"),
            Key::End => f.write_str("End"),
            Key::PageUp => f.write_str("PageUp"),
            Key::PageDown => f.write_str("PageDown"),
            Key::Insert => f.write_str("Insert"),
            Key::Delete => f.write_str("Delete"),
        }
    }
}

/// Why a shortcut text was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutError {
    Empty,
    NoKey,
    TwoKeys,
    UnknownKey(String),
    DuplicateModifier(&'static str),
    NoModifier,
    WindowsKeyOnly,
}

impl fmt::Display for ShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShortcutError::Empty => f.write_str("the shortcut is empty"),
            ShortcutError::NoKey => f.write_str("the shortcut needs a key besides its modifiers"),
            ShortcutError::TwoKeys => f.write_str("the shortcut can hold only one key"),
            ShortcutError::UnknownKey(token) => {
                let shown: String = token.chars().take(20).collect();
                write!(f, "unsupported key \"{shown}\"")
            }
            ShortcutError::DuplicateModifier(name) => {
                write!(f, "the modifier {name} appears twice")
            }
            ShortcutError::NoModifier => f.write_str("the shortcut needs Ctrl, Alt or Shift"),
            ShortcutError::WindowsKeyOnly => f.write_str(
                "Windows reserves the combinations that only add the Windows key: add Ctrl, \
                 Alt or Shift",
            ),
        }
    }
}

impl std::error::Error for ShortcutError {}

/// A global keyboard shortcut: modifiers plus one key. The canonical text lists the modifiers
/// in the fixed order Ctrl, Alt, Shift, Win, then the key (`Ctrl+Alt+Space`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: Key,
}

impl Shortcut {
    /// Reads a shortcut text: tokens separated by `+`, in any order and any case, with
    /// `Control`, `Windows`, `Super` and a few key aliases accepted. At least one modifier and
    /// exactly one key; the Windows key alone is not enough.
    pub fn parse(text: &str) -> Result<Self, ShortcutError> {
        if text.trim().is_empty() {
            return Err(ShortcutError::Empty);
        }
        let (mut ctrl, mut alt, mut shift, mut win) = (false, false, false, false);
        let mut key = None;
        for token in text.split('+').map(str::trim) {
            let lower = token.to_ascii_lowercase();
            let (flag, name) = match lower.as_str() {
                "ctrl" | "control" => (&mut ctrl, "Ctrl"),
                "alt" => (&mut alt, "Alt"),
                "shift" => (&mut shift, "Shift"),
                "win" | "windows" | "super" | "meta" => (&mut win, "Win"),
                _ => {
                    let parsed = Key::parse(token)
                        .ok_or_else(|| ShortcutError::UnknownKey(token.to_owned()))?;
                    if key.replace(parsed).is_some() {
                        return Err(ShortcutError::TwoKeys);
                    }
                    continue;
                }
            };
            if std::mem::replace(flag, true) {
                return Err(ShortcutError::DuplicateModifier(name));
            }
        }
        let key = key.ok_or(ShortcutError::NoKey)?;
        if !(ctrl || alt || shift || win) {
            return Err(ShortcutError::NoModifier);
        }
        if win && !(ctrl || alt || shift) {
            return Err(ShortcutError::WindowsKeyOnly);
        }
        Ok(Self {
            ctrl,
            alt,
            shift,
            win,
            key,
        })
    }

    /// The `MOD_*` bits for `RegisterHotKey`.
    pub fn modifiers(&self) -> u32 {
        [
            (self.alt, MOD_ALT),
            (self.ctrl, MOD_CONTROL),
            (self.shift, MOD_SHIFT),
            (self.win, MOD_WIN),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(0, |bits, (_, bit)| bits | bit)
    }

    /// The Windows virtual-key code of the key.
    pub fn virtual_key(&self) -> u32 {
        self.key.virtual_key()
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        write!(f, "{}", self.key)
    }
}

impl FromStr for Shortcut {
    type Err = ShortcutError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical(text: &str) -> String {
        Shortcut::parse(text).unwrap().to_string()
    }

    #[test]
    fn the_canonical_text_orders_modifiers_and_normalizes_the_key() {
        assert_eq!(canonical("ctrl+alt+space"), "Ctrl+Alt+Space");
        assert_eq!(canonical("Space + Alt + Control"), "Ctrl+Alt+Space");
        assert_eq!(canonical("shift+ctrl+k"), "Ctrl+Shift+K");
        assert_eq!(canonical("Win+Shift+Alt+Ctrl+f9"), "Ctrl+Alt+Shift+Win+F9");
        assert_eq!(canonical("alt+1"), "Alt+1");
        assert_eq!(canonical("ctrl+pgdn"), "Ctrl+PageDown");
        assert_eq!(canonical("Ctrl+Windows+Left"), "Ctrl+Win+Left");
    }

    #[test]
    fn parsing_the_canonical_text_gives_the_same_shortcut() {
        for text in [
            "Ctrl+Alt+Space",
            "Alt+F24",
            "Ctrl+Shift+Win+Delete",
            "Alt+Tab",
            "Ctrl+0",
            "Ctrl+Alt+Enter",
            "Alt+Home",
        ] {
            let shortcut = Shortcut::parse(text).unwrap();
            assert_eq!(shortcut.to_string(), text);
            assert_eq!(Shortcut::parse(&shortcut.to_string()), Ok(shortcut));
            assert_eq!(text.parse::<Shortcut>(), Ok(shortcut));
        }
    }

    #[test]
    fn function_keys_run_from_f1_to_f24_without_f12() {
        assert!(Shortcut::parse("Ctrl+F1").is_ok());
        assert!(Shortcut::parse("Ctrl+F24").is_ok());
        assert!(matches!(
            Shortcut::parse("Ctrl+F12"),
            Err(ShortcutError::UnknownKey(_))
        ));
        assert!(Shortcut::parse("Ctrl+F25").is_err());
        assert!(Shortcut::parse("Ctrl+F0").is_err());
    }

    #[test]
    fn a_shortcut_needs_a_modifier_and_a_key() {
        assert_eq!(Shortcut::parse(""), Err(ShortcutError::Empty));
        assert_eq!(Shortcut::parse("  "), Err(ShortcutError::Empty));
        assert_eq!(Shortcut::parse("Space"), Err(ShortcutError::NoModifier));
        assert_eq!(Shortcut::parse("F5"), Err(ShortcutError::NoModifier));
        assert_eq!(Shortcut::parse("Ctrl+Alt"), Err(ShortcutError::NoKey));
        assert_eq!(
            Shortcut::parse("Ctrl+"),
            Err(ShortcutError::UnknownKey(String::new()))
        );
        assert_eq!(Shortcut::parse("Ctrl+A+B"), Err(ShortcutError::TwoKeys));
    }

    #[test]
    fn the_windows_key_alone_is_refused() {
        assert_eq!(Shortcut::parse("Win"), Err(ShortcutError::NoKey));
        assert_eq!(
            Shortcut::parse("Win+Space"),
            Err(ShortcutError::WindowsKeyOnly)
        );
        assert_eq!(Shortcut::parse("Win+Q"), Err(ShortcutError::WindowsKeyOnly));
        assert!(Shortcut::parse("Win+Alt+Space").is_ok());
    }

    #[test]
    fn unknown_keys_and_duplicate_modifiers_are_refused() {
        assert!(matches!(
            Shortcut::parse("Ctrl+Escape"),
            Err(ShortcutError::UnknownKey(_))
        ));
        assert!(matches!(
            Shortcut::parse("Ctrl+;"),
            Err(ShortcutError::UnknownKey(_))
        ));
        assert_eq!(
            Shortcut::parse("Ctrl+Control+A"),
            Err(ShortcutError::DuplicateModifier("Ctrl"))
        );
    }

    #[test]
    fn the_error_text_is_bounded() {
        let long = format!("Ctrl+{}", "x".repeat(500));
        let message = Shortcut::parse(&long).unwrap_err().to_string();
        assert!(message.len() < 80, "{message}");
    }

    #[test]
    fn the_win32_numbers_match_register_hotkey() {
        let shortcut = Shortcut::parse("Ctrl+Alt+Shift+Win+Space").unwrap();
        assert_eq!(shortcut.modifiers(), 0x0F);
        assert_eq!(shortcut.virtual_key(), 0x20);
        let shortcut = Shortcut::parse("Ctrl+K").unwrap();
        assert_eq!(shortcut.modifiers(), MOD_CONTROL);
        assert_eq!(shortcut.virtual_key(), u32::from(b'K'));
        assert_eq!(Shortcut::parse("Alt+F1").unwrap().virtual_key(), 0x70);
        assert_eq!(Shortcut::parse("Alt+F24").unwrap().virtual_key(), 0x87);
        assert_eq!(
            Shortcut::parse("Alt+7").unwrap().virtual_key(),
            u32::from(b'7')
        );
        assert_eq!(Shortcut::parse("Alt+Left").unwrap().virtual_key(), 0x25);
    }

    #[test]
    fn the_event_and_the_items_keep_their_wire_shape() {
        let event = LauncherEvent {
            action: LauncherAction::Toggle,
            presentation: Presentation::Fullscreen,
            width: 560,
            fullscreen_policy: FullscreenPolicy::Ignore,
        };
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            serde_json::json!({
                "action": "toggle",
                "presentation": "fullscreen",
                "width": 560,
                "fullscreen_policy": "ignore",
            })
        );
        let item = Item {
            id: "a1".into(),
            label: "Lock".into(),
            kind: ItemKind::Command,
            icon: Some("lock".into()),
            confirm: false,
            favorite: false,
        };
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(json["kind"], "command");
        assert_eq!(serde_json::from_value::<Item>(json).unwrap(), item);
        // The optional fields may be absent.
        let bare: Item =
            serde_json::from_str(r#"{"id":"x","label":"X","kind":"application"}"#).unwrap();
        assert!(bare.icon.is_none() && !bare.confirm && !bare.favorite);
        let activate: ActivateParams = serde_json::from_str(r#"{"id":"x"}"#).unwrap();
        assert!(!activate.confirmed);
    }
}
