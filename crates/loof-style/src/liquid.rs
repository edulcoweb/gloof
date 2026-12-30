//! Liquid motion of the Dock: one [`fluid::Surface`] along the edge that the items float on.
//!
//! The magnification hill keeps following the pointer through the Dock's own wave transition (a
//! liquid that chased it lagged by up to 33 px in the spike). The liquid is the disturbance on top
//! of it: the pointer sweeping along the row pushes a bow wave ahead and leaves a trough behind, an
//! item whose wave rises or falls quickly kicks the water under it, an item that lands splashes, one
//! that leaves leaves a trough the neighbours close over, and a dragged item pushes like the pointer
//! then splashes in its slot when it is dropped. Each icon then reads the surface under it: a lift
//! away from the screen edge and a tilt ([`fluid::float`]).
//!
//! Everything here is plain maths on f32 and the frame clock the Dock already runs on, so the
//! behaviour is replayed in unit tests with the time supplied, and by the Settings previews of the
//! Effect Liquid (`gloof-liquid`), which play the very motion the Dock draws. The Dock
//! has a liquid only while that Effect is applied; without it the Dock is untouched.
//!
//! # Character and physics
//!
//! A liquid is made of a **character** ([`DockLiquid`]: water, honey, mercury), an **amount** (how
//! much the icons take of the water's motion, [`Liquid::amount`]) and four **physics** parameters
//! ([`SurfaceParams`]). The character is a preset of the physics and brings its own share of the
//! motion that the icons read ([`DockLiquid::share`], [`DockLiquid::reach`]), so that the three read
//! as strong as one another on screen. Settings writes the preset into the four parameters when the
//! character is chosen; editing one of them afterwards keeps the character's share and reach.

use crate::DockLiquid;
use crate::fluid::{self, Surface, SurfaceParams};
use std::time::Instant;

/// The most the icons may take of the water's motion (the `amount` of the Effect).
pub const AMOUNT_MAX: f32 = 8.;

/// The share of the glass's glint (the light the slopes of the waves catch on a liquid body) that
/// shows, for the Effect's setting "Highlights": 0 shows no light and no shade, 1 the whole glint.
/// The default is a gentler light than the whole one.
pub const HIGHLIGHTS_DEFAULT: f32 = 0.4;
pub const HIGHLIGHTS_MAX: f32 = 1.;

/// `highlights` held within 0 to [`HIGHLIGHTS_MAX`]; anything that is not a number is the default.
pub fn held_highlights(highlights: f32) -> f32 {
    if highlights.is_finite() {
        highlights.clamp(0., HIGHLIGHTS_MAX)
    } else {
        HIGHLIGHTS_DEFAULT
    }
}

/// The wake of the pointer on a popup or a Bar: multipliers of how hard its bow wave pushes
/// the liquid (Wake strength) and of how wide it is (Wake width), 1 being each surface's own. A
/// Dock has no wake: its icons are what the pointer sweeps.
pub const WAKE_DEFAULT: f32 = 1.;
pub const WAKE_STRENGTH_MAX: f32 = 3.;
pub const WAKE_WIDTH_MIN: f32 = 0.25;
pub const WAKE_WIDTH_MAX: f32 = 3.;

/// The wake of each preset: Wake strength and Wake width. Water has the defaults; honey
/// leaves a soft, wide wake; mercury a sharp, narrow one.
pub fn preset_wake(character: DockLiquid) -> (f32, f32) {
    match character {
        DockLiquid::Water => (WAKE_DEFAULT, WAKE_DEFAULT),
        DockLiquid::Honey => (0.6, 1.8),
        DockLiquid::Mercury => (1.8, 0.6),
    }
}

/// The Wake strength held within 0 to [`WAKE_STRENGTH_MAX`]; anything that is not a number is the
/// default.
pub fn held_wake_strength(strength: f32) -> f32 {
    if strength.is_finite() {
        strength.clamp(0., WAKE_STRENGTH_MAX)
    } else {
        WAKE_DEFAULT
    }
}

/// The Wake width held within [`WAKE_WIDTH_MIN`] to [`WAKE_WIDTH_MAX`]; anything that is not a
/// number is the default.
pub fn held_wake_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(WAKE_WIDTH_MIN, WAKE_WIDTH_MAX)
    } else {
        WAKE_DEFAULT
    }
}

/// The most an icon tilts, whatever the amount and the reach of the liquid (degrees): the bounds of
/// the tilt open with them, and an icon turned further would no longer read as floating.
pub const TILT_CEILING_DEG: f32 = 60.;

// Here and not in `fluid`: the glass bench compiles `fluid.rs` alone, without this crate's types.
impl SurfaceParams {
    /// The preset of a liquid of the Dock.
    pub fn of(liquid: DockLiquid) -> Self {
        match liquid {
            DockLiquid::Water => Self::WATER,
            DockLiquid::Honey => Self::HONEY,
            DockLiquid::Mercury => Self::MERCURY,
        }
    }
}

impl DockLiquid {
    /// The preset of the physics of this character.
    pub fn params(self) -> SurfaceParams {
        SurfaceParams::of(self)
    }

