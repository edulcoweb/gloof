//! Slider with numeric field: track, fill, sliding thumb, and on the right a
//! [`NumberField`] (can be disabled) that shows and accepts the exact value.
//!
//! Mouse: a press on the track sets the value, the drag follows it even outside the track.
//! Keyboard (track focused): arrows ±1 step, Page ±10 steps, Home/End at the bounds.
//!
//! `on_change` fires for every value on the way (the live preview); `on_commit` fires once when the
//! gesture ends: at the release of the pointer, after a key press, and at Enter or blur of the
//! field. A write that wants one history step per gesture listens to `on_commit`.
//!
//! A `−` and a `+` button stand on each side of the track: one step per click (the track's
//! step, the row's `slider_step` when it has one, else its `step`), press-and-hold repeats
//! ([`HOLD_DELAY`], then every [`HOLD_REPEAT`]), a button with no travel left is disabled
//! ([`nudge`]). They are pointer helpers: the keyboard has the arrows of the track and the field. The
//! field then has no buttons of its own (each piece once); `.without_steps()` removes the side
//! buttons, and the field gets its own back unless `.plain_field()` says otherwise (see
//! [`crate::number_field`]).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Bounds, DispatchPhase, ElementId, FocusHandle, IntoElement, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, RenderOnce, SharedString, Window, canvas, div, prelude::*, px, relative,
};

use crate::icons::{Icon, icon};
use crate::interaction::{ControlState, Look, Looks, ValueTone, ring, stateful};
use crate::number::NumberSpec;
use crate::number_field::{NumberField, OnNumber, stepper_looks};
use crate::tokens::{Tokens, alpha_hsla, tokens};
use crate::tooltip::tooltip_text;

const THUMB: f32 = 14.;
/// The side of a `−` or `+` button of the track (the track's height).
const STEP_BUTTON: f32 = 20.;
/// The side of the area a `−` or `+` button answers in, centred on its place.
const STEP_TARGET: f32 = 24.;

/// The gap between a side button and the track, and between `+` and the field that follows it: the
/// same on both sides of each button (owner's review of 20 Nov).
fn step_gap(t: &Tokens) -> f32 {
    t.spacing.xs
}

/// The narrowest the track and its two side buttons get: the buttons never leave their group to
/// stand on the field when a row is short of room.
fn steps_min_width(t: &Tokens, min_track: f32) -> f32 {
    min_track + 2. * (STEP_BUTTON + step_gap(t))
}
/// A held `−` or `+` waits this long before it repeats...
pub const HOLD_DELAY: Duration = Duration::from_millis(400);
/// ...then steps again at this pace while it stays held.
pub const HOLD_REPEAT: Duration = Duration::from_millis(60);

/// The value one press of a side button gives: one step of `spec` toward `max` (`direction` > 0) or
/// `min` (< 0), aligned on the step's grid and kept within the bounds. `None` when the step leads
/// nowhere (the value is at that bound): the button is disabled.
pub fn nudge(spec: &NumberSpec, value: f64, direction: i32) -> Option<f64> {
    if direction == 0 || spec.at_limit(value, direction.signum()) {
        return None;
    }
    let next = spec.stepped(value, direction.signum());
    ((next - value).abs() > f64::EPSILON).then_some(next)
}

/// A press-and-hold on a side button: the epoch of the hold in progress (a new press or the release
/// ends the one before) and the last value it sent, which the release commits once.
#[derive(Default)]
struct Hold {
    epoch: Cell<u64>,
    held: Cell<bool>,
    last: Cell<Option<f64>>,
}

impl Hold {
    /// A press that sent `value`: a new hold, whose epoch is returned.
    fn press(&self, value: f64) -> u64 {
        let epoch = self.epoch.get().wrapping_add(1);
        self.epoch.set(epoch);
        self.held.set(true);
        self.last.set(Some(value));
        epoch
    }

    /// The hold `epoch` is still the one in progress.
    fn holds(&self, epoch: u64) -> bool {
        self.held.get() && self.epoch.get() == epoch
    }

    /// The repeat sent `value`.
    fn follow(&self, value: f64) {
        self.last.set(Some(value));
    }

