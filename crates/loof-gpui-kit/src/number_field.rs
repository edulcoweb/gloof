//! Simple numeric field: bounded value, keyboard input **without IME** (digits, `.`/`,`,
//! `-`), up/down arrows to change by one step, Enter applies, Escape cancels, losing focus
//! applies. The full text field (IME, selection, clipboard) is the `text_input` module;
//! this one is only its minimal numeric version.
//!
//! # − and + buttons (`.stepper()`)
//!
//! Like the "steppers" of the former Settings (`numberStepperMarkup`): one step = the control's
//! `step` (the registry's), **Shift = ten steps** (like Shift+arrow), the bounds are respected
//! (a button with no travel left fades and does nothing). They are real Tab stops:
//! Enter or Space activates them, the focus ring is an orchid fill; their text and their
//! focus pass the AA contrast audit ([`stepper_looks`]). The field [`crate::slider::Slider`]
//! carries them by default.

use std::rc::Rc;

use gpui::{
    App, Context, ElementId, FocusHandle, FontWeight, IntoElement, MouseButton, RenderOnce,
    SharedString, Subscription, Window, div, prelude::*, px,
};

use crate::field::field_looks;
use crate::icons::{Icon, icon};
use crate::interaction::{
    ControlState, Look, Looks, ValueTone, event_is_activation, is_key, key, ring, stateful,
};
use crate::number::{NumberError, NumberSpec, edit};
use crate::tokens::{Tokens, tokens};

/// Width of a − or + button.
pub const STEPPER_BUTTON_WIDTH: f32 = 30.;

/// Number of steps of a click (or a keyboard activation) on − or +: one, or ten with Shift.
pub const SHIFT_STEPS: i32 = 10;

/// Look of a − or + button: rest on the field's raised plane, hover, and on focus an
/// orchid fill (the button is inside the field, where a ring would be clipped by its neighbor).
pub fn stepper_looks(t: &Tokens) -> Looks {
    raw_stepper_looks(t).legible(t).focusable(t)
}

fn raw_stepper_looks(t: &Tokens) -> Looks {
    let c = &t.colors;
    let normal = Look {
        bg: c.control_bg_rest,
        border: c.border_subtle,
        text: c.text_strong,
        ring: None,
        opacity: 1.,
    };
    Looks {
        hover: Look {
            bg: c.control_bg_hover,
            ..normal.clone()
        },
        focus: Look {
            bg: c.primary_600,
            border: c.primary_300,
            ring: Some(ring(c.focus_ring)),
            ..normal.clone()
        },
        disabled: Look {
            opacity: 0.42,
            ..normal.clone()
        },
        error: normal.clone(),
        normal,
    }
}

/// Change callback: receives the validated value.
pub type OnNumber = Rc<dyn Fn(f64, &mut Window, &mut App)>;

struct FieldState {
    focus: FocusHandle,
    editing: Option<String>,
    error: Option<NumberError>,
    spec: NumberSpec,
    value: f64,
    on_change: Option<OnNumber>,
    on_commit: Option<OnNumber>,
    _blur: Subscription,
}

impl FieldState {
    /// A value is settled (Enter, losing the focus, an arrow, − or +): the field says so twice, as
    /// a change and as the end of the gesture (`on_commit`), in that order.
    fn emit(&self, value: f64, window: &mut Window, cx: &mut App) {
        if let Some(handler) = self.on_change.clone() {
            handler(value, window, cx);
        }
        if let Some(handler) = self.on_commit.clone() {
            handler(value, window, cx);
        }
    }

