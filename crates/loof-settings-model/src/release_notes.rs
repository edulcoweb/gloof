//! The release notes of an update: the small Markdown subset that
//! `packaging/release-notes/README.md` defines, parsed into blocks and inline spans. Settings'
//! Updates page and the gloof.app changelog render the same subset, so the rules live in that
//! README and this module follows it line by line.
//!
//! There is no Markdown engine behind this: a line either starts a block of the subset or is text.
//! What falls outside the subset (tables, images, HTML, quotes, `####` titles, lists deeper than two
//! levels, a `#` title that is not the first line) is plain text of a paragraph, never an error.
//! The module is pure: the view draws [`Block`]s and [`Span`]s, and opens a link only after
//! [`safe_https_url`] agrees.

/// The notes keep this much of the Markdown; a longer text is cut at a line, as the feed is not
/// trusted to be small.
pub const NOTES_MAX_BYTES: usize = 64 * 1024;

/// The page shows this many blocks (the title does not count) before "Show all".
pub const NOTES_PREVIEW_BLOCKS: usize = 20;

/// A run of inline text and how it is drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// The `https://` target of a link; the text is what the link says.
    pub link: Option<String>,
}

impl Span {
    /// Plain text.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Whether another span is drawn the same way (so that the two can merge).
    fn same_style(&self, other: &Span) -> bool {
        self.bold == other.bold
            && self.italic == other.italic
            && self.code == other.code
            && self.link == other.link
    }
}

/// A block of the notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// `# gloof 0.1.0-alpha.8`, only as the first non-blank line: the page already shows the
    /// version, so Settings never draws it.
    Title(Vec<Span>),
    /// `## Dock`
    Heading2(Vec<Span>),
    /// `### Fixes`
    Heading3(Vec<Span>),
    /// Consecutive non-blank lines, joined by one space.
    Paragraph(Vec<Span>),
    /// `- item`, `* item` (`ordinal: None`) or `1. item` (`ordinal` is the number as written), with
    /// its continuation lines. `level` is 1, or 2 for the one nesting level.
    Bullet {
        level: u8,
        ordinal: Option<u32>,
        spans: Vec<Span>,
    },
    /// A block between two ``` fences, as written (no highlighting).
    CodeBlock(String),
}

impl Block {
    /// The spans of a block made of text.
    pub fn spans(&self) -> Option<&[Span]> {
        match self {
            Block::Title(spans)
            | Block::Heading2(spans)
            | Block::Heading3(spans)
            | Block::Paragraph(spans)
            | Block::Bullet { spans, .. } => Some(spans),
            Block::CodeBlock(_) => None,
        }
    }

    fn is_heading(&self) -> bool {
        matches!(self, Block::Heading2(_) | Block::Heading3(_))
    }
}

/// The text of some spans, without any mark.
pub fn plain_text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

/// Whether a link target may be opened: `https://` and a host, nothing else. The view asks again at
/// the click, not only at the parse.
pub fn safe_https_url(url: &str) -> bool {
    const SCHEME: &str = "https://";
    url.len() > SCHEME.len()
        && url.is_char_boundary(SCHEME.len())
        && url[..SCHEME.len()].eq_ignore_ascii_case(SCHEME)
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

// ---------------------------------------------------------------------------------------------
// Blocks
// ---------------------------------------------------------------------------------------------

/// The blocks of some release notes (Markdown), in order.
pub fn parse(markdown: &str) -> Vec<Block> {
    let markdown = cut_at_line(markdown, NOTES_MAX_BYTES);
    let mut parser = Parser::default();
    for line in markdown.lines() {
        parser.line(line);
    }
    parser.finish()
}

/// The start of `text` that fits `max` bytes, ending at a line.
fn cut_at_line(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    match text[..end].rfind('\n') {
        Some(newline) => &text[..newline],
        None => &text[..end],
    }
}

/// What the page shows of the notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview<'a> {
    /// The blocks to draw, the title left out.
    pub shown: &'a [Block],
    /// How many blocks "Show all" would add.
    pub hidden: usize,
    /// There are more blocks than the preview holds: "Show all" or "Show less" is offered.
    pub foldable: bool,
}

