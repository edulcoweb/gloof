//! Windy: one wind for the whole screen, which runs over the glass, frosts the blur, stirs
//! the liquid and leans the icons.
//!
//! A person sets three things: *Intensity* (how strong every effect of the wind is), *Frequency*
//! (how often gusts come) and *Variability* (low: mostly a breeze; high: mostly gusts and gales,
//! which also veer more). Everything else (directions, ripple length, speeds) is derived or fixed
//! here.
//!
//! # The field
//!
//! The wind is a field over the screen laid flat: no gravity, it may come from any side. At any
//! time `t` (seconds of [`now`], the wall clock, so that every process of the shell reads the same
//! wind) and any point of the virtual desktop (physical pixels), [`Wind::air`] gives its level
//! (0..1, Intensity left out) and the direction it blows toward. It is a pure function of the
//! settings, the seed, the time and the point: the Dock, the Bar, every popup, the glass pass and
//! Settings sample it where they stand, and a gust that hits the Bar from the right hits the popup
//! above it from the right at the same moment. Nothing is shared between them and nothing is
//! allocated.
//!
//! - A **breeze** blows all the time, at about [`BREEZE`] with a slow wander of its level, toward a
//!   direction that wanders round the whole circle over minutes.
//! - **Gusts** are drawn per cell of [`CELL`] seconds from a hash of the seed and the cell. Each one
//!   rises, holds and falls, with a peak that *Variability* skews toward gales. It starts toward a
//!   direction drawn from the whole circle, and veers as it lives by up to
//!   [`VEER_LEAST_DEG`]..[`VEER_MOST_DEG`] (more with Variability, and with Intensity), along a
//!   smooth curve of its own.
//! - A gust's **front travels** across the screen in its starting direction at [`TRAVEL`] px/s: it
//!   reaches [`CENTER`] at its start, a point upwind earlier and a point downwind later (at most
//!   [`SHIFT_MAX`] s either way). The level at a point is the breeze plus the strongest gust there,
//!   with a flutter that grows with the square of the level; the direction is the sum of the
//!   breeze's and the gusts' directions, each weighted by its level.
//!
//! # What Intensity does
//!
//! Every effect is driven by [`Wind::drive`], `(2 × intensity) ^ `[`DRIVE_EXPONENT`]: 25 % drives at
//! 0.40, 50 % at 1, 75 % at 1.71, 100 % at 2.5 (the owner's scale of 10 Dec: half the slider is
//! already a good wind, the top of it a storm). At drive 1 and a full gale: icons lean
//! [`MAX_TILT_DEG`] across the wind, the glass
//! moves what is behind by about 0.3 of a [`RIPPLE`], the frost covers most of a blur, and a liquid
//! is pressed in by `loof_style::windy::WIND_PRESS` px on the side the wind meets.

use std::f32::consts::{PI, TAU};

/// The seed of the wind of the shell: every surface reads the same gusts.
pub const SEED: u32 = 0x0703;

/// Length of a cell of the clock, seconds: at most one gust starts in each.
pub const CELL: f64 = 1.5;
/// Mean time between two gusts at Frequency 0 and at Frequency 1, seconds.
const RARE: f64 = 40.0;
const OFTEN: f64 = 3.0;
/// The breeze under the gusts, and how far its level wanders.
pub const BREEZE: f32 = 0.16;
const BREEZE_WANDER: f32 = 0.04;
/// How far the breeze's direction wanders each way, radians, and the pulsations (rad/s) of the two
/// slow waves it wanders along: a turn takes minutes.
const BREEZE_SWING: f64 = std::f64::consts::PI;
const BREEZE_TURNS: [f64; 2] = [0.019, 0.047];
/// Weakest peak of a gust, as a share of the range above the breeze.
const PEAK_FLOOR: f32 = 0.15;
/// The flutter at a full level (it grows with the square of the level).
const FLUTTER: f32 = 0.10;
/// The longest a gust lasts, rise, hold and fall together, seconds.
const LONGEST: f64 = 2.0 + 2.0 + 3.0;
/// How far a gust turns over its life at Variability 0 and at 1, degrees, at full Intensity (half
/// as far at none); each gust draws 55..100 % of it, to its left or to its right.
pub const VEER_LEAST_DEG: f32 = 30.0;
pub const VEER_MOST_DEG: f32 = 120.0;

/// A point of the virtual desktop, physical pixels.
pub type Point = [f32; 2];

/// Where the fronts are timed from: a gust reaches this point at its start.
pub const CENTER: Point = [1280.0, 720.0];
/// How fast a gust's front crosses the screen, physical pixels per second.
pub const TRAVEL: f32 = 1_000.0;
/// The most a front is early or late against [`CENTER`], seconds: beyond `SHIFT_MAX * TRAVEL` px,
/// a gust arrives with the farthest points it reaches in time.
pub const SHIFT_MAX: f64 = 4.0;

// Shared by the glass, the liquid and the icons.

