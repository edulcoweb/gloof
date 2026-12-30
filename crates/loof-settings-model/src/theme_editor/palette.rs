//! The harmonized palette generator (Accent, Palette section of the Theme editor): port of
//! `generatePrimaryPalette` and `generateHarmonizedPalette` of `assets/shared/color.js`.
//!
//! From an anchor color, the generator produces the primary scale (`--primary-200` to
//! `--primary-700`) and the four feedback colors (`--ok`, `--warn`, `--danger`, `--info`) in OKLCH,
//! then serializes them as hexadecimal. The names are those of the legacy CSS properties: it is up
//! to the caller to translate them to canonical ids via `Param::aliases` ([`id_for_css_name`]).

use crate::registry::Registry;

/// An OKLCH color: lightness 0 to 1, chroma, hue in degrees, alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
    pub alpha: f64,
}

fn normalize_hue(value: f64) -> f64 {
    value.rem_euclid(360.)
}

fn linear_from_srgb(value: f64) -> f64 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_from_linear(value: f64) -> f64 {
    if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    }
}

fn srgb_to_oklch(red: f64, green: f64, blue: f64, alpha: f64) -> Oklch {
    let (r, g, b) = (
        linear_from_srgb(red),
        linear_from_srgb(green),
        linear_from_srgb(blue),
    );
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_702_5 * b).cbrt();
    let lightness = 0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s;
    let a = 1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s;
    let b_axis = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s;
    Oklch {
        l: lightness,
        c: a.hypot(b_axis),
        h: normalize_hue(b_axis.atan2(a).to_degrees()),
        alpha,
    }
}

fn linear_srgb_from_oklch(color: Oklch, chroma: f64) -> (f64, f64, f64) {
    let angle = color.h.to_radians();
    let a = chroma * angle.cos();
    let b = chroma * angle.sin();
    let l = color.l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m = color.l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s = color.l - 0.089_484_177_5 * a - 1.291_485_548 * b;
    let (l3, m3, s3) = (l.powi(3), m.powi(3), s.powi(3));
    (
        4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3,
        -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701 * s3,
    )
}

/// The three sRGB channels (0 to 1) of an OKLCH color, chroma reduced until it fits in the gamut.
fn oklch_to_srgb(color: Oklch) -> (f64, f64, f64) {
    let in_gamut = |value: f64| (-0.000_01..=1.000_01).contains(&value);
    let chroma = color.c;
    let mut linear = linear_srgb_from_oklch(color, chroma);
    if ![linear.0, linear.1, linear.2].into_iter().all(in_gamut) {
        let (mut low, mut high) = (0., chroma);
        for _ in 0..18 {
            let candidate = (low + high) / 2.;
            let rgb = linear_srgb_from_oklch(color, candidate);
            if [rgb.0, rgb.1, rgb.2].into_iter().all(in_gamut) {
                low = candidate;
            } else {
                high = candidate;
            }
        }
        linear = linear_srgb_from_oklch(color, low);
    }
    (
        srgb_from_linear(linear.0).clamp(0., 1.),
        srgb_from_linear(linear.1).clamp(0., 1.),
        srgb_from_linear(linear.2).clamp(0., 1.),
    )
}

/// Reads `#rrggbb` (or `#rrggbbaa`) as OKLCH.
pub fn parse_hex(text: &str) -> Option<Oklch> {
    let digits = text.trim().strip_prefix('#')?;
    if !(digits.len() == 6 || digits.len() == 8) || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).map(f64::from);
    let alpha = if digits.len() == 8 {
        channel(6).ok()? / 255.
    } else {
        1.
    };
    Some(srgb_to_oklch(
        channel(0).ok()? / 255.,
        channel(2).ok()? / 255.,
        channel(4).ok()? / 255.,
        alpha,
    ))
}

/// `#rrggbb` (alpha is not written: palettes are opaque).
pub fn to_hex(color: Oklch) -> String {
    let (r, g, b) = oklch_to_srgb(color);
    let byte = |channel: f64| (channel * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// The primary scale and the feedback colors, in the JS order: `(CSS name, value)`.
pub fn harmonized_palette(anchor: &str) -> Option<Vec<(&'static str, String)>> {
    let seed = parse_hex(anchor)?;
    let seed = Oklch { alpha: 1., ..seed };
    let lighter = |mix: f64, chroma: f64| Oklch {
        l: seed.l + (1. - seed.l) * mix,
        c: seed.c * chroma,
        ..seed
    };
    let darker = |mix: f64, chroma: f64| Oklch {
        l: seed.l * (1. - mix),
        c: seed.c * chroma,
        ..seed
    };
    let lightness = (seed.l + (1. - seed.l) * 0.12).clamp(0.58, 0.78);
    let chroma = (seed.c * 0.72).clamp(0.1, 0.18);
    let semantic = |hue: f64| {
        to_hex(Oklch {
            l: lightness,
            c: chroma,
            h: hue,
            alpha: 1.,
        })
    };
    Some(vec![
        ("--primary-200", to_hex(lighter(0.58, 0.42))),
        ("--primary-300", to_hex(lighter(0.35, 0.68))),
        ("--primary-400", to_hex(lighter(0.16, 0.88))),
        ("--primary-500", to_hex(seed)),
        ("--primary-600", to_hex(darker(0.13, 0.92))),
        ("--primary-700", to_hex(darker(0.27, 0.78))),
        ("--ok", semantic(150.)),
        ("--warn", semantic(85.)),
        ("--danger", semantic(25.)),
        ("--info", semantic(240.)),
    ])
}

/// The canonical id of the parameter of which `name` is an old name (`--primary-500` gives
/// `palette.primary.500`): same matching as `themeIdForCssName`, on the whole alias.
pub fn id_for_css_name<'a>(registry: &'a Registry, name: &str) -> Option<&'a str> {
    registry
        .params()
        .iter()
        .find(|param| param.aliases.iter().any(|alias| alias == name))
        .map(|param| param.id.as_str())
}

