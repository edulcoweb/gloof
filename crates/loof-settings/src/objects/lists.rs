//! The list editors that Objects needs:
//!
//! - an ordered **`string_list`** with closed values (system menu actions, active window
//!   controls): a row of blocks reordered by drag and drop ([`chip_row`], shared with
//!   the date blocks), and the palette of what remains to be added. By keyboard, a block is a Tab
//!   stop: Alt+←/→ moves it, Del removes it.
//! - an unordered **`string_list`** (the actions that ask for confirmation): chips that are checked
//!   ([`toggle_chips`]), selection background like the choice cards; the value follows the
//!   registry order. The Gloofy expressions have their animated gallery (`gloofy.rs`).
//! - **`string_map`**: one text field per allowed key (labels and descriptions of the actions).
//!
//! `module_list` is the composition of the areas (`modules.rs`); `pinned_list` only serves for
//! migration and has no editor.
//!
//! The logic of the operations is in `loof_settings_model::objects` (`edit_string_list`,
//! `edit_string_map`), tested without a window.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement, KeyDownEvent, Render, SharedString, Window,
    div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::card_looks;
use loof_gpui_kit::focus::focus_ring;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::{event_is_activation, key, stateful};
use loof_gpui_kit::tokens::Tokens;
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::objects::{
    Field, ListEdit, edit_string_list, string_list, string_list_value,
};
use serde_json::Value;

use super::fields::{Commit, RowCtx};
use super::{Binding, InputSpec};
use crate::app::Shell;

/// Width of the key label of a string table ("Sign out", "Shutdown").
const MAP_KEY_WIDTH: f32 = 140.;

/// Minimum width of the field of a table entry: a normal text field, never crushed by
/// a layout that measures it to its content ("Locl", "Slee" at ~40 px).
pub(crate) const MAP_INPUT_MIN_WIDTH: f32 = 240.;

/// Height of a block of a row and of a checkable chip.
const CHIP_HEIGHT: f32 = 30.;

/// Unordered lists: a set of values, not a sequence.
fn is_set(field: &Field) -> bool {
    field.id == "modules.system-menu.confirm"
}

/// A block being dragged: its row, its place, and its label for the shadow that follows the
/// pointer.
#[derive(Clone)]
pub(crate) struct DraggedChip {
    row: SharedString,
    index: usize,
    label: SharedString,
}

impl Render for DraggedChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = loof_gpui_kit::tokens::tokens(cx);
        div()
            .h(px(CHIP_HEIGHT))
            .flex()
            .items_center()
            .px(px(10.))
            .border_1()
            .border_color(t.colors.control_border_selected)
            .rounded(px(t.radii.control))
            .bg(t.colors.control_bg_selected)
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.colors.text_strong)
            .shadow(vec![t.shadows.overlay.clone()])
            .child(self.label.clone())
    }
}

/// A gesture on a row of blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChipEdit {
    /// Drag and drop: block `from` takes place `to` (`usize::MAX`: last).
    MoveTo(usize, usize),
    /// Alt+← / Alt+→: swaps with the neighbor.
    Step(usize, isize),
    Remove(usize),
}

impl ChipEdit {
    fn list_edit(self) -> ListEdit {
        match self {
            Self::MoveTo(from, to) => ListEdit::MoveTo(from, to),
            Self::Step(index, delta) => ListEdit::Move(index, delta),
            Self::Remove(index) => ListEdit::Remove(index),
        }
    }
}

pub(crate) type OnChipEdit = Rc<dyn Fn(ChipEdit, &mut App)>;
pub(crate) type OnChipOpen = Rc<dyn Fn(&mut Window, &mut App)>;

/// A block of a row.
pub(crate) struct Chip {
    pub label: SharedString,
    pub tooltip: SharedString,
    /// The block is open (the free text being edited under the row).
    pub open: bool,
    /// A click, Enter or Space opens them.
    pub on_open: Option<OnChipOpen>,
}

impl Chip {
    pub(crate) fn new(label: impl Into<SharedString>, tooltip: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            tooltip: tooltip.into(),
            open: false,
            on_open: None,
        }
    }
}

/// The key of a block: Alt+←/→ moves it, Del or Backspace removes it.
fn chip_key(event: &KeyDownEvent, index: usize) -> Option<ChipEdit> {
    let keystroke = &event.keystroke;
    let m = &keystroke.modifiers;
    if m.control || m.platform {
        return None;
    }
    match keystroke.key.as_str() {
        key::LEFT | key::UP if m.alt => Some(ChipEdit::Step(index, -1)),
        key::RIGHT | key::DOWN if m.alt => Some(ChipEdit::Step(index, 1)),
        key::DELETE | key::BACKSPACE if !m.alt => Some(ChipEdit::Remove(index)),
        _ => None,
    }
}