    /// The share of the water's motion the icons take, so the three liquids read as strong as one
    /// another on screen. The same splash is slow and single on honey, where the eye loses it, and
    /// a quick shiver on mercury, where the eye counts every ring (owner's review: honey
    /// barely perceptible, mercury trembling, water right).
    pub fn share(self) -> f32 {
        match self {
            Self::Water => 1.,
            Self::Honey => HONEY_SHARE,
            Self::Mercury => MERCURY_SHARE,
        }
    }

    /// How far the bounds of the lift and of the tilt open for this liquid (1: as [`Tuning`] has them).
    pub fn reach(self) -> f32 {
        match self {
            Self::Honey => HONEY_REACH,
            Self::Water | Self::Mercury => 1.,
        }
    }
}

// Measured on a landing and a sweep (6 items): unscaled, honey lifts an icon 0.4 times what water
// does and mercury 1.3 times. These bring honey to about 1.3 times water and mercury to about 0.6.
// On screen 3.4 was still too light for honey, and three times that was right (owner, 2026-12-03),
// with the bounds of the lift and of the tilt three times as open: a slow single swell needs room.
const HONEY_SHARE: f32 = 10.2;
const HONEY_REACH: f32 = 3.;
// 0.47 still trembled a little on screen; four fifths of it was right (owner, 2026-12-03).
const MERCURY_SHARE: f32 = 0.376;

/// Every constant of the disturbances and of what the icons read, in one place. Heights are in px,
/// and are scaled to each liquid (a stiffer one gets a harder kick for the same height), so water,
/// honey and mercury move the icons by comparable amounts and differ in how they move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Columns of the surface.
    pub columns: usize,
    /// Pointer sweep: px of steady bow wave per px/s of pointer speed (0.005: a sweep at 600 px/s
    /// holds the water about 3 px high ahead of the pointer and 3 px low behind it).
    pub push_gain: f32,
    /// Width of the bow wave and of the trough, in item strides.
    pub push_width: f32,
    /// A pointer that jumps further than this in a frame (entering the Dock from far) is not a sweep.
    pub push_step_max: f32,
    /// Wave kick: the height the water under an item rises (px) as its wave goes from 1 to 2,
    /// and falls as it comes back. Spread over [`Self::kick_width`] item sizes.
    pub kick_height: f32,
    pub kick_width: f32,
    /// Peak of the splash of an item that lands (px), and its width in strides.
    pub landing_height: f32,
    pub landing_width: f32,
    /// Depth of the trough an item leaves (px), and its width in strides.
    pub trough_depth: f32,
    pub trough_width: f32,
    /// Peak of the splash of a dragged item dropped in its slot (px), width in strides.
    pub drop_height: f32,
    pub drop_width: f32,
    /// Most the icons are lifted away from the edge (px), and the least (negative: sinking below the
    /// resting baseline) they may be.
    pub lift_max: f32,
    pub lift_min: f32,
    /// Tilt of an icon, at most (degrees).
    pub tilt_max_deg: f32,
    /// Resting threshold of the surface (px and px/s): below it the Dock asks for no frame.
    pub rest_epsilon: f32,
    /// A frame further than this from the last one steps only this far (s); one further than
    /// [`Self::resume_gap`] is a frame after a rest: it steps one 60 Hz frame.
    pub dt_max: f32,
    pub resume_gap: f32,
    /// More items added or removed than this at once is a new list, not arrivals.
    pub events_max: usize,
}

impl Tuning {
    pub const DEFAULT: Self = Self {
        columns: 96,
        push_gain: 0.005,
        push_width: 0.6,
        push_step_max: 60.,
        kick_height: 0.8,
        kick_width: 0.6,
        landing_height: 3.5,
        landing_width: 0.6,
        trough_depth: 3.,
        trough_width: 0.7,
        drop_height: 4.,
        drop_width: 0.6,
        lift_max: 8.,
        lift_min: -2.,
        tilt_max_deg: 6.,
        rest_epsilon: 0.05,
        dt_max: 0.05,
        resume_gap: 0.25,
        events_max: 4,
    };
}

impl Default for Tuning {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// A Module that came or went, to splash or to hollow at its place at the next frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// Place among the modules the wave touches (before, then after the applications).
    pub flat: usize,
    pub entered: bool,
}

/// What an icon reads from the surface: lift away from the edge (px) and tilt (degrees, positive
/// when the surface rises toward the end of the row).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub lift: f32,
    pub tilt_deg: f32,
}

/// What the Dock hands the liquid at each frame.
pub struct Frame<'a, K, W>
where
    K: Fn(usize) -> &'a str,
    W: Fn(usize) -> f32,
{
    /// Items of the row, their keys, wave and rest centres (px from the left of the content).
    pub count: usize,
    pub key: K,
    pub wave: W,
    pub centers: &'a [f32],
    /// Length of the content (px).
    pub length: f32,
    /// Distance between two items (px), the unit of the widths of the disturbances, and the size
    /// of an item.
    pub stride: f32,
    pub size: f32,
    /// The pointer along the row (px from the left of the content) while it moves the wave.
    pub pointer: Option<f32>,
    /// The dragged item's place along the row while a drag lasts.
    pub dragged: Option<f32>,
}

