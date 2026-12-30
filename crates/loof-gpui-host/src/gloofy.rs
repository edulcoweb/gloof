//! Gloofy of the Brand module, port of `assets/shared/gloofy.js`: options `motion`, `frequency`,
//! `force_animations` and `expressions`, randomly drawn expressions in `playful` mode, wink on
//! hover outside `still`, wake-up on appearance. Expressions are described once in
//! `assets/shared/gloofy-expressions.json`, also read by the Settings previews: each keyframe
//! sets the eyes (center, radii, rotation, pupil), the eyebrow and the mark, and each segment
//! follows its curve. The monogram is redrawn at each frame as a laid-out SVG.

use crate::dock::CubicBezier;
use loof_style::gloofy::REST_MARK;
pub use loof_style::gloofy::{BLEED, HEIGHT, Mark, Pose, WIDTH, document, rest};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    Still,
    Reactive,
    #[default]
    Playful,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Frequency {
    Calm,
    Normal,
    #[default]
    Lively,
}

impl Frequency {
    /// Window of the delay between two expressions, in milliseconds.
    fn window(self) -> (u64, u64) {
        match self {
            Self::Calm => (90_000, 180_000),
            Self::Normal => (45_000, 90_000),
            Self::Lively => (20_000, 45_000),
        }
    }
}

/// Options of the Brand module that tune Gloofy (`normalizeOptions`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub motion: Motion,
    pub frequency: Frequency,
    pub force_animations: bool,
    /// Expressions allowed in `playful` (`expressions` option), one bit per rank of `EXPRESSIONS`.
    pub expressions: Expressions,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            motion: Motion::default(),
            frequency: Frequency::default(),
            force_animations: false,
            expressions: Expressions::ALL,
        }
    }
}

/// Set of expressions, one bit per rank of `EXPRESSIONS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Expressions(u8);

impl Expressions {
    pub const ALL: Self = Self(u8::MAX);
    pub const NONE: Self = Self(0);

    pub fn contains(self, expression: Expression) -> bool {
        self.0 & expression.bit() != 0
    }

    /// List of the `expressions` option; absent or unreadable, all the expressions.
    pub fn parse(value: Option<&Value>) -> Self {
        let Some(items) = value.and_then(Value::as_array) else {
            return Self::ALL;
        };
        Self(
            items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(Expression::from_name)
                .fold(0, |bits, expression| bits | expression.bit()),
        )
    }
}

impl Options {
    pub fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            expressions: Expressions::parse(options.get("expressions")),
            motion: match text("motion") {
                Some("still") => Motion::Still,
                Some("reactive") => Motion::Reactive,
                _ => Motion::default(),
            },
            frequency: match text("frequency") {
                Some("calm") => Frequency::Calm,
                Some("normal") => Frequency::Normal,
                _ => Frequency::default(),
            },
            force_animations: options.get("force_animations").and_then(Value::as_bool)
                == Some(true),
        }
    }

    /// `allowsMotion`: never in `still`, and under "reduced animations" only if forced.
    pub fn allows_motion(self, reduced_motion: bool) -> bool {
        self.motion != Motion::Still && (!reduced_motion || self.force_animations)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expression {
    Wink,
    DoubleBlink,
    LookLeft,
    LookRight,
    Surprised,
    Squint,
    Bounce,
    Sleepy,
}

pub const EXPRESSIONS: [Expression; 8] = [
    Expression::Wink,
    Expression::DoubleBlink,
    Expression::LookLeft,
    Expression::LookRight,
    Expression::Surprised,
    Expression::Squint,
    Expression::Bounce,
    Expression::Sleepy,
];

impl Expression {
    /// Name of the expression in the `expressions` option and in Settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Wink => "wink",
            Self::DoubleBlink => "double_blink",
            Self::LookLeft => "look_left",
            Self::LookRight => "look_right",
            Self::Surprised => "surprised",
            Self::Squint => "squint",
            Self::Bounce => "bounce",
            Self::Sleepy => "sleepy",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        EXPRESSIONS
            .into_iter()
            .find(|expression| expression.name() == name)
    }

    fn bit(self) -> u8 {
        1 << EXPRESSIONS
            .iter()
            .position(|expression| *expression == self)
            .unwrap_or(0)
    }
}

