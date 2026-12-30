//! Motion of the popup surfaces (Flyout, Panel, Overlay): how they enter and leave. It is the
//! Effect `gloof-surface-motion`'s, no longer the Theme's. This module holds what the
//! GPUI host and the Settings previews share, so that a preview draws exactly what the shell does:
//! the settings of the Effect's version 2 ([`Motion`]), the pure poses of an entrance and of an exit
//! ([`enter_pose`], [`exit_pose`]) and where an entrance starts from ([`entry_origin`],
//! [`entry_shift`]). The style is read as version 3's score ([`crate::popup_score::Score`]),
//! which plays its components through the [`Pose`], the bounce and the [`entry_shift`] of this module.
//!
//! The Effect Liquid (`gloof-liquid`) does not animate the popups: it makes their material
//! liquid, a body that the inertia of this motion sloshes ([`crate::popup_body`]).

use serde::{Deserialize, Serialize};

use crate::easing::CubicBezier;
use crate::popup_warp::Deform;
use crate::value::{PopupEasing, PopupMotion, PopupOrigin};

/// The three popup surfaces an Effect can apply to, by the name of the `presentations` scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresentationKind {
    Flyout,
    Panel,
    Overlay,
}

impl PresentationKind {
    /// In the order of the Effect's `applies` tokens ([`crate::popup::MotionTokens::applies`]).
    pub const ALL: [Self; 3] = [Self::Flyout, Self::Panel, Self::Overlay];

    /// The name of the scope: `flyout`, `panel` or `overlay`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Flyout => "flyout",
            Self::Panel => "panel",
            Self::Overlay => "overlay",
        }
    }

    /// Position in [`Self::ALL`].
    pub const fn index(self) -> usize {
        match self {
            Self::Flyout => 0,
            Self::Panel => 1,
            Self::Overlay => 2,
        }
    }
}

/// The settings of the Effect `gloof-surface-motion` for one popup surface: the entrance, then the
/// exit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// Where the zoom of an entrance starts from, a fraction of the final size: 1 is no zoom, 0 starts
    /// from a point.
    pub enter_scale: f32,
    /// How far the entrance slides in from, toward the popup's place, from the side of its
    /// [`Motion::origin`], in logical pixels; 0 is no slide.
    pub distance: f32,
    /// Is the opacity animated, from 0 to 1? Off, the popup is opaque from its first frame.
    pub enter_fade: bool,
    /// Overshoot at the end of the entrance, in percent of the final size (0 is none, 10 at most).
    pub enter_bounce: f32,
    /// What the zoom scales about, and the side the slide comes from.
    pub origin: PopupOrigin,
    pub enter_easing: PopupEasing,
    /// `x1, y1, x2, y2` of the curve when `enter_easing` is [`PopupEasing::Custom`].
    pub enter_custom: [f32; 4],
    pub enter_ms: f32,
    pub exit: PopupMotion,
    /// Does a `Zoom` or a `Reverse` exit fade too?
    pub exit_fade: bool,
    /// Where the zoom of an exit ends at.
    pub exit_scale: f32,
    pub exit_easing: PopupEasing,
    /// `x1, y1, x2, y2` of the curve when `exit_easing` is [`PopupEasing::Custom`].
    pub exit_custom: [f32; 4],
    pub exit_ms: f32,
    /// What a pose cannot draw: the funnel, the rotation, the tilt, the waves and the folds,
    /// a component each, off at [`Deform::NEUTRAL`]. They are played where the material of the
    /// popup can warp its content with it (Custom Glass); elsewhere the pose alone is.
    pub deform: Deform,
}

impl Motion {
    /// The defaults of the Effect: a zoom in from the center while fading, a fade out.
    pub const DEFAULT: Self = Self {
        enter_scale: 0.92,
        distance: 0.,
        enter_fade: true,
        enter_bounce: 0.,
        origin: PopupOrigin::Center,
        enter_easing: PopupEasing::Emphasized,
        enter_custom: [0.2, 0.8, 0.2, 1.],
        enter_ms: 180.,
        exit: PopupMotion::Fade,
        exit_fade: true,
        exit_scale: 0.96,
        exit_easing: PopupEasing::Accelerate,
        exit_custom: [0.4, 0., 1., 1.],
        exit_ms: 140.,
        deform: Deform::NEUTRAL,
    };

    /// No motion: a popup appears and disappears at once. What an inactive Effect, or one that does
    /// not apply to a surface, gives it.
    pub const STILL: Self = Self {
        enter_scale: 1.,
        enter_fade: false,
        enter_ms: 0.,
        exit: PopupMotion::None,
        exit_ms: 0.,
        ..Self::DEFAULT
    };

