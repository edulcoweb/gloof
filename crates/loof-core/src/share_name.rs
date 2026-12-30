//! The name a shared file is offered under: the name the library shows, not the id it
//! keeps. A copy keeps the id of its first name (`vivid-neon-copy` for "Windy glass"), so the id
//! said nothing of what the file holds.

/// What Windows refuses in a file name, besides the control characters.
const FORBIDDEN: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// The longest name kept before the extension: room left for a folder and a ` (2)`.
const MOST: usize = 96;

/// `name` as a file name ending in `extension` (with its dot), or `id` where `name` leaves
/// nothing: what Windows refuses becomes `-`, spaces and dots at the ends go, as Explorer does.
pub(crate) fn shared_file_name(name: &str, id: &str, extension: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| {
            if character.is_control() || FORBIDDEN.contains(&character) {
                '-'
            } else {
                character
            }
        })
        .take(MOST)
        .collect();
    let cleaned =
        cleaned.trim_matches(|character: char| character == '.' || character.is_whitespace());
    let stem = if cleaned.is_empty() || is_reserved(cleaned) {
        id
    } else {
        cleaned
    };
    format!("{stem}{extension}")
}

/// A device name Windows keeps (`CON`, `NUL`, `COM1`…), whatever its case.
fn is_reserved(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::shared_file_name;

    #[test]
    fn a_shared_file_is_named_as_the_library_shows_it() {
        assert_eq!(
            shared_file_name("Windy glass", "vivid-neon-copy", ".gloof-theme"),
            "Windy glass.gloof-theme"
        );
        assert_eq!(
            shared_file_name("Day/Night: v2?", "day", ".gloof-effect"),
            "Day-Night- v2-.gloof-effect"
        );
        assert_eq!(
            shared_file_name("  . ", "fallback", ".gloof-theme"),
            "fallback.gloof-theme"
        );
        assert_eq!(
            shared_file_name("con", "console", ".gloof-theme"),
            "console.gloof-theme"
        );
        assert_eq!(shared_file_name(&"a".repeat(300), "x", ".t").len(), 96 + 2);
    }
}
