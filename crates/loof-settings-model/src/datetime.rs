//! Date blocks of the date-time Module (`blocks` option), port of `assets/shared/datetime.js`:
//! same tokens, same limits (32 blocks, 32 characters per text block), same expert projection
//! `%YYYY-%MM-%DD`. The cases of `assets/shared/datetime.test.js` serve as the parity oracle (tests
//! of this module).
//!
//! The **full format** is never stored: it is a projection of the blocks. [`parse_format`] compiles
//! it into blocks, [`format_from_blocks`] rebuilds it. Free text is the block
//! `literal:<text>`; neither empty text nor a control character is allowed in it.
//!
//! [`format_blocks`] composes the preview from a [`Moment`] with English names (the old Settings
//! uses the browser locale; the GPUI view does not depend on it).

/// The starting blocks: `24/07/2026  15:07`.
pub const DEFAULT_BLOCKS: [&str; 10] = [
    "day_2",
    "separator_slash",
    "month_2",
    "separator_slash",
    "year_4",
    "space",
    "space",
    "hour_24",
    "separator_colon",
    "minute_2",
];

/// The closed blocks (excluding free text), in registry palette order.
pub const TOKENS: [&str; 19] = [
    "weekday_short",
    "weekday_long",
    "day_2",
    "month_2",
    "month_short",
    "month_long",
    "year_2",
    "year_4",
    "hour_24",
    "hour_12",
    "minute_2",
    "second_2",
    "period",
    "space",
    "separator_colon",
    "separator_slash",
    "separator_dash",
    "separator_comma",
    "separator_dot",
];

/// The block ceiling of a list.
pub const MAX_BLOCKS: usize = 32;
/// The character ceiling of a free-text block.
pub const MAX_LITERAL_CHARS: usize = 32;

const LITERAL_PREFIX: &str = "literal:";

/// The tokens of the full format, in the order the parser tries them (longest first).
const FORMAT_TOKENS: [(&str, &str); 13] = [
    ("%YYYY", "year_4"),
    ("%MMMM", "month_long"),
    ("%dddd", "weekday_long"),
    ("%MMM", "month_short"),
    ("%ddd", "weekday_short"),
    ("%YY", "year_2"),
    ("%MM", "month_2"),
    ("%DD", "day_2"),
    ("%HH", "hour_24"),
    ("%hh", "hour_12"),
    ("%mm", "minute_2"),
    ("%ss", "second_2"),
    ("%A", "period"),
];

/// The characters the full format writes directly and that the blocks name.
const CHARACTER_BLOCKS: [(char, &str); 7] = [
    (' ', "space"),
    (':', "separator_colon"),
    ('/', "separator_slash"),
    ('-', "separator_dash"),
    ('\u{2013}', "separator_dash"),
    (',', "separator_comma"),
    ('.', "separator_dot"),
];

fn literal_of(block: &str) -> Option<&'static str> {
    Some(match block {
        "space" => " ",
        "separator_colon" => ":",
        "separator_slash" => "/",
        "separator_dash" => "-",
        "separator_comma" => ",",
        "separator_dot" => ".",
        _ => return None,
    })
}

fn format_token_of(block: &str) -> Option<&'static str> {
    FORMAT_TOKENS
        .iter()
        .find(|(_, candidate)| *candidate == block)
        .map(|(token, _)| *token)
}

pub fn default_blocks() -> Vec<String> {
    DEFAULT_BLOCKS
        .iter()
        .map(|block| (*block).to_owned())
        .collect()
}

/// The text of a `literal:<text>` block, `None` for another block.
pub fn literal_text(block: &str) -> Option<&str> {
    block.strip_prefix(LITERAL_PREFIX)
}

/// Is the text allowed in a free-text block: 1 to 32 characters, none a control character.
pub fn is_valid_literal(text: &str) -> bool {
    let count = text.chars().count();
    count > 0 && count <= MAX_LITERAL_CHARS && !text.chars().any(char::is_control)
}

/// The `literal:<text>` block, `None` if the text is not allowed.
pub fn literal_block(text: &str) -> Option<String> {
    is_valid_literal(text).then(|| format!("{LITERAL_PREFIX}{text}"))
}