/// Length of a ripple, physical pixels.
pub const RIPPLE: f32 = 28.0;
/// How fast the ripples and the frost run with the wind, physical pixels per second, in a calm;
/// a gale runs them [`FLOW_CALM`] + [`FLOW_GAIN`] times as fast.
pub const RIPPLE_SPEED: f32 = 40.0;
const FLOW_CALM: f32 = 0.35;
const FLOW_GAIN: f32 = 1.65;
/// The flow is two layers, each carried by the wind from its own birth, born every
/// `FLOW_PERIOD` seconds half a period apart and cross-faded (see [`Flow`]).
pub const FLOW_PERIOD: f64 = 8.0;
/// The step the carry of a layer is summed at, seconds.
const FLOW_STEP: f64 = 1.0 / 8.0;
/// The level from which a gust stirs a liquid, and the level at which it stirs it fully: the
/// breeze (at most about 0.2) never does.
const STIR_FROM: f32 = 0.22;
const STIR_FULL: f32 = 0.6;
/// The most an icon leans, degrees, at a full gale across it and full Intensity.
pub const MAX_TILT_DEG: f32 = 12.0;
/// Intensity drives every effect as `(2 × intensity) ^ DRIVE_EXPONENT` (see the module's notes).
pub const DRIVE_EXPONENT: f32 = 1.32;
/// The most Intensity drives an effect, at the top of the slider: `2 ^ DRIVE_EXPONENT`.
pub const MAX_DRIVE: f32 = 2.5;
/// The time a shader or a liquid pattern receives wraps after this many seconds, so that its
/// phases keep their precision in `f32`.
pub const SHADER_PERIOD: f64 = 3_600.0;

/// The three settings of the wind, each 0..1. Intensity 0: no wind at all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wind {
    /// The power of every effect of the wind: the motion of what is behind, the bend of the rim,
    /// the frost, the stir of a liquid and the lean of the icons. 0: off.
    pub intensity: f32,
    /// How often gusts come, with chance: 0 about every 40 s, 1 about every 3 s.
    pub frequency: f32,
    /// 0: mostly a breeze, the gusts stay weak and turn little; 1: mostly strong gusts and gales,
    /// which veer far.
    pub variability: f32,
}

/// One gust of the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gust {
    /// When it reaches [`CENTER`], seconds.
    pub start: f64,
    pub rise: f64,
    pub hold: f64,
    pub fall: f64,
    /// Its level at the top, above the breeze, at most 1.
    pub peak: f32,
    /// Where it blows toward as it starts, radians on the screen (0: to the right, PI/2: down).
    pub angle: f32,
    /// How far it has turned at its end, radians (positive: clockwise on the screen).
    pub veer: f32,
    /// The phase of the wobble of its turn.
    wobble: f32,
}

impl Gust {
    /// How long it lasts, seconds.
    pub fn life(&self) -> f64 {
        self.rise + self.hold + self.fall
    }

    /// Its level at `t` on its own clock (`t` minus [`Self::delay`] at a point): 0 outside it.
    pub fn level(&self, t: f64) -> f32 {
        let at = t - self.start;
        let envelope = if at <= 0.0 {
            0.0
        } else if at < self.rise {
            smooth(at / self.rise)
        } else if at < self.rise + self.hold {
            1.0
        } else if at < self.life() {
            1.0 - smooth((at - self.rise - self.hold) / self.fall)
        } else {
            0.0
        };
        self.peak * envelope as f32
    }

    /// Where it blows toward at `t` on its own clock, radians: its angle, turned along an eased
    /// curve by its veer, with a wobble of its own on the way.
    pub fn angle_at(&self, t: f64) -> f32 {
        let s = ((t - self.start) / self.life()).clamp(0.0, 1.0) as f32;
        let eased = s * s * (3.0 - 2.0 * s);
        self.angle + self.veer * (eased + 0.3 * (PI * s).sin() * (3.0 * PI * s + self.wobble).sin())
    }

    /// How much later than at [`CENTER`] its front reaches `at`, seconds (negative upwind).
    pub fn delay(&self, at: Point) -> f64 {
        let along = (at[0] - CENTER[0]) * self.angle.cos() + (at[1] - CENTER[1]) * self.angle.sin();
        if !along.is_finite() {
            return 0.0;
        }
        (f64::from(along) / f64::from(TRAVEL)).clamp(-SHIFT_MAX, SHIFT_MAX)
    }
}

/// The wind at one point and time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    /// The level, 0..1, Intensity left out.
    pub level: f32,
    /// Where it blows toward, a unit vector in screen axes (x right, y down).
    pub dir: [f32; 2],
}

impl Air {
    pub const CALM: Self = Self {
        level: 0.0,
        dir: [1.0, 0.0],
    };

    /// The share of the wind across an axis `across` (a unit vector): 1 straight along it, 0 along
    /// the other axis, negative the other way.
    pub fn across(&self, across: [f32; 2]) -> f32 {
        self.dir[0] * across[0] + self.dir[1] * across[1]
    }
}

/// How far the wind has carried the pattern of the glass and of the frost over a surface, pixels:
/// two layers, each carried from its own birth by the wind at that surface (so the pattern always
/// runs the way the wind blows there, however it turns), cross-faded with `weight` on the first,
/// so that each one is reborn unseen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flow {
    pub first: [f32; 2],
    pub second: [f32; 2],
    /// The share of the first layer, 0..1; the second has the rest.
    pub weight: f32,
}

