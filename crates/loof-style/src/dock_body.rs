//! The liquid body of the Dock: the capsule of the applications is a body of liquid held by
//! its surface tension ([`crate::body`]), in place of the one-edge liquid.
//!
//! The Dock lays its magnification hill as it always did, following the pointer directly: the hill
//! is the rest shape of the top of the ring, and the liquid is the disturbance on top of it (the
//! outline does not lag the hill, `Coupling::carry` is 0). What disturbs it is what disturbed the
//! one-edge liquid: the pointer sweeping the row pushes a bow wave, an item whose wave rises or
//! falls kicks the liquid under it, an item that lands splashes, one that leaves leaves a hollow,
//! a dragged item pushes then splashes in its slot. The icons and the Module buttons float on the
//! thickness ([`Body::float`]).
//!
//! # Frame
//! Everything is in the frame where the edge of the capsule away from the screen is the top: `x`
//! along the row from the start of the capsule, `y` from that edge towards the screen. The Dock
//! turns it to the screen with the edge it stands on.
//!
//! # Bounds
//! The icons are obstacles: over an icon the outline may not come lower than its top, and the
//! sides and the bottom may not come in over the row. Either way, the outline goes at most a share
//! of an icon's size off its rest shape (the hill of the magnification moves, it is not reshaped),
//! never out of the window, and the side on the screen edge at most [`Tuning::screen_out`]
//! px. The `amount` of the Effect scales every disturbance, so it
//! scales what is seen, within these bounds.

use crate::DockLiquid;
use crate::body::{Body, BodyParams, Capsule, Coupling, Node};
use crate::liquid::{AMOUNT_MAX, Frame, Mark, Reading};
use std::time::Instant;

/// Every constant of the disturbances, of the bounds and of what the icons read. Heights are in
/// px; a velocity given as a height is that height times the pulsation of the liquid, so that a
/// stiffer liquid gets a harder kick for the same swing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Spacing of the nodes of the ring and size of the cells of the thickness, px.
    pub spacing: f32,
    /// Pointer sweep: px/s of kick per px the pointer moves, and the width of the bow wave in
    /// item strides. A pointer that jumps further than `push_step_max` in a frame is not a sweep.
    pub push: f32,
    pub push_width: f32,
    pub push_step_max: f32,
    /// Wave kick: the swing of the outline and of the thickness under an item as its wave goes
    /// from 1 to 2, px, spread over `kick_width` item sizes.
    pub kick: f32,
    pub kick_width: f32,
    /// An item that lands: the swing of the outline and the dip of the thickness where it falls,
    /// px, `landing_width` strides wide.
    pub landing: f32,
    pub landing_thickness: f32,
    pub landing_width: f32,
    /// An item that leaves: the hollow of the outline and of the thickness, px.
    pub trough: f32,
    pub trough_thickness: f32,
    pub trough_width: f32,
    /// A dragged item dropped in its slot.
    pub drop: f32,
    pub drop_thickness: f32,
    pub drop_width: f32,
    /// The most the outline goes either side of its rest shape, as a share of an item's size: the
    /// liquid moves the magnification hill, it does not reshape it.
    pub out_share: f32,
    /// The most the side on the screen edge goes out, px.
    pub screen_out: f32,
    /// The least room kept between the outline and an icon, px.
    pub clearance: f32,
    /// What an icon reads: the most it is lifted and sunk, as shares of its size, and tilted
    /// (degrees, opened by the amount up to `tilt_ceiling_deg`).
    pub lift_max: f32,
    pub lift_min: f32,
    pub tilt_max_deg: f32,
    pub tilt_ceiling_deg: f32,
    /// Below these (px, and px/s) the motion no longer shows: the body is put at rest and the
    /// Dock asks for no frame.
    pub rest_px: f32,
    pub rest_speed: f32,
    /// A frame further than `dt_max` from the last one steps that far; one further than
    /// `resume_gap` is a frame after a rest and steps one 60 Hz frame.
    pub dt_max: f32,
    pub resume_gap: f32,
    /// More items added or removed than this at once is a new list, not arrivals.
    pub events_max: usize,
    /// The optics of the slab for the glass: shift per unit of thickness slope (px), bend added per
    /// px of thickness, light caught by the slopes.
    pub optics: [f32; 3],
    /// The most the slab shifts what is seen through it, as a share of an item's size.
    pub lens_max: f32,
}

