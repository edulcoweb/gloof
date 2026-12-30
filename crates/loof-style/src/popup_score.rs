//! The score of a popup's motion (Popup motion 3): every component (zoom, slide, fade, bounce,
//! funnel, rotation, tilt, waves, folds) is switched on or off, plays on its own range of the time
//! and, where it has a tempo, on its own curve. An entrance is an [`Act`]; an exit is another one of
//! its own, or the entrance played backwards. A component that is off keeps its values and rests.
//!
//! This is what the page of the Effect shows as a timeline, and what the shell plays: the pose of
//! the frame ([`Pose`]) and how far each component of the warp is gone ([`Gone`]), which
//! [`crate::popup_warp::Strip::at_each`] draws.

use crate::easing::CubicBezier;
use crate::popup::{self, ActTokens, SpanTokens};
use crate::popup_motion::{
    MAX_BOUNCE, MAX_CURVE_Y, MIN_CURVE_Y, Pose, PresentationKind, bounce_tail,
};
use crate::popup_warp::{Deform, Gone};
use crate::resolve::{Style, Token};
use crate::value::{PopupOrigin, Value};

/// When a component plays within its act, and on which curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub on: bool,
    /// The start and the end of its range, shares of the act's duration.
    pub start: f32,
    pub end: f32,
    /// `x1, y1, x2, y2` of its tempo, a cubic Bézier curve over its own range.
    pub curve: [f32; 4],
}

impl Span {
    pub const LINEAR: [f32; 4] = [0., 0., 1., 1.];
    pub const EMPHASIZED: [f32; 4] = [0.2, 0.8, 0.2, 1.];
    /// The shortest range a component may be given.
    pub const MIN_LENGTH: f32 = 0.05;

    /// Off, over the whole act once switched on.
    pub const OFF: Self = Self {
        on: false,
        start: 0.,
        end: 1.,
        curve: Self::EMPHASIZED,
    };

    /// On, over the whole act.
    pub const fn whole(curve: [f32; 4]) -> Self {
        Self {
            on: true,
            start: 0.,
            end: 1.,
            curve,
        }
    }

    /// On, from `start` to `end`.
    pub const fn over(start: f32, end: f32, curve: [f32; 4]) -> Self {
        Self {
            on: true,
            start,
            end,
            curve,
        }
    }

    /// The range, brought back inside the act and to [`Self::MIN_LENGTH`] at least.
    pub fn range(&self) -> (f32, f32) {
        let start = self.start.clamp(0., 1. - Self::MIN_LENGTH);
        (start, self.end.clamp(start + Self::MIN_LENGTH, 1.))
    }

    /// How far into its own range the component is at `at` of the act, 0 to 1, in time: no curve.
    pub fn local(&self, at: f32) -> f32 {
        let (start, end) = self.range();
        ((at - start) / (end - start)).clamp(0., 1.)
    }

    /// Its tempo as a curve, `x` held between 0 and 1, `y` between -1 and 2.
    pub fn tempo(&self) -> CubicBezier {
        let [x1, y1, x2, y2] = self.curve;
        CubicBezier(
            x1.clamp(0., 1.),
            y1.clamp(MIN_CURVE_Y, MAX_CURVE_Y),
            x2.clamp(0., 1.),
            y2.clamp(MIN_CURVE_Y, MAX_CURVE_Y),
        )
    }

    /// How far along its movement the component is at `at` of the act: 0 before its range, 1 after
    /// it, on its curve between (which may pass 0 and 1). Off, it is done from the start.
    pub fn along(&self, at: f32) -> f32 {
        if !self.on {
            return 1.;
        }
        let local = self.local(at);
        if local <= 0. {
            0.
        } else if local >= 1. {
            1.
        } else {
            self.tempo().ease(local)
        }
    }

    /// The same movement played backwards in the time of the act: where this one is `a` along at
    /// `t`, the mirrored one is `1 - a` along at `1 - t`.
    pub fn mirrored(self) -> Self {
        let (start, end) = self.range();
        let [x1, y1, x2, y2] = self.curve;
        Self {
            on: self.on,
            start: 1. - end,
            end: 1. - start,
            curve: [1. - x2, 1. - y2, 1. - x1, 1. - y1],
        }
    }
}

/// One direction of a popup's motion: its components, each with its range and its values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Act {
    pub zoom: Span,
    /// The size the zoom starts from (an entrance) or ends at (an exit), a share of the popup's: 0
    /// is a point.
    pub zoom_from: f32,
    pub slide: Span,
    /// How far the slide comes from, logical pixels, on the side of the origin.
    pub slide_distance: f32,
    pub fade: Span,
    /// The bounce has no curve: it overshoots, comes back under and settles over its range.
    pub bounce: Span,
    /// Its overshoot, percent of the size.
    pub bounce_overshoot: f32,
    pub funnel: Span,
    pub rotation: Span,
    pub tilt: Span,
    pub waves: Span,
    pub folds: Span,
    /// The values of the five components of the warp, whatever their switches say.
    pub deform: Deform,
}

