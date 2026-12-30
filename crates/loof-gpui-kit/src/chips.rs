//! Checkable chips: several choices at once among short labels, one chip per choice, on as
//! many lines as the width asks. The chips wear the looks of the segments ([`crate::segmented`]):
//! a chosen chip is tinted and carries a check mark, the others are muted. `min` keeps that many
//! chosen: a chosen chip that would leave fewer does not uncheck.
//!
//! Keyboard: one Tab stop (the first chosen chip), left and right arrows, Home and End move the
//! focus without changing anything, Space and Enter check or uncheck the focused chip.

use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
};

use crate::choice_cards::Choice;
use crate::icons::{Icon, icon};
use crate::interaction::{
    Axis, ControlState, Look, Looks, StateStyle, event_is_activation, stateful,
};
use crate::roving;
use crate::segmented::segment_looks;
use crate::tokens::{Tokens, tokens};
use crate::tooltip::tooltip_text;

/// Called with the identifier of the chip checked or unchecked, and whether it is now chosen.
pub type OnToggle = Rc<dyn Fn(&SharedString, bool, &mut Window, &mut App)>;

/// Look of a chip: the segment's, with a border of its own, since a chip stands alone.
pub fn chip_looks(chosen: bool, t: &Tokens) -> Looks {
    let mut looks = segment_looks(chosen, t);
    if !chosen {
        let c = &t.colors;
        looks.normal.border = c.control_border_rest;
        looks.hover.border = c.control_border_hover;
        looks.disabled.border = c.control_border_rest;
    }
    looks
}

#[derive(IntoElement)]
pub struct Chips {
    id: ElementId,
    choices: Vec<Choice>,
    chosen: Vec<SharedString>,
    min: usize,
    /// What the chip that cannot be unchecked says in its tooltip.
    kept_tip: Option<SharedString>,
    disabled: bool,
    inherited: bool,
    /// Chips stand against the right edge, on every line they wrap to.
    end: bool,
    preview: Option<(ControlState, usize)>,
    on_toggle: Option<OnToggle>,
}

