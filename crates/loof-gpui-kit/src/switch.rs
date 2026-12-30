//! Switch (`.switch` of the mockups): 34×19 px track (30×17 compact), sliding thumb. Space and
//! Enter toggle it when it has focus; a click on the label toggles too.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};

use crate::interaction::{ControlState, Look, Looks, event_is_activation, ring, stateful};
use crate::tokens::{Tokens, mix_hsla, tokens};

/// Value change callback.
pub type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Look of the track; `text` carries the thumb's color.
pub fn switch_looks(checked: bool, t: &Tokens) -> Looks {
    raw_switch_looks(checked, t).bounded(t).focusable(t)
}

fn raw_switch_looks(checked: bool, t: &Tokens) -> Looks {
    let c = &t.colors;
    let (normal, hover, focus) = if checked {
        (
            Look {
                bg: c.primary_700,
                border: c.primary_500,
                text: c.on_accent,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.primary_600,
                border: c.primary_400,
                text: c.on_accent,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.primary_700,
                border: c.primary_400,
                text: c.on_accent,
                ring: Some(ring(c.focus_ring)),
                opacity: 1.,
            },
        )
    } else {
        (
            Look {
                bg: c.control_bg_rest,
                border: c.control_border_rest,
                text: c.text_muted,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_hover,
                border: c.control_border_hover,
                text: c.text,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_rest,
                border: c.primary_400,
                text: c.text_muted,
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
            bg: mix_hsla(c.danger, 10., normal.bg),
            ring: None,
            ..normal.clone()
        },
        normal,
        hover,
        focus,
    }
}

/// Two-position switch, with an optional label on the right.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    compact: bool,
    disabled: bool,
    inherited: bool,
    editable_inherited: bool,
    error: bool,
    preview: Option<ControlState>,
    on_toggle: Option<OnToggle>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            label: None,
            compact: false,
            disabled: false,
            inherited: false,
            editable_inherited: false,
            error: false,
            preview: None,
            on_toggle: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// 30×17 px, for dense rows.
    pub fn compact(mut self) -> Self {
        self.compact = true;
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

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    pub fn preview(mut self, state: ControlState) -> Self {
        self.preview = Some(state);
        self
    }

    /// Receives the new value; the application stores it in its model.
    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        // Locked and inherited: never orchid. A dashed track on `raised` (on) or `surface` (off), a thumb in
        // `text-muted` (on) or `border` (off).
        // Inherited and live, a switch that is on must still read on at a glance: its track
        // keeps a quieter orchid and a bright thumb, the dashed border alone says it follows.
        let live_on = self.checked && self.editable_inherited && !self.disabled;
        let locked = Look {
            bg: if live_on {
                mix_hsla(t.colors.primary_700, 55., t.colors.raised)
            } else if self.checked {
                t.colors.raised
            } else {
                t.colors.surface
            },
            border: if live_on {
                t.colors.primary_500
            } else {
                t.colors.border
            },
            text: if live_on {
                t.colors.on_accent
            } else if self.checked {
                t.colors.text_muted
            } else {
                t.colors.border
            },
            ring: None,
            opacity: 1.,
        };
        let style = switch_looks(self.checked, &t).inheriting_style_with(
            self.inherited,
            self.editable_inherited,
            self.disabled,
            self.error,
            self.preview,
            locked,
        );
        let disabled = style.state == ControlState::Disabled;
        let (width, height, thumb, travel) = if self.compact {
            (30., 17., 11., 13.)
        } else {
            (34., 19., 13., 15.)
        };
        let checked = self.checked;
        let thumb_color = style.base.text;
        let track = div()
            .id((self.id.clone(), "track"))
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .border_1()
            .rounded_full()
            .child(
                div()
                    .absolute()
                    .top(px((height - 2. - thumb) / 2.))
                    .left(px(2. + if checked { travel } else { 0. }))
                    .size(px(thumb))
                    .rounded_full()
                    .bg(thumb_color),
            );
        let mut track = if disabled {
            track.cursor_not_allowed()
        } else {
            track.cursor_pointer().tab_index(0)
        };
        track = stateful(track, &style);
        let toggle = self.on_toggle.filter(|_| !disabled);
        if let Some(handler) = toggle.clone() {
            track = track.on_key_down(move |event, window, cx| {
                if event_is_activation(event) {
                    handler(!checked, window, cx);
                    cx.stop_propagation();
                }
            });
        }
        let mut row = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(8.))
            .child(track);
        if let Some(label) = self.label {
            row = row.child(
                div()
                    .text_size(px(t.typography.small))
                    .text_color(if disabled {
                        t.colors.text_muted
                    } else {
                        t.colors.text
                    })
                    .child(label),
            );
        }
        if let Some(handler) = toggle {
            row = row
                .cursor_pointer()
                .on_click(move |_, window, cx| handler(!checked, window, cx));
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_track_is_orchid_and_unchecked_is_neutral() {
        let t = Tokens::fallback();
        let on = switch_looks(true, &t);
        let off = switch_looks(false, &t);
        assert_eq!(on.normal.bg, t.colors.primary_700);
        assert_eq!(on.normal.text, t.colors.on_accent);
        assert_eq!(off.normal.bg, t.colors.control_bg_rest);
        assert_ne!(on.normal, off.normal);
        for looks in [&on, &off] {
            assert!(looks.focus.ring.is_some());
            assert!(looks.disabled.opacity < 1.);
            assert_eq!(looks.error.border, t.colors.danger);
        }
    }
}
