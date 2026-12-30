//! Gallery layout: sections, state × variant matrices, state lists.

use crate::interaction::ControlState;
use crate::tokens::Tokens;
use gpui::{AnyElement, FontWeight, IntoElement, SharedString, div, prelude::*, px};

/// Section title (annotation, outside the application).
pub fn section(t: &Tokens, title: &str, note: &str) -> impl IntoElement {
    div()
        .mt(px(22.))
        .mb(px(8.))
        .flex()
        .items_baseline()
        .gap(px(10.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(t.colors.primary_300)
                .child(SharedString::from(title.to_uppercase())),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(t.colors.text_muted)
                .child(SharedString::from(note.to_owned())),
        )
}

/// Common frame of the matrices and state lists.
fn board(t: &Tokens) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(14.))
        .border_1()
        .border_color(t.colors.border_subtle)
        .rounded(px(t.radii.md))
        .bg(t.colors.surface)
}

fn state_label(t: &Tokens, state: ControlState, width: f32) -> impl IntoElement {
    div()
        .w(px(width))
        .flex_none()
        .text_size(px(10.))
        .text_color(t.colors.text_faint)
        .child(state.label())
}

/// Factory of a cell for a forced state (`None`: the real widget, live hover and focus).
pub type Cell = Box<dyn Fn(Option<ControlState>) -> AnyElement>;

pub fn cell(f: impl Fn(Option<ControlState>) -> AnyElement + 'static) -> Cell {
    Box::new(f)
}

/// The `Normal` state of the cells is that of the real widget; the others are frozen.
pub fn forced(state: ControlState) -> Option<ControlState> {
    (state != ControlState::Normal).then_some(state)
}

/// Matrix: one column per state, one row per variant.
pub fn matrix(t: &Tokens, rows: Vec<(&'static str, Cell)>) -> impl IntoElement {
    matrix_with(t, 150., rows)
}

/// Same thing with a chosen column width.
pub fn matrix_with(t: &Tokens, cell_w: f32, rows: Vec<(&'static str, Cell)>) -> impl IntoElement {
    let mut header = div()
        .flex()
        .items_center()
        .child(div().w(px(110.)).flex_none());
    for state in ControlState::ALL {
        header = header.child(state_label(t, state, cell_w));
    }
    let mut table = board(t).child(header);
    for (label, make) in rows {
        let mut row = div().flex().items_center().child(
            div()
                .w(px(110.))
                .flex_none()
                .text_size(px(11.))
                .text_color(t.colors.text_muted)
                .child(label),
        );
        for state in ControlState::ALL {
            row = row.child(
                div()
                    .w(px(cell_w))
                    .flex()
                    .flex_none()
                    .child(make(forced(state))),
            );
        }
        table = table.child(row);
    }
    table
}

/// Vertical list of a wide widget in each of the five states.
pub fn states_list(
    t: &Tokens,
    width: f32,
    make: impl Fn(ControlState) -> AnyElement,
) -> impl IntoElement {
    let mut table = board(t);
    for state in ControlState::ALL {
        table = table.child(
            div()
                .flex()
                .items_center()
                .child(state_label(t, state, 80.))
                .child(div().w(px(width)).flex().child(make(state))),
        );
    }
    table
}

/// Element identifier `prefix-suffix` (a `(&str, &str)` is not an `ElementId`).
pub fn eid(prefix: &str, suffix: &str) -> gpui::ElementId {
    gpui::ElementId::from(SharedString::from(format!("{prefix}-{suffix}")))
}
