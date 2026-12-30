//! The warp of a popup: what a pose cannot say of how a popup comes and goes.
//!
//! A pose ([`crate::popup_motion::Pose`]: an opacity, a scale, an offset) draws a zoom, a slide and
//! a fade. A genie is none of them, nor is a popup that spins, tilts, waves or folds. [`Deform`] is
//! the settings of those movements: each is a component of its own, off at its neutral value, and
//! they all combine with one another and with the pose. No component is a mode: an effect is the
//! numbers one chooses.
//!
//! - the **funnel**: the surface is cut in strips across the way to its origin. Its two sides bend
//!   toward the origin, where they stand `neck` of its width apart, over the first
//!   [`Deform::bend_end`] of the time, and the surface travels `travel` of the way into the origin
//!   from [`Deform::slide_start`] on: the end near the origin stops there, the far one goes on.
//!   Played backwards, the far end comes out first and lands alone, then the rest unrolls;
//! - the **rotation**, in the plane, and the **tilt**, out of it (seen in perspective), about the
//!   point the zoom scales about;
//! - the **waves**: the strips slide sideways along a sine that runs down the surface;
//! - the **folds**: the surface folds like a fan toward the side of its origin.
//!
//! `gone` is how far the popup is from its place: 0 in place, 1 at the start of an entrance.
//!
//! The strips are computed once, for an origin above the surface (a smaller y): [`Side`] turns the
//! three other cases into that one, and the glass shader does the same (`glass_pass`, `warp_*`).
//! [`Strip::source`] is the very function the shader runs for each pixel; [`Strip::place`] is its
//! inverse, for whoever draws an outline.

use crate::popup_motion::Pose;

/// How many widths of the funnel a [`Strip`] carries from its origin to the far end of the surface:
/// the shader reads the curve from them.
pub const PROFILE: usize = 16;

/// The settings of a warp. Every component is off at the value [`Deform::NEUTRAL`] gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deform {
    /// The width of the surface at its origin, a share of its own: 1 does not bend it, 0 is a point.
    pub neck: f32,
    /// How far the surface travels into its origin, a share of the way: 0 stays, 1 goes all in.
    pub travel: f32,
    /// The shape of the sides between the origin and the far end of the surface: `x1, y1, x2, y2`
    /// of a cubic Bézier curve, from the neck (0) to the full width (1) along the way.
    pub curve: [f32; 4],
    /// The share of the time at which the sides are fully bent, above 0.
    pub bend_end: f32,
    /// The share of the time at which the surface starts to travel, below 1.
    pub slide_start: f32,
    /// The angle the surface is turned by in its plane when it is gone, degrees.
    pub rotation: f32,
    /// Whole turns added to it: a spin.
    pub turns: f32,
    /// The angles the surface is tilted by when it is gone, about its horizontal and its vertical
    /// axis, degrees.
    pub tilt_x: f32,
    pub tilt_y: f32,
    /// How far the eye is from the surface, px: the nearer, the stronger the perspective of a tilt.
    pub perspective: f32,
    /// How far the waves push the strips sideways when the surface is gone, px.
    pub wave_amplitude: f32,
    /// How many waves stand along the surface, and how many pass during the movement.
    pub wave_count: f32,
    pub wave_speed: f32,
    /// How many folds the surface has: below 1 it does not fold.
    pub fold_count: f32,
    /// How much a fold comes forward, a share of the width.
    pub fold_depth: f32,
}

impl Deform {
    /// Straight sides: a cone.
    pub const STRAIGHT: [f32; 4] = [0., 0., 1., 1.];
    /// An S: the sides leave the origin and reach the surface along its axis.
    pub const SMOOTH: [f32; 4] = [0.45, 0., 0.55, 1.];
    /// The sides stay narrow for long, then flare.
    pub const SHARP: [f32; 4] = [0.55, 0.06, 0.68, 0.19];

    /// Nothing is warped.
    pub const NEUTRAL: Self = Self {
        neck: 1.,
        travel: 0.,
        curve: Self::SMOOTH,
        bend_end: 0.5,
        slide_start: 0.4,
        rotation: 0.,
        turns: 0.,
        tilt_x: 0.,
        tilt_y: 0.,
        perspective: 800.,
        wave_amplitude: 0.,
        wave_count: 2.,
        wave_speed: 1.,
        fold_count: 0.,
        fold_depth: 0.3,
    };