    /// The button went up: the last value sent, once.
    fn release(&self) -> Option<f64> {
        if self.held.replace(false) {
            self.last.take()
        } else {
            None
        }
    }
}
/// Width of the numeric field with buttons: two 30 px buttons and room to read "1000 px".
pub const STEPPER_FIELD_WIDTH: f32 = 120.;
/// The track width below which the slider does not go by default, and the gap between the track and
/// its field: a page short of room tightens the track with [`Slider::min_track`].
pub const TRACK_MIN: f32 = 120.;
pub const TRACK_GAP: f32 = 12.;
/// A slider in the 154 px control column of a row of Settings (what Carve's rows and the Look face
/// share): the narrowest track and the width of the plain field that fit it with the two side buttons
/// and the gap before the field, `44 + 2 * (20 + 4) + 4 + 56 = 152` (a 56 px field, owner's
/// decision of 6 Dec). A track of 60 made the group 164 wide: the field stood 10 px past the
/// right edge of every other control.
pub const ROW_TRACK_MIN: f32 = 44.;
pub const ROW_FIELD_WIDTH: f32 = 56.;
/// The longest track of a row slider on a wide page. Rows of Settings now give every slider a
/// fixed 380 px column: kept for other hosts.
pub const ROW_TRACK_MAX: f32 = 360.;
/// The shortest track a row slider shows where its column does not grow with the page (a line with
/// steps, the modal of the sides and corners): a step of the value is a comfortable move of the mouse
/// (owner's decision of 6 Dec).
pub const ROW_TRACK_COMFORT: f32 = 160.;
const GROUP: &str = "kit-slider";

/// Look of the slider: `bg` = thumb, `border` = thumb edge, `text` = track
/// fill, `ring` = halo (hover, focus).
pub fn slider_looks(t: &Tokens) -> Looks {
    raw_slider_looks(t).bounded(t).focusable(t)
}

fn raw_slider_looks(t: &Tokens) -> Looks {
    let c = &t.colors;
    let normal = Look {
        bg: c.text_strong,
        border: c.primary_400,
        text: c.primary_500,
        ring: None,
        opacity: 1.,
    };
    Looks {
        hover: Look {
            border: c.primary_300,
            ring: Some(ring(alpha_hsla(c.primary_500, 0.12))),
            ..normal.clone()
        },
        focus: Look {
            border: c.primary_200,
            ring: Some(ring(c.focus_ring)),
            ..normal.clone()
        },
        disabled: Look {
            opacity: 0.42,
            bg: c.text_muted,
            border: c.border,
            text: c.text_muted,
            ring: None,
        },
        error: Look {
            border: c.danger,
            text: c.danger,
            ring: Some(ring(alpha_hsla(c.danger, 0.16))),
            ..normal.clone()
        },
        normal,
    }
}

/// The pointer gesture on the track: from the press to the release, with the last value it sent.
#[derive(Default)]
struct Drag {
    active: Cell<bool>,
    last: Cell<Option<f64>>,
}

impl Drag {
    /// The pointer is pressed on the track and sends `value`.
    fn press(&self, value: f64) {
        self.active.set(true);
        self.last.set(Some(value));
    }

    /// The pointer moves, sending `value`.
    fn follow(&self, value: f64) {
        self.last.set(Some(value));
    }

    /// The gesture ends (release, or the button went up outside the window): the last value it
    /// sent, once. `None` when no gesture is in progress, so a second release says nothing.
    fn release(&self) -> Option<f64> {
        if self.active.replace(false) {
            self.last.take()
        } else {
            None
        }
    }

    fn is_active(&self) -> bool {
        self.active.get()
    }
}

#[derive(Clone)]
struct Shared {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Rc<Drag>,
    hold: Rc<Hold>,
    focus: FocusHandle,
}

/// Value under the pointer: the thumb moves within the track minus half a thumb on
/// each side.
fn value_under(spec: &NumberSpec, bounds: Bounds<Pixels>, x: Pixels) -> f64 {
    let usable = (f32::from(bounds.size.width) - THUMB).max(1.);
    let fraction = ((f32::from(x) - f32::from(bounds.origin.x) - THUMB / 2.) / usable) as f64;
    spec.value_at(fraction)
}

