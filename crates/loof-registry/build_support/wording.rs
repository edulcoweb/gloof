//! Wording rule for the descriptions of the registry: a
//! description speaks to the person who edits the setting, in plain terms. It does not cite
//! a decision, a ticket, an engine (`CSS`, `GPUI`, `DWM`), the file
//! format's own jargon (`alpha`) or the history of the setting (`used to`, `legacy`). Run by
//! `build.rs` on the expanded registry, and by `tests/wording_tests.rs` on small registries.

use super::raw::{RawNode, RawParam};

/// What a description refuses, found in `text`: the name of the rule and the offending words.
pub fn refused(text: &str) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    for at in word_starts(text, "ADR", false) {
        // `ADR 330`, `ADR-330`; a bare "ADR" is not a reference.
        let rest = text[at + 3..].trim_start_matches([' ', '-']);
        if rest.starts_with(|c: char| c.is_ascii_digit()) {
            found.push(("a decision reference", excerpt(text, at)));
        }
    }
    for at in word_starts(text, "TASK", false) {
        if text[at + 4..].starts_with("-") {
            found.push(("a task reference", excerpt(text, at)));
        }
    }
    // A hash and at least two digits, not the tail of a word or of an entity.
    for (at, _) in text.match_indices('#') {
        let before = text[..at].chars().next_back();
        let digits = text[at + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .count();
        let after = text[at + 1 + digits..].chars().next();
        if before.is_none_or(|c| !c.is_alphanumeric() && c != '&')
            && digits >= 2
            && after.is_none_or(|c| !c.is_alphanumeric())
        {
            found.push(("an issue reference", excerpt(text, at)));
        }
    }
    for (word, rule, ignore_case) in [
        ("CSS", "an engine word (CSS)", false),
        ("GPUI", "an engine word (GPUI)", false),
        ("WebView", "an engine word (WebView)", false),
        ("WebView2", "an engine word (WebView)", false),
        ("DWM", "an engine word (DWM)", false),
        ("HTML", "an engine word (HTML)", false),
        ("alpha", "the word alpha: say transparency", true),
        ("legacy", "history (legacy)", true),
    ] {
        for at in word_starts(text, word, ignore_case) {
            found.push((rule, excerpt(text, at)));
        }
    }
    for at in phrase_starts(text, "used to") {
        found.push(("history (used to)", excerpt(text, at)));
    }
    found
}

/// Every param description (Theme, Effect and configuration alike) and every node description
/// obeys the rule.
pub fn check_descriptions(nodes: &[RawNode], params: &[RawParam], errors: &mut Vec<String>) {
    for node in nodes {
        if let Some(description) = &node.description {
            report(&format!("node {}", node.id), description, errors);
        }
    }
    for param in params {
        if let Some(description) = &param.description {
            report(&format!("param {}", param.id), description, errors);
        }
    }
}

fn report(owner: &str, description: &str, errors: &mut Vec<String>) {
    for (rule, near) in refused(description) {
        errors.push(format!(
            "description of {owner} has {rule}: \"{near}\" (say what the setting does, in plain words)"
        ));
    }
}

/// A few words around `at`, to find the place again.
fn excerpt(text: &str, at: usize) -> String {
    let start = text[..at]
        .char_indices()
        .rev()
        .nth(12)
        .map_or(0, |(index, _)| index);
    let end = text[at..]
        .char_indices()
        .nth(24)
        .map_or(text.len(), |(index, _)| at + index);
    text[start..end].trim().to_owned()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where `word` appears in `text` as a whole word. `ignore_case` is true for the words that are
/// ordinary English (`alpha`): the engine names are matched as written.
fn word_starts(text: &str, word: &str, ignore_case: bool) -> Vec<usize> {
    let (haystack, needle) = if ignore_case {
        (text.to_ascii_lowercase(), word.to_ascii_lowercase())
    } else {
        (text.to_owned(), word.to_owned())
    };
    haystack
        .match_indices(&needle)
        .map(|(at, _)| at)
        .filter(|&at| {
            let before = haystack[..at].chars().next_back();
            let after = haystack[at + needle.len()..].chars().next();
            before.is_none_or(|c| !is_word_char(c)) && after.is_none_or(|c| !is_word_char(c))
        })
        .collect()
}

fn phrase_starts(text: &str, phrase: &str) -> Vec<usize> {
    word_starts(text, phrase, true)
}
