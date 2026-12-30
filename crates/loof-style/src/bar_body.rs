//! The liquid body of the Bar: with the Effect Liquid, each capsule of a Bar (the band, a
//! zone that has its own background, or an island) is a body of liquid held by its surface tension
//! ([`crate::body`]), the same body as the Dock's and the popups', with the same
//! character, amount and physics. For now the Bar reads the settings of the Dock (see the host).
//!
//! What disturbs it: the pointer that sweeps along the Bar pushes a bow wave, a click splashes where
//! it lands, a Module that comes in splashes at its place and one that leaves hollows it, and a popup
//! that opens from a Module splashes a little at its anchor. Nothing is magnified.
//!
//! # Frame
//! Capsule-local logical pixels: the resting capsule spans `0..width` by `0..height`, y down, as the
//! Bar lays it out. A disturbance is given by its place along the row (`x`); it acts at the middle
//! of the height.
//!
//! # Bounds
//! A Bar is thin (often 28 to 40 px): the outline goes at most [`BarBody::cap`] px out of or into the
//! resting capsule, a share of the corner radius and of the height, as the popups cap theirs. It
//! never leaves the window: a side with no room around it (a band that fills its window, an edge
//! against the screen) is pinned there and may only come in.
//!
//! # Cost
//! At rest the body is not stepped and nothing is drawn of it: the Bar is exactly what it was.

use std::time::Instant;

use crate::body::{Body, BodyParams, Capsule, Coupling};
use crate::liquid::{AMOUNT_MAX, held_highlights};
use crate::popup_body::PopupLiquid;

/// Every constant of the Bar's body. Velocities given as heights are that height times the
/// pulsation of the liquid, as on the Dock ([`crate::dock_body::Tuning`]); widths are shares of the
/// height of the capsule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Spacing of the ring and size of the cells, px, for a capsule of up to `cells` cells: a
    /// larger one gets coarser cells, so that a frame costs about the same whatever its width.
    pub spacing: f32,
    pub cells: f32,
    /// Pointer sweep: px/s of kick per px the pointer moves, and the width of the bow wave. A
    /// pointer that jumps further than `sweep_step_max` px in a frame is not a sweep.
    pub sweep: f32,
    pub sweep_width: f32,
    pub sweep_step_max: f32,
    /// A click: the swing of the outline and the dip of the thickness where it lands, px.
    pub tap: f32,
    pub tap_depth: f32,
    pub tap_width: f32,
    /// A Module that comes in: the same, where it opens.
    pub arrival: f32,
    pub arrival_depth: f32,
    pub arrival_width: f32,
    /// A Module that leaves: the hollow of the outline and of the thickness, px (instant).
    pub hollow: f32,
    pub hollow_depth: f32,
    pub hollow_width: f32,
    /// A popup that opens from a Module: a small splash at its anchor.
    pub splash: f32,
    pub splash_depth: f32,
    pub splash_width: f32,
    /// The bound of the outline: `cap_radius` of the largest corner radius, held within
    /// `cap_range` px, and never more than `cap_side` of the height.
    pub cap_radius: f32,
    pub cap_range: (f32, f32),
    pub cap_side: f32,
    /// Below these (px, and px/s) the motion no longer shows: the body is put at rest. The Dock's.
    pub rest_px: f32,
    pub rest_speed: f32,
    /// A frame further than `dt_max` from the last steps that far; one further than `resume_gap`
    /// steps one 60 Hz frame. The Dock's.
    pub dt_max: f32,
    pub resume_gap: f32,
    /// The optics of the slab for the glass, the Dock's: shift per unit of slope (px), bend per px of
    /// depth, light caught by the slopes. The most it shifts what is seen is the bound of the outline.
    pub optics: [f32; 3],
}

impl Tuning {
    pub const DEFAULT: Self = Self {
        spacing: 4.,
        cells: 11_000.,
        sweep: 2.,
        sweep_width: 0.6,
        sweep_step_max: 60.,
        tap: 1.5,
        tap_depth: 10.,
        tap_width: 0.5,
        arrival: 2.,
        arrival_depth: 14.,
        arrival_width: 0.6,
        hollow: 1.5,
        hollow_depth: 3.,
        hollow_width: 0.6,
        splash: 0.8,
        splash_depth: 6.,
        splash_width: 0.4,
        cap_radius: 0.5,
        cap_range: (1.5, 4.),
        cap_side: 0.1,
        rest_px: 0.08,
        rest_speed: 1.5,
        dt_max: 0.05,
        resume_gap: 0.25,
        optics: [40., 0.03, 2.5],
    };
}