impl Flow {
    pub const STILL: Self = Self {
        first: [0.0; 2],
        second: [0.0; 2],
        weight: 1.0,
    };
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A value in 0..1 that depends only on its inputs (SplitMix64).
fn hash(seed: u32, cell: i64, salt: u32) -> f64 {
    let mut z = ((u64::from(seed) << 32) ^ u64::from(salt))
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(cell as u64)
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

fn unit(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

impl Wind {
    pub const OFF: Self = Self {
        intensity: 0.0,
        frequency: 0.5,
        variability: 0.5,
    };

    /// Does the wind blow at all?
    pub fn is_on(&self) -> bool {
        unit(self.intensity) > 0.0
    }

    /// The wind `progress` of the way from this one to `to`.
    pub fn blended(self, to: Self, progress: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * progress;
        Self {
            intensity: mix(self.intensity, to.intensity),
            frequency: mix(self.frequency, to.frequency),
            variability: mix(self.variability, to.variability),
        }
    }

    /// How hard Intensity drives every effect, 0..2.5: `(2 × intensity) ^ DRIVE_EXPONENT`, 1 at
    /// half the slider, 0 when off.
    pub fn drive(&self) -> f32 {
        if !self.is_on() {
            return 0.0;
        }
        (2.0 * unit(self.intensity)).powf(DRIVE_EXPONENT)
    }

    /// Chance that a gust starts in a cell.
    fn chance(&self) -> f64 {
        let mean = RARE * (OFTEN / RARE).powf(f64::from(unit(self.frequency)));
        (CELL / mean).min(0.9)
    }

    /// How far a gust turns at most, radians.
    fn veer_span(&self) -> f32 {
        let degrees = VEER_LEAST_DEG + (VEER_MOST_DEG - VEER_LEAST_DEG) * unit(self.variability);
        degrees.to_radians() * (0.5 + 0.5 * unit(self.intensity))
    }

    /// The gust of cell `cell`, if one starts there.
    fn gust_of(&self, seed: u32, cell: i64) -> Option<Gust> {
        if hash(seed, cell, 1) >= self.chance() {
            return None;
        }
        // Variability skews the peaks: u^4 (mostly weak) at 0, u^0.5 (mostly strong) at 1.
        let skew = 2f32.powf(2.0 - 3.0 * unit(self.variability));
        let drawn = (hash(seed, cell, 2) as f32).powf(skew);
        let peak = PEAK_FLOOR + (1.0 - PEAK_FLOOR) * drawn;
        let strong = f64::from(peak);
        let turn = hash(seed, cell, 8) as f32;
        let side = if turn < 0.5 { -1.0 } else { 1.0 };
        Some(Gust {
            start: (cell as f64 + hash(seed, cell, 3)) * CELL,
            rise: 0.5 + 1.0 * strong + 0.5 * hash(seed, cell, 4),
            hold: 0.2 + 1.8 * strong * hash(seed, cell, 5),
            fall: 1.0 + 1.5 * strong + 0.5 * hash(seed, cell, 6),
            peak,
            angle: TAU * hash(seed, cell, 7) as f32,
            veer: side * self.veer_span() * (0.55 + 0.45 * (2.0 * turn).fract()),
            wobble: TAU * hash(seed, cell, 9) as f32,
        })
    }

    /// The gusts that reach [`CENTER`] in `from..to`, seconds.
    pub fn gusts(&self, seed: u32, from: f64, to: f64) -> impl Iterator<Item = Gust> + '_ {
        let first = (from / CELL).floor() as i64;
        let last = (to / CELL).ceil() as i64;
        (first..last)
            .filter_map(move |cell| self.gust_of(seed, cell))
            .filter(move |gust| gust.start >= from && gust.start < to)
    }

    /// The level of the breeze at `t` and where it blows toward, radians.
    fn breeze(seed: u32, t: f64) -> (f32, f32) {
        let phase = |salt: u32| hash(seed, -1, salt) * std::f64::consts::TAU;
        let wander = 0.6 * (t * 0.44 + phase(10)).sin() + 0.4 * (t * 1.19 + phase(11)).sin();
        let turn = 0.6 * (t * BREEZE_TURNS[0] + phase(21)).sin()
            + 0.4 * (t * BREEZE_TURNS[1] + phase(22)).sin();
        (
            BREEZE + BREEZE_WANDER * wander as f32,
            (phase(20) + BREEZE_SWING * turn).rem_euclid(std::f64::consts::TAU) as f32,
        )
    }

    /// The wind of the seed `seed` at `t` seconds and at the point `at` of the screen.
    pub fn air_seeded(&self, seed: u32, t: f64, at: Point) -> Air {
        if !t.is_finite() {
            return Air::CALM;
        }
        let (breeze, toward) = Self::breeze(seed, t);
        let mut push = [breeze * toward.cos(), breeze * toward.sin()];
        let mut strongest = 0.0f32;
        let first = ((t - SHIFT_MAX - LONGEST) / CELL).floor() as i64;
        let last = ((t + SHIFT_MAX) / CELL).floor() as i64;
        for cell in first..=last {
            let Some(gust) = self.gust_of(seed, cell) else {
                continue;
            };
            let local = t - gust.delay(at);
            let level = gust.level(local);
            if level > 0.0 {
                strongest = strongest.max(level);
                let angle = gust.angle_at(local);
                push[0] += level * angle.cos();
                push[1] += level * angle.sin();
            }
        }
        let level = breeze + (1.0 - breeze) * strongest;
        let phase = |salt: u32| hash(seed, -1, salt) * std::f64::consts::TAU;
        let flutter = 0.5 * (t * 6.9 + phase(12)).sin()
            + 0.3 * (t * 11.9 + phase(13)).sin()
            + 0.2 * (t * 19.5 + phase(14)).sin();
        let norm = push[0].hypot(push[1]);
        let dir = if norm > 1e-6 {
            [push[0] / norm, push[1] / norm]
        } else {
            [toward.cos(), toward.sin()]
        };
        Air {
            level: (level + FLUTTER * level * level * flutter as f32).clamp(0.0, 1.0),
            dir,
        }
    }

    /// The shell's wind at `t` seconds of [`now`] and the point `at` of the screen.
    pub fn air(&self, t: f64, at: Point) -> Air {
        self.air_seeded(SEED, t, at)
    }

    /// The level of the shell's wind at `t` seconds, at [`CENTER`].
    pub fn level(&self, t: f64) -> f32 {
        self.air(t, CENTER).level
    }

    /// How strongly the wind acts at `t` and `at`: its drive times the level; 0 when off.
    pub fn strength(&self, t: f64, at: Point) -> f32 {
        self.drive() * self.air(t, at).level
    }

    /// How hard the wind stirs a liquid at `at` and `t`, 0..2.5, Intensity included: only a gust
    /// does, the breeze leaves the liquid calm, so that it comes to rest (and asks for no frame)
    /// between gusts.
    pub fn stir_at(&self, t: f64, at: Point) -> f32 {
        if !self.is_on() {
            return 0.0;
        }
        let level = self.air(t, at).level;
        let x = ((level - STIR_FROM) / (STIR_FULL - STIR_FROM)).clamp(0.0, 1.0);
        self.drive() * x * x * (3.0 - 2.0 * x)
    }

    /// How far the wind at `at` and `t` asks an icon to lean, degrees: positive when it blows along
    /// `across` (a unit vector across the icon), negative when it blows the other way; the caller
    /// turns that into the sense of its edge. Only the wind across the icon leans it: a wind along
    /// its axis leaves it upright. 0 when off.
    pub fn asked_lean(&self, t: f64, at: Point, across: [f32; 2]) -> f32 {
        if !self.is_on() {
            return 0.0;
        }
        let air = self.air(t, at);
        MAX_TILT_DEG * self.drive() * air.level.powf(1.3) * air.across(across)
    }

    /// How far an icon at `at` leans at `t`, degrees, toward `across` (see [`Self::asked_lean`]);
    /// 0 when off.
    ///
    /// The icon is a damped spring the wind pushes: its lean is the response of that spring to the
    /// lean the wind asks for over the last [`SWAY_MEMORY`] seconds, so it lags a rising gust,
    /// swings a little past it, and sways back when it drops or turns, never following the level
    /// stroke for stroke. `sway` sets this icon apart: its own stiffness, how late the wind reaches
    /// it, and a small shiver of its own that grows with the gust. Nothing is kept between calls:
    /// the wind is a pure function of time and place, so the past is read again, and a Bar or a
    /// Dock leans its icons where they are painted without tracking them.
    pub fn lean_deg(&self, t: f64, at: Point, across: [f32; 2], sway: Sway) -> f32 {
        if !self.is_on() || !t.is_finite() {
            return 0.0;
        }
        let omega = sway.omega.clamp(2.0, 30.0);
        let zeta = SWAY_DAMPING;
        let damped = omega * (1.0 - zeta * zeta).sqrt();
        let start = t - f64::from(sway.delay.clamp(0.0, 1.0));
        let (mut sum, mut weight) = (0.0f32, 0.0f32);
        for step in 0..SWAY_SAMPLES {
            let tau = (step as f32 + 0.5) * SWAY_STEP;
            // The impulse response of the spring, `exp(-zeta w tau) sin(w_d tau)`: what a push
            // `tau` seconds ago still does to the icon now.
            let h = (-zeta * omega * tau).exp() * (damped * tau).sin();
            sum += h * self.asked_lean(start - f64::from(tau), at, across);
            weight += h;
        }
        let swayed = if weight > 1e-6 { sum / weight } else { 0.0 };
        // The icon's own shiver: nothing in a breeze, a little in a gale.
        let level = self.air(start, at).level;
        let shiver = SHIVER_DEG
            * self.drive()
            * level
            * level
            * ((t as f32 * sway.shiver_rate) + sway.shiver_phase).sin();
        (swayed + shiver).clamp(-MAX_TILT_DEG * 1.3, MAX_TILT_DEG * 1.3)
    }

    /// The speed the wind carries the pattern of the glass at `at` and `t`, px/s, as a vector.
    fn carry_speed(&self, t: f64, at: Point) -> [f32; 2] {
        let air = self.air(t, at);
        let speed = RIPPLE_SPEED * (FLOW_CALM + FLOW_GAIN * air.level);
        [air.dir[0] * speed, air.dir[1] * speed]
    }

    /// One layer of the [`Flow`] at `at`, born `shift` periods after the turn of the clock: how far
    /// the wind has carried it since its birth (from a starting place of its own) and its weight.
    fn layer(&self, t: f64, at: Point, shift: f64) -> ([f32; 2], f32) {
        let u = t / FLOW_PERIOD + shift;
        let born_at = u.floor();
        let born = (born_at - shift) * FLOW_PERIOD;
        let into = (u - born_at) as f32;
        // Summed over steps fixed on the clock from the birth, then the part of a step up to `t`:
        // from one frame to the next only that last part changes, so the pattern never jitters.
        let span = (t - born).max(0.0);
        let whole = (span / FLOW_STEP).floor() as usize;
        let mut carried = [0.0f32; 2];
        let mut before = self.carry_speed(born, at);
        let mut add = |from: [f32; 2], to: [f32; 2], h: f64| {
            for axis in 0..2 {
                carried[axis] += 0.5 * (from[axis] + to[axis]) * h as f32;
            }
        };
        for step in 1..=whole {
            let next = self.carry_speed(born + FLOW_STEP * step as f64, at);
            add(before, next, FLOW_STEP);
            before = next;
        }
        let rest = span - FLOW_STEP * whole as f64;
        if rest > 0.0 {
            add(before, self.carry_speed(t, at), rest);
        }
        let key = born_at as i64 * 2 + i64::from(shift > 0.0);
        let from = [
            (hash(SEED ^ 0xF10, key, 1) * 4_096.0) as f32,
            (hash(SEED ^ 0xF10, key, 2) * 4_096.0) as f32,
        ];
        (
            [from[0] + carried[0], from[1] + carried[1]],
            1.0 - (2.0 * into - 1.0).abs(),
        )
    }

    /// How far the wind at `at` has carried the pattern of the glass and of the frost at `t`.
    pub fn flow(&self, t: f64, at: Point) -> Flow {
        if !self.is_on() || !t.is_finite() {
            return Flow::STILL;
        }
        let (first, weight) = self.layer(t, at, 0.0);
        let (second, _) = self.layer(t, at, 0.5);
        Flow {
            first,
            second,
            weight,
        }
    }
}

/// The natural sway of an icon, Hz, before its own variation.
pub const SWAY_HZ: f32 = 1.35;
/// The damping ratio of the sway: below 1, an icon swings a little past the lean (about 20 %).
pub const SWAY_DAMPING: f32 = 0.45;
/// How far back the spring of an icon remembers the wind, seconds, and the step it reads it at.
pub const SWAY_MEMORY: f32 = 1.6;
pub const SWAY_STEP: f32 = 0.05;
const SWAY_SAMPLES: usize = (SWAY_MEMORY / SWAY_STEP) as usize;
/// The most an icon shivers on its own at a full gale, degrees.
const SHIVER_DEG: f32 = 1.2;

/// What sets one icon apart in the wind (see [`Wind::lean_deg`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sway {
    /// The pulsation of its spring, rad/s.
    pub omega: f32,
    /// How late the wind reaches it, seconds.
    pub delay: f32,
    /// The rate (rad/s) and the phase of its own shiver.
    pub shiver_rate: f32,
    pub shiver_phase: f32,
}

impl Sway {
    /// The sway of the icon `key` (any number that tells it apart and stays the same while it
    /// stays): a stiffness within 25 % of [`SWAY_HZ`], up to 0.15 s late, and a shiver of its own.
    pub fn of(key: u32) -> Self {
        let draw = |salt: u32| hash(SEED ^ 0x5A7E, i64::from(key), salt) as f32;
        Self {
            omega: std::f32::consts::TAU * SWAY_HZ * (0.75 + 0.5 * draw(1)),
            delay: 0.15 * draw(2),
            shiver_rate: 7.0 + 6.0 * draw(3),
            shiver_phase: std::f32::consts::TAU * draw(4),
        }
    }

