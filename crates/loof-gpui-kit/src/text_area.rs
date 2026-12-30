//! Multi-line text area with IME: the notes of the Scratchpad.
//!
//! [`TextArea`] is the multi-line sibling of [`crate::text_input::TextInput`]: the same
//! `EntityInputHandler` (Windows IME, emoji panel), the same [`TextBuffer`] (selection, grapheme
//! clusters, words, UTF-16 ranges, composition) in its multi-line mode with an undo history. What it
//! adds is the layout: soft wrapping at the width of the area (a word longer than a row is cut
//! anywhere), a vertical scroll that follows the caret, and the keys of a text area.
//!
//! Keyboard: arrows, Ctrl+arrows (words), Home and End (the row), Ctrl+Home and Ctrl+End (the whole
//! text), Up, Down, Page Up and Page Down (rows, the column is kept), Shift to extend, Enter (a line
//! break), Backspace and Delete (with Ctrl: by word), Ctrl+A/C/X/V (and Ctrl+Insert, Shift+Insert,
//! Shift+Delete), Ctrl+Z, and Ctrl+Y or Ctrl+Shift+Z to redo. Mouse: click, drag, double click (word),
//! triple click (line), wheel. Tab is not taken: it goes to the focus navigation of
//! [`crate::focus`], and so does Escape, which the area never uses.
//!
//! The area has no frame of its own: it is drawn in the colours its owner gives
//! ([`AreaLook`]), over whatever the owner paints behind it (a surface item, a field).
//!
//! Known limits: a fixed caret (no blinking), no drag-and-drop of text, a scrollbar that shows
//! where the view is but is not dragged (the wheel and the caret scroll), no horizontal scroll (the
//! text wraps), and the text is shaped again at every paint (the text system caches the lines
//! that did not change), which a note of a few hundred KiB absorbs.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, Corners, CursorStyle, DispatchPhase,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, GlobalElementId, Hsla, InspectorElementId, IntoElement, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ScrollWheelEvent, SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle,
    Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};

use crate::text_input::{
    Backspace, Copy, Cut, Delete, DeleteWordAfter, DeleteWordBefore, End, Home, Left, Paste, Right,
    SelectAll, SelectEnd, SelectHome, SelectLeft, SelectRight, SelectWordLeft, SelectWordRight,
    TextBuffer, TextInputEvent, WordLeft, WordRight,
};
use crate::tokens::{Tokens, alpha_hsla, tokens};

actions!(
    loof_text_area,
    [
        Up,
        Down,
        SelectUp,
        SelectDown,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        Newline,
        Undo,
        Redo,
    ]
);

/// Key context of the shortcuts of the area.
pub const KEY_CONTEXT: &str = "LoofTextArea";

/// Opacity of the selection (primary-500 over the field).
const SELECTION_ALPHA: f32 = 0.4;
const CARET_WIDTH: f32 = 1.5;
/// Width of the scrollbar thumb and the room between it and the edge.
const THUMB_WIDTH: f32 = 4.;
const THUMB_MARGIN: f32 = 3.;
/// Shortest scrollbar thumb.
const THUMB_MIN: f32 = 24.;
/// Width added to the last row of a selection that takes the line break with it.
const BREAK_WIDTH: f32 = 6.;

