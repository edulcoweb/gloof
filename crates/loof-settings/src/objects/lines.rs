//! The pieces the option rows share (`.settings-line-page`, mockup 3): the tooltip of a live line,
//! the first sentence of a help. The rows themselves are Carve's (`carve/options/rows.rs`).
//!
//! Nothing here knows the model: these are pieces of painting.

/// Width of a line's control column, in px.
pub const CONTROL_WIDTH: f32 = 380.;

/// Gap between the control and its end-of-row buttons, in px.
pub const TRAILING_GAP: f32 = 8.;

/// The first sentence of a help, for the line: the registry descriptions are long.
pub fn first_sentence(text: &str) -> String {
    let text = &loof_settings_model::objects::user_facing_help(text);
    let cut = text
        .match_indices(". ")
        .map(|(at, _)| at + 1)
        .next()
        .unwrap_or(text.len());
    let sentence = text[..cut].trim();
    if sentence.chars().count() > 140 {
        let truncated: String = sentence.chars().take(137).collect();
        format!("{}…", truncated.trim_end())
    } else {
        sentence.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_help_keeps_its_first_sentence() {
        assert_eq!(
            first_sentence("Default exact window height. An individual instance height wins."),
            "Default exact window height."
        );
        assert_eq!(first_sentence("No full stop"), "No full stop");
        let long = "word ".repeat(60);
        let cut = first_sentence(&long);
        assert!(cut.chars().count() <= 138 && cut.ends_with('…'), "{cut}");
    }
}