impl Default for Tuning {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The liquid body of one capsule of the Bar.
#[derive(Debug)]
pub struct BarBody {
    tuning: Tuning,
    amount: f32,
    params: BodyParams,
    highlights: f32,
    /// The pointer's wake ([`PopupLiquid::wake_strength`], [`PopupLiquid::wake_width`]).
    wake: (f32, f32),
    body: Body,
    size: (f32, f32),
    radii: [f32; 4],
    room: [f32; 4],
    cap: f32,
    last: Option<Instant>,
    active: bool,
}

impl BarBody {
    /// The bound of the outline for a capsule of `size` with these corner radii, px.
    pub fn cap(tuning: &Tuning, size: (f32, f32), radii: [f32; 4]) -> f32 {
        let radius = radii.into_iter().fold(0., f32::max);
        let (low, high) = tuning.cap_range;
        (tuning.cap_radius * radius)
            .clamp(low, high)
            .min(tuning.cap_side * size.1.min(size.0))
            .max(0.)
    }

    /// The body of a capsule of `size` with corner radii `radii` (top left, top right, bottom right,
    /// bottom left), `room` px of window around it on each side (left, top, right, bottom). `None`
    /// when the liquid does not move (amount 0) or the capsule is empty.
    pub fn new(
        liquid: &PopupLiquid,
        size: (f32, f32),
        radii: [f32; 4],
        room: [f32; 4],
    ) -> Option<Self> {
        Self::tuned(Tuning::DEFAULT, liquid, size, radii, room)
    }

    /// [`Self::new`] with other constants.
    pub fn tuned(
        tuning: Tuning,
        liquid: &PopupLiquid,
        size: (f32, f32),
        radii: [f32; 4],
        room: [f32; 4],
    ) -> Option<Self> {
        if !(liquid.moves() && size.0 >= 2. && size.1 >= 2.) {
            return None;
        }
        let room = held_room(room);
        let capsule = Capsule::rounded(size.0, size.1, radii);
        let body = Body::new(capsule, spacing(&tuning, size), room).coupled(Coupling::DEFAULT);
        let mut bar = Self {
            tuning,
            amount: 1.,
            params: BodyParams::WATER,
            highlights: 0.,
            wake: (1., 1.),
            body,
            size,
            radii,
            room,
            cap: Self::cap(&tuning, size, radii),
            last: None,
            active: false,
        };
        bar.retune(liquid);
        bar.body.hold_within(bar.cap, room);
        Some(bar)
    }

    /// Changes what the liquid is made of while it stands where it was.
    pub fn retune(&mut self, liquid: &PopupLiquid) {
        self.amount = if liquid.amount.is_finite() {
            liquid.amount.clamp(0., AMOUNT_MAX)
        } else {
            1.
        };
        self.params = liquid.params;
        self.highlights = held_highlights(liquid.highlights);
        self.wake = (
            crate::liquid::held_wake_strength(liquid.wake_strength),
            crate::liquid::held_wake_width(liquid.wake_width),
        );
    }

    /// The capsule as it stands this frame: a Module that opens or a zone that grows changes its
    /// width. The liquid stretches with it; nothing is made again while the size stays close.
    pub fn fit(&mut self, size: (f32, f32), radii: [f32; 4], room: [f32; 4]) {
        let room = held_room(room);
        if size == self.size && radii == self.radii && room == self.room {
            return;
        }
        if size.0 < 2. || size.1 < 2. {
            return;
        }
        self.body
            .reshape(Capsule::rounded(size.0, size.1, radii), room);
        self.size = size;
        self.radii = radii;
        self.room = room;
        self.cap = Self::cap(&self.tuning, size, radii);
        self.body.hold_within(self.cap, room);
    }

    /// Natural pulsation of the liquid, rad/s: a velocity of `height * omega` swings about `height`.
    fn omega(&self) -> f32 {
        self.params.stiffness.max(1.).sqrt()
    }

    /// The middle of the height, where every disturbance acts.
    fn row(&self) -> f32 {
        self.size.1 / 2.
    }

    fn along(&self, x: f32) -> f32 {
        if x.is_finite() {
            x.clamp(0., self.size.0)
        } else {
            self.size.0 / 2.
        }
    }

    /// The pointer moved along the row from `from` to `to` (px of the capsule): a bow wave ahead of
    /// it, a trough behind. False when it is not a sweep (still, or a jump).
    pub fn sweep(&mut self, from: f32, to: f32) -> bool {
        let moved = to - from;
        let t = self.tuning;
        if !moved.is_finite()
            || moved.abs() < 0.05
            || moved.abs() > t.sweep_step_max
            || self.amount <= 0.
            || self.wake.0 <= 0.
        {
            return false;
        }
        let (row, width) = (self.row(), t.sweep_width * self.wake.1 * self.size.1);
        let to = self.along(to);
        self.body.push(
            to,
            row,
            moved,
            0.,
            width,
            t.sweep * self.wake.0 * self.amount,
        );
        self.active = true;
        true
    }