    /// The genie of macOS, as its recreations time it: the two movements overlap for a tenth.
    pub const GENIE: Self = Self {
        neck: 0.08,
        travel: 1.,
        ..Self::NEUTRAL
    };

    /// The magic lamp of the Linux desktops: a point, sides that flare late, no overlap.
    pub const MAGIC_LAMP: Self = Self {
        neck: 0.,
        travel: 1.,
        curve: Self::SHARP,
        bend_end: 0.25,
        slide_start: 0.25,
        ..Self::NEUTRAL
    };

    /// The bounds of the settings.
    pub const MIN_BEND_END: f32 = 0.05;
    pub const MAX_SLIDE_START: f32 = 0.95;
    pub const MAX_ROTATION: f32 = 180.;
    pub const MAX_TURNS: f32 = 3.;
    pub const MAX_TILT: f32 = 90.;
    pub const MIN_PERSPECTIVE: f32 = 200.;
    pub const MAX_PERSPECTIVE: f32 = 2_000.;
    pub const MAX_WAVE_AMPLITUDE: f32 = 60.;
    pub const MAX_WAVE_COUNT: f32 = 6.;
    pub const MAX_WAVE_SPEED: f32 = 4.;
    pub const MAX_FOLDS: f32 = 12.;

    /// Does the funnel move anything?
    pub fn funnels(&self) -> bool {
        self.neck < 1. || self.travel > 0.
    }

    /// Does the surface fold?
    pub fn folds(&self) -> bool {
        self.fold_count >= 1.
    }

    /// Is every component off? A pose then says all there is to draw.
    pub fn is_neutral(&self) -> bool {
        !self.funnels()
            && !self.folds()
            && self.rotation == 0.
            && self.turns == 0.
            && self.tilt_x == 0.
            && self.tilt_y == 0.
            && self.wave_amplitude <= 0.
    }

    /// The box a surface at `place` may be drawn in at any instant of its warp (left, top, right,
    /// bottom): what a stage must hold. `slide` is how far the pose slides it and `overshoot` how
    /// far past its size a bounce takes it, as a share of that size.
    pub fn reach(&self, place: Place, slide: f32, overshoot: f32) -> [f32; 4] {
        let [left, top, right, bottom] = place.rect;
        let mut reach = place.rect;
        let mut hold = |(x, y): (f32, f32), by: f32| {
            reach = [
                reach[0].min(x - by),
                reach[1].min(y - by),
                reach[2].max(x + by),
                reach[3].max(y + by),
            ];
        };
        // The pose scales about the pivot, which may stand outside the surface (the pointer).
        hold(place.pivot, 0.);
        if self.funnels() {
            hold(place.origin, 0.);
        }
        let turns = self.rotation != 0. || self.turns != 0.;
        let tilts = self.tilt_x != 0. || self.tilt_y != 0.;
        if turns || tilts {
            // Any corner may come anywhere on its circle about the pivot; a tilt seen from close
            // brings its near side forward, wider than it is.
            let far = [(left, top), (right, top), (right, bottom), (left, bottom)]
                .into_iter()
                .map(|(x, y)| (x - place.pivot.0).hypot(y - place.pivot.1))
                .fold(0., f32::max);
            hold(place.pivot, far * if tilts { 1.5 } else { 1. });
        }
        let size = (reach[2] - reach[0]).max(reach[3] - reach[1]);
        let room = self.wave_amplitude.max(0.) * place.unit
            + slide.abs()
            + overshoot.max(0.) * size
            + 2. * place.unit;
        [
            reach[0] - room,
            reach[1] - room,
            reach[2] + room,
            reach[3] + room,
        ]
    }

    /// The widths of the funnel, [`PROFILE`] of them from the origin (0) to the far end (1).
    pub fn profile(&self) -> [f32; PROFILE] {
        let [x1, y1, x2, y2] = self.curve;
        let curve = crate::easing::CubicBezier(
            x1.clamp(0., 1.),
            y1.clamp(0., 1.),
            x2.clamp(0., 1.),
            y2.clamp(0., 1.),
        );
        let mut profile = [0.; PROFILE];
        for (index, width) in profile.iter_mut().enumerate() {
            *width = curve
                .ease(index as f32 / (PROFILE - 1) as f32)
                .clamp(0., 1.);
        }
        profile[0] = 0.;
        profile[PROFILE - 1] = 1.;
        profile
    }
}