impl Act {
    /// The values of the warp the Effect starts from (its manifest's defaults): a genie's funnel, a
    /// quarter turn, a tilt of 45 degrees, two waves of 12 px and four folds, each played once its
    /// component is switched on.
    pub const DEFORM: Deform = Deform {
        rotation: 90.,
        tilt_x: 45.,
        wave_amplitude: 12.,
        fold_count: 4.,
        ..Deform::GENIE
    };

    /// Nothing moves.
    pub const STILL: Self = Self {
        zoom: Span::OFF,
        zoom_from: 0.92,
        slide: Span::OFF,
        slide_distance: 32.,
        fade: Span::OFF,
        bounce: Span {
            start: 0.6,
            ..Span::OFF
        },
        bounce_overshoot: 3.5,
        funnel: Span::OFF,
        rotation: Span::OFF,
        tilt: Span::OFF,
        waves: Span::OFF,
        folds: Span::OFF,
        deform: Self::DEFORM,
    };

    /// The default entrance: a zoom from the center while fading.
    pub const DEFAULT: Self = Self {
        zoom: Span::whole(Span::EMPHASIZED),
        fade: Span::whole(Span::EMPHASIZED),
        ..Self::STILL
    };

    fn spans(&self) -> [&Span; 9] {
        [
            &self.zoom,
            &self.slide,
            &self.fade,
            &self.bounce,
            &self.funnel,
            &self.rotation,
            &self.tilt,
            &self.waves,
            &self.folds,
        ]
    }

    /// Does any component play?
    pub fn moves(&self) -> bool {
        self.spans().iter().any(|span| span.on)
    }

    /// Does a component of the warp play? A pose alone cannot draw it.
    pub fn warps(&self) -> bool {
        self.funnel.on || self.rotation.on || self.tilt.on || self.waves.on || self.folds.on
    }

    /// The values of the warp as they are played: a component that is off is neutral.
    pub fn played(&self) -> Deform {
        let (d, off) = (self.deform, Deform::NEUTRAL);
        Deform {
            neck: if self.funnel.on { d.neck } else { off.neck },
            travel: if self.funnel.on { d.travel } else { off.travel },
            rotation: if self.rotation.on { d.rotation } else { 0. },
            turns: if self.rotation.on { d.turns } else { 0. },
            tilt_x: if self.tilt.on { d.tilt_x } else { 0. },
            tilt_y: if self.tilt.on { d.tilt_y } else { 0. },
            wave_amplitude: if self.waves.on { d.wave_amplitude } else { 0. },
            fold_count: if self.folds.on { d.fold_count } else { 0. },
            ..d
        }
    }

    /// The tempo of the act as a whole, for what moves along with it: the curve of its first
    /// component on that has one, else the emphasized curve.
    pub fn tempo(&self) -> CubicBezier {
        [
            &self.zoom,
            &self.slide,
            &self.fade,
            &self.funnel,
            &self.rotation,
            &self.tilt,
            &self.folds,
        ]
        .into_iter()
        .find(|span| span.on)
        .map_or(Span::OFF.tempo(), Span::tempo)
    }

    /// What a pose alone can play of this act, where nothing can draw its warp: the warp's
    /// components rest, and a funnel that would have taken the popup into its origin zooms it from
    /// there instead, as far as it travels.
    pub fn posed(self) -> Self {
        let mut act = self;
        if self.funnel.on {
            let travel = self.deform.travel.clamp(0., 1.);
            if self.zoom.on {
                act.zoom_from = self.zoom_from.clamp(0., 1.) * (1. - travel);
            } else {
                act.zoom = self.funnel;
                act.zoom_from = 1. - travel;
            }
        }
        for span in [
            &mut act.funnel,
            &mut act.rotation,
            &mut act.tilt,
            &mut act.waves,
            &mut act.folds,
        ] {
            span.on = false;
        }
        act
    }

    /// How far the slide of this act comes from, 0 when it is off.
    pub fn slid(&self) -> f32 {
        if self.slide.on {
            self.slide_distance.max(0.)
        } else {
            0.
        }
    }

    /// How far past its size the bounce of this act takes the popup, a share of it, 0 when off.
    pub fn overshoot(&self) -> f32 {
        if self.bounce.on {
            self.bounce_overshoot.clamp(0., MAX_BOUNCE) / 100.
        } else {
            0.
        }
    }

