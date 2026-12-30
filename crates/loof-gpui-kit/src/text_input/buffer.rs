//! Buffer of a one-line text field: content, selection, IME composition. Without GPUI, hence tested
//! separately; `TextInput` is only its view.
//!
//! Buffer positions are UTF-8 byte offsets on character boundaries. The
//! ranges that GPUI exchanges with the IME (`EntityInputHandler`) are in UTF-16 units: the
//! `*_utf16` methods convert them. Movements go by grapheme cluster (a composed
//! emoji, a decomposed accented letter count as one) or by word (Ctrl).
//!
//! The same buffer serves the multi-line notes area ([`TextBuffer::with_multiline`]): line
//! breaks are content (`\n`), and an optional undo history ([`TextBuffer::with_history`]) undoes and
//! redoes the edits, a run of typing or of backspaces counting as one step.

use std::collections::VecDeque;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// Most undo steps kept; the oldest go first.
const HISTORY_STEPS: usize = 200;
/// Most bytes of text the undo steps hold together (each step keeps the text it replaces).
const HISTORY_BYTES: usize = 8 * 1024 * 1024;
/// A tab pasted into a multi-line buffer becomes this many spaces (a typed Tab moves the focus).
const TAB_SPACES: &str = "    ";

/// Content, selection and composition range of a one-line field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextBuffer {
    content: String,
    /// Selection, increasing bounds; empty = cursor.
    selection: Range<usize>,
    /// The active end (the one Shift moves) is the start of the selection.
    reversed: bool,
    /// Text being composed by the IME, subject to `replace_and_mark`.
    marked: Option<Range<usize>>,
    /// Maximum number of characters (Unicode values) of the committed text.
    max_chars: Option<usize>,
    /// Most UTF-8 bytes of the content (a notes area written to disk).
    max_bytes: Option<usize>,
    /// Line breaks are content (notes area); otherwise they become spaces.
    multiline: bool,
    /// Undo and redo; `None`: the field undoes nothing.
    history: Option<History>,
}

/// The kind of an edit, to group those that follow one another: a run of typing or of backspaces
/// is undone at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    /// One character or more typed at the cursor, without a selection.
    Typing,
    Backspace,
    Delete,
    /// Paste, cut, line break, replacing a selection, clearing: a step of its own.
    Other,
}

/// The state before an edit: what restores it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    content: String,
    selection: Range<usize>,
    reversed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct History {
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
    /// Last groupable edit and the cursor it left: the next edit of the same kind, there, extends
    /// the step.
    last: Option<(EditKind, usize)>,
}

impl History {
    fn bytes(&self) -> usize {
        self.undo
            .iter()
            .chain(self.redo.iter())
            .map(|snapshot| snapshot.content.len())
            .sum()
    }

    fn push_undo(&mut self, snapshot: Snapshot) {
        self.undo.push_back(snapshot);
        while self.undo.len() > HISTORY_STEPS
            || (self.undo.len() > 1 && self.bytes() > HISTORY_BYTES)
        {
            self.undo.pop_front();
        }
    }
}

impl TextBuffer {
    /// Buffer containing `text`, cursor at the end.
    pub fn new(text: &str) -> Self {
        let content = sanitize(text);
        let end = content.len();
        Self {
            content,
            selection: end..end,
            ..Self::default()
        }
    }

    pub fn with_max_chars(mut self, max_chars: Option<usize>) -> Self {
        self.max_chars = max_chars;
        self
    }

    pub fn set_max_chars(&mut self, max_chars: Option<usize>) {
        self.max_chars = max_chars;
    }

    /// Limits the content to `max_bytes` UTF-8 bytes: a longer text is cut on a character
    /// boundary.
    pub fn with_max_bytes(mut self, max_bytes: Option<usize>) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Keeps line breaks (`\n`); a tab becomes four spaces, the other control characters
    /// disappear. Without it, a line break becomes a space.
    pub fn with_multiline(mut self, multiline: bool) -> Self {
        self.multiline = multiline;
        self
    }

    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    /// Turns undo (Ctrl+Z) and redo on.
    pub fn with_history(mut self) -> Self {
        self.history = Some(History::default());
        self
    }