/// The writes that "Apply palette" makes into the draft: `(canonical id, value)`.
pub fn palette_writes(registry: &Registry, anchor: &str) -> Vec<(String, String)> {
    palette_writes_scoped(registry, anchor, true)
}

/// The writes of Accent color: the primary scale, and the status colors (`--ok`, `--warn`,
/// `--danger`, `--info`) only when `with_status` (the switch `Harmonize status colors`).
pub fn palette_writes_scoped(
    registry: &Registry,
    anchor: &str,
    with_status: bool,
) -> Vec<(String, String)> {
    harmonized_palette(anchor)
        .into_iter()
        .flatten()
        .filter(|(name, _)| with_status || name.starts_with("--primary-"))
        .filter_map(|(name, value)| {
            id_for_css_name(registry, name).map(|id| (id.to_owned(), value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_survives_the_oklch_round_trip() {
        for hex in [
            "#b853ca", "#000000", "#ffffff", "#336699", "#47c78a", "#e8b34b",
        ] {
            let color = parse_hex(hex).unwrap();
            assert_eq!(to_hex(color), hex, "{hex}");
        }
        assert!(parse_hex("b853ca").is_none());
        assert!(parse_hex("#b853c").is_none());
        assert!(parse_hex("#zzzzzz").is_none());
    }

    #[test]
    fn the_anchor_is_the_five_hundred_step_and_the_scale_runs_light_to_dark() {
        let palette = harmonized_palette("#b853ca").unwrap();
        let names: Vec<&str> = palette.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "--primary-200",
                "--primary-300",
                "--primary-400",
                "--primary-500",
                "--primary-600",
                "--primary-700",
                "--ok",
                "--warn",
                "--danger",
                "--info"
            ]
        );
        let value = |name: &str| palette.iter().find(|(n, _)| *n == name).unwrap().1.clone();
        assert_eq!(value("--primary-500"), "#b853ca");
        let l = |name: &str| parse_hex(&value(name)).unwrap().l;
        assert!(l("--primary-200") > l("--primary-300"));
        assert!(l("--primary-300") > l("--primary-400"));
        assert!(l("--primary-400") > l("--primary-500"));
        assert!(l("--primary-500") > l("--primary-600"));
        assert!(l("--primary-600") > l("--primary-700"));
    }

    #[test]
    fn the_feedback_colors_share_one_lightness_and_follow_their_hue() {
        let palette = harmonized_palette("#3366ff").unwrap();
        let color =
            |name: &str| parse_hex(&palette.iter().find(|(n, _)| *n == name).unwrap().1).unwrap();
        let (ok, warn, danger, info) = (
            color("--ok"),
            color("--warn"),
            color("--danger"),
            color("--info"),
        );
        assert!((ok.l - warn.l).abs() < 0.01 && (warn.l - danger.l).abs() < 0.01);
        assert!((ok.h - 150.).abs() < 6.);
        assert!((danger.h - 25.).abs() < 6.);
        assert!((info.h - 240.).abs() < 6.);
        assert!(harmonized_palette("not a color").is_none());
    }

    #[test]
    fn every_generated_name_maps_to_a_canonical_id_of_the_real_registry() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        let writes = palette_writes(&registry, "#b853ca");
        assert_eq!(writes.len(), 10, "{writes:?}");
        assert!(writes.iter().any(|(id, _)| id == "palette.primary.500"));
        assert!(writes.iter().all(|(id, _)| registry.param(id).is_some()));
    }

    #[test]
    fn the_status_colors_are_written_only_when_asked() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        let primary = palette_writes_scoped(&registry, "#b853ca", false);
        assert_eq!(primary.len(), 6, "{primary:?}");
        assert!(
            primary
                .iter()
                .all(|(id, _)| id.starts_with("palette.primary."))
        );
        let all = palette_writes_scoped(&registry, "#b853ca", true);
        assert_eq!(all, palette_writes(&registry, "#b853ca"));
        assert_eq!(all.len(), 10);
    }
}
