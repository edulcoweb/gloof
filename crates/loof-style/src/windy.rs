//! The Wind of the Effect Weather (once the Effect Windy) as the surfaces read it: its three
//! settings, present only where the Effect applies and its Wind is on ([`Windy::from_style`],
//! [`Windy::for_popup`]), and the wind that stirs a liquid body ([`Breath`], [`stir`]).
//!
//! The wind itself (when gusts come, how strong, from where) is [`crate::wind`]: this module
//! carries the settings and turns the wind over a body into the motion of its liquid, as the
//! pointer or a click does. Pure f32 maths, nothing allocated.

use crate::body::Body;
use crate::derive::token_by_id;
use crate::popup_motion::PresentationKind;
use crate::resolve::{Style, Token};
use crate::value::Value;

/// The settings of the Effect Windy, each `0..=1` (the registry gives them in percent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Windy {
    /// The power of every effect of the wind; 0: no wind.
    pub intensity: f32,
    /// How often gusts come.
    pub frequency: f32,
    /// Low: mostly a breeze; high: mostly gusts and gales.
    pub variability: f32,
}

/// The ids of the Wind a surface reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindyTokens {
    /// The switch of the Wind in the Effect Weather.
    pub on: Token,
    pub intensity: Token,
    pub frequency: Token,
    pub variability: Token,
    /// `[flyout, panel, overlay]`: `1` for a Presentation the Effect applies to, `0` for the others.
    pub applies: [Token; 3],
}

/// The Wind's tokens, see [`WindyTokens`].
pub fn ids() -> WindyTokens {
    let id = |suffix: &str| token_by_id(&format!("effects.weather.{suffix}"));
    WindyTokens {
        on: id("wind"),
        intensity: id("wind-intensity"),
        frequency: id("wind-frequency"),
        variability: id("wind-variability"),
        applies: [id("flyout"), id("panel"), id("overlay")],
    }
}

impl Windy {
    /// The registry's defaults, 50 % each.
    pub const DEFAULT: Self = Self {
        intensity: 0.5,
        frequency: 0.5,
        variability: 0.5,
    };

    /// The Wind's settings on a Bar or a Dock drawn with `style`, or `None` while the Effect does
    /// not apply there (its tokens are absent), its Wind is off or blows with no intensity.
    pub fn from_style(style: &Style) -> Option<Self> {
        let ids = ids();
        if !crate::weather::switched_on(style, ids.on) {
            return None;
        }
        let percent = |token: Token| match style.get(token.id)? {
            Value::Number(value) if value.is_finite() => Some((value / 100.).clamp(0., 1.)),
            _ => None,
        };
        let windy = Self {
            intensity: percent(ids.intensity)?,
            frequency: percent(ids.frequency).unwrap_or(Self::DEFAULT.frequency),
            variability: percent(ids.variability).unwrap_or(Self::DEFAULT.variability),
        };
        (windy.intensity > 0.).then_some(windy)
    }

    /// The Effect's settings on the popups of `kind`, or `None` where it does not apply.
    pub fn for_popup(style: &Style, kind: PresentationKind) -> Option<Self> {
        let applies = match style.get(ids().applies[kind.index()].id)? {
            Value::Number(value) => value >= 0.5,
            _ => false,
        };
        if !applies {
            return None;
        }
        Self::from_style(style)
    }
}

/// How many places along a body [`Breath`] gives the wind at.
pub const SAMPLES: usize = 8;

/// The wind over a liquid body for one frame: its strength (0..`MAX_DRIVE`, Intensity included) at
/// [`SAMPLES`] places evenly spread over the body's long side (its x for a Bar, a Dock or a wide
/// popup, its y for a tall popup), `length` px long, where the screen's one wind is sampled; where
/// it blows toward over the body, in the body's frame; and the time on the clock of the wind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Breath {
    pub strength: [f32; SAMPLES],
    pub length: f32,
    pub time: f32,
    pub along_x: bool,
    /// Where the wind blows toward, a unit vector in the frame of the body.
    pub toward: [f32; 2],
}

impl Breath {
    /// The breath of `strength(along)` (along in body px) at `time` over a body `length` px long,
    /// blowing toward `toward` (any length; a calm one blows to the right).
    pub fn sample(
        length: f32,
        time: f32,
        along_x: bool,
        toward: [f32; 2],
        strength: impl Fn(f32) -> f32,
    ) -> Self {
        let length = if length.is_finite() {
            length.max(1.)
        } else {
            1.
        };
        let norm = toward[0].hypot(toward[1]);
        let toward = if norm.is_finite() && norm > 1e-6 {
            [toward[0] / norm, toward[1] / norm]
        } else {
            [1., 0.]
        };
        Self {
            strength: std::array::from_fn(|at| {
                let along = length * at as f32 / (SAMPLES - 1) as f32;
                let value = strength(along);
                if value.is_finite() {
                    value.clamp(0., crate::wind::MAX_DRIVE)
                } else {
                    0.
                }
            }),
            length,
            time,
            along_x,
            toward,
        }
    }