/// `nextDelay`: a delay from the frequency window, `sample` in [0, 1].
pub fn next_delay(frequency: Frequency, sample: f32) -> Duration {
    let (low, high) = frequency.window();
    let sample = sample.clamp(0., 1.) as f64;
    Duration::from_millis((low as f64 + (high - low) as f64 * sample).round() as u64)
}

/// `chooseExpression` among the `allowed` expressions: one other than the previous, unless it is
/// the only one allowed; none when the selection is empty. `sample` in [0, 1].
pub fn choose(
    allowed: Expressions,
    previous: Option<Expression>,
    sample: f32,
) -> Option<Expression> {
    let permitted: Vec<Expression> = EXPRESSIONS
        .into_iter()
        .filter(|expression| allowed.contains(*expression))
        .collect();
    let fresh: Vec<Expression> = permitted
        .iter()
        .copied()
        .filter(|expression| Some(*expression) != previous)
        .collect();
    let candidates = if fresh.is_empty() { permitted } else { fresh };
    let sample = sample.clamp(0., 0.999_999);
    candidates
        .get((sample * candidates.len() as f32) as usize)
        .copied()
}

/// Pseudo-random draw in [0, 1) for the delays and the expressions.
pub fn random() -> f32 {
    thread_local! {
        static SEED: std::cell::Cell<u64> = std::cell::Cell::new(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0x9e37_79b9_7f4a_7c15, |elapsed| elapsed.as_nanos() as u64)
                | 1,
        );
    }
    SEED.with(|seed| {
        // xorshift64*
        let mut x = seed.get();
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        seed.set(x);
        (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32 / (1u64 << 24) as f32
    })
}

/// The expression in the shared data.
#[cfg(test)]
fn timeline(expression: Expression) -> Option<&'static loof_style::gloofy::Timeline> {
    loof_style::gloofy::timeline(expression.name())
}

/// `.gloofy-mark:not(.is-connected)`: mark at 38%, eyes squeezed to 70%; the gray comes from the
/// drawing's palette.
pub fn disconnected() -> Pose {
    let mut pose = rest();
    pose.mark.opacity = 0.38;
    pose.left.ry *= 0.7;
    pose.right.ry *= 0.7;
    pose
}

/// Duration of an expression in the shared data.
fn duration(expression: Expression) -> Duration {
    loof_style::gloofy::duration(expression.name())
}

/// Pose of an expression after `elapsed`.
pub fn expression_pose(expression: Expression, elapsed: Duration) -> Pose {
    loof_style::gloofy::expression_pose(expression.name(), elapsed)
}

/// Pose of the mark alone, under the wake-up's `cubic-bezier(.2, .8, .2, 1)` curve.
fn mark_keyframes(frames: &[(f32, Mark)], progress: f32) -> Mark {
    let curve = CubicBezier(0.2, 0.8, 0.2, 1.);
    let lerp = |a: Mark, b: Mark, t: f32| Mark {
        y: a.y + (b.y - a.y) * t,
        scale_y: a.scale_y + (b.scale_y - a.scale_y) * t,
        opacity: a.opacity + (b.opacity - a.opacity) * t,
    };
    let progress = progress.clamp(0., 1.);
    for pair in frames.windows(2) {
        let ((from_at, from), (to_at, to)) = (pair[0], pair[1]);
        if progress <= to_at {
            let span = (to_at - from_at).max(f32::EPSILON);
            return lerp(from, to, curve.ease((progress - from_at) / span));
        }
    }
    frames.last().map_or(REST_MARK, |(_, mark)| *mark)
}

pub const WAKE: Duration = Duration::from_millis(460);

/// `gloofy-wake` after `elapsed`: the mark straightens up as it appears.
pub fn wake(elapsed: Duration) -> Mark {
    mark_keyframes(
        &[
            (
                0.,
                Mark {
                    y: 2.,
                    scale_y: 0.88,
                    opacity: 0.38,
                },
            ),
            (
                0.65,
                Mark {
                    y: -1.,
                    scale_y: 1.04,
                    opacity: 1.,
                },
            ),
            (1., REST_MARK),
        ],
        elapsed.as_secs_f32() / WAKE.as_secs_f32(),
    )
}

/// `transition: transform .18s ease` toward the hover pose `translateY(-1px) scaleY(1.03)`.
const HOVER: Mark = Mark {
    y: -1.,
    scale_y: 1.03,
    opacity: 1.,
};
const HOVER_TRANSITION: Duration = Duration::from_millis(180);