/// The blocks to draw: all of them when `expanded`, else the first [`NOTES_PREVIEW_BLOCKS`]. The
/// title never counts and is never shown. A preview does not end on a heading (its section would
/// be empty), so such a heading waits for "Show all".
pub fn preview(blocks: &[Block], expanded: bool) -> Preview<'_> {
    let body = match blocks.first() {
        Some(Block::Title(_)) => &blocks[1..],
        _ => blocks,
    };
    let foldable = body.len() > NOTES_PREVIEW_BLOCKS;
    if expanded || !foldable {
        return Preview {
            shown: body,
            hidden: 0,
            foldable,
        };
    }
    let mut end = NOTES_PREVIEW_BLOCKS;
    while end > 0 && body[end - 1].is_heading() {
        end -= 1;
    }
    Preview {
        shown: &body[..end],
        hidden: body.len() - end,
        foldable,
    }
}

/// The text of a block being collected, until a blank line, a new block or the end ends it.
enum Pending {
    Paragraph(String),
    Item {
        level: u8,
        ordinal: Option<u32>,
        /// The indentation of the marker.
        indent: usize,
        text: String,
    },
}

#[derive(Default)]
struct Parser {
    blocks: Vec<Block>,
    pending: Option<Pending>,
    /// Inside a fenced code block: its lines so far.
    code: Option<Vec<String>>,
    /// A non-blank line has been read (a title is only the very first one).
    seen_content: bool,
}

impl Parser {
    fn line(&mut self, raw: &str) {
        let raw = raw.trim_end();
        if let Some(code) = &mut self.code {
            if raw.trim_start().starts_with("```") {
                let code = self.code.take().unwrap_or_default();
                self.blocks.push(Block::CodeBlock(code.join("\n")));
            } else {
                code.push(raw.to_owned());
            }
            return;
        }
        let (indent, rest) = split_indent(raw);
        if rest.is_empty() {
            self.flush();
            return;
        }
        let first_content = !self.seen_content;
        self.seen_content = true;
        if rest.starts_with("```") {
            self.flush();
            self.code = Some(Vec::new());
            return;
        }
        if indent == 0
            && let Some(block) = heading(rest, first_content)
        {
            self.flush();
            self.blocks.push(block);
            return;
        }
        if let Some((ordinal, content)) = marker(rest)
            && let Some(level) = self.item_level(indent)
        {
            self.flush();
            self.pending = Some(Pending::Item {
                level,
                ordinal,
                indent,
                text: content.to_owned(),
            });
            return;
        }
        self.text_line(indent, rest);
    }

    /// The level of a marker line at `indent`, or `None` when it is too deep to be an item and
    /// is the text of the item above.
    fn item_level(&self, indent: usize) -> Option<u8> {
        if indent < 2 {
            return Some(1);
        }
        match &self.pending {
            Some(Pending::Item { level: 1, .. }) => Some(2),
            Some(Pending::Item {
                level: _,
                indent: above,
                ..
            }) => (indent <= *above).then_some(2),
            Some(Pending::Paragraph(_)) => Some(1),
            None => match self.blocks.last() {
                Some(Block::Bullet { .. }) => Some(2),
                _ => Some(1),
            },
        }
    }

    fn text_line(&mut self, indent: usize, text: &str) {
        match &mut self.pending {
            Some(Pending::Paragraph(paragraph)) => join(paragraph, text),
            Some(Pending::Item { text: item, .. }) if indent >= 2 => join(item, text),
            _ => {
                self.flush();
                self.pending = Some(Pending::Paragraph(text.to_owned()));
            }
        }
    }

    fn flush(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let block = match pending {
            Pending::Paragraph(text) => Block::Paragraph(inline(&text)),
            Pending::Item {
                level,
                ordinal,
                text,
                ..
            } => Block::Bullet {
                level,
                ordinal,
                spans: inline(&text),
            },
        };
        self.blocks.push(block);
    }

    fn finish(mut self) -> Vec<Block> {
        // A fence left open holds the rest of the text, as on GitHub.
        if let Some(code) = self.code.take() {
            self.flush();
            self.blocks.push(Block::CodeBlock(code.join("\n")));
        }
        self.flush();
        self.blocks
    }
}

/// Appends a line to a block's text with one space between.
fn join(text: &mut String, line: &str) {
    if !text.is_empty() {
        text.push(' ');
    }
    text.push_str(line);
}

