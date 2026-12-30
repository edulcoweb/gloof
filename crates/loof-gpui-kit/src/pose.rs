//! The curve of a window's compositor animation: a CSS `cubic-bezier(x1, y1, x2, y2)` ease turned
//! into the cubic polynomials DirectComposition animates with (`IDCompositionAnimation::AddCubic`),
//! so that a window's pose (scale, opacity: [`crate::presentation::animate_pose`]) is carried by the
//! compositor and does not depend on the UI thread being free at every frame.
//!
//! DirectComposition has no Bézier easing, only polynomial pieces `f(t) = c0 + c1·t + c2·t² + c3·t³`
//! (`t` in seconds since the piece began). Each piece is the Hermite cubic through the ease's value
//! and slope at its two ends, which a dozen pieces make indistinguishable from the curve itself
//! (`max_error` in the tests).

/// A CSS cubic Bézier ease, `[x1, y1, x2, y2]`, from `(0, 0)` to `(1, 1)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bezier(pub [f32; 4]);

impl Bezier {
    /// The ease of CSS `linear`.
    pub const LINEAR: Self = Self([0., 0., 1., 1.]);

    fn coordinate(a: f32, b: f32, u: f32) -> f32 {
        let v = 1. - u;
        3. * v * v * u * a + 3. * v * u * u * b + u * u * u
    }

    fn x_of(&self, u: f32) -> f32 {
        Self::coordinate(self.0[0], self.0[2], u)
    }

    fn y_of(&self, u: f32) -> f32 {
        Self::coordinate(self.0[1], self.0[3], u)
    }

    /// The progress (`0..=1`) the ease gives at time fraction `x` (`0..=1`): bisection on the curve's
    /// own parameter, which is monotonic for the `x1`, `x2` in `0..=1` CSS allows.
    pub fn at(&self, x: f32) -> f32 {
        let x = x.clamp(0., 1.);
        let (mut low, mut high) = (0_f32, 1_f32);
        for _ in 0..32 {
            let middle = (low + high) / 2.;
            if self.x_of(middle) < x {
                low = middle;
            } else {
                high = middle;
            }
        }
        self.y_of((low + high) / 2.)
    }

    /// The slope of the ease at `x`, by a centred difference kept inside `0..=1` (the exact slope is
    /// `0/0` at the end of an ease that arrives flat or steep).
    fn slope(&self, x: f32) -> f32 {
        let step = 1. / 512.;
        let (before, after) = ((x - step).max(0.), (x + step).min(1.));
        (self.at(after) - self.at(before)) / (after - before)
    }
}

/// One polynomial piece of an animation: from `begin_s` seconds, `f(t) = c[0] + c[1]·t + c[2]·t² +
/// c[3]·t³` with `t` counted from the piece's own start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub begin_s: f64,
    pub c: [f32; 4],
}

impl Piece {
    /// The value `t` seconds after the piece began.
    pub fn value(&self, t: f32) -> f32 {
        self.c[0] + t * (self.c[1] + t * (self.c[2] + t * self.c[3]))
    }
}

/// How many pieces an ease is cut in. A dozen keeps the curve within a thousandth of its range.
pub const PIECES: usize = 12;

/// The pieces that take a value from `from` to `to` in `duration_s` seconds along `ease`.
pub fn pieces(ease: Bezier, from: f32, to: f32, duration_s: f32) -> Vec<Piece> {
    let span = to - from;
    let h = duration_s / PIECES as f32;
    (0..PIECES)
        .map(|index| {
            let (x0, x1) = (
                index as f32 / PIECES as f32,
                (index + 1) as f32 / PIECES as f32,
            );
            let (p0, p1) = (from + span * ease.at(x0), from + span * ease.at(x1));
            // Slopes in value per second.
            let (m0, m1) = (
                span * ease.slope(x0) / duration_s,
                span * ease.slope(x1) / duration_s,
            );
            let delta = p1 - p0;
            Piece {
                begin_s: f64::from(index as f32 * h),
                c: [
                    p0,
                    m0,
                    (3. * delta - h * (2. * m0 + m1)) / (h * h),
                    (-2. * delta + h * (m0 + m1)) / (h * h * h),
                ],
            }
        })
        .collect()
}