/// A row of blocks reordered by drag and drop: dropping on a block takes its
/// place, dropping in the empty part of the row puts last. Each block carries its "×".
pub(crate) fn chip_row(
    t: &Tokens,
    id: &str,
    chips: Vec<Chip>,
    empty: &str,
    on_edit: OnChipEdit,
) -> AnyElement {
    let c = &t.colors;
    let primary = c.primary_400;
    let row = SharedString::from(id.to_owned());
    let count = chips.len();
    let items: Vec<AnyElement> = chips
        .into_iter()
        .enumerate()
        .map(|(index, chip)| {
            let (drop_edit, key_edit, remove_edit) =
                (on_edit.clone(), on_edit.clone(), on_edit.clone());
            let drop_row = row.clone();
            let key_open = chip.on_open.clone();
            let element = div()
                .id(SharedString::from(format!("{id}-item-{index}")))
                .h(px(CHIP_HEIGHT))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .pl(px(10.))
                .pr(px(3.))
                .border_1()
                .border_color(if chip.open {
                    c.control_border_selected
                } else {
                    c.border_subtle
                })
                .rounded(px(t.radii.control))
                .bg(if chip.open {
                    c.control_bg_selected
                } else {
                    c.surface
                })
                .cursor_grab()
                .hover(|chip| chip.border_color(c.border).bg(c.raised))
                .tooltip(tooltip_text(format!(
                    "{}. Drag to reorder; Alt+arrows move it, Delete removes it.",
                    chip.tooltip
                )))
                .tab_index(0)
                .drag_over::<DraggedChip>(move |chip, _, _, _| chip.border_color(primary))
                .on_drag(
                    DraggedChip {
                        row: row.clone(),
                        index,
                        label: chip.label.clone(),
                    },
                    |dragged, _, _, cx| cx.new(|_| dragged.clone()),
                )
                .on_drop(move |dragged: &DraggedChip, _, cx| {
                    if dragged.row == drop_row {
                        drop_edit(ChipEdit::MoveTo(dragged.index, index), cx);
                    }
                })
                .on_key_down(move |event, window, cx| {
                    if let Some(edit) = chip_key(event, index) {
                        key_edit(edit, cx);
                        cx.stop_propagation();
                    } else if event_is_activation(event)
                        && let Some(open) = &key_open
                    {
                        open(window, cx);
                        cx.stop_propagation();
                    }
                });
            focus_ring(element, t)
                .when_some(chip.on_open, |element, open| {
                    element.on_click(move |_, window, cx| open(window, cx))
                })
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(t.typography.small))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if chip.open { c.text_strong } else { c.text })
                        .child(chip.label),
                )
                .child(
                    Button::icon_button(
                        SharedString::from(format!("{id}-remove-{index}")),
                        Icon::Close,
                    )
                    .small()
                    .ghost()
                    .tooltip("Remove")
                    .on_click(move |_, cx| remove_edit(ChipEdit::Remove(index), cx)),
                )
                .into_any_element()
        })
        .collect();
    let end_row = row.clone();
    div()
        .id(SharedString::from(format!("{id}-row")))
        .w_full()
        .min_h(px(CHIP_HEIGHT + 18.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .p(px(8.))
        .border_1()
        .border_color(c.border_subtle)
        .rounded(px(t.radii.md))
        .bg(c.bg)
        .drag_over::<DraggedChip>(move |row, _, _, _| row.border_color(primary))
        .on_drop(move |dragged: &DraggedChip, _, cx| {
            if dragged.row == end_row {
                on_edit(ChipEdit::MoveTo(dragged.index, usize::MAX), cx);
            }
        })
        .children(items)
        .when(count == 0, |row| {
            row.child(
                div()
                    .id(SharedString::from(format!("{id}-empty")))
                    .text_size(px(t.typography.caption))
                    .text_color(c.text_muted)
                    .child(SharedString::from(empty.to_owned())),
            )
        })
        .into_any_element()
}

/// Chips that are checked: each toggles its value, with the background of a chosen card.
fn toggle_chips(t: &Tokens, id: &str, field: &Field, commit: Commit) -> AnyElement {
    let chosen = string_list(field.effective());
    let order: Vec<String> = field
        .choices
        .iter()
        .map(|(value, _)| value.clone())
        .collect();
    let chips = field
        .choices
        .iter()
        .enumerate()
        .map(|(index, (value, label))| {
            let selected = chosen.contains(value);
            let style = card_looks(selected, t).style(false, false, None);
            let toggle = {
                let (commit, chosen, order, value) =
                    (commit.clone(), chosen.clone(), order.clone(), value.clone());
                Rc::new(move |cx: &mut App| {
                    let next: Vec<String> = order
                        .iter()
                        .filter(|candidate| (**candidate == value) != chosen.contains(candidate))
                        .cloned()
                        .collect();
                    commit(string_list_value(&next), cx);
                })
            };
            let key_toggle = toggle.clone();
            let chip = div()
                .id(SharedString::from(format!(
                    "{id}-{}-toggle-{index}",
                    field.key
                )))
                .h(px(CHIP_HEIGHT))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .border_1()
                .rounded(px(t.radii.control))
                .cursor_pointer()
                .tab_index(0)
                .on_click(move |_, _, cx| toggle(cx))
                .on_key_down(move |event, _, cx| {
                    if event_is_activation(event) {
                        key_toggle(cx);
                        cx.stop_propagation();
                    }
                })
                .when_some(field.choice_description(value), |chip, description| {
                    chip.tooltip(tooltip_text(description.to_owned()))
                });
            stateful(chip, &style)
                .when(selected, |chip| {
                    chip.child(icon(Icon::Check, px(13.)).text_color(t.colors.accent_text))
                })
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(t.typography.small))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(style.base.text)
                        .child(SharedString::from(label.clone())),
                )
        });
    // From the right, as every control of a row.
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .justify_end()
        .gap(px(6.))
        .children(chips)
        .into_any_element()
}