    /// A kick of the outline and the thickness at `x`, `outline` and `depth` px swings.
    fn kick(&mut self, x: f32, outline: f32, depth: f32, width: f32) {
        if self.amount <= 0. {
            return;
        }
        let (w, a, row) = (self.omega(), self.amount, self.row());
        let x = self.along(x);
        self.body
            .impulse(x, row, outline * w * a, -depth * w * a, width * self.size.1);
        self.active = true;
    }

    /// A click lands at `x`.
    pub fn tap(&mut self, x: f32) {
        let t = self.tuning;
        self.kick(x, t.tap, t.tap_depth, t.tap_width);
    }

    /// A Module comes in at `x`.
    pub fn arrive(&mut self, x: f32) {
        let t = self.tuning;
        self.kick(x, t.arrival, t.arrival_depth, t.arrival_width);
    }

    /// A popup opens from the Module at `x`.
    pub fn splash(&mut self, x: f32) {
        let t = self.tuning;
        self.kick(x, t.splash, t.splash_depth, t.splash_width);
    }

    /// A Module leaves from `x`: the hollow its neighbours close over.
    pub fn hollow(&mut self, x: f32) {
        if self.amount <= 0. {
            return;
        }
        let (t, a, row) = (self.tuning, self.amount, self.row());
        let x = self.along(x);
        self.body.displace(
            x,
            row,
            -t.hollow * a,
            -t.hollow_depth * a,
            t.hollow_width * self.size.1,
        );
        self.active = true;
    }

    /// The wind of Windy blows over the capsule this frame, `breath` along its width: it
    /// stirs the liquid where it blows, as the pointer does. Called before [`Self::step`] of the
    /// same frame, at `now`. True when it pushed anything.
    pub fn blow(&mut self, breath: &crate::windy::Breath, now: Instant) -> bool {
        let dt = self.last.map_or(1. / 60., |last| {
            now.saturating_duration_since(last)
                .as_secs_f32()
                .min(self.tuning.dt_max)
        });
        let omega = self.omega();
        let pushed = crate::windy::stir(&mut self.body, breath, omega, self.amount, dt);
        self.active |= pushed;
        pushed
    }

    /// A frame at `now`: a step by the time since the last one, while the liquid moves. True while
    /// it still moves; false at rest, with nothing stepped.
    pub fn step(&mut self, now: Instant) -> bool {
        let t = self.tuning;
        let dt = match self.last {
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
        if !self.active {
            return false;
        }
        self.body.step(dt, &self.params);
        if self.body.settled_within(t.rest_px, t.rest_speed) {
            self.body.calm();
            self.active = false;
        }
        self.active
    }

    /// The liquid still moves: the Bar asks for frames and draws the body.
    pub fn active(&self) -> bool {
        self.active
    }

    pub fn body(&self) -> &Body {
        &self.body
    }

    pub fn body_mut(&mut self) -> &mut Body {
        &mut self.body
    }

    /// The size of the resting capsule, px.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// The bound of the outline, px.
    pub fn bound_px(&self) -> f32 {
        self.cap
    }

    /// How far the outline stands beyond the resting capsule on each side, px: left, top, right,
    /// bottom.
    pub fn reach(&self) -> [f32; 4] {
        self.body.reach()
    }

    /// What the glass makes of the depth: the Dock's optics, the glint scaled by the Highlights, and
    /// the most it shifts what is seen through it, the bound of the outline.
    pub fn optics(&self) -> [f32; 4] {
        let [lens, swell, glint] = self.tuning.optics;
        [lens, swell, glint * self.highlights, self.cap]
    }

    /// The furthest any node stands from the resting capsule, px.
    pub fn peak(&self) -> f32 {
        (0..self.body.nodes().len())
            .map(|i| self.body.deviation(i).abs())
            .fold(0., f32::max)
    }
}

/// The spacing of the ring and the cells for a capsule of `size`: the tuning's, coarser for a
/// capsule of more than `cells` cells.
fn spacing(tuning: &Tuning, size: (f32, f32)) -> f32 {
    let cells = (size.0 * size.1 / tuning.spacing.powi(2)).max(1.);
    tuning.spacing * (cells / tuning.cells).sqrt().max(1.)
}

fn held_room(room: [f32; 4]) -> [f32; 4] {
    room.map(|side| if side.is_finite() { side.max(0.) } else { 0. })
}

#[cfg(test)]
#[path = "bar_body_tests.rs"]
mod tests;