/// The side of the surface its origin lies on: the frame the strips are computed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

impl Side {
    /// The number the shader knows it by.
    pub const fn code(self) -> f32 {
        match self {
            Self::Top => 1.,
            Self::Bottom => 2.,
            Self::Left => 3.,
            Self::Right => 4.,
        }
    }

    /// The side of `rect` (left, top, right, bottom) the point `origin` is beyond, the one it is
    /// furthest beyond; for a point inside, the side it is nearest to.
    pub fn of(rect: [f32; 4], origin: (f32, f32)) -> Self {
        let beyond = [
            (rect[1] - origin.1, Self::Top),
            (origin.1 - rect[3], Self::Bottom),
            (rect[0] - origin.0, Self::Left),
            (origin.0 - rect[2], Self::Right),
        ];
        beyond
            .into_iter()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(Self::Top, |(_, side)| side)
    }

    /// A point of the screen in the frame where this side is the top.
    pub fn to_frame(self, p: (f32, f32)) -> (f32, f32) {
        match self {
            Self::Top => p,
            Self::Bottom => (p.0, -p.1),
            Self::Left => (p.1, p.0),
            Self::Right => (p.1, -p.0),
        }
    }

    /// The inverse of [`Self::to_frame`].
    pub fn from_frame(self, q: (f32, f32)) -> (f32, f32) {
        match self {
            Self::Top => q,
            Self::Bottom => (q.0, -q.1),
            Self::Left => (q.1, q.0),
            Self::Right => (-q.1, q.0),
        }
    }

    /// `rect` (left, top, right, bottom on the screen) in that frame, as left, top, right, bottom
    /// there.
    pub fn rect_to_frame(self, rect: [f32; 4]) -> [f32; 4] {
        let a = self.to_frame((rect[0], rect[1]));
        let b = self.to_frame((rect[2], rect[3]));
        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
    }
}

/// How far each component of a warp is gone from rest, 0 (in place) to 1: they need not move
/// together (`crate::popup_score`, where each plays on its own range of the time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gone {
    pub funnel: f32,
    pub rotation: f32,
    pub tilt: f32,
    pub waves: f32,
    pub folds: f32,
}

impl Gone {
    pub const REST: Self = Self::all(0.);

    /// Every component as far gone as the others.
    pub const fn all(gone: f32) -> Self {
        Self {
            funnel: gone,
            rotation: gone,
            tilt: gone,
            waves: gone,
            folds: gone,
        }
    }

    fn clamped(self) -> Self {
        Self {
            funnel: self.funnel.clamp(0., 1.),
            rotation: self.rotation.clamp(0., 1.),
            tilt: self.tilt.clamp(0., 1.),
            waves: self.waves.clamp(0., 1.),
            folds: self.folds.clamp(0., 1.),
        }
    }
}

/// Where a warp happens: the surface in place, the point it comes from, and the point its pose
/// scales, turns and tilts about, all on the screen, in the pixels `unit` of which make a px of the
/// settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// Left, top, right, bottom.
    pub rect: [f32; 4],
    pub origin: (f32, f32),
    pub pivot: (f32, f32),
    pub unit: f32,
}

type Matrix = [[f32; 3]; 3];

const IDENTITY: Matrix = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

/// A surface at one instant of its warp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    pub side: Side,
    /// The widths of the funnel from the origin to the far end, see [`Deform::profile`].
    pub profile: [f32; PROFILE],
    /// The surface in place: left, top, right, bottom in the frame of `side`.
    pub rect: [f32; 4],
    /// The y of the origin in the frame, at or above the top of the surface.
    pub origin: f32,
    /// Where the end near the origin and the far end of the surface are drawn, y in the frame.
    pub near: f32,
    pub far: f32,
    /// The left and right ends of the funnel at the origin, x in the frame.
    pub neck: (f32, f32),
    /// The waves: how far they push a strip, how many stand along the surface, and where they are
    /// in their run (turns).
    pub wave: [f32; 3],
    /// The folds: how many (0 is none), how far one comes forward, and the cosine and the sine of
    /// the angle they are folded by.
    pub fold: [f32; 4],
    /// The pose, the rotation and the tilt as one projection about `pivot`, from the surface to
    /// the screen, and back.
    pub forward: Matrix,
    pub inverse: Matrix,
    /// The point of the screen the projection is about, and where the pose slides it to.
    pub pivot: (f32, f32),
    pub placed: (f32, f32),
    pub opacity: f32,
}