#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f64,
    spec: NumberSpec,
    /// The track's own range, when it is shorter than the field's (see [`Slider::track_range`]).
    track: Option<NumberSpec>,
    unit: Option<SharedString>,
    field: bool,
    stepper: bool,
    /// The `−` and `+` buttons on each side of the track.
    steps: bool,
    min_track: f32,
    disabled: bool,
    inherited: bool,
    editable_inherited: bool,
    field_width: Option<f32>,
    tone: ValueTone,
    error: bool,
    preview: Option<ControlState>,
    on_change: Option<OnNumber>,
    on_commit: Option<OnNumber>,
}

impl Slider {
    pub fn new(id: impl Into<ElementId>, value: f64) -> Self {
        Self {
            id: id.into(),
            value,
            spec: NumberSpec::default(),
            track: None,
            unit: None,
            field: true,
            stepper: true,
            steps: true,
            min_track: TRACK_MIN,
            disabled: false,
            inherited: false,
            editable_inherited: false,
            field_width: None,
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

    /// The track covers `min..=max` (and moves by `step`) while the field keeps accepting the whole
    /// of [`range`](Self::range): a validation range far wider than the useful one (0 to 60000 ms
    /// for a default of 800) would otherwise pin the usual values to the track's left end. A value
    /// beyond `max` shows the thumb at the end of the track. Call it after `range`, `step` and
    /// `decimals`; a `max` outside the range is ignored.
    pub fn track_range(mut self, max: f64, step: Option<f64>) -> Self {
        if max > self.spec.min && max < self.spec.max {
            self.track = Some(NumberSpec {
                max,
                ..self.spec.step(step.unwrap_or(self.spec.step))
            });
        }
        self
    }

    pub fn decimals(mut self, decimals: usize) -> Self {
        self.spec = self.spec.decimals(decimals);
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    /// Without a numeric field (track alone).
    pub fn without_field(mut self) -> Self {
        self.field = false;
        self
    }

    /// Bare numeric field, without − and + buttons of its own (it has none anyway while the track
    /// has its side buttons).
    pub fn plain_field(mut self) -> Self {
        self.stepper = false;
        self
    }

    /// Without the `−` and `+` buttons on each side of the track: the field carries its own then,
    /// unless [`plain_field`](Self::plain_field).
    pub fn without_steps(mut self) -> Self {
        self.steps = false;
        self
    }

    /// The narrowest track the slider accepts (120 px by default): the track takes the room that
    /// its cell leaves it, from this minimum up to its natural state.
    pub fn min_track(mut self, width: f32) -> Self {
        self.min_track = width.max(THUMB);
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

    /// The control shows an inherited value and stays editable: the muted value, the
    /// dashed border and the hollow thumb of [`inherited`](Self::inherited), without the lock.
    pub fn editable_inherited(mut self, inherited: bool) -> Self {
        self.inherited = inherited;
        self.editable_inherited = inherited;
        self
    }

    /// The width of the numeric field, in logical pixels (a row that is short of room gives the
    /// field what its digits need, and the track the rest).
    pub fn field_width(mut self, width: f32) -> Self {
        self.field_width = Some(width);
        self
    }

    /// The tone of the field's value (see [`ValueTone`]).
    pub fn tone(mut self, tone: ValueTone) -> Self {
        self.tone = tone;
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

    pub fn on_change(mut self, handler: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// The gesture ends with `value`, the last one `on_change` sent: the pointer is released (also
    /// when the button goes up outside the window), a key was pressed on the track, the field got
    /// Enter, lost the focus, or one of its − and + buttons was used.
    pub fn on_commit(mut self, handler: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        self.on_commit = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let shared_state =
            window.use_keyed_state::<Shared>((self.id.clone(), "state"), cx, |_, cx| Shared {
                bounds: Rc::new(Cell::new(Bounds::default())),
                drag: Rc::new(Drag::default()),
                hold: Rc::new(Hold::default()),
                focus: cx.focus_handle().tab_index(0).tab_stop(true),
            });
        let shared = shared_state.read(cx).clone();
        let looks = slider_looks(&t);
        let style = looks.inheriting_style(
            self.inherited,
            self.editable_inherited,
            self.disabled,
            self.error,
            self.preview,
            &t,
        );
        let disabled = style.state == ControlState::Disabled;
        let focused = shared.focus.is_focused(window) && !disabled;
        let showing_focus = style.state == ControlState::Normal && focused;
        // A locked, inherited value: a hollow thumb (a ring on the surface) and a muted fill at 60 %.
        let locked = style.dashed;
        let thumb_look = if showing_focus {
            looks.focus.clone()
        } else if locked {
            Look {
                bg: t.colors.surface,
                border: t.colors.text_muted,
                text: alpha_hsla(t.colors.text_muted, 0.6),
                ring: None,
                opacity: 1.,
            }
        } else {
            style.base.clone()
        };
        let hover_look = style.hover.clone();
        // The track's range: the field's own unless a shorter one was asked for.
        let spec = self.track.unwrap_or(self.spec);
        let fraction = spec.fraction(self.value) as f32;
        let value = self.value;

        // Rail (background), fill and thumb, in an area reduced by half a thumb on
        // each side so that the thumb does not overflow the track.
        let inner = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(THUMB / 2.))
            .right(px(THUMB / 2.))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(8.))
                    .h(px(4.))
                    .rounded_full()
                    .border_1()
                    .border_color(t.colors.control_border_rest)
                    .bg(t.colors.control_bg_rest),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(8.))
                    .h(px(4.))
                    .w(relative(fraction))
                    .rounded_full()
                    .bg(thumb_look.text),
            )
            .child({
                let thumb = div()
                    .absolute()
                    .left(relative(fraction))
                    .ml(px(-THUMB / 2.))
                    .top(px((20. - THUMB) / 2.))
                    .size(px(THUMB))
                    .rounded_full()
                    .border_1()
                    .border_color(thumb_look.border)
                    .bg(thumb_look.bg)
                    .when_some(thumb_look.ring.clone(), |d, ring| d.shadow(vec![ring]))
                    // The ring of a hollow thumb is 1.5 px: the muted disc, the surface inside.
                    .when(locked, |d| {
                        d.border_0().bg(thumb_look.border).child(
                            div()
                                .absolute()
                                .top(px(1.5))
                                .left(px(1.5))
                                .size(px(THUMB - 3.))
                                .rounded_full()
                                .bg(thumb_look.bg),
                        )
                    });
                match hover_look {
                    Some(hover) => thumb.group_hover(GROUP, move |s| {
                        s.border_color(hover.border)
                            .shadow(hover.ring.clone().into_iter().collect())
                    }),
                    None => thumb,
                }
            });

        let on_change = self.on_change.clone().filter(|_| !disabled);
        let on_commit = self.on_commit.clone().filter(|_| !disabled);
        let hit = {
            let bounds = shared.bounds.clone();
            let drag = shared.drag.clone();
            let handler = on_change.clone();
            let commit = on_commit.clone();
            let probe_id = self.id.clone();
            canvas(
                {
                    let bounds = bounds.clone();
                    move |area, _, _| {
                        bounds.set(area);
                        if crate::probe::is_on() {
                            crate::probe::record(format!("slider {probe_id:?}"), area);
                        }
                    }
                },
                move |_, _, window, _| {
                    let Some(handler) = handler else {
                        return;
                    };
                    let move_handler = handler.clone();
                    let move_bounds = bounds.clone();
                    let move_drag = drag.clone();
                    let move_commit = commit.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture || !move_drag.is_active() {
                            return;
                        }
                        if event.pressed_button != Some(MouseButton::Left) {
                            // The button went up where the window did not see it: the gesture ends.
                            if let (Some(value), Some(commit)) = (move_drag.release(), &move_commit)
                            {
                                commit(value, window, cx);
                            }
                            return;
                        }
                        let next = value_under(&spec, move_bounds.get(), event.position.x);
                        move_drag.follow(next);
                        move_handler(next, window, cx);
                    });
                    let up_drag = drag.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, _, window, cx| {
                        if let (Some(value), Some(commit)) = (up_drag.release(), &commit) {
                            commit(value, window, cx);
                        }
                    });
                },
            )
            .absolute()
            .size_full()
        };