pub fn is_valid_block(block: &str) -> bool {
    TOKENS.contains(&block) || literal_text(block).is_some_and(is_valid_literal)
}

/// The valid blocks, 32 at most; the default blocks when none are left.
pub fn normalize_blocks(blocks: &[String]) -> Vec<String> {
    let valid: Vec<String> = blocks
        .iter()
        .filter(|block| is_valid_block(block))
        .take(MAX_BLOCKS)
        .cloned()
        .collect();
    if valid.is_empty() {
        default_blocks()
    } else {
        valid
    }
}

/// The label of a block, in the palette ("Weekday · short", "Text · UTC").
pub fn block_label(block: &str) -> String {
    if let Some(text) = literal_text(block) {
        return format!("Text · {text}");
    }
    match block {
        "weekday_short" => "Weekday · short",
        "weekday_long" => "Weekday · long",
        "day_2" => "Day · 2 digits",
        "month_2" => "Month · 2 digits",
        "month_short" => "Month · short",
        "month_long" => "Month · long",
        "year_2" => "Year · 2 digits",
        "year_4" => "Year · 4 digits",
        "hour_24" => "Hour · 24 h",
        "hour_12" => "Hour · 12 h",
        "minute_2" => "Minute",
        "second_2" => "Second",
        "period" => "AM / PM",
        "space" => "Space",
        "separator_colon" => "Colon",
        "separator_slash" => "Slash",
        "separator_dash" => "Dash",
        "separator_comma" => "Comma",
        "separator_dot" => "Dot",
        other => other,
    }
    .to_owned()
}

/// How a block is written in the full format (`%HH`, `,`, `␣`); free text is written as is.
pub fn block_syntax(block: &str) -> String {
    if let Some(text) = literal_text(block) {
        return text.to_owned();
    }
    if block == "space" {
        return "\u{2423}".to_owned();
    }
    format_token_of(block)
        .or_else(|| literal_of(block))
        .unwrap_or(block)
        .to_owned()
}

/// The full format of the blocks (`%YYYY-%MM-%DD`); the `%` of a free text is written `%%`.
pub fn format_from_blocks(blocks: &[String]) -> String {
    normalize_blocks(blocks)
        .iter()
        .map(|block| {
            if let Some(text) = literal_text(block) {
                return text.replace('%', "%%");
            }
            format_token_of(block)
                .or_else(|| literal_of(block))
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

/// Why a full format is not applicable, and where (character index, from 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatError {
    pub message: String,
    pub position: usize,
}

impl FormatError {
    fn at(message: impl Into<String>, position: usize) -> Self {
        Self {
            message: message.into(),
            position,
        }
    }
}

/// Compiles a full format into blocks: `%YYYY` and its peers are blocks, so are the characters
/// the blocks name (space, `:`, `/`, `-`, `,`, `.`), the rest forms free-text blocks of
/// at most 32 characters; `%%` writes a `%`. An unknown token, no block or more than 32 blocks
/// rejects the format.
///
/// Deliberate difference from the old Settings: a control character is rejected here, instead of
/// producing a block that the core would reject.
pub fn parse_format(source: &str) -> Result<Vec<String>, FormatError> {
    let chars: Vec<char> = source.chars().collect();
    let mut blocks: Vec<String> = Vec::new();
    let mut literal: Vec<char> = Vec::new();
    let flush = |literal: &mut Vec<char>, blocks: &mut Vec<String>| {
        for chunk in literal.chunks(MAX_LITERAL_CHARS) {
            blocks.push(format!(
                "{LITERAL_PREFIX}{}",
                chunk.iter().collect::<String>()
            ));
        }
        literal.clear();
    };
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        if current == '%' {
            if chars.get(index + 1) == Some(&'%') {
                literal.push('%');
                index += 2;
                continue;
            }
            let token = FORMAT_TOKENS.iter().find(|(candidate, _)| {
                candidate
                    .chars()
                    .enumerate()
                    .all(|(offset, expected)| chars.get(index + offset) == Some(&expected))
            });
            let Some((token, block)) = token else {
                return Err(FormatError::at(
                    format!(
                        "Unknown token at character {}. Use %% for a literal %.",
                        index + 1
                    ),
                    index,
                ));
            };
            flush(&mut literal, &mut blocks);
            blocks.push((*block).to_owned());
            index += token.chars().count();
            continue;
        }
        if current.is_control() {
            return Err(FormatError::at(
                format!("Control character at character {}.", index + 1),
                index,
            ));
        }
        if let Some((_, block)) = CHARACTER_BLOCKS.iter().find(|(c, _)| *c == current) {
            flush(&mut literal, &mut blocks);
            blocks.push((*block).to_owned());
        } else {
            literal.push(current);
        }
        index += 1;
    }
    flush(&mut literal, &mut blocks);
    if blocks.is_empty() {
        return Err(FormatError::at(
            "Add at least one date, time or literal block.",
            0,
        ));
    }
    if blocks.len() > MAX_BLOCKS {
        return Err(FormatError::at(
            "A format can produce at most 32 blocks.",
            chars.len(),
        ));
    }
    Ok(blocks)
}

/// The block editor gestures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockEdit {
    /// Adds a closed block from the palette.
    Add(String),
    /// Adds a free-text block.
    AddText(String),
    /// Replaces the text of a free-text block.
    SetText(usize, String),
    Remove(usize),
    /// Swaps the block with its neighbor: `-1` moves it up, `1` moves it down.
    Move(usize, isize),
    /// Puts the block `from` at position `to` (drag and drop); past the end, last.
    MoveTo(usize, usize),
}