    /// Applies the input in progress: validates, or keeps the error displayed.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.editing.clone() else {
            return;
        };
        match self.spec.parse(&text) {
            Ok(value) => {
                self.editing = None;
                self.error = None;
                self.emit(value, window, cx);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        self.error = None;
        cx.notify();
    }

    fn step(&mut self, count: i32, window: &mut Window, cx: &mut Context<Self>) {
        let base = self
            .editing
            .as_deref()
            .and_then(|text| self.spec.parse(text).ok())
            .unwrap_or(self.value);
        let next = self.spec.stepped(base, count);
        self.editing = None;
        self.error = None;
        self.emit(next, window, cx);
        cx.notify();
    }

    /// Handles a key; `true` if it was consumed (otherwise it continues toward the actions).
    fn on_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let stroke = &event.keystroke;
        if is_key(stroke, key::ENTER) {
            self.commit(window, cx);
        } else if is_key(stroke, key::ESCAPE) {
            if self.editing.is_none() {
                return false;
            }
            self.cancel(cx);
        } else if is_key(stroke, key::UP) {
            self.step(if stroke.modifiers.shift { 10 } else { 1 }, window, cx);
        } else if is_key(stroke, key::DOWN) {
            self.step(if stroke.modifiers.shift { -10 } else { -1 }, window, cx);
        } else if !(stroke.modifiers.control || stroke.modifiers.platform || stroke.modifiers.alt) {
            let shown = self.spec.format(self.value);
            let Some(text) = edit(
                self.editing.as_deref(),
                &shown,
                &stroke.key,
                stroke.key_char.as_deref(),
            ) else {
                return false;
            };
            self.editing = Some(text);
            self.error = None;
            cx.notify();
        } else {
            return false;
        }
        true
    }
}

#[derive(IntoElement)]
pub struct NumberField {
    id: ElementId,
    value: f64,
    spec: NumberSpec,
    unit: Option<SharedString>,
    stepper: bool,
    width: f32,
    disabled: bool,
    inherited: bool,
    editable_inherited: bool,
    tone: ValueTone,
    error: bool,
    preview: Option<ControlState>,
    on_change: Option<OnNumber>,
    on_commit: Option<OnNumber>,
}

impl NumberField {
    pub fn new(id: impl Into<ElementId>, value: f64) -> Self {
        Self {
            id: id.into(),
            value,
            spec: NumberSpec::default(),
            unit: None,
            stepper: false,
            width: 84.,
            disabled: false,
            inherited: false,
            editable_inherited: false,
            tone: ValueTone::Normal,
            error: false,
            preview: None,
            on_change: None,
            on_commit: None,
        }
    }

