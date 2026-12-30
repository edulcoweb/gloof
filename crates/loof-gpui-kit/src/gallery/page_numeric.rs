//! Page « Slider and number field ».

use crate::interaction::ControlState;
use crate::number_field::NumberField;
use crate::slider::Slider;
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{eid, section, states_list};

pub fn render(gallery: &Gallery, t: &Tokens, cx: &mut Context<Gallery>) -> AnyElement {
    let entity = cx.entity();
    let sliders = states_list(t, 520., |state| {
        let slider = Slider::new(eid("slider", state.label()), 40.)
            .range(0., 100.)
            .step(1.)
            .unit("%");
        let slider = match state {
            ControlState::Normal => slider,
            other => slider.preview(other),
        };
        slider.into_any_element()
    });
    let fields = states_list(t, 520., |state| {
        let mut row = div().flex().items_center().gap(px(16.));
        let plain = NumberField::new(eid("num", state.label()), 96.)
            .range(40., 240.)
            .unit("px");
        let stepper = NumberField::new(eid("num-stepper", state.label()), 0.85)
            .range(0., 1.)
            .step(0.05)
            .decimals(2)
            .stepper()
            .width(120.);
        let (plain, stepper) = match state {
            ControlState::Normal => (plain, stepper),
            other => (plain.preview(other), stepper.preview(other)),
        };
        row = row.child(plain).child(stepper);
        row.into_any_element()
    });
    let entity_slider = entity.clone();
    let live = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .w(px(520.))
        .child(
            Slider::new("live-slider", gallery.live.slider)
                .range(0., 100.)
                .step(1.)
                .unit("%")
                .on_change(move |value, _, cx| {
                    entity_slider.update(cx, |gallery, cx| {
                        gallery.live.slider = value;
                        cx.notify();
                    })
                }),
        )
        .child(
            NumberField::new("live-number", gallery.live.number)
                .range(40., 240.)
                .unit("px")
                .stepper()
                .width(140.)
                .on_change(move |value, _, cx| {
                    entity.update(cx, |gallery, cx| {
                        gallery.live.number = value;
                        cx.notify();
                    })
                }),
        );
    div()
        .child(section(
            t,
            "Slider",
            "track + exact value with − / + (Shift ×10) · arrows, PageUp/Down, Home/End",
        ))
        .child(sliders)
        .child(section(
            t,
            "Number field",
            "no IME · type digits, Enter applies, Esc cancels, Up/Down step (Shift ×10)",
        ))
        .child(fields)
        .child(section(t, "Live", "drag, click the track, type a number"))
        .child(live)
        .into_any_element()
}
