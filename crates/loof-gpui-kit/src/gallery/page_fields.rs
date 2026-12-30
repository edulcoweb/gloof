//! "Text input and virtual list" page: the text field with IME and the virtualized list of batch
//! B2, shown with the kit's tokens. The field states that depend on a fact (empty, filled, error,
//! read-only, composition) are real fields; hover and focus are those of the mouse and keyboard
//! (Tab between the fields).

use crate::text_area::TextArea;
use crate::text_input::{TextInput, TextInputEvent};
use crate::tokens::Tokens;
use crate::virtual_list::{VirtualList, VirtualListEvent};
use gpui::{AnyElement, Context, Entity, IntoElement, SharedString, div, prelude::*, px};

use super::Gallery;
use super::layout::section;

/// Number of rows of the example list: the limit the kit must hold.
const ROWS: usize = 400;

/// The page's entities; they live with the gallery.
pub struct Fields {
    pub empty: Entity<TextInput>,
    pub filled: Entity<TextInput>,
    pub invalid: Entity<TextInput>,
    pub read_only: Entity<TextInput>,
    pub composing: Entity<TextInput>,
    pub live: Entity<TextInput>,
    /// The multi-line text area, wrapped in the field's frame.
    pub area: Entity<TextArea>,
    pub list: Entity<VirtualList>,
    /// Last event of the "live" field and of the list, for the status line.
    pub status: SharedString,
}

impl Fields {
    pub fn new(cx: &mut Context<Gallery>) -> Self {
        let empty =
            cx.new(|cx| TextInput::new(cx).with_placeholder("Type here, Tab leaves the field"));
        let filled = cx.new(|cx| TextInput::new(cx).with_value("Dock background"));
        let invalid = cx.new(|cx| {
            let mut input = TextInput::new(cx).with_value("#12");
            input.set_invalid(true, cx);
            input
        });
        let read_only = cx.new(|cx| {
            let mut input = TextInput::new(cx).with_value("behavior.hide-taskbar");
            input.set_read_only(true, cx);
            input
        });
        let composing = cx.new(|cx| {
            let mut input = TextInput::new(cx).with_value("日本");
            input.compose_for_demo("ごじ", cx);
            input
        });
        let live =
            cx.new(|cx| TextInput::new(cx).with_placeholder("Live: Enter submits, Esc cancels"));
        cx.subscribe(&live, |gallery, input, event: &TextInputEvent, cx| {
            let text = match event {
                TextInputEvent::Changed => format!("changed: {}", input.read(cx).value()),
                TextInputEvent::Submitted => format!("submitted: {}", input.read(cx).value()),
                TextInputEvent::Cancelled => "cancelled".to_owned(),
            };
            gallery.fields.status = text.into();
            cx.notify();
        })
        .detach();
        let area = cx.new(|cx| {
            TextArea::new(cx)
                .with_placeholder("Notes: Enter breaks the line, Ctrl+Z undoes, the text wraps")
                .with_value(
                    "dock.frame.background.tint-opacity
surfaces.panel.background.blur-radius

A long note wraps at the width of the area instead of widening it, and a longer one scrolls: the wheel and the caret move the view.",
                )
        });
        let list = cx.new(|cx| {
            VirtualList::new(
                ROWS,
                px(30.),
                |index, _selected, _window, cx| {
                    let t = crate::tokens::tokens(cx);
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .size_full()
                        .px(px(12.))
                        .child(format!("palette.primary.{index:03}"))
                        .child(
                            div()
                                .font_family(t.typography.mono.clone())
                                .text_size(px(t.typography.small))
                                .text_color(t.colors.text_muted)
                                .child(format!("#{:06x}", index * 40503 % 0x1000000)),
                        )
                        .into_any_element()
                },
                cx,
            )
        });
        cx.subscribe(&list, |gallery, _, event: &VirtualListEvent, cx| {
            gallery.fields.status = match event {
                VirtualListEvent::Selected(row) => format!("row selected: {row}"),
                VirtualListEvent::Activated(row) => format!("row activated: {row}"),
            }
            .into();
            cx.notify();
        })
        .detach();
        Self {
            empty,
            filled,
            invalid,
            read_only,
            composing,
            live,
            area,
            list,
            status: "no event yet".into(),
        }
    }
}

fn labelled(t: &Tokens, label: &'static str, input: &Entity<TextInput>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .child(
            div()
                .w(px(110.))
                .flex_none()
                .text_size(px(11.))
                .text_color(t.colors.text_muted)
                .child(label),
        )
        .child(div().w(px(420.)).child(input.clone()))
}

pub fn render(gallery: &Gallery, t: &Tokens, _cx: &mut Context<Gallery>) -> AnyElement {
    let fields = &gallery.fields;
    div()
        .child(section(
            t,
            "Text input",
            "IME composition · selection · clipboard · Tab leaves the field",
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(labelled(t, "empty", &fields.empty))
                .child(labelled(t, "filled", &fields.filled))
                .child(labelled(t, "error", &fields.invalid))
                .child(labelled(t, "read only", &fields.read_only))
                .child(labelled(t, "composing", &fields.composing))
                .child(labelled(t, "live", &fields.live)),
        )
        .child(section(
            t,
            "Text area",
            "Multi-line · soft wrap · undo and redo · Tab leaves the area",
        ))
        .child(
            div()
                .w(px(420.))
                .h(px(130.))
                .rounded(px(t.radii.control))
                .border_1()
                .border_color(t.colors.border_subtle)
                .bg(t.colors.field_bg)
                .child(fields.area.clone()),
        )
        .child(section(
            t,
            "Virtual list",
            "400 rows · wheel · arrows, PageUp/Down, Home/End · Enter or Space activates",
        ))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(24.))
                .child(div().w(px(420.)).h(px(220.)).child(fields.list.clone()))
                .child(
                    div()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(fields.status.clone()),
                ),
        )
        .into_any_element()
}
