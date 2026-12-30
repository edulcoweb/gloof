//! The help text shown to the user: the registry description without its internal references
//! (`userFacingHelp` of `settings.js`).
//!
//! An installed Module may cite its own work items in a description; the user-facing projection
//! removes every parenthesis that contains one (`(Phase 3)`), as the popovers do.

/// True for a word character of the JS regular expression `\b`.
fn is_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

/// `needle` (lowercase) as a whole word, then digits, as whole words: `adr 038`, `phase 3`
/// (`spaced`: at least one space before the digits) or `t11a` (`letter`: an optional lowercase
/// letter after the digits).
fn has_reference(text: &str, needle: &str, spaced: bool, letter: bool) -> bool {
    for (start, _) in text.match_indices(needle) {
        if text[..start].chars().next_back().is_some_and(is_word) {
            continue;
        }
        let rest = &text[start + needle.len()..];
        let rest = if spaced {
            let trimmed = rest.trim_start();
            if trimmed.len() == rest.len() {
                continue;
            }
            trimmed
        } else {
            rest
        };
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            continue;
        }
        let mut tail = &rest[digits..];
        if letter && tail.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
            tail = &tail[1..];
        }
        if !tail.chars().next().is_some_and(is_word) {
            return true;
        }
    }
    false
}

/// The parenthesis (its content, without the parentheses) cites a decision, a work item, a phase or
/// an internal document.
fn is_internal_reference(inner: &str) -> bool {
    let lower = inner.to_ascii_lowercase();
    lower.contains("playbook")
        || has_reference(&lower, "adr", true, false)
        || has_reference(&lower, "phase", true, false)
        || has_reference(&lower, "t", false, true)
}

/// The description without its internal-reference parentheses, whitespace normalized.
pub fn user_facing_help(description: &str) -> String {
    let mut out = String::with_capacity(description.len());
    let mut rest = description;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')').map(|offset| open + offset) else {
            break;
        };
        out.push_str(&rest[..open]);
        let inner = &rest[open + 1..close];
        if is_internal_reference(inner) {
            // `\s*\(…\)`: the space that preceded the parenthesis leaves with it.
            let kept = out.trim_end().len();
            out.truncate(kept);
        } else {
            out.push_str(&rest[open..=close]);
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_references_are_dropped_with_the_space_before_them() {
        assert_eq!(
            user_facing_help("Hide the taskbar. (ADR 038, ADR 055, ADR 056)"),
            "Hide the taskbar."
        );
        assert_eq!(
            user_facing_help("Surfaces sleep (ADR 301) on that screen."),
            "Surfaces sleep on that screen."
        );
        assert_eq!(user_facing_help("Keeps going (T11)."), "Keeps going.");
        assert_eq!(user_facing_help("Later (T12a)."), "Later.");
        assert_eq!(user_facing_help("Soon (Phase 3 only)."), "Soon.");
        assert_eq!(user_facing_help("Read (see PLAYBOOK notes)."), "Read.");
        assert_eq!(user_facing_help("A (adr 7)"), "A");
    }

    #[test]
    fn ordinary_parentheses_stay() {
        assert_eq!(
            user_facing_help("Low rate (4 per second)."),
            "Low rate (4 per second)."
        );
        assert_eq!(
            user_facing_help("A tray (the system tab) icon."),
            "A tray (the system tab) icon.",
            "`t` inside a word is not a work item"
        );
        assert_eq!(
            user_facing_help("Spacing (T) is kept."),
            "Spacing (T) is kept."
        );
        assert_eq!(user_facing_help("No closing (paren"), "No closing (paren");
        assert_eq!(user_facing_help("  spaced   out  "), "spaced out");
    }

    #[test]
    fn the_real_descriptions_of_the_page_lose_their_citations() {
        let registry =
            loof_settings_model::Registry::from_value(&loof_registry::Registry.to_json()).unwrap();
        for id in ["behavior.hide-taskbar", "behavior.fullscreen-saving"] {
            let description = registry.param(id).unwrap().description.clone().unwrap();
            let help = user_facing_help(&description);
            assert!(!help.is_empty(), "{id}");
            assert!(!help.contains("ADR"), "{id}: {help}");
            assert!(!help.contains("  "), "{id}");
        }
    }
}