impl Tuning {
    pub const DEFAULT: Self = Self {
        spacing: 4.,
        push: 3.,
        push_width: 0.6,
        push_step_max: 60.,
        kick: 0.8,
        kick_width: 0.6,
        landing: 3.5,
        landing_thickness: 26.,
        landing_width: 0.6,
        trough: 3.,
        trough_thickness: 4.,
        trough_width: 0.7,
        drop: 4.,
        drop_thickness: 20.,
        drop_width: 0.6,
        out_share: 0.22,
        screen_out: 3.,
        clearance: 1.,
        lift_max: 0.16,
        lift_min: 0.05,
        tilt_max_deg: 6.,
        tilt_ceiling_deg: 18.,
        rest_px: 0.08,
        rest_speed: 1.5,
        dt_max: 0.05,
        resume_gap: 0.25,
        events_max: 4,
        optics: [40., 0.03, 2.5],
        lens_max: 0.25,
    };
}

impl Default for Tuning {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How the capsule stands this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// The resting capsule; its corners in the frame of this module (top left, top right, bottom
    /// right, bottom left).
    pub capsule: Capsule,
    /// Room in the window beyond each side of the capsule: left, top (away from the screen),
    /// right, bottom (the screen edge), px.
    pub room: [f32; 4],
    /// The middle of the row across the capsule, px from its top.
    pub row: f32,
    /// Size of an item at rest, and the distance between two, px.
    pub size: f32,
    pub stride: f32,
}

/// An item of the row as it is drawn this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Item {
    /// Its centre along the row and half its size, px.
    pub x: f32,
    pub half: f32,
    /// How far its top stands above the top of the resting capsule, px (negative: below it).
    pub top: f32,
}

/// The share of the thickness each character gives the icons, so that the three read about as
/// strong as one another (measured on a landing, see the tests).
fn share(kind: DockLiquid) -> f32 {
    match kind {
        DockLiquid::Water => 1.,
        DockLiquid::Honey => 2.,
        DockLiquid::Mercury => 0.7,
    }
}

