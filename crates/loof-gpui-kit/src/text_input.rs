//! One-line text field with IME (prerequisite 1).
//!
//! The [`TextInput`] view is a GPUI `EntityInputHandler`: the Windows IME (Japanese, Korean,
//! Chinese, emoji panel `Win+.`) hands it its composition through `replace_and_mark_text_in_range`,
//! commits it through `replace_text_in_range` and places its composition and candidates window
//! under the cursor thanks to `bounds_for_range`. All the editing logic (selection, clusters,
//! words, UTF-16 ranges, composition) is in [`TextBuffer`], tested without a window.
//!
//! Keyboard: arrows, Ctrl+arrows (words), Home/End, Shift to extend, Backspace and Delete
//! (with Ctrl: by word), Ctrl+A/C/X/V (and Ctrl+Insert, Shift+Insert, Shift+Delete). Mouse: click,
//! drag, double-click (word), triple-click (all). Enter and Escape emit
//! [`TextInputEvent::Submitted`] and [`TextInputEvent::Cancelled`]; Tab is not taken, it passes
//! to the navigation of the [`crate::focus`] module.
//!
//! Accepted limits: a single line, fixed cursor (no blinking), no drag and drop
//! of text, no automatic scrolling when the mouse stays still outside the field.

mod buffer;

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, DispatchPhase, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill,
    point, prelude::*, px, relative, size,
};

pub use buffer::{TextBuffer, offset_from_utf16, offset_to_utf16, sanitize, sanitize_multiline};

use crate::field::field_looks;
use crate::focus::{Cancel, Confirm};
use crate::interaction::stateful;
use crate::tokens::{alpha_hsla, tokens};

actions!(
    loof_text_input,
    [
        Backspace,
        Delete,
        DeleteWordBefore,
        DeleteWordAfter,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Cut,
        Copy,
        Paste,
    ]
);

/// Keyboard context of the field's shortcuts.
pub const KEY_CONTEXT: &str = "LoofTextInput";

// Look: kit tokens (background, border and ring of `field_looks`, like the numeric field).
const LINE_HEIGHT: f32 = 18.;
/// The ordinary inner margin, on each side.
const PADDING: f32 = 10.;
const CARET_WIDTH: f32 = 1.5;
/// Opacity of the selection (primary-500 on the field's background).
const SELECTION_ALPHA: f32 = 0.4;

/// Key bindings of the field; to be called once at application startup.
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
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("shift-delete", Cut, context),
        KeyBinding::new("ctrl-insert", Copy, context),
        KeyBinding::new("shift-insert", Paste, context),
    ]);
}

/// What the field announces to its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The content changed (typing, composition, deletion, paste, `set_value` excluded).
    Changed,
    /// Enter.
    Submitted,
    /// Escape.
    Cancelled,
}

/// A field with no frame of its own, drawn in the colors and the size its owner gives: the search
/// field of a surface that already wears the Theme (the Launcher), where the kit's bordered,
/// tinted field would be a box inside a box. The editing, the IME and the keys are the same.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BareLook {
    /// Height of the field, in logical pixels.
    pub height: f32,
    /// Size of the text, and of the placeholder.
    pub font_size: f32,
    pub text: Hsla,
    pub placeholder: Hsla,
    pub caret: Hsla,
    /// Fill of the selected text.
    pub selection: Hsla,
}

impl BareLook {
    /// The kit's own field without its frame, `height` tall: its text size and its colors, for a field
    /// whose outline is its owner's (the search field of Settings, which holds the magnifier and the
    /// tag of the page inside one outline with the words).
    pub fn borderless(t: &crate::tokens::Tokens, height: f32) -> Self {
        Self {
            height,
            font_size: t.typography.label,
            text: t.colors.text_strong,
            placeholder: t.colors.text_faint,
            caret: t.colors.accent_text,
            selection: alpha_hsla(t.colors.primary_500, SELECTION_ALPHA),
        }
    }
}