    /// The text as the buffer accepts it (see [`TextBuffer::with_multiline`]).
    fn sanitized(&self, text: &str) -> String {
        if self.multiline {
            sanitize_multiline(text)
        } else {
            sanitize(text)
        }
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn is_reversed(&self) -> bool {
        self.reversed
    }

    /// Active end of the selection: where the cursor is drawn.
    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    /// Replaces the whole content (value imposed from outside): cursor at the end, no more
    /// composition.
    pub fn set_text(&mut self, text: &str) {
        self.content = self.sanitized(text);
        // The byte limit holds for a loaded value too.
        if let Some(max) = self.max_bytes
            && self.content.len() > max
        {
            self.content.truncate(floor_boundary(&self.content, max));
        }
        let end = self.content.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
        // A value imposed from outside is a new start: nothing to undo back into.
        if let Some(history) = &mut self.history {
            *history = History::default();
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        (!self.selection.is_empty()).then(|| &self.content[self.selection.clone()])
    }

    // --- Movements ------------------------------------------------------------------------

    /// Places the cursor at `offset`; with `extend`, extends the selection from its anchor.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        let offset = self.clamp(offset);
        if !extend {
            self.selection = offset..offset;
            self.reversed = false;
            return;
        }
        let anchor = if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        if offset < anchor {
            self.selection = offset..anchor;
            self.reversed = true;
        } else {
            self.selection = anchor..offset;
            self.reversed = false;
        }
    }

    /// Left arrow: without Shift, a selection folds back to its start; otherwise the cursor moves
    /// back by one cluster (by one word with `by_word`).
    pub fn move_left(&mut self, extend: bool, by_word: bool) {
        if !extend && !self.selection.is_empty() {
            let start = self.selection.start;
            self.move_to(start, false);
            return;
        }
        let target = if by_word {
            self.previous_word(self.cursor())
        } else {
            self.previous_boundary(self.cursor())
        };
        self.move_to(target, extend);
    }

    pub fn move_right(&mut self, extend: bool, by_word: bool) {
        if !extend && !self.selection.is_empty() {
            let end = self.selection.end;
            self.move_to(end, false);
            return;
        }
        let target = if by_word {
            self.next_word(self.cursor())
        } else {
            self.next_boundary(self.cursor())
        };
        self.move_to(target, extend);
    }

    pub fn move_home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn move_end(&mut self, extend: bool) {
        self.move_to(self.content.len(), extend);
    }

    pub fn select_all(&mut self) {
        self.selection = 0..self.content.len();
        self.reversed = false;
    }

    /// Selects the "word" (Unicode segment) around `offset`: double-click.
    pub fn select_word_at(&mut self, offset: usize) {
        let offset = self.clamp(offset);
        let range = self
            .content
            .split_word_bound_indices()
            .map(|(start, segment)| start..start + segment.len())
            .find(|range| range.contains(&offset))
            .or_else(|| {
                // At the end of the text: the last segment.
                self.content
                    .split_word_bound_indices()
                    .next_back()
                    .map(|(start, segment)| start..start + segment.len())
            })
            .unwrap_or(0..0);
        self.selection = range;
        self.reversed = false;
    }

    // --- Editing ---------------------------------------------------------------------------

    /// Keyboard typing or paste: replaces the selection (or the composition in progress).
    /// Returns true if the content changed.
    pub fn insert(&mut self, text: &str) -> bool {
        let before = self.content.clone();
        self.replace_text_in_range(None, text);
        self.content != before
    }

    /// Backspace: deletes the selection, otherwise the previous cluster (or word).
    pub fn delete_backward(&mut self, by_word: bool) -> bool {
        let kind = if self.selection.is_empty() && !by_word {
            EditKind::Backspace
        } else {
            EditKind::Other
        };
        self.delete_with(kind, |buffer| {
            if buffer.selection.is_empty() {
                let target = if by_word {
                    buffer.previous_word(buffer.cursor())
                } else {
                    buffer.previous_boundary(buffer.cursor())
                };
                buffer.selection = target..buffer.selection.end;
                buffer.reversed = false;
            }
        })
    }

    /// Delete: deletes the selection, otherwise the next cluster (or word).
    pub fn delete_forward(&mut self, by_word: bool) -> bool {
        let kind = if self.selection.is_empty() && !by_word {
            EditKind::Delete
        } else {
            EditKind::Other
        };
        self.delete_with(kind, |buffer| {
            if buffer.selection.is_empty() {
                let target = if by_word {
                    buffer.next_word(buffer.cursor())
                } else {
                    buffer.next_boundary(buffer.cursor())
                };
                buffer.selection = buffer.selection.start..target;
                buffer.reversed = false;
            }
        })
    }

    /// Cut: returns the selected text and deletes it.
    pub fn cut(&mut self) -> Option<String> {
        let text = self.selected_text()?.to_owned();
        self.edit(EditKind::Other, |buffer| {
            buffer.delete_selection();
        });
        Some(text)
    }

    /// Empties the content as one undo step; true if there was text.
    pub fn clear(&mut self) -> bool {
        if self.content.is_empty() {
            return false;
        }
        self.edit(EditKind::Other, |buffer| {
            buffer.content.clear();
            buffer.selection = 0..0;
            buffer.reversed = false;
            buffer.marked = None;
        });
        true
    }

    /// Appends `line` at the end, on a line of its own: a line break first if the text does not end
    /// with one, another after. One undo step; the selection stays, except a cursor that was at the
    /// end, which follows. False (nothing is added) if the line is empty or no longer fits the
    /// limits.
    pub fn append_line(&mut self, line: &str) -> bool {
        let line = self.sanitized(line);
        let line = line.trim_end_matches('\n');
        if line.is_empty() || self.is_composing() {
            return false;
        }
        let mut added = String::new();
        if !self.content.is_empty() && !self.content.ends_with('\n') {
            added.push('\n');
        }
        added.push_str(line);
        added.push('\n');
        let end = self.content.len();
        if self.limited(added.clone(), &(end..end)).len() != added.len() {
            return false;
        }
        let follows = self.selection == (end..end);
        self.edit(EditKind::Other, |buffer| {
            buffer.content.push_str(&added);
            if follows {
                let end = buffer.content.len();
                buffer.selection = end..end;
            }
        });
        true
    }

    /// Undoes the last step; true if something was undone.
    pub fn undo(&mut self) -> bool {
        self.step_history(true)
    }

    /// Redoes the last undone step.
    pub fn redo(&mut self) -> bool {
        self.step_history(false)
    }

    pub fn can_undo(&self) -> bool {
        self.history
            .as_ref()
            .is_some_and(|history| !history.undo.is_empty())
    }

    pub fn can_redo(&self) -> bool {
        self.history
            .as_ref()
            .is_some_and(|history| !history.redo.is_empty())
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            content: self.content.clone(),
            selection: self.selection.clone(),
            reversed: self.reversed,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.content = snapshot.content;
        self.selection = snapshot.selection;
        self.reversed = snapshot.reversed;
        self.marked = None;
    }

    fn step_history(&mut self, undo: bool) -> bool {
        let Some(mut history) = self.history.take() else {
            return false;
        };
        let target = if undo {
            history.undo.pop_back()
        } else {
            history.redo.pop()
        };
        let moved = target.is_some();
        if let Some(target) = target {
            let current = self.snapshot();
            if undo {
                history.redo.push(current);
            } else {
                history.push_undo(current);
            }
            self.restore(target);
        }
        history.last = None;
        self.history = Some(history);
        moved
    }

    /// Runs an edit as one undo step, or as the continuation of the previous one.
    fn edit(&mut self, kind: EditKind, change: impl FnOnce(&mut Self)) {
        let Some(history) = &self.history else {
            change(self);
            return;
        };
        let continues = kind != EditKind::Other
            && self.selection.is_empty()
            && history.last == Some((kind, self.cursor()));
        let before = self.snapshot();
        change(self);
        let cursor = self.cursor();
        let Some(history) = &mut self.history else {
            return;
        };
        if before.content == self.content {
            // Nothing changed (a limit, an empty replacement): no step, and the group goes on.
            return;
        }
        if !continues {
            history.push_undo(before);
        }
        history.redo.clear();
        history.last = (kind != EditKind::Other).then_some((kind, cursor));
    }

    /// A backspace or Delete: `select` prepares the selection to erase, then the edit follows.
    fn delete_with(&mut self, kind: EditKind, select: impl FnOnce(&mut Self)) -> bool {
        let before = self.content.len();
        self.edit(kind, |buffer| {
            select(buffer);
            buffer.delete_selection();
        });
        self.content.len() != before
    }

    /// A composition that ended on its original text leaves no step behind.
    fn drop_unchanged_step(&mut self) {
        if self.marked.is_some() {
            return;
        }
        if let Some(history) = &mut self.history
            && history
                .undo
                .back()
                .is_some_and(|snapshot| snapshot.content == self.content)
        {
            history.undo.pop_back();
        }
    }

    fn delete_selection(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let range = self.selection.clone();
        self.content.replace_range(range.clone(), "");
        self.selection = range.start..range.start;
        self.reversed = false;
        self.marked = None;
        true
    }

    // --- IME bridge (UTF-16 ranges) ---------------------------------------------------------

    pub fn selection_utf16(&self) -> Range<usize> {
        self.range_to_utf16(&self.selection)
    }

    pub fn marked_utf16(&self) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    /// The IME's `text_for_range`: the text of the range (clamped to the content) and the range
    /// actually served.
    pub fn text_for_range_utf16(&self, range: Range<usize>) -> (String, Range<usize>) {
        let range = self.range_from_utf16(&range);
        (
            self.content[range.clone()].to_owned(),
            self.range_to_utf16(&range),
        )
    }

    /// The IME's `replace_text_in_range`: committing a text. The default range is the
    /// composition in progress, otherwise the selection. The committed text respects `max_chars`.
    pub fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, text: &str) {
        let composing = self.marked.is_some();
        let range = self.target_range(range_utf16);
        let text = self.limited(self.sanitized(text), &range);
        // The commit of a composition belongs to the step that began it.
        let kind = if composing {
            None
        } else if range.is_empty() && text.graphemes(true).take(2).count() == 1 && text != "\n" {
            // One character at a time is typing; anything longer is a paste, a step of its own.
            Some(EditKind::Typing)
        } else {
            Some(EditKind::Other)
        };
        let apply = |buffer: &mut Self| {
            buffer.content.replace_range(range.clone(), &text);
            let end = range.start + text.len();
            buffer.selection = end..end;
            buffer.reversed = false;
            buffer.marked = None;
        };
        match kind {
            Some(kind) => self.edit(kind, apply),
            None => apply(self),
        }
    }