/// Applies a gesture; `None` if it changes nothing or is not allowed (ceiling of 32 blocks, empty
/// or too long text, unknown block). Removing the last block is allowed: the empty list is flagged
/// by validation, as in the old Settings.
pub fn edit_blocks(blocks: &[String], edit: &BlockEdit) -> Option<Vec<String>> {
    let mut next = blocks.to_vec();
    match edit {
        BlockEdit::Add(token) => {
            if next.len() >= MAX_BLOCKS || !TOKENS.contains(&token.as_str()) {
                return None;
            }
            next.push(token.clone());
        }
        BlockEdit::AddText(text) => {
            if next.len() >= MAX_BLOCKS {
                return None;
            }
            next.push(literal_block(text)?);
        }
        BlockEdit::SetText(index, text) => {
            literal_text(next.get(*index)?)?;
            let replacement = literal_block(text)?;
            if next[*index] == replacement {
                return None;
            }
            next[*index] = replacement;
        }
        BlockEdit::Remove(index) => {
            if *index >= next.len() {
                return None;
            }
            next.remove(*index);
        }
        BlockEdit::Move(index, delta) => {
            let target = index.checked_add_signed(*delta)?;
            if *index >= next.len() || target >= next.len() {
                return None;
            }
            next.swap(*index, target);
        }
        BlockEdit::MoveTo(from, to) => {
            if !crate::objects::move_to(&mut next, *from, *to) {
                return None;
            }
        }
    }
    Some(next)
}

/// The refresh rate: the second if a block shows it, otherwise the minute (ms).
pub fn cadence_ms(blocks: &[String]) -> u32 {
    if normalize_blocks(blocks)
        .iter()
        .any(|block| block == "second_2")
    {
        1_000
    } else {
        60_000
    }
}

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A local instant, for the preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    pub year: u16,
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Moment {
    /// The day of the week, 0 for Sunday (Gregorian calendar).
    pub fn weekday(&self) -> usize {
        // Sakamoto's algorithm.
        const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let month = usize::from(self.month.clamp(1, 12)) - 1;
        let year = i32::from(self.year) - i32::from(self.month < 3);
        ((year + year / 4 - year / 100 + year / 400 + OFFSETS[month] + i32::from(self.day))
            .rem_euclid(7)) as usize
    }
}

