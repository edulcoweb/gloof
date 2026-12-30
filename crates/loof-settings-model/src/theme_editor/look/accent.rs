//! The palette of Foundations: what the accent gives each step of the primary scale and each
//! status color, whether a value still follows it, and the writes of `Match the accent`.
//!
//! ```text
//! Palette                                  ▮ #e78b84
//!   Accent scale      [200][300][400][(500)][600][700]     ⛓̸300: set by hand
//!   Status colors     ● OK ● Warning ● Error ● Info        [x] Match the accent
//!   Planes            Background  Surface  Raised
//!   Text              Strong  Body  Muted
//! ```
//!
//! A step follows the accent when its value is what the accent gives it, within one rounding step per
//! channel (the generator and a Theme written by hand round differently): the generator's value when
//! the 500 is written somewhere in the stack, the registry default otherwise (the default scale is
//! the default accent's). A status color follows when it is what the generator gives.
//!
//! # Performance
//!
//! One generation of the palette per call (a few microseconds, OKLCH on ten colors) and map lookups.
//! The view calls these once per draft version, never per paint.

use super::reading::hex_of;
use super::source::LookInput;
use crate::engine::{self, EngineResult, Values};
use crate::theme_editor::palette::palette_writes;

/// The accent: the 500 step, which the other steps are generated from.
pub const ACCENT: &str = "palette.primary.500";

/// The primary scale, the accent among them.
pub const STEPS: [&str; 6] = [
    "palette.primary.200",
    "palette.primary.300",
    "palette.primary.400",
    ACCENT,
    "palette.primary.600",
    "palette.primary.700",
];

/// The four status colors `Match the accent` writes.
pub const STATUS: [&str; 4] = [
    "palette.feedback.ok",
    "palette.feedback.warn",
    "palette.feedback.danger",
    "palette.feedback.info",
];

/// The planes the panel shows. Overlay has no effect and stays in All settings.
pub const PLANES: [&str; 3] = [
    "palette.plane.bg",
    "palette.plane.surface",
    "palette.plane.raised",
];

/// The text colors the panel shows.
pub const TEXTS: [&str; 3] = [
    "palette.text.strong",
    "palette.text.default",
    "palette.text.muted",
];

/// The contrast a text needs on a plane (WCAG AA, normal text).
pub const TEXT_CONTRAST: f64 = 4.5;

/// A step of the scale, as its tile names it: `300`.
pub fn step_number(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

/// `#rrggbb[aa]` as its four channels, alpha 255 when absent.
fn channels(hex: &str) -> Option<[u8; 4]> {
    let digits = hex.trim().strip_prefix('#')?;
    if !(digits.len() == 6 || digits.len() == 8) {
        return None;
    }
    let at = |i: usize| u8::from_str_radix(digits.get(i..i + 2)?, 16).ok();
    Some([
        at(0)?,
        at(2)?,
        at(4)?,
        if digits.len() == 8 { at(6)? } else { 255 },
    ])
}

/// Two colors are the same within one rounding step per channel.
pub fn same_color(a: &str, b: &str) -> bool {
    match (channels(a), channels(b)) {
        (Some(a), Some(b)) => a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1),
        _ => false,
    }
}

/// The accent is written somewhere in the stack (the copy, the Theme under it, a layer).
fn accent_written(input: &LookInput<'_>) -> bool {
    input.stacked().contains_key(ACCENT)
}

/// What the generator gives from the current accent: `(id, hex)` for the scale and the statuses.
fn generated(input: &LookInput<'_>) -> Vec<(String, String)> {
    input
        .effective(ACCENT)
        .and_then(|value| hex_of(&value))
        .map(|anchor| palette_writes(input.registry(), &anchor))
        .unwrap_or_default()
}

/// What the accent gives the step or the status color `id`; `None` for any other key.
pub fn accent_gives(input: &LookInput<'_>, id: &str) -> Option<String> {
    let step = STEPS.contains(&id);
    if !step && !STATUS.contains(&id) {
        return None;
    }
    if id == ACCENT {
        return input.effective(ACCENT).and_then(|value| hex_of(&value));
    }
    if step && !accent_written(input) {
        return input
            .registry()
            .param(id)
            .map(|param| param.default.clone());
    }
    generated(input)
        .into_iter()
        .find(|(generated, _)| generated == id)
        .map(|(_, hex)| hex)
}

/// The value `raw` of the step or status `id` is what the accent gives it. An alias or an expression
/// is not a free color, and counts as following.
pub fn follows_accent_raw(input: &LookInput<'_>, id: &str, raw: &str) -> bool {
    let (Some(written), Some(gives)) = (hex_of(raw), accent_gives(input, id)) else {
        return true;
    };
    same_color(&written, &gives)
}

/// The step or status `id` follows the accent, on the stacked values.
pub fn follows_accent(input: &LookInput<'_>, id: &str) -> bool {
    input
        .effective(id)
        .is_none_or(|value| follows_accent_raw(input, id, &value))
}

