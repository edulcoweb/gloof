//! Choice cards: a single choice among **fewer than four** options that deserve a title and a
//! description. Beyond that, use a dropdown list ([`crate::select`]); for short
//! labels, a segmented control ([`crate::segmented`]).
//!
//! Keyboard: a single Tab stop (the chosen card), arrow keys to choose the neighboring card (the
//! focus follows it), Home/End, Enter and Space choose the focused card.

use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
};

use crate::icons::{Icon, icon};
use crate::interaction::{Axis, ControlState, Look, Looks, event_is_activation, ring, stateful};
use crate::roving;
use crate::tokens::{Tokens, mix_hsla, tokens};

/// An option of a single-choice group (cards, segments).
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: SharedString,
    pub label: SharedString,
    pub description: Option<SharedString>,
    pub icon: Option<Icon>,
    pub disabled: bool,
}

impl Choice {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            description: None,
            icon: None,
            disabled: false,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Selection callback: receives the identifier of the chosen option.
pub type OnSelect = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// Index of the option with identifier `selected`.
pub fn selected_index(choices: &[Choice], selected: Option<&SharedString>) -> Option<usize> {
    let selected = selected?;
    choices.iter().position(|choice| &choice.id == selected)
}

/// Look of a card depending on whether it is chosen or not.
pub fn card_looks(selected: bool, t: &Tokens) -> Looks {
    raw_card_looks(selected, t)
        .bounded(t)
        .legible(t)
        .focusable(t)
}

fn raw_card_looks(selected: bool, t: &Tokens) -> Looks {
    let c = &t.colors;
    let focus_ring = ring(c.focus_ring);
    let (normal, hover, focus) = if selected {
        (
            Look {
                bg: c.control_bg_selected,
                border: c.control_border_selected,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: mix_hsla(c.primary_500, 18., c.raised),
                border: c.primary_500,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_selected,
                border: c.primary_400,
                text: c.text_strong,
                ring: Some(focus_ring),
                opacity: 1.,
            },
        )
    } else {
        (
            Look {
                bg: c.control_bg_rest,
                border: c.control_border_rest,
                text: c.text,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_hover,
                border: c.control_border_hover,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_rest,
                border: c.primary_600,
                text: c.text_strong,
                ring: Some(focus_ring),
                opacity: 1.,
            },
        )
    };
    Looks {
        disabled: Look {
            opacity: 0.42,
            ..normal.clone()
        },
        error: Look {
            border: c.danger,
            bg: mix_hsla(c.danger, 8., normal.bg),
            ..normal.clone()
        },
        normal,
        hover,
        focus,
    }
}

#[derive(IntoElement)]
pub struct ChoiceCards {
    id: ElementId,
    choices: Vec<Choice>,
    selected: Option<SharedString>,
    disabled: bool,
    inherited: bool,
    editable_inherited: bool,
    error: bool,
    preview: Option<(ControlState, usize)>,
    on_select: Option<OnSelect>,
}

impl ChoiceCards {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            choices: Vec::new(),
            selected: None,
            disabled: false,
            inherited: false,
            editable_inherited: false,
            error: false,
            preview: None,
            on_select: None,
        }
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

    /// The control shows an inherited, locked value: no gesture edits it, it
    /// stays readable (value in `text-muted`, dashed border).
    pub fn inherited(mut self, inherited: bool) -> Self {
        self.inherited = inherited;
        self.disabled |= inherited;
        self
    }