impl Strip {
    /// The surface at `place`, `gone` from its place by `deform`, at `pose`.
    pub fn at(deform: &Deform, place: Place, pose: Pose, gone: f32) -> Self {
        Self::at_each(deform, place, pose, Gone::all(gone))
    }

    /// [`Self::at`], each component of the warp gone by its own share.
    pub fn at_each(deform: &Deform, place: Place, pose: Pose, each: Gone) -> Self {
        let each = each.clamped();
        let gone = each.funnel;
        let side = Side::of(place.rect, place.origin);
        let rect = side.rect_to_frame(place.rect);
        let (ox, oy) = side.to_frame(place.origin);
        let oy = oy.min(rect[1]);
        let bend = (gone / deform.bend_end.max(Deform::MIN_BEND_END)).clamp(0., 1.);
        let start = deform.slide_start.clamp(0., Deform::MAX_SLIDE_START);
        let slide = ((gone - start) / (1. - start)).clamp(0., 1.) * deform.travel.clamp(0., 1.);
        let travel = rect[3] - oy;
        // The neck holds the origin: at 1 it is the surface's own sides, at 0 a point.
        let neck = deform.neck.clamp(0., 1.);
        let ox = ox.clamp(rect[0], rect[2]);
        let ends = (ox + (rect[0] - ox) * neck, ox + (rect[2] - ox) * neck);
        let unit = place.unit.max(0.01);
        let angle = each.folds * std::f32::consts::FRAC_PI_2;
        let folds = if deform.folds() {
            deform.fold_count.min(Deform::MAX_FOLDS).floor()
        } else {
            0.
        };
        let forward = projection(deform, pose, each.rotation, each.tilt, unit);
        Self {
            side,
            profile: deform.profile(),
            rect,
            origin: oy,
            near: (rect[1] - slide * travel).max(oy),
            far: rect[3] - slide * travel,
            neck: (
                rect[0] + bend * (ends.0 - rect[0]),
                rect[2] + bend * (ends.1 - rect[2]),
            ),
            wave: [
                deform.wave_amplitude.clamp(0., Deform::MAX_WAVE_AMPLITUDE) * unit * each.waves,
                deform.wave_count,
                deform.wave_speed * (1. - each.waves),
            ],
            fold: [
                folds,
                deform.fold_depth.clamp(0., 1.),
                angle.cos(),
                angle.sin(),
            ],
            forward,
            inverse: inverted(forward),
            pivot: place.pivot,
            placed: (
                place.pivot.0 + pose.offset.0 * unit,
                place.pivot.1 + pose.offset.1 * unit,
            ),
            opacity: pose.opacity.clamp(0., 1.),
        }
    }

    /// The width of the funnel `t` of the way from the origin to the far end, 0 to 1: the profile,
    /// read as the shader reads it.
    pub fn width_at(&self, t: f32) -> f32 {
        let at = t.clamp(0., 1.) * (PROFILE - 1) as f32;
        let index = (at as usize).min(PROFILE - 2);
        let part = at - index as f32;
        self.profile[index] + (self.profile[index + 1] - self.profile[index]) * part
    }

    /// The left and right ends of the strip drawn at `y` of the frame.
    pub fn ends(&self, y: f32) -> (f32, f32) {
        let span = (self.rect[3] - self.origin).max(1.);
        let t = self.width_at((y - self.origin) / span);
        (
            self.neck.0 + t * (self.rect[0] - self.neck.0),
            self.neck.1 + t * (self.rect[2] - self.neck.1),
        )
    }

    /// How much wider a fold draws the strip `v` of the way down the folded surface.
    fn fold_width(&self, v: f32) -> f32 {
        let zig = (2. * (v * self.fold[0]).fract() - 1.).abs() * 2. - 1.;
        1. + self.fold[1] * self.fold[3] * zig * 0.5
    }

    /// How much light the strip `v` of the way down the folded surface keeps: every other face of
    /// a fold turns away from it. 1 without folds.
    pub fn shade(&self, v: f32) -> f32 {
        if self.fold[0] < 1. || (v * self.fold[0]).fract() < 0.5 {
            1.
        } else {
            1. - 0.35 * self.fold[1] * self.fold[3]
        }
    }

    /// How far the waves push the strip `v` of the way down the surface.
    fn wave_at(&self, v: f32) -> f32 {
        self.wave[0] * (std::f32::consts::TAU * (self.wave[1] * v + self.wave[2])).sin()
    }