    /// The timing curve of the entrance.
    pub fn enter_curve(&self) -> CubicBezier {
        curve_of(self.enter_easing, self.enter_custom)
    }

    /// The timing curve of the exit.
    pub fn exit_curve(&self) -> CubicBezier {
        curve_of(self.exit_easing, self.exit_custom)
    }

    /// Whether the entrance moves anything: an entrance whose components change nothing (no zoom, no
    /// slide, no fade, no bounce), or of no duration, is no entrance, the popup appears at once.
    pub fn enters(&self) -> bool {
        self.enter_ms > 0.
            && (!self.deform.is_neutral()
                || self.enter_scale < 1.
                || self.distance > 0.
                || self.enter_fade
                || self.enter_bounce > 0.)
    }

    /// Whether the exit moves anything: a `Fade` always does, a `Zoom` if it shrinks or fades, a
    /// `Reverse` if the entrance has a zoom, a slide or a warp to play backwards, or if it fades.
    pub fn exits(&self) -> bool {
        match self.exit {
            PopupMotion::None => false,
            PopupMotion::Fade => true,
            PopupMotion::Zoom => self.exit_scale < 1. || self.exit_fade,
            PopupMotion::Reverse => {
                self.enter_scale < 1.
                    || self.distance > 0.
                    || self.exit_fade
                    || !self.deform.is_neutral()
            }
        }
    }

    /// How long the exit keeps the window up: nothing for a `none` exit, or one that moves nothing.
    pub fn exit_duration_ms(&self) -> f32 {
        if self.exits() {
            self.exit_ms.clamp(0., MAX_DURATION_MS)
        } else {
            0.
        }
    }
}

const MAX_DURATION_MS: f32 = 1_000.;
const MAX_DISTANCE: f32 = 240.;
/// The overshoot of an entrance, in percent.
pub const MAX_BOUNCE: f32 = 10.;
/// Bounds of the `y` of a custom curve (its `x` is held between 0 and 1).
pub const MIN_CURVE_Y: f32 = -1.;
pub const MAX_CURVE_Y: f32 = 2.;

/// The cubic Bézier of a named curve.
pub fn bezier(easing: PopupEasing) -> CubicBezier {
    let curve = easing.curve();
    CubicBezier(curve.0, curve.1, curve.2, curve.3)
}

/// The curve of `easing`, the four numbers `custom` being those of [`PopupEasing::Custom`]: `x`
/// held between 0 and 1, `y` between -1 and 2.
pub fn curve_of(easing: PopupEasing, custom: [f32; 4]) -> CubicBezier {
    if easing == PopupEasing::Custom {
        let [x1, y1, x2, y2] = custom;
        CubicBezier(
            x1.clamp(0., 1.),
            y1.clamp(MIN_CURVE_Y, MAX_CURVE_Y),
            x2.clamp(0., 1.),
            y2.clamp(MIN_CURVE_Y, MAX_CURVE_Y),
        )
    } else {
        bezier(easing)
    }
}

/// Progress after `elapsed_ms` of an animation of `duration_ms`, between 0 and 1.
pub fn entry_progress(elapsed_ms: f32, duration_ms: f32) -> f32 {
    if duration_ms <= 0. {
        1.
    } else {
        (elapsed_ms / duration_ms).clamp(0., 1.)
    }
}

/// Pose of a popup during its entry or exit: opacity, zoom and logical offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub opacity: f32,
    pub scale: f32,
    pub offset: (f32, f32),
}

impl Pose {
    pub const REST: Self = Self {
        opacity: 1.,
        scale: 1.,
        offset: (0., 0.),
    };
}

/// An entrance with a bounce spends [`BOUNCE_MAIN`] of its duration on the main motion, which
/// reaches 1 on the chosen curve; the rest is the tail, which overshoots to `1 + bounce / 100`
/// ([`BOUNCE_PEAK_AT`] of the way along it), undershoots to `1 - bounce / 100 * BOUNCE_DIP`
/// ([`BOUNCE_DIP_AT`]) and settles at 1, each leg eased out, whatever the curve chosen.
const BOUNCE_MAIN: f32 = 0.6;
const BOUNCE_PEAK_AT: f32 = 0.35;
const BOUNCE_DIP_AT: f32 = 0.65;
/// The undershoot, as a share of the overshoot: the old spring's 0.992 below its 1.035.
const BOUNCE_DIP: f32 = 8. / 35.;
const EASE_OUT: CubicBezier = CubicBezier(0., 0., 0.58, 1.);