/// The preview of the blocks at `moment`, with English names.
pub fn format_blocks(blocks: &[String], moment: &Moment) -> String {
    let weekday = WEEKDAYS[moment.weekday()];
    let month = MONTHS[usize::from(moment.month.clamp(1, 12)) - 1];
    let hour_12 = match moment.hour % 12 {
        0 => 12,
        hour => hour,
    };
    normalize_blocks(blocks)
        .iter()
        .map(|block| {
            if let Some(text) = literal_text(block) {
                return text.to_owned();
            }
            if let Some(text) = literal_of(block) {
                return text.to_owned();
            }
            match block.as_str() {
                "weekday_short" => weekday[..3].to_owned(),
                "weekday_long" => weekday.to_owned(),
                "day_2" => format!("{:02}", moment.day),
                "month_2" => format!("{:02}", moment.month),
                "month_short" => month[..3].to_owned(),
                "month_long" => month.to_owned(),
                "year_2" => format!("{:02}", moment.year % 100),
                "year_4" => moment.year.to_string(),
                "hour_24" => format!("{:02}", moment.hour),
                "hour_12" => format!("{hour_12:02}"),
                "minute_2" => format!("{:02}", moment.minute),
                "second_2" => format!("{:02}", moment.second),
                "period" => if moment.hour < 12 { "AM" } else { "PM" }.to_owned(),
                _ => String::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    /// `new Date(2026, 6, 24, 15, 7, 9)` from `datetime.test.js`.
    fn moment() -> Moment {
        Moment {
            year: 2026,
            month: 7,
            day: 24,
            hour: 15,
            minute: 7,
            second: 9,
        }
    }

    // Parity: "datetime formatter composes product blocks without strftime semantics".
    #[test]
    fn the_formatter_composes_product_blocks() {
        assert_eq!(moment().weekday(), 5);
        assert_eq!(
            format_blocks(
                &blocks(&[
                    "weekday_short",
                    "separator_comma",
                    "space",
                    "day_2",
                    "space",
                    "month_short"
                ]),
                &moment()
            ),
            "Fri, 24 Jul"
        );
        assert_eq!(
            format_blocks(
                &blocks(&[
                    "hour_12",
                    "separator_colon",
                    "minute_2",
                    "separator_colon",
                    "second_2",
                    "space",
                    "period"
                ]),
                &moment()
            ),
            "03:07:09 PM"
        );
        assert_eq!(
            format_blocks(
                &blocks(&[
                    "literal:UTC",
                    "space",
                    "hour_24",
                    "separator_colon",
                    "minute_2"
                ]),
                &moment()
            ),
            "UTC 15:07"
        );
    }

    // Parity: "datetime cadence follows the finest configured block".
    #[test]
    fn the_cadence_follows_the_finest_block() {
        assert_eq!(
            cadence_ms(&blocks(&["hour_24", "separator_colon", "minute_2"])),
            60_000
        );
        assert_eq!(cadence_ms(&blocks(&["second_2"])), 1_000);
        assert!(is_valid_block("literal:local"));
        assert!(!is_valid_block("literal:"));
        assert!(!is_valid_block("strftime:%H"));
    }

    // Parity: "advanced format strings round-trip directly to visible blocks".
    #[test]
    fn format_strings_round_trip_to_visible_blocks() {
        let parsed = parse_format("%YYYY-%MM-%DD %HH:%mm:%ss %% local").expect("valid format");
        assert_eq!(
            parsed,
            blocks(&[
                "year_4",
                "separator_dash",
                "month_2",
                "separator_dash",
                "day_2",
                "space",
                "hour_24",
                "separator_colon",
                "minute_2",
                "separator_colon",
                "second_2",
                "space",
                "literal:%",
                "space",
                "literal:local",
            ])
        );
        assert_eq!(
            format_from_blocks(&parsed),
            "%YYYY-%MM-%DD %HH:%mm:%ss %% local"
        );
        assert_eq!(block_syntax("space"), "\u{2423}");
        assert_eq!(block_syntax("separator_comma"), ",");
        assert_eq!(block_syntax("hour_24"), "%HH");
        assert!(parse_format("%QQ").is_err());
    }

    #[test]
    fn labels_and_syntax_of_literal_blocks() {
        assert_eq!(block_label("literal:UTC"), "Text · UTC");
        assert_eq!(block_syntax("literal:UTC"), "UTC");
        assert_eq!(block_label("weekday_short"), "Weekday · short");
        assert_eq!(block_label("minute_2"), "Minute");
        assert_eq!(block_label("separator_dot"), "Dot");
    }

    #[test]
    fn the_default_blocks_have_the_default_format() {
        assert_eq!(
            format_from_blocks(&default_blocks()),
            "%DD/%MM/%YYYY  %HH:%mm"
        );
        assert_eq!(
            parse_format("%DD/%MM/%YYYY  %HH:%mm").expect("valid"),
            default_blocks()
        );
        assert_eq!(
            format_blocks(&default_blocks(), &moment()),
            "24/07/2026  15:07"
        );
    }

    #[test]
    fn an_unknown_token_is_located() {
        let error = parse_format("%YYYY %QQ").expect_err("unknown token");
        assert_eq!(error.position, 6);
        assert_eq!(
            error.message,
            "Unknown token at character 7. Use %% for a literal %."
        );
        // A trailing `%` at the end of the text is not a token.
        assert_eq!(parse_format("%HH%").expect_err("lone percent").position, 3);
        // The longest token wins: `%MMMM` is not `%MMM` followed by `M`.
        assert_eq!(
            parse_format("%MMMM").expect("long month"),
            blocks(&["month_long"])
        );
        assert_eq!(
            parse_format("%dddd").expect("long day"),
            blocks(&["weekday_long"])
        );
        assert_eq!(parse_format("%A").expect("period"), blocks(&["period"]));
    }

    #[test]
    fn an_empty_format_is_refused() {
        let error = parse_format("").expect_err("empty");
        assert_eq!(
            error.message,
            "Add at least one date, time or literal block."
        );
        assert_eq!(error.position, 0);
    }

    #[test]
    fn free_text_is_cut_into_blocks_of_32_characters() {
        let text = "x".repeat(40);
        let parsed = parse_format(&text).expect("valid");
        assert_eq!(
            parsed,
            vec![
                format!("literal:{}", "x".repeat(32)),
                "literal:xxxxxxxx".to_owned()
            ]
        );
        // The text of the blocks counts characters, not bytes.
        let accents = "é".repeat(32);
        assert_eq!(
            parse_format(&accents).expect("valid"),
            vec![format!("literal:{accents}")]
        );
    }

    #[test]
    fn a_format_is_limited_to_32_blocks() {
        let thirty_two = "%HH".repeat(32);
        assert_eq!(parse_format(&thirty_two).expect("32 blocks").len(), 32);
        let error = parse_format(&"%HH".repeat(33)).expect_err("33 blocks");
        assert_eq!(error.message, "A format can produce at most 32 blocks.");
        assert_eq!(error.position, 99);
    }

    #[test]
    fn an_en_dash_is_the_dash_block_and_a_control_character_is_refused() {
        assert_eq!(
            parse_format("%DD\u{2013}%MM").expect("valid"),
            blocks(&["day_2", "separator_dash", "month_2"])
        );
        let error = parse_format("%HH\tx").expect_err("control");
        assert_eq!(error.position, 3);
    }

    #[test]
    fn the_percent_of_a_free_text_is_doubled_in_the_format() {
        assert_eq!(
            format_from_blocks(&blocks(&["literal:%YY", "literal:100%"])),
            "%%YY100%%"
        );
        assert_eq!(
            parse_format("%%YY100%%").expect("valid"),
            blocks(&["literal:%YY100%"])
        );
    }

    #[test]
    fn blocks_are_normalized_like_the_former_host() {
        let mut many = vec!["space".to_owned(); 40];
        many.insert(1, "strftime:%H".to_owned());
        many.insert(2, "literal:".to_owned());
        let normalized = normalize_blocks(&many);
        assert_eq!(normalized.len(), MAX_BLOCKS);
        assert!(normalized.iter().all(|block| block == "space"));
        assert_eq!(normalize_blocks(&[]), default_blocks());
        assert_eq!(normalize_blocks(&blocks(&["literal:"])), default_blocks());
    }

    #[test]
    fn a_literal_block_needs_one_to_32_printable_characters() {
        assert_eq!(literal_block("UTC").as_deref(), Some("literal:UTC"));
        assert_eq!(literal_block(""), None);
        assert_eq!(literal_block("a\nb"), None);
        assert!(literal_block(&"x".repeat(32)).is_some());
        assert_eq!(literal_block(&"x".repeat(33)), None);
        assert_eq!(literal_text("literal:UTC"), Some("UTC"));
        assert_eq!(literal_text("space"), None);
    }

    #[test]
    fn twelve_hours_and_two_digit_years() {
        let midnight = Moment {
            year: 2026,
            month: 1,
            day: 2,
            hour: 0,
            minute: 5,
            second: 0,
        };
        assert_eq!(
            format_blocks(
                &blocks(&[
                    "hour_12",
                    "space",
                    "period",
                    "space",
                    "year_2",
                    "separator_slash",
                    "month_2"
                ]),
                &midnight
            ),
            "12 AM 26/01"
        );
        assert_eq!(
            format_blocks(
                &blocks(&["weekday_long", "space", "month_long", "space", "year_4"]),
                &midnight
            ),
            "Friday January 2026"
        );
    }

    #[test]
    fn the_block_editor_adds_edits_moves_and_removes() {
        let start = blocks(&["hour_24", "separator_colon", "minute_2"]);
        let added = edit_blocks(&start, &BlockEdit::AddText("UTC".into())).expect("text added");
        assert_eq!(added[3], "literal:UTC");
        assert_eq!(
            edit_blocks(&start, &BlockEdit::AddText(String::new())),
            None
        );
        assert_eq!(
            edit_blocks(&start, &BlockEdit::AddText("x".repeat(33))),
            None
        );
        assert_eq!(
            edit_blocks(&start, &BlockEdit::Add("literal:x".into())),
            None
        );
        assert_eq!(edit_blocks(&start, &BlockEdit::Add("nope".into())), None);
        assert_eq!(
            edit_blocks(&start, &BlockEdit::Add("second_2".into())).map(|next| next.len()),
            Some(4)
        );
        let renamed = edit_blocks(&added, &BlockEdit::SetText(3, "local".into())).expect("edited");
        assert_eq!(renamed[3], "literal:local");
        // Only a free-text block carries a text; the same text changes nothing.
        assert_eq!(
            edit_blocks(&added, &BlockEdit::SetText(0, "x".into())),
            None
        );
        assert_eq!(
            edit_blocks(&added, &BlockEdit::SetText(3, "UTC".into())),
            None
        );
        assert_eq!(
            edit_blocks(&added, &BlockEdit::SetText(3, String::new())),
            None
        );
        let moved = edit_blocks(&added, &BlockEdit::Move(3, -1)).expect("moved");
        assert_eq!(moved[2], "literal:UTC");
        assert_eq!(edit_blocks(&added, &BlockEdit::Move(0, -1)), None);
        assert_eq!(edit_blocks(&added, &BlockEdit::Move(3, 1)), None);
        let dropped = edit_blocks(&added, &BlockEdit::MoveTo(3, 0)).expect("dropped");
        assert_eq!(dropped[0], "literal:UTC");
        assert_eq!(dropped[1..], added[..3]);
        assert_eq!(edit_blocks(&added, &BlockEdit::MoveTo(2, 2)), None);
        let removed = edit_blocks(&added, &BlockEdit::Remove(3)).expect("removed");
        assert_eq!(removed, start);
        assert_eq!(edit_blocks(&added, &BlockEdit::Remove(9)), None);
        assert_eq!(
            edit_blocks(&blocks(&["space"]), &BlockEdit::Remove(0)),
            Some(Vec::new())
        );
    }

    #[test]
    fn the_block_editor_stops_at_32_blocks() {
        let full = vec!["space".to_owned(); MAX_BLOCKS];
        assert_eq!(edit_blocks(&full, &BlockEdit::Add("year_4".into())), None);
        assert_eq!(edit_blocks(&full, &BlockEdit::AddText("UTC".into())), None);
        let nearly = vec!["space".to_owned(); MAX_BLOCKS - 1];
        assert_eq!(
            edit_blocks(&nearly, &BlockEdit::AddText("UTC".into())).map(|next| next.len()),
            Some(MAX_BLOCKS)
        );
        // An added free text goes through the full format and comes back from it.
        let next = edit_blocks(&nearly, &BlockEdit::AddText("UTC".into())).expect("added");
        assert_eq!(
            parse_format(&format_from_blocks(&next))
                .expect("valid")
                .len(),
            32
        );
    }
}
