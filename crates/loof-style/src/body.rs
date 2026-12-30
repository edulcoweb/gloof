//! A liquid body for a glass capsule (a spike): the whole outline moves, and the thickness of
//! the liquid inside it carries waves, so what is seen through the glass contracts and relaxes as
//! they pass. Pure f32 maths with no dependency (the glass bench includes this file by `#[path]`).
//!
//! # Coordinates
//! Body-local pixels: the resting capsule spans `0..width` by `0..height`, y down. Its outline is the
//! rounded box of [`Capsule`], walked by arc length `s` from the left end of the top side, clockwise
//! on the screen (top, top right corner, right, bottom right, bottom, bottom left, left, top left).
//!
//! # The outline: a closed ring
//! Nodes every `spacing` px along the perimeter, straight parts and corners alike. Node `i` is moved
//! by `d_i` px along its outward normal. `d_i = rest_i + e_i`: the rest shape (the magnification
//! hill, for one) plus a deviation `e_i` with velocity `v_i`, which obeys the equation of
//! [`crate::fluid::Surface`] on a periodic domain:
//!
//! ```text
//! a_i = -stiffness * e_i + tension / ds^2 * (e_i-1 - 2 e_i + e_i+1) - damping * v_i
//!       + viscosity / ds^2 * (v_i-1 - 2 v_i + v_i+1)
//! ```
//!
//! - Volume: the enclosed area stays the area of the rest shape. After each substep the free nodes
//!   are shifted together by the one amount that puts the area back (Newton on the exact area of a
//!   normal offset, `sum ds (d + curvature d^2 / 2)`), and their mean outward velocity is removed.
//!   This is the pressure of an incompressible liquid, which acts at once and equally on the whole
//!   outline: a dent on one side pushes the rest of the outline out, a bump draws it in.
//! - The rest shape may move (the hill follows the pointer): a change of its speed is felt by the
//!   outline as an acceleration (`carry` of it), so the outline lags, then overshoots, as a mass
//!   pushed by the icons would.
//! - Limits: each node has a lowest and a highest displacement (an icon the liquid cannot pass, the
//!   edge of the screen or of the window). A node at its limit stops there, its velocity into the
//!   limit is lost, and the area is put back by the free nodes only.
//!
//! # The thickness: a 2D field
//! A grid of `spacing` px cells covers the capsule and the room it may grow into. Each wet cell (its
//! centre inside the current outline) holds a thickness `h` (px, deviation from the resting slab)
//! with velocity `w`, under the same equation in 2D (five-point Laplacian). Walls reflect: a missing
//! or dry neighbour reads as the cell itself. Cells become wet or dry as the outline moves, once a
//! frame. The outline drives the thickness (continuity): a wall moving out by `delta` px from its rest
//! shape thins the liquid along it by `draw * delta`, spread over a layer three cells deep, so every
//! ripple of the outline sends a wave inwards. The rest shape itself (the hill) does not draw: it is
//! liquid added on purpose, not liquid moved. The thickness
//! does not push the outline back: a pressure of the thickness on the walls, added naively to this
//! second-order field, pumped energy in at low damping (it needs a first-order, shallow-water
//! formulation to be conservative). A moving body ([`Body::push`]) and a splash
//! ([`Body::impulse`]) act on both parts at once instead.
//!
//! # Time
//! Fixed substeps of 1/240 s with an accumulator, so the result does not depend on the frame rate.
//! Each substep is split into as many equal inner steps as the parameters need to be stable (wave
//! speed, viscosity, stiffness: semi-implicit Euler is stable for the shortest ripple when
//! `h^2 K <= 0.8 (4 - 2 h G)`, `K` and `G` its stiffness and damping). The same parameters, held
//! within [`bounds`], always give the same number of inner steps, whatever the frame rate.

use std::f32::consts::FRAC_PI_2;

/// Physical character of the body: the four parameters of [`crate::fluid::SurfaceParams`], shared
/// by the outline and the thickness so that one setting shapes both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyParams {
    /// Pull to the rest shape, 1/s^2.
    pub stiffness: f32,
    /// Neighbour coupling = wave speed squared, (px/s)^2.
    pub tension: f32,
    /// Velocity loss, 1/s.
    pub damping: f32,
    /// Extra loss of short ripples, px^2/s.
    pub viscosity: f32,
}

impl BodyParams {
    /// The water of the one-edge liquid: waves at 380 px/s, calm in about a second.
    pub const WATER: Self = Self {
        stiffness: 280.,
        tension: 144_400.,
        damping: 7.,
        viscosity: 300.,
    };
    /// Overdamped: slow, at most one overshoot.
    pub const HONEY: Self = Self {
        stiffness: 120.,
        tension: 40_000.,
        damping: 30.,
        viscosity: 1_500.,
    };
    /// Stiff and fast: tight, quick, many small ripples.
    pub const MERCURY: Self = Self {
        stiffness: 2_400.,
        tension: 640_000.,
        damping: 6.,
        viscosity: 100.,
    };

    /// The speed of the waves, px/s.
    pub fn wave_speed(&self) -> f32 {
        self.tension.max(0.).sqrt()
    }

    /// The parameters a person sets, each held within [`bounds`]; anything that is not a number
    /// takes the water's value.
    pub fn from_controls(stiffness: f32, wave_speed: f32, damping: f32, viscosity: f32) -> Self {
        let held = |value: f32, (low, high): (f32, f32), fallback: f32| {
            if value.is_finite() {
                value.clamp(low, high)
            } else {
                fallback
            }
        };
        let speed = held(wave_speed, bounds::WAVE_SPEED, Self::WATER.wave_speed());
        Self {
            stiffness: held(stiffness, bounds::STIFFNESS, Self::WATER.stiffness),
            tension: speed * speed,
            damping: held(damping, bounds::DAMPING, Self::WATER.damping),
            viscosity: held(viscosity, bounds::VISCOSITY, Self::WATER.viscosity),
        }
    }

    /// The same parameters held within [`bounds`] (what `step` runs).
    fn held(&self) -> Self {
        Self::from_controls(
            self.stiffness,
            self.wave_speed(),
            self.damping,
            self.viscosity,
        )
    }
}

/// The bounds of the settings, the same as the one-edge liquid's.
pub mod bounds {
    /// Pull to the rest shape, 1/s^2.
    pub const STIFFNESS: (f32, f32) = (20., 6_000.);
    /// Wave speed, px/s.
    pub const WAVE_SPEED: (f32, f32) = (50., 1_200.);
    /// Velocity loss, 1/s.
    pub const DAMPING: (f32, f32) = (1., 60.);
    /// Viscosity, px^2/s.
    pub const VISCOSITY: (f32, f32) = (0., 3_000.);
}

/// How the outline, its rest shape and the thickness are tied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coupling {
    /// Share of the acceleration of the rest shape the outline does not follow at once: 1, it lags
    /// and overshoots as a mass would; 0, it follows the rest shape exactly.
    pub carry: f32,
    /// How much the liquid at a wall thins when the wall moves out by one pixel, px per px.
    pub draw: f32,
}

impl Coupling {
    pub const DEFAULT: Self = Self {
        carry: 1.,
        draw: 0.08,
    };
}

/// The resting capsule: a rounded box with its own radius at each corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub width: f32,
    pub height: f32,
    /// Corner radii: top left, top right, bottom right, bottom left.
    pub radii: [f32; 4],
}

/// A point of the resting outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    /// Arc length from the left end of the top side, clockwise on the screen, px.
    pub s: f32,
    pub x: f32,
    pub y: f32,
    /// Outward normal.
    pub nx: f32,
    pub ny: f32,
    /// 1 / radius on a corner, 0 on a side.
    pub curvature: f32,
}

impl Capsule {
    /// A capsule at least 2 px each way, with one radius at its four corners.
    pub fn new(width: f32, height: f32, radius: f32) -> Self {
        Self::rounded(width, height, [radius; 4])
    }

    /// A capsule at least 2 px each way, each corner radius between 0.5 px and half its short side
    /// (the bounds the glass shader puts on them too).
    pub fn rounded(width: f32, height: f32, radii: [f32; 4]) -> Self {
        let (width, height) = (width.max(2.), height.max(2.));
        let most = 0.5 * width.min(height);
        Self {
            width,
            height,
            radii: radii.map(|r| {
                if r.is_finite() {
                    r.clamp(0.5, most)
                } else {
                    0.5
                }
            }),
        }
    }

    /// Lengths of the eight parts of the outline in the order it is walked: the top side, the top
    /// right arc, the right side, the bottom right arc, the bottom side, the bottom left arc, the
    /// left side and the top left arc.
    pub fn parts(&self) -> [f32; 8] {
        let [tl, tr, br, bl] = self.radii;
        let (w, h) = (self.width, self.height);
        [
            (w - tl - tr).max(0.),
            FRAC_PI_2 * tr,
            (h - tr - br).max(0.),
            FRAC_PI_2 * br,
            (w - br - bl).max(0.),
            FRAC_PI_2 * bl,
            (h - bl - tl).max(0.),
            FRAC_PI_2 * tl,
        ]
    }

