//! Choice cards with an animated preview: a single choice among options that **show themselves** —
//! a mini preview, nothing else: the animation is seen, a
//! sentence describing it would be superfluous, and the card stays narrow enough for all the options
//! of a situation to fit on one line. The name is always shown, a caption on the foot
//! of the preview, one line cut with an ellipsis (its tooltip says it whole); the preview is drawn a
//! little higher so that the caption hides none of it, and the card keeps its height (owner's
//! review of 6 Dec). The "Default" mention is a label set on the top right corner of the card.
//! The preview content is supplied by the caller
//! ([`PreviewContent`]); the card, the keyboard and the playback rule are the kit's.
//!
//! # Playback rule
//!
//! See [`crate::playback`]: a card plays its demonstration on hover and keyboard focus; the
//! chosen card plays when the grid arrives in the window and at each selection, then three
//! times at most for the whole page visit (a grid that leaves the view then returns does not
//! start again), every six seconds, and stops; a change of the settings the previews
//! depend on (`.replay(value)`) replays; under reduced motion nothing moves and each card
//! shows its final state ([`Playhead::Reduced`]). The "animations off" mention is not on
//! the cards: it is a line under the grid header, which the caller writes once.
//!
//! # Cost
//!
//! No frame is requested as long as no demonstration plays: the grid goes to sleep
//! ([`crate::playback::Wake`]) and only wakes through a single timer, set to the
//! next automatic replay, which disappears after the last one. A grid outside the window's
//! visible frame (scrolling) plays nothing.
//!
//! # Layout
//!
//! All the cards have the **same fixed width** ([`CARD_WIDTH`]), whatever their number: they
//! do not stretch to fill the row (five cards are no wider than eight), they
//! align right, as every other control of a row (left with [`PreviewCards::align_end`]`(false)`),
//! with the same gap ([`CARD_GAP`]) and wrap when the grid is too narrow. Eight cards fit on the row of an Effect's page at Settings' opening size, and six on the
//! line of Carve's column ([`fits_one_row`]).
//!
//! # Usage
//!
//! ```text
//! PreviewCards::new("launch", |index, playhead, window, cx| {
//!     // draw the preview of card `index` at `playhead`: Rest, Playing(elapsed) or Reduced
//! })
//! .choice(PreviewChoice::new("bounce", "Bounce").note("Default").demo(2400))
//! .selected("bounce")
//! .reduced(reduced_motion())
//! .replay(hash_of_the_settings)
//! .on_select(|id, window, cx| { /* write the value */ })
//! ```
//!
//! A card without a demonstration (zero `demo`, or none) is a fixed-preview card: same layout,
//! same keyboard, nothing plays. This is the case of choices illustrated by a drawing.
//!
//! Keyboard: a single Tab stop (the chosen card), arrows to choose the neighboring card (the
//! focus follows it), Home/End, Enter and Space choose the focused card.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Task,
    Window, canvas, div, prelude::*, px,
};

use crate::choice_cards::{OnSelect, card_looks};
use crate::ellipsis::Ellipsis;
use crate::interaction::{Axis, ControlState, event_is_activation, stateful};
use crate::playback::{Input, Playback, Playhead, Wake};
use crate::roving;
use crate::tokens::tokens;

pub use crate::playback::{MAX_PLAYS, REPEAT_EVERY};

/// Width of a card, in px, the same for all: the preview of a single icon and its room fit, eight
/// cards fit on the row of an Effect's page at Settings' opening size (660 px of grid with the
/// sidebar: 8 × 68 + 7 × 8 = 600) and six on the line of Carve's column (6 × 68 + 5 × 8 = 448).
pub const CARD_WIDTH: f32 = 68.;

/// Height of a card's preview, in px (it has no border): that of a single Dock icon with the room
/// of its biggest jump (the preview shows the effect alone).
pub const PREVIEW_HEIGHT: f32 = 68.;

/// Height of the preview of a card whose effect overflows the room of one icon, in px: the
/// particles of an Unpin or an Ungroup go up to about fifty pixels from the center.
/// To be given to [`PreviewCards::preview_height`]; even, like [`PREVIEW_HEIGHT`].
pub const TALL_PREVIEW_HEIGHT: f32 = 92.;

