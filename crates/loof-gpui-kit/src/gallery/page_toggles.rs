//! Page « Switch and checkbox ».

use crate::checkbox::{Checkbox, Checked};
use crate::switch::Switch;
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{cell, eid, matrix, section};

pub fn render(gallery: &Gallery, t: &Tokens, cx: &mut Context<Gallery>) -> AnyElement {
    let entity = cx.entity();
    let switch_rows = vec![
        (
            "off",
            cell(|state| {
                match state {
                    Some(state) => Switch::new("sw-off", false).preview(state),
                    None => Switch::new("sw-off", false),
                }
                .into_any_element()
            }),
        ),
        (
            "on",
            cell(|state| {
                match state {
                    Some(state) => Switch::new("sw-on", true).preview(state),
                    None => Switch::new("sw-on", true),
                }
                .into_any_element()
            }),
        ),
        (
            "compact, on",
            cell(|state| {
                match state {
                    Some(state) => Switch::new("sw-compact", true).compact().preview(state),
                    None => Switch::new("sw-compact", true).compact(),
                }
                .into_any_element()
            }),
        ),
        (
            "with label",
            cell(|state| {
                match state {
                    Some(state) => Switch::new("sw-label", true)
                        .label("Auto-hide")
                        .preview(state),
                    None => Switch::new("sw-label", true).label("Auto-hide"),
                }
                .into_any_element()
            }),
        ),
    ];
    let mut box_rows = Vec::new();
    for (label, value) in [
        ("unchecked", Checked::No),
        ("checked", Checked::Yes),
        ("mixed", Checked::Mixed),
    ] {
        box_rows.push((
            label,
            cell(move |state| {
                let checkbox = Checkbox::new(eid("cb", label), value).label("Option");
                match state {
                    Some(state) => checkbox.preview(state),
                    None => checkbox,
                }
                .into_any_element()
            }),
        ));
    }
    let on = gallery.live.switch;
    let live = div()
        .flex()
        .items_center()
        .gap(px(28.))
        .child(
            Switch::new("live-switch", on)
                .label(if on { "On" } else { "Off" })
                .on_toggle({
                    let entity = entity.clone();
                    move |value, _, cx| {
                        entity.update(cx, |gallery, cx| {
                            gallery.live.switch = value;
                            cx.notify();
                        })
                    }
                }),
        )
        .child(
            Checkbox::new("live-checkbox", gallery.live.checkbox)
                .label("Click, or Tab here and press Space")
                .on_toggle(move |value, _, cx| {
                    entity.update(cx, |gallery, cx| {
                        gallery.live.checkbox = Checked::from(value);
                        cx.notify();
                    })
                }),
        );
    div()
        .child(section(
            t,
            "Switch",
            "34×19 track · compact 30×17 · Space or Enter toggles",
        ))
        .child(matrix(t, switch_rows))
        .child(section(
            t,
            "Checkbox",
            "16 px box · check or dash for a partial selection",
        ))
        .child(matrix(t, box_rows))
        .child(section(t, "Live", "interactive in the window"))
        .child(live)
        .into_any_element()
}
