//! Page « Buttons ».

use crate::button::{Button, ButtonKind};
use crate::icons::Icon;
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{cell, eid, matrix, section};

fn with_state(button: Button, state: Option<crate::interaction::ControlState>) -> AnyElement {
    match state {
        Some(state) => button.preview(state),
        None => button,
    }
    .into_any_element()
}

pub fn render(_gallery: &Gallery, t: &Tokens, _cx: &mut Context<Gallery>) -> AnyElement {
    let mut rows = Vec::new();
    for (label, kind) in [
        ("primary", ButtonKind::Primary),
        ("secondary", ButtonKind::Secondary),
        ("ghost", ButtonKind::Ghost),
        ("danger", ButtonKind::Danger),
    ] {
        rows.push((
            label,
            cell(move |state| {
                with_state(
                    Button::new(eid("btn", label), "Save changes").kind(kind),
                    state,
                )
            }),
        ));
    }
    rows.push((
        "small",
        cell(|state| with_state(Button::new("btn-small", "Discard").small(), state)),
    ));
    rows.push((
        "with icon",
        cell(|state| {
            with_state(
                Button::new("btn-icon", "Save and restart")
                    .primary()
                    .icon(Icon::Restart),
                state,
            )
        }),
    ));
    rows.push((
        "trailing icon",
        cell(|state| {
            with_state(
                Button::new("btn-trailing", "Changes").trailing_icon(Icon::ChevronDown),
                state,
            )
        }),
    ));
    rows.push((
        "icon button",
        cell(|state| {
            with_state(
                Button::icon_button("btn-iconbtn", Icon::Close).tooltip("Close"),
                state,
            )
        }),
    ));
    rows.push((
        "icon, ghost",
        cell(|state| {
            with_state(
                Button::icon_button("btn-iconghost", Icon::Plus)
                    .ghost()
                    .small()
                    .tooltip("Add"),
                state,
            )
        }),
    ));
    div()
        .child(section(
            t,
            "Buttons",
            "primary · secondary · ghost · danger · icon · error = armed gesture",
        ))
        .child(matrix(t, rows))
        .child(section(
            t,
            "Live",
            "hover for the tooltip, Tab then Enter or Space",
        ))
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(
                    Button::new("live-primary", "Save")
                        .primary()
                        .on_click(|_, _| {}),
                )
                .child(Button::new("live-secondary", "Discard").on_click(|_, _| {}))
                .child(
                    Button::icon_button("live-icon", Icon::Help)
                        .tooltip("An icon-only button needs a tooltip"),
                ),
        )
        .into_any_element()
}