    /// The sway of an icon that stands `along` logical pixels down a band: the place, to 8 px, is
    /// its key, so an icon keeps its own while it stays.
    pub fn at(along: f32) -> Self {
        let place = if along.is_finite() {
            (along / 8.0).round() as i64
        } else {
            0
        };
        Self::of(place as u32)
    }
}

/// Seconds on the wind's clock: the wall clock (seconds since the Unix epoch), so that the shell's
/// processes (the host, Settings, the core) and every surface read the same gust at the same
/// moment without sharing anything.
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEDS: std::ops::Range<u32> = 0..40;
    /// A time of the wall clock, as the shell reads it.
    const WALL: f64 = 1_795_000_000.0;

    fn wind(frequency: f32, variability: f32) -> Wind {
        Wind {
            intensity: 1.0,
            frequency,
            variability,
        }
    }

    fn angle_of(dir: [f32; 2]) -> f32 {
        dir[1].atan2(dir[0]).rem_euclid(TAU)
    }

    #[test]
    fn frequency_brings_more_gusts_in_a_minute() {
        let count =
            |wind: Wind| -> usize { SEEDS.map(|seed| wind.gusts(seed, 0.0, 60.0).count()).sum() };
        let (rare, mid, often) = (
            count(wind(0.1, 0.5)),
            count(wind(0.5, 0.5)),
            count(wind(0.9, 0.5)),
        );
        assert!(rare < mid && mid < often, "{rare} < {mid} < {often}");
        // About every 30 s at 0.1 and every 4 s at 0.9, over 40 minutes.
        assert!((40..=140).contains(&rare), "{rare}");
        assert!((450..=800).contains(&often), "{often}");
    }