/// Key bindings of the area; to be called once at application start.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("ctrl-backspace", DeleteWordBefore, context),
        KeyBinding::new("ctrl-delete", DeleteWordAfter, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("ctrl-left", WordLeft, context),
        KeyBinding::new("ctrl-right", WordRight, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("pageup", PageUp, context),
        KeyBinding::new("pagedown", PageDown, context),
        KeyBinding::new("shift-pageup", SelectPageUp, context),
        KeyBinding::new("shift-pagedown", SelectPageDown, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-home", DocStart, context),
        KeyBinding::new("ctrl-end", DocEnd, context),
        KeyBinding::new("ctrl-shift-home", SelectDocStart, context),
        KeyBinding::new("ctrl-shift-end", SelectDocEnd, context),
        KeyBinding::new("enter", Newline, context),
        KeyBinding::new("shift-enter", Newline, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("shift-delete", Cut, context),
        KeyBinding::new("ctrl-insert", Copy, context),
        KeyBinding::new("shift-insert", Paste, context),
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("ctrl-y", Redo, context),
        KeyBinding::new("ctrl-shift-z", Redo, context),
    ]);
}

/// Colours and sizes of an area, given by its owner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AreaLook {
    pub font_size: f32,
    pub line_height: f32,
    /// Room between the edge of the area and the text, on the four sides.
    pub padding: f32,
    pub text: Hsla,
    pub placeholder: Hsla,
    pub caret: Hsla,
    /// Fill of the selected text.
    pub selection: Hsla,
    /// Fill of the scrollbar thumb.
    pub scrollbar: Hsla,
}

impl AreaLook {
    /// The look of the kit's fields.
    pub fn from_tokens(t: &Tokens) -> Self {
        Self {
            font_size: t.typography.label,
            line_height: 20.,
            padding: 10.,
            text: t.colors.text_strong,
            placeholder: t.colors.text_faint,
            caret: t.colors.primary_300,
            selection: alpha_hsla(t.colors.primary_500, SELECTION_ALPHA),
            scrollbar: alpha_hsla(t.colors.text_muted, 0.45),
        }
    }
}

/// The text of the last paint, shaped, with where each line sits.
struct Layout {
    lines: Vec<WrappedLine>,
    /// Byte offset of the start of each line (a line is what a line break ends).
    starts: Vec<usize>,
    /// Top of each line, from the top of the text.
    tops: Vec<Pixels>,
    line_height: Pixels,
    wrap_width: Pixels,
    height: Pixels,
}

impl Layout {
    fn new(lines: Vec<WrappedLine>, line_height: Pixels, wrap_width: Pixels) -> Self {
        let mut starts = Vec::with_capacity(lines.len());
        let mut tops = Vec::with_capacity(lines.len());
        let (mut start, mut top) = (0, px(0.));
        for line in &lines {
            starts.push(start);
            tops.push(top);
            start += line.len() + 1;
            top += line.size(line_height).height;
        }
        Self {
            lines,
            starts,
            tops,
            line_height,
            wrap_width,
            height: top,
        }
    }

    fn line_of(&self, offset: usize) -> usize {
        self.starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1)
    }

    /// Where `offset` is drawn, from the top left of the text.
    fn position(&self, offset: usize) -> Point<Pixels> {
        let Some(line) = self.lines.get(self.line_of(offset)) else {
            return point(px(0.), px(0.));
        };
        let index = self.line_of(offset);
        let local = offset.saturating_sub(self.starts[index]).min(line.len());
        let at = line
            .position_for_index(local, self.line_height)
            .unwrap_or_default();
        point(at.x, self.tops[index] + at.y)
    }

    /// The offset nearest to `at`, from the top left of the text.
    fn offset_at(&self, at: Point<Pixels>) -> usize {
        let Some(last) = self.lines.len().checked_sub(1) else {
            return 0;
        };
        let y = at.y.max(px(0.)).min((self.height - px(1.)).max(px(0.)));
        let index = self
            .tops
            .partition_point(|top| *top <= y)
            .saturating_sub(1)
            .min(last);
        let line = &self.lines[index];
        let rows = line.size(self.line_height).height;
        let local_y = (y - self.tops[index]).min((rows - px(1.)).max(px(0.)));
        let local = line
            .closest_index_for_position(point(at.x, local_y), self.line_height)
            .unwrap_or_else(|nearest| nearest);
        self.starts[index] + local.min(line.len())
    }

    /// End of the line holding `offset`, before its line break.
    fn line_end(&self, offset: usize) -> usize {
        let index = self.line_of(offset);
        self.starts[index] + self.lines[index].len()
    }
}

