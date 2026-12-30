//! CSS `cubic-bezier(x1, y1, x2, y2)`, shared by the GPUI host (Dock, Bar and popup transitions)
//! and the Settings previews (Gloofy).

/// CSS `cubic-bezier(x1, y1, x2, y2)`, solved for x by Newton then bisection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubicBezier(pub f32, pub f32, pub f32, pub f32);

impl CubicBezier {
    /// "Pop" easing of the neighbors in `dock.html`.
    pub const POP: Self = Self(0.34, 1.56, 0.64, 1.);
    /// "Emphasized" easing of the design system: a fast start that settles softly.
    pub const EMPHASIZED: Self = Self(0.2, 0., 0., 1.);
    /// `ease`: wave release on grab.
    pub const EASE: Self = Self(0.25, 0.1, 0.25, 1.);
    /// `ease-out` : `--wave-easing`.
    pub const EASE_OUT: Self = Self(0., 0., 0.58, 1.);
    /// Grouping animation of the Effect: a slight overshoot as the container opens.
    pub const GROUP: Self = Self(0.2, 1.1, 0.3, 1.);

    fn curve(a: f32, b: f32, t: f32) -> f32 {
        let u = 1. - t;
        3. * u * u * t * a + 3. * u * t * t * b + t * t * t
    }

    pub fn ease(self, x: f32) -> f32 {
        let x = x.clamp(0., 1.);
        let Self(x1, y1, x2, y2) = self;
        let mut t = x;
        for _ in 0..8 {
            let error = Self::curve(x1, x2, t) - x;
            let u = 1. - t;
            let slope = 3. * u * u * x1 + 6. * u * t * (x2 - x1) + 3. * t * t * (1. - x2);
            if error.abs() < 1e-6 || slope.abs() < 1e-6 {
                break;
            }
            t = (t - error / slope).clamp(0., 1.);
        }
        let (mut low, mut high) = (0., 1.);
        for _ in 0..24 {
            let error = Self::curve(x1, x2, t) - x;
            if error.abs() < 1e-6 {
                break;
            }
            if error > 0. {
                high = t;
            } else {
                low = t;
            }
            t = (low + high) / 2.;
        }
        Self::curve(y1, y2, t)
    }
}