    #[test]
    fn variability_raises_the_peaks() {
        let mean_peak = |wind: Wind| -> f32 {
            let peaks: Vec<f32> = SEEDS
                .flat_map(|seed| wind.gusts(seed, 0.0, 600.0).map(|gust| gust.peak))
                .collect();
            peaks.iter().sum::<f32>() / peaks.len() as f32
        };
        let (low, high) = (mean_peak(wind(0.5, 0.0)), mean_peak(wind(0.5, 1.0)));
        assert!(low < 0.45, "{low}");
        assert!(high > 0.65, "{high}");
        // And the mean level over time follows.
        let mean_level = |wind: Wind| -> f32 {
            (0..6_000)
                .map(|step| wind.level(step as f64 * 0.1))
                .sum::<f32>()
                / 6_000.0
        };
        assert!(mean_level(wind(0.5, 0.0)) < mean_level(wind(0.5, 1.0)));
    }

    #[test]
    fn no_intensity_no_wind() {
        let calm = Wind {
            intensity: 0.0,
            ..wind(1.0, 1.0)
        };
        assert!(!calm.is_on());
        assert!(!Wind::OFF.is_on());
        assert_eq!(calm.drive(), 0.0);
        for step in 0..2_000 {
            let t = WALL + step as f64 * 0.05;
            assert_eq!(calm.strength(t, CENTER), 0.0);
            assert_eq!(calm.asked_lean(t, CENTER, [1.0, 0.0]), 0.0);
            assert_eq!(calm.stir_at(t, CENTER), 0.0);
        }
        assert_eq!(calm.flow(WALL, CENTER), Flow::STILL);
        let nan = Wind {
            intensity: f32::NAN,
            ..wind(1.0, 1.0)
        };
        assert!(!nan.is_on());
    }