pub struct TextArea {
    focus_handle: FocusHandle,
    buffer: TextBuffer,
    placeholder: SharedString,
    read_only: bool,
    look: Option<AreaLook>,
    /// Layout of the last paint; absent while the area is empty (the placeholder is not content).
    layout: Option<Layout>,
    bounds: Option<Bounds<Pixels>>,
    /// Distance scrolled down.
    scroll_y: Pixels,
    /// The scroll the text can reach and the height of its view, from the last paint.
    max_scroll: Pixels,
    viewport: Pixels,
    /// Bring the caret into view at the next paint (after an edit or a move, not after a wheel).
    reveal: bool,
    /// Column kept across Up and Down.
    preferred_x: Option<Pixels>,
    is_selecting: bool,
}

impl EventEmitter<TextInputEvent> for TextArea {}

impl Focusable for TextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextArea {
    /// An empty area, one stop in the Tab order.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            buffer: TextBuffer::default().with_multiline(true).with_history(),
            placeholder: SharedString::default(),
            read_only: false,
            look: None,
            layout: None,
            bounds: None,
            scroll_y: px(0.),
            max_scroll: px(0.),
            viewport: px(0.),
            reveal: false,
            preferred_x: None,
            is_selecting: false,
        }
    }

    pub fn with_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Draws the text in the colours and sizes of `look` (the kit's field look otherwise).
    pub fn with_look(mut self, look: AreaLook) -> Self {
        self.look = Some(look);
        self
    }

    /// Changes the look: an owner whose colours follow a Theme gives the new ones as they change.
    pub fn set_look(&mut self, look: AreaLook, cx: &mut Context<Self>) {
        if self.look != Some(look) {
            self.look = Some(look);
            cx.notify();
        }
    }

    pub fn with_value(mut self, value: &str) -> Self {
        self.buffer.set_text(value);
        self
    }

    /// Limits the text to `max_bytes` UTF-8 bytes (what is typed or pasted beyond is dropped).
    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.buffer = self.buffer.with_max_bytes(Some(max_bytes));
        self
    }

    pub fn value(&self) -> &str {
        self.buffer.content()
    }

    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// Imposes a value from outside: no `Changed`, no undo back across it, the view at the top.
    pub fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        self.buffer.set_text(value);
        self.scroll_y = px(0.);
        self.preferred_x = None;
        cx.notify();
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
    }

    /// Read only: selecting and copying stay possible.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus_handle);
    }

    /// Empties the text as one undo step (Ctrl+Z restores it); announces `Changed`.
    pub fn clear(&mut self, cx: &mut Context<Self>) -> bool {
        let cleared = self.buffer.clear();
        if cleared {
            self.scroll_y = px(0.);
            self.preferred_x = None;
            cx.emit(TextInputEvent::Changed);
            cx.notify();
        }
        cleared
    }

    /// Appends a line at the end, as one undo step; announces `Changed`. The view follows only a
    /// caret that was at the end: a note being typed elsewhere does not jump.
    pub fn append_line(&mut self, line: &str, cx: &mut Context<Self>) -> bool {
        let was_at_end = self.buffer.cursor() == self.buffer.content().len();
        let appended = self.buffer.append_line(line);
        if appended {
            self.reveal = was_at_end;
            cx.emit(TextInputEvent::Changed);
            cx.notify();
        }
        appended
    }

    // --- Actions --------------------------------------------------------------------------

    /// After a move: the caret comes into view, and the kept column is forgotten.
    fn moved(&mut self, cx: &mut Context<Self>) {
        self.reveal = true;
        self.preferred_x = None;
        cx.notify();
    }

    /// After an edit: announces the change when the text moved.
    fn edited(&mut self, before: &str, cx: &mut Context<Self>) {
        if self.buffer.content() != before {
            cx.emit(TextInputEvent::Changed);
        }
        self.reveal = true;
        self.preferred_x = None;
        cx.notify();
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut TextBuffer)) {
        if self.read_only {
            return;
        }
        let before = self.buffer.content().to_owned();
        change(&mut self.buffer);
        self.edited(&before, cx);
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |buffer| {
            buffer.delete_backward(false);
        });
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |buffer| {
            buffer.delete_forward(false);
        });
    }

    fn delete_word_before(&mut self, _: &DeleteWordBefore, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |buffer| {
            buffer.delete_backward(true);
        });
    }

    fn delete_word_after(&mut self, _: &DeleteWordAfter, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |buffer| {
            buffer.delete_forward(true);
        });
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_left(false, false);
        self.moved(cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_right(false, false);
        self.moved(cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_left(false, true);
        self.moved(cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_right(false, true);
        self.moved(cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_left(true, false);
        self.moved(cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_right(true, false);
        self.moved(cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_left(true, true);
        self.moved(cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_right(true, true);
        self.moved(cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_rows(-1, false, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_rows(1, false, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_rows(-1, true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_rows(1, true, cx);
    }

    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_rows(-self.page_rows(), false, cx);
    }

    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_rows(self.page_rows(), false, cx);
    }

    fn select_page_up(&mut self, _: &SelectPageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_rows(-self.page_rows(), true, cx);
    }

    fn select_page_down(&mut self, _: &SelectPageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_rows(self.page_rows(), true, cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to_row_edge(false, false, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to_row_edge(true, false, cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to_row_edge(false, true, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to_row_edge(true, true, cx);
    }

    fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_home(false);
        self.moved(cx);
    }

    fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_end(false);
        self.moved(cx);
    }

    fn select_doc_start(&mut self, _: &SelectDocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_home(true);
        self.moved(cx);
    }

    fn select_doc_end(&mut self, _: &SelectDocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_end(true);
        self.moved(cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.select_all();
        self.moved(cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.buffer.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let before = self.buffer.content().to_owned();
        if let Some(text) = self.buffer.cut() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.edited(&before, cx);
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit(cx, |buffer| {
                buffer.insert(&text);
            });
        }
    }

    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |buffer| {
            buffer.insert("\n");
        });
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(true, cx);
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(false, cx);
    }

    fn step_history(&mut self, undo: bool, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let before = self.buffer.content().to_owned();
        let moved = if undo {
            self.buffer.undo()
        } else {
            self.buffer.redo()
        };
        if moved {
            self.edited(&before, cx);
        }
    }

    // --- Moves that need the layout -----------------------------------------------------------

    /// Rows in a page: what the view shows, less one.
    fn page_rows(&self) -> isize {
        let line = self
            .layout
            .as_ref()
            .map_or(px(1.), |layout| layout.line_height);
        ((self.viewport / line).floor() as isize - 1).max(1)
    }

    /// Up or Down by `rows` rows, in the column the caret started from. Above the first row the
    /// caret goes to the start, below the last to the end, as in any text area.
    fn move_rows(&mut self, rows: isize, extend: bool, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else {
            return;
        };
        let at = layout.position(self.buffer.cursor());
        let column = self.preferred_x.unwrap_or(at.x);
        let target = at.y + layout.line_height * (rows as f32 + 0.5);
        let offset = if target < px(0.) {
            0
        } else if target >= layout.height {
            self.buffer.content().len()
        } else {
            layout.offset_at(point(column, target))
        };
        self.buffer.move_to(offset, extend);
        self.reveal = true;
        self.preferred_x = Some(column);
        cx.notify();
    }

    /// Home or End: the start or the end of the row the caret is on (not of the whole line).
    fn move_to_row_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else {
            return;
        };
        let at = layout.position(self.buffer.cursor());
        let middle = at.y + layout.line_height * 0.5;
        let offset = if end {
            let edge = layout.offset_at(point(layout.wrap_width + px(1.), middle));
            // The end of a wrapped row is where the next one begins: step back onto the row.
            if edge < layout.line_end(edge) {
                self.buffer.previous_boundary(edge)
            } else {
                edge
            }
        } else {
            layout.offset_at(point(px(-1.), middle))
        };
        self.buffer.move_to(offset, extend);
        self.moved(cx);
    }

    // --- Mouse ----------------------------------------------------------------------------

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        let index = self.index_for_mouse_position(event.position);
        match event.click_count {
            0 | 1 => {
                self.is_selecting = true;
                self.buffer.move_to(index, event.modifiers.shift);
            }
            2 => self.buffer.select_word_at(index),
            _ => {
                // Triple click: the whole line.
                if let Some(layout) = &self.layout {
                    let start = layout.starts[layout.line_of(index)];
                    let end = layout.line_end(index);
                    self.buffer.move_to(start, false);
                    self.buffer.move_to(end, true);
                } else {
                    self.buffer.select_all();
                }
            }
        }
        self.moved(cx);
    }

    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.is_selecting {
            let index = self.index_for_mouse_position(position);
            self.buffer.move_to(index, true);
            self.moved(cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line = self
            .layout
            .as_ref()
            .map_or(px(20.), |layout| layout.line_height);
        let delta = event.delta.pixel_delta(line);
        let scroll = (self.scroll_y - delta.y).max(px(0.)).min(self.max_scroll);
        if scroll != self.scroll_y {
            self.scroll_y = scroll;
            cx.notify();
            cx.stop_propagation();
        }
    }

    /// Where the pointer is, from the top left of the text.
    fn text_point(&self, position: Point<Pixels>) -> Option<Point<Pixels>> {
        let bounds = self.bounds?;
        let padding = px(self.look.map_or(0., |look| look.padding));
        Some(point(
            position.x - bounds.left() - padding,
            position.y - bounds.top() - padding + self.scroll_y,
        ))
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        match (self.text_point(position), &self.layout) {
            (Some(at), Some(layout)) => layout.offset_at(at),
            _ => 0,
        }
    }
}

impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (text, actual) = self.buffer.text_for_range_utf16(range_utf16);
        actual_range.replace(actual);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.selection_utf16(),
            reversed: self.buffer.is_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.buffer.marked_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.unmark();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let before = self.buffer.content().to_owned();
        self.buffer.replace_text_in_range(range_utf16, new_text);
        self.edited(&before, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let before = self.buffer.content().to_owned();
        self.buffer
            .replace_and_mark(range_utf16, new_text, new_selected_range_utf16);
        self.edited(&before, cx);
    }

    /// Anchors the composition window and the candidate list of the IME under the start of the
    /// requested range, on its row.
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.buffer.range_from_utf16(&range_utf16);
        let start = layout.position(range.start);
        let end = layout.position(range.end);
        let padding = px(self.look.map_or(0., |look| look.padding));
        let origin = point(
            element_bounds.left() + padding,
            element_bounds.top() + padding - self.scroll_y,
        );
        let width = if end.y == start.y {
            (end.x - start.x).max(px(0.))
        } else {
            px(0.)
        };
        Some(Bounds::new(
            point(origin.x + start.x, origin.y + start.y),
            size(width, layout.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let at = self.text_point(position)?;
        let Some(layout) = self.layout.as_ref() else {
            return Some(0);
        };
        Some(self.buffer.offset_to_utf16(layout.offset_at(at)))
    }
}

/// The element that draws the text, the selection, the caret and the scrollbar, and plugs the area
/// into the IME.
struct TextAreaElement {
    area: Entity<TextArea>,
}

struct PrepaintState {
    layout: Option<Layout>,
    /// The shaped placeholder, when the area is empty.
    placeholder: Vec<WrappedLine>,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    thumb: Option<PaintQuad>,
    scroll_y: Pixels,
    max_scroll: Pixels,
    viewport: Pixels,
    line_height: Pixels,
    padding: Pixels,
}

impl IntoElement for TextAreaElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextAreaElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let area = self.area.read(cx);
        let look = area
            .look
            .unwrap_or_else(|| AreaLook::from_tokens(&tokens(cx)));
        let content = area.buffer.content().to_owned();
        let empty = content.is_empty();
        let selected = area.buffer.selection();
        let cursor = area.buffer.cursor();
        let marked = area.buffer.marked();
        let reveal = area.reveal;
        let mut scroll_y = area.scroll_y;
        let placeholder = area.placeholder.clone();
        let style = window.text_style();
        let font_size = px(look.font_size);
        let line_height = px(look.line_height);
        let padding = px(look.padding);
        let caret_width = px(CARET_WIDTH);
        // The caret at the end of a full row has room to be seen.
        let wrap_width = (bounds.size.width - padding * 2. - caret_width).max(px(1.));
        let viewport = (bounds.size.height - padding * 2.).max(px(0.));

        let (display, color) = if empty {
            (placeholder, look.placeholder)
        } else {
            (SharedString::from(content), look.text)
        };
        let run = TextRun {
            len: display.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // A composition in progress is underlined, as in any Windows text box.
        let runs: Vec<TextRun> = match marked.filter(|_| !empty) {
            Some(marked) => vec![
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };
        let lines: Vec<WrappedLine> = window
            .text_system()
            .shape_text(display, font_size, &runs, Some(wrap_width), None)
            .map(|lines| lines.into_vec())
            .unwrap_or_default();

        if empty {
            // Nothing to scroll: the caret sits at the start, before the placeholder.
            let caret = fill(
                Bounds::new(
                    point(bounds.left() + padding, bounds.top() + padding),
                    size(caret_width, line_height),
                ),
                look.caret,
            );
            return PrepaintState {
                layout: None,
                placeholder: lines,
                selection: Vec::new(),
                caret: Some(caret),
                thumb: None,
                scroll_y: px(0.),
                max_scroll: px(0.),
                viewport,
                line_height,
                padding,
            };
        }

        let layout = Layout::new(lines, line_height, wrap_width);
        let max_scroll = (layout.height + caret_width - viewport).max(px(0.));
        if reveal {
            let at = layout.position(cursor);
            if at.y < scroll_y {
                scroll_y = at.y;
            } else if at.y + line_height > scroll_y + viewport {
                scroll_y = at.y + line_height - viewport;
            }
        }
        scroll_y = scroll_y.max(px(0.)).min(max_scroll);

        let origin = point(bounds.left() + padding, bounds.top() + padding - scroll_y);
        let mut selection = Vec::new();
        let mut caret = None;
        if selected.is_empty() {
            let at = layout.position(cursor);
            caret = Some(fill(
                Bounds::new(
                    point(origin.x + at.x, origin.y + at.y),
                    size(caret_width, line_height),
                ),
                look.caret,
            ));
        } else {
            selection_quads(&layout, &selected, origin, look.selection, &mut selection);
        }

        // The scrollbar shows where the view is, when the text is longer than it.
        let thumb = (max_scroll > px(0.)).then(|| {
            let total = layout.height + caret_width;
            let length = (viewport * (viewport / total))
                .max(px(THUMB_MIN))
                .min(viewport);
            let top = (viewport - length) * (scroll_y / max_scroll);
            let mut thumb = fill(
                Bounds::new(
                    point(
                        bounds.right() - px(THUMB_WIDTH + THUMB_MARGIN),
                        bounds.top() + padding + top,
                    ),
                    size(px(THUMB_WIDTH), length),
                ),
                look.scrollbar,
            );
            thumb.corner_radii = Corners::all(px(THUMB_WIDTH / 2.));
            thumb
        });

        PrepaintState {
            layout: Some(layout),
            placeholder: Vec::new(),
            selection,
            caret,
            thumb,
            scroll_y,
            max_scroll,
            viewport,
            line_height,
            padding,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.area.read(cx).focus_handle.clone();
        // The area receives the text and the IME while it has the focus.
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.area.clone()),
            cx,
        );
        // A drag that selects goes on outside the area: listened to at the window level.
        window.on_mouse_event({
            let area = self.area.clone();
            move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.dragging() {
                    area.update(cx, |area, cx| area.drag_to(event.position, cx));
                }
            }
        });
        window.on_mouse_event({
            let area = self.area.clone();
            move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    area.update(cx, |area, _| area.is_selecting = false);
                }
            }
        });

        let focused = focus_handle.is_focused(window);
        let line_height = prepaint.line_height;
        let origin = point(
            bounds.left() + prepaint.padding,
            bounds.top() + prepaint.padding - prepaint.scroll_y,
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            match &prepaint.layout {
                Some(layout) => {
                    for (line, top) in layout.lines.iter().zip(&layout.tops) {
                        let height = line.size(line_height).height;
                        let y = origin.y + *top;
                        // Lines out of the view are not painted.
                        if y + height < bounds.top() || y > bounds.bottom() {
                            continue;
                        }
                        line.paint(
                            point(origin.x, y),
                            line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .expect("a shaped line paints");
                    }
                }
                None => {
                    let at = point(origin.x, origin.y);
                    for line in &prepaint.placeholder {
                        line.paint(at, line_height, TextAlign::Left, None, window, cx)
                            .expect("a shaped line paints");
                    }
                }
            }
            if focused && let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
            if let Some(thumb) = prepaint.thumb.take() {
                window.paint_quad(thumb);
            }
        });

        let layout = prepaint.layout.take();
        let (scroll_y, max_scroll, viewport) =
            (prepaint.scroll_y, prepaint.max_scroll, prepaint.viewport);
        self.area.update(cx, |area, _| {
            area.layout = layout;
            area.bounds = Some(bounds);
            area.scroll_y = scroll_y;
            area.max_scroll = max_scroll;
            area.viewport = viewport;
            area.reveal = false;
        });
    }
}

/// One quad per row the selection covers: from its start to the end of the first row, whole middle
/// rows, then up to its end on the last; a selection that takes a line break with it reaches a little
/// past the end of the row, so that the empty line it crosses shows.
fn selection_quads(
    layout: &Layout,
    selected: &Range<usize>,
    origin: Point<Pixels>,
    color: Hsla,
    quads: &mut Vec<PaintQuad>,
) {
    let height = layout.line_height;
    for (index, line) in layout.lines.iter().enumerate() {
        let start = layout.starts[index];
        let end = start + line.len();
        let takes_break = selected.end > end && index + 1 < layout.lines.len();
        let from = selected.start.max(start);
        let to = selected.end.min(end);
        if selected.start > end || selected.end < start || (from >= to && !takes_break) {
            continue;
        }
        let first = line
            .position_for_index(from - start, height)
            .unwrap_or_default();
        let last = line
            .position_for_index(to.max(from) - start, height)
            .unwrap_or_default();
        let rows_before = (first.y / height).round() as usize;
        let rows_after = (last.y / height).round() as usize;
        for row in rows_before..=rows_after {
            let left = if row == rows_before { first.x } else { px(0.) };
            let right = if row == rows_after {
                last.x + if takes_break { px(BREAK_WIDTH) } else { px(0.) }
            } else {
                layout.wrap_width
            };
            if right <= left {
                continue;
            }
            quads.push(fill(
                Bounds::new(
                    point(
                        origin.x + left,
                        origin.y + layout.tops[index] + height * row as f32,
                    ),
                    size(right - left, height),
                ),
                color,
            ));
        }
    }
}

impl Render for TextArea {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self
            .look
            .unwrap_or_else(|| AreaLook::from_tokens(&tokens(cx)));
        div()
            .id(("loof-text-area", cx.entity_id()))
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_before))
            .on_action(cx.listener(Self::delete_word_after))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::select_doc_start))
            .on_action(cx.listener(Self::select_doc_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .size_full()
            .overflow_hidden()
            .text_size(px(look.font_size))
            .line_height(px(look.line_height))
            .child(TextAreaElement { area: cx.entity() })
    }
}