    /// The point of the surface in place that is drawn at `p` of the screen, or `None` where
    /// nothing of it is drawn.
    pub fn source(&self, p: (f32, f32)) -> Option<(f32, f32)> {
        // Back through the pose, the rotation and the tilt.
        let (x, y, w) = applied(self.inverse, (p.0 - self.placed.0, p.1 - self.placed.1));
        if w <= 1e-4 {
            return None;
        }
        let q = self
            .side
            .to_frame((self.pivot.0 + x / w, self.pivot.1 + y / w));
        // Back through the funnel.
        let height = self.far - self.near;
        if height < 0.01 || q.1 < self.near || q.1 > self.far {
            return None;
        }
        let (left, right) = self.ends(q.1);
        if right - left < 0.01 || q.0 < left || q.0 > right {
            return None;
        }
        let [rest_left, top, rest_right, bottom] = self.rect;
        let mut v = (q.1 - self.near) / height;
        let mut x = rest_left + (q.0 - left) / (right - left) * (rest_right - rest_left);
        // Back through the waves.
        x -= self.wave_at(v);
        // Back through the folds.
        if self.fold[0] >= 1. {
            if self.fold[2] < 0.02 || v > self.fold[2] {
                return None;
            }
            v /= self.fold[2];
            let middle = (rest_left + rest_right) / 2.;
            x = middle + (x - middle) / self.fold_width(v);
        }
        if x < rest_left || x > rest_right {
            return None;
        }
        Some(self.side.from_frame((x, top + v * (bottom - top))))
    }

    /// Where the point `s` of the surface in place is drawn on the screen: the inverse of
    /// [`Self::source`], for an outline.
    pub fn place(&self, s: (f32, f32)) -> (f32, f32) {
        let [rest_left, top, rest_right, bottom] = self.rect;
        let (mut x, y) = self.side.to_frame(s);
        let mut v = (y - top) / (bottom - top).max(0.01);
        if self.fold[0] >= 1. {
            let middle = (rest_left + rest_right) / 2.;
            x = middle + (x - middle) * self.fold_width(v);
            v *= self.fold[2];
        }
        x += self.wave_at(v);
        let drawn = self.near + v * (self.far - self.near);
        let (left, right) = self.ends(drawn);
        let across = (x - rest_left) / (rest_right - rest_left).max(0.01);
        let q = self
            .side
            .from_frame((left + across * (right - left), drawn));
        let (x, y, w) = applied(self.forward, (q.0 - self.pivot.0, q.1 - self.pivot.1));
        let w = w.max(1e-4);
        (self.placed.0 + x / w, self.placed.1 + y / w)
    }

    /// Nothing of the surface moves: it is in place.
    pub fn at_rest(&self) -> bool {
        self.near == self.rect[1]
            && self.far == self.rect[3]
            && self.neck == (self.rect[0], self.rect[2])
            && self.wave[0] == 0.
            && (self.fold[0] < 1. || self.fold[3] == 0.)
            && self.forward == IDENTITY
            && self.placed == self.pivot
            && self.opacity == 1.
    }
}

/// The pose, the rotation (`turned` of it) and the tilt (`tilted` of it) of a surface gone from its
/// place, as a projection of the plane about its pivot: `(x, y, w)` of a point is drawn at
/// `(x / w, y / w)`.
fn projection(deform: &Deform, pose: Pose, turned: f32, tilted: f32, unit: f32) -> Matrix {
    let scale = pose.scale.max(0.001);
    let turn = ((deform
        .rotation
        .clamp(-Deform::MAX_ROTATION, Deform::MAX_ROTATION)
        + 360. * deform.turns.clamp(-Deform::MAX_TURNS, Deform::MAX_TURNS))
        * turned)
        .to_radians();
    let tilt =
        |degrees: f32| (degrees.clamp(-Deform::MAX_TILT, Deform::MAX_TILT) * tilted).to_radians();
    let (about_x, about_y) = (tilt(deform.tilt_x), tilt(deform.tilt_y));
    if scale == 1. && turn == 0. && about_x == 0. && about_y == 0. {
        return IDENTITY;
    }
    let eye = deform
        .perspective
        .clamp(Deform::MIN_PERSPECTIVE, Deform::MAX_PERSPECTIVE)
        * unit;
    // In the plane: the scale and the rotation.
    let (a, b) = (scale * turn.cos(), -scale * turn.sin());
    let (c, e) = (scale * turn.sin(), scale * turn.cos());
    let (sin_x, cos_x) = about_x.sin_cos();
    let (sin_y, cos_y) = about_y.sin_cos();
    // Out of it: tilted about the horizontal axis, then about the vertical one, and seen from `eye`.
    [
        [
            eye * (cos_y * a + sin_y * sin_x * c),
            eye * (cos_y * b + sin_y * sin_x * e),
            0.,
        ],
        [eye * cos_x * c, eye * cos_x * e, 0.],
        [
            sin_y * a - cos_y * sin_x * c,
            sin_y * b - cos_y * sin_x * e,
            eye,
        ],
    ]
}