    /// The control shows an inherited value and stays editable: the muted value and
    /// the dashed border of [`inherited`](Self::inherited), without the lock.
    pub fn editable_inherited(mut self, inherited: bool) -> Self {
        self.inherited = inherited;
        self.editable_inherited = inherited;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// No valid choice (missing value): red frames.
    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Freezes a state: hover and focus apply to the card `index`, disabled and error to the group.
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

impl RenderOnce for ChoiceCards {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        debug_assert!(
            self.choices.len() < 4,
            "choice cards: fewer than 4 options (otherwise a dropdown list)"
        );
        let t = tokens(cx);
        let active = selected_index(&self.choices, self.selected.as_ref());
        let handles = roving::handles(
            (self.id.clone(), "focus"),
            self.choices.len(),
            active,
            window,
            cx,
        );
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
        let mut row = div().id(self.id.clone()).flex().gap(px(8.)).w_full();
        for (index, choice) in self.choices.into_iter().enumerate() {
            let selected = active == Some(index);
            let forced = match self.preview {
                Some((state @ (ControlState::Hover | ControlState::Focus), at)) => {
                    (at == index).then_some(state)
                }
                Some((state, _)) => Some(state),
                None => None,
            };
            // Locked and inherited: the chosen card is on `raised` with a dashed `text-muted` border and its
            // title in `text`; the others keep a dashed `border-subtle` border.
            let locked = if selected {
                Look {
                    bg: t.colors.raised,
                    border: t.colors.text_muted,
                    text: t.colors.text,
                    ring: None,
                    opacity: 1.,
                }
            } else {
                Look {
                    bg: t.colors.control_bg_rest,
                    border: t.colors.border_subtle,
                    text: t.colors.text_muted,
                    ring: None,
                    opacity: 1.,
                }
            };
            let style = card_looks(selected, &t).inheriting_style_with(
                self.inherited,
                self.editable_inherited,
                self.disabled || choice.disabled,
                self.error,
                forced,
                locked,
            );
            let live = enabled[index] && style.state != ControlState::Disabled;
            // A "frozen" card must not inherit a real hover.
            let mut card = div()
                .id((self.id.clone(), index.to_string()))
                .track_focus(&handles[index])
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(10.))
                .border_1()
                .rounded(px(t.radii.md));
            card = if live {
                card.cursor_pointer()
            } else {
                card.cursor_not_allowed()
            };
            card = stateful(card, &style);
            if live && let Some(handler) = self.on_select.clone() {
                let id = choice.id.clone();
                let key_id = id.clone();
                let key_handler = handler.clone();
                let ids = ids.clone();
                let enabled = enabled.clone();
                let handles = handles.clone();
                card = card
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
                            Axis::Both,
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
            let title_color = style.base.text;
            let indicator = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(14.))
                .rounded_full()
                .border_1()
                .border_color(if selected {
                    t.colors.primary_400
                } else {
                    t.colors.border
                })
                .when(selected, |dot| {
                    dot.child(div().size(px(6.)).rounded_full().bg(t.colors.accent_text))
                });
            card = card
                .when_some(choice.icon, |c, which| {
                    c.child(icon(which, px(18.)).text_color(if selected {
                        t.colors.accent_text
                    } else {
                        t.colors.text_muted
                    }))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(t.typography.body))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(title_color)
                                .child(choice.label),
                        )
                        .when_some(choice.description, |col, text| {
                            col.child(
                                div()
                                    .text_size(px(t.typography.caption))
                                    .text_color(t.colors.text_muted)
                                    .child(text),
                            )
                        }),
                )
                .child(indicator);
            row = row.child(card);
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_index_matches_on_id() {
        let choices = vec![Choice::new("a", "A"), Choice::new("b", "B")];
        assert_eq!(selected_index(&choices, Some(&"b".into())), Some(1));
        assert_eq!(selected_index(&choices, Some(&"zz".into())), None);
        assert_eq!(selected_index(&choices, None), None);
    }

    #[test]
    fn selected_card_uses_the_selected_tone() {
        let t = Tokens::fallback();
        let on = card_looks(true, &t);
        let off = card_looks(false, &t);
        assert_eq!(on.normal.bg, t.colors.control_bg_selected);
        assert_eq!(on.normal.border, t.colors.control_border_selected);
        assert_eq!(off.normal.bg, t.colors.control_bg_rest);
        assert_ne!(on.hover, off.hover);
        assert_eq!(on.error.border, t.colors.danger);
    }
}
