//! What one keystroke means while the Shortcut row listens for a combination.
//!
//! The rule lives here, free of any window: the row hands over the keystroke GPUI delivered and
//! gets back what to do. The text of an accepted combination is the canonical one of the core
//! ([`Shortcut`]), so what the row shows, what the draft holds and what the core registers are the
//! same words.

use loof_ipc::launcher::Shortcut;

/// What a keystroke did to the capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Capture {
    /// Not a keystroke of its own (a modifier alone): keep listening, nothing to say.
    Ignore,
    /// Escape without a modifier: stop listening, keep the current value.
    Cancel,
    /// Tab or Shift+Tab: the keyboard user moves on. Listening stops and the key goes on to the
    /// window, so the field never traps the focus.
    Leave,
    /// A key without Ctrl, Alt or Shift: keep listening and say what is missing.
    NeedsModifier,
    /// A combination the core cannot register as typed (`unsupported key`, Win alone): keep
    /// listening and say why. The text is the core's own wording.
    Refused(String),
    /// A valid combination, in its canonical text (`Ctrl+Alt+Space`).
    Combination(String),
}

/// The modifiers held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows key (GPUI's `platform` modifier).
    pub win: bool,
}

/// The names GPUI gives a modifier pressed and released on its own.
const MODIFIER_KEYS: [&str; 8] = [
    "shift", "control", "ctrl", "alt", "platform", "function", "win", "meta",
];

/// Reads one keystroke: `key` is GPUI's name for it (`a`, `space`, `f5`, `escape`…).
pub(crate) fn interpret(key: &str, held: Held) -> Capture {
    let key = key.to_ascii_lowercase();
    if MODIFIER_KEYS.contains(&key.as_str()) {
        return Capture::Ignore;
    }
    if key == "escape" && !(held.ctrl || held.alt || held.shift || held.win) {
        return Capture::Cancel;
    }
    if key == "tab" && !(held.ctrl || held.alt || held.win) {
        return Capture::Leave;
    }
    if !(held.ctrl || held.alt || held.shift || held.win) {
        return Capture::NeedsModifier;
    }
    let mut text = String::new();
    for (on, name) in [
        (held.ctrl, "Ctrl"),
        (held.alt, "Alt"),
        (held.shift, "Shift"),
        (held.win, "Win"),
    ] {
        if on {
            text.push_str(name);
            text.push('+');
        }
    }
    text.push_str(&key);
    match Shortcut::parse(&text) {
        Ok(shortcut) => Capture::Combination(shortcut.to_string()),
        Err(error) => Capture::Refused(sentence(&error.to_string())),
    }
}

/// The core's lower-case clause as a sentence.
pub(crate) fn sentence(clause: &str) -> String {
    let clause = clause.trim();
    if clause.is_empty() {
        return String::new();
    }
    let mut chars = clause.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    let mut text = first.unwrap_or_default() + chars.as_str();
    if !text.ends_with('.') {
        text.push('.');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: Held = Held {
        ctrl: true,
        alt: false,
        shift: false,
        win: false,
    };

    fn held(ctrl: bool, alt: bool, shift: bool, win: bool) -> Held {
        Held {
            ctrl,
            alt,
            shift,
            win,
        }
    }

    #[test]
    fn a_combination_comes_back_in_the_canonical_text_of_the_core() {
        assert_eq!(
            interpret("space", held(true, true, false, false)),
            Capture::Combination("Ctrl+Alt+Space".into())
        );
        // The order of the modifiers is the core's, not the order they were pressed.
        assert_eq!(
            interpret("k", held(false, true, true, false)),
            Capture::Combination("Alt+Shift+K".into())
        );
        assert_eq!(
            interpret("F5", held(true, false, false, false)),
            Capture::Combination("Ctrl+F5".into())
        );
        assert_eq!(
            interpret("pagedown", CTRL),
            Capture::Combination("Ctrl+PageDown".into())
        );
        assert_eq!(
            interpret("1", held(false, true, false, false)),
            Capture::Combination("Alt+1".into())
        );
        assert_eq!(
            interpret("left", held(true, false, false, true)),
            Capture::Combination("Ctrl+Win+Left".into())
        );
    }

    #[test]
    fn what_the_capture_returns_the_core_reads_back_unchanged() {
        for key in [
            "a", "z", "0", "9", "f1", "f24", "space", "enter", "tab", "delete",
        ] {
            let Capture::Combination(text) = interpret(key, CTRL) else {
                panic!("{key} should be accepted");
            };
            assert_eq!(Shortcut::parse(&text).unwrap().to_string(), text);
        }
    }

    #[test]
    fn escape_alone_cancels_and_a_modifier_alone_is_not_a_key() {
        assert_eq!(interpret("escape", Held::default()), Capture::Cancel);
        for modifier in ["shift", "control", "alt", "platform", "function"] {
            assert_eq!(interpret(modifier, CTRL), Capture::Ignore, "{modifier}");
        }
        // Escape with a modifier is a combination the core does not know, not a cancel.
        assert!(matches!(
            interpret("escape", CTRL),
            Capture::Refused(text) if text.contains("escape")
        ));
    }

    #[test]
    fn a_key_without_ctrl_alt_or_shift_waits_for_one() {
        assert_eq!(interpret("k", Held::default()), Capture::NeedsModifier);
        assert_eq!(interpret("space", Held::default()), Capture::NeedsModifier);
        assert_eq!(interpret("enter", Held::default()), Capture::NeedsModifier);
    }

    #[test]
    fn tab_moves_the_focus_on_instead_of_trapping_it() {
        assert_eq!(interpret("tab", Held::default()), Capture::Leave);
        assert_eq!(
            interpret("tab", held(false, false, true, false)),
            Capture::Leave
        );
        // With Ctrl or Alt it is a combination like another (Alt+Tab never reaches the window).
        assert_eq!(
            interpret("tab", CTRL),
            Capture::Combination("Ctrl+Tab".into())
        );
    }

    #[test]
    fn the_windows_key_alone_is_refused_with_the_core_s_words() {
        let Capture::Refused(text) = interpret("k", held(false, false, false, true)) else {
            panic!("Win+K alone is refused");
        };
        assert!(
            text.starts_with("Windows reserves the combinations"),
            "{text}"
        );
        assert!(text.ends_with('.'));
    }

    #[test]
    fn a_key_the_core_cannot_register_is_refused_by_name() {
        let Capture::Refused(text) = interpret("f12", CTRL) else {
            panic!("F12 is reserved by Windows for debuggers");
        };
        assert!(text.starts_with("Unsupported key"), "{text}");
        assert!(matches!(interpret(",", CTRL), Capture::Refused(_)));
        assert!(matches!(interpret("backspace", CTRL), Capture::Refused(_)));
    }

    #[test]
    fn the_sentence_starts_with_a_capital_and_ends_with_a_full_stop() {
        assert_eq!(sentence("unsupported key \"x\""), "Unsupported key \"x\".");
        assert_eq!(sentence("Already a sentence."), "Already a sentence.");
        assert_eq!(sentence("  "), "");
        assert_eq!(sentence(" spaced out "), "Spaced out.");
    }
}