fn applied(m: Matrix, p: (f32, f32)) -> (f32, f32, f32) {
    (
        m[0][0] * p.0 + m[0][1] * p.1 + m[0][2],
        m[1][0] * p.0 + m[1][1] * p.1 + m[1][2],
        m[2][0] * p.0 + m[2][1] * p.1 + m[2][2],
    )
}

/// The inverse of `m`, up to a factor (a projection has none to keep); nothing is drawn through a
/// matrix that has no inverse.
fn inverted(m: Matrix) -> Matrix {
    if m == IDENTITY {
        return IDENTITY;
    }
    let cofactor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let determinant =
        m[0][0] * cofactor(0, 0) + m[0][1] * cofactor(0, 1) + m[0][2] * cofactor(0, 2);
    if determinant.abs() < 1e-12 {
        return [[0.; 3]; 3];
    }
    let mut inverse = [[0.; 3]; 3];
    for (r, row) in inverse.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            *cell = cofactor(c, r) / determinant;
        }
    }
    // Scaled so that a point in front of the eye keeps a positive `w`.
    let sign = if inverse[2][2] < 0. { -1. } else { 1. };
    let size = inverse[2][2].abs().max(1e-12);
    inverse.map(|row| row.map(|cell| cell * sign / size))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECT: [f32; 4] = [100., 50., 400., 350.];
    const CENTER: (f32, f32) = (250., 200.);

    fn place(origin: (f32, f32)) -> Place {
        Place {
            rect: RECT,
            origin,
            pivot: CENTER,
            unit: 1.,
        }
    }

    fn strip(deform: &Deform, origin: (f32, f32), gone: f32) -> Strip {
        Strip::at(deform, place(origin), Pose::REST, gone)
    }

    fn near(a: (f32, f32), b: (f32, f32), by: f32) -> bool {
        (a.0 - b.0).abs() < by && (a.1 - b.1).abs() < by
    }

    #[test]
    fn the_reach_of_a_warp_holds_its_origin_its_turn_and_its_waves() {
        let inside = |reach: [f32; 4], (x, y): (f32, f32)| {
            reach[0] <= x && x <= reach[2] && reach[1] <= y && y <= reach[3]
        };
        // Off: the surface, and a little room.
        let still = Deform::NEUTRAL.reach(place((900., -300.)), 0., 0.);
        assert!(still[0] > 90. && still[1] > 40. && still[2] < 410. && still[3] < 360.);
        // A funnel reaches its origin, wherever it is.
        let genie = Deform::GENIE.reach(place((900., -300.)), 0., 0.);
        assert!(inside(genie, (900., -300.)));
        // A turn sweeps the circle of the corners about the pivot.
        let spin = Deform {
            turns: 1.,
            ..Deform::NEUTRAL
        };
        let reach = spin.reach(place(CENTER), 0., 0.);
        let far = 150f32.hypot(150.);
        assert!(
            inside(reach, (CENTER.0 - far, CENTER.1)) && inside(reach, (CENTER.0, CENTER.1 + far))
        );
        // Waves, a slide and a bounce each add their room.
        let waves = Deform {
            wave_amplitude: 30.,
            ..Deform::NEUTRAL
        };
        let reach = waves.reach(place(CENTER), 20., 0.1);
        assert!(reach[0] <= 100. - 30. - 20. - 30.);
    }

    #[test]
    fn a_surface_in_place_is_drawn_where_it_stands() {
        let strip = strip(&Deform::GENIE, (150., 20.), 0.);
        assert!(strip.at_rest());
        for p in [(100., 50.), (250., 200.), (400., 350.)] {
            assert!(near(strip.source(p).unwrap(), p, 1e-3));
            assert!(near(strip.place(p), p, 1e-3));
        }
        assert_eq!(strip.source((99., 200.)), None);
    }

    #[test]
    fn a_neutral_warp_moves_nothing_however_far_gone() {
        assert!(Deform::NEUTRAL.is_neutral());
        assert!(!Deform::GENIE.is_neutral());
        let strip = strip(&Deform::NEUTRAL, (150., 20.), 0.8);
        assert!(strip.at_rest());
        assert!(near(
            strip.source((123., 321.)).unwrap(),
            (123., 321.),
            1e-3
        ));
    }

    #[test]
    fn a_surface_all_gone_into_its_funnel_draws_nothing() {
        let strip = strip(&Deform::GENIE, (150., 20.), 1.);
        assert_eq!(strip.far, strip.origin);
        for y in 0..40 {
            assert_eq!(strip.source((150., y as f32 * 10.)), None);
        }
    }

    /// Opening is the warp played backwards: the far end comes out of the neck first and reaches
    /// its place alone, then the rest unrolls behind it.
    #[test]
    fn the_far_end_reaches_its_place_before_the_rest_unrolls() {
        let deform = Deform::GENIE;
        let origin = (150., 20.);
        // Just out of the origin: a sliver as wide as the neck, at the origin.
        let early = strip(&deform, origin, 0.97);
        let (left, right) = early.ends(early.origin);
        assert!((right - left - deform.neck * 300.).abs() < 1e-2);
        assert!(left <= 150. && right >= 150.);
        assert!(early.far - early.origin < 20. && early.near == early.origin);
        // When the slide ends (gone = slide_start) the far end is in place, the near one too, and
        // the sides are still bent at the origin end.
        let landed = strip(&deform, origin, deform.slide_start);
        assert_eq!((landed.near, landed.far), (RECT[1], RECT[3]));
        let (left, right) = landed.ends(RECT[1]);
        assert!(left > RECT[0] && right < RECT[2]);
        let (left, right) = landed.ends(RECT[3]);
        assert!((left - RECT[0]).abs() < 1e-3 && (right - RECT[2]).abs() < 1e-3);
        // Midway through the slide, the far end is on its way and the near end still in the neck.
        let midway = strip(&deform, origin, 0.7);
        assert_eq!(midway.near, midway.origin);
        assert!(midway.far > midway.origin && midway.far < RECT[3]);
    }

    #[test]
    fn a_full_neck_that_travels_slides_the_surface_out_of_sight_unbent() {
        let roll = Deform {
            travel: 1.,
            slide_start: 0.,
            ..Deform::NEUTRAL
        };
        let half = strip(&roll, (250., 50.), 0.5);
        assert_eq!(half.neck, (RECT[0], RECT[2]));
        assert_eq!((half.near, half.far), (50., 200.));
        // What is still seen is the far half of the surface.
        assert!(near(half.source((250., 125.)).unwrap(), (250., 200.), 1e-2));
    }

    #[test]
    fn the_four_sides_are_the_same_warp_turned() {
        assert_eq!(Side::of(RECT, (150., 20.)), Side::Top);
        assert_eq!(Side::of(RECT, (150., 400.)), Side::Bottom);
        assert_eq!(Side::of(RECT, (40., 200.)), Side::Left);
        assert_eq!(Side::of(RECT, (470., 200.)), Side::Right);
        for side in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
            let p = (123., -45.);
            assert_eq!(side.from_frame(side.to_frame(p)), p);
        }
        // From below, the surface leaves downwards: its top edge travels, its bottom one waits.
        let below = strip(&Deform::GENIE, (150., 400.), 0.7);
        assert_eq!(below.side, Side::Bottom);
        let drawn_top = below.side.from_frame((0., below.far)).1;
        assert!(drawn_top > RECT[1] && drawn_top < 400.);
        assert!(below.source((150., RECT[1] + 1.)).is_none());
        // From the left, the neck is a height.
        let left = strip(&Deform::GENIE, (40., 200.), 0.99);
        assert_eq!(left.side, Side::Left);
        assert!(left.source((43., 200.)).is_some());
        assert!(left.source((43., 300.)).is_none());
    }

    #[test]
    fn the_curves_run_from_the_origin_to_the_surface() {
        let with = |curve| Deform {
            curve,
            ..Deform::GENIE
        };
        for curve in [Deform::STRAIGHT, Deform::SMOOTH, Deform::SHARP] {
            let profile = with(curve).profile();
            assert_eq!((profile[0], profile[PROFILE - 1]), (0., 1.));
            assert!(profile.windows(2).all(|pair| pair[0] <= pair[1] + 1e-4));
        }
        let middle = |curve| strip(&with(curve), (150., 20.), 0.5).width_at(0.5);
        assert!((middle(Deform::STRAIGHT) - 0.5).abs() < 1e-3);
        assert!((middle(Deform::SMOOTH) - 0.5).abs() < 2e-2);
        assert!(middle(Deform::SHARP) < 0.2);
    }

    /// Whatever combines, a point drawn somewhere is found back where it came from.
    #[test]
    fn placing_a_point_and_finding_its_source_are_inverse() {
        let everything = Deform {
            neck: 0.4,
            travel: 0.6,
            rotation: 30.,
            turns: 0.5,
            tilt_x: 40.,
            tilt_y: -25.,
            wave_amplitude: 10.,
            fold_count: 4.,
            ..Deform::NEUTRAL
        };
        let pose = Pose {
            opacity: 0.6,
            scale: 0.7,
            offset: (12., -8.),
        };
        for deform in [
            Deform::GENIE,
            Deform {
                rotation: 90.,
                ..Deform::NEUTRAL
            },
            Deform {
                tilt_x: 60.,
                ..Deform::NEUTRAL
            },
            Deform {
                wave_amplitude: 20.,
                ..Deform::NEUTRAL
            },
            Deform {
                fold_count: 5.,
                ..Deform::NEUTRAL
            },
            everything,
        ] {
            let strip = Strip::at(&deform, place((150., 20.)), pose, 0.45);
            assert!(!strip.at_rest());
            assert_eq!(strip.opacity, 0.6);
            for s in [(250., 200.), (140., 120.), (360., 300.), (300., 90.)] {
                let drawn = strip.place(s);
                let back = strip
                    .source(drawn)
                    .unwrap_or_else(|| panic!("{deform:?}: {s:?} drawn at {drawn:?} is lost"));
                assert!(
                    near(back, s, 0.05),
                    "{deform:?}: {s:?} came back as {back:?}"
                );
            }
        }
    }

    #[test]
    fn a_rotation_turns_about_the_pivot_and_a_tilt_flattens_the_surface() {
        let quarter = Deform {
            rotation: 90.,
            ..Deform::NEUTRAL
        };
        let turned = strip(&quarter, (150., 20.), 1.);
        assert!(near(turned.place(CENTER), CENTER, 1e-3));
        // A quarter turn clockwise on the screen: the right of the surface goes down.
        assert!(near(turned.place((350., 200.)), (250., 300.), 1e-2));
        let tilted = strip(
            &Deform {
                tilt_x: 60.,
                ..Deform::NEUTRAL
            },
            (150., 20.),
            1.,
        );
        // Seen in perspective, one edge is wider than the other, and the surface is lower.
        let width = |y: f32| tilted.place((400., y)).0 - tilted.place((100., y)).0;
        assert!((width(50.) - width(350.)).abs() > 10.);
        let height = tilted.place((250., 350.)).1 - tilted.place((250., 50.)).1;
        assert!(height < 300. * 0.75, "{height}");
    }

    #[test]
    fn folds_close_toward_the_origin_and_waves_push_the_strips_sideways() {
        let folded = strip(
            &Deform {
                fold_count: 4.,
                ..Deform::NEUTRAL
            },
            (250., 20.),
            0.5,
        );
        // Half way gone, the surface is folded to cos 45° of its height, from its top.
        let bottom = folded.place((250., 350.)).1;
        assert!(
            (bottom - (50. + 300. * 0.5f32.sqrt())).abs() < 0.1,
            "{bottom}"
        );
        assert!(folded.source((250., 340.)).is_none());
        assert!(folded.shade(0.05) == 1. && folded.shade(0.2) < 1.);
        let waved = strip(
            &Deform {
                wave_amplitude: 20.,
                wave_count: 1.,
                wave_speed: 0.,
                ..Deform::NEUTRAL
            },
            (250., 20.),
            1.,
        );
        // A quarter of the way down a single wave, a strip is pushed by the whole amplitude.
        assert!(near(waved.place((250., 125.)), (270., 125.), 1e-2));
        assert!(near(waved.place((250., 50.)), (250., 50.), 1e-2));
    }
}