/// The steps the edited document sets by hand: written there, and no longer what the
/// accent gives. The accent itself is never one.
pub fn hand_steps(input: &LookInput<'_>) -> Vec<&'static str> {
    STEPS
        .into_iter()
        .filter(|id| *id != ACCENT && input.values().contains_key(*id))
        .filter(|id| !follows_accent(input, id))
        .collect()
}

/// `Match the accent` is on: the four status colors are what the accent gives.
pub fn status_match(input: &LookInput<'_>) -> bool {
    STATUS.iter().all(|id| follows_accent(input, id))
}

/// `Match the accent`, turned on (the four colors the accent gives) or off (the four keys removed:
/// back to the default).
pub fn status_writes(input: &LookInput<'_>, on: bool) -> EngineResult<Values> {
    let registry = input.registry();
    let mut next = input.values().clone();
    if on {
        for (id, hex) in generated(input) {
            if STATUS.contains(&id.as_str()) {
                next = engine::set_value(registry, &next, &id, &hex)?;
            }
        }
    } else {
        for id in STATUS {
            next = engine::reset(&next, id);
        }
    }
    Ok(next)
}

/// What the sentence after a write of the palette says, from the values `before` the gesture to those
/// after it: `300 regenerated too` when a new accent took steps set by hand,
/// `Status colors no longer match the accent` when a status set by hand turned the switch off.
/// `None`: the usual sentence.
pub fn palette_sentence(before: &LookInput<'_>, after: &LookInput<'_>, id: &str) -> Option<String> {
    if id == ACCENT {
        let (was, is) = (hand_steps(before), hand_steps(after));
        let taken: Vec<&str> = was
            .into_iter()
            .filter(|step| !is.contains(step))
            .map(step_number)
            .collect();
        return (!taken.is_empty()).then(|| format!("{} regenerated too", taken.join(", ")));
    }
    (STATUS.contains(&id) && status_match(before) && !status_match(after))
        .then(|| "Status colors no longer match the accent".to_owned())
}

/// The relative luminance of an opaque `#rrggbb` (WCAG 2).
fn luminance(hex: &str) -> Option<f64> {
    let [r, g, b, _] = channels(hex)?;
    let linear = |channel: u8| {
        let value = f64::from(channel) / 255.;
        if value <= 0.039_28 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    Some(0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b))
}

/// The contrast ratio of two opaque colors; `None` for a translucent one, which the wallpaper under
/// it decides.
pub fn contrast(a: &str, b: &str) -> Option<f64> {
    let opaque = |hex: &str| channels(hex).is_some_and(|[.., alpha]| alpha == 255);
    if !opaque(a) || !opaque(b) {
        return None;
    }
    let (a, b) = (luminance(a)?, luminance(b)?);
    Some((a.max(b) + 0.05) / (a.min(b) + 0.05))
}

/// The worst text on Surface or Raised under [`TEXT_CONTRAST`], as the alert says it:
/// `Muted text reads at 3.7:1 on Surface, under 4.5:1`. `None` when every text passes. A pair it
/// cannot measure is left out: a reference, or a translucent color (Daylight's planes).
pub fn contrast_alert(input: &LookInput<'_>) -> Option<String> {
    let registry = input.registry();
    let color = |id: &str| input.effective(id).and_then(|value| hex_of(&value));
    let mut worst: Option<(f64, &str, &str)> = None;
    for text in TEXTS {
        for plane in ["palette.plane.surface", "palette.plane.raised"] {
            let Some(ratio) = color(text)
                .zip(color(plane))
                .and_then(|(t, p)| contrast(&t, &p))
            else {
                continue;
            };
            if ratio < TEXT_CONTRAST && worst.is_none_or(|(least, ..)| ratio < least) {
                worst = Some((ratio, text, plane));
            }
        }
    }
    let (ratio, text, plane) = worst?;
    let label = |id: &str| {
        registry
            .param(id)
            .map_or_else(|| id.to_owned(), |param| param.label.clone())
    };
    Some(format!(
        "{} reads at {ratio:.1}:1 on {}, under {TEXT_CONTRAST}:1",
        label(text),
        label(plane)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_the_same_within_one_rounding_step() {
        assert!(same_color("#eb9992", "#ec9992"));
        assert!(same_color("#EB9992", "#eb9992"));
        assert!(!same_color("#eb9992", "#ed9992"));
        assert!(!same_color("#fbfaf729", "#fbfaf7"), "the alpha counts");
        assert!(!same_color("{palette.primary.500}", "#b853ca"));
    }

    #[test]
    fn contrast_is_the_wcag_ratio() {
        let ratio = contrast("#8a8f9e", "#323642").unwrap();
        assert!((ratio - 3.73).abs() < 0.01, "{ratio}");
        assert!((contrast("#000000", "#ffffff").unwrap() - 21.).abs() < 1e-9);
        assert_eq!(contrast("#ffffff", "#fbfaf729"), None, "translucent");
    }

    #[test]
    fn a_step_is_named_by_its_number() {
        assert_eq!(step_number("palette.primary.300"), "300");
    }
}