/// The liquid of one Dock.
#[derive(Debug)]
pub struct Liquid {
    params: SurfaceParams,
    tuning: Tuning,
    kind: DockLiquid,
    amount: f32,
    /// The liquid's share of the motion, times the owner's amount.
    share: f32,
    /// How far the bounds of the lift and of the tilt open: the liquid's own reach, times the
    /// owner's amount above 1.
    reach: f32,
    surface: Surface,
    length: f32,
    last: Option<Instant>,
    dt: f32,
    known: bool,
    keys: Vec<String>,
    centers: Vec<f32>,
    waves: Vec<f32>,
    pointer: Option<f32>,
    dragged: Option<f32>,
    active: bool,
    marks: Vec<Mark>,
    /// What each item reads at this frame (empty at rest), set by [`Self::sample`].
    readings: Vec<Reading>,
}

impl Liquid {
    pub fn new(kind: DockLiquid) -> Self {
        Self::tuned(kind, Tuning::DEFAULT)
    }

    pub fn tuned(kind: DockLiquid, tuning: Tuning) -> Self {
        Self {
            params: kind.params(),
            tuning,
            kind,
            amount: 1.,
            share: kind.share(),
            reach: kind.reach(),
            surface: Surface::new(600., tuning.columns),
            length: 600.,
            last: None,
            dt: 1. / 60.,
            known: false,
            keys: Vec::new(),
            centers: Vec::new(),
            waves: Vec::new(),
            pointer: None,
            dragged: None,
            active: false,
            marks: Vec::new(),
            readings: Vec::new(),
        }
    }

    /// The liquid the Effect describes: `kind` for its share of the motion, `params` for its
    /// physics, the icons taking `amount` times the motion.
    pub fn configured(kind: DockLiquid, amount: f32, params: SurfaceParams) -> Self {
        let mut liquid = Self::new(kind);
        liquid.retune(kind, amount, params);
        liquid
    }

    /// The same liquid, the icons taking `amount` times its motion (0 to [`AMOUNT_MAX`], 1 as it
    /// comes).
    pub fn amount(mut self, amount: f32) -> Self {
        self.retune(self.kind, amount, self.params);
        self
    }

    /// Changes what the liquid is made of while the water stands where it was: a change in
    /// Settings does not make the water jump. Anything that is not a number takes its neutral
    /// value (an amount of 1, the preset of the character).
    pub fn retune(&mut self, kind: DockLiquid, amount: f32, params: SurfaceParams) {
        let amount = if amount.is_finite() {
            amount.clamp(0., AMOUNT_MAX)
        } else {
            1.
        };
        let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        let preset = kind.params();
        self.kind = kind;
        self.amount = amount;
        self.params = SurfaceParams::from_controls(
            finite(params.stiffness, preset.stiffness),
            finite(params.tension, preset.tension).max(0.).sqrt(),
            finite(params.damping, preset.damping),
            finite(params.smoothing, preset.smoothing),
        );
        self.share = kind.share() * amount;
        self.reach = kind.reach() * amount.max(1.);
    }

    /// What the liquid is made of: its character, the amount and the physics.
    pub fn made_of(&self) -> (DockLiquid, f32, SurfaceParams) {
        (self.kind, self.amount, self.params)
    }

    /// The surface the items float on.
    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// The surface still moves: the Dock asks for frames.
    pub fn active(&self) -> bool {
        self.active
    }

    /// Reads the clock of a frame: the time since the last one, kept within what a step can take.
    /// A first frame, or one after a long rest, counts as one frame of a 60 Hz screen.
    pub fn begin(&mut self, now: Instant) -> f32 {
        let t = &self.tuning;
        self.dt = match self.last {
            Some(last) => {
                let gap = now.saturating_duration_since(last).as_secs_f32();
                if gap > t.resume_gap {
                    1. / 60.
                } else {
                    gap.min(t.dt_max)
                }
            }
            None => 1. / 60.,
        };
        self.last = Some(now);
        self.dt
    }

    /// A Module came or went: it splashes or hollows the water at its place at the next frame.
    pub fn mark(&mut self, flat: usize, entered: bool) {
        if self.marks.len() < self.tuning.events_max {
            self.marks.push(Mark { flat, entered });
        }
    }

    /// The marks waiting for a place (the Dock reads where the modules stand only when there are).
    pub fn marked(&self) -> bool {
        !self.marks.is_empty()
    }

    /// Splashes or hollows the water at `x` for the oldest mark.
    pub fn take_mark(&mut self) -> Option<Mark> {
        if self.marks.is_empty() {
            None
        } else {
            Some(self.marks.remove(0))
        }
    }

    /// Item of `width` px centred on `center` lands: the splash of an arrival.
    pub fn land(&mut self, x: f32, stride: f32) {
        let t = self.tuning;
        self.surface
            .impulse(x, t.landing_height * self.omega(), t.landing_width * stride);
        self.active = true;
    }