    /// The same act played backwards: an entrance as an exit, in the exit's own time.
    pub fn mirrored(self) -> Self {
        Self {
            zoom: self.zoom.mirrored(),
            slide: self.slide.mirrored(),
            fade: self.fade.mirrored(),
            bounce: self.bounce.mirrored(),
            funnel: self.funnel.mirrored(),
            rotation: self.rotation.mirrored(),
            tilt: self.tilt.mirrored(),
            waves: self.waves.mirrored(),
            folds: self.folds.mirrored(),
            ..self
        }
    }

    /// The frame of an entrance at `at` of its time: every component comes in over its range.
    /// `shift` is where the slide comes from ([`crate::popup_motion::entry_shift`]).
    pub fn entering(&self, at: f32, shift: (f32, f32)) -> Frame {
        self.frame(|span| 1. - span.along(at), self.bounce.local(at), shift)
    }

    /// The frame of an exit at `at` of its time: every component goes out over its range.
    pub fn leaving(&self, at: f32, shift: (f32, f32)) -> Frame {
        self.frame(|span| span.along(at), 1. - self.bounce.local(at), shift)
    }

    /// `gone`: how far a component is from rest. `settled`: how far the bounce is into its tail.
    fn frame(&self, gone: impl Fn(&Span) -> f32, settled: f32, shift: (f32, f32)) -> Frame {
        let on = |span: &Span| if span.on { gone(span) } else { 0. };
        let from = self.zoom_from.clamp(0., 1.);
        let mut scale = 1. - (1. - from) * on(&self.zoom);
        if self.bounce.on && settled > 0. && settled < 1. {
            scale += bounce_tail(settled, self.bounce_overshoot.clamp(0., MAX_BOUNCE));
        }
        let slid = on(&self.slide);
        Frame {
            pose: Pose {
                opacity: (1. - on(&self.fade)).clamp(0., 1.),
                scale: scale.max(0.),
                offset: (shift.0 * slid, shift.1 * slid),
            },
            gone: Gone {
                funnel: on(&self.funnel),
                rotation: on(&self.rotation),
                tilt: on(&self.tilt),
                waves: on(&self.waves),
                folds: on(&self.folds),
            },
        }
    }
}

/// One instant of an act: the pose, and how far each component of the warp is gone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub pose: Pose,
    pub gone: Gone,
}

impl Frame {
    pub const REST: Self = Self {
        pose: Pose::REST,
        gone: Gone::REST,
    };
}

/// Where the motion of a popup starts from: what its zoom, its rotation and its tilt are about, the
/// side its slide comes from and where its funnel pours out of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The trigger of the popup, or its center when it has none (an Overlay).
    Trigger,
    /// The pointer, or the trigger when it is not known.
    Cursor,
    /// One of nine points of the popup: 0 to 8, by rows from the top left; 4 is the center.
    Point(u8),
}

impl Origin {
    pub const CENTER: Self = Self::Point(4);
    const WORDS: [&'static str; 9] = [
        "top-left",
        "top",
        "top-right",
        "left",
        "center",
        "right",
        "bottom-left",
        "bottom",
        "bottom-right",
    ];

    /// The origin a value of the Effect's `origin` choice names. `auto` and `nearest-edge`, of the
    /// versions before 3, are the trigger.
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "trigger" | "auto" | "nearest-edge" => Some(Self::Trigger),
            "cursor" => Some(Self::Cursor),
            word => Self::WORDS
                .iter()
                .position(|known| *known == word)
                .map(|index| Self::Point(index as u8)),
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Trigger => "trigger",
            Self::Cursor => "cursor",
            Self::Point(index) => Self::WORDS[usize::from(index.min(8))],
        }
    }

    /// The point in a popup of `size`, `trigger` and `cursor` given in its own coordinates.
    pub fn local(
        self,
        size: (f32, f32),
        trigger: Option<(f32, f32)>,
        cursor: Option<(f32, f32)>,
    ) -> (f32, f32) {
        let center = (size.0 / 2., size.1 / 2.);
        match self {
            Self::Trigger => trigger.unwrap_or(center),
            Self::Cursor => cursor.or(trigger).unwrap_or(center),
            Self::Point(index) => {
                let index = index.min(8);
                (
                    size.0 * f32::from(index % 3) / 2.,
                    size.1 * f32::from(index / 3) / 2.,
                )
            }
        }
    }
}

/// The whole motion of a popup: where it starts from, its entrance and its exit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Score {
    pub origin: Origin,
    pub enter_ms: f32,
    pub exit_ms: f32,
    pub enter: Act,
    /// The exit's own components; `None` plays the entrance backwards.
    pub exit: Option<Act>,
}

impl Score {
    pub const MAX_DURATION_MS: f32 = 1_200.;

