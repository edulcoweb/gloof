//! Checkbox: 16 px, check mark or dash (mixed state). Space and Enter toggle it; a click on the
//! label does too.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::interaction::{ControlState, Look, Looks, event_is_activation, ring, stateful};
use crate::switch::OnToggle;
use crate::tokens::{Tokens, mix_hsla, tokens};

/// Value of a box: unchecked, checked, or mixed (partial selection of a group).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Checked {
    #[default]
    No,
    Yes,
    Mixed,
}

impl Checked {
    /// Value after a click: a mixed box becomes checked.
    pub fn toggled(self) -> bool {
        matches!(self, Checked::No | Checked::Mixed)
    }

    pub fn is_on(self) -> bool {
        !matches!(self, Checked::No)
    }
}

impl From<bool> for Checked {
    fn from(value: bool) -> Self {
        if value { Checked::Yes } else { Checked::No }
    }
}

pub fn checkbox_looks(checked: Checked, t: &Tokens) -> Looks {
    raw_checkbox_looks(checked, t)
        .bounded(t)
        .legible(t)
        .focusable(t)
}

fn raw_checkbox_looks(checked: Checked, t: &Tokens) -> Looks {
    let c = &t.colors;
    let (normal, hover, focus) = if checked.is_on() {
        (
            Look {
                bg: c.primary_600,
                border: c.primary_400,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.primary_500,
                border: c.primary_300,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.primary_600,
                border: c.primary_200,
                text: c.text_strong,
                ring: Some(ring(c.focus_ring)),
                opacity: 1.,
            },
        )
    } else {
        (
            Look {
                bg: c.field_bg,
                border: c.border,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.surface,
                border: c.primary_500,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.field_bg,
                border: c.primary_600,
                text: c.text_strong,
                ring: Some(ring(c.focus_ring)),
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
            bg: if checked.is_on() {
                mix_hsla(c.danger, 70., c.bg)
            } else {
                mix_hsla(c.danger, 10., c.field_bg)
            },
            ..normal.clone()
        },
        normal,
        hover,
        focus,
    }
}

#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: Checked,
    label: Option<SharedString>,
    disabled: bool,
    error: bool,
    preview: Option<ControlState>,
    on_toggle: Option<OnToggle>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, checked: impl Into<Checked>) -> Self {
        Self {
            id: id.into(),
            checked: checked.into(),
            label: None,
            disabled: false,
            error: false,
            preview: None,
            on_toggle: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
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

    pub fn preview(mut self, state: ControlState) -> Self {
        self.preview = Some(state);
        self
    }

    /// Receives the new value (`true` = checked).
    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let style = checkbox_looks(self.checked, &t).style(self.disabled, self.error, self.preview);
        let disabled = style.state == ControlState::Disabled;
        let next = self.checked.toggled();
        let mark = match self.checked {
            Checked::No => None,
            Checked::Yes => Some(Icon::Check),
            Checked::Mixed => Some(Icon::Minus),
        };
        let boxed = div()
            .id((self.id.clone(), "box"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(16.))
            .border_1()
            .rounded(px(4.))
            .when_some(mark, |b, which| {
                b.child(icon(which, px(14.)).text_color(style.base.text))
            });
        let mut boxed = if disabled {
            boxed.cursor_not_allowed()
        } else {
            boxed.cursor_pointer().tab_index(0)
        };
        boxed = stateful(boxed, &style);
        let toggle = self.on_toggle.filter(|_| !disabled);
        if let Some(handler) = toggle.clone() {
            boxed = boxed.on_key_down(move |event, window, cx| {
                if event_is_activation(event) {
                    handler(next, window, cx);
                    cx.stop_propagation();
                }
            });
        }
        let mut row = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(8.))
            .child(boxed);
        if let Some(label) = self.label {
            row = row.child(
                div()
                    .text_size(px(t.typography.body))
                    .text_color(t.colors.text)
                    .child(label),
            );
        }
        if let Some(handler) = toggle {
            row = row
                .cursor_pointer()
                .on_click(move |_, window, cx| handler(next, window, cx));
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_resolves_to_checked() {
        assert!(Checked::Mixed.toggled());
        assert!(Checked::No.toggled());
        assert!(!Checked::Yes.toggled());
        assert!(Checked::Mixed.is_on());
        assert_eq!(Checked::from(true), Checked::Yes);
    }

    #[test]
    fn checked_box_is_filled_and_unchecked_is_a_field() {
        let t = Tokens::fallback();
        let on = checkbox_looks(Checked::Yes, &t);
        let off = checkbox_looks(Checked::No, &t);
        assert_eq!(on.normal.bg, t.colors.primary_600);
        assert_eq!(off.normal.bg, t.colors.field_bg);
        assert_eq!(on.error.border, t.colors.danger);
        assert!(off.focus.ring.is_some());
    }
}