/// Value of `frames` (instant, value) at `progress`, each segment following `easing`, like the
/// Windows Composition keyframes.
fn keyframes(frames: &[(f32, f32)], progress: f32, easing: CubicBezier) -> f32 {
    for pair in frames.windows(2) {
        let [(t0, v0), (t1, v1)] = [pair[0], pair[1]];
        if progress <= t1 {
            let local = ((progress - t0) / (t1 - t0)).clamp(0., 1.);
            return v0 + (v1 - v0) * easing.ease(local);
        }
    }
    frames.last().map_or(1., |frame| frame.1)
}

/// The share of an entrance's duration its main motion takes: all of it, unless it bounces.
pub fn main_share(bounce: f32) -> f32 {
    if bounce > 0. { BOUNCE_MAIN } else { 1. }
}

/// How far the tail of a bounce is from 1 (above, then below, then 0) at `tail`, its own progress.
pub(crate) fn bounce_tail(tail: f32, bounce: f32) -> f32 {
    let peak = bounce.clamp(0., MAX_BOUNCE) / 100.;
    keyframes(
        &[
            (0., 0.),
            (BOUNCE_PEAK_AT, peak),
            (BOUNCE_DIP_AT, -peak * BOUNCE_DIP),
            (1., 0.),
        ],
        tail,
        EASE_OUT,
    )
}

/// Entry pose at `progress`, like the PopupHost's `start_entry`. The main motion (a zoom from
/// `enter_scale`, a slide from `shift`, a fade if `enter_fade`) follows the entrance's curve and
/// reaches 1; a bounce is a tail after it that does not depend on the curve. An entrance that moves
/// nothing is at rest from the first frame.
pub fn enter_pose(motion: &Motion, progress: f32, shift: (f32, f32)) -> Pose {
    if !motion.enters() || progress >= 1. {
        return Pose::REST;
    }
    let progress = progress.max(0.);
    let main = main_share(motion.enter_bounce);
    let eased = motion.enter_curve().ease((progress / main).min(1.));
    let initial = motion.enter_scale.clamp(0., 1.);
    let scale = if progress > main {
        1. + bounce_tail((progress - main) / (1. - main), motion.enter_bounce)
    } else {
        initial + (1. - initial) * eased
    };
    Pose {
        opacity: if motion.enter_fade {
            eased.clamp(0., 1.)
        } else {
            1.
        },
        scale: scale.max(0.),
        offset: (shift.0 * (1. - eased), shift.1 * (1. - eased)),
    }
}

/// Exit pose at `progress`, like `start_exit`. `Fade` is a fade alone; `Zoom` shrinks toward
/// `exit_scale` and fades if `exit_fade`; `Reverse` plays the entrance backwards, to the entrance's
/// own start scale and `shift` (no bounce), and fades if `exit_fade`; all on the exit's own curve.
pub fn exit_pose(motion: &Motion, progress: f32, shift: (f32, f32)) -> Pose {
    let eased = motion.exit_curve().ease(progress.clamp(0., 1.));
    let fade = |on: bool| if on { (1. - eased).clamp(0., 1.) } else { 1. };
    match motion.exit {
        PopupMotion::None => Pose::REST,
        PopupMotion::Fade => Pose {
            opacity: fade(true),
            ..Pose::REST
        },
        PopupMotion::Zoom => Pose {
            opacity: fade(motion.exit_fade),
            scale: toward(motion.exit_scale, eased),
            offset: (0., 0.),
        },
        PopupMotion::Reverse => Pose {
            opacity: fade(motion.exit_fade),
            scale: toward(motion.enter_scale, eased),
            offset: (shift.0 * eased, shift.1 * eased),
        },
    }
}

/// A scale that goes from 1 to `end` as `eased` goes from 0 to 1 (exactly `end` at 1).
fn toward(end: f32, eased: f32) -> f32 {
    let end = end.clamp(0., 1.);
    (end + (1. - end) * (1. - eased)).max(0.)
}

/// What the exit scales about, as the same kind of value as the entry's origin (a fraction of the
/// bounds): the center, except for a `Reverse`, which leaves toward where the entrance started
/// (`entry`).
pub fn exit_origin(motion: &Motion, entry: (f32, f32)) -> (f32, f32) {
    if motion.exit == PopupMotion::Reverse {
        entry
    } else {
        (0.5, 0.5)
    }
}

