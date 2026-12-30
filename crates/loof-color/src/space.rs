//! Color spaces: sRGB (encoded), linear sRGB, OKLab and OKLCH.
//!
//! The OKLab matrices are Björn Ottosson's published ones ("A perceptual color space for image
//! processing", 2020), with the sRGB → LMS matrix already combined with the sRGB → XYZ (D65)
//! matrix, exactly as in his reference C++ code. They are the same constants as the private ones of
//! `loof-settings-model`'s `theme_editor/palette.rs`, which keeps working unchanged.

/// Below this OKLCH chroma a color is treated as achromatic: its hue is meaningless and set to 0.
///
/// The OKLab matrices leave a residual chroma of about 1e-8 on 8-bit grays, while the least
/// chromatic non-gray 8-bit color (one channel off by one) is around 1e-3.
pub const ACHROMATIC_CHROMA: f64 = 1e-5;

/// Linear-light tolerance used to decide whether a color is inside the sRGB gamut. The 10-digit
/// matrices leave up to about 1.3e-7 of overshoot on 8-bit colors (pure green comes back with a
/// blue of -1e-7); one 8-bit step near black is about 3e-4 in linear light.
const GAMUT_EPSILON: f64 = 1e-6;

/// Decodes one sRGB channel (0 to 1) to linear light (IEC 61966-2-1 transfer function).
///
/// Finite inputs always give finite outputs; values outside 0 to 1 are extended (negative values
/// stay on the linear segment).
pub fn srgb_to_linear(encoded: f64) -> f64 {
    if encoded <= 0.040_45 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    }
}

/// Encodes one linear-light channel back to sRGB (0 to 1); the inverse of [`srgb_to_linear`].
pub fn linear_to_srgb(linear: f64) -> f64 {
    if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1. / 2.4) - 0.055
    }
}

/// A color in OKLab: perceived lightness `l` (0 black to 1 white) and the opponent axes `a`
/// (green to red) and `b` (blue to yellow).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklab {
    pub l: f64,
    pub a: f64,
    pub b: f64,
}

/// A color in OKLCH, the polar form of OKLab: lightness `l` (0 to 1), chroma `c` (0 for grays,
/// about 0.37 at most inside sRGB) and hue `h` in degrees (0 to 360, 0 for achromatic colors).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

impl Oklab {
    /// From linear sRGB (each channel 0 to 1 inside the gamut).
    pub fn from_linear_srgb([r, g, b]: [f64; 3]) -> Self {
        let l = 0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b;
        let m = 0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b;
        let s = 0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_702_5 * b;
        Self::from_lms([l, m, s])
    }

    /// From CIE XYZ under D65 (Y = 1 for the reference white), with Ottosson's M1 matrix.
    pub fn from_xyz_d65([x, y, z]: [f64; 3]) -> Self {
        let l = 0.818_933_010_1 * x + 0.361_866_742_4 * y - 0.128_859_713_7 * z;
        let m = 0.032_984_543_6 * x + 0.929_311_871_5 * y + 0.036_145_638_7 * z;
        let s = 0.048_200_301_8 * x + 0.264_366_269_1 * y + 0.633_851_707 * z;
        Self::from_lms([l, m, s])
    }

    /// Cone responses to OKLab (cube root, then Ottosson's M2 matrix).
    fn from_lms([l, m, s]: [f64; 3]) -> Self {
        let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
        Self {
            l: 0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
            a: 1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
            b: 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
        }
    }

    /// From sRGB-encoded channels (0 to 1).
    pub fn from_srgb([r, g, b]: [f64; 3]) -> Self {
        Self::from_linear_srgb([srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b)])
    }

    /// From an 8-bit sRGB color.
    pub fn from_srgb8(rgb: [u8; 3]) -> Self {
        Self::from_srgb(rgb.map(|channel| f64::from(channel) / 255.))
    }

    /// To linear sRGB, **without** gamut mapping: channels may fall outside 0 to 1.
    pub fn to_linear_srgb(self) -> [f64; 3] {
        let l = self.l + 0.396_337_777_4 * self.a + 0.215_803_757_3 * self.b;
        let m = self.l - 0.105_561_345_8 * self.a - 0.063_854_172_8 * self.b;
        let s = self.l - 0.089_484_177_5 * self.a - 1.291_485_548 * self.b;
        let (l, m, s) = (l.powi(3), m.powi(3), s.powi(3));
        [
            4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
            -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
            -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
        ]
    }

    /// The polar form. Chroma below [`ACHROMATIC_CHROMA`] is snapped to 0 with a hue of 0, so
    /// grays never carry a noise hue.
    pub fn to_oklch(self) -> Oklch {
        let c = self.a.hypot(self.b);
        if c < ACHROMATIC_CHROMA {
            return Oklch {
                l: self.l,
                c: 0.,
                h: 0.,
            };
        }
        Oklch {
            l: self.l,
            c,
            h: self.b.atan2(self.a).to_degrees().rem_euclid(360.),
        }
    }
}