        let mut track = div()
            .id((self.id.clone(), "track"))
            .group(GROUP)
            .relative()
            .flex_1()
            .min_w(px(self.min_track))
            .h(px(20.))
            .track_focus(&shared.focus)
            .child(hit)
            .child(inner);
        track = if disabled {
            track.cursor_not_allowed()
        } else {
            track.cursor_pointer()
        };
        if disabled {
            track = track.opacity(style.base.opacity);
        }
        if let Some(handler) = on_change.clone() {
            let down = shared.clone();
            let key_handler = handler.clone();
            let key_commit = on_commit.clone();
            track = track
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    window.focus(&down.focus);
                    let next = value_under(&spec, down.bounds.get(), event.position.x);
                    down.drag.press(next);
                    handler(next, window, cx);
                })
                .on_key_down(move |event, window, cx| {
                    let stroke = &event.keystroke;
                    if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform
                    {
                        return;
                    }
                    if let Some(next) = spec.key(value, &stroke.key) {
                        key_handler(next, window, cx);
                        // A key press is a gesture of its own.
                        if let Some(commit) = &key_commit {
                            commit(next, window, cx);
                        }
                        cx.stop_propagation();
                    }
                });
        }
        // The side buttons step by the track's step, within the field's whole range.
        let steps_spec = NumberSpec {
            step: spec.step,
            ..self.spec
        };
        let track = if self.steps {
            let button = |which: Icon, direction: i32, tip: &'static str| {
                step_button(StepButton {
                    id: (
                        self.id.clone(),
                        if direction < 0 { "minus" } else { "plus" },
                    )
                        .into(),
                    which,
                    direction,
                    tip,
                    spec: steps_spec,
                    value,
                    disabled,
                    shared: shared.clone(),
                    on_change: on_change.clone(),
                    on_commit: on_commit.clone(),
                    t: &t,
                })
            };
            div()
                .flex()
                .flex_1()
                .min_w(px(steps_min_width(&t, self.min_track)))
                .items_center()
                .gap(px(step_gap(&t)))
                .child(button(Icon::Minus, -1, "Decrease"))
                .child(track)
                .child(button(Icon::Plus, 1, "Increase"))
        } else {
            div().flex().flex_1().min_w_0().child(track)
        };
        // With its side buttons, `+` stands as far from the field as from the track.
        let gap = if self.steps { step_gap(&t) } else { TRACK_GAP };
        let mut row = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .gap(px(gap))
            .w_full()
            .child(track);
        if self.field {
            let mut field = NumberField::new((self.id.clone(), "field"), self.value)
                .spec(self.spec)
                .disabled(disabled)
                .tone(self.tone)
                .error(self.error);
            field = if self.editable_inherited {
                field.editable_inherited(self.inherited)
            } else {
                field.inherited(self.inherited)
            };
            // The field has its own − and + only when the track has none.
            if self.stepper && !self.steps {
                field = field.stepper().width(STEPPER_FIELD_WIDTH);
            }
            if let Some(width) = self.field_width {
                field = field.width(width);
            }
            if let Some(unit) = self.unit {
                field = field.unit(unit);
            }
            if let Some(state) = self.preview {
                field = field.preview(state);
            }
            if let Some(handler) = on_change {
                field = field.on_change(move |v, window, cx| handler(v, window, cx));
            }
            if let Some(handler) = on_commit {
                field = field.on_commit(move |v, window, cx| handler(v, window, cx));
            }
            row = row.child(field);
        }
        row
    }
}