    /// Where each of the eight parts starts along the outline.
    pub fn starts(&self) -> [f32; 8] {
        let parts = self.parts();
        let mut starts = [0.; 8];
        for k in 1..8 {
            starts[k] = starts[k - 1] + parts[k - 1];
        }
        starts
    }

    pub fn perimeter(&self) -> f32 {
        self.parts().iter().sum()
    }

    /// The part of the outline arc length `s` is on, and how far along it (0 to 1).
    fn part_at(&self, s: f32) -> (usize, f32) {
        let parts = self.parts();
        let mut t = s.rem_euclid(self.perimeter());
        for (k, length) in parts.iter().enumerate() {
            if t < *length || k == 7 {
                return (
                    k,
                    if *length > 0. {
                        (t / length).min(1.)
                    } else {
                        0.
                    },
                );
            }
            t -= length;
        }
        (7, 1.)
    }

    /// The arc length on `self` of the point that stands as far along the same part of `other`
    /// as `s` does there: sides stretch with the capsule, corners keep their place.
    fn carried(&self, other: &Capsule, s: f32) -> f32 {
        let (k, along) = other.part_at(s);
        self.starts()[k] + along * self.parts()[k]
    }

    /// The point of the outline at arc length `s` (any value: the outline is closed).
    pub fn node(&self, s: f32) -> Node {
        let (w, h) = (self.width, self.height);
        let [tl, tr, br, bl] = self.radii;
        let p = self.parts();
        let s = s.rem_euclid(self.perimeter());
        let side = |x: f32, y: f32, nx: f32, ny: f32| Node {
            s,
            x,
            y,
            nx,
            ny,
            curvature: 0.,
        };
        let corner = |cx: f32, cy: f32, r: f32, nx: f32, ny: f32| Node {
            s,
            x: cx + r * nx,
            y: cy + r * ny,
            nx,
            ny,
            curvature: 1. / r,
        };
        let mut t = s;
        if t < p[0] {
            return side(tl + t, 0., 0., -1.);
        }
        t -= p[0];
        if t < p[1] {
            let (sin, cos) = (t / tr).sin_cos();
            return corner(w - tr, tr, tr, sin, -cos);
        }
        t -= p[1];
        if t < p[2] {
            return side(w, tr + t, 1., 0.);
        }
        t -= p[2];
        if t < p[3] {
            let (sin, cos) = (t / br).sin_cos();
            return corner(w - br, h - br, br, cos, sin);
        }
        t -= p[3];
        if t < p[4] {
            return side(w - br - t, h, 0., 1.);
        }
        t -= p[4];
        if t < p[5] {
            let (sin, cos) = (t / bl).sin_cos();
            return corner(bl, h - bl, bl, -sin, cos);
        }
        t -= p[5];
        if t < p[6] {
            return side(0., h - bl - t, -1., 0.);
        }
        t -= p[6];
        let (sin, cos) = (t / tl).min(FRAC_PI_2).sin_cos();
        corner(tl, tl, tl, -cos, -sin)
    }

    /// The arc length of the point of the outline nearest to (`x`, `y`), and the signed distance to
    /// the outline (negative inside). Each quarter of the box takes the radius of its corner. The
    /// shader computes the same.
    pub fn nearest(&self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = (self.width, self.height);
        let [tl, tr, br, bl] = self.radii;
        let p = self.parts();
        let start = self.starts();
        let (px, py) = (x - w * 0.5, y - h * 0.5);
        let r = match (px > 0., py > 0.) {
            (true, true) => br,
            (true, false) => tr,
            (false, true) => bl,
            (false, false) => tl,
        };
        let (qx, qy) = (px.abs() - (w * 0.5 - r), py.abs() - (h * 0.5 - r));
        if qx > 0. && qy > 0. {
            let angle = qy.atan2(qx);
            let s = match (px > 0., py > 0.) {
                (true, false) => start[1] + (FRAC_PI_2 - angle) * tr,
                (true, true) => start[3] + angle * br,
                (false, true) => start[5] + (FRAC_PI_2 - angle) * bl,
                (false, false) => start[7] + angle * tl,
            };
            return (s, qx.hypot(qy) - r);
        }
        if qx > qy {
            let s = if px > 0. {
                start[2] + (y - tr).clamp(0., p[2])
            } else {
                start[6] + (h - bl - y).clamp(0., p[6])
            };
            return (s, qx - r);
        }
        let s = if py > 0. {
            start[4] + (w - br - x).clamp(0., p[4])
        } else {
            (x - tl).clamp(0., p[0])
        };
        (s, qy - r)
    }
}

/// Fixed substep, s.
const SUBSTEP: f32 = 1. / 240.;
/// Most substeps per `step` call (a long stall drops the rest instead of spiralling).
const MAX_SUBSTEPS: usize = 64;
/// Most inner steps per substep.
const MAX_INNER: usize = 64;

/// Number of inner steps a substep needs for the shortest ripple of the ring (node spacing `ds`)
/// and of the field (cell `cell`) to be stable under `p`.
fn inner_steps(p: &BodyParams, ds: f32, cell: f32) -> usize {
    let stable = |h: f32, stiff: f32, loss: f32| {
        h * loss < 1.6 && h * h * stiff <= 0.8 * (4. - 2. * h * loss)
    };
    for m in 1..=MAX_INNER {
        let h = SUBSTEP / m as f32;
        let ring = stable(
            h,
            p.stiffness + 4. * p.tension / (ds * ds),
            p.damping + 4. * p.viscosity / (ds * ds),
        );
        let field = stable(
            h,
            p.stiffness + 8. * p.tension / (cell * cell),
            p.damping + 8. * p.viscosity / (cell * cell),
        );
        if ring && field {
            return m;
        }
    }
    MAX_INNER
}

fn gauss(distance: f32, width: f32) -> f32 {
    let s = width.max(0.5);
    (-0.5 * (distance / s) * (distance / s)).exp()
}

/// The thickness grid.
#[derive(Clone, Debug)]
struct Grid {
    cols: usize,
    rows: usize,
    cell: f32,
    /// Body-local position of the top left corner of the first cell.
    origin: [f32; 2],
    h: Vec<f32>,
    w: Vec<f32>,
    acc: Vec<f32>,
    wet: Vec<bool>,
    /// The cell is in the layer along the walls that the outline draws, and its share of it.
    near: Vec<bool>,
    share: Vec<f32>,
    /// Arc length of the nearest point of the resting outline, and the signed distance to it.
    s: Vec<f32>,
    sd: Vec<f32>,
    /// The deviation of the outline a cell of the layer last saw, px.
    seen: Vec<f32>,
    /// Kept between frames so that a frame allocates nothing: the next wet cells, the cells whose
    /// thickness [`Body::thickness_into`] knows, and a copy of the field while it is resampled.
    wet_next: Vec<bool>,
    known: Vec<bool>,
    known_next: Vec<bool>,
    copy: Vec<f32>,
    /// How deep inside the current outline each cell is, px (negative outside).
    depth: Vec<f32>,
    /// The columns and rows that hold a wet cell: first column, end column, first row, end row.
    span: [usize; 4],
}

impl Grid {
    fn center(&self, col: usize, row: usize) -> (f32, f32) {
        (
            self.origin[0] + (col as f32 + 0.5) * self.cell,
            self.origin[1] + (row as f32 + 0.5) * self.cell,
        )
    }

    /// Bilinear thickness at a body-local point; dry cells read 0.
    fn sample(&self, x: f32, y: f32) -> f32 {
        bilinear(&self.h, self.cols, self.rows, self.origin, self.cell, x, y)
    }
}

/// Bilinear read of `values` (a grid of `cols` x `rows` cells of `cell` px, its first corner at
/// `origin`) at a body-local point, the edge cells beyond the grid.
fn bilinear(
    values: &[f32],
    cols: usize,
    rows: usize,
    origin: [f32; 2],
    cell: f32,
    x: f32,
    y: f32,
) -> f32 {
    let u = ((x - origin[0]) / cell - 0.5).clamp(0., (cols - 1) as f32);
    let v = ((y - origin[1]) / cell - 0.5).clamp(0., (rows - 1) as f32);
    let (c0, r0) = ((u as usize).min(cols - 2), (v as usize).min(rows - 2));
    let (fu, fv) = (u - c0 as f32, v - r0 as f32);
    let at = |c: usize, r: usize| values[r * cols + c];
    let top = at(c0, r0) * (1. - fu) + at(c0 + 1, r0) * fu;
    let bottom = at(c0, r0 + 1) * (1. - fu) + at(c0 + 1, r0 + 1) * fu;
    top * (1. - fv) + bottom * fv
}

/// Where a point of a capsule of size `from` stands in a capsule of size `to`, along one axis: the
/// inside stretches, what is beyond either end keeps its distance to that end.
fn stretched(x: f32, from: f32, to: f32) -> f32 {
    if x <= 0. {
        x
    } else if x >= from {
        to + (x - from)
    } else {
        x * to / from.max(1e-3)
    }
}