/// Height of a card's label, border included, and by how much it sticks out of the card's top edge
/// and is inset from the right edge, in px.
const TAG_HEIGHT: f32 = 14.;
const TAG_RISE: f32 = TAG_HEIGHT / 2.;
const TAG_INSET: f32 = 6.;

/// The shortest time between two frames of a playing demonstration: sixty a second, whatever the
/// refresh rate of the screen. A frame of a demonstration redraws the whole window; a preview a
/// few dozen pixels wide shows nothing more at 144 Hz.
pub const PREVIEW_FRAME: Duration = Duration::from_micros(16_667);

/// Gap between two cards, in px.
pub const CARD_GAP: f32 = 8.;

/// Padding of a card around its preview, in px (border not included). The preview has no frame of
/// its own: the card is the only one around it.
pub const CARD_PADDING: f32 = 2.;

/// Height of the caption laid on the bottom of a preview, in px.
const CAPTION_HEIGHT: f32 = 14.;

/// How much higher than its field the preview is drawn, in px: with the free space under an icon at
/// rest (12), the caption that is always there hides none of the gesture.
const PREVIEW_RISE: f32 = 6.;

/// Whether a name likely does not hold on the caption of a card at `size` px: no window measures
/// it here, so a generous mean advance of a glyph is counted.
fn name_is_cut(name: &str, size: f32) -> bool {
    let room = CARD_WIDTH - 2. * CARD_PADDING - 2. - 8.;
    name.chars().count() as f32 * size * 0.6 > room
}

/// Whether a name set smaller and closer to the edges of the caption is still likely cut.
fn name_is_cut_tight(name: &str, size: f32) -> bool {
    let room = CARD_WIDTH - 2. * CARD_PADDING - 2. - 2.;
    name.chars().count() as f32 * size * 0.55 > room
}

/// The number of [`CARD_WIDTH`] cards that a row of this `width` carries with their gaps, no
/// more than the `count` cards, at least one.
pub fn columns_for(width: f32, count: usize) -> usize {
    let fit = (((width + CARD_GAP) / (CARD_WIDTH + CARD_GAP)).floor() as usize).max(1);
    fit.min(count.max(1))
}

/// Do the `count` cards of a grid of this `width` fit on a single row?
pub fn fits_one_row(width: f32, count: usize) -> bool {
    columns_for(width, count) >= count
}

/// The drawing of a preview: the card's index, where its demonstration stands, and the drawing
/// context. The filled element is set in a field [`PREVIEW_HEIGHT`] high (or of the height
/// given to [`PreviewCards::preview_height`]), as wide as the card inside its padding, which clips
/// what overflows.
pub type PreviewContent = Rc<dyn Fn(usize, Playhead, &mut Window, &mut App) -> AnyElement>;

/// The opacity of the ground of a caption over the preview: the preview stays readable under it.
const CAPTION_VEIL: f32 = 0.78;

/// An option of the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewChoice {
    pub id: SharedString,
    pub label: SharedString,
    /// Label set on the top right corner of the card ("Default").
    pub note: Option<SharedString>,
    /// Duration of this card's demonstration; zero: the preview is fixed.
    pub demo: Duration,
    pub disabled: bool,
}

