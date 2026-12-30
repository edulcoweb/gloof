//! "Choice cards and segmented control" page, and the grid of illustrated choices.

use crate::choice_cards::{Choice, ChoiceCards};
use crate::icon_grid::{IconChoice, IconGrid, Picture};
use crate::interaction::ControlState;
use crate::playback::Playhead;
use crate::preview_cards::{PreviewCards, PreviewChoice};
use crate::segmented::Segmented;
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{eid, section, states_list};

fn theme_options() -> Vec<Choice> {
    vec![
        Choice::new("dark", "Dark").description("Follows the shell palette"),
        Choice::new("light", "Light").description("Bright surfaces"),
        Choice::new("auto", "Automatic").description("Matches Windows"),
    ]
}

fn density_options() -> Vec<Choice> {
    vec![
        Choice::new("a", "Compact"),
        Choice::new("b", "Comfortable"),
        Choice::new("c", "Spacious"),
    ]
}

/// Popup alignments: a rectangle set at the start, center or end of a trigger.
fn alignment_options() -> Vec<IconChoice> {
    let sketch = |x: f32| {
        Picture::new(
            format!(
                r##"<rect x="1.5" y="1.5" width="45" height="29" rx="3.5" fill="none" stroke="#8a8f98" stroke-width="1.5"/><rect x="21" y="24" width="6" height="5" rx="1.5" fill="#c9cdd8"/><rect x="{x}" y="8" width="18" height="11" rx="2" fill="#be61ce"/>"##
            ),
            "0 0 48 32",
            48.,
            32.,
        )
    };
    vec![
        IconChoice::new("start", "Start")
            .description("Aligned on the trigger's start edge")
            .picture(sketch(21.)),
        IconChoice::new("center", "Center")
            .note("default")
            .picture(sketch(15.)),
        IconChoice::new("end", "End").picture(sketch(9.)),
        IconChoice::new("none", "Label only").disabled(true),
    ]
}

/// The cards of the « Preview cards » section: each demonstration is a bar that fills over its
/// length; reduced motion shows it full.
fn preview_cards(id: &'static str, selected: &str) -> PreviewCards {
    let lengths = [1_600_u32, 2_400, 3_200];
    let mut cards = PreviewCards::new(id, move |index, head, _, cx| {
        let t = crate::tokens::tokens(cx);
        let share = match head {
            Playhead::Rest => 0.,
            Playhead::Reduced => 1.,
            Playhead::Playing(elapsed) => {
                (elapsed.as_secs_f32() * 1_000. / lengths[index] as f32).min(1.)
            }
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(120.))
                    .h(px(6.))
                    .rounded_full()
                    .bg(t.colors.border)
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(share))
                            .rounded_full()
                            .bg(t.colors.primary_400),
                    ),
            )
            .into_any_element()
    })
    .selected(selected.to_owned());
    for (index, name) in ["Short", "Medium", "Long"].into_iter().enumerate() {
        let mut card = PreviewChoice::new(name.to_lowercase(), name).demo(lengths[index]);
        if index == 0 {
            card = card.note("Default");
        }
        cards = cards.choice(card);
    }
    cards
}

pub fn render(gallery: &Gallery, t: &Tokens, cx: &mut Context<Gallery>) -> AnyElement {
    let entity = cx.entity();
    let cards = states_list(t, 700., |state| {
        let cards = ChoiceCards::new(eid("cards", state.label()))
            .choices(theme_options())
            .selected("dark");
        match state {
            ControlState::Normal => cards,
            other => cards.preview(other, 1),
        }
        .into_any_element()
    });
    let segments = states_list(t, 420., |state| {
        let segmented = Segmented::new(eid("seg", state.label()))
            .choices(density_options())
            .selected("a");
        match state {
            ControlState::Normal => segmented,
            other => segmented.preview(other, 1),
        }
        .into_any_element()
    });
    let grids = states_list(t, 520., |state| {
        let grid = IconGrid::new(eid("grid", state.label()))
            .choices(alignment_options())
            .selected("center");
        match state {
            ControlState::Normal => grid,
            other => grid.preview(other, 0),
        }
        .into_any_element()
    });
    let live = div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(12.))
        .child(
            div().w(px(700.)).child(
                ChoiceCards::new("live-cards")
                    .choices(theme_options())
                    .selected(gallery.live.card.clone())
                    .on_select({
                        let entity = entity.clone();
                        move |id, _, cx| {
                            let id = id.clone();
                            entity.update(cx, |gallery, cx| {
                                gallery.live.card = id;
                                cx.notify();
                            })
                        }
                    }),
            ),
        )
        .child(
            Segmented::new("live-seg")
                .choices(density_options())
                .selected(gallery.live.segment.clone())
                .on_select(move |id, _, cx| {
                    let id = id.clone();
                    entity.update(cx, |gallery, cx| {
                        gallery.live.segment = id;
                        cx.notify();
                    })
                }),
        );
    div()
        .child(section(
            t,
            "Choice cards",
            "fewer than 4 options · arrows move the choice",
        ))
        .child(cards)
        .child(section(t, "Segmented control", "short labels on one line"))
        .child(segments)
        .child(section(
            t,
            "Icon grid",
            "visual enumerations · picture, label, tooltip · arrows move the choice",
        ))
        .child(grids)
        .child(section(
            t,
            "Preview cards",
            "a preview that plays on hover and focus · the selected card plays on arrival, three times at most · reduced motion shows the end state",
        ))
        .child(
            div().w(px(420.)).child(
                preview_cards("preview-cards", "short")
                    .preview(ControlState::Hover, 1)
                    .frozen(1, std::time::Duration::from_millis(1_200)),
            ),
        )
        .child(section(t, "Live", "interactive in the window"))
        .child(live)
        .into_any_element()
}