/// Non-finite values (NaN, infinities) become 0, so no NaN can leave this crate.
pub(crate) fn finite_or_zero(value: f64) -> f64 {
    if value.is_finite() { value } else { 0. }
}

/// `value` limited to `[low, high]`, never panicking (unlike `f64::clamp`): reversed bounds are
/// reordered and a NaN bound is ignored.
pub(crate) fn clamp_lenient(value: f64, low: f64, high: f64) -> f64 {
    let (low, high) = if low <= high {
        (low, high)
    } else {
        (high, low)
    };
    value.max(low).min(high)
}

impl Oklch {
    pub fn new(l: f64, c: f64, h: f64) -> Self {
        Self { l, c, h }
    }

    /// From an 8-bit sRGB color.
    pub fn from_srgb8(rgb: [u8; 3]) -> Self {
        Oklab::from_srgb8(rgb).to_oklch()
    }

    /// The rectangular form.
    pub fn to_oklab(self) -> Oklab {
        let angle = self.h.to_radians();
        Oklab {
            l: self.l,
            a: self.c * angle.cos(),
            b: self.c * angle.sin(),
        }
    }

    /// Whether the color is displayable in sRGB (with a tiny tolerance for rounding).
    pub fn is_in_srgb_gamut(self) -> bool {
        let inside = |channel: f64| (-GAMUT_EPSILON..=1. + GAMUT_EPSILON).contains(&channel);
        self.to_oklab().to_linear_srgb().into_iter().all(inside)
    }

    /// The closest displayable color of the same lightness and hue: non-finite fields become 0,
    /// lightness is limited to 0 to 1, hue normalized to 0 to 360, then chroma is reduced (by
    /// bisection) until the color fits sRGB. This is the "preserve lightness and hue" gamut clip
    /// that Ottosson describes; it never raises chroma.
    pub fn gamut_clip(self) -> Oklch {
        let l = clamp_lenient(finite_or_zero(self.l), 0., 1.);
        let c = finite_or_zero(self.c).max(0.);
        let h = finite_or_zero(self.h).rem_euclid(360.);
        if l <= 0. || l >= 1. {
            return Oklch { l, c: 0., h };
        }
        let candidate = Oklch { l, c, h };
        if candidate.is_in_srgb_gamut() {
            return candidate;
        }
        let (mut low, mut high) = (0., c);
        for _ in 0..40 {
            let middle = (low + high) / 2.;
            if (Oklch { l, c: middle, h }).is_in_srgb_gamut() {
                low = middle;
            } else {
                high = middle;
            }
        }
        Oklch { l, c: low, h }
    }

    /// The 8-bit sRGB color, after [`Oklch::gamut_clip`].
    pub fn to_srgb8(self) -> [u8; 3] {
        let linear = self.gamut_clip().to_oklab().to_linear_srgb();
        linear.map(|channel| {
            let encoded = clamp_lenient(linear_to_srgb(channel), 0., 1.);
            (encoded * 255.).round() as u8
        })
    }
}