    pub fn spec(mut self, spec: NumberSpec) -> Self {
        self.spec = spec;
        self
    }

    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.spec = NumberSpec {
            min,
            max: max.max(min),
            ..self.spec
        };
        self
    }

    pub fn step(mut self, step: f64) -> Self {
        self.spec = self.spec.step(step);
        self
    }

    pub fn decimals(mut self, decimals: usize) -> Self {
        self.spec = self.spec.decimals(decimals);
        self
    }

    /// Unit displayed after the value ("px", "%").
    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    /// − and + buttons on either side (`.stepper` mockup).
    pub fn stepper(mut self) -> Self {
        self.stepper = true;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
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

    /// The tone of the value (see [`ValueTone`]).
    pub fn tone(mut self, tone: ValueTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Freezes a state. `Focus` also shows the input caret.
    pub fn preview(mut self, state: ControlState) -> Self {
        self.preview = Some(state);
        self
    }

    pub fn on_change(mut self, handler: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// The value is settled: Enter, losing the focus, an arrow, − or + (the end of a gesture, which
    /// `on_change` does not tell). It follows `on_change` with the same value, and never fires for
    /// a typing that is still in progress.
    pub fn on_commit(mut self, handler: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        self.on_commit = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for NumberField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let state =
            window.use_keyed_state::<FieldState>((self.id.clone(), "state"), cx, |window, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                let weak = cx.weak_entity();
                let blur = window.on_focus_out(&focus, cx, move |_, window, cx| {
                    weak.update(cx, |state, cx| state.commit(window, cx)).ok();
                });
                FieldState {
                    focus,
                    editing: None,
                    error: None,
                    spec: NumberSpec::default(),
                    value: 0.,
                    on_change: None,
                    on_commit: None,
                    _blur: blur,
                }
            });
        let (focus, editing, typed_error) = state.update(cx, |s, _| {
            s.spec = self.spec;
            s.value = self.value;
            s.on_change = self.on_change.clone();
            s.on_commit = self.on_commit.clone();
            (s.focus.clone(), s.editing.clone(), s.error)
        });
        let focused = focus.is_focused(window);
        let invalid = self.error || typed_error.is_some();
        let forced = self.preview;
        let style = field_looks(&t).inheriting_style(
            self.inherited,
            self.editable_inherited,
            self.disabled,
            invalid,
            forced,
            &t,
        );
        let disabled = style.state == ControlState::Disabled;
        let showing_caret = (focused && !disabled) || forced == Some(ControlState::Focus);
        let text: String = editing.unwrap_or_else(|| self.spec.format(self.value));
        let (label_color, weight) = self.tone.resolve(style.base.text, style.dashed, &t);

        let value_cell = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .font_family(t.typography.mono.clone())
            .text_size(px(t.typography.small))
            .font_weight(weight)
            .text_color(label_color)
            .child(SharedString::from(text))
            .when(showing_caret, |cell| {
                cell.child(div().w(px(1.)).h(px(13.)).bg(t.colors.accent_text))
            })
            .when_some(self.unit.clone(), |cell, unit| {
                cell.child(
                    div()
                        .text_size(px(t.typography.caption))
                        .font_family(t.typography.font.clone())
                        .font_weight(FontWeight::NORMAL)
                        .text_color(t.colors.text_muted)
                        .child(unit),
                )
            });

        let height = if self.stepper {
            t.spacing.control_height
        } else {
            t.spacing.field_height
        };
        let mut field = div()
            .id((self.id.clone(), "field"))
            .flex()
            .flex_none()
            .items_center()
            .h(px(height))
            .w(px(self.width))
            .border_1()
            .rounded(px(if self.stepper {
                t.radii.sm
            } else {
                t.radii.control
            }))
            .track_focus(&focus)
            .cursor_text();
        field = if disabled {
            field.cursor_not_allowed()
        } else {
            field
        };
        field = stateful(field, &style);
        if !disabled {
            let key_state = state.clone();
            let click_focus = focus.clone();
            field = field
                .on_mouse_down(MouseButton::Left, move |_, window, _| {
                    window.focus(&click_focus);
                })
                .on_key_down(move |event, window, cx| {
                    if key_state.update(cx, |s, cx| s.on_key(event, window, cx)) {
                        cx.stop_propagation();
                    }
                });
        }

        if crate::probe::is_on() {
            let probe_id = self.id.clone();
            field = field.child(
                gpui::canvas(
                    move |area, _, _| crate::probe::record(format!("number {probe_id:?}"), area),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        }
        if self.stepper {
            let looks = stepper_looks(&t);
            let style = looks.style(disabled, false, None);
            let spec = self.spec;
            let value = self.value;
            let mini = |id: &'static str, which: Icon, count: i32, left: bool| {
                let state = state.clone();
                let key_state = state.clone();
                // At the end of the range, the button has no travel left: it fades and does
                // nothing.
                let exhausted = spec.at_limit(value, count);
                let tint = if exhausted {
                    t.colors.text_faint
                } else {
                    style.base.text
                };
                let button = div()
                    .id((self.id.clone(), id))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(STEPPER_BUTTON_WIDTH))
                    .h_full()
                    .when(left, |b| b.border_r_1().rounded_l(px(t.radii.sm - 1.)))
                    .when(!left, |b| b.border_l_1().rounded_r(px(t.radii.sm - 1.)));
                let button = if disabled {
                    stateful(button, &style)
                } else {
                    stateful(button.tab_index(0).cursor_pointer(), &style)
                };
                button
                    .when(!disabled, |b| {
                        b.on_click(move |event, window, cx| {
                            let steps = if event.modifiers().shift {
                                SHIFT_STEPS
                            } else {
                                1
                            };
                            state.update(cx, |s, cx| s.step(count * steps, window, cx));
                        })
                        .on_key_down(move |event, window, cx| {
                            if event_is_activation(event) {
                                let steps = if event.keystroke.modifiers.shift {
                                    SHIFT_STEPS
                                } else {
                                    1
                                };
                                key_state.update(cx, |s, cx| s.step(count * steps, window, cx));
                                cx.stop_propagation();
                            }
                        })
                    })
                    .child(icon(which, px(14.)).text_color(tint))
            };
            field
                .child(mini("minus", Icon::Minus, -1, true))
                .child(value_cell)
                .child(mini("plus", Icon::Plus, 1, false))
        } else {
            field.px(px(8.)).child(value_cell)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepper_buttons_have_a_visible_focus_and_distinct_states() {
        let t = Tokens::fallback();
        let looks = stepper_looks(&t);
        assert_ne!(looks.normal.bg, looks.hover.bg);
        assert_ne!(
            looks.normal.bg, looks.focus.bg,
            "the focus shows through the background"
        );
        assert!(looks.focus.ring.is_some());
        assert!(looks.disabled.opacity < 1.);
    }
}