    /// The field is a pure function: the same seed, time and place blow the same wind, whoever
    /// asks and in whatever order.
    #[test]
    fn the_same_seed_blows_the_same_wind() {
        let a = wind(0.6, 0.7);
        let trace = |seed: u32| -> Vec<Air> {
            (0..600)
                .map(|step| a.air_seeded(seed, WALL + step as f64 * 0.1, [300.0, 1_300.0]))
                .collect()
        };
        assert_eq!(trace(7), trace(7));
        assert_ne!(trace(7), trace(8));
        let backwards: Vec<Air> = (0..600)
            .rev()
            .map(|step| a.air_seeded(7, WALL + step as f64 * 0.1, [300.0, 1_300.0]))
            .collect();
        assert_eq!(backwards.into_iter().rev().collect::<Vec<_>>(), trace(7));
        assert_eq!(a.flow(WALL + 3.3, CENTER), a.flow(WALL + 3.3, CENTER));
    }

    /// Two surfaces that read the wind at the same place of the screen at the same time read the
    /// same wind: a Dock at the bottom and a popup above it, sampled where they touch, and their
    /// icons too.
    #[test]
    fn every_surface_reads_one_wind() {
        let w = wind(0.8, 1.0);
        // The Dock's client area starts at (600, 1340), the popup's at (900, 900); both sample
        // the point (1000, 1340), one at its local (400, 0), the other at its local (100, 440).
        let dock = |t: f64, local: Point| w.air(t, [600.0 + local[0], 1_340.0 + local[1]]);
        let popup = |t: f64, local: Point| w.air(t, [900.0 + local[0], 900.0 + local[1]]);
        for step in 0..3_000 {
            let t = WALL + step as f64 * 0.07;
            assert_eq!(dock(t, [400.0, 0.0]), popup(t, [100.0, 440.0]));
        }
        let sway = Sway::of(3);
        assert_eq!(
            w.lean_deg(WALL + 12.0, [1_000.0, 1_340.0], [1.0, 0.0], sway),
            w.lean_deg(WALL + 12.0, [1_000.0, 1_340.0], [1.0, 0.0], sway)
        );
        // Close surfaces blow the same way at the same moment: the front takes a fraction of a
        // second to cross from one to the other.
        let mut apart = 0;
        let mut strong = 0;
        for step in 0..3_000 {
            let t = WALL + step as f64 * 0.07;
            let (a, b) = (dock(t, [400.0, 40.0]), popup(t, [100.0, 100.0]));
            if a.level > 0.5 && b.level > 0.5 {
                strong += 1;
                if a.dir[0] * b.dir[0] + a.dir[1] * b.dir[1] < 0.8 {
                    apart += 1;
                }
            }
        }
        assert!(strong > 50, "{strong}");
        assert!(apart * 10 < strong, "{apart} of {strong}");
    }

    /// Each gust comes from its own side, any of them: over many gusts, every eighth of the circle
    /// is drawn, and the wind at the point a gust peaks blows every way too.
    #[test]
    fn gusts_come_from_every_side() {
        let w = wind(0.7, 0.5);
        let gusts: Vec<Gust> = w.gusts(SEED, WALL, WALL + 1_200.0).collect();
        assert!(gusts.len() > 100, "{}", gusts.len());
        let mut octants = [0usize; 8];
        let mut blown = [0usize; 8];
        for gust in &gusts {
            octants[(gust.angle.rem_euclid(TAU) / TAU * 8.0) as usize % 8] += 1;
            let peak = gust.start + gust.rise + 0.5 * gust.hold;
            let air = w.air(peak, CENTER);
            if air.level > 0.5 {
                blown[(angle_of(air.dir) / TAU * 8.0) as usize % 8] += 1;
            }
        }
        assert!(octants.iter().all(|count| *count > 3), "{octants:?}");
        assert!(blown.iter().all(|count| *count > 0), "{blown:?}");
    }

    /// A gust veers as it lives, and Variability makes it veer further.
    #[test]
    fn variability_veers_the_gusts() {
        let turned = |variability: f32| -> f32 {
            let w = wind(0.7, variability);
            let gusts: Vec<Gust> = w.gusts(SEED, WALL, WALL + 1_200.0).collect();
            gusts
                .iter()
                .map(|gust| (gust.angle_at(gust.start + gust.life()) - gust.angle).abs())
                .sum::<f32>()
                / gusts.len() as f32
        };
        let (low, high) = (turned(0.0), turned(1.0));
        assert!(
            low.to_degrees() > 15.0 && low.to_degrees() < 30.0,
            "{}",
            low.to_degrees()
        );
        assert!(high.to_degrees() > 60.0, "{}", high.to_degrees());
        // And the wind at a point turns with it, smoothly: no jump from one frame to the next.
        let w = wind(0.7, 1.0);
        let gust = w
            .gusts(SEED, WALL, WALL + 600.0)
            .find(|gust| gust.peak > 0.8 && gust.veer.abs() > 1.4)
            .expect("a gale that veers");
        // While it is the strongest wind there: from its top to the middle of its fall.
        let (from, to) = (
            gust.start + gust.rise,
            gust.start + gust.rise + gust.hold + 0.5 * gust.fall,
        );
        let mut previous = w.air(from, CENTER).dir;
        let mut swept = 0.0f32;
        for step in 1..=200 {
            let t = from + (to - from) * step as f64 / 200.0;
            let dir = w.air(t, CENTER).dir;
            let turn = (previous[0] * dir[1] - previous[1] * dir[0])
                .atan2(previous[0] * dir[0] + previous[1] * dir[1]);
            assert!(turn.abs() < 0.2, "a jump of {} rad", turn);
            swept += turn;
            previous = dir;
        }
        assert!(swept.abs() > 0.4, "the wind turned only {swept} rad");
    }