    /// The defaults of the Effect, its manifest's: a zoom in from the center while fading, played
    /// backwards to leave.
    pub const DEFAULT: Self = Self {
        origin: Origin::CENTER,
        enter_ms: 180.,
        exit_ms: 140.,
        enter: Act::DEFAULT,
        exit: None,
    };

    /// No motion: a popup appears and disappears at once. What an inactive Effect, or one that does
    /// not apply to a surface, gives it.
    pub const STILL: Self = Self {
        enter_ms: 0.,
        exit_ms: 0.,
        enter: Act::STILL,
        exit: Some(Act::STILL),
        ..Self::DEFAULT
    };

    /// The Effect's score for `kind` in `style`, or `None` while the Effect is inactive (its tokens
    /// are absent) or does not apply to that surface. A value out of its bounds is brought back into
    /// them; one missing is the manifest's default. Percents of the manifest (the funnel's neck and
    /// travel) become shares, lengths are in px.
    pub fn from_style(style: &Style, kind: PresentationKind) -> Option<Self> {
        let ids = popup::motion();
        let read = Reader(style);
        if read.number(ids.applies[kind.index()])? < 0.5 {
            return None;
        }
        let d = Self::DEFAULT;
        let origin = match style.get(ids.origin.id) {
            Some(Value::PopupOrigin(origin)) => Origin::from(origin),
            _ => d.origin,
        };
        let duration =
            |token: Token, fallback: f32| read.amount(token, fallback, 0., Self::MAX_DURATION_MS);
        let mirror = read.switch(ids.exit_mirror, true);
        Some(Self {
            origin,
            enter_ms: duration(ids.enter_duration, d.enter_ms),
            exit_ms: duration(ids.exit_duration, d.exit_ms),
            enter: read.act(&ids.enter),
            exit: (!mirror).then(|| read.act(&ids.exit)),
        })
    }

    /// How long the entrance takes: nothing when it moves nothing.
    pub fn enter_duration_ms(&self) -> f32 {
        if self.enters() {
            self.enter_ms.clamp(0., Self::MAX_DURATION_MS)
        } else {
            0.
        }
    }

    /// How long the exit keeps the window up: nothing when it moves nothing.
    pub fn exit_duration_ms(&self) -> f32 {
        if self.exits() {
            self.exit_ms.clamp(0., Self::MAX_DURATION_MS)
        } else {
            0.
        }
    }

    /// The tempo of the entrance and of the exit, for what moves along with the popup.
    pub fn enter_curve(&self) -> CubicBezier {
        self.enter.tempo()
    }

    pub fn exit_curve(&self) -> CubicBezier {
        self.exit_act().tempo()
    }

    /// Does the entrance or the exit play a component of the warp?
    pub fn warps(&self) -> bool {
        (self.enters() && self.enter.warps()) || (self.exits() && self.exit_act().warps())
    }

    /// What a pose alone can play of this score ([`Act::posed`]).
    pub fn posed(self) -> Self {
        Self {
            enter: self.enter.posed(),
            exit: self.exit.map(Act::posed),
            ..self
        }
    }

    /// The exit as it is played, in its own time.
    pub fn exit_act(&self) -> Act {
        self.exit.unwrap_or_else(|| self.enter.mirrored())
    }

    pub fn enters(&self) -> bool {
        self.enter_ms > 0. && self.enter.moves()
    }

    pub fn exits(&self) -> bool {
        self.exit_ms > 0. && self.exit_act().moves()
    }

    /// The frame `progress` into the entrance, at rest once done or when nothing enters.
    pub fn enter_frame(&self, progress: f32, shift: (f32, f32)) -> Frame {
        if !self.enters() || progress >= 1. {
            return Frame::REST;
        }
        self.enter.entering(progress.max(0.), shift)
    }

    /// The frame `progress` into the exit.
    pub fn exit_frame(&self, progress: f32, shift: (f32, f32)) -> Frame {
        if !self.exits() {
            return Frame::REST;
        }
        self.exit_act().leaving(progress.clamp(0., 1.), shift)
    }
}

impl From<PopupOrigin> for Origin {
    /// The origin of the style's value: the two of version 2 that version 3 no longer has are the
    /// trigger.
    fn from(origin: PopupOrigin) -> Self {
        match origin {
            PopupOrigin::Auto | PopupOrigin::Trigger | PopupOrigin::NearestEdge => Self::Trigger,
            PopupOrigin::Cursor => Self::Cursor,
            point => Self::Point(point.point().unwrap_or(4)),
        }
    }
}

/// Reads the Effect's tokens from a style, each missing one falling back to its default.
struct Reader<'a>(&'a Style);