/// `#rrggbb`, lowercase.
pub fn to_hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Reads `#rrggbb` (surrounding whitespace allowed, any case).
pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().strip_prefix('#')?;
    if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f64, expected: f64, tolerance: f64) -> bool {
        (actual - expected).abs() <= tolerance
    }

    /// Ottosson's table of reference values (XYZ D65 → OKLab), three decimals as published.
    #[test]
    fn xyz_matches_ottosson_reference_table() {
        let table = [
            ([0.950, 1.000, 1.089], [1.000, 0.000, 0.000]),
            ([1.000, 0.000, 0.000], [0.450, 1.236, -0.019]),
            ([0.000, 1.000, 0.000], [0.922, -0.671, 0.263]),
            ([0.000, 0.000, 1.000], [0.153, -1.415, -0.449]),
        ];
        for (xyz, [l, a, b]) in table {
            let lab = Oklab::from_xyz_d65(xyz);
            assert!(close(lab.l, l, 5e-4), "{xyz:?} L {}", lab.l);
            assert!(close(lab.a, a, 5e-4), "{xyz:?} a {}", lab.a);
            assert!(close(lab.b, b, 5e-4), "{xyz:?} b {}", lab.b);
        }
    }

    /// sRGB primaries in OKLCH as published by CSS Color 4 and its reference implementations.
    #[test]
    fn srgb_primaries_match_css_color_4_values() {
        let table = [
            ([255, 0, 0], [0.627_955, 0.257_683, 29.233_9]),
            ([0, 255, 0], [0.866_440, 0.294_827, 142.495]),
            ([0, 0, 255], [0.452_014, 0.313_214, 264.052]),
            ([255, 255, 255], [1.0, 0.0, 0.0]),
            ([0, 0, 0], [0.0, 0.0, 0.0]),
        ];
        for (rgb, [l, c, h]) in table {
            let color = Oklch::from_srgb8(rgb);
            assert!(close(color.l, l, 1e-4), "{rgb:?} L {}", color.l);
            assert!(close(color.c, c, 1e-4), "{rgb:?} C {}", color.c);
            assert!(close(color.h, h, 1e-2), "{rgb:?} H {}", color.h);
        }
    }

    #[test]
    fn transfer_function_matches_reference_points() {
        assert!(close(srgb_to_linear(0.5), 0.214_041_1, 1e-7));
        assert!(close(srgb_to_linear(0.04), 0.04 / 12.92, 1e-12));
        assert!(close(linear_to_srgb(0.214_041_1), 0.5, 1e-7));
        assert_eq!(srgb_to_linear(0.), 0.);
        assert!(close(srgb_to_linear(1.), 1., 1e-12));
        for step in 0..=1000 {
            let value = f64::from(step) / 1000.;
            assert!(close(linear_to_srgb(srgb_to_linear(value)), value, 1e-12));
        }
    }

    #[test]
    fn every_gray_and_a_sample_of_colors_round_trip_exactly() {
        for value in 0..=255u8 {
            let gray = [value; 3];
            let color = Oklch::from_srgb8(gray);
            assert_eq!(color.c, 0., "{gray:?}");
            assert_eq!(color.to_srgb8(), gray);
        }
        for r in (0..=255u8).step_by(15) {
            for g in (0..=255u8).step_by(17) {
                for b in (0..=255u8).step_by(51) {
                    let rgb = [r, g, b];
                    let color = Oklch::from_srgb8(rgb);
                    assert!(color.is_in_srgb_gamut(), "{rgb:?}");
                    assert_eq!(color.to_srgb8(), rgb);
                }
            }
        }
    }

    #[test]
    fn gamut_clip_keeps_lightness_and_hue_and_never_yields_nan() {
        let wild = Oklch::new(0.7, 0.5, 145.);
        assert!(!wild.is_in_srgb_gamut());
        let clipped = wild.gamut_clip();
        assert!(clipped.is_in_srgb_gamut());
        assert_eq!(clipped.l, 0.7);
        assert_eq!(clipped.h, 145.);
        assert!(clipped.c < 0.5 && clipped.c > 0.1);

        for odd in [
            Oklch::new(f64::NAN, f64::NAN, f64::NAN),
            Oklch::new(f64::INFINITY, -3., f64::NEG_INFINITY),
            Oklch::new(-1., 2., -30.),
            Oklch::new(2., 2., 720.),
        ] {
            let clipped = odd.gamut_clip();
            assert!(clipped.l.is_finite() && clipped.c.is_finite() && clipped.h.is_finite());
            assert!(clipped.is_in_srgb_gamut(), "{odd:?}");
            let _ = odd.to_srgb8();
        }
        assert_eq!(Oklch::new(-1., 0.2, 10.).to_srgb8(), [0, 0, 0]);
        assert_eq!(Oklch::new(2., 0.2, 10.).to_srgb8(), [255, 255, 255]);
        assert_eq!(Oklch::new(0.5, 0.1, -30.).gamut_clip().h, 330.);
    }

    #[test]
    fn hex_helpers() {
        assert_eq!(parse_hex(" #B853ca "), Some([0xb8, 0x53, 0xca]));
        assert_eq!(to_hex([0xb8, 0x53, 0xca]), "#b853ca");
        for bad in ["b853ca", "#b853c", "#zzzzzz", "#b853ca00", ""] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }
}