/// How far up a corner (the outward normal's share upwards) its nodes take the whole raise.
const EASED: f32 = 0.5;

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// How far `node` stands from its rest place along its normal on the outline raised by the hill
/// `rest`: the resting capsule with its top edge lifted by the hill, its sides going
/// straight up to it, its top corners kept, as the glass and the plain capsule draw it. A node of
/// a top corner moves onto the side or the lifted top it faces rather than out along its normal,
/// so that the sides and the top make one outline; near the middle of a side it eases back to its
/// resting arc. The nodes of the bottom half do not move.
fn raised(node: &Node, capsule: &Capsule, rest: &impl Fn(f32) -> f32) -> f32 {
    if node.ny >= 0. {
        return 0.;
    }
    let [left, right] = [capsule.radii[0], capsule.radii[1]];
    let width = capsule.width;
    let inside = |t: f32| {
        let (x, y) = (node.x + t * node.nx, node.y + t * node.ny);
        (0. ..=width).contains(&x)
            && y >= corner_drop(x, left) + corner_drop(width - x, right) - rest(x).max(0.)
    };
    // Out along the normal a pixel at a time to the first step outside, then halved down to
    // a hundredth of it.
    let (mut low, mut high) = (0., 1.);
    while inside(high) {
        low = high;
        high += 1.;
        if high > capsule.height + width {
            break;
        }
    }
    for _ in 0..7 {
        let middle = 0.5 * (low + high);
        if inside(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    // Near the middle of a side the raise fades out: a corner that went straight up to the top
    // would meet the resting arc below in a kink, a break in the light of the glass there.
    low * smoothstep(-node.ny / EASED)
}

/// The least displacement between `from` and `rest` along the normal of `node` that keeps it
/// `clearance` px off every item as drawn: `from` when it is already clear, `rest` when even the rest
/// shape is not.
fn clear_of(node: &Node, items: &[Item], clearance: f32, from: f32, rest: f32) -> f32 {
    let over = |t: f32| {
        let (x, y) = (node.x + t * node.nx, node.y + t * node.ny);
        items.iter().any(|item| {
            (x - item.x).abs() < item.half + clearance
                && y > -item.top - clearance
                && y < 2. * item.half - item.top
        })
    };
    if !over(from) {
        return from;
    }
    if over(rest) {
        return rest;
    }
    let (mut low, mut high) = (from, rest);
    for _ in 0..10 {
        let middle = 0.5 * (low + high);
        if over(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

/// How far a corner of `radius` brings the top edge down `reach` px from its end.
fn corner_drop(reach: f32, radius: f32) -> f32 {
    if radius <= 0. || reach >= radius {
        return 0.;
    }
    radius - (radius * radius - (radius - reach).powi(2)).max(0.).sqrt()
}

/// The room margins the grid of a body is made with: the room of the window, rounded up to 8 px so
/// that a window that changes a little keeps its body, and no more than 4 sizes of an item.
fn margins(shape: &Shape) -> [f32; 4] {
    shape
        .room
        .map(|room| ((room.clamp(0., 4. * shape.size.max(8.)) / 8.).ceil() * 8.).max(8.))
}

/// The liquid body of one Dock.
#[derive(Debug)]
pub struct DockBody {
    tuning: Tuning,
    kind: DockLiquid,
    amount: f32,
    params: BodyParams,
    /// The share of the glint of the glass that shows (0 to 1).
    highlights: f32,
    body: Option<Body>,
    shape: Option<Shape>,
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
    readings: Vec<Reading>,
}

impl DockBody {
    /// The body the Effect describes: `kind` for how strongly the icons read it, `params` for its
    /// physics, every disturbance `amount` times as strong.
    pub fn configured(kind: DockLiquid, amount: f32, params: BodyParams) -> Self {
        let mut body = Self {
            tuning: Tuning::DEFAULT,
            kind,
            amount: 1.,
            params: BodyParams::WATER,
            highlights: crate::liquid::HIGHLIGHTS_DEFAULT,
            body: None,
            shape: None,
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
        };
        body.retune(kind, amount, params);
        body
    }

    /// Changes what the liquid is made of while it stands where it was: a change in Settings does
    /// not make it jump. Anything that is not a number takes its neutral value.
    pub fn retune(&mut self, kind: DockLiquid, amount: f32, params: BodyParams) {
        self.kind = kind;
        self.amount = if amount.is_finite() {
            amount.clamp(0., AMOUNT_MAX)
        } else {
            1.
        };
        self.params = BodyParams::from_controls(
            params.stiffness,
            params.wave_speed(),
            params.damping,
            params.viscosity,
        );
    }

    /// Sets the light the slopes of the waves catch (0 to 1) while the liquid stands where it was:
    /// only the glint of [`Self::optics`] changes, never the water.
    pub fn set_highlights(&mut self, highlights: f32) {
        self.highlights = crate::liquid::held_highlights(highlights);
    }

    /// The share of the glint that shows.
    pub fn highlights(&self) -> f32 {
        self.highlights
    }

    /// The optics of the slab for the glass: those of [`Tuning::optics`], the glint (the light of
    /// the slopes) scaled by the highlights. The shift and the bend do not change.
    pub fn optics(&self) -> [f32; 3] {
        let [lens, swell, glint] = self.tuning.optics;
        [lens, swell, glint * self.highlights]
    }

    /// What the liquid is made of: its character, the amount and the physics.
    pub fn made_of(&self) -> (DockLiquid, f32, BodyParams) {
        (self.kind, self.amount, self.params)
    }

    pub fn tuning(&self) -> &Tuning {
        &self.tuning
    }

    /// The liquid still moves: the Dock asks for frames.
    pub fn active(&self) -> bool {
        self.active
    }

    /// The body, once the Dock has given it a shape.
    pub fn body(&self) -> Option<&Body> {
        self.body.as_ref()
    }

    pub fn body_mut(&mut self) -> Option<&mut Body> {
        self.body.as_mut()
    }

    /// The shape of the last frame.
    pub fn shape(&self) -> Option<&Shape> {
        self.shape.as_ref()
    }

    /// Reads the clock of a frame: the time since the last one, kept within what a step can take.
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

    /// Natural pulsation of the liquid, rad/s: a velocity of `height * omega` swings about `height`.
    fn omega(&self) -> f32 {
        self.params.stiffness.max(1.).sqrt()
    }

    /// The row across the capsule, px from its top.
    fn row(&self) -> f32 {
        self.shape.map_or(0., |shape| shape.row)
    }

    /// The wind of Windy blows over the row this frame, `breath` along it: it stirs the
    /// liquid where it blows, as the pointer does. Called between [`Self::begin`] and
    /// [`Self::frame`] of the same frame; nothing before the body has a shape. True when it pushed
    /// anything.
    pub fn blow(&mut self, breath: &crate::windy::Breath) -> bool {
        let (w, a, dt) = (self.omega(), self.amount, self.dt);
        let Some(body) = &mut self.body else {
            return false;
        };
        let pushed = crate::windy::stir(body, breath, w, a, dt);
        self.active |= pushed;
        pushed
    }

    /// A Module came or went: it splashes or hollows the liquid at its place at the next frame.
    pub fn mark(&mut self, flat: usize, entered: bool) {
        if self.marks.len() < self.tuning.events_max {
            self.marks.push(Mark { flat, entered });
        }
    }

    pub fn marked(&self) -> bool {
        !self.marks.is_empty()
    }

    pub fn take_mark(&mut self) -> Option<Mark> {
        (!self.marks.is_empty()).then(|| self.marks.remove(0))
    }

    /// Something lands at `x`: a splash of the outline and a dip of the thickness.
    pub fn land(&mut self, x: f32, stride: f32) {
        let (t, w, a, row) = (self.tuning, self.omega(), self.amount, self.row());
        if let Some(body) = &mut self.body {
            body.impulse(
                x,
                row,
                t.landing * w * a,
                -t.landing_thickness * w * a,
                t.landing_width * stride,
            );
            self.active |= a > 0.;
        }
    }

    /// Something left at `x`: the hollow its neighbours close over.
    pub fn leave(&mut self, x: f32, stride: f32) {
        let (t, a, row) = (self.tuning, self.amount, self.row());
        if let Some(body) = &mut self.body {
            body.displace(
                x,
                row,
                -t.trough * a,
                -t.trough_thickness * a,
                t.trough_width * stride,
            );
            self.active |= a > 0.;
        }
    }

    /// A dragged item dropped at `x`.
    pub fn drop_at(&mut self, x: f32, stride: f32) {
        let (t, w, a, row) = (self.tuning, self.omega(), self.amount, self.row());
        if let Some(body) = &mut self.body {
            body.impulse(
                x,
                row,
                t.drop * w * a,
                -t.drop_thickness * w * a,
                t.drop_width * stride,
            );
            self.active |= a > 0.;
        }
    }

    /// The row as it stands this frame: the body takes `shape` and the hill `rest` (its height at a
    /// place along the row) as the rest shape of its top, the items as obstacles, the disturbances
    /// of what changed since the last frame, then a step by the time [`Self::begin`] measured.
    /// `f.centers`, `f.pointer` and `f.dragged` are places along the row of this module's frame.
    /// True while the liquid still moves; false at rest, with nothing stepped.
    pub fn frame<'a, K, W>(
        &mut self,
        f: Frame<'a, K, W>,
        shape: Shape,
        rest: impl Fn(f32) -> f32,
        items: &[Item],
    ) -> bool
    where
        K: Fn(usize) -> &'a str,
        W: Fn(usize) -> f32,
    {
        let t = self.tuning;
        let grow = margins(&shape);
        match &mut self.body {
            Some(body) => {
                body.reshape(shape.capsule, grow);
            }
            None => {
                self.body = Some(Body::new(shape.capsule, t.spacing, grow).coupled(Coupling {
                    carry: 0.,
                    ..Coupling::DEFAULT
                }));
            }
        }
        self.shape = Some(shape);
        let body = self.body.as_mut().expect("the body was just made");
        let capsule = shape.capsule;
        body.set_rest(|node| raised(node, &capsule, &rest));
        Self::bound(body, &shape, items, &t);
        let mut disturbed = self.arrivals(&f);
        disturbed |= self.sweeps(&f);
        disturbed |= self.kicks(&f);
        disturbed |= self.drags(&f);
        let body = self.body.as_mut().expect("the body was just made");
        if self.active || disturbed {
            body.step(self.dt, &self.params);
            if body.settled_within(t.rest_px, t.rest_speed) {
                body.calm();
                self.active = false;
            } else {
                self.active = true;
            }
        } else {
            // Still: the outline is the rest shape, whatever it became.
            body.calm();
        }
        self.centers.clear();
        self.centers
            .extend_from_slice(&f.centers[..f.count.min(f.centers.len())]);
        self.waves.clear();
        self.waves.extend((0..f.count).map(&f.wave));
        self.pointer = f.pointer;
        self.dragged = f.dragged;
        self.active
    }

    /// The limits of every node this frame. Over an item the top may not come lower than its top
    /// (and a clearance), the other sides may not come in over the row; either way the outline goes
    /// at most a share of an item's size off its rest shape, and never out of the window, the side
    /// on the screen edge a few pixels at most. The rest shape always lies within the limits.
    fn bound(body: &mut Body, shape: &Shape, items: &[Item], t: &Tuning) {
        let out = t.out_share * shape.size;
        let row = (shape.row - 0.5 * shape.size, shape.row + 0.5 * shape.size);
        // The row from the start of its first item to the end of its last.
        let span = items.iter().fold((f32::MAX, f32::MIN), |(lo, hi), item| {
            (lo.min(item.x - item.half), hi.max(item.x + item.half))
        });
        let room = shape.room;
        for i in 0..body.nodes().len() {
            let (node, rest) = (body.nodes()[i], body.rest(i));
            // The deepest a new body lets the node go: a corner never folds.
            let (deepest, _) = body.room(i);
            // Inwards: the top may not come lower than the top of an item under it; the other
            // sides may not come in over the row.
            let obstacle = if node.ny < -0.5 {
                items
                    .iter()
                    .filter(|item| (node.x - item.x).abs() < item.half + t.clearance)
                    .map(|item| item.top + t.clearance)
                    .fold(f32::MIN, f32::max)
            } else if span.0 <= span.1 {
                let dx = (span.0 - node.x).max(node.x - span.1).max(0.);
                let dy = (row.0 - node.y).max(node.y - row.1).max(0.);
                -(dx.hypot(dy) - t.clearance).max(0.)
            } else {
                f32::MIN
            };
            let mut lo = deepest.max(obstacle).max(rest - out).min(rest);
            if node.ny < 0. {
                // Nor may a node of the top half come in over an item as it is drawn, magnified:
                // a corner that the hill raised beside an icon would cut it.
                lo = clear_of(&node, items, t.clearance, lo, rest);
            }
            // Outwards: never out of the window (a pixel short of it), a share of an item beyond
            // the rest shape, and a few pixels on the screen edge.
            let mut window = f32::MAX;
            for (component, low, high) in [(node.nx, room[0], room[2]), (node.ny, room[1], room[3])]
            {
                if component > 1e-3 {
                    window = window.min(high / component);
                } else if component < -1e-3 {
                    window = window.min(low / -component);
                }
            }
            let window = (window - 1.).max(0.);
            let mut hi = (rest + out).min(window);
            if node.ny > 0.3 {
                hi = hi.min(t.screen_out);
            }
            // The rest shape is always allowed, so that the body can come to rest on it.
            body.set_limit(i, lo, hi.max(rest));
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
        self.waves.clear();
        self.waves.extend((0..f.count).map(&f.wave));
        disturbed && self.amount > 0.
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
        self.push(from, to, f.stride)
    }

    /// Something moved along the row from `from` to `to`: a bow wave in the liquid and on the walls
    /// it reaches.
    fn push(&mut self, from: f32, to: f32, stride: f32) -> bool {
        let moved = to - from;
        let t = self.tuning;
        if moved.abs() < 0.05 || moved.abs() > t.push_step_max || self.amount <= 0. {
            return false;
        }
        let (row, amount) = (self.row(), self.amount);
        let Some(body) = &mut self.body else {
            return false;
        };
        body.push(to, row, moved, 0., t.push_width * stride, t.push * amount);
        true
    }

    /// The liquid under an item rises as its wave rises and falls as it falls.
    fn kicks<'a, K, W>(&mut self, f: &Frame<'a, K, W>) -> bool
    where
        K: Fn(usize) -> &'a str,
        W: Fn(usize) -> f32,
    {
        if self.waves.len() != f.count || self.amount <= 0. {
            return false;
        }
        let (t, w, a, row) = (self.tuning, self.omega(), self.amount, self.row());
        let Some(body) = &mut self.body else {
            return false;
        };
        let mut disturbed = false;
        for at in 0..f.count {
            let change = (f.wave)(at) - self.waves[at];
            if change.abs() < 1e-3 {
                continue;
            }
            let Some(x) = f.centers.get(at) else {
                continue;
            };
            let kick = t.kick * w * a * change;
            body.impulse(*x, row, kick, kick, t.kick_width * f.size);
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
            (Some(from), Some(to)) => self.push(from, to, f.stride),
            (Some(at), None) => {
                self.drop_at(at, f.stride);
                self.amount > 0.
            }
            _ => false,
        }
    }

    /// Reads the thickness once for each of `count` items, `place(at)` being its centre along the
    /// row, its size and the room it has to rise: the icons then take their [`Self::floating`]
    /// from this frame's reading, with nothing computed at paint.
    pub fn sample(&mut self, count: usize, place: impl Fn(usize) -> Option<(f32, f32, f32)>) {
        self.readings.clear();
        if !self.active {
            return;
        }
        for at in 0..count {
            let read = place(at).map_or_else(Reading::default, |(x, size, room)| {
                self.reading(x, size, room)
            });
            self.readings.push(read);
        }
    }

    /// What item `at` reads at this frame: nothing at rest.
    pub fn floating(&self, at: usize) -> Reading {
        self.readings.get(at).copied().unwrap_or_default()
    }

    /// What an icon of `size` px centred at `x` along the row reads from the thickness, `room`
    /// being how far it may rise before it leaves the window. Bounded by shares of its size, so
    /// that the loudest amount never throws an icon about.
    pub fn reading(&self, x: f32, size: f32, room: f32) -> Reading {
        let (Some(body), true) = (&self.body, self.active) else {
            return Reading::default();
        };
        let t = &self.tuning;
        let reach = self.amount.max(1.);
        let tilt_max = (t.tilt_max_deg * reach).min(t.tilt_ceiling_deg);
        let read = body.float(x, self.row(), size, std::f32::consts::FRAC_PI_2);
        let share = share(self.kind);
        Reading {
            lift: (read.lift * share)
                .clamp(-t.lift_min * size, (t.lift_max * size).min(room.max(0.))),
            tilt_deg: (read.tilt.to_degrees() * share).clamp(-tilt_max, tilt_max),
        }
    }

    /// How far the outline stands beyond the resting capsule on each side, px: left, top, right,
    /// bottom. Nothing beyond: 0.
    pub fn reach(&self) -> [f32; 4] {
        self.body.as_ref().map_or([0.; 4], Body::reach)
    }

    /// The largest shift the slab gives what is seen through it this frame, px (the optics of
    /// [`Tuning::optics`], before the bound of [`Tuning::lens_max`]).
    pub fn lens_peak(&mut self, scratch: &mut Vec<f32>) -> f32 {
        let lens = self.tuning.optics[0];
        let Some(body) = &mut self.body else {
            return 0.;
        };
        body.thickness_into(scratch);
        let (cols, rows, _, cell) = body.grid();
        let wet = body.wet();
        let mut most = 0f32;
        for r in 1..rows.saturating_sub(1) {
            for c in 1..cols.saturating_sub(1) {
                if !wet[r * cols + c] {
                    continue;
                }
                let at = |c: usize, r: usize| scratch[r * cols + c];
                let g = (
                    (at(c + 1, r) - at(c - 1, r)) / (2. * cell),
                    (at(c, r + 1) - at(c, r - 1)) / (2. * cell),
                );
                most = most.max(lens * g.0.hypot(g.1));
            }
        }
        most
    }
}

#[cfg(test)]
#[path = "dock_body_tests.rs"]
mod tests;