    /// The IME's `replace_and_mark_text_in_range`: composition text, underlined until it is
    /// committed. `new_selected_utf16` is relative to the start of `text` (position of the IME's
    /// cursor in its composition string); by default, the cursor follows the text.
    pub fn replace_and_mark(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_utf16: Option<Range<usize>>,
    ) {
        let composing = self.marked.is_some();
        let range = self.target_range(range_utf16);
        let text = self.sanitized(text);
        let apply = |buffer: &mut Self| {
            buffer.content.replace_range(range.clone(), &text);
            let end = range.start + text.len();
            buffer.marked = (!text.is_empty()).then_some(range.start..end);
            buffer.selection = match new_selected_utf16 {
                Some(relative) => {
                    let start = offset_from_utf16(&text, relative.start);
                    let stop = offset_from_utf16(&text, relative.end.max(relative.start));
                    range.start + start..range.start + stop
                }
                None => end..end,
            };
            buffer.reversed = false;
        };
        // The first mark of a composition opens its step; the next ones, and the commit, join it.
        if composing {
            apply(self);
            self.drop_unchanged_step();
        } else {
            self.edit(EditKind::Other, apply);
        }
    }

    /// The IME's `unmark_text`: the composition becomes ordinary text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let start = offset_from_utf16(&self.content, range.start);
        let end = offset_from_utf16(&self.content, range.end.max(range.start));
        start..end
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        offset_to_utf16(&self.content, range.start)..offset_to_utf16(&self.content, range.end)
    }

    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        offset_to_utf16(&self.content, offset)
    }

    // --- Boundaries ------------------------------------------------------------------------

    /// Previous cluster: the greatest boundary strictly before `offset`.
    pub fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    pub fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.content.len())
    }

    /// Start of the previous word (Windows' Ctrl+Left behavior): skips the preceding whitespace,
    /// then goes back to the start of the segment (word or punctuation) encountered.
    pub fn previous_word(&self, offset: usize) -> usize {
        self.content
            .split_word_bound_indices()
            .rev()
            .find(|(start, segment)| *start < offset && !is_blank(segment))
            .map_or(0, |(start, _)| start)
    }

    /// Start of the next word (Ctrl+Right): finishes the current segment, then skips whitespace.
    pub fn next_word(&self, offset: usize) -> usize {
        let mut position = offset;
        for (start, segment) in self.content.split_word_bound_indices() {
            let end = start + segment.len();
            if end <= offset {
                continue;
            }
            if is_blank(segment) || start <= offset {
                // The starting segment (word or punctuation) and the whitespace that follows are
                // crossed.
                position = end;
            } else {
                // First visible segment after them: the start of the next word.
                return start;
            }
        }
        position.min(self.content.len())
    }

    // --- Internal --------------------------------------------------------------------------

    /// Range targeted by an IME replacement: the one given, otherwise the composition, otherwise
    /// the selection. Always on character boundaries and within the content.
    fn target_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        let range = range_utf16
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let start = self.clamp(range.start);
        let end = self.clamp(range.end).max(start);
        start..end
    }

    /// Truncates `text` so that the content, once `range` is replaced, fits within `max_chars`
    /// and `max_bytes`.
    fn limited(&self, mut text: String, range: &Range<usize>) -> String {
        if let Some(max) = self.max_chars {
            let kept = self.content[..range.start].chars().count()
                + self.content[range.end..].chars().count();
            let room = max.saturating_sub(kept);
            if text.chars().count() > room {
                text = text.chars().take(room).collect();
            }
        }
        if let Some(max) = self.max_bytes {
            let kept = self.content.len() - (range.end - range.start);
            let room = max.saturating_sub(kept);
            if text.len() > room {
                text.truncate(floor_boundary(&text, room));
            }
        }
        text
    }

    fn clamp(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.content.len());
        while !self.content.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }
}

