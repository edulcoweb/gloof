//! Bringing an arbitrary seed color (from a wallpaper, an icon, a picker) inside the lightness and
//! chroma range a palette generator can keep legible.

use crate::space::{ACHROMATIC_CHROMA, Oklch, clamp_lenient, finite_or_zero};

/// Inclusive OKLCH bounds for a seed. Bounds given in the wrong order are reordered.
///
/// No default is provided on purpose: the range that keeps the design system's measured pairs
/// (night text on `--primary-500`, `--text-strong` on `--primary-600`) above their thresholds is
/// still to be measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeedBounds {
    pub lightness_min: f64,
    pub lightness_max: f64,
    pub chroma_min: f64,
    pub chroma_max: f64,
}

/// The result of [`clamp_seed`]: the color to apply and what changed, so that the difference
/// between the requested and the applied color can be shown rather than silent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClampedSeed {
    /// The applied color, inside the bounds (see [`clamp_seed`] for the exceptions) and the sRGB
    /// gamut.
    pub color: Oklch,
    /// `color` in 8-bit sRGB.
    pub rgb: [u8; 3],
    pub lightness_changed: bool,
    pub chroma_changed: bool,
}

/// Changes below this are rounding, not a clamp.
const CHANGE_EPSILON: f64 = 1e-6;

/// Limits the seed's lightness and chroma to `bounds`, keeping its hue, then fits it into sRGB.
///
/// Two cases cannot honor `chroma_min`: an achromatic seed (chroma below
/// [`crate::ACHROMATIC_CHROMA`]) keeps a zero chroma, since raising it would invent a hue; and the
/// gamut wins over the bounds, so a high `chroma_min` at a lightness where sRGB cannot reach it
/// gives the most chromatic displayable color. Non-finite fields are treated as 0.
pub fn clamp_seed(seed: Oklch, bounds: &SeedBounds) -> ClampedSeed {
    let original = Oklch {
        l: finite_or_zero(seed.l),
        c: finite_or_zero(seed.c).max(0.),
        h: finite_or_zero(seed.h),
    };
    let l = clamp_lenient(original.l, bounds.lightness_min, bounds.lightness_max);
    let c = if original.c < ACHROMATIC_CHROMA {
        0.
    } else {
        clamp_lenient(original.c, bounds.chroma_min, bounds.chroma_max).max(0.)
    };
    let color = Oklch {
        l,
        c,
        h: original.h,
    }
    .gamut_clip();
    ClampedSeed {
        color,
        rgb: color.to_srgb8(),
        lightness_changed: (color.l - original.l).abs() > CHANGE_EPSILON,
        chroma_changed: (color.c - original.c).abs() > CHANGE_EPSILON,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contrast::contrast_ratio;

    const BOUNDS: SeedBounds = SeedBounds {
        lightness_min: 0.55,
        lightness_max: 0.75,
        chroma_min: 0.08,
        chroma_max: 0.2,
    };

    #[test]
    fn a_seed_inside_the_bounds_is_untouched() {
        let orchid = Oklch::from_srgb8([0xb8, 0x53, 0xca]);
        let clamped = clamp_seed(orchid, &BOUNDS);
        assert_eq!(clamped.rgb, [0xb8, 0x53, 0xca]);
        assert!(!clamped.lightness_changed && !clamped.chroma_changed);
    }

    #[test]
    fn extreme_seeds_are_brought_in_and_reported() {
        // Pale yellow: too light, keep the hue.
        let pale = Oklch::from_srgb8([0xff, 0xf8, 0xa0]);
        let clamped = clamp_seed(pale, &BOUNDS);
        assert!(clamped.lightness_changed);
        assert!((clamped.color.l - 0.75).abs() < 1e-9);
        assert!((clamped.color.h - pale.h).abs() < 1e-9);
        // Night text on the result reaches AA once lightness is bounded.
        assert!(contrast_ratio([0x14, 0x12, 0x1c], clamped.rgb) > 4.5);

        // Deep, very saturated blue: too dark and too chromatic.
        let navy = Oklch::from_srgb8([0x10, 0x00, 0xff]);
        let clamped = clamp_seed(navy, &BOUNDS);
        assert!(clamped.lightness_changed && clamped.chroma_changed);
        assert!((clamped.color.l - 0.55).abs() < 1e-9);
        assert!(clamped.color.c <= 0.2 + 1e-9);
    }

    #[test]
    fn grays_stay_gray_and_odd_input_stays_finite() {
        let gray = clamp_seed(Oklch::from_srgb8([0x80; 3]), &BOUNDS);
        assert_eq!(gray.color.c, 0.);
        let [r, g, b] = gray.rgb;
        assert!(r == g && g == b);

        let reversed = SeedBounds {
            lightness_min: 0.75,
            lightness_max: 0.55,
            chroma_min: f64::NAN,
            chroma_max: 0.2,
        };
        let odd = clamp_seed(Oklch::new(f64::NAN, 0.3, 30.), &reversed);
        assert!(odd.color.l.is_finite() && odd.color.c.is_finite() && odd.color.h.is_finite());
        assert!((odd.color.l - 0.55).abs() < 1e-9);
    }

    #[test]
    fn the_gamut_wins_over_a_chroma_floor_it_cannot_reach() {
        let bounds = SeedBounds {
            lightness_min: 0.98,
            lightness_max: 1.,
            chroma_min: 0.2,
            chroma_max: 0.3,
        };
        let clamped = clamp_seed(Oklch::new(0.99, 0.25, 250.), &bounds);
        assert!(clamped.color.is_in_srgb_gamut());
        assert!(clamped.color.c < 0.2);
        assert!(clamped.chroma_changed);
    }
}