impl Reader<'_> {
    fn number(&self, token: Token) -> Option<f32> {
        match self.0.get(token.id)? {
            Value::Number(value) if value.is_finite() => Some(value),
            _ => None,
        }
    }

    fn amount(&self, token: Token, fallback: f32, min: f32, max: f32) -> f32 {
        self.number(token).unwrap_or(fallback).clamp(min, max)
    }

    fn switch(&self, token: Token, fallback: bool) -> bool {
        self.number(token).map_or(fallback, |value| value >= 0.5)
    }

    fn pixels(&self, token: Token, fallback: f32, min: f32, max: f32) -> f32 {
        match self.0.get(token.id) {
            Some(Value::Length(length)) if length.is_finite() => length,
            _ => fallback,
        }
        .clamp(min, max)
    }

    fn curve(&self, tokens: [Token; 4], fallback: [f32; 4], min_y: f32, max_y: f32) -> [f32; 4] {
        let [x1, y1, x2, y2] = tokens;
        [
            self.amount(x1, fallback[0], 0., 1.),
            self.amount(y1, fallback[1], min_y, max_y),
            self.amount(x2, fallback[2], 0., 1.),
            self.amount(y2, fallback[3], min_y, max_y),
        ]
    }

    fn span(&self, tokens: &SpanTokens, fallback: Span) -> Span {
        Span {
            on: self.switch(tokens.on, fallback.on),
            start: self.amount(tokens.start, fallback.start, 0., 1.),
            end: self.amount(tokens.end, fallback.end, 0., 1.),
            curve: tokens.curve.map_or(fallback.curve, |curve| {
                self.curve(curve, fallback.curve, MIN_CURVE_Y, MAX_CURVE_Y)
            }),
        }
    }

    /// An act, its defaults being the manifest's (the same for the entrance and the exit).
    fn act(&self, ids: &ActTokens) -> Act {
        let d = Act::DEFAULT;
        let w = d.deform;
        let deform = Deform {
            // Written in percent.
            neck: self.amount(ids.funnel_neck, w.neck * 100., 0., 100.) / 100.,
            travel: self.amount(ids.funnel_travel, w.travel * 100., 0., 100.) / 100.,
            curve: self.curve(ids.funnel_sides, w.curve, 0., 1.),
            bend_end: self.amount(ids.funnel_bend_end, w.bend_end, Deform::MIN_BEND_END, 1.),
            slide_start: self.amount(
                ids.funnel_slide_start,
                w.slide_start,
                0.,
                Deform::MAX_SLIDE_START,
            ),
            rotation: self.amount(
                ids.rotation_angle,
                w.rotation,
                -Deform::MAX_ROTATION,
                Deform::MAX_ROTATION,
            ),
            turns: self.amount(
                ids.rotation_turns,
                w.turns,
                -Deform::MAX_TURNS,
                Deform::MAX_TURNS,
            ),
            tilt_x: self.amount(ids.tilt_x, w.tilt_x, -Deform::MAX_TILT, Deform::MAX_TILT),
            tilt_y: self.amount(ids.tilt_y, w.tilt_y, -Deform::MAX_TILT, Deform::MAX_TILT),
            perspective: self.pixels(
                ids.tilt_perspective,
                w.perspective,
                Deform::MIN_PERSPECTIVE,
                Deform::MAX_PERSPECTIVE,
            ),
            wave_amplitude: self.pixels(
                ids.waves_amplitude,
                w.wave_amplitude,
                0.,
                Deform::MAX_WAVE_AMPLITUDE,
            ),
            wave_count: self.amount(ids.waves_count, w.wave_count, 0., Deform::MAX_WAVE_COUNT),
            wave_speed: self.amount(ids.waves_speed, w.wave_speed, 0., Deform::MAX_WAVE_SPEED),
            fold_count: self.amount(ids.folds_count, w.fold_count, 0., Deform::MAX_FOLDS),
            fold_depth: self.amount(ids.folds_depth, w.fold_depth, 0., 1.),
        };
        Act {
            zoom: self.span(&ids.zoom, d.zoom),
            zoom_from: self.amount(ids.zoom_from, d.zoom_from, 0., 1.),
            slide: self.span(&ids.slide, d.slide),
            slide_distance: self.pixels(ids.slide_distance, d.slide_distance, 0., MAX_SLIDE),
            fade: self.span(&ids.fade, d.fade),
            bounce: self.span(&ids.bounce, d.bounce),
            bounce_overshoot: self.amount(ids.bounce_overshoot, d.bounce_overshoot, 0., MAX_BOUNCE),
            funnel: self.span(&ids.funnel, d.funnel),
            rotation: self.span(&ids.rotation, d.rotation),
            tilt: self.span(&ids.tilt, d.tilt),
            waves: self.span(&ids.waves, d.waves),
            folds: self.span(&ids.folds, d.folds),
            deform,
        }
    }
}