/// Local origin of the entry (the `origin` setting), like `popup.html`: `auto` starts from the
/// trigger, or from the center for an Overlay.
pub fn entry_origin(
    origin: PopupOrigin,
    overlay: bool,
    size: (f32, f32),
    trigger: Option<(f32, f32)>,
    cursor: Option<(f32, f32)>,
) -> (f32, f32) {
    let center = (size.0 / 2., size.1 / 2.);
    match origin {
        PopupOrigin::Auto if overlay => center,
        PopupOrigin::Auto | PopupOrigin::Trigger => trigger.unwrap_or(center),
        PopupOrigin::Cursor => cursor.or(trigger).unwrap_or(center),
        PopupOrigin::NearestEdge => {
            let source = trigger.or(cursor).unwrap_or(center);
            let (x, y) = (source.0.clamp(0., size.0), source.1.clamp(0., size.1));
            let distances = [x, size.0 - x, y, size.1 - y];
            let edge = (0..4)
                .min_by(|a, b| distances[*a].total_cmp(&distances[*b]))
                .unwrap_or(0);
            match edge {
                0 => (0., y),
                1 => (size.0, y),
                2 => (x, 0.),
                _ => (x, size.1),
            }
        }
        point => {
            crate::popup_score::Origin::Point(point.point().unwrap_or(4)).local(size, None, None)
        }
    }
}

/// Initial offset of the slide: `distance` (240 at most) from the center toward the origin.
pub fn entry_shift(origin: (f32, f32), size: (f32, f32), distance: f32) -> (f32, f32) {
    let (dx, dy) = (origin.0 - size.0 / 2., origin.1 - size.1 / 2.);
    let length = dx.hypot(dy);
    let distance = distance.clamp(0., MAX_DISTANCE);
    if length > 0.01 {
        (dx / length * distance, dy / length * distance)
    } else {
        (0., 0.)
    }
}

/// How many keyframes the native decoration plays: [`bake`] samples a pose that many times, so
/// that a curve of any shape, and a bounce, play as the GPUI content does with one linear easing.
pub const NATIVE_STEPS: usize = 32;