/// What a floating item reads from the thickness under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Float {
    /// Mean thickness under the footprint, px (up is positive).
    pub lift: f32,
    /// Tilt, radians, positive when the liquid thickens towards +x, within `max_tilt`.
    pub tilt: f32,
}

/// The liquid body of a capsule: its outline ring and its thickness field.
#[derive(Clone, Debug)]
pub struct Body {
    capsule: Capsule,
    ds: f32,
    nodes: Vec<Node>,
    e: Vec<f32>,
    v: Vec<f32>,
    acc: Vec<f32>,
    rest: Vec<f32>,
    rest_before: Vec<f32>,
    rest_speed: Vec<f32>,
    lo: Vec<f32>,
    hi: Vec<f32>,
    free: Vec<bool>,
    margins: [f32; 4],
    /// The spacing asked for, px: the ring keeps its nodes while their spacing stays near it.
    asked: f32,
    /// A copy of the ring (deviation, velocity, rest, rest before) while it is resampled.
    ring_copy: Vec<f32>,
    primed: bool,
    grid: Grid,
    accumulator: f32,
    last: BodyParams,
    coupling: Coupling,
}

/// The motion of a body as it was, read back by [`Body::take_motion`].
struct Source<'a> {
    capsule: Capsule,
    ds: f32,
    e: &'a [f32],
    v: &'a [f32],
    rest: &'a [f32],
    rest_before: &'a [f32],
    cols: usize,
    rows: usize,
    origin: [f32; 2],
    cell: f32,
    h: &'a [f32],
    w: &'a [f32],
}

/// How much a capsule may grow before its grid is made again, as a share of its size.
const HEADROOM: f32 = 0.25;
/// The ring keeps its nodes while their spacing stays within these shares of the one asked for.
const SPACING_KEPT: (f32, f32) = (0.75, 1.34);

impl Body {
    /// A body at rest in `capsule`, with ring nodes and thickness cells about `spacing` px apart
    /// (at least 1), and room for the outline to grow `margins` px beyond the capsule (left, top,
    /// right, bottom): the thickness grid covers it, and the outline never goes past it.
    pub fn new(capsule: Capsule, spacing: f32, margins: [f32; 4]) -> Self {
        let capsule = Capsule::rounded(capsule.width, capsule.height, capsule.radii);
        let spacing = spacing.max(1.);
        let perimeter = capsule.perimeter();
        let count = ((perimeter / spacing).round() as usize).max(16);
        let ds = perimeter / count as f32;
        let nodes: Vec<Node> = (0..count).map(|i| capsule.node(i as f32 * ds)).collect();
        let margins = margins.map(|m| if m.is_finite() { m.max(0.) } else { 0. });
        // The grid also covers a share of the capsule beyond its right and its bottom, so that a
        // capsule that grows a little keeps its grid.
        let headroom = [
            HEADROOM * capsule.width + spacing,
            HEADROOM * capsule.height + spacing,
        ];
        let cell = spacing;
        let cols =
            ((capsule.width + margins[0] + margins[2] + headroom[0]) / cell).ceil() as usize + 1;
        let rows =
            ((capsule.height + margins[1] + margins[3] + headroom[1]) / cell).ceil() as usize + 1;
        let (cols, rows) = (cols.max(2), rows.max(2));
        let total = cols * rows;
        let grid = Grid {
            cols,
            rows,
            cell,
            origin: [-margins[0], -margins[1]],
            h: vec![0.; total],
            w: vec![0.; total],
            acc: vec![0.; total],
            wet: vec![false; total],
            near: vec![false; total],
            share: vec![0.; total],
            s: vec![0.; total],
            sd: vec![0.; total],
            seen: vec![0.; total],
            wet_next: vec![false; total],
            known: vec![false; total],
            known_next: vec![false; total],
            copy: vec![0.; 2 * total],
            depth: vec![0.; total],
            span: [0, cols, 0, rows],
        };
        let mut body = Self {
            capsule,
            ds,
            e: vec![0.; count],
            v: vec![0.; count],
            acc: vec![0.; count],
            rest: vec![0.; count],
            rest_before: vec![0.; count],
            rest_speed: vec![0.; count],
            lo: vec![0.; count],
            hi: vec![0.; count],
            margins,
            asked: spacing,
            ring_copy: vec![0.; 4 * count],
            free: vec![true; count],
            nodes,
            primed: false,
            grid,
            accumulator: 0.,
            last: BodyParams::WATER,
            coupling: Coupling::DEFAULT,
        };
        body.lay_grid();
        for i in 0..count {
            (body.lo[i], body.hi[i]) = body.room(i);
        }
        body.update_wet();
        body
    }

    /// The nearest point of the resting outline and the distance to it, for every cell.
    fn lay_grid(&mut self) {
        let g = &mut self.grid;
        for row in 0..g.rows {
            for col in 0..g.cols {
                let (x, y) = (
                    g.origin[0] + (col as f32 + 0.5) * g.cell,
                    g.origin[1] + (row as f32 + 0.5) * g.cell,
                );
                let (s, sd) = self.capsule.nearest(x, y);
                g.s[row * g.cols + col] = s;
                g.sd[row * g.cols + col] = sd;
            }
        }
    }

    /// Gives the body another resting capsule (the Dock grew or shrank, its corners changed) with
    /// as little change to what moves as can be: each node keeps its place along its side or its
    /// corner, the liquid stretches with the capsule, and the enclosed area is put back. Nothing is
    /// allocated while the nodes keep a spacing near the one asked for and the grid still covers
    /// the capsule; otherwise the body is made again at the new size and takes the motion over.
    /// Returns whether it was made again.
    pub fn reshape(&mut self, capsule: Capsule, margins: [f32; 4]) -> bool {
        let capsule = Capsule::rounded(capsule.width, capsule.height, capsule.radii);
        let margins = margins.map(|m| if m.is_finite() { m.max(0.) } else { 0. });
        if capsule == self.capsule && margins == self.margins {
            return false;
        }
        let ds = capsule.perimeter() / self.nodes.len() as f32;
        let g = &self.grid;
        let covered = [
            g.origin[0] + g.cols as f32 * g.cell,
            g.origin[1] + g.rows as f32 * g.cell,
        ];
        let keeps = margins == self.margins
            && (SPACING_KEPT.0 * self.asked..=SPACING_KEPT.1 * self.asked).contains(&ds)
            && capsule.width + margins[2] + g.cell <= covered[0]
            && capsule.height + margins[3] + g.cell <= covered[1];
        if !keeps {
            let mut body = Body::new(capsule, self.asked, margins);
            body.coupling = self.coupling;
            body.last = self.last;
            body.accumulator = self.accumulator;
            body.primed = self.primed;
            body.adopt(self);
            *self = body;
            return true;
        }
        // In place: the old motion is copied aside, the ring and the grid are laid again, and the
        // motion is read back from the copy.
        let old = self.capsule;
        let n = self.nodes.len();
        let mut ring = std::mem::take(&mut self.ring_copy);
        ring[..n].copy_from_slice(&self.e);
        ring[n..2 * n].copy_from_slice(&self.v);
        ring[2 * n..3 * n].copy_from_slice(&self.rest);
        ring[3 * n..].copy_from_slice(&self.rest_before);
        let total = self.grid.cols * self.grid.rows;
        let mut field = std::mem::take(&mut self.grid.copy);
        field[..total].copy_from_slice(&self.grid.h);
        field[total..].copy_from_slice(&self.grid.w);
        self.capsule = capsule;
        self.ds = ds;
        for i in 0..n {
            self.nodes[i] = capsule.node(i as f32 * ds);
        }
        self.lay_grid();
        let source = Source {
            capsule: old,
            ds: old.perimeter() / n as f32,
            e: &ring[..n],
            v: &ring[n..2 * n],
            rest: &ring[2 * n..3 * n],
            rest_before: &ring[3 * n..],
            cols: self.grid.cols,
            rows: self.grid.rows,
            origin: self.grid.origin,
            cell: self.grid.cell,
            h: &field[..total],
            w: &field[total..],
        };
        self.take_motion(&source);
        self.ring_copy = ring;
        self.grid.copy = field;
        false
    }

    /// Takes the motion of `old`, a body of another size.
    fn adopt(&mut self, old: &Body) {
        let source = Source {
            capsule: old.capsule,
            ds: old.ds,
            e: &old.e,
            v: &old.v,
            rest: &old.rest,
            rest_before: &old.rest_before,
            cols: old.grid.cols,
            rows: old.grid.rows,
            origin: old.grid.origin,
            cell: old.grid.cell,
            h: &old.grid.h,
            w: &old.grid.w,
        };
        self.take_motion(&source);
    }