pub struct TextInput {
    focus_handle: FocusHandle,
    buffer: TextBuffer,
    placeholder: SharedString,
    invalid: bool,
    read_only: bool,
    /// The value is inherited and locked: read-only, `text-muted` text, dashed
    /// border.
    inherited: bool,
    /// Layout of the last draw; absent as long as the field is empty (the placeholder text
    /// is not content).
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    /// Horizontal scroll: text longer than the field follows the cursor.
    scroll_x: Pixels,
    is_selecting: bool,
    /// The left and right inner margins (px): wider than those of the field, they leave room
    /// for a leading icon or trailing elements set on top (a search field).
    insets: (f32, f32),
    /// Drawn without a frame, in the owner's colors; `None` is the kit's field.
    bare: Option<BareLook>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    /// An empty field, in tab order (a Tab stop).
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            buffer: TextBuffer::default(),
            placeholder: SharedString::default(),
            invalid: false,
            read_only: false,
            inherited: false,
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.),
            is_selecting: false,
            insets: (PADDING, PADDING),
            bare: None,
        }
    }

    /// Draws the field without a frame, in the colors and the size of `look` (see [`BareLook`]).
    pub fn with_bare_look(mut self, look: BareLook) -> Self {
        self.bare = Some(look);
        self
    }

    pub fn with_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn with_value(mut self, value: &str) -> Self {
        self.buffer.set_text(value);
        self
    }

    /// The inner margins (px): room to place a leading icon or trailing elements in the field.
    pub fn with_insets(mut self, left: f32, right: f32) -> Self {
        self.insets = (left, right);
        self
    }

    /// Changes the inner margins (an end piece of the field that grows during a search).
    pub fn set_insets(&mut self, left: f32, right: f32, cx: &mut Context<Self>) {
        if self.insets != (left, right) {
            self.insets = (left, right);
            cx.notify();
        }
    }

    pub fn with_max_chars(mut self, max_chars: usize) -> Self {
        self.buffer.set_max_chars(Some(max_chars));
        self
    }

    /// Current text, composition in progress included.
    pub fn value(&self) -> &str {
        self.buffer.content()
    }

    /// Buffer, for reading: selection, composition (to display a debug state).
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// Imposes a value from outside: does not emit `Changed`.
    pub fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        self.buffer.set_text(value);
        self.scroll_x = px(0.);
        cx.notify();
    }

    /// Like [`TextInput::set_value`], the cursor at the start: a field that follows an outside
    /// state (an abandoned draft) shows the start of its value, not the end of a text longer than
    /// itself.
    pub fn set_value_at_start(&mut self, value: &str, cx: &mut Context<Self>) {
        self.buffer.set_text(value);
        self.buffer.move_to(0, false);
        self.scroll_x = px(0.);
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

    /// Error state: red border.
    pub fn set_invalid(&mut self, invalid: bool, cx: &mut Context<Self>) {
        self.invalid = invalid;
        cx.notify();
    }

    /// Read-only: selection and copy remain possible.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        cx.notify();
    }

    /// An inherited, locked value: read-only, and the look of inheritance (muted text, dashed
    /// border). Removing it does not give control back: [`set_read_only`](Self::set_read_only)
    /// decides.
    pub fn set_inherited(&mut self, inherited: bool, cx: &mut Context<Self>) {
        if self.inherited != inherited {
            self.inherited = inherited;
            cx.notify();
        }
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus_handle);
    }

    /// Places a fake composition at the end of the text, as an IME would: for the screen
    /// captures of the visual acceptance test, never for the product.
    pub fn compose_for_demo(&mut self, text: &str, cx: &mut Context<Self>) {
        let end = offset_to_utf16(self.buffer.content(), self.buffer.content().len());
        let selection = offset_to_utf16(text, text.len());
        self.buffer
            .replace_and_mark(Some(end..end), text, Some(selection..selection));
        cx.notify();
    }

    /// Rectangle of the cursor (or of the selection) in window coordinates, as the IME
    /// obtains it to anchor its composition window; `None` before the first draw.
    pub fn caret_bounds(&self) -> Option<Bounds<Pixels>> {
        let bounds = self.last_bounds?;
        let range = self.buffer.selection();
        let x_for = |offset: usize| {
            self.last_layout
                .as_ref()
                .map_or(px(0.), |line| line.x_for_index(offset))
        };
        Some(Bounds::from_corners(
            point(
                bounds.left() - self.scroll_x + x_for(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() - self.scroll_x + x_for(range.end),
                bounds.bottom(),
            ),
        ))
    }

    // --- Actions --------------------------------------------------------------------------

    fn moved(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// After an edit: announces the change if the content moved.
    fn edited(&mut self, before: &str, cx: &mut Context<Self>) {
        if self.buffer.content() != before {
            cx.emit(TextInputEvent::Changed);
        }
        cx.notify();
    }

    /// Runs an edit of the buffer, forbidden when read-only.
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

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_home(false);
        self.moved(cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_end(false);
        self.moved(cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.move_home(true);
        self.moved(cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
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

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Submitted);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Cancelled);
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
            _ => self.buffer.select_all(),
        }
        cx.notify();
    }

    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.is_selecting {
            let index = self.index_for_mouse_position(position);
            self.buffer.move_to(index, true);
            cx.notify();
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        line.closest_index_for_x(position.x - bounds.left() + self.scroll_x)
    }
}

impl EntityInputHandler for TextInput {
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

