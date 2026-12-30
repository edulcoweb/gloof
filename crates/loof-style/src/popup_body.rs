//! The liquid body of a popup: with the Effect Liquid on a kind of popup (Flyout, Panel,
//! Overlay), the popup's material is a body of liquid held by its surface tension
//! ([`crate::body`]), the same body the Dock runs, with the same preset, physics and amount.
//!
//! Liquid does not open or close a popup: the Effect Popup motion does ([`crate::popup_motion`]).
//! The body feels that motion as the liquid in a moving glass would: the popup's frame zooms around
//! a pivot and slides, and every change of its velocity is felt by the liquid as the opposite
//! pseudo-force (inertia). The liquid sloshes against the motion: a spring's overshoot rings it, a
//! slide that stops sends it on, a plain fade leaves it still. Where the popup grows from (its
//! trigger), a small splash marks the moment it appears, as if it had appeared inside a drop of
//! water. The same goes on as the popup leaves, until it is hidden.
//!
//! # Frame
//! Body-local logical pixels: the resting surface spans `0..width` by `0..height`, y down, as the
//! popup's surface is laid out before its pose. The pose of the stage ([`Pose`]) puts the point `p`
//! at `pivot + scale (p - pivot) + offset`.
//!
//! # Time
//! The pose is a pure function of the time the motion has run, and the body steps in fixed substeps
//! of 1/240 s ([`Body::step_with`]): the change of the frame's velocity over each substep is applied
//! on that grid of time, so the liquid does the same at 60 Hz and at 240 Hz.
//!
//! # Bounds
//! The outline goes at most [`PopupBody::cap`] px out of or into the resting surface: a share of
//! the popup's corner radius, never more than a small share of its shorter side, so that a large
//! Panel does not wobble like jelly. Outwards it never leaves the popup's window: a side of the
//! surface with no room in the window around it is pinned there (it may only come in).

use crate::DockLiquid;
use crate::body::{Body, BodyParams, Capsule, Coupling};
use crate::fluid::SurfaceParams;
use crate::liquid::{
    AMOUNT_MAX, HIGHLIGHTS_DEFAULT, WAKE_DEFAULT, held_highlights, held_wake_strength,
    held_wake_width,
};
use crate::popup;
use crate::popup_motion::{Pose, PresentationKind};
use crate::resolve::{Style, Token};
use crate::value::Value;

/// What the Effect Liquid makes a kind of popup of: the character, how much of the motion shows,
/// and the physics of the body (the same four settings a Dock's body takes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupLiquid {
    pub character: DockLiquid,
    pub amount: f32,
    pub params: BodyParams,
    /// The share of the glint of the glass that shows, 0 to 1: the light the slopes of the waves
    /// catch (Highlights).
    pub highlights: f32,
    /// How hard the popup's own entrance hits its liquid (Entrance impact): a multiplier of what
    /// the liquid feels of the motion of the surface as it comes in, 0 (nothing) to
    /// [`IMPACT_MAX`]. The pointer and the exit do not read it.
    pub impact: f32,
    /// The wake of the pointer: multipliers of how hard its bow wave pushes and of how
    /// wide it is ([`crate::liquid::held_wake_strength`], [`crate::liquid::held_wake_width`]).
    pub wake_strength: f32,
    pub wake_width: f32,
}

/// The Entrance impact of a liquid popup, see [`PopupLiquid::impact`].
pub const IMPACT_DEFAULT: f32 = 1.;
pub const IMPACT_MAX: f32 = 2.;
/// What an Entrance impact of 1 is worth in the body: the setting is a share of this.
const IMPACT_UNIT: f32 = 2.;

/// `impact` held within 0 to [`IMPACT_MAX`]; anything that is not a number is the default.
pub fn held_impact(impact: f32) -> f32 {
    if impact.is_finite() {
        impact.clamp(0., IMPACT_MAX)
    } else {
        IMPACT_DEFAULT
    }
}

impl PopupLiquid {
    /// The preset of `character`, at `amount`.
    pub fn preset(character: DockLiquid, amount: f32) -> Self {
        let preset = SurfaceParams::of(character);
        let (wake_strength, wake_width) = crate::liquid::preset_wake(character);
        Self {
            character,
            amount,
            params: BodyParams::from_controls(
                preset.stiffness,
                preset.wave_speed(),
                preset.damping,
                preset.smoothing,
            ),
            highlights: HIGHLIGHTS_DEFAULT,
            impact: IMPACT_DEFAULT,
            wake_strength,
            wake_width,
        }
    }