impl PreviewChoice {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            note: None,
            demo: Duration::ZERO,
            disabled: false,
        }
    }

    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// The duration of the demonstration, in milliseconds.
    pub fn demo(mut self, milliseconds: u32) -> Self {
        self.demo = Duration::from_millis(u64::from(milliseconds));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Index of the option with identifier `selected`.
pub fn selected_index(choices: &[PreviewChoice], selected: Option<&SharedString>) -> Option<usize> {
    let selected = selected?;
    choices.iter().position(|choice| &choice.id == selected)
}

/// The state of a grid between two frames: the playback rule, its clock and its timer.
struct Reading {
    origin: Instant,
    rule: Playback,
    focused: Option<usize>,
    /// Is the grid in the visible frame? Written at draw time, read at the next frame.
    in_view: Rc<Cell<bool>>,
    /// The single timer: the next automatic or deferred replay.
    sleeper: Option<(Instant, Task<()>)>,
    /// When the last frame of a playing demonstration was asked for, and the timer of the next
    /// one when it comes before [`PREVIEW_FRAME`] is over.
    last_frame: Option<Instant>,
    ticker: Option<Task<()>>,
}

impl Reading {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            rule: Playback::new(),
            focused: None,
            in_view: Rc::new(Cell::new(false)),
            sleeper: None,
            last_frame: None,
            ticker: None,
        }
    }

    /// Asks for the next frame of a playing demonstration, [`PREVIEW_FRAME`] after the last one
    /// at the soonest: `true` when it can be drawn at the next frame of the window.
    fn next_frame(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        let wait = self
            .last_frame
            .map(|last| (last + PREVIEW_FRAME).saturating_duration_since(now))
            .unwrap_or_default();
        if wait.is_zero() {
            self.last_frame = Some(now);
            self.ticker = None;
            return true;
        }
        if self.ticker.is_none() {
            self.ticker = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |reading, cx| {
                    reading.ticker = None;
                    cx.notify();
                })
                .ok();
            }));
        }
        false
    }

    fn at(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.origin)
    }

    /// Sets the timer to what the rule awaits: nothing, or a single wake-up.
    fn arm(&mut self, wake: Wake, now: Instant, cx: &mut Context<Self>) {
        let Wake::After(delay) = wake else {
            self.sleeper = None;
            return;
        };
        let due = now + delay;
        // Already set to this instant (within a few milliseconds): we keep it.
        if self.sleeper.as_ref().is_some_and(|(set, _)| {
            let apart = if *set > due { *set - due } else { due - *set };
            apart < Duration::from_millis(8)
        }) {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        });
        self.sleeper = Some((due, task));
    }
}

#[derive(IntoElement)]
pub struct PreviewCards {
    id: ElementId,
    content: PreviewContent,
    choices: Vec<PreviewChoice>,
    selected: Option<SharedString>,
    reduced: bool,
    replay: u64,
    height: f32,
    align_end: bool,
    disabled: bool,
    error: bool,
    preview: Option<(ControlState, usize)>,
    frozen: Option<(usize, Duration)>,
    on_select: Option<OnSelect>,
}

impl PreviewCards {
    pub fn new(
        id: impl Into<ElementId>,
        content: impl Fn(usize, Playhead, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            content: Rc::new(content),
            choices: Vec::new(),
            selected: None,
            reduced: false,
            replay: 0,
            height: PREVIEW_HEIGHT,
            align_end: true,
            disabled: false,
            error: false,
            preview: None,
            frozen: None,
            on_select: None,
        }
    }

    pub fn choice(mut self, choice: PreviewChoice) -> Self {
        self.choices.push(choice);
        self
    }

