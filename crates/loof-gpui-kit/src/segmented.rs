//! Segmented control: single choice among a few short labels, on a single line
//! (`.seg` of the mockups). Same keys as the choice cards: one Tab stop, left and right
//! arrows, Home/End, Enter/Space.

use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
};

use crate::choice_cards::{Choice, OnSelect, selected_index};
use crate::icons::icon;
use crate::interaction::{Axis, ControlState, Look, Looks, event_is_activation, ring, stateful};
use crate::roving;
use crate::tokens::{Tokens, mix, tokens};
use crate::tooltip::tooltip_text;

/// How much of the primary color the chosen segment's fill takes, in percent.
const CHOSEN_TINT: f32 = 30.;

/// Look of a segment.
pub fn segment_looks(selected: bool, t: &Tokens) -> Looks {
    raw_segment_looks(selected, t).legible(t).focusable(t)
}

fn raw_segment_looks(selected: bool, t: &Tokens) -> Looks {
    let c = &t.colors;
    // The chosen segment carries the selected border (a tint of the primary color) around its
    // fill, and a fill stronger than `control_bg_selected`: side by side with its neighbours, that
    // one does not say which is on. Local, since the shared token also lies
    // under muted text, which would lose its contrast.
    let chosen: gpui::Hsla = mix(t.palette.primary_500, CHOSEN_TINT, t.palette.raised).into();
    let (normal, hover) = if selected {
        (
            Look {
                bg: chosen,
                border: c.control_border_selected,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: chosen,
                border: c.control_border_selected,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
        )
    } else {
        (
            Look {
                bg: c.control_bg_rest,
                border: c.control_bg_rest,
                text: c.text_muted,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_hover,
                border: c.control_bg_hover,
                text: c.text,
                ring: None,
                opacity: 1.,
            },
        )
    };
    let focus = Look {
        border: c.primary_600,
        ring: Some(ring(c.focus_ring)),
        text: c.text_strong,
        ..normal.clone()
    };
    Looks {
        disabled: Look {
            opacity: 0.42,
            ..normal.clone()
        },
        // The error shows on the group's frame (red), not on each segment.
        error: normal.clone(),
        normal,
        hover,
        focus,
    }
}

#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    choices: Vec<Choice>,
    selected: Option<SharedString>,
    accent: bool,
    disabled: bool,
    error: bool,
    /// Takes the whole available width, the segments sharing it in equal parts.
    fill: bool,
    /// Height of the segments (px); `None`: the kit's compact height.
    height: Option<f32>,
    preview: Option<(ControlState, usize)>,
    on_select: Option<OnSelect>,
}