    /// Does it move anything?
    pub fn blows(&self) -> bool {
        self.strength.iter().any(|value| *value > 1e-3)
    }

    /// The strength at `along` px, linear between the samples.
    pub fn at(&self, along: f32) -> f32 {
        let place = (along / self.length).clamp(0., 1.) * (SAMPLES - 1) as f32;
        let low = (place.floor() as usize).min(SAMPLES - 2);
        let t = place - low as f32;
        self.strength[low] * (1. - t) + self.strength[low + 1] * t
    }
}

/// How fast the pattern the wind presses into a liquid runs down the wind, px/s.
const STIR_TRAVEL: f32 = 90.;
/// What a gale at full Intensity does to a liquid body, px: what a steady push would hold it at
/// (`acceleration / omega^2`), before the liquid's own `amount`.
///
/// For scale: a pointer sweeping 15 px a frame along a Dock kicks the liquid with about 45 px/s a
/// frame over a stride; a gale kicks the side it meets with `omega^2 * WIND_PRESS * dt`, about
/// 33 px/s a frame for water, but all along that side and for as long as it blows, so its waves
/// are larger than a sweep's.
///
/// - `WIND_PRESS`: the side the wind meets is pressed in, and the side it leaves bulges a little,
///   with a beat of their own as the gust flutters.
/// - `WIND_RIM`: the flutter of the whole outline under the wandering pattern.
/// - `WIND_WAVES`: the waves the wandering pattern raises in the thickness.
/// - `WIND_PILE`: the liquid piled up downwind, thinner upwind.
pub const WIND_PRESS: f32 = 7.;
pub const WIND_RIM: f32 = 2.5;
pub const WIND_WAVES: f32 = 6.;
pub const WIND_PILE: f32 = 3.;
/// How much the side the wind leaves bulges, as a share of how far the side it meets is pressed.
const LEE: f32 = 0.4;

/// The pattern the wind presses into the liquid at (`along`, `across`) px and `time`, about -1..1:
/// a few waves whose phases are themselves bent by slower waves (a cheap domain warp), running
/// down the wind, so that the push wanders and never repeats as a band would.
pub fn pattern(along: f32, across: f32, time: f32) -> f32 {
    let u = along - STIR_TRAVEL * time;
    let warp = 1.3 * (across * 0.05 + time * 0.7).sin() + 0.8 * (u * 0.021 - time * 0.3).sin();
    0.55 * (u * 0.045 + warp).sin()
        + 0.30 * (u * 0.083 - time * 1.9 + 2.1 * (across * 0.031 - time * 0.4).sin()).sin()
        + 0.15 * (u * 0.17 + across * 0.06 + time * 3.1 + warp).sin()
}