    /// The Effect's settings for `kind` in `style`, or `None` while the Effect is inactive (its
    /// tokens are absent) or does not make that kind of popup liquid. The physics are held within
    /// their bounds.
    pub fn from_style(style: &Style, kind: PresentationKind) -> Option<Self> {
        let ids = popup::liquid();
        let number = |token: Token| match style.get(token.id)? {
            Value::Number(value) if value.is_finite() => Some(value),
            _ => None,
        };
        if number(ids.applies[kind.index()])? < 0.5 {
            return None;
        }
        let character = match style.get(ids.character.id)? {
            Value::DockLiquid(character) => character,
            _ => return None,
        };
        Some(Self {
            character,
            amount: number(ids.amount)?.clamp(0., AMOUNT_MAX),
            params: BodyParams::from_controls(
                number(ids.stiffness)?,
                number(ids.wave_speed)?,
                number(ids.damping)?,
                number(ids.viscosity)?,
            ),
            highlights: held_highlights(number(ids.highlights).unwrap_or(HIGHLIGHTS_DEFAULT)),
            impact: held_impact(number(ids.impact).unwrap_or(IMPACT_DEFAULT)),
            wake_strength: held_wake_strength(number(ids.wake_strength).unwrap_or(WAKE_DEFAULT)),
            wake_width: held_wake_width(number(ids.wake_width).unwrap_or(WAKE_DEFAULT)),
        })
    }

    /// Whether anything moves: an amount of 0 leaves the popup as it always was, with no body.
    pub fn moves(&self) -> bool {
        self.amount.is_finite() && self.amount > 0.
    }
}

/// Every constant of the popup's body. Velocities given as heights are that height times the
/// pulsation of the liquid, as on the Dock ([`crate::dock_body::Tuning`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Spacing of the ring and size of the cells, px: the Dock's, for a popup of up to `cells` cells.
    pub spacing: f32,
    /// The most cells the resting surface is cut into: a larger popup gets coarser cells, so that a
    /// frame costs about the same whatever its size.
    pub cells: f32,
    /// Share of the change of the frame's velocity the outline feels (1: all of it).
    pub inertia: f32,
    /// The same for the depth: px/s of liquid per px/s of change, at the edge of the surface.
    pub inertia_depth: f32,
    /// Share of the speed a surface came in at that its outline keeps as it lands
    /// ([`PopupBody::land`]), and the same for the depth, as `inertia_depth`.
    pub arrival: f32,
    pub arrival_depth: f32,
    /// The splash where the popup grows from: the swing of the outline and the dip of the depth,
    /// px, `splash_width` of the shorter side wide.
    pub splash: f32,
    pub splash_depth: f32,
    pub splash_width: f32,
    /// Pointer sweep, as on the Bar: px/s of kick per px the pointer moves, and the width
    /// of the bow wave, px. A pointer that jumps further than `sweep_step_max` px in a frame is not
    /// a sweep.
    pub sweep: f32,
    pub sweep_width: f32,
    pub sweep_step_max: f32,
    /// The content that moves inside the surface (a list that scrolls, a page that slides):
    /// px/s of kick per px it moves, the narrowest and widest band it drags, px, and the most it is
    /// felt to move in one frame, px (a longer jump drags as far as that), and how long one move is
    /// spread over, s: a list that jumps a whole row at a notch would otherwise hit the liquid with
    /// a jolt, whose wave rocks between the top and bottom edges of a low popup in long crests.
    pub stir: f32,
    pub stir_width: (f32, f32),
    pub stir_step_max: f32,
    pub stir_spread: f32,
    /// The bound of the outline: `cap_radius` of the largest corner radius, held within
    /// `cap_range` px, and never more than `cap_side` of the shorter side.
    pub cap_radius: f32,
    pub cap_range: (f32, f32),
    pub cap_side: f32,
    /// What a window leaves around the surface beyond the bound, px.
    pub margin_extra: f32,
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
        inertia: 0.09,
        inertia_depth: 0.01,
        arrival: 0.3,
        arrival_depth: 0.03,
        splash: 0.2,
        // Deep enough for its ring to be seen through: what is behind the glass, and the content
        // laid on it, ripple from where the popup grows from. The outline does not feel it.
        splash_depth: 10.,
        splash_width: 0.3,
        sweep: 2.,
        sweep_width: 26.,
        sweep_step_max: 80.,
        stir: 0.6,
        stir_width: (26., 90.),
        stir_step_max: 60.,
        stir_spread: 0.12,
        cap_radius: 0.5,
        cap_range: (2., 6.),
        cap_side: 0.025,
        margin_extra: 2.,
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