    /// The front of a gust crosses the screen in its direction: downwind, it comes later.
    #[test]
    fn a_gust_reaches_the_downwind_side_later() {
        let w = wind(0.3, 1.0);
        let gust = w
            .gusts(SEED, WALL, WALL + 600.0)
            .find(|gust| gust.peak > 0.7)
            .expect("a strong gust");
        let dir = [gust.angle.cos(), gust.angle.sin()];
        let upwind = [CENTER[0] - 800.0 * dir[0], CENTER[1] - 800.0 * dir[1]];
        let downwind = [CENTER[0] + 800.0 * dir[0], CENTER[1] + 800.0 * dir[1]];
        assert!((gust.delay(upwind) + 0.8).abs() < 1e-3);
        assert!((gust.delay(downwind) - 0.8).abs() < 1e-3);
        // Its level at a point is its own, delayed by the time the front takes to get there.
        for step in 0..40 {
            let t = gust.start + step as f64 * 0.15;
            let (late, early) = (
                gust.level(t - gust.delay(downwind)),
                gust.level(t - 1.6 - gust.delay(upwind)),
            );
            assert!((late - early).abs() < 1e-3, "{late} {early}");
        }
        // Far away, the front holds within its bounds.
        assert_eq!(gust.delay([1e6 * dir[0], 1e6 * dir[1]]), SHIFT_MAX);
    }

    #[test]
    fn the_level_stays_in_bounds() {
        for wind in [
            wind(0.0, 0.0),
            wind(1.0, 1.0),
            wind(2.0, -1.0),
            wind(f32::NAN, f32::NAN),
        ] {
            for step in 0..5_000 {
                let t = WALL + step as f64 * 0.037 - 50.0;
                let at = [step as f32 * 0.9 - 400.0, 3_000.0 - step as f32 * 0.6];
                let air = wind.air(t, at);
                assert!((0.0..=1.0).contains(&air.level), "{air:?} at {t}");
                assert!((air.dir[0].hypot(air.dir[1]) - 1.0).abs() < 1e-3, "{air:?}");
                let lean = Wind {
                    intensity: 1.0,
                    ..wind
                }
                .asked_lean(t, at, [1.0, 0.0]);
                assert!(lean.abs() <= MAX_TILT_DEG * MAX_DRIVE, "{lean}");
            }
            assert_eq!(wind.air(f64::NAN, CENTER), Air::CALM);
        }
    }

    #[test]
    fn a_breeze_varies_little_and_a_gale_a_lot() {
        // Spread of the level over short windows, at low and at high levels.
        let gale = wind(1.0, 1.0);
        let mut quiet = Vec::new();
        let mut stormy = Vec::new();
        for start in 0..3_000 {
            let t = WALL + start as f64 * 0.2;
            let samples: Vec<f32> = (0..8).map(|i| gale.level(t + i as f64 * 0.02)).collect();
            let mean = samples.iter().sum::<f32>() / 8.0;
            let spread = samples.iter().map(|s| (s - mean).abs()).fold(0.0, f32::max);
            if mean < 0.25 {
                quiet.push(spread);
            } else if mean > 0.75 {
                stormy.push(spread);
            }
        }
        let average = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
        assert!(!quiet.is_empty() && !stormy.is_empty());
        assert!(average(&stormy) > 3.0 * average(&quiet));
    }

    /// The breeze wanders round the circle too, slowly.
    #[test]
    fn the_breeze_turns_slowly() {
        let (_, first) = Wind::breeze(SEED, WALL);
        let (_, later) = Wind::breeze(SEED, WALL + 0.5);
        assert!((first - later).abs() < 0.05 || (first - later).abs() > TAU - 0.05);
        let mut octants = [false; 8];
        for step in 0..2_000 {
            let (_, toward) = Wind::breeze(SEED, WALL + step as f64 * 5.0);
            octants[(toward / TAU * 8.0) as usize % 8] = true;
        }
        assert!(octants.iter().all(|seen| *seen), "{octants:?}");
    }

    /// Half the slider is a good wind (drive 1) and the top of it a storm (2.5).
    #[test]
    fn intensity_drives_the_effects() {
        let at = |intensity: f32| {
            Wind {
                intensity,
                ..wind(0.5, 0.5)
            }
            .drive()
        };
        assert!((at(0.5) - 1.0).abs() < 1e-6, "{}", at(0.5));
        assert!((at(1.0) - 2.5).abs() < 0.01, "{}", at(1.0));
        assert!(at(0.25) > 0.35 && at(0.25) < 0.5);
    }