/// State of an occurrence of the Brand module.
#[derive(Clone, Debug)]
pub struct State {
    pub options: Options,
    playing: Option<(Expression, Instant)>,
    pub previous: Option<Expression>,
    waking: Option<Instant>,
    hovered: bool,
    hover_changed: Option<Instant>,
    /// Generation of the next scheduled expression: an outdated wake-up is ignored.
    pub generation: u64,
}

impl State {
    /// New occurrence: it wakes up if motion is allowed.
    pub fn new(options: Options, allowed: bool, now: Instant) -> Self {
        Self {
            options,
            playing: None,
            previous: None,
            waking: allowed.then_some(now),
            hovered: false,
            hover_changed: None,
            generation: 0,
        }
    }

    /// Plays `expression` if motion is allowed; the scheduling in progress is cancelled.
    pub fn play(&mut self, expression: Expression, allowed: bool, now: Instant) {
        if !allowed {
            return;
        }
        self.generation += 1;
        self.playing = Some((expression, now));
        self.previous = Some(expression);
    }

    /// Wakes up again, on the core's return for example.
    pub fn wake(&mut self, allowed: bool, now: Instant) {
        self.waking = allowed.then_some(now);
    }

    /// Suspends all animation: the current expression stops and the scheduled wake-up is cancelled.
    pub fn pause(&mut self) {
        self.generation += 1;
        self.playing = None;
        self.waking = None;
        self.hover_changed = None;
    }

    pub fn hover(&mut self, hovered: bool, now: Instant) {
        if self.hovered != hovered {
            self.hovered = hovered;
            self.hover_changed = Some(now);
        }
    }

    /// An expression has just finished: the next one is to be scheduled.
    pub fn finish(&mut self, now: Instant) -> bool {
        match self.playing {
            Some((expression, start)) if now >= start + duration(expression) => {
                self.playing = None;
                true
            }
            _ => false,
        }
    }

    /// An animation or a transition is in progress at `now`.
    pub fn animating(&self, now: Instant) -> bool {
        self.playing.is_some()
            || self.waking.is_some_and(|start| now < start + WAKE)
            || self
                .hover_changed
                .is_some_and(|start| now < start + HOVER_TRANSITION)
    }

    /// Pose at `now`; motionless when motion is not allowed.
    pub fn pose(&self, allowed: bool, now: Instant) -> Pose {
        if !allowed {
            return rest();
        }
        let mut pose = self.playing.map_or_else(rest, |(expression, start)| {
            expression_pose(expression, now.saturating_duration_since(start))
        });
        // An animation of the mark (wake-up, bounce) takes precedence over the hover transition.
        let waking = self
            .waking
            .map(|start| now.saturating_duration_since(start))
            .filter(|elapsed| *elapsed < WAKE);
        if let Some(elapsed) = waking {
            pose.mark = wake(elapsed);
        } else if pose.mark == REST_MARK {
            let progress = self.hover_changed.map_or(1., |start| {
                CubicBezier::EASE.ease(
                    now.saturating_duration_since(start).as_secs_f32()
                        / HOVER_TRANSITION.as_secs_f32(),
                )
            });
            let (from, to) = if self.hovered {
                (REST_MARK, HOVER)
            } else {
                (HOVER, REST_MARK)
            };
            pose.mark = if progress >= 1. {
                to
            } else {
                Mark {
                    y: from.y + (to.y - from.y) * progress,
                    scale_y: from.scale_y + (to.scale_y - from.scale_y) * progress,
                    opacity: 1.,
                }
            };
        }
        pose
    }
}

/// A surface that shows Gloofy, a Status bar or a Dock: what the scheduling below needs of
/// it. Each Gloofy is known by a key of the surface's own.
pub trait Stage: Sized + 'static {
    fn gloofy_states(&mut self) -> &mut HashMap<String, State>;
    /// Windows "Effets d'animation" setting turned off.
    fn motion_reduced(&self) -> bool;
    /// [`active`], for this surface.
    fn gloofy_awake(&self) -> bool;
    /// Something shows Gloofy right now; a retracted Dock plays to nobody and tries again later.
    fn gloofy_seen(&self) -> bool {
        true
    }
}