    /// Reads the ring and the field of `old` back onto this body: each node from the point at the
    /// same place along the same part of the old outline, each cell from the point the stretch of
    /// the capsule brought here. Reading between values only averages them: no energy is added.
    fn take_motion(&mut self, old: &Source) {
        let n_old = old.e.len();
        // The same motion spread over a longer outline or a larger area would hold more energy:
        // a capsule that grows thins it in proportion (one that shrinks keeps it as it is).
        let along = (old.capsule.perimeter() / self.capsule.perimeter())
            .min(1.)
            .sqrt();
        let across = ((old.capsule.width * old.capsule.height)
            / (self.capsule.width * self.capsule.height))
            .min(1.)
            .sqrt();
        let perimeter = old.capsule.perimeter();
        let read = |values: &[f32], s: f32| {
            let u = s.rem_euclid(perimeter) / old.ds;
            let i = (u as usize).min(n_old - 1);
            let f = u - i as f32;
            values[i] * (1. - f) + values[(i + 1) % n_old] * f
        };
        for i in 0..self.nodes.len() {
            let s = old.capsule.carried(&self.capsule, i as f32 * self.ds);
            self.e[i] = along * read(old.e, s);
            self.v[i] = along * read(old.v, s);
            self.rest[i] = read(old.rest, s);
            self.rest_before[i] = read(old.rest_before, s);
            (self.lo[i], self.hi[i]) = self.room(i);
        }
        let (cap, was) = (self.capsule, old.capsule);
        let g = &mut self.grid;
        for row in 0..g.rows {
            for col in 0..g.cols {
                let (x, y) = g.center(col, row);
                let (ox, oy) = (
                    stretched(x, cap.width, was.width),
                    stretched(y, cap.height, was.height),
                );
                let at = row * g.cols + col;
                g.h[at] =
                    across * bilinear(old.h, old.cols, old.rows, old.origin, old.cell, ox, oy);
                g.w[at] =
                    across * bilinear(old.w, old.cols, old.rows, old.origin, old.cell, ox, oy);
            }
        }
        // The cells are wet where the outline now is, a newly covered one still, as in a step; the
        // layer along the walls starts from the outline as it stands, so that the change of size
        // draws no liquid.
        self.fill_wet();
        self.mark_walls();
        for at in 0..self.grid.cols * self.grid.rows {
            if self.grid.near[at] {
                self.grid.seen[at] = self.deviation_at(self.grid.s[at]);
            }
        }
        self.constrain();
    }

    /// The same body with other coupling numbers.
    pub fn coupled(mut self, coupling: Coupling) -> Self {
        self.coupling = coupling;
        self
    }

    pub fn capsule(&self) -> Capsule {
        self.capsule
    }