    /// The lean follows the wind across the icon: a gust that blows to the right leans the free end
    /// of an icon on a bottom band to the right, one that blows to the left the other way, and one
    /// that blows along the icon barely leans it.
    #[test]
    fn the_lean_follows_the_direction() {
        let w = wind(0.8, 1.0);
        let (mut right, mut left, mut along) = (0, 0, Vec::new());
        for step in 0..6_000 {
            let t = WALL + step as f64 * 0.1;
            let air = w.air(t, CENTER);
            if air.level < 0.5 {
                continue;
            }
            let lean = w.asked_lean(t, CENTER, [1.0, 0.0]);
            if air.dir[0] > 0.7 {
                assert!(lean > 0.0, "{air:?} {lean}");
                right += 1;
            } else if air.dir[0] < -0.7 {
                assert!(lean < 0.0, "{air:?} {lean}");
                left += 1;
            } else if air.dir[0].abs() < 0.2 {
                along.push(lean.abs());
            }
        }
        assert!(
            right > 10 && left > 10 && !along.is_empty(),
            "{right} {left}"
        );
        assert!(
            along
                .iter()
                .all(|lean| *lean <= 0.2 * MAX_TILT_DEG * w.drive())
        );
    }

    /// The lean of an icon is a spring's: it lags a gust that rises, swings past where the wind
    /// asks when it lets go, and two icons side by side do not move as one.
    #[test]
    fn an_icon_sways_as_a_damped_spring() {
        let w = wind(0.6, 0.9);
        let sway = Sway::of(3);
        let across = [1.0, 0.0];
        let (mut lean, mut asked) = (Vec::new(), Vec::new());
        for step in 0..1_200 {
            let t = WALL + 20.0 + step as f64 / 30.0;
            lean.push(w.lean_deg(t, CENTER, across, sway));
            asked.push(w.asked_lean(t, CENTER, across));
        }
        assert!(lean.iter().all(|value| value.is_finite()));
        // It follows the wind on the whole...
        let mean = |v: &[f32]| v.iter().map(|x| x.abs()).sum::<f32>() / v.len() as f32;
        assert!((mean(&lean) - mean(&asked)).abs() < 0.3 * mean(&asked).max(0.1));
        // ...but it is not the wind: it lags and overshoots.
        let apart = lean
            .iter()
            .zip(&asked)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(apart > 0.2, "{apart}");
        // A neighbour of another stiffness sways otherwise.
        let other = Sway::of(4);
        let differs = (0..300).any(|step| {
            let t = WALL + 20.0 + step as f64 / 30.0;
            (w.lean_deg(t, CENTER, across, sway) - w.lean_deg(t, CENTER, across, other)).abs()
                > 0.05
        });
        assert!(differs);
        assert_eq!(Wind::OFF.lean_deg(WALL, CENTER, across, sway), 0.0);
    }

    /// A gust that comes at once is met late, then passed: the step response of the spring lags,
    /// then overshoots a little.
    #[test]
    fn the_sway_overshoots_a_step() {
        let sway = Sway {
            omega: std::f32::consts::TAU * SWAY_HZ,
            delay: 0.0,
            shiver_rate: 0.0,
            shiver_phase: 0.0,
        };
        let zeta = SWAY_DAMPING;
        let damped = sway.omega * (1.0 - zeta * zeta).sqrt();
        // The step response of the same discrete spring, 0.1 s to 1 s after the step.
        let response = |after: f32| -> f32 {
            let (mut sum, mut weight) = (0.0, 0.0);
            for step in 0..SWAY_SAMPLES {
                let tau = (step as f32 + 0.5) * SWAY_STEP;
                let h = (-zeta * sway.omega * tau).exp() * (damped * tau).sin();
                sum += if tau < after { h } else { 0.0 };
                weight += h;
            }
            sum / weight
        };
        let peak = (1..20)
            .map(|k| response(k as f32 * 0.05))
            .fold(0.0, f32::max);
        assert!(peak > 1.05 && peak < 1.4, "{peak}");
        assert!(response(0.05) < 0.3, "it lags");
    }

    #[test]
    fn only_a_gust_stirs_a_liquid() {
        let w = wind(0.5, 0.5);
        let mut calm = 0;
        let mut stirred = 0;
        for step in 0..6_000 {
            let t = WALL + step as f64 * 0.1;
            let stir = w.stir_at(t, CENTER);
            assert!((0.0..=MAX_DRIVE).contains(&stir));
            if w.level(t) < STIR_FROM {
                assert_eq!(stir, 0.0, "the breeze leaves the liquid calm");
                calm += 1;
            } else if stir > 0.0 {
                stirred += 1;
            }
        }
        assert!(calm > 0 && stirred > 0, "{calm} {stirred}");
        assert_eq!(Wind::OFF.stir_at(WALL, CENTER), 0.0);
    }

    /// The flow carries the pattern the way the wind blows, at a speed that grows with the level,
    /// and its two layers hand over without a jump.
    #[test]
    fn the_flow_runs_with_the_wind() {
        let w = wind(0.8, 1.0);
        let dt = 1.0 / 60.0;
        for step in 0..400 {
            let t = WALL + step as f64 * 1.37;
            let (a, b) = (w.flow(t, CENTER), w.flow(t + dt, CENTER));
            assert!((0.0..=1.0).contains(&a.weight));
            // A layer that weighs anything moves as the wind does over the frame (one that weighs
            // nothing may be reborn in between).
            let speed = w.carry_speed(t, CENTER);
            for (from, to, weight) in [
                (a.first, b.first, a.weight),
                (a.second, b.second, 1.0 - a.weight),
            ] {
                if weight > 0.05 {
                    let moved = [to[0] - from[0], to[1] - from[1]];
                    let expected = [speed[0] * dt as f32, speed[1] * dt as f32];
                    let error = (moved[0] - expected[0]).hypot(moved[1] - expected[1]);
                    assert!(error < 0.3, "{moved:?} against {expected:?}");
                }
            }
        }
    }
}