    pub fn choices(mut self, choices: impl IntoIterator<Item = PreviewChoice>) -> Self {
        self.choices.extend(choices);
        self
    }

    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = Some(id.into());
        self
    }

    /// The system asks for reduced motion: nothing plays, each card shows its final state
    /// ([`Playhead::Reduced`]).
    pub fn reduced(mut self, reduced: bool) -> Self {
        self.reduced = reduced;
        self
    }

    /// A value that changes when the settings the previews depend on change: the previews
    /// then play again, a moment after the last change.
    pub fn replay(mut self, token: u64) -> Self {
        self.replay = token;
        self
    }

    /// The height of the cards' preview, in px ([`PREVIEW_HEIGHT`] by default, at least: a
    /// smaller height is brought back to it, the room of one icon).
    pub fn preview_height(mut self, height: f32) -> Self {
        self.height = height.max(PREVIEW_HEIGHT);
        self
    }

    /// The cards sit against the right edge of their row (the control of a row at the right of its
    /// label, as every other control of the app), each line of a wrapped grid included: the default
    /// (owner's reviews). `false` puts them left, for a page that is a list of
    /// them (the gallery).
    pub fn align_end(mut self, end: bool) -> Self {
        self.align_end = end;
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

    /// Freezes a state: hover and focus apply to the card `index`, disabled and error to the
    /// group.
    pub fn preview(mut self, state: ControlState, index: usize) -> Self {
        self.preview = Some((state, index));
        self
    }

    /// Freezes the demonstration of the card `index` at `elapsed` (gallery, captures): the playback
    /// rule stops running and no frame is requested.
    pub fn frozen(mut self, index: usize, elapsed: Duration) -> Self {
        self.frozen = Some((index, elapsed));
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

impl RenderOnce for PreviewCards {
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
        let lengths: Rc<Vec<Duration>> = Rc::new(
            self.choices
                .iter()
                .zip(&enabled)
                .map(|(choice, enabled)| {
                    if *enabled {
                        choice.demo
                    } else {
                        Duration::ZERO
                    }
                })
                .collect(),
        );
        // The playback rule: one frame, one turn.
        let reading =
            window.use_keyed_state((self.id.clone(), "reading"), cx, |_, _| Reading::new());
        let in_view = reading.read(cx).in_view.clone();
        let now = Instant::now();
        let focused = handles.iter().position(|handle| handle.is_focused(window));
        let (heads, frame_now) = reading.update(cx, |reading, cx| {
            if let Some((card, elapsed)) = self.frozen {
                let heads: Vec<Playhead> = (0..count)
                    .map(|index| {
                        if self.reduced {
                            Playhead::Reduced
                        } else if index == card {
                            Playhead::Playing(elapsed)
                        } else {
                            Playhead::Rest
                        }
                    })
                    .collect();
                return (heads, false);
            }
            let at = reading.at(now);
            let input = Input {
                selected: active,
                visible: in_view.get(),
                reduced: self.reduced,
                replay: self.replay,
                lengths: &lengths,
            };
            reading.rule.advance(&input, at);
            if focused != reading.focused {
                reading.focused = focused;
                if let Some(card) = focused {
                    reading.rule.point_at(card, &input, at);
                }
            }
            let heads: Vec<Playhead> = (0..count)
                .map(|index| reading.rule.playhead(index, at))
                .collect();
            let wake = reading.rule.wake(at);
            reading.arm(wake, now, cx);
            let frame_now = wake == Wake::Frames && reading.next_frame(now, cx);
            if wake != Wake::Frames {
                reading.last_frame = None;
                reading.ticker = None;
            }
            (heads, frame_now)
        });
        // A demonstration plays at most [`PREVIEW_FRAME`] apart: each of its frames draws the
        // whole window, whose screen may refresh far more often than a preview needs.
        if frame_now {
            window.request_animation_frame();
        }

        // The visible frame: measured at draw time, read at the next frame.
        let measure = {
            let in_view = in_view.clone();
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    let shown = bounds.intersect(&window.content_mask().bounds);
                    let area = |size: gpui::Size<gpui::Pixels>| {
                        f32::from(size.width) * f32::from(size.height)
                    };
                    let whole = area(bounds.size);
                    let seen = whole > 0. && area(shown.size) / whole >= 0.3;
                    if in_view.replace(seen) != seen {
                        window.request_animation_frame();
                    }
                },
            )
            .absolute()
            .size_full()
        };

        // The tag of a card sticks out of its top edge: the grid leaves it that room, so that no
        // box around the grid cuts it.
        let tagged = self.choices.iter().any(|choice| choice.note.is_some());
        let mut grid = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .flex_wrap()
            .gap(px(CARD_GAP))
            .when(tagged, |grid| grid.pt(px(TAG_RISE)))
            // At the end of a line, the grid has the width of its cards on one row (it shrinks, and
            // wraps, when the row is narrower), instead of the row's.
            .when(self.align_end, |grid| {
                let row = count as f32 * (CARD_WIDTH + CARD_GAP) - CARD_GAP;
                // `ml_auto`: at the end of whatever holds it, a line of a row or a column.
                // The width is the row's, held to one line of cards: a definite width when the
                // row is narrower, so that the height of the wrapped lines is counted.
                grid.justify_end()
                    .w_full()
                    .max_w(px(row))
                    .flex_none()
                    .ml_auto()
            })
            .when(!self.align_end, |grid| grid.w_full())
            .child(measure);
        for (index, choice) in self.choices.into_iter().enumerate() {
            let selected = active == Some(index);
            let forced = match self.preview {
                Some((state @ (ControlState::Hover | ControlState::Focus), at)) => {
                    (at == index).then_some(state)
                }
                Some((state, _)) => Some(state),
                None => None,
            };
            let style = card_looks(selected, &t).style(
                self.disabled || choice.disabled,
                self.error,
                forced,
            );
            let live = enabled[index] && style.state != ControlState::Disabled;
            let mut card = div()
                .id((self.id.clone(), index.to_string()))
                .track_focus(&handles[index])
                .relative()
                .flex_none()
                .w(px(CARD_WIDTH))
                .flex()
                .flex_col()
                .p(px(CARD_PADDING))
                .border_1()
                .rounded(px(t.radii.md));
            card = if live {
                card.cursor_pointer()
            } else {
                card.cursor_not_allowed()
            };
            card = stateful(card, &style);
            if live {
                let (reading, lengths) = (reading.clone(), lengths.clone());
                let input_selected = active;
                let (reduced, replay) = (self.reduced, self.replay);
                card = card.on_hover(move |hovered, _, cx| {
                    if !*hovered {
                        return;
                    }
                    let (lengths, in_view) = (lengths.clone(), reading.read(cx).in_view.clone());
                    reading.update(cx, |reading, cx| {
                        let at = reading.at(Instant::now());
                        let input = Input {
                            selected: input_selected,
                            visible: in_view.get(),
                            reduced,
                            replay,
                            lengths: &lengths,
                        };
                        reading.rule.point_at(index, &input, at);
                        cx.notify();
                    });
                });
            }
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
            // The name is a caption on the foot of the preview, always drawn; a name it cuts is
            // whole in the tooltip of the card.
            // A name too long for the caption is set one step smaller, closer to the edges,
            // before it is cut (`Magic lamp`).
            let long = name_is_cut(&choice.label, t.typography.small);
            let size = if long {
                t.typography.caption
            } else {
                t.typography.small
            };
            let cut = long && name_is_cut_tight(&choice.label, size);
            if cut {
                card = card.tooltip(crate::tooltip::tooltip_text(choice.label.clone()));
            }
            let caption = div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(CAPTION_HEIGHT))
                .px(px(if long { 1. } else { 4. }))
                .ellipsis()
                .text_center()
                .text_size(px(size))
                .line_height(px(CAPTION_HEIGHT))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_strong)
                .bg(t.colors.bg.opacity(CAPTION_VEIL))
                .child(choice.label);
            // No field of its own: on a selected card it would be a frame in the frame.
            let well = div()
                .relative()
                .w_full()
                .h(px(self.height))
                .rounded(px(t.radii.sm))
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(-PREVIEW_RISE))
                        .h(px(self.height))
                        .child((self.content)(index, heads[index], window, cx)),
                )
                .child(caption);
            // The tag sits on the top right corner of the card, on its border, so that the preview
            // and the name keep the whole width. It stands beside the card, not in it: an element
            // paints its border over its children, and the border would cross the word.
            let tag = choice.note.map(|note| {
                div()
                    .absolute()
                    .top(px(-TAG_RISE))
                    .right(px(TAG_INSET))
                    .px(px(5.))
                    .rounded(px(t.radii.pill))
                    .border_1()
                    .border_color(t.colors.border)
                    .bg(t.colors.bg)
                    .text_size(px(t.typography.micro))
                    .line_height(px(TAG_HEIGHT - 2.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(note)
            });
            grid = grid.child(
                div()
                    .relative()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .child(card.flex_grow().child(well))
                    .children(tag),
            );
        }
        grid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name of every card is drawn (owner's review of 6 Dec): a line over the foot of the
    /// preview, never most of it, which the preview rises to clear; a long one is cut and has its
    /// tooltip.
    #[test]
    fn every_card_keeps_its_name_and_a_long_one_has_its_tooltip() {
        const { assert!(CAPTION_HEIGHT * 4. <= PREVIEW_HEIGHT) };
        const { assert!(PREVIEW_RISE < CAPTION_HEIGHT) };
        assert!(!name_is_cut("Zoom", 11.));
        assert!(name_is_cut("Grow from the anchor", 11.));
    }

    #[test]
    fn selected_index_matches_on_id() {
        let choices = vec![PreviewChoice::new("a", "A"), PreviewChoice::new("b", "B")];
        assert_eq!(selected_index(&choices, Some(&"b".into())), Some(1));
        assert_eq!(selected_index(&choices, Some(&"zz".into())), None);
        assert_eq!(selected_index(&choices, None), None);
    }

    #[test]
    fn a_demonstration_is_given_in_milliseconds_and_defaults_to_a_fixed_preview() {
        assert_eq!(PreviewChoice::new("a", "A").demo, Duration::ZERO);
        assert_eq!(
            PreviewChoice::new("a", "A").demo(2_400).demo,
            Duration::from_millis(2_400)
        );
    }

    #[test]
    fn two_cards_and_their_gap_fit_a_narrow_window() {
        // The narrowest Settings window (960 px) minus the rail and the page padding still holds
        // several cards of the fixed width.
        const { assert!(2. * CARD_WIDTH + CARD_GAP < 400.) };
        // Carve's column (520 px, a padding of 16 on each side) holds six on one line, not seven.
        assert!(fits_one_row(520. - 32., 6) && !fits_one_row(520. - 32., 7));
    }

    #[test]
    fn the_grid_is_on_a_four_pixel_grid() {
        assert_eq!(CARD_GAP % 4., 0.);
        assert_eq!(CARD_PADDING % 2., 0.);
        assert_eq!(PREVIEW_HEIGHT.rem_euclid(2.), 0.);
        assert_eq!(TALL_PREVIEW_HEIGHT.rem_euclid(2.), 0.);
    }

    /// The well of a card is 68 px high, 92 for the effects whose particles leave the place of an
    /// icon; never lower than an icon needs.
    #[test]
    fn the_height_of_the_preview_is_the_default_one_unless_the_effect_asks_for_more() {
        let cards = |height: Option<f32>| {
            let cards = PreviewCards::new("heights", |_, _, _, _| div().into_any_element());
            match height {
                Some(height) => cards.preview_height(height),
                None => cards,
            }
        };
        assert_eq!(cards(None).height, PREVIEW_HEIGHT);
        assert_eq!(cards(Some(TALL_PREVIEW_HEIGHT)).height, 92.);
        assert_eq!(cards(Some(10.)).height, PREVIEW_HEIGHT);
    }

    /// A card is a preview, a name (a caption, not a line) and, for the default, a tag: no sentence
    /// under the name.
    #[test]
    fn a_card_has_a_name_and_a_tag_and_no_description() {
        let choice = PreviewChoice::new("bounce", "Bounce")
            .note("Default")
            .demo(2_400);
        assert_eq!(choice.label.as_ref(), "Bounce");
        assert_eq!(choice.note.as_ref().map(AsRef::as_ref), Some("Default"));
        assert!(PreviewChoice::new("a", "A").note.is_none());
        // The tag straddles the border at the top: it takes no room of the card.
        const { assert!(TAG_RISE > 0. && TAG_RISE <= TAG_HEIGHT) };
    }

    /// Every card has the same fixed width, whatever the number of cards: five are not wider than
    /// eight. The row holds as many as fit, and wraps with cards of that same width.
    #[test]
    fn the_columns_are_cards_of_one_fixed_width_and_never_more_than_the_cards_there_are() {
        assert_eq!(columns_for(0., 6), 1, "not measured yet");
        assert_eq!(columns_for(40., 6), 1, "narrower than a card: one");
        assert_eq!(columns_for(68., 6), 1);
        assert_eq!(columns_for(143., 6), 1);
        assert_eq!(columns_for(144., 6), 2, "68 + 8 + 68");
        assert_eq!(
            columns_for(660., 8),
            8,
            "the default Settings window: eight on a line"
        );
        assert_eq!(columns_for(660., 6), 6);
        assert_eq!(columns_for(2_000., 6), 6, "never more columns than cards");
        assert_eq!(columns_for(2_000., 0), 1);
        // However many cards a row holds, a card is CARD_WIDTH wide: the row of n cards is as long as
        // n cards and their gaps, and one more would not fit.
        for count in 1..=10 {
            for width in (68..1_600).step_by(7) {
                let width = width as f32;
                let columns = columns_for(width, count);
                let used = columns as f32 * CARD_WIDTH + (columns as f32 - 1.) * CARD_GAP;
                assert!(used <= width + 1e-3, "{count} {width}: {used}");
                let more = columns as f32 + 1.;
                assert!(
                    columns == count || more * CARD_WIDTH + (more - 1.) * CARD_GAP > width,
                    "{count} {width}: one more column would fit"
                );
            }
        }
    }

    #[test]
    fn cards_fit_one_row_when_the_width_holds_them_all() {
        assert!(fits_one_row(660., 8));
        assert!(fits_one_row(660., 1));
        // Eight cards need 8 × 68 + 7 × 8 = 600 px.
        assert!(fits_one_row(600., 8) && !fits_one_row(599., 8));
        assert!(!fits_one_row(300., 8));
    }
}