    /// The nodes of the ring, `spacing()` px apart from `s = 0`.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn spacing(&self) -> f32 {
        self.ds
    }

    /// The rest shape: an outward displacement for each node (the hill on the top side, say). It
    /// may move from frame to frame: the outline feels it at the next `step`.
    pub fn set_rest(&mut self, f: impl Fn(&Node) -> f32) {
        for (rest, node) in self.rest.iter_mut().zip(&self.nodes) {
            *rest = f(node);
        }
    }

    /// The rest shape, placed without motion (the outline does not feel it move).
    pub fn place_rest(&mut self, f: impl Fn(&Node) -> f32) {
        self.set_rest(f);
        self.rest_before.copy_from_slice(&self.rest);
        self.rest_speed.fill(0.);
    }

    /// The lowest and highest outward displacement of each node (an obstacle, a screen edge), given
    /// its index and its resting point; [`Body::room`] is what a new body allows.
    pub fn set_limits(&mut self, f: impl Fn(usize, &Node) -> (f32, f32)) {
        for (i, node) in self.nodes.iter().enumerate() {
            let (lo, hi) = f(i, node);
            self.lo[i] = lo;
            self.hi[i] = hi.max(lo);
        }
    }

    /// The lowest and highest outward displacement of node `i` (see [`Body::set_limits`]).
    pub fn set_limit(&mut self, i: usize, lo: f32, hi: f32) {
        self.lo[i] = lo;
        self.hi[i] = hi.max(lo);
    }

    pub fn limits(&self, i: usize) -> (f32, f32) {
        (self.lo[i], self.hi[i])
    }

    /// The limits a new body gives node `i`: inwards 0.4 of the short half side (on a corner, 0.9 of
    /// its radius at most, so that it never folds), outwards the margin on its side, less a pixel.
    pub fn room(&self, i: usize) -> (f32, f32) {
        let n = &self.nodes[i];
        let deep = 0.2 * self.capsule.width.min(self.capsule.height);
        let inward = if n.curvature > 0. {
            deep.min(0.9 / n.curvature)
        } else {
            deep
        };
        let mut room = f32::MAX;
        for (component, low, high) in [
            (n.nx, self.margins[0], self.margins[2]),
            (n.ny, self.margins[1], self.margins[3]),
        ] {
            if component > 1e-3 {
                room = room.min(high / component);
            } else if component < -1e-3 {
                room = room.min(low / -component);
            }
        }
        (-inward, (room - 1.).max(0.))
    }

    /// Holds every node within `cap` px of the resting capsule, in and out, and outwards never out
    /// of `room` (left, top, right, bottom: what the window leaves around the capsule), a pixel
    /// short of it. A side with no room is pinned there: it may only come in. What a popup and a
    /// Bar share.
    pub fn hold_within(&mut self, cap: f32, room: [f32; 4]) {
        for i in 0..self.nodes.len() {
            let node = self.nodes[i];
            let (deepest, _) = self.room(i);
            let mut window = f32::MAX;
            for (component, low, high) in [(node.nx, room[0], room[2]), (node.ny, room[1], room[3])]
            {
                if component > 1e-3 {
                    window = window.min(high / component);
                } else if component < -1e-3 {
                    window = window.min(low / -component);
                }
            }
            let hi = cap.min((window - 1.).max(0.));
            self.set_limit(i, deepest.max(-cap), hi);
        }
    }

    /// How far the outline stands beyond the resting capsule on each side, px: left, top, right,
    /// bottom. Nothing beyond: 0.
    pub fn reach(&self) -> [f32; 4] {
        let mut reach = [0f32; 4];
        for node in &self.nodes {
            let d = self.outline_at(node.s).max(0.);
            reach[0] = reach[0].max(d * (-node.nx).max(0.));
            reach[1] = reach[1].max(d * (-node.ny).max(0.));
            reach[2] = reach[2].max(d * node.nx.max(0.));
            reach[3] = reach[3].max(d * node.ny.max(0.));
        }
        reach
    }

    /// Current position of node `i`, body-local px.
    fn position(&self, i: usize) -> (f32, f32) {
        let n = &self.nodes[i];
        let d = self.rest[i] + self.e[i];
        (n.x + n.nx * d, n.y + n.ny * d)
    }

    /// A splash at (`x`, `y`): a gaussian kick of peak `outline` px/s outwards to the nodes, and
    /// `thickness` px/s to the liquid, `radius` px wide.
    pub fn impulse(&mut self, x: f32, y: f32, outline: f32, thickness: f32, radius: f32) {
        for i in 0..self.nodes.len() {
            let (px, py) = self.position(i);
            self.v[i] += outline * gauss((px - x).hypot(py - y), radius);
        }
        let g = &mut self.grid;
        for row in 0..g.rows {
            for col in 0..g.cols {
                let at = row * g.cols + col;
                if g.wet[at] {
                    let (cx, cy) = g.center(col, row);
                    g.w[at] += thickness * gauss((cx - x).hypot(cy - y), radius);
                }
            }
        }
    }

    /// An instant gaussian displacement: `outline` px outwards, `thickness` px of liquid.
    pub fn displace(&mut self, x: f32, y: f32, outline: f32, thickness: f32, radius: f32) {
        for i in 0..self.nodes.len() {
            let (px, py) = self.position(i);
            self.e[i] += outline * gauss((px - x).hypot(py - y), radius);
        }
        let g = &mut self.grid;
        for row in 0..g.rows {
            for col in 0..g.cols {
                let at = row * g.cols + col;
                if g.wet[at] {
                    let (cx, cy) = g.center(col, row);
                    g.h[at] += thickness * gauss((cx - x).hypot(cy - y), radius);
                }
            }
        }
    }

    /// A body at (`x`, `y`) moving by (`dx`, `dy`) px: a bow wave ahead of it and a trough behind,
    /// `radius` px wide, `amount` px/s per px moved, in the liquid and on the walls it reaches.
    pub fn push(&mut self, x: f32, y: f32, dx: f32, dy: f32, radius: f32, amount: f32) {
        let moved = dx.hypot(dy);
        if moved < 1e-6 {
            return;
        }
        let (ux, uy) = (dx / moved, dy / moved);
        let kick = amount * moved;
        let ahead = (x + ux * radius, y + uy * radius);
        let behind = (x - ux * radius, y - uy * radius);
        let dipole = |px: f32, py: f32, width: f32| {
            gauss((px - ahead.0).hypot(py - ahead.1), width)
                - gauss((px - behind.0).hypot(py - behind.1), width)
        };
        for i in 0..self.nodes.len() {
            let (px, py) = self.position(i);
            self.v[i] += kick * dipole(px, py, radius);
        }
        let g = &mut self.grid;
        for row in 0..g.rows {
            for col in 0..g.cols {
                let at = row * g.cols + col;
                if g.wet[at] {
                    let (cx, cy) = g.center(col, row);
                    g.w[at] += kick * dipole(cx, cy, radius);
                }
            }
        }
    }

    /// Outward displacement of the outline at arc length `s`, px, linear between nodes.
    pub fn outline_at(&self, s: f32) -> f32 {
        let n = self.nodes.len();
        let u = s.rem_euclid(n as f32 * self.ds) / self.ds;
        let i = (u as usize).min(n - 1);
        let f = u - i as f32;
        let j = (i + 1) % n;
        (self.rest[i] + self.e[i]) * (1. - f) + (self.rest[j] + self.e[j]) * f
    }

    /// Outward displacement of every node, px: what the shader samples along the perimeter.
    pub fn outline_into(&self, out: &mut Vec<f32>) {
        out.clear();
        out.extend(self.rest.iter().zip(&self.e).map(|(r, e)| r + e));
    }

    /// Displacement of node `i` from its rest, px.
    pub fn deviation(&self, i: usize) -> f32 {
        self.e[i]
    }

    /// Thickness at a body-local point, px (0 where the liquid is not).
    pub fn thickness(&self, x: f32, y: f32) -> f32 {
        self.grid.sample(x, y)
    }

    /// Which cells hold liquid, row by row.
    pub fn wet(&self) -> &[bool] {
        &self.grid.wet
    }

    /// Columns, rows, body-local position of the corner of the first cell, cell size.
    pub fn grid(&self) -> (usize, usize, [f32; 2], f32) {
        (
            self.grid.cols,
            self.grid.rows,
            self.grid.origin,
            self.grid.cell,
        )
    }

    /// The thickness of every cell, row by row, for a texture: the dry cells within
    /// [`Self::SKIRT`] cells of the liquid take the mean of the known cells around them, ring after
    /// ring, so that neither a bilinear read nor the slope the glass takes over a cell on either
    /// side sees a false cliff down to 0 at the wall.
    ///
    /// Nothing is allocated once `out` is as long as the grid.
    pub fn thickness_into(&mut self, out: &mut Vec<f32>) {
        let g = &mut self.grid;
        out.clear();
        out.extend_from_slice(&g.h);
        g.known.copy_from_slice(&g.wet);
        // Only the cells this close to the liquid can become known.
        let [c0, c1, r0, r1] = g.span;
        let (c0, r0) = (
            c0.saturating_sub(Self::SKIRT),
            r0.saturating_sub(Self::SKIRT),
        );
        let (c1, r1) = (
            (c1 + Self::SKIRT).min(g.cols),
            (r1 + Self::SKIRT).min(g.rows),
        );
        for _ in 0..Self::SKIRT {
            g.known_next.copy_from_slice(&g.known);
            for row in r0..r1 {
                for col in c0..c1 {
                    let at = row * g.cols + col;
                    if g.known[at] {
                        continue;
                    }
                    let (mut sum, mut count) = (0., 0);
                    for r in row.saturating_sub(1)..(row + 2).min(g.rows) {
                        for c in col.saturating_sub(1)..(col + 2).min(g.cols) {
                            if g.known[r * g.cols + c] {
                                sum += out[r * g.cols + c];
                                count += 1;
                            }
                        }
                    }
                    if count > 0 {
                        out[at] = sum / count as f32;
                        g.known_next[at] = true;
                    }
                }
            }
            std::mem::swap(&mut g.known, &mut g.known_next);
        }
    }

    /// How many cells beyond the liquid [`Self::thickness_into`] carries its thickness. The
    /// glass draws up to its outline, which stands up to a cell beyond the last wet cell, moves on
    /// within the frame and is cut a few pixels further out in a corner; from there it reads the
    /// slope a cell further, between two cells. Diagonals count as one step, so that a rounded
    /// corner is carried as far as a side.
    pub const SKIRT: usize = 4;

    /// Where every node of the ring stands now, body-local px, in the order of the ring.
    pub fn points_into(&self, out: &mut Vec<(f32, f32)>) {
        out.clear();
        out.extend((0..self.nodes.len()).map(|i| self.position(i)));
    }

    /// The rest shape of node `i`, px.
    pub fn rest(&self, i: usize) -> f32 {
        self.rest[i]
    }

    /// Lift and tilt of an item of `width` px centred on (`x`, `y`): the mean thickness across its
    /// footprint and the slope across it.
    pub fn float(&self, x: f32, y: f32, width: f32, max_tilt: f32) -> Float {
        let half = width.max(0.) * 0.5;
        let lift = (0..5)
            .map(|k| self.thickness(x - half + width.max(0.) * k as f32 / 4., y))
            .sum::<f32>()
            / 5.;
        let reach = half.max(self.grid.cell);
        let rise = self.thickness(x + reach, y) - self.thickness(x - reach, y);
        let m = max_tilt.abs();
        Float {
            lift,
            tilt: (rise / (2. * reach)).atan().clamp(-m, m),
        }
    }

    /// The enclosed area minus the area of the rest shape, px^2.
    pub fn area_change(&self) -> f32 {
        let mut sum = 0f64;
        for i in 0..self.nodes.len() {
            let k = f64::from(self.nodes[i].curvature);
            let (r, e) = (f64::from(self.rest[i]), f64::from(self.e[i]));
            sum += e + k * e * (2. * r + e) * 0.5;
        }
        (sum * f64::from(self.ds)) as f32
    }

    /// Area of the rest shape minus the resting capsule's, px^2.
    pub fn rest_area_change(&self) -> f32 {
        let sum: f32 = self
            .rest
            .iter()
            .zip(&self.nodes)
            .map(|(r, n)| r + n.curvature * r * r * 0.5)
            .sum();
        sum * self.ds
    }

    /// Mechanical energy under the last parameters stepped (per unit mass, summed over the ring and
    /// the field, each per unit length or area).
    pub fn energy(&self) -> f32 {
        let (ring, field) = self.energy_parts();
        ring + field
    }

    /// [`Self::energy`] of the ring and of the field apart.
    pub fn energy_parts(&self) -> (f32, f32) {
        let p = self.last.held();
        let n = self.nodes.len();
        let mut ring = 0.;
        for i in 0..n {
            let j = (i + 1) % n;
            let slope = (self.e[j] - self.e[i]) / self.ds;
            ring += 0.5 * self.v[i] * self.v[i]
                + 0.5 * p.stiffness * self.e[i] * self.e[i]
                + 0.5 * p.tension * slope * slope;
        }
        let g = &self.grid;
        let mut field = 0.;
        for row in 0..g.rows {
            for col in 0..g.cols {
                let at = row * g.cols + col;
                if !g.wet[at] {
                    continue;
                }
                field += 0.5 * g.w[at] * g.w[at] + 0.5 * p.stiffness * g.h[at] * g.h[at];
                if col + 1 < g.cols && g.wet[at + 1] {
                    let s = (g.h[at + 1] - g.h[at]) / g.cell;
                    field += 0.5 * p.tension * s * s;
                }
                if row + 1 < g.rows && g.wet[at + g.cols] {
                    let s = (g.h[at + g.cols] - g.h[at]) / g.cell;
                    field += 0.5 * p.tension * s * s;
                }
            }
        }
        (ring * self.ds, field * g.cell * g.cell / 4.)
    }

    /// Everything within `epsilon` of rest (px and px/s), and the rest shape still: frames can stop.
    pub fn settled(&self, epsilon: f32) -> bool {
        let near = |values: &[f32]| values.iter().all(|x| x.abs() <= epsilon);
        near(&self.e)
            && near(&self.v)
            && near(&self.rest_speed)
            && self
                .rest
                .iter()
                .zip(&self.rest_before)
                .all(|(a, b)| (a - b).abs() <= epsilon)
            && near(&self.grid.h)
            && near(&self.grid.w)
    }

    /// The motion is under what shows: every deviation of the outline and of the thickness within
    /// `px`, and every velocity within `speed` px/s. The rest shape is not asked about: it is
    /// whatever the caller laid.
    pub fn settled_within(&self, px: f32, speed: f32) -> bool {
        let within = |values: &[f32], limit: f32| values.iter().all(|x| x.abs() <= limit);
        within(&self.e, px)
            && within(&self.grid.h, px)
            && within(&self.v, speed)
            && within(&self.grid.w, speed)
    }

    /// Puts the outline on its rest shape and the liquid flat, still: what is left of a motion that
    /// no longer shows. Each node stays within its limits.
    pub fn calm(&mut self) {
        for i in 0..self.nodes.len() {
            self.e[i] = (self.rest[i].clamp(self.lo[i], self.hi[i])) - self.rest[i];
        }
        self.v.fill(0.);
        self.grid.h.fill(0.);
        self.grid.w.fill(0.);
        self.rest_speed.fill(0.);
        self.rest_before.copy_from_slice(&self.rest);
        for at in 0..self.grid.cols * self.grid.rows {
            if self.grid.near[at] {
                self.grid.seen[at] = self.deviation_at(self.grid.s[at]);
            }
        }
    }

    /// Inner steps per substep under `p` (the same for any frame rate).
    pub fn inner_steps(&self, p: &BodyParams) -> usize {
        inner_steps(&p.held(), self.ds, self.grid.cell)
    }

    /// Advances by `dt` seconds.
    pub fn step(&mut self, dt: f32, p: &BodyParams) {
        self.step_with(dt, p, |_| {});
    }

    /// [`Self::step`], with `each` called before every fixed substep of 1/240 s that runs: a force
    /// that changes within a frame (the inertia of a popup that moves) is applied on the same
    /// grid of time whatever the frame rate. `each` may kick the body ([`Self::kick_ring`],
    /// [`Self::kick_field`]).
    pub fn step_with(&mut self, dt: f32, p: &BodyParams, mut each: impl FnMut(&mut Self)) {
        let p = p.held();
        self.last = p;
        if dt <= 0. {
            return;
        }
        // The rest shape moved since the last step: the change of its speed is an acceleration the
        // outline lags behind (`carry` of it).
        let carry = self.coupling.carry.clamp(0., 1.);
        for i in 0..self.nodes.len() {
            let speed = if self.primed {
                (self.rest[i] - self.rest_before[i]) / dt
            } else {
                0.
            };
            self.v[i] -= carry * (speed - self.rest_speed[i]);
            self.rest_speed[i] = speed;
            self.rest_before[i] = self.rest[i];
        }
        self.primed = true;
        self.constrain();
        self.update_wet();
        self.accumulator += dt;
        let mut n = (self.accumulator / SUBSTEP) as usize;
        self.accumulator -= n as f32 * SUBSTEP;
        if n > MAX_SUBSTEPS {
            n = MAX_SUBSTEPS;
            self.accumulator = 0.;
        }
        let m = inner_steps(&p, self.ds, self.grid.cell);
        let h = SUBSTEP / m as f32;
        for _ in 0..n {
            each(self);
            for _ in 0..m {
                self.substep(h, &p);
            }
        }
    }

    /// The length of a fixed substep, s: what each call of [`Self::step_with`]'s `each` stands for.
    pub const SUBSTEP: f32 = SUBSTEP;

    /// Adds `f(node)` px/s to the outward velocity of every node of the ring, each within its
    /// limits at the next substep.
    pub fn kick_ring(&mut self, f: impl Fn(&Node) -> f32) {
        for (v, node) in self.v.iter_mut().zip(&self.nodes) {
            *v += f(node);
        }
    }

    /// Adds `f(x, y)` px/s to the velocity of the liquid in every wet cell, (`x`, `y`) its centre.
    pub fn kick_field(&mut self, f: impl Fn(f32, f32) -> f32) {
        let g = &mut self.grid;
        let [c0, c1, r0, r1] = g.span;
        for row in r0..r1 {
            for col in c0..c1 {
                let at = row * g.cols + col;
                if g.wet[at] {
                    let (x, y) = (
                        g.origin[0] + (col as f32 + 0.5) * g.cell,
                        g.origin[1] + (row as f32 + 0.5) * g.cell,
                    );
                    g.w[at] += f(x, y);
                }
            }
        }
    }

    fn substep(&mut self, h: f32, p: &BodyParams) {
        let n = self.nodes.len();
        let ds2 = self.ds * self.ds;
        let (k, tension, viscosity) = (p.stiffness, p.tension / ds2, p.viscosity / ds2);

        for i in 0..n {
            let (l, r) = ((i + n - 1) % n, (i + 1) % n);
            let lap_e = self.e[l] - 2. * self.e[i] + self.e[r];
            let lap_v = self.v[l] - 2. * self.v[i] + self.v[r];
            self.acc[i] =
                -k * self.e[i] + tension * lap_e - p.damping * self.v[i] + viscosity * lap_v;
        }
        for i in 0..n {
            self.v[i] += self.acc[i] * h;
            self.e[i] += self.v[i] * h;
        }
        self.constrain();
        self.field_substep(h, p);
    }

    /// Limits, then the area put back by the free nodes, then their mean outward velocity removed.
    fn constrain(&mut self) {
        let n = self.nodes.len();
        let clamp = |body: &mut Self| {
            for i in 0..n {
                let d = body.rest[i] + body.e[i];
                if d < body.lo[i] {
                    body.e[i] = body.lo[i] - body.rest[i];
                    body.v[i] = body.v[i].max(0.);
                    body.free[i] = false;
                } else if d > body.hi[i] {
                    body.e[i] = body.hi[i] - body.rest[i];
                    body.v[i] = body.v[i].min(0.);
                    body.free[i] = false;
                } else {
                    body.free[i] = true;
                }
            }
        };
        clamp(self);
        for _ in 0..3 {
            let (mut f, mut slope) = (0f64, 0f64);
            for i in 0..n {
                let k = f64::from(self.nodes[i].curvature);
                let (r, e) = (f64::from(self.rest[i]), f64::from(self.e[i]));
                f += e + k * e * (2. * r + e) * 0.5;
                if self.free[i] {
                    slope += 1. + k * (r + e);
                }
            }
            if f.abs() < 1e-7 || slope <= 0. {
                break;
            }
            let shift = (-f / slope) as f32;
            for i in 0..n {
                if self.free[i] {
                    self.e[i] += shift;
                }
            }
            clamp(self);
        }
        let (mut flux, mut weight) = (0f64, 0f64);
        for i in 0..n {
            let w = f64::from(1. + self.nodes[i].curvature * (self.rest[i] + self.e[i]));
            flux += w * f64::from(self.v[i]);
            if self.free[i] {
                weight += w;
            }
        }
        if weight > 0. && flux != 0. {
            let mean = (flux / weight) as f32;
            for i in 0..n {
                if self.free[i] {
                    self.v[i] -= mean;
                }
            }
        }
    }

    /// Which cells are inside the current outline, and which of them touch a wall.
    fn update_wet(&mut self) {
        self.fill_wet();
        self.mark_walls();
    }

    /// Marks the cells inside the current outline as wet, the others dry (their liquid gone). A
    /// newly covered cell takes the mean of the liquid around it, still.
    fn fill_wet(&mut self) {
        let total = self.grid.cols * self.grid.rows;
        let mut wet = std::mem::take(&mut self.grid.wet_next);
        let mut depth = std::mem::take(&mut self.grid.depth);
        let cols = self.grid.cols;
        let mut span = [cols, 0, self.grid.rows, 0];
        for (at, (flag, deep)) in wet.iter_mut().zip(depth.iter_mut()).enumerate() {
            *deep = self.outline_at(self.grid.s[at]) - self.grid.sd[at];
            *flag = *deep > 0.;
            if *flag {
                let (col, row) = (at % cols, at / cols);
                span = [
                    span[0].min(col),
                    span[1].max(col + 1),
                    span[2].min(row),
                    span[3].max(row + 1),
                ];
            }
        }
        if span[0] >= span[1] {
            span = [0, 0, 0, 0];
        }
        self.grid.depth = depth;
        self.grid.span = span;
        let g = &mut self.grid;
        for (at, &now_wet) in wet.iter().enumerate().take(total) {
            if now_wet && !g.wet[at] {
                // Newly covered: the mean of the liquid around it, still.
                let (col, row) = (at % g.cols, at / g.cols);
                let (mut sum, mut count) = (0., 0);
                for (c, r) in [
                    (col.wrapping_sub(1), row),
                    (col + 1, row),
                    (col, row.wrapping_sub(1)),
                    (col, row + 1),
                ] {
                    if c < g.cols && r < g.rows && g.wet[r * g.cols + c] {
                        sum += g.h[r * g.cols + c];
                        count += 1;
                    }
                }
                g.h[at] = if count > 0 { sum / count as f32 } else { 0. };
                g.w[at] = 0.;
            } else if !now_wet {
                g.h[at] = 0.;
                g.w[at] = 0.;
            }
        }
        g.wet_next = std::mem::replace(&mut g.wet, wet);
    }

    /// Deviation of the outline from its rest shape at arc length `s`, px.
    fn deviation_at(&self, s: f32) -> f32 {
        let n = self.nodes.len();
        let u = s.rem_euclid(n as f32 * self.ds) / self.ds;
        let i = (u as usize).min(n - 1);
        let f = u - i as f32;
        self.e[i] * (1. - f) + self.e[(i + 1) % n] * f
    }

    /// The layer along the walls the outline draws: wet cells less than three cells deep, each
    /// weighted by exp(-depth / 1.5 cells) / 1.5, so a column of the layer adds up to about one cell.
    fn mark_walls(&mut self) {
        let total = self.grid.cols * self.grid.rows;
        let cell = self.grid.cell;
        for at in 0..total {
            let near = if self.grid.wet[at] {
                let depth = self.grid.depth[at].max(0.);
                (depth < 3. * cell).then(|| (-depth / (1.5 * cell)).exp() / 1.5)
            } else {
                None
            };
            match near {
                Some(share) => {
                    if !self.grid.near[at] {
                        self.grid.seen[at] = self.deviation_at(self.grid.s[at]);
                    }
                    self.grid.near[at] = true;
                    self.grid.share[at] = share;
                }
                None => {
                    self.grid.near[at] = false;
                    self.grid.share[at] = 0.;
                }
            }
        }
    }

    fn field_substep(&mut self, h: f32, p: &BodyParams) {
        let draw = self.coupling.draw;
        let (cols, rows) = (self.grid.cols, self.grid.rows);
        // Only the columns and rows that hold a wet cell: the headroom around them stays dry.
        let [c0, c1, r0, r1] = self.grid.span;
        if draw != 0. {
            for row in r0..r1 {
                for at in row * cols + c0..row * cols + c1 {
                    if self.grid.near[at] {
                        let e = self.deviation_at(self.grid.s[at]);
                        let g = &mut self.grid;
                        g.h[at] -= draw * g.share[at] * (e - g.seen[at]);
                        g.seen[at] = e;
                    }
                }
            }
        }
        let g = &mut self.grid;
        let c2 = g.cell * g.cell;
        let (k, tension, viscosity) = (p.stiffness, p.tension / c2, p.viscosity / c2);
        for row in r0..r1 {
            for col in c0..c1 {
                let at = row * cols + col;
                if !g.wet[at] {
                    continue;
                }
                let (hc, wc) = (g.h[at], g.w[at]);
                let mut lap_h = 0.;
                let mut lap_w = 0.;
                for (ok, j) in [
                    (col > 0, at.wrapping_sub(1)),
                    (col + 1 < cols, at + 1),
                    (row > 0, at.wrapping_sub(cols)),
                    (row + 1 < rows, at + cols),
                ] {
                    if ok && g.wet[j] {
                        lap_h += g.h[j] - hc;
                        lap_w += g.w[j] - wc;
                    }
                }
                g.acc[at] = -k * hc + tension * lap_h - p.damping * wc + viscosity * lap_w;
            }
        }
        for row in r0..r1 {
            for at in row * cols + c0..row * cols + c1 {
                if g.wet[at] {
                    g.w[at] += g.acc[at] * h;
                    g.h[at] += g.w[at] * h;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESETS: [(&str, BodyParams); 3] = [
        ("water", BodyParams::WATER),
        ("honey", BodyParams::HONEY),
        ("mercury", BodyParams::MERCURY),
    ];

    /// The capsule of the bench: 760 x 84, radius 26, room above it for the hill.
    fn dock() -> Body {
        Body::new(Capsule::new(760., 84., 26.), 4., [16., 80., 16., 8.])
    }

    fn splashed(p: &BodyParams) -> Body {
        let mut b = dock();
        b.step(SUBSTEP, p);
        b.impulse(380., 0., 300., -200., 30.);
        b
    }

    fn max_abs(values: impl Iterator<Item = f32>) -> f32 {
        values.fold(0f32, |m, x| m.max(x.abs()))
    }

    #[test]
    fn the_capsule_walks_its_own_outline() {
        let c = Capsule::new(760., 84., 26.);
        let perimeter = c.perimeter();
        assert!((perimeter - (2. * 708. + 2. * 32. + std::f32::consts::TAU * 26.)).abs() < 1e-2);
        for k in 0..400 {
            let s = perimeter * k as f32 / 400.;
            let n = c.node(s);
            assert!((n.nx.hypot(n.ny) - 1.).abs() < 1e-4);
            let (back, sd) = c.nearest(n.x, n.y);
            assert!(sd.abs() < 1e-3, "{s}: sd {sd}");
            let gap = (back - s).abs().min(perimeter - (back - s).abs());
            assert!(gap < 1e-2, "{s} came back as {back}");
            // Outside along the normal the nearest point is the same.
            let (out, d) = c.nearest(n.x + 5. * n.nx, n.y + 5. * n.ny);
            assert!((d - 5.).abs() < 1e-3, "{s}: {d}");
            let gap = (out - s).abs().min(perimeter - (out - s).abs());
            assert!(gap < 1e-2, "{s}: outside {out}");
        }
    }

    #[test]
    fn a_flat_capsule_with_no_forcing_stays_exactly_flat() {
        for (_, p) in PRESETS {
            let mut b = dock();
            for _ in 0..600 {
                b.step(1. / 60., &p);
            }
            let mut ring = Vec::new();
            b.outline_into(&mut ring);
            assert!(ring.iter().all(|&d| d == 0.));
            let mut field = Vec::new();
            b.thickness_into(&mut field);
            assert!(field.iter().all(|&h| h == 0.));
            assert!(b.settled(0.));
        }
    }

    #[test]
    fn area_is_conserved_over_a_long_run() {
        for (name, p) in PRESETS {
            let mut b = splashed(&p);
            b.place_rest(|n| {
                if n.ny < -0.5 {
                    30. * gauss(n.x - 300., 60.)
                } else {
                    0.
                }
            });
            b.displace(500., 84., -8., 2., 30.);
            let perimeter = b.capsule().perimeter();
            let mut worst = 0f32;
            for k in 0..(10 * 60) {
                if k % 37 == 0 {
                    b.push(200. + k as f32, 42., 6., 0., 40., 4.);
                }
                b.step(1. / 60., &p);
                worst = worst.max(b.area_change().abs());
            }
            // Within a hundredth of a pixel spread over the outline.
            assert!(
                worst < 0.01 * perimeter,
                "{name}: area drifted by {worst} px^2"
            );
            println!(
                "{name}: worst area change {worst:.4} px^2 over a perimeter of {perimeter:.0} px"
            );
        }
    }

    #[test]
    fn a_dent_pushes_the_rest_of_the_outline_out() {
        let p = BodyParams::HONEY;
        let mut b = dock();
        b.step(SUBSTEP, &p);
        b.displace(380., 0., -10., 0., 40.);
        b.step(SUBSTEP, &p);
        // Far from the dent the outline went out, by the dent's area over the rest of the perimeter.
        let far = b.nodes().len() / 2;
        assert!(b.deviation(far) > 0.05, "{}", b.deviation(far));
        assert!(b.area_change().abs() < 0.5);
    }

    #[test]
    fn energy_decays_and_the_body_settles() {
        for (name, p) in PRESETS {
            let mut b = splashed(&p);
            b.displace(600., 42., 0., 4., 40.);
            let mut prev = f32::MAX;
            let mut peak = 0f32;
            for _ in 0..24 {
                let mut window = 0f32;
                for _ in 0..15 {
                    b.step(1. / 60., &p);
                    window = window.max(b.energy());
                }
                assert!(
                    window <= prev * 1.02 + 1e-2,
                    "{name}: energy grew {prev} -> {window}"
                );
                prev = window;
                peak = peak.max(window);
            }
            assert!(peak > 0.);
            let mut t = 0;
            while !b.settled(0.05) && t < 600 {
                b.step(1. / 60., &p);
                t += 1;
            }
            assert!(b.settled(0.05), "{name}: not settled after 16 s");
            println!(
                "{name}: settled (0.05) {:.2} s after the 6 s watched",
                t as f32 / 60.
            );
        }
    }

    /// Runs one second of a splash at `fps`, returns the outline and the thickness.
    fn run(p: &BodyParams, fps: f32) -> (Vec<f32>, Vec<f32>) {
        let mut b = splashed(p);
        let frames = fps as usize;
        for _ in 0..frames {
            b.step(1. / fps, p);
        }
        let (mut ring, mut field) = (Vec::new(), Vec::new());
        b.outline_into(&mut ring);
        b.thickness_into(&mut field);
        (ring, field)
    }

    #[test]
    fn the_same_at_30_60_and_144_hz() {
        for (name, p) in PRESETS {
            let (r60, f60) = run(&p, 60.);
            for fps in [30., 144.] {
                let (r, f) = run(&p, fps);
                let dr = max_abs(r.iter().zip(&r60).map(|(a, b)| a - b));
                let df = max_abs(f.iter().zip(&f60).map(|(a, b)| a - b));
                assert!(
                    dr < 0.05 && df < 0.05,
                    "{name} {fps} Hz: ring {dr}, field {df}"
                );
            }
        }
    }

    #[test]
    fn every_corner_of_the_bounds_is_stable() {
        use bounds::*;
        let corners = |(low, high): (f32, f32)| [low, high];
        for stiffness in corners(STIFFNESS) {
            for speed in corners(WAVE_SPEED) {
                for damping in corners(DAMPING) {
                    for viscosity in corners(VISCOSITY) {
                        let p = BodyParams::from_controls(stiffness, speed, damping, viscosity);
                        let mut b = Body::new(Capsule::new(190., 60., 20.), 4., [8., 40., 8., 4.]);
                        b.step(SUBSTEP, &p);
                        b.impulse(95., 0., 400., -300., 20.);
                        b.push(60., 30., 20., 0., 20., 4.);
                        b.displace(140., 60., -6., 3., 15.);
                        let mut peak = 0f32;
                        let mut loudest = 0f32;
                        for _ in 0..(10 * 60) {
                            b.step(1. / 60., &p);
                            loudest = loudest.max(b.energy());
                            let mut ring = Vec::new();
                            b.outline_into(&mut ring);
                            let mut field = Vec::new();
                            b.thickness_into(&mut field);
                            for x in ring.iter().chain(&field) {
                                assert!(x.is_finite(), "{p:?}: not finite");
                                peak = peak.max(x.abs());
                            }
                        }
                        assert!(peak < 200., "{p:?}: peak {peak}");
                        // The weakest damping (1/s) keeps e^-10 of the ring's energy after 10 s;
                        // the thickness it drives rings on a little longer.
                        assert!(
                            b.energy() < 1e-2 * loudest,
                            "{p:?}: energy {} of {loudest}",
                            b.energy()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_big_splash_stays_bounded() {
        for (name, p) in PRESETS {
            let mut b = dock();
            b.step(SUBSTEP, &p);
            for x in [150., 380., 610.] {
                b.impulse(x, 0., 2_000., -1_500., 40.);
            }
            let mut peak = 0f32;
            for _ in 0..(6 * 60) {
                b.step(1. / 60., &p);
                let mut ring = Vec::new();
                b.outline_into(&mut ring);
                for (i, d) in ring.iter().enumerate() {
                    let (lo, hi) = b.limits(i);
                    assert!(
                        *d >= lo - 1e-3 && *d <= hi + 1e-3,
                        "{name}: node {i} at {d}"
                    );
                    peak = peak.max(d.abs());
                }
            }
            assert!(b.settled(0.25), "{name}");
            println!("{name}: big splash peak {peak:.1} px");
        }
    }

    #[test]
    fn constrained_nodes_never_cross_their_limit() {
        for (name, p) in PRESETS {
            let mut b = dock();
            // The bottom side against the screen: inward only. An obstacle over the middle of the
            // top: the outline may not dip more than 3 px there.
            b.set_limits(|_, n| {
                if n.ny > 0.5 {
                    (-12., 0.)
                } else if n.ny < -0.5 && (300. ..460.).contains(&n.x) {
                    (-3., 60.)
                } else {
                    (-12., 60.)
                }
            });
            b.step(SUBSTEP, &p);
            b.impulse(380., 0., -600., 300., 40.);
            b.impulse(380., 84., 600., 300., 60.);
            b.push(100., 42., 30., 0., 40., 8.);
            for _ in 0..(4 * 60) {
                b.step(1. / 60., &p);
                for i in 0..b.nodes().len() {
                    let n = b.nodes()[i];
                    let d = b.outline_at(n.s);
                    let (lo, hi) = b.limits(i);
                    assert!(
                        d >= lo - 1e-4 && d <= hi + 1e-4,
                        "{name}: node {i} at {d}, limits {lo} {hi}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_moving_rest_shape_is_followed_then_overshot() {
        let p = BodyParams::WATER;
        let mut b = dock();
        let hill = |center: f32| {
            move |n: &Node| {
                if n.ny < -0.5 {
                    40. * gauss(n.x - center, 60.)
                } else {
                    0.
                }
            }
        };
        b.place_rest(hill(200.));
        let top = |b: &Body, x: f32| b.outline_at(x - b.capsule().radii[0]);
        let mut lag = 0f32;
        let mut over = 0f32;
        for k in 0..120 {
            let center = 200. + 360. * (k as f32 / 60.).min(1.);
            b.set_rest(hill(center));
            b.step(1. / 60., &p);
            if k < 60 {
                lag = lag.max(40. - top(&b, center));
            } else {
                over = over.max(top(&b, 560.) - 40.);
            }
        }
        assert!(lag > 1., "the outline lags the moving hill: {lag}");
        assert!(over > 0.3, "and overshoots when it stops: {over}");
        for _ in 0..600 {
            b.step(1. / 60., &p);
        }
        assert!((top(&b, 560.) - 40.).abs() < 0.3);
    }

    #[test]
    fn a_wave_in_the_thickness_travels_and_reflects() {
        let p = BodyParams::WATER;
        let mut b = dock();
        b.step(SUBSTEP, &p);
        b.impulse(100., 42., 0., 300., 12.);
        let (mut near, mut far) = (None, None);
        for k in 0..60 {
            b.step(1. / 120., &p);
            let t = k as f32 / 120.;
            if near.is_none() && b.thickness(160., 42.).abs() > 0.05 {
                near = Some(t);
            }
            if far.is_none() && b.thickness(260., 42.).abs() > 0.05 {
                far = Some(t);
            }
        }
        let (near, far) = (near.expect("near"), far.expect("far"));
        assert!(far > near, "{near} {far}");
    }

    #[test]
    fn float_reads_lift_and_tilt_from_the_thickness() {
        let p = BodyParams::HONEY;
        let mut b = dock();
        b.step(SUBSTEP, &p);
        b.displace(400., 42., 0., 6., 40.);
        let f = b.float(380., 42., 40., 0.5);
        assert!(f.lift > 2.);
        assert!(f.tilt > 0., "thicker towards +x: {}", f.tilt);
        assert!(b.float(380., 42., 40., 0.01).tilt <= 0.01);
    }

    #[test]
    fn a_reshaped_body_keeps_its_motion_and_gains_no_energy() {
        let p = BodyParams::WATER;
        let margins = [40., 80., 40., 8.];
        let mut b = Body::new(Capsule::new(500., 64., 18.), 4., margins);
        b.step(SUBSTEP, &p);
        b.impulse(250., 32., 58., -200., 36.);
        for _ in 0..6 {
            b.step(1. / 60., &p);
        }
        let ring = b.e.as_ptr();
        // Grows by 2 px in place: the same nodes, the same cells.
        let energy = b.energy();
        assert!(!b.reshape(Capsule::new(502., 64., 18.), margins));
        assert_eq!(ring, b.e.as_ptr(), "nothing was allocated");
        assert!(b.energy() <= energy * 1.01, "{energy} -> {}", b.energy());
        // Grows by half its width and takes other corners: made again, the motion carried over.
        let energy = b.energy();
        let (old, s) = (b.capsule(), 230.);
        let middle = b.outline_at(s);
        assert!(b.reshape(Capsule::rounded(760., 64., [24., 8., 30., 2.]), margins));
        assert!(b.energy() <= energy * 1.01, "{energy} -> {}", b.energy());
        // The same place along the same side of the outline stands where it stood.
        let carried = b.outline_at(b.capsule().carried(&old, s));
        assert!((carried - middle).abs() < 2., "{middle} -> {carried}");
        assert!(b.area_change().abs() < 0.5);
        for _ in 0..600 {
            b.step(1. / 60., &p);
        }
        assert!(b.settled(0.05));
    }

    /// The glass draws a liquid whose outline stands out of the last wet cells, and takes the slope
    /// of the thickness over a cell on either side: under a trough, a texture that fell back
    /// to 0 two cells past the liquid read as a cliff there, a streak of light along the wall.
    #[test]
    fn the_texture_has_no_cliff_where_the_glass_reads_past_the_wall() {
        let mut b = Body::new(Capsule::new(360., 240., 14.), 4., [8.; 4]);
        // A trough all over, and the outline as far out as a popup lets it go.
        let (reach, trough) = (6., -12.);
        b.displace(180., 120., reach, trough, 1e6);
        let mut field = Vec::new();
        b.thickness_into(&mut field);
        let (cols, rows, origin, cell) = b.grid();
        let read = |x: f32, y: f32| bilinear(&field, cols, rows, origin, cell, x, y);
        for node in b.nodes() {
            // From the resting wall to the outline, and the half pixel the glass covers beyond it.
            for step in 0..=13 {
                let out = 0.5 * step as f32;
                let (x, y) = (node.x + node.nx * out, node.y + node.ny * out);
                let slope = (
                    (read(x + cell, y) - read(x - cell, y)) / (2. * cell),
                    (read(x, y + cell) - read(x, y - cell)) / (2. * cell),
                );
                assert!(
                    slope.0.abs() < 0.02 && slope.1.abs() < 0.02,
                    "{out} px out of ({}, {}): slope {slope:?}",
                    node.x,
                    node.y
                );
                assert!((read(x, y) - trough).abs() < 0.2, "{}", read(x, y));
            }
        }
    }

    #[test]
    fn inner_steps_grow_with_the_hardest_settings() {
        let b = dock();
        assert_eq!(b.inner_steps(&BodyParams::WATER), 1);
        let hardest = BodyParams::from_controls(6_000., 1_200., 60., 3_000.);
        let m = b.inner_steps(&hardest);
        assert!((2..=8).contains(&m), "{m}");
        println!(
            "inner steps: water {}, honey {}, mercury {}, hardest {m}",
            b.inner_steps(&BodyParams::WATER),
            b.inner_steps(&BodyParams::HONEY),
            b.inner_steps(&BodyParams::MERCURY)
        );
    }
}