/// Gloofy active (link open, screen free, outside full-screen saving): scheduling, and wake-up
/// if `wake` (return of the core, like `is-waking`); otherwise everything stops.
pub fn resume<S: Stage>(stage: &mut S, wake: bool, cx: &mut gpui::Context<S>) {
    let now = Instant::now();
    let active = stage.gloofy_awake();
    let reduced = stage.motion_reduced();
    let ids: Vec<String> = stage.gloofy_states().keys().cloned().collect();
    for id in &ids {
        let state = stage.gloofy_states().get_mut(id).expect("recorded id");
        state.pause();
        if active && wake {
            state.wake(state.options.allows_motion(reduced), now);
        }
    }
    if active {
        for id in &ids {
            schedule(stage, id, cx);
        }
    }
    cx.notify();
}

/// Wakes Gloofy after a delay from its frequency, for a randomly drawn expression; only in
/// `playful` and when motion is allowed.
fn schedule<S: Stage>(stage: &mut S, id: &str, cx: &mut gpui::Context<S>) {
    let reduced = stage.motion_reduced();
    let active = stage.gloofy_awake();
    let Some(state) = stage.gloofy_states().get_mut(id) else {
        return;
    };
    if !active
        || state.options.motion != Motion::Playful
        || !state.options.allows_motion(reduced)
        || state.options.expressions == Expressions::NONE
    {
        return;
    }
    state.generation += 1;
    let generation = state.generation;
    let delay = next_delay(state.options.frequency, random());
    let id = id.to_owned();
    cx.spawn(async move |stage, cx| {
        gpui::Timer::after(delay).await;
        let _ = stage.update(cx, |stage, cx| {
            let reduced = stage.motion_reduced();
            let seen = stage.gloofy_seen();
            let Some(state) = stage
                .gloofy_states()
                .get_mut(&id)
                .filter(|state| state.generation == generation)
            else {
                return;
            };
            if !seen {
                schedule(stage, &id, cx);
                return;
            }
            let allowed = state.options.allows_motion(reduced);
            if let Some(expression) = choose(state.options.expressions, state.previous, random()) {
                state.play(expression, allowed, Instant::now());
                cx.notify();
            }
        });
    })
    .detach();
}

/// The pose of the Gloofy `id` at this frame, which appears with it. A finished expression gives
/// way to the next one, like the first one after waking.
pub fn pose_of<S: Stage>(
    stage: &mut S,
    id: &str,
    options: Options,
    cx: &mut gpui::Context<S>,
) -> Pose {
    let now = Instant::now();
    let allowed = stage.gloofy_awake() && options.allows_motion(stage.motion_reduced());
    let states = stage.gloofy_states();
    let created = !states.contains_key(id);
    let state = states
        .entry(id.to_owned())
        .or_insert_with(|| State::new(options, allowed, now));
    if state.finish(now) || created {
        schedule(stage, id, cx);
    }
    stage.gloofy_states()[id].pose(allowed, now)
}

/// `pointerenter`: Gloofy winks outside `still`, and takes its hover pose.
pub fn hover<S: Stage>(stage: &mut S, id: &str, options: Options, hovered: bool) {
    let now = Instant::now();
    let allowed = stage.gloofy_awake() && options.allows_motion(stage.motion_reduced());
    if let Some(state) = stage.gloofy_states().get_mut(id) {
        state.hover(hovered, now);
        if hovered && options.motion != Motion::Still {
            state.play(Expression::Wink, allowed, now);
        }
    }
}