impl Chips {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            choices: Vec::new(),
            chosen: Vec::new(),
            min: 0,
            kept_tip: None,
            disabled: false,
            inherited: false,
            end: false,
            preview: None,
            on_toggle: None,
        }
    }

    pub fn choices(mut self, choices: impl IntoIterator<Item = Choice>) -> Self {
        self.choices.extend(choices);
        self
    }

    /// The identifiers of the chosen chips.
    pub fn chosen(mut self, chosen: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.chosen = chosen.into_iter().map(Into::into).collect();
        self
    }

    /// The fewest chips that stay chosen, and what the chip kept chosen says when it is pointed at.
    pub fn min(mut self, min: usize, kept_tip: impl Into<SharedString>) -> Self {
        self.min = min;
        self.kept_tip = Some(kept_tip.into());
        self
    }

    /// The chips stand against the right edge of their line, as the control of every other row
    /// does, each wrapped line ending there too.
    pub fn align_end(mut self) -> Self {
        self.end = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The chips show an inherited value and stay editable: dashed borders, the chosen
    /// chips on `raised` with their label in `text`, the others in `text-muted`.
    pub fn editable_inherited(mut self, inherited: bool) -> Self {
        self.inherited = inherited;
        self
    }

    /// Freezes a state: hover and focus apply to the chip `index`, disabled to all of them.
    pub fn preview(mut self, state: ControlState, index: usize) -> Self {
        self.preview = Some((state, index));
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(&SharedString, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

/// The inherited look of a chip: dashed, the chosen one readable on `raised`, the others muted.
fn inherited_look(style: &mut StateStyle, chosen: bool, t: &Tokens) {
    if style.state != ControlState::Normal {
        return;
    }
    let c = &t.colors;
    style.dashed = true;
    style.base = if chosen {
        Look {
            bg: c.raised,
            border: c.text_muted,
            text: c.text,
            ..style.base.clone()
        }
    } else {
        Look {
            border: c.border_subtle,
            text: c.text_muted,
            ..style.base.clone()
        }
    };
}

impl RenderOnce for Chips {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let count = self.choices.len();
        let chosen: Vec<bool> = self
            .choices
            .iter()
            .map(|choice| self.chosen.contains(&choice.id))
            .collect();
        let chosen_count = chosen.iter().filter(|on| **on).count();
        let first_chosen = chosen.iter().position(|on| *on);
        let handles = roving::handles((self.id.clone(), "focus"), count, first_chosen, window, cx);
        let enabled: Vec<bool> = self
            .choices
            .iter()
            .map(|choice| !choice.disabled && !self.disabled)
            .collect();
        let mut row = div()
            .id(self.id.clone())
            .w_full()
            .flex()
            .flex_wrap()
            .when(self.end, |row| row.justify_end())
            .gap(px(t.spacing.sm));
        for (index, choice) in self.choices.into_iter().enumerate() {
            let on = chosen[index];
            // Unchecking this chip would leave fewer than `min` chosen: it stays.
            let kept = on && chosen_count <= self.min;
            let forced = match self.preview {
                Some((state @ (ControlState::Hover | ControlState::Focus), at)) => {
                    (at == index).then_some(state)
                }
                Some((state, _)) => Some(state),
                None => None,
            };
            let mut style = chip_looks(on, &t).style(!enabled[index], false, forced);
            if self.inherited {
                inherited_look(&mut style, on, &t);
            }
            let live = enabled[index] && style.state != ControlState::Disabled;
            let mut chip = div()
                .id((self.id.clone(), index.to_string()))
                .track_focus(&handles[index])
                .flex()
                .items_center()
                .gap(px(t.spacing.xs))
                .px(px(t.spacing.md + t.spacing.xxs))
                .h(px(t.spacing.control_height_sm))
                .rounded(px(t.radii.pill))
                .border_1()
                .text_size(px(t.typography.small))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap();
            chip = if live && !kept {
                chip.cursor_pointer()
            } else if live {
                chip.cursor_default()
            } else {
                chip.cursor_not_allowed()
            };
            chip = stateful(chip, &style);
            let tip = if kept {
                self.kept_tip.clone()
            } else {
                choice.description.clone()
            };
            if let Some(tip) = tip {
                chip = chip.tooltip(tooltip_text(tip));
            }
            if live && let Some(handler) = self.on_toggle.clone() {
                let id = choice.id.clone();
                let key_id = id.clone();
                let key_handler = handler.clone();
                let enabled = enabled.clone();
                let handles = handles.clone();
                chip = chip
                    .on_click(move |event, window, cx| {
                        // The key down below already toggled: ignore GPUI's key-up keyboard click.
                        if !event.is_keyboard() && !kept {
                            handler(&id, !on, window, cx);
                        }
                    })
                    .on_key_down(move |event, window, cx| {
                        if event_is_activation(event) {
                            if !kept {
                                key_handler(&key_id, !on, window, cx);
                            }
                            cx.stop_propagation();
                        } else if roving::navigate(
                            event,
                            Axis::Horizontal,
                            Some(index),
                            &enabled,
                            &handles,
                            window,
                        )
                        .is_some()
                        {
                            cx.stop_propagation();
                        }
                    });
            }
            let mark = icon(Icon::Check, px(12.)).text_color(style.base.text);
            row = row.child(
                chip.when(on, |chip| chip.child(mark))
                    .when_some(choice.icon, |chip, which| {
                        chip.child(icon(which, px(14.)).text_color(style.base.text))
                    })
                    .child(choice.label),
            );
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_off_has_a_border_of_its_own_and_a_chip_on_is_tinted() {
        let t = Tokens::fallback();
        let off = chip_looks(false, &t);
        let on = chip_looks(true, &t);
        assert_eq!(off.normal.border, t.colors.control_border_rest);
        assert_ne!(off.normal.border, off.normal.bg);
        assert_eq!(on.normal.border, t.colors.control_border_selected);
        assert_eq!(off.normal.text, t.colors.text_muted);
    }
}