/// Stirs `body` with `breath` for a frame of `dt` s, where it blows and as hard as it blows there:
/// the side of the outline the wind meets is pressed in and the side it leaves bulges, both with a
/// beat of their own; the wandering pattern runs down the wind through the outline and the
/// thickness; and the liquid piles up downwind. `omega` is the natural pulsation of the liquid
/// (rad/s) and `amount` how much of the motion of the liquid shows. True when it pushed anything.
pub fn stir(body: &mut Body, breath: &Breath, omega: f32, amount: f32, dt: f32) -> bool {
    if !breath.blows()
        || amount.is_nan()
        || amount <= 0.
        || dt.is_nan()
        || dt <= 0.
        || !omega.is_finite()
    {
        return false;
    }
    let push = omega * omega * amount * dt.min(0.05);
    let time = breath.time;
    let (along_x, b) = (breath.along_x, *breath);
    let [tx, ty] = breath.toward;
    // Down the wind and across it, from the middle of the body.
    let capsule = body.capsule();
    let (cx, cy) = (capsule.width * 0.5, capsule.height * 0.5);
    let reach = (tx.abs() * cx + ty.abs() * cy).max(1.);
    let down = move |x: f32, y: f32| ((x - cx) * tx + (y - cy) * ty, (y - cy) * tx - (x - cx) * ty);
    let strength_at = move |x: f32, y: f32| b.at(if along_x { x } else { y });
    body.kick_field(|x, y| {
        let strength = strength_at(x, y);
        if strength <= 1e-3 {
            return 0.;
        }
        let (along, across) = down(x, y);
        let pile = (along / reach).clamp(-1., 1.);
        push * strength * (WIND_WAVES * pattern(along, across, time) + WIND_PILE * pile)
    });
    body.kick_ring(|node| {
        let strength = strength_at(node.x, node.y);
        if strength <= 1e-3 {
            return 0.;
        }
        let (along, across) = down(node.x, node.y);
        // How squarely this side faces the wind: positive where it meets it.
        let facing = -(node.nx * tx + node.ny * ty);
        let beat = 0.7 + 0.3 * pattern(along + 91., across, time - 0.3);
        let press = if facing > 0. {
            -facing * beat
        } else {
            LEE * -facing * beat
        };
        // The rim flutters on its own beat, a little behind the liquid.
        push * strength
            * (WIND_PRESS * press + WIND_RIM * pattern(along + 37., across, time - 0.15))
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::Capsule;

    #[test]
    fn a_breath_reads_between_its_samples() {
        let breath = Breath::sample(700., 0., true, [1., 0.], |along| along / 700.);
        assert!(breath.blows());
        assert!((breath.at(350.) - 0.5).abs() < 1e-4);
        assert_eq!(breath.at(-10.), 0.);
        assert!((breath.at(9_000.) - 1.).abs() < 1e-6);
        let calm = Breath::sample(700., 0., true, [1., 0.], |_| 0.);
        assert!(!calm.blows());
        let wild = Breath::sample(f32::NAN, 0., true, [f32::NAN, 0.], |_| f32::NAN);
        assert!(!wild.blows());
    }

    #[test]
    fn the_pattern_wanders_within_bounds() {
        let mut seen = (f32::MAX, f32::MIN);
        for step in 0..2_000 {
            let value = pattern(step as f32 * 3.1, step as f32 * 0.7, step as f32 * 0.013);
            assert!(value.abs() <= 1.0001);
            seen = (seen.0.min(value), seen.1.max(value));
        }
        assert!(seen.0 < -0.5 && seen.1 > 0.5, "{seen:?}");
    }

    #[test]
    fn the_wind_stirs_a_liquid_only_where_it_blows() {
        let mut body = Body::new(Capsule::new(400., 48., 12.), 4., [8.; 4]);
        let calm = Breath::sample(400., 1., true, [1., 0.], |_| 0.);
        assert!(!stir(&mut body, &calm, 16., 1., 1. / 30.));
        assert_eq!(body.energy(), 0.);
        let gust = Breath::sample(400., 1., true, [1., 0.], |_| 1.);
        let mut moved = false;
        for step in 0..30 {
            let breath = Breath {
                time: 1. + step as f32 / 30.,
                ..gust
            };
            assert!(stir(&mut body, &breath, 16., 1., 1. / 30.));
            body.step(1. / 30., &crate::body::BodyParams::WATER);
            moved |= body.energy() > 0.;
        }
        assert!(moved, "a gust stirs the liquid");
        let mut still = Body::new(Capsule::new(400., 48., 12.), 4., [8.; 4]);
        assert!(!stir(&mut still, &gust, 16., 0., 1. / 30.), "no amount");
    }

    /// A gust from the left (blowing right) presses in the left end of a capsule, and the liquid it
    /// drives bulges the right end and piles up there: the push comes from the upwind side.
    #[test]
    fn the_wind_presses_the_side_it_meets() {
        let run = |toward: [f32; 2]| {
            let mut body = Body::new(Capsule::new(400., 60., 20.), 4., [16.; 4]);
            let gale = Breath::sample(400., 1., true, toward, |_| 1.);
            let mut sides = (0f32, 0f32);
            for step in 0..20 {
                let breath = Breath {
                    time: 1. + step as f32 / 60.,
                    ..gale
                };
                assert!(stir(&mut body, &breath, 16.7, 1., 1. / 60.));
                body.step(1. / 60., &crate::body::BodyParams::WATER);
            }
            for (i, node) in body.nodes().iter().enumerate() {
                if node.nx < -0.9 {
                    sides.0 += body.deviation(i);
                } else if node.nx > 0.9 {
                    sides.1 += body.deviation(i);
                }
            }
            (sides, body.thickness(60., 30.), body.thickness(340., 30.))
        };
        let ((left, right), thin, thick) = run([1., 0.]);
        assert!(left < 0. && right > 0., "{left} {right}");
        assert!(thin < thick, "{thin} !< {thick}");
        // From the other side, the other way round.
        let ((left, right), thin, thick) = run([-1., 0.]);
        assert!(right < 0. && left > 0., "{left} {right}");
        assert!(thin > thick);
    }

    #[test]
    fn the_effect_is_absent_without_its_tokens() {
        let style = crate::popup::defaults();
        assert_eq!(Windy::from_style(&style), None);
        assert_eq!(Windy::for_popup(&style, PresentationKind::Flyout), None);
    }
}