/// A line's indentation (a tab counts four) and the rest of it.
fn split_indent(line: &str) -> (usize, &str) {
    let mut indent = 0;
    for (index, c) in line.char_indices() {
        match c {
            ' ' => indent += 1,
            '\t' => indent += 4,
            _ => return (indent, &line[index..]),
        }
    }
    (indent, "")
}

/// A `# `, `## ` or `### ` line. `# ` is a title only as the first non-blank line of the notes; a
/// later one, a `####` and more, or a `#` with no space after it are text.
fn heading(line: &str, first_content: bool) -> Option<Block> {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    let text = line[hashes..].strip_prefix(' ')?.trim();
    if text.is_empty() {
        return None;
    }
    let spans = inline(text);
    match hashes {
        1 if first_content => Some(Block::Title(spans)),
        2 => Some(Block::Heading2(spans)),
        3 => Some(Block::Heading3(spans)),
        _ => None,
    }
}

/// The marker of an item (`- `, `* ` or `1. `) and the text after it.
fn marker(line: &str) -> Option<(Option<u32>, &str)> {
    fn content(rest: &str) -> Option<&str> {
        let content = rest.trim();
        (!content.is_empty()).then_some(content)
    }
    for mark in ["- ", "* "] {
        if let Some(rest) = line.strip_prefix(mark) {
            return content(rest).map(|content| (None, content));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let rest = line[digits..].strip_prefix(". ")?;
        let ordinal = line[..digits].parse().ok()?;
        return content(rest).map(|content| (Some(ordinal), content));
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Inline
// ---------------------------------------------------------------------------------------------

/// How the text being read is drawn so far, and what it may still open.
#[derive(Clone, Default)]
struct Style {
    bold: bool,
    italic: bool,
    link: Option<String>,
    /// `**`, `*` and `_` may open emphasis (not inside one: it does not nest).
    emphasis: bool,
    /// `[` may open a link (not inside one).
    links: bool,
}

/// The spans of a line of text: `**bold**`, `*italic*`, `_italic_`, `` `code` ``,
/// `[text](https://…)` and the backslash escapes. A mark that does not close stays as written.
pub fn inline(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    read_inline(
        text,
        &Style {
            emphasis: true,
            links: true,
            ..Style::default()
        },
        &mut spans,
    );
    spans
}

fn push(spans: &mut Vec<Span>, text: &str, style: &Style, code: bool) {
    if text.is_empty() {
        return;
    }
    let span = Span {
        text: text.to_owned(),
        bold: style.bold,
        italic: style.italic,
        code,
        link: style.link.clone(),
    };
    match spans.last_mut() {
        Some(last) if last.same_style(&span) => last.text.push_str(text),
        _ => spans.push(span),
    }
}

fn read_inline(text: &str, style: &Style, spans: &mut Vec<Span>) {
    let mut plain = String::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().unwrap_or_default();
        let here = &text[at..];
        match c {
            '\\' => {
                let escaped = rest[1..].chars().next().filter(|c| "*`[_\\".contains(*c));
                if let Some(escaped) = escaped {
                    plain.push(escaped);
                    at += 1 + escaped.len_utf8();
                } else {
                    plain.push('\\');
                    at += 1;
                }
            }
            '`' => match code_end(here) {
                Some(end) => {
                    push(spans, &plain, style, false);
                    plain.clear();
                    push(spans, &here[1..end], style, true);
                    at += end + 1;
                }
                None => {
                    plain.push('`');
                    at += 1;
                }
            },
            '*' if style.emphasis && here.starts_with("**") => {
                match bold_end(here).filter(|&end| end > 2 && flanks(&here[2..end])) {
                    Some(end) => {
                        push(spans, &plain, style, false);
                        plain.clear();
                        let inner = Style {
                            bold: true,
                            emphasis: false,
                            ..style.clone()
                        };
                        read_inline(&here[2..end], &inner, spans);
                        at += end + 2;
                    }
                    None => {
                        plain.push_str("**");
                        at += 2;
                    }
                }
            }
            '*' | '_' if style.emphasis => {
                let after = &here[1..];
                let opens = !after.starts_with(c)
                    && after.chars().next().is_some_and(|n| !n.is_whitespace())
                    && (c == '*'
                        || !text[..at]
                            .chars()
                            .next_back()
                            .is_some_and(char::is_alphanumeric));
                match opens
                    .then(|| italic_end(after, c))
                    .flatten()
                    .filter(|&end| end > 0 && flanks(&after[..end]))
                {
                    Some(end) => {
                        push(spans, &plain, style, false);
                        plain.clear();
                        let inner = Style {
                            italic: true,
                            emphasis: false,
                            ..style.clone()
                        };
                        read_inline(&after[..end], &inner, spans);
                        at += end + 2;
                    }
                    None => {
                        plain.push(c);
                        at += 1;
                    }
                }
            }
            '[' if style.links => match link_at(here) {
                Some((label, url, len)) => {
                    push(spans, &plain, style, false);
                    plain.clear();
                    let target = safe_https_url(url).then(|| url.to_owned());
                    let label = if label.is_empty() { url } else { label };
                    let inner = Style {
                        link: target,
                        links: false,
                        ..style.clone()
                    };
                    read_inline(label, &inner, spans);
                    at += len;
                }
                None => {
                    plain.push('[');
                    at += 1;
                }
            },
            _ => {
                plain.push(c);
                at += c.len_utf8();
            }
        }
    }
    push(spans, &plain, style, false);
}

/// Whether some emphasised text neither starts nor ends with a space.
fn flanks(inner: &str) -> bool {
    !inner.starts_with(char::is_whitespace) && !inner.ends_with(char::is_whitespace)
}

/// The byte offset of the backtick that closes the code opened at the start of `text`.
fn code_end(text: &str) -> Option<usize> {
    let end = text[1..].find('`')? + 1;
    (end > 1).then_some(end)
}

/// Skips what a closing mark cannot sit in: a code span or an escaped character. The offset after
/// it, when `text` starts with one.
fn skip_literal(text: &str) -> Option<usize> {
    if let Some(after) = text.strip_prefix('\\') {
        let escaped = after.chars().next()?;
        return Some(1 + escaped.len_utf8());
    }
    if text.starts_with('`') {
        return code_end(text).map(|end| end + 1);
    }
    None
}

/// The offset of the `**` that closes the bold opened at the start of `text`.
fn bold_end(text: &str) -> Option<usize> {
    let mut at = 2;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(skip) = skip_literal(rest) {
            at += skip;
        } else if rest.starts_with("**") {
            return Some(at);
        } else {
            at += rest.chars().next()?.len_utf8();
        }
    }
    None
}

/// The offset, in `after` (the text past the opening mark), of the mark `delim` that closes an
/// italic. A `*` that belongs to a `**` does not close; a `_` inside a word does not either.
fn italic_end(after: &str, delim: char) -> Option<usize> {
    let mut at = 0;
    while at < after.len() {
        let rest = &after[at..];
        if let Some(skip) = skip_literal(rest) {
            at += skip;
            continue;
        }
        let c = rest.chars().next()?;
        if c == delim {
            let run = rest.chars().take_while(|&n| n == delim).count();
            let before = after[..at].chars().next_back();
            let following = rest[1..].chars().next();
            let closes = run == 1
                && before.is_some_and(|b| !b.is_whitespace())
                && (delim == '*' || !following.is_some_and(char::is_alphanumeric));
            if closes {
                return Some(at);
            }
            at += run * c.len_utf8();
        } else {
            at += c.len_utf8();
        }
    }
    None
}

/// The offset of the `)` that closes a link target, which may hold balanced parentheses.
fn closing_paren(target: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in target.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(at),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// A `[label](target)` at the start of `text`: the label, the target and the length of it all.
fn link_at(text: &str) -> Option<(&str, &str, usize)> {
    let mut at = 1;
    let close = loop {
        let rest = text.get(at..)?;
        if let Some(skip) = skip_literal(rest) {
            at += skip;
            continue;
        }
        let c = rest.chars().next()?;
        if c == ']' {
            break at;
        }
        at += c.len_utf8();
    };
    let target = text[close + 1..].strip_prefix('(')?;
    let end = closing_paren(target)?;
    let url = target[..end].trim();
    if url.contains(char::is_whitespace) {
        return None;
    }
    Some((&text[1..close], url, close + 2 + end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(block: &Block) -> String {
        match block {
            Block::CodeBlock(code) => code.clone(),
            other => plain_text(other.spans().unwrap_or_default()),
        }
    }

    fn bullet(level: u8, ordinal: Option<u32>, text: &str) -> Block {
        Block::Bullet {
            level,
            ordinal,
            spans: vec![Span::plain(text)],
        }
    }

    fn paragraph(text: &str) -> Block {
        Block::Paragraph(vec![Span::plain(text)])
    }

    #[test]
    fn the_blocks_of_the_subset() {
        let notes = "# gloof 1\n\nIntro\n\n## Dock\n\n### Fixes\n\n- one\n* two\n1. three\n\n```\ncode\n```\n";
        assert_eq!(
            parse(notes),
            [
                Block::Title(vec![Span::plain("gloof 1")]),
                paragraph("Intro"),
                Block::Heading2(vec![Span::plain("Dock")]),
                Block::Heading3(vec![Span::plain("Fixes")]),
                bullet(1, None, "one"),
                bullet(1, None, "two"),
                bullet(1, Some(1), "three"),
                Block::CodeBlock("code".into()),
            ]
        );
        assert!(parse("  \n\n").is_empty());
        assert!(parse("").is_empty());
    }

    #[test]
    fn soft_wrapped_lines_of_a_paragraph_are_joined_with_one_space() {
        assert_eq!(
            parse("first line\nsecond   line\n  third\n\nnext"),
            [
                paragraph("first line second   line third"),
                paragraph("next")
            ]
        );
    }

    #[test]
    fn indented_lines_extend_the_item_above() {
        let notes =
            "- **Your files.** The file is\n  `gloof.toml` (it was\n  `loof.toml`).\n- next";
        let blocks = parse(notes);
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            text_of(&blocks[0]),
            "Your files. The file is gloof.toml (it was loof.toml)."
        );
        assert_eq!(text_of(&blocks[1]), "next");
        // A numbered item takes its continuation too, with the same rules.
        assert_eq!(
            parse("1. one\n   more\n2. two"),
            [bullet(1, Some(1), "one more"), bullet(1, Some(2), "two")]
        );
    }

    #[test]
    fn a_line_that_is_not_indented_ends_the_item() {
        assert_eq!(
            parse("- item\nflush text"),
            [bullet(1, None, "item"), paragraph("flush text")]
        );
        // A blank line ends it too: the indented line after it is a paragraph.
        assert_eq!(
            parse("- item\n\n  apart"),
            [bullet(1, None, "item"), paragraph("apart")]
        );
    }

    #[test]
    fn a_bullet_nests_one_level() {
        let notes = "- parent\n  - child one\n    wrapped\n  - child two\n- next parent\n  1. ordered child";
        assert_eq!(
            parse(notes),
            [
                bullet(1, None, "parent"),
                bullet(2, None, "child one wrapped"),
                bullet(2, None, "child two"),
                bullet(1, None, "next parent"),
                bullet(2, Some(1), "ordered child"),
            ]
        );
        // A blank line between the parent and its child keeps the child nested.
        assert_eq!(
            parse("- parent\n\n  - child"),
            [bullet(1, None, "parent"), bullet(2, None, "child")]
        );
    }

    #[test]
    fn a_third_level_is_the_text_of_the_second() {
        assert_eq!(
            parse("- a\n  - b\n    - c"),
            [bullet(1, None, "a"), bullet(2, None, "b - c")]
        );
    }

    #[test]
    fn a_list_interrupts_a_paragraph_and_a_marker_needs_a_space() {
        assert_eq!(
            parse("Some text\n- item\n-1\n2026\n- \n1.5 seconds"),
            [
                paragraph("Some text"),
                bullet(1, None, "item"),
                paragraph("-1 2026 - 1.5 seconds"),
            ]
        );
    }

    #[test]
    fn numbered_items_keep_their_number() {
        assert_eq!(
            parse("3. three\n4. four\n10. ten"),
            [
                bullet(1, Some(3), "three"),
                bullet(1, Some(4), "four"),
                bullet(1, Some(10), "ten"),
            ]
        );
    }

    #[test]
    fn a_fenced_block_is_kept_as_written() {
        let notes =
            "Before\n```toml\n[bar]\n  thickness = 40\n\n# not a title\n- not a bullet\n```\nAfter";
        assert_eq!(
            parse(notes),
            [
                paragraph("Before"),
                Block::CodeBlock("[bar]\n  thickness = 40\n\n# not a title\n- not a bullet".into()),
                paragraph("After"),
            ]
        );
        // A fence that never closes holds the rest.
        assert_eq!(
            parse("```\nopen\nforever"),
            [Block::CodeBlock("open\nforever".into())]
        );
        assert_eq!(parse("```\n```"), [Block::CodeBlock(String::new())]);
    }

    #[test]
    fn only_the_first_non_blank_line_can_be_the_title() {
        assert!(matches!(parse("\n\n# gloof\ntext")[0], Block::Title(_)));
        let later = parse("text\n\n# not a title\n\n#nospace");
        assert_eq!(
            later,
            [
                paragraph("text"),
                paragraph("# not a title"),
                paragraph("#nospace")
            ]
        );
        // A second `#` after the title is text as well.
        assert_eq!(parse("# one\n# two")[1], paragraph("# two"));
        // Deeper titles are text.
        assert_eq!(parse("#### four"), [paragraph("#### four")]);
        assert_eq!(parse("## ")[..], [paragraph("##")]);
    }

    #[test]
    fn out_of_subset_constructs_are_plain_text() {
        assert_eq!(
            parse("> quoted\n| a | b |\n<b>html</b>"),
            [paragraph("> quoted | a | b | <b>html</b>")]
        );
    }

    #[test]
    fn inline_marks_become_styled_spans() {
        let spans = inline("a **bold** b *it* c _it2_ d `code` e");
        let styles: Vec<_> = spans
            .iter()
            .map(|s| (s.text.as_str(), s.bold, s.italic, s.code))
            .collect();
        assert_eq!(
            styles,
            [
                ("a ", false, false, false),
                ("bold", true, false, false),
                (" b ", false, false, false),
                ("it", false, true, false),
                (" c ", false, false, false),
                ("it2", false, true, false),
                (" d ", false, false, false),
                ("code", false, false, true),
                (" e", false, false, false),
            ]
        );
    }

    #[test]
    fn code_inside_bold_keeps_both_and_code_contains_no_formatting() {
        let spans = inline("**Files in `%APPDATA%\\gloof`.** and `a **b** *c* [d](https://x.y)`");
        assert_eq!(spans[0].text, "Files in ");
        assert!(spans[0].bold && !spans[0].code);
        assert_eq!(spans[1].text, "%APPDATA%\\gloof");
        assert!(spans[1].bold && spans[1].code);
        assert_eq!(spans[2].text, ".");
        assert!(spans[2].bold && !spans[2].code);
        let code = spans.last().unwrap();
        assert!(code.code && !code.bold && !code.italic && code.link.is_none());
        assert_eq!(code.text, "a **b** *c* [d](https://x.y)");
    }

    #[test]
    fn bold_and_italic_do_not_nest() {
        let spans = inline("**bold *star* bold**");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].text, "bold *star* bold");
        assert!(spans[0].bold && !spans[0].italic);
        let spans = inline("*it **bold** it*");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].text, "it **bold** it");
        assert!(spans[0].italic && !spans[0].bold);
    }

    #[test]
    fn unclosed_marks_stay_as_written() {
        for text in [
            "a **b",
            "a *b",
            "a `b",
            "a _b",
            "a [b",
            "a [b](",
            "a [b](https://x",
            "2 * 3 * 4",
            "snake_case_name",
            "** spaced **",
            "``",
        ] {
            let spans = inline(text);
            assert_eq!(plain_text(&spans), text, "{text}");
            assert!(
                spans
                    .iter()
                    .all(|s| !s.bold && !s.italic && !s.code && s.link.is_none()),
                "{text}"
            );
        }
        // The rest of the line still reads normally after a stray mark.
        let spans = inline("a ** b `c`");
        assert_eq!(plain_text(&spans), "a ** b c");
        assert!(spans.last().unwrap().code);
    }

    #[test]
    fn a_backslash_gives_the_character_itself() {
        let spans = inline(r"\*not italic\* \`not code\` \[not a link] \_x\_ back\\slash \q");
        assert_eq!(spans.len(), 1);
        assert_eq!(
            spans[0].text,
            r"*not italic* `not code` [not a link] _x_ back\slash \q"
        );
        // An escaped mark does not close anything.
        let spans = inline(r"**a\** b**");
        assert_eq!(spans[0].text, "a** b");
        assert!(spans[0].bold);
    }

    #[test]
    fn only_an_https_link_is_a_link() {
        let spans = inline("see [the guide](https://gloof.app/guide) now");
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[1].text, "the guide");
        assert_eq!(spans[1].link.as_deref(), Some("https://gloof.app/guide"));
        for url in [
            "http://gloof.app",
            "javascript:alert(1)",
            "javascript:(1)",
            "file:///c:/x",
            "ftp://x",
            "gloof.app",
            "https://",
            "",
        ] {
            let spans = inline(&format!("[label]({url}) after"));
            assert_eq!(plain_text(&spans), "label after", "{url}");
            assert!(spans.iter().all(|s| s.link.is_none()), "{url}");
        }
        // A link can be bold and hold code.
        let spans = inline("**[`gloof.toml`](https://gloof.app/c)**");
        assert_eq!(spans.len(), 1);
        assert!(spans[0].bold && spans[0].code);
        assert!(spans[0].link.is_some());
        // Whitespace in the target is not a link.
        assert_eq!(plain_text(&inline("[a](https://x y)")), "[a](https://x y)");
    }

    #[test]
    fn a_link_url_is_checked_the_same_way_at_the_click() {
        assert!(safe_https_url("https://gloof.app/a?b=c"));
        assert!(safe_https_url("HTTPS://gloof.app"));
        assert!(!safe_https_url("https://"));
        assert!(!safe_https_url("http://gloof.app"));
        assert!(!safe_https_url("https://a b"));
        assert!(!safe_https_url("javascript:https://x"));
        assert!(!safe_https_url("https://\u{1b}x"));
    }

    #[test]
    fn spans_with_the_same_style_merge_across_marks() {
        let spans = inline(r"a \* b");
        assert_eq!(spans, [Span::plain("a * b")]);
    }

    #[test]
    fn headings_carry_inline_marks() {
        let blocks = parse("## The `thickness` key");
        let Block::Heading2(spans) = &blocks[0] else {
            panic!("{blocks:?}");
        };
        assert_eq!(spans.len(), 3);
        assert!(spans[1].code);
    }

    #[test]
    fn a_long_text_is_cut_at_a_line() {
        let notes = (0..NOTES_MAX_BYTES / 4)
            .map(|index| format!("- item {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let blocks = parse(&notes);
        assert!(blocks.len() < NOTES_MAX_BYTES / 4);
        let Block::Bullet { spans, .. } = blocks.last().unwrap() else {
            panic!();
        };
        // The last line is whole.
        let last = plain_text(spans);
        assert!(notes.contains(&format!("- {last}")));
        assert!(notes.contains(&format!("- {last}\n")));
    }

    fn bullets(count: usize) -> Vec<Block> {
        (0..count)
            .map(|index| bullet(1, None, &format!("item {index}")))
            .collect()
    }

    #[test]
    fn the_preview_shows_twenty_blocks_without_the_title() {
        let mut blocks = vec![Block::Title(vec![Span::plain("gloof")])];
        blocks.extend(bullets(20));
        let all = preview(&blocks, false);
        assert_eq!((all.shown.len(), all.hidden, all.foldable), (20, 0, false));
        assert!(!matches!(all.shown[0], Block::Title(_)));

        blocks.extend(bullets(5));
        let cut = preview(&blocks, false);
        assert_eq!((cut.shown.len(), cut.hidden, cut.foldable), (20, 5, true));
        let full = preview(&blocks, true);
        assert_eq!(
            (full.shown.len(), full.hidden, full.foldable),
            (25, 0, true)
        );

        // Without a title, the first block counts.
        let untitled = bullets(21);
        assert_eq!(preview(&untitled, false).shown.len(), 20);
    }

    #[test]
    fn a_preview_does_not_end_on_an_empty_section() {
        let mut blocks = bullets(19);
        blocks.push(Block::Heading2(vec![Span::plain("Fixes")]));
        blocks.extend(bullets(3));
        let cut = preview(&blocks, false);
        assert_eq!(cut.shown.len(), 19);
        assert_eq!(cut.hidden, 4);
        assert_eq!(preview(&blocks, true).shown.len(), 23);
    }

    const ALPHA_6: &str = include_str!("../../../packaging/release-notes/0.1.0-alpha.6.md");
    const ALPHA_7: &str = include_str!("../../../packaging/release-notes/0.1.0-alpha.7.md");
    const ALPHA_8: &str = include_str!("../../../packaging/release-notes/0.1.0-alpha.8.md");

    fn count(blocks: &[Block], keep: impl Fn(&Block) -> bool) -> usize {
        blocks.iter().filter(|block| keep(block)).count()
    }

    #[test]
    fn the_real_notes_lose_no_block_and_show_no_raw_mark() {
        for (name, source) in [
            ("alpha.6", ALPHA_6),
            ("alpha.7", ALPHA_7),
            ("alpha.8", ALPHA_8),
        ] {
            let blocks = parse(source);
            assert!(matches!(blocks[0], Block::Title(_)), "{name}");
            // Every `## ` line is a section, every list line an item.
            let sections = source.lines().filter(|l| l.starts_with("## ")).count();
            assert_eq!(
                count(&blocks, |b| matches!(b, Block::Heading2(_))),
                sections,
                "{name}"
            );
            let items = source.lines().filter(|l| l.starts_with("- ")).count();
            assert_eq!(
                count(&blocks, |b| matches!(b, Block::Bullet { level: 1, .. })),
                items,
                "{name}"
            );
            for block in &blocks {
                let text = text_of(block);
                assert!(!text.contains("**"), "{name}: {text}");
                assert!(!text.contains('`'), "{name}: {text}");
                assert!(!text.contains("  "), "{name}: {text}");
                assert!(!text.contains('\n'), "{name}: {text}");
                // A single `*` could only be a leftover mark: these notes use none literally.
                assert!(!text.contains('*'), "{name}: {text}");
                if let Some(spans) = block.spans() {
                    assert!(spans.iter().all(|s| !s.text.is_empty()), "{name}");
                }
            }
            // All the text is kept: the words of the source are the words of the blocks.
            let words = |text: &str| {
                text.replace(['*', '`', '#'], "")
                    .split_whitespace()
                    .map(str::to_owned)
                    .filter(|word| word != "-")
                    .collect::<Vec<_>>()
            };
            let from_blocks = blocks.iter().map(text_of).collect::<Vec<_>>().join(" ");
            assert_eq!(words(&from_blocks), words(source), "{name}");
        }
    }

    #[test]
    fn alpha_8_reads_as_sections_and_wrapped_items() {
        let blocks = parse(ALPHA_8);
        assert_eq!(count(&blocks, |b| matches!(b, Block::Heading2(_))), 4);
        assert_eq!(count(&blocks, |b| matches!(b, Block::Bullet { .. })), 11);
        // The first bullet is one item, bold lead, code inside it, wrapped over three lines.
        let first = blocks
            .iter()
            .find_map(|block| match block {
                Block::Bullet { spans, .. } => Some(spans),
                _ => None,
            })
            .unwrap();
        assert!(first[0].bold && first[0].text.starts_with("Your files now live in "));
        assert!(first.iter().any(|s| s.code && s.text == "%APPDATA%\\gloof"));
        assert!(plain_text(first).ends_with("Bars, Docks, pinned applications, Theme and notification-area icons stay exactly as they were."));
        // *Restore original preset* is an italic span.
        assert!(
            blocks
                .iter()
                .any(|block| block.spans().is_some_and(|spans| {
                    spans
                        .iter()
                        .any(|s| s.italic && s.text == "Restore original preset")
                }))
        );
        // Sixteen blocks without the title: no "Show all".
        let shown = preview(&blocks, false);
        assert!(!shown.foldable, "{} blocks", shown.shown.len());
    }

    #[test]
    fn alpha_6_is_long_enough_to_fold() {
        let blocks = parse(ALPHA_6);
        let shown = preview(&blocks, false);
        assert!(shown.foldable && shown.hidden > 0);
        assert_eq!(preview(&blocks, true).shown.len(), blocks.len() - 1);
    }
}