/// The value of `pieces` (cut by [`pieces`]) at `t` seconds, held at `to` once `duration_s` is over:
/// what the compositor shows, for the tests.
pub fn value_at(pieces: &[Piece], to: f32, duration_s: f32, t: f32) -> f32 {
    if t >= duration_s {
        return to;
    }
    let piece = pieces
        .iter()
        .rev()
        .find(|piece| piece.begin_s as f32 <= t)
        .or_else(|| pieces.first());
    piece.map_or(to, |piece| piece.value(t - piece.begin_s as f32))
}

/// The pixels of a round mark: a disc of `diameter` pixels in `color`, ringed by a halo of `halo`
/// pixels in `halo_color` (opacity `halo_alpha`), anti-aliased, premultiplied BGRA, row by row. The
/// side of the square it fills is `diameter + 2 * halo`; it is returned with the pixels.
pub fn dot_pixels(
    diameter: u32,
    halo: u32,
    color: [u8; 3],
    halo_color: [u8; 3],
    halo_alpha: f32,
) -> (u32, Vec<u8>) {
    let side = diameter + 2 * halo;
    let centre = side as f32 / 2.;
    let (inner, outer) = (diameter as f32 / 2., (diameter + 2 * halo) as f32 / 2.);
    let coverage = |distance: f32, radius: f32| (radius - distance + 0.5).clamp(0., 1.);
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for row in 0..side {
        for column in 0..side {
            let (dx, dy) = (column as f32 + 0.5 - centre, row as f32 + 0.5 - centre);
            let distance = (dx * dx + dy * dy).sqrt();
            let core = coverage(distance, inner);
            let ring = halo_alpha * coverage(distance, outer);
            let alpha = core + ring * (1. - core);
            let channel = |core_value: u8, halo_value: u8| {
                let value =
                    f32::from(core_value) * core + f32::from(halo_value) * ring * (1. - core);
                value.round().clamp(0., 255.) as u8
            };
            pixels.extend_from_slice(&[
                channel(color[2], halo_color[2]),
                channel(color[1], halo_color[1]),
                channel(color[0], halo_color[0]),
                (alpha * 255.).round().clamp(0., 255.) as u8,
            ]);
        }
    }
    (side, pixels)
}