    /// Anchors the IME's composition window and candidate list: x from the start to the end of
    /// the requested range (the cursor, at the start of the composition), over the field's height.
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.buffer.range_from_utf16(&range_utf16);
        let x_for = |offset: usize| {
            self.last_layout
                .as_ref()
                .map_or(px(0.), |line| line.x_for_index(offset))
        };
        Some(Bounds::from_corners(
            point(
                element_bounds.left() - self.scroll_x + x_for(range.start),
                element_bounds.top(),
            ),
            point(
                element_bounds.left() - self.scroll_x + x_for(range.end),
                element_bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let Some(line) = self.last_layout.as_ref() else {
            return Some(0);
        };
        let utf8 = line.index_for_x(point.x - bounds.left() + self.scroll_x)?;
        Some(self.buffer.offset_to_utf16(utf8))
    }
}

/// Element that draws the text, the selection and the cursor, and wires the field to the IME.
struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    /// True if the line is the placeholder text (empty field).
    is_placeholder: bool,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
    scroll_x: Pixels,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextElement {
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
        style.size.height = window.line_height().into();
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
        let input = self.input.read(cx);
        let content = input.buffer.content().to_owned();
        let is_placeholder = content.is_empty();
        let selected_range = input.buffer.selection();
        let cursor = input.buffer.cursor();
        let marked = input.buffer.marked();
        let mut scroll_x = input.scroll_x;
        let bare = input.bare;
        let style = window.text_style();
        let t = tokens(cx);

        let (placeholder_color, text_color, caret_color, selection_color) = match bare {
            Some(look) => (look.placeholder, look.text, look.caret, look.selection),
            None => (
                t.colors.text_faint,
                t.colors.text_strong,
                t.colors.accent_text,
                alpha_hsla(t.colors.primary_500, SELECTION_ALPHA),
            ),
        };
        let (display_text, text_color) = if is_placeholder {
            (input.placeholder.clone(), placeholder_color)
        } else {
            (SharedString::from(content), text_color)
        };
        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // The composition in progress is underlined, as in any Windows input area.
        let runs: Vec<TextRun> = match marked.filter(|_| !is_placeholder) {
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
                    len: display_text.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let caret_width = px(CARET_WIDTH);
        let cursor_x = if is_placeholder {
            px(0.)
        } else {
            line.x_for_index(cursor)
        };
        // The cursor stays visible: the text scrolls, never showing emptiness on the right.
        if cursor_x - scroll_x < px(0.) {
            scroll_x = cursor_x;
        } else if cursor_x + caret_width - scroll_x > bounds.size.width {
            scroll_x = cursor_x + caret_width - bounds.size.width;
        }
        let max_scroll = if is_placeholder {
            px(0.)
        } else {
            (line.width + caret_width - bounds.size.width).max(px(0.))
        };
        scroll_x = scroll_x.max(px(0.)).min(max_scroll);

        let origin_x = bounds.left() - scroll_x;
        let (selection, cursor_quad) = if selected_range.is_empty() || is_placeholder {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(origin_x + cursor_x, bounds.top()),
                        size(caret_width, bounds.size.height),
                    ),
                    caret_color,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            origin_x + line.x_for_index(selected_range.start),
                            bounds.top(),
                        ),
                        point(
                            origin_x + line.x_for_index(selected_range.end),
                            bounds.bottom(),
                        ),
                    ),
                    selection_color,
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            is_placeholder,
            cursor: cursor_quad,
            selection,
            scroll_x,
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
        let focus_handle = self.input.read(cx).focus_handle.clone();
        // Registers the field as the recipient of text and IME while it has focus.
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        // Dragging to select continues outside the field: listens at the window level.
        window.on_mouse_event({
            let input = self.input.clone();
            move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.dragging() {
                    input.update(cx, |input, cx| input.drag_to(event.position, cx));
                }
            }
        });
        window.on_mouse_event({
            let input = self.input.clone();
            move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    input.update(cx, |input, _| input.is_selecting = false);
                }
            }
        });

        let line = prepaint.line.take().expect("prepaint always shapes a line");
        let origin = point(bounds.left() - prepaint.scroll_x, bounds.top());
        let focused = focus_handle.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection);
            }
            line.paint(origin, window.line_height(), window, cx)
                .expect("a shaped line paints");
            if focused && let Some(cursor) = prepaint.cursor.take() {
                window.paint_quad(cursor);
            }
        });

        let is_placeholder = prepaint.is_placeholder;
        let scroll_x = prepaint.scroll_x;
        self.input.update(cx, |input, _| {
            input.last_layout = (!is_placeholder).then_some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let style = field_looks(&t).inherited_style(self.inherited, false, self.invalid, None, &t);
        let bare = self.bare;
        let (height, font_size) = bare
            .map_or((t.spacing.field_height, t.typography.label), |look| {
                (look.height, look.font_size)
            });
        let field = div()
            .id(("loof-text-input", cx.entity_id()))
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
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .h(px(height))
            .pl(px(self.insets.0))
            .pr(px(self.insets.1))
            .flex()
            .items_center()
            .text_size(px(font_size))
            .line_height(px(if bare.is_some() {
                (font_size + 4.).round()
            } else {
                LINE_HEIGHT
            }))
            .overflow_hidden();
        let field = if bare.is_some() {
            field
        } else {
            stateful(field.rounded(px(t.radii.control)).border_1(), &style)
        };
        field.child(
            div()
                .flex_1()
                .min_w_0()
                .child(TextElement { input: cx.entity() }),
        )
    }
}