/// The editor of a list with closed values: drag-and-drop row and palette, or checkable chips
/// for an unordered list.
pub(crate) fn string_list_editor(
    t: &Tokens,
    id: &str,
    field: &Field,
    commit: Commit,
) -> AnyElement {
    if is_set(field) {
        return toggle_chips(t, id, field, commit);
    }
    let c = &t.colors;
    let items = string_list(field.effective());
    let apply = {
        let items = items.clone();
        let choices = field.choices.clone();
        let repeatable = field.repeatable;
        move |edit: ListEdit, cx: &mut App| {
            if let Some(next) = edit_string_list(&items, &choices, repeatable, &edit) {
                commit(string_list_value(&next), cx);
            }
        }
    };
    let apply = Rc::new(apply);
    let key = &field.key;
    let chips = items
        .iter()
        .map(|item| {
            let label = field.choice_label(item);
            let tooltip = field
                .choice_description(item)
                .map_or_else(|| label.clone(), str::to_owned);
            Chip::new(label, tooltip)
        })
        .collect();
    let on_edit: OnChipEdit = {
        let apply = apply.clone();
        Rc::new(move |edit: ChipEdit, cx: &mut App| apply(edit.list_edit(), cx))
    };
    let row = chip_row(
        t,
        &format!("{id}-{key}"),
        chips,
        "None yet: add them below",
        on_edit,
    );
    let adds = field
        .choices
        .iter()
        .filter(|(value, _)| field.repeatable || !items.contains(value))
        .map(|(value, label)| {
            let apply = apply.clone();
            let value = value.clone();
            Button::new(
                SharedString::from(format!("{id}-{key}-add-{value}")),
                SharedString::from(format!("+ {label}")),
            )
            .small()
            .ghost()
            .on_click(move |_, cx| apply(ListEdit::Add(value.clone()), cx))
        });
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(t.typography.caption))
                .text_color(c.text_muted)
                .child(SharedString::from(if items.len() == 1 {
                    "1 selected".to_owned()
                } else {
                    format!("{} selected", items.len())
                })),
        )
        .child(row)
        .child(div().flex().flex_wrap().gap(px(6.)).children(adds))
        .into_any_element()
}

impl Shell {
    /// The editor of a string table: one field per allowed key.
    pub(crate) fn obj_string_map_editor(
        &mut self,
        t: &Tokens,
        ctx: &RowCtx,
        field: &Field,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let c = &t.colors;
        let current = field.explicit.clone();
        let mut rows = Vec::new();
        for (entry, label) in &field.choices {
            let expected = current
                .as_ref()
                .and_then(|table| table.get(entry))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let input = self.obj_input(
                &format!("{}-map-{}-{entry}", ctx.id, field.key),
                Binding::MapEntry(ctx.target.clone(), field.key.clone(), entry.clone()),
                InputSpec {
                    expected: &expected,
                    placeholder: label,
                    max_chars: field.max_length.map(|max| max as usize),
                    hold: false,
                },
                cx,
            );
            // The field takes the remaining width, never less than a normal field; lacking room,
            // it goes under its label instead of shrinking.
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(12.))
                    .gap_y(px(4.))
                    .child(
                        div()
                            .w(px(MAP_KEY_WIDTH))
                            .flex_none()
                            .text_size(px(t.typography.small))
                            .text_color(c.text_muted)
                            .child(SharedString::from(label.clone())),
                    )
                    .child(div().flex_1().min_w(px(MAP_INPUT_MIN_WIDTH)).child(input)),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(rows)
            .into_any_element()
    }
}