/// `pose` sampled at [`NATIVE_STEPS`] + 1 evenly spaced instants of `0..=1`: the keyframes
/// (instant, pose) the native decoration plays, linear between them. The first is the pose at 0, the
/// last the pose at 1.
pub fn bake(pose: impl Fn(f32) -> Pose) -> Vec<(f32, Pose)> {
    (0..=NATIVE_STEPS)
        .map(|step| {
            let at = step as f32 / NATIVE_STEPS as f32;
            (at, pose(at))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINEAR: CubicBezier = CubicBezier(0., 0., 1., 1.);

    /// A linear entrance and exit around `Motion::DEFAULT`, so that a pose is the plain interpolation.
    fn linear() -> Motion {
        Motion {
            enter_easing: PopupEasing::Linear,
            exit_easing: PopupEasing::Linear,
            ..Motion::DEFAULT
        }
    }

    /// The genie: a zoom from nothing at the cursor, on a late surge, with no fade.
    fn genie() -> Motion {
        Motion {
            enter_scale: 0.,
            enter_fade: false,
            origin: PopupOrigin::Cursor,
            enter_easing: PopupEasing::LateSurge,
            enter_ms: 320.,
            exit: PopupMotion::Reverse,
            exit_fade: false,
            exit_ms: 220.,
            ..Motion::DEFAULT
        }
    }

    #[test]
    fn the_components_of_an_entrance_combine() {
        let shift = (0., 32.);
        let motion = Motion {
            distance: 32.,
            ..linear()
        };
        let start = enter_pose(&motion, 0., shift);
        assert_eq!(
            (start.opacity, start.scale, start.offset),
            (0., 0.92, (0., 32.))
        );
        let half = enter_pose(&motion, 0.5, shift);
        assert_eq!(half.opacity, 0.5);
        assert!((half.scale - 0.96).abs() < 1e-6);
        assert_eq!(half.offset, (0., 16.));
        // No distance, no slide; no zoom, no scale.
        let zoom = enter_pose(&linear(), 0.5, shift);
        assert_eq!(
            zoom.offset,
            (0.5 * 0., 0.5 * 32.),
            "the shift is the host's to give"
        );
        let flat = Motion {
            enter_scale: 1.,
            ..linear()
        };
        assert_eq!(enter_pose(&flat, 0.5, (0., 0.)).scale, 1.);
        assert_eq!(enter_pose(&motion, 1., shift), Pose::REST);
    }

    #[test]
    fn a_fade_that_is_off_keeps_the_popup_opaque_throughout() {
        let motion = Motion {
            enter_fade: false,
            exit: PopupMotion::Zoom,
            exit_fade: false,
            ..linear()
        };
        for step in 0..=20 {
            let progress = step as f32 / 20.;
            assert_eq!(
                enter_pose(&motion, progress, (0., 0.)).opacity,
                1.,
                "{progress}"
            );
            assert_eq!(
                exit_pose(&motion, progress, (0., 0.)).opacity,
                1.,
                "{progress}"
            );
        }
        // On, it runs from 0 to 1 and from 1 to 0.
        let fading = linear();
        assert_eq!(enter_pose(&fading, 0., (0., 0.)).opacity, 0.);
        assert_eq!(exit_pose(&fading, 1., (0., 0.)).opacity, 0.);
    }

    #[test]
    fn a_scale_of_zero_starts_from_nothing_and_never_goes_below() {
        let motion = Motion {
            enter_scale: 0.,
            ..linear()
        };
        assert_eq!(enter_pose(&motion, 0., (0., 0.)).scale, 0.);
        assert!((enter_pose(&motion, 0.25, (0., 0.)).scale - 0.25).abs() < 1e-6);
        // A custom curve that dips below 0 does not flip the popup.
        let dipping = Motion {
            enter_easing: PopupEasing::Custom,
            enter_custom: [0.3, -1., 0.7, 1.],
            ..motion
        };
        for step in 0..=40 {
            let scale = enter_pose(&dipping, step as f32 / 40., (0., 0.)).scale;
            assert!(scale >= 0., "{step}: {scale}");
        }
        // The exit can end at nothing too.
        let out = Motion {
            exit: PopupMotion::Zoom,
            exit_scale: 0.,
            ..linear()
        };
        assert_eq!(exit_pose(&out, 1., (0., 0.)).scale, 0.);
    }

    #[test]
    fn a_bounce_overshoots_then_undershoots_and_settles_at_exactly_one() {
        let motion = Motion {
            enter_bounce: 3.5,
            ..linear()
        };
        let main = main_share(3.5);
        // The main motion reaches 1 on the curve, at the end of its share.
        assert!((enter_pose(&motion, main, (0., 0.)).scale - 1.).abs() < 1e-6);
        let scales: Vec<f32> = (0..=200)
            .map(|step| enter_pose(&motion, step as f32 / 200., (0., 0.)).scale)
            .collect();
        let peak = scales.iter().copied().fold(f32::MIN, f32::max);
        assert!((peak - 1.035).abs() < 1e-3, "{peak}");
        let at_peak = scales.iter().position(|scale| *scale == peak).unwrap();
        let after = &scales[at_peak..];
        let dip = after.iter().copied().fold(f32::MAX, f32::min);
        assert!((dip - 0.992).abs() < 1e-3, "{dip}");
        // Before the tail the popup is below 1; it is never above 1.035.
        assert!(scales[..at_peak - 1].iter().all(|scale| *scale <= 1.035));
        assert!(scales.iter().all(|scale| *scale <= 1.0351));
        // It ends on exactly 1, and is already there within a hair just before.
        assert_eq!(*scales.last().unwrap(), 1.);
        assert_eq!(enter_pose(&motion, 1., (0., 0.)), Pose::REST);
        assert!((enter_pose(&motion, 0.999, (0., 0.)).scale - 1.).abs() < 1e-3);
        // The slide and the fade are over when the main motion is.
        let late = enter_pose(
            &Motion {
                distance: 32.,
                ..motion
            },
            0.8,
            (0., 32.),
        );
        assert_eq!((late.opacity, late.offset), (1., (0., 0.)));
        // No bounce, no tail: the entrance is its main motion.
        assert_eq!(main_share(0.), 1.);
    }

    #[test]
    fn the_tail_of_a_bounce_does_not_depend_on_the_curve() {
        let tail = |easing| {
            let motion = Motion {
                enter_bounce: 6.,
                enter_easing: easing,
                ..Motion::DEFAULT
            };
            (0..=20)
                .map(|step| {
                    let progress = main_share(6.) + (1. - main_share(6.)) * step as f32 / 20.;
                    enter_pose(&motion, progress.min(0.9999), (0., 0.)).scale
                })
                .collect::<Vec<_>>()
        };
        let a = tail(PopupEasing::Linear);
        let b = tail(PopupEasing::LateSurge);
        for (x, y) in a.iter().zip(&b) {
            assert!((x - y).abs() < 1e-5, "{x} {y}");
        }
        assert!(a.iter().any(|scale| *scale > 1.05));
    }

    #[test]
    fn a_reverse_exit_plays_the_entrance_backwards_toward_its_origin() {
        let shift = (10., -20.);
        let motion = Motion {
            enter_scale: 0.4,
            distance: 22.,
            enter_bounce: 5.,
            exit: PopupMotion::Reverse,
            ..linear()
        };
        // It leaves from rest, whatever the bounce the entrance had.
        assert_eq!(exit_pose(&motion, 0., shift).scale, 1.);
        assert_eq!(exit_pose(&motion, 0., shift).offset, (0., 0.));
        // Half way, on its linear curve, it is half way back to the entrance's start.
        let half = exit_pose(&motion, 0.5, shift);
        assert!((half.scale - 0.7).abs() < 1e-6);
        assert_eq!(half.offset, (5., -10.));
        assert_eq!(half.opacity, 0.5);
        // It ends where the entrance started: same scale, same slide, faded out.
        let end = exit_pose(&motion, 1., shift);
        let start = enter_pose(&motion, 0., shift);
        assert_eq!(
            (end.scale, end.offset, end.opacity),
            (start.scale, start.offset, start.opacity)
        );
        // Without the fade it stays opaque.
        let opaque = Motion {
            exit_fade: false,
            ..motion
        };
        assert_eq!(exit_pose(&opaque, 1., shift).opacity, 1.);
        // It runs on the exit's own curve, not the entrance's.
        let surge = Motion {
            exit_easing: PopupEasing::LateSurge,
            enter_easing: PopupEasing::Linear,
            exit_fade: false,
            ..motion
        };
        assert!(exit_pose(&surge, 0.5, shift).scale > 0.95);
        // And scales about the entrance's origin; the other exits, about the center.
        assert_eq!(exit_origin(&motion, (0.2, 1.4)), (0.2, 1.4));
        assert_eq!(exit_origin(&Motion::DEFAULT, (0.2, 1.4)), (0.5, 0.5),);
    }

    #[test]
    fn the_other_exits_fade_and_zoom_toward_their_scale() {
        let fade = exit_pose(
            &Motion {
                exit: PopupMotion::Fade,
                ..linear()
            },
            0.5,
            (0., 0.),
        );
        assert_eq!((fade.opacity, fade.scale), (0.5, 1.));
        let zoom = exit_pose(
            &Motion {
                exit: PopupMotion::Zoom,
                ..linear()
            },
            1.,
            (0., 0.),
        );
        assert_eq!((zoom.opacity, zoom.scale), (0., 0.96));
        // The zoom's fade is a switch; the fade exit is a fade alone.
        let zoom_only = exit_pose(
            &Motion {
                exit: PopupMotion::Zoom,
                exit_fade: false,
                ..linear()
            },
            1.,
            (0., 0.),
        );
        assert_eq!((zoom_only.opacity, zoom_only.scale), (1., 0.96));
        let fade_alone = exit_pose(
            &Motion {
                exit: PopupMotion::Fade,
                exit_fade: false,
                ..linear()
            },
            1.,
            (0., 0.),
        );
        assert_eq!(fade_alone.opacity, 0.);
    }

    #[test]
    fn an_entrance_that_moves_nothing_is_no_entrance() {
        let nothing = Motion {
            enter_scale: 1.,
            distance: 0.,
            enter_fade: false,
            enter_bounce: 0.,
            ..Motion::DEFAULT
        };
        assert!(!nothing.enters());
        assert_eq!(enter_pose(&nothing, 0.3, (0., 0.)), Pose::REST);
        // Any one component is an entrance.
        assert!(
            Motion {
                enter_scale: 0.9,
                ..nothing
            }
            .enters()
        );
        assert!(
            Motion {
                distance: 10.,
                ..nothing
            }
            .enters()
        );
        assert!(
            Motion {
                enter_fade: true,
                ..nothing
            }
            .enters()
        );
        assert!(
            Motion {
                enter_bounce: 2.,
                ..nothing
            }
            .enters()
        );
        // Of no duration, it is over at once.
        assert!(
            !Motion {
                enter_ms: 0.,
                ..Motion::DEFAULT
            }
            .enters()
        );
        // An exit that moves nothing does not keep the window up.
        let still_zoom = Motion {
            exit: PopupMotion::Zoom,
            exit_scale: 1.,
            exit_fade: false,
            ..Motion::DEFAULT
        };
        assert_eq!(still_zoom.exit_duration_ms(), 0.);
        let empty_reverse = Motion {
            exit: PopupMotion::Reverse,
            exit_fade: false,
            ..nothing
        };
        assert_eq!(empty_reverse.exit_duration_ms(), 0.);
        assert_eq!(
            Motion {
                exit_fade: true,
                ..empty_reverse
            }
            .exit_duration_ms(),
            140.
        );
        assert_eq!(genie().exit_duration_ms(), 220.);
    }

    #[test]
    fn a_custom_curve_reads_its_four_numbers_and_holds_them_in_bounds() {
        let motion = Motion {
            enter_easing: PopupEasing::Custom,
            enter_custom: [0.1, 0.2, 0.3, 0.4],
            exit_easing: PopupEasing::Custom,
            exit_custom: [-3., -9., 7., 9.],
            ..Motion::DEFAULT
        };
        assert_eq!(motion.enter_curve(), CubicBezier(0.1, 0.2, 0.3, 0.4));
        assert_eq!(motion.exit_curve(), CubicBezier(0., -1., 1., 2.));
        // The numbers are no business of a named curve.
        let named = Motion {
            enter_custom: [0.9, 0.9, 0.9, 0.9],
            ..Motion::DEFAULT
        };
        assert_eq!(named.enter_curve(), bezier(PopupEasing::Emphasized));
        // The pose follows it.
        let linear_custom = Motion {
            enter_easing: PopupEasing::Custom,
            enter_custom: [0., 0., 1., 1.],
            ..Motion::DEFAULT
        };
        assert!((enter_pose(&linear_custom, 0.5, (0., 0.)).opacity - 0.5).abs() < 1e-4);
    }

    #[test]
    fn the_new_named_curves_are_their_cubic_beziers() {
        assert_eq!(
            bezier(PopupEasing::LateSurge),
            CubicBezier(0.7, 0., 0.84, 0.)
        );
        assert_eq!(bezier(PopupEasing::Snap), CubicBezier(0.85, 0., 0.9, 0.4));
        // A late surge stays low, then surges.
        let surge = bezier(PopupEasing::LateSurge);
        assert!(surge.ease(0.5) < 0.15, "{}", surge.ease(0.5));
        assert!(surge.ease(0.95) > surge.ease(0.8));
        assert!((surge.ease(1.) - 1.).abs() < 1e-4);
    }

    #[test]
    fn the_genie_starts_from_a_point_at_the_cursor_and_ends_at_rest() {
        let motion = genie();
        let start = enter_pose(&motion, 0., (0., 0.));
        assert_eq!((start.scale, start.opacity), (0., 1.));
        let origin = entry_origin(
            motion.origin,
            false,
            (200., 100.),
            Some((50., 130.)),
            Some((10., 10.)),
        );
        assert_eq!(origin, (10., 10.));
        assert_eq!(enter_pose(&motion, 1., (0., 0.)), Pose::REST);
        // Low for most of it, then it surges.
        assert!(enter_pose(&motion, 0.5, (0., 0.)).scale < 0.15);
        // It leaves backwards, to the point it came from.
        assert_eq!(exit_pose(&motion, 1., (0., 0.)).scale, 0.);
    }

    #[test]
    fn the_native_keyframes_are_the_pose_sampled() {
        let motion = Motion {
            enter_bounce: 4.,
            ..genie()
        };
        let frames = bake(|at| enter_pose(&motion, at, (0., 20.)));
        assert_eq!(frames.len(), NATIVE_STEPS + 1);
        assert_eq!(frames.first().unwrap().0, 0.);
        assert_eq!(frames.last().unwrap().0, 1.);
        assert_eq!(
            frames.first().unwrap().1,
            enter_pose(&motion, 0., (0., 20.))
        );
        assert_eq!(frames.last().unwrap().1, Pose::REST);
        assert!(frames.windows(2).all(|pair| pair[0].0 < pair[1].0));
        // The overshoot of the tail is among the keyframes.
        assert!(frames.iter().any(|(_, pose)| pose.scale > 1.02));
    }

    #[test]
    fn entry_origins_resolve_like_the_popup_host() {
        let size = (200., 100.);
        let below = Some((50., 130.));
        assert_eq!(
            entry_origin(PopupOrigin::Auto, false, size, below, None),
            (50., 130.)
        );
        assert_eq!(
            entry_origin(PopupOrigin::Auto, true, size, below, None),
            (100., 50.)
        );
        assert_eq!(
            entry_origin(PopupOrigin::Center, false, size, below, None),
            (100., 50.)
        );
        assert_eq!(
            entry_origin(PopupOrigin::NearestEdge, false, size, below, None),
            (50., 100.)
        );
        assert_eq!(
            entry_origin(PopupOrigin::Cursor, false, size, below, Some((10., 10.))),
            (10., 10.)
        );
        assert_eq!(entry_shift((100., 100.), size, 32.), (0., 32.));
        assert_eq!(entry_shift((100., 50.), size, 32.), (0., 0.));
        assert_eq!(entry_shift((100., 100.), size, 999.), (0., 240.));
    }

    #[test]
    fn progress_is_clamped_and_a_zero_duration_is_over_at_once() {
        assert_eq!(entry_progress(90., 180.), 0.5);
        assert_eq!(entry_progress(500., 180.), 1.);
        assert_eq!(entry_progress(-5., 180.), 0.);
        assert_eq!(entry_progress(0., 0.), 1.);
    }

    /// A name is a curve, and the two defaults are the curves the Theme gave the surfaces.
    #[test]
    fn named_easings_are_their_cubic_beziers() {
        assert_eq!(
            bezier(PopupEasing::Emphasized),
            CubicBezier(0.2, 0.8, 0.2, 1.)
        );
        assert_eq!(
            bezier(PopupEasing::Accelerate),
            CubicBezier(0.4, 0., 1., 1.)
        );
        assert_eq!(bezier(PopupEasing::EaseOut), CubicBezier(0., 0., 0.58, 1.));
        assert_eq!(bezier(PopupEasing::EaseIn), CubicBezier(0.42, 0., 1., 1.));
        assert_eq!(bezier(PopupEasing::Ease), CubicBezier(0.25, 0.1, 0.25, 1.));
        assert_eq!(bezier(PopupEasing::Linear), LINEAR);
        // Every curve runs from 0 to 1.
        for easing in [
            PopupEasing::Emphasized,
            PopupEasing::EaseOut,
            PopupEasing::Ease,
            PopupEasing::Linear,
            PopupEasing::Accelerate,
            PopupEasing::EaseIn,
            PopupEasing::LateSurge,
            PopupEasing::Snap,
            PopupEasing::Custom,
        ] {
            let curve = bezier(easing);
            assert!(curve.ease(0.).abs() < 1e-4, "{easing:?}");
            assert!((curve.ease(1.) - 1.).abs() < 1e-4, "{easing:?}");
        }
    }

    #[test]
    fn the_words_of_the_manifest_name_their_settings() {
        for (word, motion) in [
            ("none", PopupMotion::None),
            ("fade", PopupMotion::Fade),
            ("zoom", PopupMotion::Zoom),
            ("reverse", PopupMotion::Reverse),
        ] {
            assert_eq!(PopupMotion::from_word(word), Some(motion), "{word}");
        }
        for old in ["grow", "spring", "slide", "zoom-center"] {
            assert_eq!(PopupMotion::from_word(old), None, "{old}");
        }
        for (word, easing) in [
            ("emphasized", PopupEasing::Emphasized),
            ("ease-out", PopupEasing::EaseOut),
            ("ease", PopupEasing::Ease),
            ("linear", PopupEasing::Linear),
            ("accelerate", PopupEasing::Accelerate),
            ("ease-in", PopupEasing::EaseIn),
            ("late-surge", PopupEasing::LateSurge),
            ("snap", PopupEasing::Snap),
            ("custom", PopupEasing::Custom),
        ] {
            assert_eq!(PopupEasing::from_word(word), Some(easing), "{word}");
        }
        assert_eq!(PopupEasing::from_word("bounce"), None);
        for (word, origin) in [
            ("auto", PopupOrigin::Auto),
            ("trigger", PopupOrigin::Trigger),
            ("center", PopupOrigin::Center),
            ("nearest-edge", PopupOrigin::NearestEdge),
            ("cursor", PopupOrigin::Cursor),
        ] {
            assert_eq!(PopupOrigin::from_word(word), Some(origin), "{word}");
        }
        assert_eq!(PopupOrigin::from_word("edge"), None);
    }

    #[test]
    fn a_still_popup_enters_and_leaves_at_once() {
        let still = Motion::STILL;
        assert!(!still.enters());
        assert!(!still.exits());
        assert_eq!(still.exit_duration_ms(), 0.);
        assert!(Motion::DEFAULT.enters());
        assert_eq!(Motion::DEFAULT.exit_duration_ms(), 140.);
        // A `none` exit never keeps the window up, whatever its duration.
        let none = Motion {
            exit: PopupMotion::None,
            exit_ms: 500.,
            ..Motion::DEFAULT
        };
        assert_eq!(none.exit_duration_ms(), 0.);
        assert_eq!(enter_pose(&still, 0., (0., 0.)), Pose::REST);
    }

    #[test]
    fn presentation_kinds_use_their_scope_names() {
        assert_eq!(
            serde_json::to_string(&PresentationKind::Flyout).unwrap(),
            "\"flyout\""
        );
        assert_eq!(
            serde_json::from_str::<PresentationKind>("\"overlay\"").unwrap(),
            PresentationKind::Overlay
        );
        for (position, kind) in PresentationKind::ALL.into_iter().enumerate() {
            assert_eq!(kind.index(), position);
        }
    }
}