/// Gloofy may move: link to the core open, Bar not covered, and no full-screen application
/// in the foreground under `fullscreen_saving` `economy` or `standby`. Otherwise it
/// freezes at rest, hover included.
pub fn active(connected: bool, covered: bool, saving: crate::foreground::Saving) -> bool {
    connected && !covered && saving == crate::foreground::Saving::Normal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gloofy_freezes_under_a_fullscreen_application_unless_saving_is_normal() {
        use crate::foreground::Saving;
        assert!(active(true, false, Saving::Normal));
        assert!(!active(true, false, Saving::Economy));
        assert!(!active(true, false, Saving::Standby));
        // Link cut or Bar covered: frozen whatever the setting.
        assert!(!active(false, false, Saving::Normal));
        assert!(!active(true, true, Saving::Normal));
    }

    #[test]
    fn options_normalize_like_the_shared_runtime() {
        assert_eq!(Options::parse(&Value::Null), Options::default());
        assert_eq!(
            Options::default().motion,
            Motion::Playful,
            "product default"
        );
        assert_eq!(
            Options::default().frequency,
            Frequency::Lively,
            "product default"
        );
        let options = Options::parse(&serde_json::json!({
            "motion": "reactive", "frequency": "normal", "force_animations": true
        }));
        assert_eq!(options.motion, Motion::Reactive);
        assert_eq!(options.frequency, Frequency::Normal);
        assert!(options.force_animations);
        assert_eq!(
            Options::parse(&serde_json::json!({ "motion": "wild", "frequency": 3 })),
            Options::default()
        );
    }

    #[test]
    fn motion_is_allowed_unless_still_or_reduced_without_force() {
        let reactive = Options {
            motion: Motion::Reactive,
            ..Options::default()
        };
        assert!(reactive.allows_motion(false));
        assert!(!reactive.allows_motion(true));
        let forced = Options {
            force_animations: true,
            ..reactive
        };
        assert!(forced.allows_motion(true));
        let still = Options {
            motion: Motion::Still,
            force_animations: true,
            ..reactive
        };
        assert!(!still.allows_motion(false));
    }

    #[test]
    fn delays_and_choices_follow_the_shared_runtime() {
        assert_eq!(
            next_delay(Frequency::Calm, 0.),
            Duration::from_millis(90_000)
        );
        assert_eq!(
            next_delay(Frequency::Lively, 1.),
            Duration::from_millis(45_000)
        );
        let all = Expressions::ALL;
        assert_eq!(choose(all, None, 0.), Some(Expression::Wink));
        assert_eq!(
            choose(all, Some(Expression::Wink), 0.),
            Some(Expression::DoubleBlink)
        );
        assert_eq!(choose(all, None, 1.), Some(Expression::Sleepy));
        let picked = Expressions::parse(Some(&serde_json::json!(["bounce", "sleepy", "bogus"])));
        assert!(picked.contains(Expression::Bounce) && !picked.contains(Expression::Wink));
        assert_eq!(
            choose(picked, Some(Expression::Bounce), 0.),
            Some(Expression::Sleepy)
        );
        let alone = Expressions::parse(Some(&serde_json::json!(["squint"])));
        assert_eq!(
            choose(alone, Some(Expression::Squint), 0.5),
            Some(Expression::Squint)
        );
        let none = Expressions::parse(Some(&serde_json::json!([])));
        assert_eq!(none, Expressions::NONE);
        assert_eq!(choose(none, None, 0.5), None);
        assert_eq!(Expressions::parse(None), Expressions::ALL);
        for expression in EXPRESSIONS {
            assert_eq!(Expression::from_name(expression.name()), Some(expression));
        }
        for _ in 0..64 {
            assert!((0. ..1.).contains(&random()));
        }
    }

    #[test]
    fn every_expression_is_described_and_starts_and_ends_at_rest() {
        let rest = rest();
        assert_eq!((rest.left.cx, rest.right.cx, rest.stroke), (13., 48., 4.));
        for expression in EXPRESSIONS {
            let timeline = timeline(expression)
                .unwrap_or_else(|| panic!("{} missing from the data", expression.name()));
            assert!(timeline.duration > Duration::ZERO);
            let offsets: Vec<f32> = timeline.frames.iter().map(|(at, _, _)| *at).collect();
            assert_eq!(offsets.first(), Some(&0.), "{}", expression.name());
            assert_eq!(offsets.last(), Some(&1.), "{}", expression.name());
            assert!(offsets.windows(2).all(|pair| pair[0] < pair[1]));
            assert_eq!(expression_pose(expression, Duration::ZERO), rest);
            assert_eq!(expression_pose(expression, timeline.duration), rest);
        }
    }

    #[test]
    fn expressions_shape_the_eyes_as_designed() {
        let at = |expression: Expression, fraction: f32| {
            expression_pose(expression, duration(expression).mul_f32(fraction))
        };
        // Wink: the ring becomes a line.
        assert!(at(Expression::Wink, 0.5).right.ry < 1.5);
        // Look to the right: the eyes move closer, the right eye (the farthest) shrinks, pupils.
        let right = at(Expression::LookRight, 0.5);
        assert!(right.right.cx - right.left.cx < 35.);
        assert!(right.right.rx < right.left.rx);
        assert!(right.left.pupil_r > 0. && right.right.pupil_x > 0.);
        let left = at(Expression::LookLeft, 0.5);
        assert!(left.left.rx < left.right.rx && left.right.pupil_x < 0.);
        // Surprise: first smaller and lower, then large under the raised eyebrow.
        let crouch = at(Expression::Surprised, 0.16);
        assert!(crouch.left.ry < 12. && crouch.left.cy > 14.);
        let wide = at(Expression::Surprised, 0.26);
        assert!(wide.left.ry > 12. && wide.brow.opacity > 0.9);
        assert!(wide.brow.y - wide.brow.bend < wide.left.cy - wide.left.ry - 4.);
        // Squint and sleep: lowered frame, sleep as solid flat bars.
        assert!(at(Expression::Squint, 0.5).mark.y > 0.);
        let sleepy = at(Expression::Sleepy, 0.7);
        assert!(sleepy.right.ry < 1. && sleepy.left.ry < 3. && sleepy.brow.bend < 2.);
        assert!(sleepy.mark.y > 0.);
        // Bounce: the mark goes up.
        assert!(at(Expression::Bounce, 0.44).mark.y < -3.);
    }

    #[test]
    fn segment_easing_is_not_linear() {
        // Half-closed wink: the ease_in_out curve slows the start of the segment.
        let timeline = timeline(Expression::Wink).unwrap();
        let quarter = timeline.sample(0.18 + (0.42 - 0.18) * 0.25).right.ry;
        let linear = 12. + (1.2 - 12.) * 0.25;
        assert!(quarter > linear + 1., "{quarter} against {linear}");
    }

    #[test]
    fn state_wakes_plays_and_rests_without_motion() {
        let now = Instant::now();
        let mut state = State::new(Options::default(), true, now);
        assert!(state.animating(now));
        assert_eq!(state.pose(true, now).mark.opacity, 0.38);
        let later = now + WAKE;
        assert!(!state.animating(later));
        assert_eq!(state.pose(true, later), rest());
        state.play(Expression::Wink, true, later);
        assert_eq!(state.previous, Some(Expression::Wink));
        assert!(!state.finish(later));
        assert!(state.finish(later + duration(Expression::Wink)));
        state.play(Expression::Squint, false, later);
        assert_eq!(state.previous, Some(Expression::Wink));
        assert_eq!(state.pose(false, now), rest());
    }

    #[test]
    fn pause_stops_everything_and_wake_replays_the_wake_up() {
        let now = Instant::now();
        let mut state = State::new(Options::default(), true, now);
        state.play(Expression::Bounce, true, now);
        let generation = state.generation;
        state.pause();
        assert!(
            state.generation > generation,
            "a scheduled wake-up is cancelled"
        );
        assert!(!state.animating(now));
        assert_eq!(state.pose(true, now), rest());
        state.wake(true, now);
        assert!(state.animating(now));
        assert_eq!(state.pose(true, now).mark.opacity, 0.38);
        let asleep = disconnected();
        assert_eq!(asleep.mark.opacity, 0.38);
        assert!((asleep.left.ry - 8.4).abs() < 1e-4);
    }

    #[test]
    fn the_document_draws_pupils_and_brow_only_when_present() {
        let (body, view_box) = document(&rest(), "#b853ca", "#eceef2");
        assert!(body.contains(r##"<ellipse cx="13" cy="14" rx="10" ry="12" fill="#b853ca"/>"##));
        assert!(!body.contains("<path") && !body.contains("<mask") && !body.contains("<circle"));
        let height: f32 = view_box.split(' ').nth(3).unwrap().parse().unwrap();
        assert!((62. / height - WIDTH / (HEIGHT + 2. * BLEED)).abs() < 1e-3);
        let look = expression_pose(Expression::LookLeft, Duration::from_millis(600));
        let (body, _) = document(&look, "#b853ca", "#eceef2");
        assert!(body.contains(r#"mask="url(#gloofy-pupil)""#) && body.contains("<circle"));
        let surprised = expression_pose(Expression::Surprised, Duration::from_millis(500));
        assert!(
            document(&surprised, "#b853ca", "#eceef2")
                .0
                .contains("<path")
        );
    }
}