/// A single line: line endings and tabs become spaces (`\r\n` as a single one),
/// the other control characters disappear.
pub fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Like [`sanitize`] for a buffer that keeps its lines: `\r\n` and `\r` become `\n`, a tab becomes
/// four spaces, the other control characters disappear.
pub fn sanitize_multiline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' => out.push('\n'),
            '\t' => out.push_str(TAB_SPACES),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The largest character boundary of `text` at or below `index`.
fn floor_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn is_blank(segment: &str) -> bool {
    segment.chars().all(char::is_whitespace)
}

/// Byte offset corresponding to a UTF-16 offset; an offset in the middle of a surrogate
/// pair is rounded to the next character.
pub fn offset_from_utf16(text: &str, offset: usize) -> usize {
    let mut utf8 = 0;
    let mut utf16 = 0;
    for c in text.chars() {
        if utf16 >= offset {
            break;
        }
        utf16 += c.len_utf16();
        utf8 += c.len_utf8();
    }
    utf8
}

/// UTF-16 offset corresponding to a byte offset.
pub fn offset_to_utf16(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    let mut utf8 = 0;
    for c in text.chars() {
        if utf8 >= offset {
            break;
        }
        utf8 += c.len_utf8();
        utf16 += c.len_utf16();
    }
    utf16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(text: &str, selection: Range<usize>) -> TextBuffer {
        let mut buffer = TextBuffer::new(text);
        buffer.selection = selection;
        buffer
    }

    #[test]
    fn typing_replaces_the_selection_and_moves_the_cursor() {
        let mut b = buffer("hello world", 6..11);
        assert!(b.insert("there"));
        assert_eq!(b.content(), "hello there");
        assert_eq!(b.selection(), 11..11);
        assert!(b.insert("!"));
        assert_eq!(b.content(), "hello there!");
        assert!(!b.insert(""));
    }

    #[test]
    fn newlines_and_controls_never_enter_a_single_line_field() {
        let mut b = TextBuffer::new("");
        b.insert("a\r\nb\nc\td\u{7}e");
        assert_eq!(b.content(), "a b c de");
    }

    #[test]
    fn the_limit_counts_characters_not_bytes() {
        let mut b = TextBuffer::new("").with_max_chars(Some(4));
        b.insert("あいうえお");
        assert_eq!(b.content(), "あいうえ");
        b.move_to("あ".len(), false);
        // Full: one more input is ignored, replacing the selection frees room.
        assert!(!b.insert("x"));
        b.move_to(0, false);
        b.move_to("あい".len(), true);
        // Two characters freed by the selection: "xyz" is truncated to "xy".
        assert!(b.insert("xyz"));
        assert_eq!(b.content(), "xyうえ");
    }

    #[test]
    fn arrows_move_by_grapheme_and_collapse_a_selection() {
        // A decomposed "é" (e + accent) and a flag (two regional indicators): a single step.
        let text = "ae\u{301}🇫🇷z";
        let mut b = TextBuffer::new(text);
        b.move_left(false, false);
        assert_eq!(b.cursor(), text.len() - 1);
        b.move_left(false, false);
        assert_eq!(b.cursor(), "ae\u{301}".len());
        b.move_left(false, false);
        assert_eq!(b.cursor(), 1);
        b.move_right(false, false);
        assert_eq!(b.cursor(), "ae\u{301}".len());

        let mut b = buffer("abcdef", 2..4);
        b.move_left(false, false);
        assert_eq!(b.selection(), 2..2);
        let mut b = buffer("abcdef", 2..4);
        b.move_right(false, false);
        assert_eq!(b.selection(), 4..4);
    }

    #[test]
    fn shift_arrows_grow_and_shrink_the_selection_around_its_anchor() {
        let mut b = buffer("abcdef", 3..3);
        b.move_right(true, false);
        b.move_right(true, false);
        assert_eq!((b.selection(), b.is_reversed()), (3..5, false));
        b.move_left(true, false);
        b.move_left(true, false);
        b.move_left(true, false);
        assert_eq!((b.selection(), b.is_reversed()), (2..3, true));
        assert_eq!(b.cursor(), 2);
        b.move_right(true, false);
        assert_eq!((b.selection(), b.is_reversed()), (3..3, false));
    }

    #[test]
    fn home_end_and_select_all() {
        let mut b = buffer("abc def", 3..3);
        b.move_home(true);
        assert_eq!((b.selection(), b.is_reversed()), (0..3, true));
        b.move_end(false);
        assert_eq!(b.selection(), 7..7);
        b.move_home(false);
        assert_eq!(b.selection(), 0..0);
        b.select_all();
        assert_eq!(b.selection(), 0..7);
        assert_eq!(b.selected_text(), Some("abc def"));
    }

    #[test]
    fn ctrl_arrows_jump_over_words_like_windows() {
        let mut b = TextBuffer::new("foo  bar, baz");
        // End -> start of each word toward the left.
        let mut stops = Vec::new();
        for _ in 0..5 {
            b.move_left(false, true);
            stops.push(b.cursor());
        }
        assert_eq!(stops, [10, 8, 5, 0, 0]);
        // Start -> start of the next word toward the right, then the end.
        let mut stops = Vec::new();
        for _ in 0..5 {
            b.move_right(false, true);
            stops.push(b.cursor());
        }
        assert_eq!(stops, [5, 8, 10, 13, 13]);
        // From the middle of a word.
        b.move_to(1, false);
        b.move_right(false, true);
        assert_eq!(b.cursor(), 5);
        b.move_to(7, false);
        b.move_left(false, true);
        assert_eq!(b.cursor(), 5);
    }

    #[test]
    fn deleting_by_grapheme_and_by_word() {
        let mut b = TextBuffer::new("ae\u{301}");
        assert!(b.delete_backward(false));
        assert_eq!(b.content(), "a");

        let mut b = buffer("foo bar baz", 11..11);
        assert!(b.delete_backward(true));
        assert_eq!(b.content(), "foo bar ");
        let mut b = buffer("foo bar baz", 4..4);
        assert!(b.delete_forward(true));
        assert_eq!(b.content(), "foo baz");
        assert_eq!(b.cursor(), 4);

        let mut b = buffer("abc", 0..0);
        assert!(!b.delete_backward(false));
        let mut b = buffer("abc", 3..3);
        assert!(!b.delete_forward(false));
        let mut b = buffer("abcdef", 1..3);
        assert!(b.delete_forward(false));
        assert_eq!(b.content(), "adef");
    }

    #[test]
    fn cut_returns_the_selection_and_removes_it() {
        let mut b = buffer("abcdef", 1..4);
        assert_eq!(b.cut().as_deref(), Some("bcd"));
        assert_eq!(b.content(), "aef");
        assert_eq!(b.cut(), None);
    }

    #[test]
    fn double_click_selects_the_word_under_the_pointer() {
        let mut b = TextBuffer::new("alpha beta");
        b.select_word_at(7);
        assert_eq!(b.selected_text(), Some("beta"));
        b.select_word_at(10);
        assert_eq!(b.selected_text(), Some("beta"));
        b.select_word_at(2);
        assert_eq!(b.selected_text(), Some("alpha"));
    }

    #[test]
    fn utf16_ranges_follow_surrogate_pairs() {
        // 🙂 = 4 bytes, 2 UTF-16 units; あ = 3 bytes, 1 unit.
        let b = TextBuffer::new("a🙂あ");
        assert_eq!(b.range_to_utf16(&(0..8)), 0..4);
        assert_eq!(b.range_from_utf16(&(1..3)), 1..5);
        assert_eq!(b.offset_to_utf16(5), 3);
        // In the middle of a pair: rounded to the next character.
        assert_eq!(b.range_from_utf16(&(2..4)), 5..8);
        let (text, actual) = b.text_for_range_utf16(1..99);
        assert_eq!(text, "🙂あ");
        assert_eq!(actual, 1..4);
    }

    /// Scenario of a Japanese input: "kyou" → きょう, conversion to 今日, commit. The
    /// calls are those GPUI makes on Windows for `WM_IME_COMPOSITION`.
    #[test]
    fn a_japanese_composition_is_marked_then_committed() {
        let mut b = TextBuffer::new("ab");
        b.move_to(1, false);
        // First keystroke: composition text, IME cursor at the end of the string.
        b.replace_and_mark(None, "k", Some(1..1));
        assert_eq!(b.content(), "akb");
        assert_eq!(b.marked(), Some(1..2));
        assert_eq!(b.selection(), 2..2);
        // The IME replaces its composition string at each change.
        b.replace_and_mark(None, "きょう", Some(3..3));
        assert_eq!(b.content(), "aきょうb");
        assert_eq!(b.marked(), Some(1.."aきょう".len()));
        assert_eq!(b.marked_utf16(), Some(1..4));
        assert_eq!(b.selection_utf16(), 4..4);
        // IME cursor in the middle of the composition.
        b.replace_and_mark(None, "きょう", Some(1..1));
        assert_eq!(b.selection(), 1 + "き".len()..1 + "き".len());
        // Conversion then commit (`GCS_RESULTSTR`).
        b.replace_and_mark(None, "今日", Some(2..2));
        b.replace_text_in_range(None, "今日");
        assert_eq!(b.content(), "a今日b");
        assert_eq!(b.marked(), None);
        assert_eq!(b.selection(), "a今日".len().."a今日".len());
    }

    #[test]
    fn cancelling_a_composition_removes_the_marked_text() {
        let mut b = TextBuffer::new("ab");
        b.move_to(1, false);
        b.replace_and_mark(None, "か", Some(1..1));
        assert_eq!(b.content(), "aかb");
        // `lparam == 0` on the Windows side: empty text on the composition.
        b.replace_text_in_range(None, "");
        assert_eq!(b.content(), "ab");
        assert_eq!(b.marked(), None);
        assert_eq!(b.selection(), 1..1);
        // Marking an empty text also clears the mark.
        b.replace_and_mark(None, "か", None);
        b.replace_and_mark(None, "", None);
        assert_eq!(b.content(), "ab");
        assert!(!b.is_composing());
    }

    #[test]
    fn a_composition_replaces_the_selection_it_starts_on() {
        let mut b = buffer("abcdef", 2..4);
        b.replace_and_mark(None, "ㅎ", Some(1..1));
        assert_eq!(b.content(), "abㅎef");
        assert_eq!(b.marked(), Some(2..5));
        // The jamo grows into a syllable: same composition range.
        b.replace_and_mark(None, "하", Some(1..1));
        b.replace_and_mark(None, "한", Some(1..1));
        assert_eq!(b.content(), "ab한ef");
        b.replace_text_in_range(None, "한");
        assert_eq!(b.content(), "ab한ef");
        assert_eq!(b.cursor(), "ab한".len());
    }

    #[test]
    fn an_emoji_from_the_panel_is_a_plain_replacement() {
        let mut b = TextBuffer::new("hi ");
        b.replace_text_in_range(None, "🙂");
        assert_eq!(b.content(), "hi 🙂");
        assert_eq!(b.selection_utf16(), 5..5);
        // The cursor of an empty field stays usable.
        let mut empty = TextBuffer::new("");
        empty.replace_text_in_range(Some(0..0), "😀");
        assert_eq!(empty.content(), "😀");
    }

    #[test]
    fn explicit_ranges_from_the_ime_win_over_the_composition() {
        let mut b = TextBuffer::new("abcdef");
        b.replace_text_in_range(Some(1..3), "XY");
        assert_eq!(b.content(), "aXYdef");
        // Range outside the content: clamped.
        b.replace_text_in_range(Some(5..99), "!");
        assert_eq!(b.content(), "aXYde!");
    }

    #[test]
    fn set_text_resets_everything() {
        let mut b = TextBuffer::new("abc");
        b.replace_and_mark(None, "あ", None);
        b.set_text("x\ny");
        assert_eq!(b.content(), "x y");
        assert_eq!(b.selection(), 3..3);
        assert!(!b.is_composing());
    }

    // --- Notes area: lines, limits, undo ----------------------------------------------------

    fn notes() -> TextBuffer {
        TextBuffer::new("").with_multiline(true).with_history()
    }

    fn type_text(buffer: &mut TextBuffer, text: &str) {
        for c in text.chars() {
            buffer.insert(&c.to_string());
        }
    }

    #[test]
    fn a_multi_line_buffer_keeps_its_lines() {
        let mut b = TextBuffer::new("").with_multiline(true);
        b.insert("a\r\nb\rc\nd\te\u{7}f");
        assert_eq!(b.content(), "a\nb\nc\nd    ef");
        // The single-line buffer still folds them.
        let mut single = TextBuffer::new("");
        single.insert("a\nb");
        assert_eq!(single.content(), "a b");
        // And a loaded value takes the same shape.
        b.set_text("x\r\ny");
        assert_eq!(b.content(), "x\ny");
    }

    #[test]
    fn the_byte_limit_cuts_on_a_character_boundary() {
        let mut b = TextBuffer::new("").with_max_bytes(Some(7));
        b.insert("aあいう");
        // 1 + 3 + 3 bytes fit, the third kana does not.
        assert_eq!(b.content(), "aあい");
        assert!(!b.insert("x"));
        let mut loaded = TextBuffer::new("").with_max_bytes(Some(4));
        loaded.set_text("aあい");
        assert_eq!(loaded.content(), "aあ");
    }

    #[test]
    fn undo_restores_the_text_and_the_selection() {
        let mut b = notes();
        b.set_text("hello world");
        b.move_to(0, false);
        b.move_to(5, true);
        assert!(b.insert("bye"));
        assert_eq!(b.content(), "bye world");
        assert!(b.undo());
        assert_eq!(b.content(), "hello world");
        assert_eq!((b.selection(), b.is_reversed()), (0..5, false));
        assert!(b.redo());
        assert_eq!(b.content(), "bye world");
        assert_eq!(b.selection(), 3..3);
        assert!(!b.redo());
    }

    #[test]
    fn a_run_of_typing_is_one_step() {
        let mut b = notes();
        type_text(&mut b, "hello");
        assert!(b.undo());
        assert_eq!(b.content(), "");
        assert!(!b.undo());
        assert!(b.redo());
        assert_eq!(b.content(), "hello");
    }

    #[test]
    fn moving_the_cursor_starts_a_new_typing_step() {
        let mut b = notes();
        type_text(&mut b, "ab");
        b.move_left(false, false);
        type_text(&mut b, "X");
        assert_eq!(b.content(), "aXb");
        assert!(b.undo());
        assert_eq!(b.content(), "ab");
        assert!(b.undo());
        assert_eq!(b.content(), "");
    }

    #[test]
    fn a_run_of_backspaces_is_one_step_and_a_delete_run_another() {
        let mut b = notes();
        b.set_text("abcdef");
        b.delete_backward(false);
        b.delete_backward(false);
        b.move_to(0, false);
        b.delete_forward(false);
        b.delete_forward(false);
        assert_eq!(b.content(), "cd");
        assert!(b.undo());
        assert_eq!(b.content(), "abcd");
        assert!(b.undo());
        assert_eq!(b.content(), "abcdef");
        assert!(!b.undo());
    }

    #[test]
    fn paste_line_breaks_and_selection_replacements_are_steps_of_their_own() {
        let mut b = notes();
        type_text(&mut b, "ab");
        b.insert("\n");
        type_text(&mut b, "cd");
        b.insert("pasted text");
        assert!(b.undo());
        assert_eq!(b.content(), "ab\ncd");
        assert!(b.undo());
        assert_eq!(b.content(), "ab\n");
        assert!(b.undo());
        assert_eq!(b.content(), "ab");
    }

    #[test]
    fn clear_is_one_step_that_undo_brings_back() {
        let mut b = notes();
        type_text(&mut b, "line one");
        b.insert("\n");
        type_text(&mut b, "line two");
        let text = b.content().to_owned();
        b.move_to(3, false);
        assert!(b.clear());
        assert_eq!(b.content(), "");
        assert_eq!(b.selection(), 0..0);
        assert!(!b.clear());
        assert!(b.undo());
        assert_eq!(b.content(), text);
        assert_eq!(b.selection(), 3..3);
        assert!(b.redo());
        assert_eq!(b.content(), "");
    }

    #[test]
    fn a_new_edit_drops_the_redo_steps() {
        let mut b = notes();
        type_text(&mut b, "one");
        b.insert("\npaste");
        assert!(b.undo());
        assert!(b.can_redo());
        type_text(&mut b, "x");
        assert!(!b.can_redo());
        assert!(!b.redo());
    }

    #[test]
    fn an_edit_that_changes_nothing_leaves_no_step() {
        let mut b = notes();
        assert!(!b.insert(""));
        assert!(!b.delete_backward(false));
        assert!(!b.delete_forward(false));
        assert!(b.cut().is_none());
        assert!(!b.can_undo());
        let mut full = TextBuffer::new("").with_multiline(true).with_history();
        full.set_max_chars(Some(2));
        full.insert("ab");
        assert!(full.can_undo());
        full.undo();
        full.insert("ab");
        // At the limit: the extra character is dropped, with no step of its own.
        assert!(!full.insert("c"));
        assert!(full.undo());
        assert_eq!(full.content(), "");
    }

    #[test]
    fn a_composition_and_its_commit_are_one_step() {
        let mut b = notes();
        type_text(&mut b, "ab");
        b.replace_and_mark(None, "に", None);
        b.replace_and_mark(None, "にほ", None);
        b.replace_text_in_range(None, "日本");
        assert_eq!(b.content(), "ab日本");
        assert!(b.undo());
        assert_eq!(b.content(), "ab");
        assert!(b.undo());
        assert_eq!(b.content(), "");
    }

    #[test]
    fn a_cancelled_composition_leaves_no_step() {
        let mut b = notes();
        type_text(&mut b, "ab");
        b.replace_and_mark(None, "に", None);
        b.replace_and_mark(None, "", None);
        assert_eq!(b.content(), "ab");
        assert!(b.undo());
        assert_eq!(b.content(), "");
        assert!(!b.can_undo());
    }

    #[test]
    fn set_text_forgets_the_history() {
        let mut b = notes();
        type_text(&mut b, "abc");
        b.set_text("loaded");
        assert!(!b.can_undo());
        assert!(!b.undo());
        assert_eq!(b.content(), "loaded");
    }

    #[test]
    fn a_buffer_without_history_undoes_nothing() {
        let mut b = TextBuffer::new("");
        b.insert("abc");
        assert!(!b.undo());
        assert!(!b.redo());
        assert_eq!(b.content(), "abc");
    }

    #[test]
    fn the_history_is_bounded() {
        let mut b = notes();
        for _ in 0..(HISTORY_STEPS + 50) {
            b.insert("x\n");
        }
        let mut undone = 0;
        while b.undo() {
            undone += 1;
        }
        assert_eq!(undone, HISTORY_STEPS);
    }

    #[test]
    fn append_line_adds_its_own_line_as_one_step() {
        let mut b = notes();
        assert!(b.append_line("dock.frame.radius"));
        assert_eq!(b.content(), "dock.frame.radius\n");
        type_text(&mut b, "note");
        assert!(b.append_line("shape.radius-lg"));
        assert_eq!(b.content(), "dock.frame.radius\nnote\nshape.radius-lg\n");
        // Twice the same key is two lines: nothing is deduplicated.
        assert!(b.append_line("shape.radius-lg"));
        assert_eq!(
            b.content(),
            "dock.frame.radius\nnote\nshape.radius-lg\nshape.radius-lg\n"
        );
        assert!(b.undo());
        assert_eq!(b.content(), "dock.frame.radius\nnote\nshape.radius-lg\n");
        assert!(b.undo());
        assert_eq!(b.content(), "dock.frame.radius\nnote");
        assert!(!b.append_line(""));
        assert!(!b.append_line("\n"));
    }

    #[test]
    fn append_line_moves_only_a_cursor_that_was_at_the_end() {
        let mut b = notes();
        b.set_text("abc");
        assert!(b.append_line("key"));
        assert_eq!(b.cursor(), b.content().len());

        let mut b = notes();
        b.set_text("abc");
        b.move_to(1, false);
        assert!(b.append_line("key"));
        assert_eq!(b.cursor(), 1);
        assert!(b.undo());
        assert_eq!(b.content(), "abc");
        assert_eq!(b.cursor(), 1);
    }

    #[test]
    fn append_line_respects_the_limits() {
        let mut b = TextBuffer::new("")
            .with_multiline(true)
            .with_history()
            .with_max_bytes(Some(10));
        assert!(b.append_line("12345678"));
        assert_eq!(b.content(), "12345678\n");
        // No room left for another line: it is refused whole, not cut.
        assert!(!b.append_line("abc"));
        assert_eq!(b.content(), "12345678\n");
    }
}
