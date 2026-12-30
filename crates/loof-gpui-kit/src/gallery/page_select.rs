//! Page « Select ».

use crate::choice_cards::Choice;
use crate::interaction::ControlState;
use crate::select::Select;
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{eid, section, states_list};

fn options() -> Vec<Choice> {
    vec![
        Choice::new("none", "None"),
        Choice::new("dock", "Docks").description("Main dock and instances"),
        Choice::new("bar", "Status bars").description("Top and bottom bars"),
        Choice::new("switcher", "Switcher").disabled(true),
        Choice::new("island", "Island"),
    ]
}

/// Options whose descriptions take two lines in a narrow menu: each option grows with its text.
fn described_options() -> Vec<Choice> {
    vec![
        Choice::new("fade", "Fade").description("The icon fades away."),
        Choice::new("poof", "Poof").description("The icon vanishes in a puff of smoke."),
        Choice::new("zap", "Zap")
            .description("The icon is struck by sparks and shrinks to a point."),
        Choice::new("pop", "Pop").description("The icon swells and bursts like a bubble."),
        Choice::new("shatter", "Shatter").description("The icon breaks into falling shards."),
    ]
}

pub fn render(gallery: &Gallery, t: &Tokens, cx: &mut Context<Gallery>) -> AnyElement {
    let entity = cx.entity();
    let states = states_list(t, 260., |state| {
        let select = Select::new(eid("select", state.label()))
            .choices(options())
            .selected("dock");
        match state {
            ControlState::Normal => select,
            other => select.preview(other),
        }
        .into_any_element()
    });
    let placeholder = states_list(t, 260., |state| {
        let select = Select::new(eid("select-empty", state.label()))
            .choices(options())
            .placeholder("Choose a surface");
        match state {
            ControlState::Normal => select,
            other => select.preview(other),
        }
        .into_any_element()
    });
    let live = div()
        .flex()
        .gap(px(24.))
        .child(
            Select::new("live-select")
                .choices(options())
                .selected(gallery.live.select.clone())
                .on_select(move |id, _, cx| {
                    let id = id.clone();
                    entity.update(cx, |gallery, cx| {
                        gallery.live.select = id;
                        cx.notify();
                    })
                }),
        )
        // Menu open right away: the popup is drawn in the window, above the rest.
        .child(
            Select::new("open-select")
                .choices(options())
                .selected("bar")
                .initially_open(true),
        )
        // Descriptions on two lines: the options grow, nothing overlaps.
        .child(
            Select::new("open-select-described")
                .choices(described_options())
                .selected("zap")
                .width(220.)
                .initially_open(true),
        );
    div()
        .child(section(
            t,
            "Select",
            "trigger states · Down/Up/Enter/Space open, Esc closes",
        ))
        .child(states)
        .child(section(t, "Placeholder", "no value selected"))
        .child(placeholder)
        .child(section(
            t,
            "Live and open menu",
            "the two on the right are open from the start; long descriptions wrap",
        ))
        .child(live)
        .into_any_element()
}