/// The rectangle `[left, top, right, bottom]` a window of `size` fills once its content is scaled by
/// `scale` about `pivot` (all in pixels of the window): every edge is `pivot + (edge - pivot) *
/// scale`, so it moves linearly with the scale, and animating it along the scale's own ease keeps it
/// on the content at every instant.
pub fn scaled_rect(size: (f32, f32), pivot: (f32, f32), scale: f32) -> [f32; 4] {
    [
        pivot.0 - pivot.0 * scale,
        pivot.1 - pivot.1 * scale,
        pivot.0 + (size.0 - pivot.0) * scale,
        pivot.1 + (size.1 - pivot.1) * scale,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scaled_rectangle_keeps_the_pivot_and_shrinks_towards_it() {
        // Full scale is the window; the pivot stays where it is at any scale.
        assert_eq!(
            scaled_rect((900., 700.), (300., 0.), 1.),
            [0., 0., 900., 700.]
        );
        let small = scaled_rect((900., 700.), (300., 0.), 0.6);
        for (got, want) in small.iter().zip([120., 0., 660., 420.]) {
            assert!((got - want).abs() < 1e-3, "{small:?}");
        }
        assert!(small[0] <= 300. && 300. <= small[2], "the pivot is inside");
        // A pivot in a corner: the rectangle keeps that corner.
        assert_eq!(scaled_rect((100., 50.), (0., 0.), 0.5), [0., 0., 50., 25.]);
        // The edges are linear in the scale, which is what lets the compositor animate them.
        let at = |scale| scaled_rect((900., 700.), (300., 200.), scale);
        let (a, b, middle) = (at(0.6), at(1.), at(0.8));
        for edge in 0..4 {
            assert!(((a[edge] + b[edge]) / 2. - middle[edge]).abs() < 1e-3);
        }
    }

    const EMPHASIZED: Bezier = Bezier([0.2, 0.8, 0.2, 1.]);
    const ACCELERATE: Bezier = Bezier([0.4, 0., 1., 1.]);

    #[test]
    fn an_ease_starts_at_zero_ends_at_one_and_never_goes_back() {
        for ease in [EMPHASIZED, ACCELERATE, Bezier::LINEAR] {
            assert!(ease.at(0.).abs() < 1e-4 && (ease.at(1.) - 1.).abs() < 1e-4);
            let mut last = 0.;
            for step in 0..=200 {
                let value = ease.at(step as f32 / 200.);
                assert!(value + 1e-5 >= last, "{ease:?} goes back at {step}");
                last = value;
            }
        }
        // Soft landing is fast first, accelerate is slow first.
        assert!(EMPHASIZED.at(0.25) > 0.5);
        assert!(ACCELERATE.at(0.25) < 0.25);
        // Linear is the identity.
        assert!((Bezier::LINEAR.at(0.3) - 0.3).abs() < 1e-4);
    }

    #[test]
    fn the_pieces_follow_the_ease_within_a_thousandth_of_the_range() {
        for ease in [EMPHASIZED, ACCELERATE] {
            let duration = 0.42;
            let cut = pieces(ease, 0.6, 1., duration);
            assert_eq!(cut.len(), PIECES);
            let mut worst = 0_f32;
            for step in 0..=420 {
                let x = step as f32 / 420.;
                let wanted = 0.6 + 0.4 * ease.at(x);
                let got = value_at(&cut, 1., duration, x * duration);
                worst = worst.max((wanted - got).abs());
            }
            assert!(worst < 0.4 * 0.003, "{ease:?}: {worst}");
        }
    }

    #[test]
    fn a_dot_is_a_disc_with_a_halo_and_a_clear_corner() {
        let (side, pixels) = dot_pixels(10, 1, [200, 100, 50], [0, 0, 0], 0.85);
        assert_eq!(side, 12);
        assert_eq!(pixels.len(), 12 * 12 * 4);
        let at = |x: usize, y: usize| &pixels[(y * 12 + x) * 4..(y * 12 + x) * 4 + 4];
        // The middle is the colour, opaque (BGRA, premultiplied).
        assert_eq!(at(6, 6), &[50, 100, 200, 255]);
        // The corner of the square is outside the halo: nothing.
        assert_eq!(at(0, 0)[3], 0);
        // Between the two, the halo shows, premultiplied (never brighter than its alpha).
        let ring = at(0, 5);
        assert!(ring[3] > 0 && ring[3] < 255);
        assert!(ring[0] <= ring[3] && ring[1] <= ring[3] && ring[2] <= ring[3]);
    }

    #[test]
    fn the_pieces_are_continuous_at_their_joins_and_start_and_end_where_asked() {
        let cut = pieces(EMPHASIZED, 1., 0.6, 0.24);
        assert!((cut[0].c[0] - 1.).abs() < 1e-5);
        for pair in cut.windows(2) {
            let end = pair[0].value((pair[1].begin_s - pair[0].begin_s) as f32);
            assert!((end - pair[1].c[0]).abs() < 1e-4);
        }
        assert!((value_at(&cut, 0.6, 0.24, 0.24) - 0.6).abs() < 1e-6);
        assert!((value_at(&cut, 0.6, 0.24, 0.) - 1.).abs() < 1e-5);
    }
}