/// The farthest a slide comes from, px.
const MAX_SLIDE: f32 = 240.;

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn a_component_plays_on_its_range_and_rests_when_off() {
        let span = Span::over(0.25, 0.75, Span::LINEAR);
        assert_eq!((span.along(0.), span.along(0.25)), (0., 0.));
        assert!(close(span.along(0.5), 0.5));
        assert_eq!((span.along(0.75), span.along(1.)), (1., 1.));
        // Off, it is done from the start: the component is at rest all along.
        assert_eq!(Span::OFF.along(0.), 1.);
        // A range is held inside the act, and never shorter than the least.
        let odd = Span::over(0.99, 0.2, Span::LINEAR);
        assert_eq!(odd.range(), (1. - Span::MIN_LENGTH, 1.));
    }

    #[test]
    fn a_mirrored_component_is_the_same_movement_backwards() {
        let span = Span::over(0.1, 0.6, [0.55, 0.06, 0.68, 0.19]);
        let back = span.mirrored();
        assert!(close(back.start, 0.4) && close(back.end, 0.9));
        for step in 0..=20 {
            let at = step as f32 / 20.;
            assert!(
                close(back.along(1. - at), 1. - span.along(at)),
                "at {at}: {} and {}",
                back.along(1. - at),
                span.along(at)
            );
        }
        for (twice, once) in back.mirrored().curve.iter().zip(span.curve) {
            assert!(close(*twice, once));
        }
    }

    #[test]
    fn an_entrance_starts_gone_and_ends_at_rest_each_component_in_its_time() {
        let act = Act {
            zoom: Span::over(0., 0.5, Span::LINEAR),
            zoom_from: 0.,
            fade: Span::over(0.5, 1., Span::LINEAR),
            rotation: Span::whole(Span::LINEAR),
            ..Act::STILL
        };
        let start = act.entering(0., (0., 0.));
        assert_eq!((start.pose.scale, start.pose.opacity), (0., 0.));
        assert_eq!(start.gone.rotation, 1.);
        // Half way: the zoom is done, the fade has not started, the rotation is half gone.
        let half = act.entering(0.5, (0., 0.));
        assert!(close(half.pose.scale, 1.) && close(half.pose.opacity, 0.));
        assert!(close(half.gone.rotation, 0.5));
        // What is off does not move.
        assert_eq!((half.gone.funnel, half.gone.tilt), (0., 0.));
        assert_eq!(act.entering(1., (0., 0.)), Frame::REST);
        // A slide comes from its shift.
        let slide = Act {
            slide: Span::whole(Span::LINEAR),
            ..Act::STILL
        };
        let quarter = slide.entering(0.25, (0., 40.));
        assert!(close(quarter.pose.offset.1, 30.));
    }

    #[test]
    fn a_bounce_overshoots_over_its_range_and_settles() {
        let act = Act {
            zoom: Span::over(0., 0.6, Span::EMPHASIZED),
            bounce: Span::over(0.6, 1., Span::LINEAR),
            bounce_overshoot: 4.,
            ..Act::STILL
        };
        let peak = (61..100)
            .map(|step| act.entering(step as f32 / 100., (0., 0.)).pose.scale)
            .fold(0., f32::max);
        assert!(close(peak, 1.04), "{peak}");
        assert_eq!(act.entering(1., (0., 0.)).pose.scale, 1.);
        assert!(act.entering(0.3, (0., 0.)).pose.scale < 1.);
    }

    #[test]
    fn an_exit_is_the_entrance_backwards_unless_it_has_its_own_components() {
        let enter = Act {
            zoom: Span::over(0., 0.4, [0.2, 0.8, 0.2, 1.]),
            zoom_from: 0.5,
            funnel: Span::over(0.2, 1., Span::LINEAR),
            ..Act::STILL
        };
        let mut score = Score {
            enter,
            exit: None,
            ..Score::DEFAULT
        };
        for step in 0..=10 {
            let at = step as f32 / 10.;
            let (out, back) = (
                score.exit_frame(at, (0., 0.)),
                enter.entering(1. - at, (0., 0.)),
            );
            assert!(close(out.pose.scale, back.pose.scale), "at {at}");
            assert!(close(out.gone.funnel, back.gone.funnel), "at {at}");
        }
        // Its own components: a fade alone, whatever the entrance does.
        score.exit = Some(Act {
            fade: Span::whole(Span::LINEAR),
            ..Act::STILL
        });
        let half = score.exit_frame(0.5, (0., 0.));
        assert!(close(half.pose.opacity, 0.5));
        assert_eq!((half.pose.scale, half.gone.funnel), (1., 0.));
        // Nothing on: no exit at all.
        score.exit = Some(Act::STILL);
        assert!(!score.exits());
    }

    #[test]
    fn a_component_that_is_off_keeps_its_values_and_plays_none_of_them() {
        let act = Act {
            rotation: Span::whole(Span::LINEAR),
            deform: Deform {
                turns: 1.,
                tilt_x: -60.,
                ..Deform::MAGIC_LAMP
            },
            ..Act::STILL
        };
        let played = act.played();
        assert_eq!(played.turns, 1.);
        assert_eq!((played.tilt_x, played.neck, played.travel), (0., 1., 0.));
        assert!(act.warps() && !Act::DEFAULT.warps());
        assert_eq!(act.deform.tilt_x, -60.);
    }

    #[test]
    fn an_origin_is_the_trigger_the_pointer_or_one_of_nine_points() {
        let size = (200., 100.);
        let (trigger, cursor) = (Some((50., 130.)), Some((10., 20.)));
        assert_eq!(Origin::Trigger.local(size, trigger, cursor), (50., 130.));
        assert_eq!(Origin::Trigger.local(size, None, cursor), (100., 50.));
        assert_eq!(Origin::Cursor.local(size, trigger, cursor), (10., 20.));
        assert_eq!(Origin::Cursor.local(size, trigger, None), (50., 130.));
        assert_eq!(Origin::Point(0).local(size, trigger, cursor), (0., 0.));
        assert_eq!(Origin::CENTER.local(size, trigger, cursor), (100., 50.));
        assert_eq!(Origin::Point(8).local(size, trigger, cursor), (200., 100.));
        for index in 0..9 {
            let origin = Origin::Point(index);
            assert_eq!(Origin::from_word(origin.word()), Some(origin));
        }
        // The two origins of before are the trigger.
        assert_eq!(Origin::from_word("auto"), Some(Origin::Trigger));
        assert_eq!(Origin::from_word("nearest-edge"), Some(Origin::Trigger));
        assert_eq!(Origin::from_word("somewhere"), None);
    }

    /// The style of the Effect alone, as the core writes it: every token at its registry default
    /// (the manifest's), the Flyout and the Panel applied, the Overlay not, `changes` written over
    /// them by their names without the prefix; `None` leaves a token out.
    fn effect_style(changes: &[(&str, Option<&str>)]) -> Style {
        use crate::resolve::{Declaration, Layer, Origin as LayerOrigin};
        let declarations = popup::motion_tokens()
            .iter()
            .filter_map(|token| {
                let name = token.id.strip_prefix("effects.surface-motion.")?;
                let default = match name {
                    "flyout" | "panel" => "1",
                    "overlay" => "0",
                    _ => loof_registry::Registry.param(token.id)?.default,
                };
                let raw = changes
                    .iter()
                    .find(|(changed, _)| *changed == name)
                    .map_or(Some(default), |(_, value)| *value)?;
                Some(Declaration {
                    name: token.name.to_owned(),
                    raw: raw.to_owned(),
                })
            })
            .collect();
        crate::resolve(
            popup::motion_tokens(),
            &[Layer {
                origin: LayerOrigin::Effect,
                declarations,
            }],
        )
    }

    #[test]
    fn the_style_at_the_manifest_defaults_is_the_default_score() {
        let style = effect_style(&[]);
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        for kind in [PresentationKind::Flyout, PresentationKind::Panel] {
            assert_eq!(Score::from_style(&style, kind), Some(Score::DEFAULT));
        }
        assert_eq!(Score::from_style(&style, PresentationKind::Overlay), None);
        // Inactive: nothing is declared.
        let inactive = crate::resolve(popup::motion_tokens(), &[]);
        for kind in PresentationKind::ALL {
            assert_eq!(Score::from_style(&inactive, kind), None);
        }
        // A token missing is its default.
        let sparse = effect_style(&[("zoom-from", None), ("exit-mirror", None), ("origin", None)]);
        assert_eq!(
            Score::from_style(&sparse, PresentationKind::Panel),
            Some(Score::DEFAULT)
        );
    }

    #[test]
    fn the_style_is_read_as_a_score_within_its_bounds() {
        let style = effect_style(&[
            ("origin", Some("bottom-right")),
            ("enter-duration", Some("5000")),
            ("exit-duration", Some("90")),
            ("exit-mirror", Some("0")),
            ("zoom", Some("0")),
            ("slide", Some("1")),
            ("slide-start", Some(".2")),
            ("slide-end", Some(".7")),
            ("slide-curve-x1", Some("-2")),
            ("slide-curve-y1", Some("-5")),
            ("slide-curve-x2", Some("3")),
            ("slide-curve-y2", Some("9")),
            ("slide-distance", Some("400px")),
            ("bounce", Some("1")),
            ("bounce-overshoot", Some("40")),
            ("funnel", Some("1")),
            ("funnel-neck", Some("20")),
            ("funnel-travel", Some("50")),
            ("tilt-perspective", Some("50px")),
            ("waves-amplitude", Some("20px")),
            ("exit-zoom", Some("0")),
            ("exit-fade-curve-x1", Some(".4")),
            ("exit-fade-curve-y1", Some("0")),
            ("exit-fade-curve-x2", Some("1")),
            ("exit-fade-curve-y2", Some("1")),
            ("exit-rotation", Some("1")),
            ("exit-rotation-turns", Some("1.5")),
        ]);
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        let score = Score::from_style(&style, PresentationKind::Flyout).unwrap();
        assert_eq!(score.origin, Origin::Point(8));
        assert_eq!((score.enter_ms, score.exit_ms), (1_200., 90.));
        let enter = score.enter;
        assert!(!enter.zoom.on && enter.fade.on);
        assert_eq!(enter.slide, Span::over(0.2, 0.7, [0., -1., 1., 2.]));
        assert_eq!(enter.slide_distance, 240.);
        assert!(enter.bounce.on);
        assert_eq!(enter.bounce_overshoot, MAX_BOUNCE);
        assert!(enter.funnel.on);
        assert!((enter.deform.neck - 0.2).abs() < 1e-6);
        assert!((enter.deform.travel - 0.5).abs() < 1e-6);
        assert_eq!(enter.deform.perspective, Deform::MIN_PERSPECTIVE);
        assert_eq!(enter.deform.wave_amplitude, 20.);
        let exit = score.exit.expect("an exit of its own");
        assert!(!exit.zoom.on && exit.fade.on && exit.rotation.on);
        assert_eq!(exit.fade.curve, [0.4, 0., 1., 1.]);
        assert_eq!(exit.deform.turns, 1.5);
        assert_eq!(
            exit.deform,
            Deform {
                turns: 1.5,
                ..Act::DEFORM
            }
        );
    }

    #[test]
    fn every_origin_of_the_manifest_is_read_and_the_old_ones_are_the_trigger() {
        for word in [
            "trigger",
            "cursor",
            "top-left",
            "top",
            "top-right",
            "left",
            "center",
            "right",
            "bottom-left",
            "bottom",
            "bottom-right",
        ] {
            let style = effect_style(&[("origin", Some(word))]);
            assert!(style.issues.is_empty(), "{word}: {:#?}", style.issues);
            let score = Score::from_style(&style, PresentationKind::Panel).unwrap();
            assert_eq!(score.origin.word(), word);
        }
        for old in ["auto", "nearest-edge"] {
            let style = effect_style(&[("origin", Some(old))]);
            assert!(style.issues.is_empty(), "{old}: {:#?}", style.issues);
            let score = Score::from_style(&style, PresentationKind::Panel).unwrap();
            assert_eq!(score.origin, Origin::Trigger, "{old}");
        }
    }

    #[test]
    fn a_still_score_neither_enters_nor_leaves() {
        assert!(!Score::STILL.enters() && !Score::STILL.exits());
        assert_eq!(
            (
                Score::STILL.enter_duration_ms(),
                Score::STILL.exit_duration_ms()
            ),
            (0., 0.)
        );
        assert_eq!(Score::DEFAULT.enter_duration_ms(), 180.);
        // The default exit is the entrance backwards.
        assert_eq!(Score::DEFAULT.exit_duration_ms(), 140.);
        assert_eq!(Score::DEFAULT.exit_act(), Act::DEFAULT.mirrored());
        assert_eq!(Score::DEFAULT.enter_curve(), CubicBezier(0.2, 0.8, 0.2, 1.));
    }

    #[test]
    fn a_pose_alone_plays_a_funnel_as_a_zoom_from_its_origin() {
        let act = Act {
            funnel: Span::over(0.1, 0.9, Span::LINEAR),
            tilt: Span::whole(Span::LINEAR),
            deform: Deform {
                travel: 0.5,
                ..Act::DEFORM
            },
            ..Act::STILL
        };
        let posed = act.posed();
        assert!(!posed.warps());
        assert_eq!(posed.zoom, act.funnel);
        assert_eq!(posed.zoom_from, 0.5);
        // With a zoom of its own, the zoom goes further.
        let zoomed = Act {
            zoom: Span::whole(Span::EMPHASIZED),
            zoom_from: 0.8,
            ..act
        }
        .posed();
        assert!((zoomed.zoom_from - 0.4).abs() < 1e-6);
        assert_eq!(zoomed.zoom, Span::whole(Span::EMPHASIZED));
        assert!(!Score::DEFAULT.warps());
    }
}