/// The frame's velocity over a substep: how fast it zooms (1/s) and slides (px/s).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Velocity {
    zoom: f32,
    slide: (f32, f32),
}

impl Velocity {
    /// From the pose at the start of a substep to the pose at its end, `h` s later.
    fn between(from: &Pose, to: &Pose, h: f32) -> Self {
        Self {
            zoom: (to.scale - from.scale) / h,
            slide: (
                (to.offset.0 - from.offset.0) / h,
                (to.offset.1 - from.offset.1) / h,
            ),
        }
    }

    fn still(&self) -> bool {
        self.zoom.abs() < 1e-4 && self.slide.0.abs() < 1e-3 && self.slide.1.abs() < 1e-3
    }
}

/// The liquid body of one popup, from the moment it appears until it is hidden.
#[derive(Debug)]
pub struct PopupBody {
    tuning: Tuning,
    amount: f32,
    params: BodyParams,
    highlights: f32,
    body: Body,
    size: (f32, f32),
    room: [f32; 4],
    cap: f32,
    pivot: (f32, f32),
    /// Substeps run since the motion (entrance or exit) began, and the clock of the last frame.
    ticks: u64,
    last: Option<f32>,
    /// The frame's velocity over the last substep: what the next one's change is measured from.
    velocity: Option<Velocity>,
    /// How hard the entrance hits the liquid ([`PopupLiquid::impact`]), and how hard the frame's
    /// motion pulls on it now: that impact through the entrance, 1 from the exit on.
    impact: f32,
    pull: f32,
    /// The pointer's wake ([`PopupLiquid::wake_strength`], [`PopupLiquid::wake_width`]).
    wake: (f32, f32),
    /// The moves of the content not yet given to the liquid ([`Self::stir`]).
    stirs: Vec<Stir>,
    active: bool,
}

/// A move of the content that the liquid feels over [`Tuning::stir_spread`].
#[derive(Clone, Copy, Debug)]
struct Stir {
    at: (f32, f32),
    /// What is left to push, px.
    delta: (f32, f32),
    width: f32,
    /// What is left of its spread, s.
    left: f32,
}

/// The most moves of the content waiting at once: older ones are pushed at once.
const STIRS_MAX: usize = 8;

impl PopupBody {
    /// The bound of the outline for a surface of `size` with these corner radii, px (see
    /// [`Tuning`]).
    pub fn cap(tuning: &Tuning, size: (f32, f32), radii: [f32; 4]) -> f32 {
        let radius = radii.into_iter().fold(0., f32::max);
        let (low, high) = tuning.cap_range;
        (tuning.cap_radius * radius)
            .clamp(low, high)
            .min(tuning.cap_side * size.0.min(size.1))
            .max(0.)
    }

    /// The room a popup's window leaves around its surface for the body, on each side, px: the
    /// bound of the outline and a little more, in whole pixels.
    pub fn window_margin(tuning: &Tuning, size: (f32, f32), radii: [f32; 4]) -> f32 {
        (Self::cap(tuning, size, radii) + tuning.margin_extra).ceil()
    }