/// What a side button needs to draw itself and to step the slider.
struct StepButton<'a> {
    id: ElementId,
    which: Icon,
    direction: i32,
    tip: &'static str,
    spec: NumberSpec,
    value: f64,
    disabled: bool,
    shared: Shared,
    on_change: Option<OnNumber>,
    on_commit: Option<OnNumber>,
    t: &'a Tokens,
}

/// The `−` or `+` of the track: a press sends one step at once, a hold repeats after
/// [`HOLD_DELAY`] every [`HOLD_REPEAT`] until the button goes up (anywhere) or the bound is reached;
/// the release commits the last value once. Not a Tab stop: the track's arrows are its keyboard.
fn step_button(button: StepButton<'_>) -> impl IntoElement {
    let StepButton {
        id,
        which,
        direction,
        tip,
        spec,
        value,
        disabled,
        shared,
        on_change,
        on_commit,
        t,
    } = button;
    let exhausted = nudge(&spec, value, direction).is_none();
    let off = disabled || exhausted || on_change.is_none();
    let style = stepper_looks(t).style(off, false, None);
    let tint = if off {
        t.colors.text_faint
    } else {
        style.base.text
    };
    // The release, wherever the pointer is: also drawn by a button that has just reached its bound
    // in the middle of a hold, so the hold still ends and commits.
    let release = {
        let hold = shared.hold.clone();
        let commit = on_commit.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let up_hold = hold.clone();
                let up_commit = commit.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, _, window, cx| {
                    if let Some(value) = up_hold.release()
                        && let Some(commit) = &up_commit
                    {
                        commit(value, window, cx);
                    }
                });
                let move_hold = hold.clone();
                let move_commit = commit.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    // The button went up where the window did not see it: the hold ends.
                    if phase == DispatchPhase::Capture
                        && event.pressed_button != Some(MouseButton::Left)
                        && let Some(value) = move_hold.release()
                        && let Some(commit) = &move_commit
                    {
                        commit(value, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    };
    let element = div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        // A 24 px target (WCAG 2.5.8) in the 20 px place of the button: the margin gives
        // back what the target takes, so that nothing around it moves.
        .size(px(STEP_TARGET))
        .m(px((STEP_BUTTON - STEP_TARGET) / 2.))
        .rounded(px(t.radii.sm))
        .tooltip(tooltip_text(tip))
        .child(release)
        .child(icon(which, px(12.)).text_color(tint));
    let element = stateful(element, &style);
    match on_change.filter(|_| !off) {
        None => element.cursor_not_allowed(),
        Some(handler) => {
            element
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    // The track takes the focus, so the arrows go on from here.
                    window.focus(&shared.focus);
                    let Some(next) = nudge(&spec, value, direction) else {
                        return;
                    };
                    let hold = shared.hold.clone();
                    let epoch = hold.press(next);
                    handler(next, window, cx);
                    cx.stop_propagation();
                    let handle = window.window_handle();
                    let handler = handler.clone();
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(HOLD_DELAY).await;
                        while hold.holds(epoch) {
                            let Some(base) = hold.last.get() else {
                                break;
                            };
                            let Some(next) = nudge(&spec, base, direction) else {
                                break;
                            };
                            hold.follow(next);
                            let handler = handler.clone();
                            if handle
                                .update(cx, move |_, window, cx| handler(next, window, cx))
                                .is_err()
                            {
                                break;
                            }
                            cx.background_executor().timer(HOLD_REPEAT).await;
                        }
                    })
                    .detach();
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{px, size};

    #[test]
    fn the_side_buttons_keep_their_room_and_one_gap_on_each_side() {
        let t = Tokens::fallback();
        // `−`, the track, `+` and the field: one spacing token between each.
        assert_eq!(step_gap(&t), t.spacing.xs);
        assert_eq!(
            steps_min_width(&t, 60.),
            60. + 2. * STEP_BUTTON + 2. * t.spacing.xs
        );
    }

    fn bounds() -> Bounds<Pixels> {
        Bounds {
            origin: gpui::point(px(100.), px(0.)),
            size: size(px(214.), px(20.)),
        }
    }

    #[test]
    fn pointer_maps_into_the_usable_track() {
        let spec = NumberSpec::new(0., 100.).step(1.);
        // 214 px track, 14 px thumb: usable range of 200 px, center 107 px from the edge.
        assert_eq!(value_under(&spec, bounds(), px(107.)), 0.);
        assert_eq!(value_under(&spec, bounds(), px(207.)), 50.);
        assert_eq!(value_under(&spec, bounds(), px(307.)), 100.);
        assert_eq!(value_under(&spec, bounds(), px(0.)), 0., "before the track");
        assert_eq!(
            value_under(&spec, bounds(), px(900.)),
            100.,
            "past the track"
        );
    }

    #[test]
    fn pointer_value_follows_the_step() {
        let spec = NumberSpec::new(0., 100.).step(25.);
        assert_eq!(value_under(&spec, bounds(), px(150.)), 25.);
        assert_eq!(value_under(&spec, bounds(), px(250.)), 75.);
    }

    #[test]
    fn a_shorter_track_leaves_the_field_range_alone() {
        // 0..60000 ms validated, but the track covers 0..3000 ms by 50 ms.
        let slider = Slider::new("delay", 800.)
            .range(0., 60000.)
            .step(1.)
            .track_range(3000., Some(50.));
        assert_eq!(
            slider.spec.max, 60000.,
            "the field still accepts the whole range"
        );
        assert_eq!(slider.spec.step, 1., "and keeps its step");
        let track = slider.track.expect("a track of its own");
        assert_eq!((track.min, track.max, track.step), (0., 3000., 50.));
        // 800 ms is a quarter of the track, not 1 % of it.
        assert!((track.fraction(800.) - 0.2667).abs() < 0.001);
        assert_eq!(value_under(&track, bounds(), px(207.)), 1500.);
        assert_eq!(
            value_under(&track, bounds(), px(900.)),
            3000.,
            "past the track"
        );
        assert_eq!(track.fraction(9000.), 1., "a larger value rests at the end");
    }

    #[test]
    fn a_track_range_outside_the_range_is_ignored() {
        let slider = Slider::new("a", 5.).range(0., 100.).track_range(100., None);
        assert!(slider.track.is_none());
        let slider = Slider::new("b", 5.).range(0., 100.).track_range(0., None);
        assert!(slider.track.is_none());
    }

    #[test]
    fn a_drag_commits_once_with_the_last_value_it_sent() {
        let drag = Drag::default();
        assert_eq!(drag.release(), None, "nothing to release before a press");
        drag.press(40.);
        assert!(drag.is_active());
        drag.follow(55.);
        drag.follow(82.);
        assert_eq!(drag.release(), Some(82.), "the last value, at the release");
        assert!(!drag.is_active());
        assert_eq!(drag.release(), None, "a second release says nothing");
    }

    #[test]
    fn a_press_without_a_move_commits_the_pressed_value() {
        let drag = Drag::default();
        drag.press(25.);
        assert_eq!(drag.release(), Some(25.));
        // The next gesture starts clean.
        drag.press(60.);
        drag.follow(61.);
        assert_eq!(drag.release(), Some(61.));
    }

    #[test]
    fn a_side_button_steps_once_and_is_disabled_at_its_bound() {
        let spec = NumberSpec::new(0., 1.).step(0.25).decimals(2);
        assert_eq!(nudge(&spec, 0.5, 1), Some(0.75));
        assert_eq!(nudge(&spec, 0.5, -1), Some(0.25));
        // At a bound, that side has no travel left; the other one does.
        assert_eq!(nudge(&spec, 1., 1), None);
        assert_eq!(nudge(&spec, 1., -1), Some(0.75));
        assert_eq!(nudge(&spec, 0., -1), None);
        assert_eq!(nudge(&spec, 0., 1), Some(0.25));
        // The last step stops at the bound, never beyond.
        assert_eq!(nudge(&spec, 0.9, 1), Some(1.));
        // An off-grid value comes back onto the grid.
        assert_eq!(
            nudge(&NumberSpec::new(0., 3000.).step(50.), 803., 1),
            Some(850.)
        );
        assert_eq!(nudge(&spec, 0.5, 0), None, "no direction, no step");
    }

    #[test]
    fn the_side_buttons_step_by_the_track_within_the_field_range() {
        // The row's `slider_step` (50) on a field validated from 0 to 60000 by 1: a value past the
        // track's end still steps by 50, and does not fall back to the track's end.
        let slider = Slider::new("delay", 9000.)
            .range(0., 60000.)
            .step(1.)
            .track_range(3000., Some(50.));
        let spec = NumberSpec {
            step: slider.track.unwrap().step,
            ..slider.spec
        };
        assert_eq!(nudge(&spec, 9000., 1), Some(9050.));
        assert_eq!(nudge(&spec, 9000., -1), Some(8950.));
        assert_eq!(nudge(&spec, 60000., 1), None);
    }

    #[test]
    fn a_hold_commits_once_the_last_value_it_sent() {
        let hold = Hold::default();
        assert_eq!(hold.release(), None, "nothing held");
        let first = hold.press(5.);
        assert!(hold.holds(first));
        hold.follow(6.);
        hold.follow(7.);
        assert_eq!(hold.release(), Some(7.));
        assert!(!hold.holds(first), "the repeat stops at the release");
        assert_eq!(hold.release(), None, "a second release says nothing");
        // A new press ends the repeat of the one before.
        let second = hold.press(3.);
        assert!(!hold.holds(first) && hold.holds(second));
    }

    #[test]
    fn looks_cover_every_state() {
        let t = Tokens::fallback();
        let looks = slider_looks(&t);
        assert_eq!(looks.error.text, t.colors.danger);
        assert!(looks.focus.ring.is_some());
        assert!(looks.disabled.opacity < 1.);
        assert_ne!(looks.normal.border, looks.hover.border);
    }
}