impl Segmented {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            choices: Vec::new(),
            selected: None,
            accent: false,
            disabled: false,
            error: false,
            fill: false,
            height: None,
            preview: None,
            on_select: None,
        }
    }

    /// The control takes the whole width of its container and its segments share it in equal
    /// parts (the HSV / OKLCH segment of a popover, a filter bar).
    /// The chosen segment in the primary color: where what it says must not be missed.
    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }

    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// Segments of `height` px (the height of a field with buttons, 34 px, when it sits beside a
    /// field).
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn choice(mut self, choice: Choice) -> Self {
        self.choices.push(choice);
        self
    }

    pub fn choices(mut self, choices: impl IntoIterator<Item = Choice>) -> Self {
        self.choices.extend(choices);
        self
    }

    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = Some(id.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Freezes a state: hover and focus apply to the segment `index`, disabled and error to the
    /// group.
    pub fn preview(mut self, state: ControlState, index: usize) -> Self {
        self.preview = Some((state, index));
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let count = self.choices.len();
        let active = selected_index(&self.choices, self.selected.as_ref());
        let handles = roving::handles((self.id.clone(), "focus"), count, active, window, cx);
        let enabled: Vec<bool> = self
            .choices
            .iter()
            .map(|choice| !choice.disabled && !self.disabled)
            .collect();
        let ids: Rc<Vec<SharedString>> = Rc::new(
            self.choices
                .iter()
                .map(|choice| choice.id.clone())
                .collect(),
        );
        let inner_radius = (t.radii.md - 1.).max(0.);
        let fill = self.fill;
        let accent = self.accent;
        let mut row = div()
            .id(self.id.clone())
            .flex()
            .when(fill, |row| row.w_full())
            .when(!fill, |row| row.flex_none())
            .border_1()
            .border_color(
                if self.error || matches!(self.preview, Some((ControlState::Error, _))) {
                    t.colors.danger
                } else {
                    t.colors.control_border_rest
                },
            )
            .rounded(px(t.radii.md));
        for (index, choice) in self.choices.into_iter().enumerate() {
            let selected = active == Some(index);
            // A segment with an icon and no label is a compact icon button. Its description, like
            // that of a labelled segment, is its tooltip.
            let icon_only = choice.label.is_empty() && choice.icon.is_some();
            let forced = match self.preview {
                Some((state @ (ControlState::Hover | ControlState::Focus), at)) => {
                    (at == index).then_some(state)
                }
                Some((state, _)) => Some(state),
                None => None,
            };
            let looks = if accent && selected {
                // Filled and at rest: the frame of the group is the only line around it.
                let mut looks = crate::button::button_looks(crate::button::ButtonKind::Primary, &t);
                looks.normal.border = looks.normal.bg;
                looks.hover = looks.normal.clone();
                looks
            } else {
                segment_looks(selected, &t)
            };
            let style = looks.style(
                self.disabled || choice.disabled,
                false,
                forced.filter(|state| *state != ControlState::Error),
            );
            let live = enabled[index] && style.state != ControlState::Disabled;
            let mut segment = div()
                .id((self.id.clone(), index.to_string()))
                .track_focus(&handles[index])
                .flex()
                .items_center()
                .when(fill, |s| s.flex_1().justify_center())
                .gap(px(if icon_only { 0. } else { 6. }))
                .px(px(if icon_only { 7. } else { 11. }))
                .h(px(self.height.unwrap_or(t.spacing.control_height_sm)))
                .text_size(px(t.typography.small))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .border_1()
                .when(index == 0, |s| s.rounded_l(px(inner_radius)))
                .when(index + 1 == count, |s| s.rounded_r(px(inner_radius)));
            segment = if live {
                segment.cursor_pointer()
            } else {
                segment.cursor_not_allowed()
            };
            segment = stateful(segment, &style);
            if let Some(tip) = choice.description.clone() {
                segment = segment.tooltip(tooltip_text(tip));
            }
            if live && let Some(handler) = self.on_select.clone() {
                let id = choice.id.clone();
                let key_id = id.clone();
                let key_handler = handler.clone();
                let ids = ids.clone();
                let enabled = enabled.clone();
                let handles = handles.clone();
                segment = segment
                    .on_click(move |event, window, cx| {
                        // The key down below already activated: ignore GPUI's key-up keyboard click.
                        if !event.is_keyboard() {
                            handler(&id, window, cx);
                        }
                    })
                    .on_key_down(move |event, window, cx| {
                        if event_is_activation(event) {
                            key_handler(&key_id, window, cx);
                            cx.stop_propagation();
                        } else if let Some(target) = roving::navigate(
                            event,
                            Axis::Horizontal,
                            Some(index),
                            &enabled,
                            &handles,
                            window,
                        ) {
                            key_handler(&ids[target], window, cx);
                            cx.stop_propagation();
                        }
                    });
            }
            // The icon of the chosen segment is orchid (the selector of a compose shape).
            let glyph_color = if icon_only && selected && !accent {
                t.colors.accent_text
            } else {
                style.base.text
            };
            if index > 0 {
                row = row.child(div().w(px(1.)).flex_none().bg(t.colors.control_border_rest));
            }
            row = row.child(
                segment
                    .when_some(choice.icon, |s, which| {
                        s.child(icon(which, px(14.)).text_color(glyph_color))
                    })
                    .when(!icon_only, |s| s.child(choice.label)),
            );
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_segment_is_tinted_and_neighbours_are_muted() {
        let t = Tokens::fallback();
        let on = segment_looks(true, &t);
        let off = segment_looks(false, &t);
        assert_ne!(on.normal.bg, t.colors.control_bg_selected, "stronger");
        assert_eq!(on.normal.border, t.colors.control_border_selected);
        assert_eq!(off.normal.text, t.colors.text_muted);
        assert_eq!(off.hover.bg, t.colors.control_bg_hover);
        assert!(on.focus.ring.is_some());
    }
}
