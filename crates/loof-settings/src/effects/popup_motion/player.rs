//! The preview of the page: the popup playing the act of the tab, with its play button and its time
//! in % of the act. It is the explanation of every setting of the page: it plays the act once when
//! it comes into view and again a moment after a setting changes (as the cards of a choice do,
//! [`loof_gpui_kit::playback`]); the time slider holds it at any instant. It asks for frames only
//! while it plays, [`PREVIEW_FRAME`] apart at the most. Reduced motion leaves it still, at the
//! end of the act; the slider still moves it.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, ElementId, IntoElement, RenderOnce, Task, Window, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::playback::{ARRIVAL_DELAY, RESTART_DELAY};
use loof_gpui_kit::preview_cards::PREVIEW_FRAME;
use loof_gpui_kit::slider::Slider;
use loof_gpui_kit::tokens::tokens;
use loof_style::popup_score::Score;

use super::Phase;
use super::presets::{act_of, played};
use super::scene::{self, Scene};

/// The scene of the preview: the card's, this many times larger.
pub const STAGE_SCALE: f32 = 3.;

/// The scene of the preview.
pub fn stage() -> Scene {
    Scene::CARD.scaled(STAGE_SCALE)
}

/// The preview of `phase` of `score`.
#[derive(IntoElement)]
pub struct Player {
    id: ElementId,
    score: Score,
    phase: Phase,
    reduced: bool,
    /// Held at this instant of the act (captures): nothing plays.
    frozen: Option<f32>,
    /// Changed, the act plays again from its start (a preset picked).
    replay: u64,
}

impl Player {
    pub fn new(id: impl Into<ElementId>, score: Score, phase: Phase) -> Self {
        Self {
            id: id.into(),
            score,
            phase,
            reduced: false,
            frozen: None,
            replay: 0,
        }
    }

    pub fn reduced(mut self, reduced: bool) -> Self {
        self.reduced = reduced;
        self
    }

    pub fn frozen(mut self, at: Option<f32>) -> Self {
        self.frozen = at;
        self
    }

    pub fn replay(mut self, replay: u64) -> Self {
        self.replay = replay;
        self
    }
}

/// Where the preview stands between two frames.
struct Playing {
    /// The instant of the act shown, 0 to 1.
    at: f32,
    /// Since when it plays, and from which instant.
    since: Option<(Instant, f32)>,
    /// The act and the settings it last played, and when it plays them again.
    token: Option<u64>,
    due: Option<Instant>,
    sleeper: Option<Task<()>>,
    /// When the last frame was asked for, and the timer of the next one.
    last_frame: Option<Instant>,
    ticker: Option<Task<()>>,
}

impl Playing {
    fn new() -> Self {
        Self {
            at: 1.,
            since: None,
            token: None,
            due: None,
            sleeper: None,
            last_frame: None,
            ticker: None,
        }
    }

    /// Plays from the start in `delay`.
    fn schedule(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.due = Some(Instant::now() + delay);
        self.sleeper = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        }));
    }

    /// `true` when the next frame can be drawn at the next frame of the window; otherwise a timer
    /// asks for it [`PREVIEW_FRAME`] after the last one.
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
                this.update(cx, |playing, cx| {
                    playing.ticker = None;
                    cx.notify();
                })
                .ok();
            }));
        }
        false
    }
}

/// The length of `phase` of `score`, ms.
fn length(score: &Score, phase: Phase) -> f32 {
    match phase {
        Phase::Entrance => score.enter_ms,
        Phase::Exit => score.exit_ms,
    }
}

impl RenderOnce for Player {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let state = window.use_keyed_state((self.id.clone(), "playing"), cx, |_, _| Playing::new());
        let token = super::presets::token(&self.score)
            ^ (self.phase == Phase::Exit) as u64
            ^ self.replay.rotate_left(17);
        let length_ms = length(&self.score, self.phase);
        let (frozen, reduced) = (self.frozen.is_some(), self.reduced);
        let now = Instant::now();
        let (at, playing, frame_now) = state.update(cx, |state, cx| {
            if state.token != Some(token) {
                let first = state.token.is_none();
                state.token = Some(token);
                if !reduced && !frozen {
                    state.schedule(if first { ARRIVAL_DELAY } else { RESTART_DELAY }, cx);
                }
            }
            if state.due.is_some_and(|due| now >= due) {
                state.due = None;
                state.sleeper = None;
                state.since = Some((now, 0.));
            }
            if reduced || frozen {
                state.since = None;
            }
            if let Some((since, from)) = state.since {
                let elapsed = now.saturating_duration_since(since).as_secs_f32() * 1_000.;
                let at = if length_ms <= 0. {
                    1.
                } else {
                    from + elapsed / length_ms
                };
                if at >= 1. {
                    state.at = 1.;
                    state.since = None;
                } else {
                    state.at = at;
                }
            }
            let playing = state.since.is_some();
            if !playing {
                state.last_frame = None;
                state.ticker = None;
            }
            let frame_now = playing && state.next_frame(now, cx);
            (state.at, playing, frame_now)
        });
        if frame_now {
            window.request_animation_frame();
        }
        let at = self.frozen.unwrap_or(at).clamp(0., 1.);
        let scene = stage();
        let score = self.score;
        let act = act_of(&score, self.phase);
        let frame = played(&scene, &score, self.phase, at);
        let shape = scene::shape(&scene, &act, frame, score.origin);
        // The trigger is used while the popup opens.
        let pressed = self.phase == Phase::Entrance && playing;
        let stage = div()
            .flex()
            .justify_center()
            .py(px(t.spacing.sm))
            .rounded(px(t.radii.md))
            .border_1()
            .border_color(t.colors.border_subtle)
            .bg(t.colors.card_bg)
            .child(scene::element(&scene, Some(shape), None, pressed, &t));
        let toggle = {
            let state = state.clone();
            Button::icon_button(
                (self.id.clone(), "play"),
                if playing { Icon::Pause } else { Icon::Play },
            )
            .small()
            .ghost()
            .tooltip(if playing { "Pause" } else { "Play" })
            .disabled(reduced)
            .on_click(move |_, cx| {
                state.update(cx, |state, cx| {
                    if state.since.is_some() {
                        state.since = None;
                    } else {
                        let from = if state.at >= 1. { 0. } else { state.at };
                        state.since = Some((Instant::now(), from));
                    }
                    state.due = None;
                    cx.notify();
                });
            })
        };
        let time = {
            let state = state.clone();
            Slider::new((self.id.clone(), "time"), f64::from(at * 100.))
                .range(0., 100.)
                .step(1.)
                .unit("%")
                .without_steps()
                .plain_field()
                .field_width(loof_gpui_kit::slider::ROW_FIELD_WIDTH)
                .min_track(loof_gpui_kit::slider::ROW_TRACK_MIN)
                .on_change(move |value, _, cx| {
                    state.update(cx, |state, cx| {
                        state.since = None;
                        state.due = None;
                        state.at = (value / 100.).clamp(0., 1.) as f32;
                        cx.notify();
                    });
                })
        };
        div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .child(stage)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t.spacing.xs))
                    .child(toggle)
                    .child(div().flex_1().min_w_0().child(time)),
            )
            .into_any_element()
    }
}

/// The preview as an element.
pub fn player(
    id: impl Into<ElementId>,
    score: Score,
    phase: Phase,
    reduced: bool,
    frozen: Option<f32>,
    replay: u64,
) -> AnyElement {
    Player::new(id, score, phase)
        .reduced(reduced)
        .frozen(frozen)
        .replay(replay)
        .into_any_element()
}