    /// Something left at `x`: the trough its neighbours close over.
    pub fn leave(&mut self, x: f32, stride: f32) {
        let t = self.tuning;
        self.surface
            .displace(x, -t.trough_depth, t.trough_width * stride);
        self.active = true;
    }

    /// A dragged item dropped at `x`.
    pub fn drop_at(&mut self, x: f32, stride: f32) {
        let t = self.tuning;
        self.surface
            .impulse(x, t.drop_height * self.omega(), t.drop_width * stride);
        self.active = true;
    }

    /// Natural pulsation of the liquid (rad/s): a velocity of `height * omega` makes a swing of
    /// about `height`.
    fn omega(&self) -> f32 {
        self.params.stiffness.max(1.).sqrt()
    }

    /// The row as it stands at this frame: disturbances from what changed since the last one, then
    /// a step of the surface by the time [`Self::begin`] measured. True while the surface still
    /// moves (the Dock then asks for the next frame); false at rest, with nothing computed beyond
    /// the comparison of the keys.
    pub fn frame<'a, K, W>(&mut self, f: Frame<'a, K, W>) -> bool
    where
        K: Fn(usize) -> &'a str,
        W: Fn(usize) -> f32,
    {
        let t = self.tuning;
        self.fit(f.length);
        let mut disturbed = self.arrivals(&f);
        disturbed |= self.sweeps(&f);
        disturbed |= self.kicks(&f);
        disturbed |= self.drags(&f);
        if self.active || disturbed {
            self.surface.step(self.dt, &self.params);
            self.active = !self.surface.settled(t.rest_epsilon);
        }
        // What the next frame compares with.
        self.centers.clear();
        self.centers
            .extend_from_slice(&f.centers[..f.count.min(f.centers.len())]);
        self.waves.clear();
        self.waves.extend((0..f.count).map(&f.wave));
        self.pointer = f.pointer;
        self.dragged = f.dragged;
        self.active
    }

    /// The surface is as long as the content, with some room: it is laid again (which allocates)
    /// only when the content outgrows it or leaves it more than a fifth too long, not at each frame
    /// of an item that opens its place.
    fn fit(&mut self, length: f32) {
        let length = length.max(1.);
        if length > self.length || length < 0.8 * self.length {
            self.length = length * 1.05;
            self.surface.resize(self.length);
        }
    }

    /// Items that came or went since the last frame.
    fn arrivals<'a, K, W>(&mut self, f: &Frame<'a, K, W>) -> bool
    where
        K: Fn(usize) -> &'a str,
        W: Fn(usize) -> f32,
    {
        let same = self.keys.len() == f.count
            && self
                .keys
                .iter()
                .enumerate()
                .all(|(at, key)| key.as_str() == (f.key)(at));
        if same {
            return false;
        }
        let mut disturbed = false;
        if self.known {
            let added: Vec<usize> = (0..f.count)
                .filter(|at| !self.keys.iter().any(|key| key == (f.key)(*at)))
                .collect();
            let gone: Vec<usize> = (0..self.keys.len())
                .filter(|at| !(0..f.count).any(|now| (f.key)(now) == self.keys[*at]))
                .collect();
            if added.len() + gone.len() <= self.tuning.events_max {
                for at in added {
                    if let Some(x) = f.centers.get(at) {
                        self.land(*x, f.stride);
                        disturbed = true;
                    }
                }
                for at in gone {
                    if let Some(x) = self.centers.get(at).copied() {
                        self.leave(x, f.stride);
                        disturbed = true;
                    }
                }
            }
        }
        self.known |= f.count > 0;
        self.keys.clear();
        self.keys
            .extend((0..f.count).map(|at| (f.key)(at).to_owned()));
        // The waves of another list say nothing of this one.
        self.waves.clear();
        self.waves.extend((0..f.count).map(&f.wave));
        disturbed
    }

    /// The pointer sweeping along the row pushes a bow wave ahead and leaves a trough behind.
    fn sweeps<'a, K, W>(&mut self, f: &Frame<'a, K, W>) -> bool
    where
        K: Fn(usize) -> &'a str,
        W: Fn(usize) -> f32,
    {
        let (Some(from), Some(to)) = (self.pointer, f.pointer) else {
            return false;
        };
        let moved = to - from;
        if moved.abs() < 0.05 || moved.abs() > self.tuning.push_step_max {
            return false;
        }
        self.surface.push(
            to,
            moved,
            self.tuning.push_width * f.stride,
            self.params.stiffness * self.tuning.push_gain,
        );
        true
    }

    /// The water under an item rises as its wave rises and falls as it falls.
    fn kicks<'a, K, W>(&mut self, f: &Frame<'a, K, W>) -> bool
    where
        K: Fn(usize) -> &'a str,
        W: Fn(usize) -> f32,
    {
        if self.waves.len() != f.count {
            return false;
        }
        let mut disturbed = false;
        for at in 0..f.count {
            let change = (f.wave)(at) - self.waves[at];
            if change.abs() < 1e-3 {
                continue;
            }
            let Some(x) = f.centers.get(at) else {
                continue;
            };
            self.surface.impulse(
                *x,
                self.tuning.kick_height * self.omega() * change,
                self.tuning.kick_width * f.size,
            );
            disturbed = true;
        }
        disturbed
    }

    /// A dragged item pushes like the pointer, and splashes in its slot when it is let go.
    fn drags<'a, K, W>(&mut self, f: &Frame<'a, K, W>) -> bool
    where
        K: Fn(usize) -> &'a str,
        W: Fn(usize) -> f32,
    {
        match (self.dragged, f.dragged) {
            (Some(from), Some(to)) => {
                let moved = to - from;
                if moved.abs() < 0.05 || moved.abs() > self.tuning.push_step_max {
                    return false;
                }
                self.surface.push(
                    to,
                    moved,
                    self.tuning.push_width * f.stride,
                    self.params.stiffness * self.tuning.push_gain,
                );
                true
            }
            (Some(at), None) => {
                self.drop_at(at, f.stride);
                true
            }
            _ => false,
        }
    }

    /// Reads the surface once for each of `count` items, `place(at)` being its centre, its size and
    /// the room it has to rise: the icons then take their [`Self::floating`] from this frame's
    /// reading, with nothing computed (nor allocated) at paint.
    pub fn sample(&mut self, count: usize, place: impl Fn(usize) -> Option<(f32, f32, f32)>) {
        self.readings.clear();
        if !self.active {
            return;
        }
        for at in 0..count {
            // `None`: what stands there does not float (a line, a gap).
            let read = place(at).map_or_else(Reading::default, |(center, size, room)| {
                self.reading(center, size, room)
            });
            self.readings.push(read);
        }
    }

    /// How far the water stands from its rest at `x` px along the content, as the icons take it:
    /// what the edge of the capsule ripples by, kept within the lift the icons may have.
    /// Nothing at rest.
    pub fn ripple_at(&self, x: f32) -> f32 {
        if !self.active {
            return 0.;
        }
        let t = &self.tuning;
        (self.surface.height(x) * self.share)
            .clamp(t.lift_min * self.reach, t.lift_max * self.reach)
    }

    /// What item `at` reads at this frame: nothing at rest.
    pub fn floating(&self, at: usize) -> Reading {
        self.readings.get(at).copied().unwrap_or_default()
    }

    /// What an icon of `size` px centred on `center` reads from the surface, `room` being how far
    /// it may rise before it leaves the window. At rest: nothing.
    pub fn reading(&self, center: f32, size: f32, room: f32) -> Reading {
        if !self.active {
            return Reading::default();
        }
        let t = &self.tuning;
        let tilt_max = (t.tilt_max_deg * self.reach).min(TILT_CEILING_DEG);
        let read = fluid::float(&self.surface, center, size, std::f32::consts::FRAC_PI_2);
        let lift = read.lift * self.share;
        Reading {
            lift: lift.clamp(
                t.lift_min * self.reach,
                (t.lift_max * self.reach).min(room.max(0.)),
            ),
            tilt_deg: (read.tilt.to_degrees() * self.share).clamp(-tilt_max, tilt_max),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const STRIDE: f32 = 60.;
    const SIZE: f32 = 52.;

    /// A row of `n` items, a stride apart; keys `k0`, `k1`...
    struct Row {
        keys: Vec<String>,
        waves: Vec<f32>,
        pointer: Option<f32>,
        dragged: Option<f32>,
    }

    impl Row {
        fn of(n: usize) -> Self {
            Self {
                keys: (0..n).map(|i| format!("k{i}")).collect(),
                waves: vec![1.; n],
                pointer: None,
                dragged: None,
            }
        }

        fn centers(&self) -> Vec<f32> {
            (0..self.keys.len())
                .map(|i| (i as f32 + 0.5) * STRIDE)
                .collect()
        }
    }

    struct Clock {
        start: Instant,
        ms: f64,
    }

    impl Clock {
        fn new() -> Self {
            Self {
                start: Instant::now(),
                ms: 0.,
            }
        }

        fn tick(&mut self, ms: f64) -> Instant {
            self.ms += ms;
            self.start + Duration::from_secs_f64(self.ms / 1000.)
        }
    }

    fn step(liquid: &mut Liquid, row: &Row, now: Instant) -> bool {
        liquid.begin(now);
        let centers = row.centers();
        liquid.frame(Frame {
            count: row.keys.len(),
            key: |at| row.keys[at].as_str(),
            wave: |at| row.waves[at],
            centers: &centers,
            length: row.keys.len() as f32 * STRIDE,
            stride: STRIDE,
            size: SIZE,
            pointer: row.pointer,
            dragged: row.dragged,
        })
    }

    /// Runs `secs` of frames at `hz`, returns the peak |lift| read by an item over the run.
    fn settle(liquid: &mut Liquid, row: &Row, clock: &mut Clock, hz: f64, secs: f64) -> f32 {
        let mut peak = 0f32;
        let frames = (secs * hz) as usize;
        for _ in 0..frames {
            step(liquid, row, clock.tick(1000. / hz));
            for c in row.centers() {
                peak = peak.max(liquid.reading(c, SIZE, 100.).lift.abs());
            }
        }
        peak
    }

    fn primed(kind: DockLiquid, n: usize) -> (Liquid, Row, Clock) {
        let mut liquid = Liquid::new(kind);
        let row = Row::of(n);
        let mut clock = Clock::new();
        step(&mut liquid, &row, clock.tick(16.));
        (liquid, row, clock)
    }

    /// The peak an item reads after a neighbour lands, and after a sweep of the pointer.
    fn peaks(liquid: Liquid) -> (f32, f32) {
        let mut liquid = liquid;
        let mut row = Row::of(6);
        let mut clock = Clock::new();
        step(&mut liquid, &row, clock.tick(16.));
        row.keys.push("new".into());
        row.waves.push(1.);
        let landing = settle(&mut liquid, &row, &mut clock, 60., 4.);
        let mut sweep = 0f32;
        for frame in 0..60 {
            row.pointer = Some(20. + frame as f32 * 5.);
            step(&mut liquid, &row, clock.tick(1000. / 60.));
            for c in row.centers() {
                sweep = sweep.max(liquid.reading(c, SIZE, 100.).lift.abs());
            }
        }
        (landing, sweep)
    }

    #[test]
    fn honey_is_read_stronger_and_mercury_weaker_than_water() {
        let water = peaks(Liquid::new(DockLiquid::Water));
        let honey = peaks(Liquid::new(DockLiquid::Honey));
        let mercury = peaks(Liquid::new(DockLiquid::Mercury));
        eprintln!("peaks (landing, sweep): water {water:?} honey {honey:?} mercury {mercury:?}");
        assert!(
            honey.0 > water.0 && honey.1 > water.1,
            "honey {honey:?} water {water:?}"
        );
        assert!(
            mercury.0 < water.0 && mercury.1 < water.1,
            "mercury {mercury:?} water {water:?}"
        );
    }

    #[test]
    fn the_amount_scales_what_the_icons_read_and_opens_their_bounds() {
        let one = peaks(Liquid::new(DockLiquid::Water));
        let none = peaks(Liquid::new(DockLiquid::Water).amount(0.));
        let half = peaks(Liquid::new(DockLiquid::Water).amount(0.5));
        let thrice = peaks(Liquid::new(DockLiquid::Water).amount(3.));
        assert_eq!(none, (0., 0.));
        assert!((half.0 - one.0 * 0.5).abs() < 0.05, "{half:?} {one:?}");
        assert!(thrice.0 > one.0 * 1.5, "{thrice:?} {one:?}");
        assert!(thrice.0 <= Tuning::DEFAULT.lift_max * 3. + 1e-3);
        // Out of range or not a number: clamped, never a wild Dock.
        assert_eq!(peaks(Liquid::new(DockLiquid::Water).amount(f32::NAN)), one);
        assert_eq!(
            peaks(Liquid::new(DockLiquid::Water).amount(99.)),
            peaks(Liquid::new(DockLiquid::Water).amount(AMOUNT_MAX))
        );
        assert_ne!(
            peaks(Liquid::new(DockLiquid::Water).amount(AMOUNT_MAX)),
            peaks(Liquid::new(DockLiquid::Water).amount(4.)),
            "the amount goes up to {AMOUNT_MAX}"
        );
    }

    #[test]
    fn at_rest_nothing_moves_and_no_frame_is_asked_for() {
        for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
            let (mut liquid, row, mut clock) = primed(kind, 6);
            for _ in 0..120 {
                assert!(!step(&mut liquid, &row, clock.tick(16.)), "{kind:?}");
            }
            assert!(!liquid.active());
            assert_eq!(liquid.reading(100., SIZE, 100.), Reading::default());
        }
    }

    #[test]
    fn a_landing_ripples_then_settles_and_stops_asking_for_frames() {
        for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
            let (mut liquid, mut row, mut clock) = primed(kind, 6);
            row.keys.push("new".into());
            row.waves.push(1.);
            assert!(step(&mut liquid, &row, clock.tick(16.)), "{kind:?}: asks");
            let peak = settle(&mut liquid, &row, &mut clock, 60., 0.3);
            assert!(peak > 0.3, "{kind:?}: the water moved ({peak})");
            // It is calm, and asks for nothing, within three seconds.
            let mut asked = 0;
            let mut last_asked = 0.;
            for k in 0..(60 * 4) {
                if step(&mut liquid, &row, clock.tick(1000. / 60.)) {
                    asked += 1;
                    last_asked = k as f32 / 60.;
                }
            }
            assert!(asked > 0);
            assert!(last_asked < 3.5, "{kind:?}: asked until {last_asked}s");
            assert!(!liquid.active());
        }
    }

    #[test]
    fn water_rings_before_it_settles() {
        let (mut liquid, mut row, mut clock) = primed(DockLiquid::Water, 8);
        row.keys.push("new".into());
        row.waves.push(1.);
        let x = row.centers()[8];
        let mut signs = 0;
        let mut last = 0f32;
        for _ in 0..180 {
            step(&mut liquid, &row, clock.tick(1000. / 60.));
            let h = liquid.surface().height(x);
            if h.abs() > 0.1 {
                if last != 0. && h.signum() != last.signum() {
                    signs += 1;
                }
                last = h;
            }
        }
        assert!(signs >= 2, "water swings both ways ({signs})");
    }

    #[test]
    fn a_removal_leaves_a_trough_the_neighbours_close_over() {
        let (mut liquid, mut row, mut clock) = primed(DockLiquid::Water, 6);
        let x = row.centers()[3];
        row.keys.remove(3);
        row.waves.remove(3);
        step(&mut liquid, &row, clock.tick(16.));
        // Read where the item stood (the row has closed up in this test: heights are the water's).
        let mut lowest = 0f32;
        let mut highest = 0f32;
        for _ in 0..90 {
            step(&mut liquid, &row, clock.tick(1000. / 60.));
            let h = liquid.surface().height(x);
            lowest = lowest.min(h);
            highest = highest.max(h);
        }
        assert!(lowest < -0.8, "a trough ({lowest})");
        assert!(
            highest > 0.1,
            "that comes back above the rest line ({highest})"
        );
        settle(&mut liquid, &row, &mut clock, 60., 4.);
        assert!(!liquid.active());
    }

    #[test]
    fn a_reorder_with_the_same_items_is_not_an_arrival() {
        let (mut liquid, mut row, mut clock) = primed(DockLiquid::Water, 5);
        row.keys.swap(1, 3);
        assert!(!step(&mut liquid, &row, clock.tick(16.)));
    }

    #[test]
    fn a_whole_new_list_is_not_a_crowd_of_arrivals() {
        let (mut liquid, _, mut clock) = primed(DockLiquid::Water, 5);
        let other = Row {
            keys: (0..9).map(|i| format!("other{i}")).collect(),
            ..Row::of(9)
        };
        assert!(!step(&mut liquid, &other, clock.tick(16.)));
    }

    #[test]
    fn the_first_list_is_not_an_arrival() {
        let mut liquid = Liquid::new(DockLiquid::Water);
        let mut clock = Clock::new();
        assert!(!step(&mut liquid, &Row::of(0), clock.tick(16.)));
        assert!(!step(&mut liquid, &Row::of(3), clock.tick(16.)));
        assert!(!step(&mut liquid, &Row::of(3), clock.tick(16.)));
    }

    #[test]
    fn a_sweep_of_the_pointer_makes_a_bow_wave_and_dies_after_it() {
        for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
            let (mut liquid, mut row, mut clock) = primed(kind, 8);
            let mut peak = 0f32;
            // 600 px/s along the row for 0.6 s.
            for k in 0..36 {
                row.pointer = Some(40. + k as f32 * 10.);
                step(&mut liquid, &row, clock.tick(1000. / 60.));
                for c in row.centers() {
                    peak = peak.max(liquid.reading(c, SIZE, 100.).lift.abs());
                }
            }
            assert!(peak > 0.5, "{kind:?}: the sweep moves the water ({peak})");
            assert!(peak <= 8., "{kind:?}: within the lift bound ({peak})");
            row.pointer = None;
            settle(&mut liquid, &row, &mut clock, 60., 5.);
            assert!(!liquid.active(), "{kind:?}");
        }
    }

    #[test]
    fn a_wave_that_rises_kicks_the_water_up_and_one_that_falls_kicks_it_down() {
        let (mut liquid, mut row, mut clock) = primed(DockLiquid::Water, 6);
        let x = row.centers()[2];
        let mut high = 0f32;
        for k in 1..=3 {
            row.waves[2] = 1. + k as f32 / 3.;
            step(&mut liquid, &row, clock.tick(16.));
            high = high.max(liquid.surface().height(x));
        }
        assert!(high > 0.2, "rises with the wave ({high})");
        settle(&mut liquid, &row, &mut clock, 60., 4.);
        assert!(!liquid.active());
        let mut low = 0f32;
        for k in 1..=3 {
            row.waves[2] = 2. - k as f32 / 3.;
            step(&mut liquid, &row, clock.tick(16.));
            low = low.min(liquid.surface().height(x));
        }
        assert!(low < -0.2, "falls with the wave ({low})");
    }

    #[test]
    fn a_dragged_item_pushes_and_splashes_when_dropped() {
        let (mut liquid, mut row, mut clock) = primed(DockLiquid::Water, 6);
        for k in 0..20 {
            row.dragged = Some(100. + k as f32 * 6.);
            step(&mut liquid, &row, clock.tick(16.));
        }
        let before = liquid.surface().energy();
        assert!(before > 0.);
        // Let the push die, then drop: the splash is a new, larger disturbance in the slot.
        row.dragged = None;
        assert!(step(&mut liquid, &row, clock.tick(16.)));
        let mut peak = 0f32;
        for _ in 0..30 {
            step(&mut liquid, &row, clock.tick(16.));
            peak = peak.max(liquid.surface().height(214.).abs());
        }
        assert!(peak > 0.3, "the drop splashes at the last place ({peak})");
        settle(&mut liquid, &row, &mut clock, 60., 5.);
        assert!(!liquid.active());
    }

    #[test]
    fn at_the_highest_amount_an_icon_stays_in_its_room_and_does_not_overturn() {
        for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
            let (mut liquid, mut row, mut clock) = primed(kind, 8);
            liquid.retune(kind, AMOUNT_MAX, kind.params());
            for k in 0..240 {
                row.pointer = Some(240. + 200. * ((k as f32) * 0.3).sin());
                if k == 100 {
                    row.keys.push("late".into());
                    row.waves.push(1.);
                }
                step(&mut liquid, &row, clock.tick(1000. / 60.));
                for c in row.centers() {
                    let read = liquid.reading(c, SIZE, 20.);
                    assert!(
                        read.lift <= 20. + 1e-3,
                        "{kind:?}: lift {} out of its room",
                        read.lift
                    );
                    assert!(read.lift.is_finite() && read.tilt_deg.is_finite());
                    assert!(
                        read.tilt_deg.abs() <= TILT_CEILING_DEG + 1e-3,
                        "{kind:?}: tilt {}",
                        read.tilt_deg
                    );
                    assert!(liquid.reading(c, SIZE, 0.).lift <= 0., "{kind:?}: no room");
                }
            }
        }
    }

    #[test]
    fn what_an_icon_reads_stays_within_its_bounds() {
        let (mut liquid, mut row, mut clock) = primed(DockLiquid::Mercury, 8);
        // A hard thrash: sweeping back and forth, waves jumping, items arriving.
        for k in 0..240 {
            row.pointer = Some(240. + 200. * ((k as f32) * 0.3).sin());
            row.waves[(k / 7) % 8] = 1. + ((k % 5) as f32) / 4.;
            if k == 100 {
                row.keys.push("late".into());
                row.waves.push(1.);
            }
            step(&mut liquid, &row, clock.tick(1000. / 60.));
            for c in row.centers() {
                let read = liquid.reading(c, SIZE, 5.);
                assert!(read.lift >= -2. && read.lift <= 5., "lift {}", read.lift);
                assert!(read.tilt_deg.abs() <= 6. + 1e-3, "tilt {}", read.tilt_deg);
                let none = liquid.reading(c, SIZE, 0.);
                assert!(none.lift <= 0., "no room: no lift ({})", none.lift);
            }
        }
    }

    #[test]
    fn the_rhythm_of_the_screen_does_not_change_the_water() {
        // The same sweep and the same landing at 30, 60 and 144 Hz end in the same water.
        let run = |hz: f64| {
            let (mut liquid, mut row, mut clock) = primed(DockLiquid::Water, 8);
            let frames_per_s = hz;
            let total = (0.5 * frames_per_s) as usize;
            for k in 0..total {
                row.pointer = Some(40. + 300. * (k as f32 / total as f32));
                if k == total / 2 {
                    row.keys.push("new".into());
                    row.waves.push(1.);
                }
                step(&mut liquid, &row, clock.tick(1000. / hz));
            }
            row.pointer = None;
            let mut seen = Vec::new();
            for _ in 0..(0.5 * hz) as usize {
                step(&mut liquid, &row, clock.tick(1000. / hz));
            }
            for x in [90., 210., 330., 450.] {
                seen.push(liquid.surface().height(x));
            }
            seen
        };
        let (a, b, c) = (run(60.), run(144.), run(30.));
        for i in 0..a.len() {
            assert!(
                (a[i] - b[i]).abs() < 0.5,
                "60/144 at {i}: {} vs {}",
                a[i],
                b[i]
            );
            assert!(
                (a[i] - c[i]).abs() < 0.6,
                "60/30 at {i}: {} vs {}",
                a[i],
                c[i]
            );
        }
    }

    #[test]
    fn a_long_stall_steps_one_frame_not_the_stall() {
        let mut liquid = Liquid::new(DockLiquid::Water);
        let start = Instant::now();
        assert!((liquid.begin(start) - 1. / 60.).abs() < 1e-6);
        assert!((liquid.begin(start + Duration::from_millis(10)) - 0.01).abs() < 1e-4);
        assert!((liquid.begin(start + Duration::from_millis(110)) - 0.05).abs() < 1e-6);
        assert!((liquid.begin(start + Duration::from_secs(30)) - 1. / 60.).abs() < 1e-6);
    }

    #[test]
    fn the_surface_is_laid_again_only_when_the_content_leaves_it() {
        let mut liquid = Liquid::new(DockLiquid::Water);
        liquid.fit(400.);
        let length = liquid.length;
        assert!(length >= 400.);
        // Growing within the room, shrinking a little: the same surface.
        for content in [405., 410., 415., 390., 340.] {
            liquid.fit(content);
            assert_eq!(liquid.length, length, "{content}");
        }
        liquid.fit(500.);
        assert!(liquid.length >= 500.);
        liquid.fit(200.);
        assert!(liquid.length < 300.);
    }
}