    /// The body of a surface of `size` with corner radii `radii` (top left, top right, bottom right,
    /// bottom left), `room` px of window around it on each side (left, top, right, bottom). `None`
    /// when the liquid does not move (amount 0) or the surface is empty.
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
        let room = room.map(|side| if side.is_finite() { side.max(0.) } else { 0. });
        let cells = (size.0 * size.1 / tuning.spacing.powi(2)).max(1.);
        let spacing = tuning.spacing * (cells / tuning.cells).sqrt().max(1.);
        let capsule = Capsule::rounded(size.0, size.1, radii);
        let body = Body::new(capsule, spacing, room).coupled(Coupling::DEFAULT);
        let mut popup = Self {
            tuning,
            amount: liquid.amount.clamp(0., AMOUNT_MAX),
            params: liquid.params,
            highlights: held_highlights(liquid.highlights),
            body,
            size: (capsule.width, capsule.height),
            room,
            cap: Self::cap(&tuning, size, radii),
            pivot: (size.0 / 2., size.1 / 2.),
            ticks: 0,
            last: None,
            velocity: None,
            impact: held_impact(liquid.impact) * IMPACT_UNIT,
            pull: 1.,
            wake: (
                held_wake_strength(liquid.wake_strength),
                held_wake_width(liquid.wake_width),
            ),
            stirs: Vec::new(),
            active: false,
        };
        popup.bound();
        Some(popup)
    }

    /// The limits of every node: the bound in and out, and outwards never out of the window (a
    /// pixel short of it). A side with no room is pinned: it may only come in.
    fn bound(&mut self) {
        self.body.hold_within(self.cap, self.room);
    }

    /// The surface as it stands this frame: the Launcher's card grows and shrinks with what it
    /// holds. The liquid stretches with it and keeps its motion. Left at the size the popup opened
    /// at, its old wall crossed the larger surface as a straight band.
    pub fn fit(&mut self, size: (f32, f32), radii: [f32; 4], room: [f32; 4]) {
        if !(size.0 >= 2. && size.1 >= 2.) {
            return;
        }
        let capsule = Capsule::rounded(size.0, size.1, radii);
        let room = room.map(|side| if side.is_finite() { side.max(0.) } else { 0. });
        if capsule == self.body.capsule() && room == self.room {
            return;
        }
        let was = std::mem::replace(&mut self.size, (capsule.width, capsule.height));
        self.pivot = (
            self.pivot.0 * self.size.0 / was.0,
            self.pivot.1 * self.size.1 / was.1,
        );
        self.room = room;
        self.cap = Self::cap(&self.tuning, size, radii);
        self.body.reshape(capsule, room);
        self.bound();
    }

    /// The motion begins (the entrance): the frame zooms around `pivot` (px of the surface) and
    /// starts from `first`. Where it grows from splashes, as much as it grows: a popup that only
    /// fades in does not splash.
    ///
    /// The liquid stood still before the surface was there: it feels the frame start moving, the
    /// whole of its first speed, then each change of it, all of it scaled by the Entrance impact.
    pub fn enter(&mut self, pivot: (f32, f32), first: Pose) {
        let gain = self.impact;
        self.pull = gain;
        self.pivot = pivot;
        self.ticks = 0;
        self.last = None;
        self.velocity = Some(Velocity::default());
        let grow =
            ((1. - first.scale).abs() / 0.08 + first.offset.0.hypot(first.offset.1) / 32.).min(1.5);
        if grow <= 0. || self.amount <= 0. {
            return;
        }
        let (t, omega, a) = (self.tuning, self.omega(), self.amount);
        let (x, y) = (
            pivot.0.clamp(0., self.size.0),
            pivot.1.clamp(0., self.size.1),
        );
        self.body.impulse(
            x,
            y,
            t.splash * omega * a * grow * gain,
            -t.splash_depth * omega * a * grow * gain,
            t.splash_width * self.size.0.min(self.size.1),
        );
        self.active = true;
    }

    /// The surface lands whole after an entrance the liquid was not drawn through (a warp
    /// played by the glass): `velocity_at(x, y)` is the speed the point of the surface at (`x`,
    /// `y`) came in at, px/s. The surface stops and the liquid goes on: its outline swings out
    /// where the surface was heading, and the depth piles up there. Scaled by the amount and the
    /// Entrance impact, like everything the entrance does to the liquid.
    pub fn land(&mut self, velocity_at: impl Fn(f32, f32) -> (f32, f32)) {
        self.pull = self.impact;
        self.ticks = 0;
        self.last = None;
        self.velocity = None;
        let gain = self.amount * self.impact;
        if gain <= 0. {
            return;
        }
        let t = self.tuning;
        let centre = (self.size.0 / 2., self.size.1 / 2.);
        let half = (0.5 * self.size.0.min(self.size.1)).max(1.);
        let held = |(x, y): (f32, f32)| {
            if x.is_finite() && y.is_finite() {
                (x, y)
            } else {
                (0., 0.)
            }
        };
        self.body.kick_ring(|node| {
            let (vx, vy) = held(velocity_at(node.x, node.y));
            t.arrival * gain * (vx * node.nx + vy * node.ny)
        });
        self.body.kick_field(|x, y| {
            let (vx, vy) = held(velocity_at(x, y));
            t.arrival_depth * gain * (vx * (x - centre.0) + vy * (y - centre.1)) / half
        });
        self.active = true;
    }

    /// The popup leaves: its exit motion starts, from the velocity the frame had. The liquid goes on
    /// from where it stood.
    pub fn leave(&mut self, pivot: (f32, f32)) {
        self.pull = 1.;
        self.pivot = pivot;
        self.ticks = 0;
        self.last = None;
    }

    /// The pointer moved over the surface from `from` to `to` (px of the surface): a bow wave
    /// ahead of it, a trough behind, wherever it goes. False when it is not a sweep (still, a jump,
    /// or outside the surface).
    pub fn sweep(&mut self, from: (f32, f32), to: (f32, f32)) -> bool {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let moved = dx.hypot(dy);
        let t = self.tuning;
        let inside = |(x, y): (f32, f32)| {
            (0. ..=self.size.0).contains(&x) && (0. ..=self.size.1).contains(&y)
        };
        if !moved.is_finite()
            || moved < 0.05
            || moved > t.sweep_step_max
            || self.amount <= 0.
            || !inside(from)
            || !inside(to)
        {
            return false;
        }
        let (strength, width) = self.wake;
        if strength <= 0. {
            return false;
        }
        self.body.push(
            to.0,
            to.1,
            dx,
            dy,
            t.sweep_width * width,
            t.sweep * strength * self.amount,
        );
        self.active = true;
        true
    }

    /// The content laid in the surface moved by `delta` px under `at` (px of the surface), over a
    /// band `span` px wide: a list that scrolls, a page that slides. The liquid it lies on is
    /// dragged along, whatever the pointer does. False when nothing moved or `at` is outside the
    /// surface.
    pub fn stir(&mut self, at: (f32, f32), delta: (f32, f32), span: f32) -> bool {
        let t = self.tuning;
        let moved = delta.0.hypot(delta.1);
        let inside = (0. ..=self.size.0).contains(&at.0) && (0. ..=self.size.1).contains(&at.1);
        if !moved.is_finite() || moved < 0.05 || self.amount <= 0. || !inside {
            return false;
        }
        let held = moved.min(t.stir_step_max) / moved;
        let (low, high) = t.stir_width;
        let width = if span.is_finite() {
            (0.5 * span).clamp(low, high)
        } else {
            low
        };
        if self.stirs.len() >= STIRS_MAX {
            let oldest = self.stirs.remove(0);
            self.push_stir(&oldest, 1.);
        }
        self.stirs.push(Stir {
            at,
            delta: (delta.0 * held, delta.1 * held),
            width,
            left: t.stir_spread.max(0.),
        });
        self.active = true;
        true
    }

    /// Gives the liquid what the moves of the content left to push for a frame of `dt` s: each
    /// its share of the time left of its spread.
    fn spread_stirs(&mut self, dt: f32) {
        let mut stirs = std::mem::take(&mut self.stirs);
        for stir in &mut stirs {
            let share = if stir.left <= dt { 1. } else { dt / stir.left };
            self.push_stir(stir, share);
            stir.delta = (stir.delta.0 * (1. - share), stir.delta.1 * (1. - share));
            stir.left = (stir.left - dt).max(0.);
        }
        stirs.retain(|stir| stir.left > 0.);
        self.stirs = stirs;
    }

    /// Pushes `share` of what `stir` has left.
    fn push_stir(&mut self, stir: &Stir, share: f32) {
        self.body.push(
            stir.at.0,
            stir.at.1,
            stir.delta.0 * share,
            stir.delta.1 * share,
            stir.width,
            self.tuning.stir * self.amount,
        );
    }

    /// Natural pulsation of the liquid, rad/s.
    fn omega(&self) -> f32 {
        self.params.stiffness.max(1.).sqrt()
    }

    /// Advances to `clock` s after the motion began, `pose_at(t)` being the pose of the frame `t` s
    /// after it began. True while the liquid still moves, or the frame does.
    pub fn advance(&mut self, clock: f32, pose_at: impl Fn(f32) -> Pose) -> bool {
        let t = self.tuning;
        let dt = match self.last {
            Some(last) => {
                let gap = (clock - last).max(0.);
                if gap > t.resume_gap {
                    1. / 60.
                } else {
                    gap.min(t.dt_max)
                }
            }
            None => clock.clamp(0., t.dt_max),
        };
        self.last = Some(clock);
        self.spread_stirs(dt);
        let h = Body::SUBSTEP;
        // Nothing moves and the frame stands still: nothing to step. The grid of time keeps up
        // with the clock, so that a motion that starts later is met on it.
        let now = self.ticks as f32 * h;
        let still = Velocity::between(&pose_at(now), &pose_at(now + h), h).still()
            && self.velocity.is_none_or(|velocity| velocity.still());
        if !self.active && still {
            self.ticks = self.ticks.max((clock / h) as u64);
            self.velocity = Some(Velocity::default());
            return false;
        }
        let (pivot, amount, inertia, depth) = (
            self.pivot,
            self.amount,
            t.inertia * self.pull,
            t.inertia_depth * self.pull,
        );
        let centre = (self.size.0 / 2., self.size.1 / 2.);
        let half = 0.5 * self.size.0.min(self.size.1);
        let (ticks, velocity) = (&mut self.ticks, &mut self.velocity);
        self.body.step_with(dt, &self.params, |body| {
            let at = *ticks as f32 * h;
            let now = Velocity::between(&pose_at(at), &pose_at(at + h), h);
            let before = velocity.replace(now).unwrap_or(now);
            *ticks += 1;
            let change = Velocity {
                zoom: now.zoom - before.zoom,
                slide: (now.slide.0 - before.slide.0, now.slide.1 - before.slide.1),
            };
            if change.still() {
                return;
            }
            // The change of the frame's velocity at a point of the surface: the liquid there keeps
            // its own, so relative to the frame it gains the opposite.
            let felt = |x: f32, y: f32| {
                (
                    -(change.zoom * (x - pivot.0) + change.slide.0),
                    -(change.zoom * (y - pivot.1) + change.slide.1),
                )
            };
            body.kick_ring(|node| {
                let (fx, fy) = felt(node.x, node.y);
                inertia * amount * (fx * node.nx + fy * node.ny)
            });
            // The liquid piles up on the side the pseudo-force pushes it to.
            body.kick_field(|x, y| {
                let (fx, fy) = felt(x, y);
                depth * amount * (fx * (x - centre.0) + fy * (y - centre.1)) / half
            });
        });
        if self.stirs.is_empty() && self.body.settled_within(t.rest_px, t.rest_speed) {
            self.body.calm();
            self.active = false;
        } else {
            self.active = true;
        }
        let moving = !self.velocity.is_none_or(|velocity| velocity.still());
        self.active || moving
    }

    /// The wind of Windy blows over the surface for a frame of `dt` s, `breath` along its
    /// long side: it stirs the liquid where it blows. Called before [`Self::advance`] of the same
    /// frame. True when it pushed anything.
    pub fn blow(&mut self, breath: &crate::windy::Breath, dt: f32) -> bool {
        let dt = dt.min(self.tuning.dt_max);
        let omega = self.omega();
        let pushed = crate::windy::stir(&mut self.body, breath, omega, self.amount, dt);
        self.active |= pushed;
        pushed
    }

    /// The size of the surface, px.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// The liquid still moves: the popup asks for frames.
    pub fn active(&self) -> bool {
        self.active
    }

    pub fn body(&self) -> &Body {
        &self.body
    }

    pub fn body_mut(&mut self) -> &mut Body {
        &mut self.body
    }

    /// The bound of the outline, px.
    pub fn bound_px(&self) -> f32 {
        self.cap
    }

    /// The room of the window around the surface the body was made with, px: left, top, right,
    /// bottom.
    pub fn room(&self) -> [f32; 4] {
        self.room
    }

    /// How far the outline stands beyond the resting surface on each side, px: left, top, right,
    /// bottom.
    pub fn reach(&self) -> [f32; 4] {
        self.body.reach()
    }

    /// What the glass makes of the depth: the Dock's optics, and the most it shifts what is seen
    /// through it, the bound of the outline.
    pub fn optics(&self) -> [f32; 4] {
        let [lens, swell, glint] = self.tuning.optics;
        [lens, swell, glint * self.highlights, self.cap]
    }

    /// The furthest any node stands from the resting surface, px.
    pub fn peak(&self) -> f32 {
        (0..self.body.nodes().len())
            .map(|i| self.body.deviation(i).abs())
            .fold(0., f32::max)
    }
}

#[cfg(test)]
#[path = "popup_body_tests.rs"]
mod tests;
