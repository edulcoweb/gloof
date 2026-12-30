//! WCAG 2.x relative luminance and contrast ratio.

use crate::space::srgb_to_linear;

/// WCAG AA for normal text.
pub const AA_TEXT: f64 = 4.5;
/// WCAG AA for large text and non-text elements (borders, icons).
pub const AA_LARGE_TEXT: f64 = 3.0;
/// WCAG AAA for normal text.
pub const AAA_TEXT: f64 = 7.0;

/// WCAG relative luminance of an 8-bit sRGB color, 0 (black) to 1 (white).
///
/// Uses the IEC sRGB threshold (0.04045) rather than the 0.03928 of the original WCAG text; the
/// two differ by less than 1e-4 on any 8-bit value.
pub fn relative_luminance(rgb: [u8; 3]) -> f64 {
    let [r, g, b] = rgb.map(|channel| srgb_to_linear(f64::from(channel) / 255.));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG contrast ratio between two colors, 1 (identical) to 21 (black on white); symmetric.
pub fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (light, dark) = if la >= lb { (la, lb) } else { (lb, la) };
    (light + 0.05) / (dark + 0.05)
}

/// The candidate with the highest contrast against `background`, with its ratio; the first one
/// wins a tie. `None` when `candidates` is empty.
pub fn most_contrasting(background: [u8; 3], candidates: &[[u8; 3]]) -> Option<(usize, f64)> {
    candidates
        .iter()
        .enumerate()
        .map(|(index, &candidate)| (index, contrast_ratio(background, candidate)))
        .fold(None, |best, (index, ratio)| match best {
            Some((_, best_ratio)) if best_ratio >= ratio => best,
            _ => Some((index, ratio)),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_ratios() {
        let (black, white) = ([0, 0, 0], [255, 255, 255]);
        assert!((contrast_ratio(black, white) - 21.).abs() < 1e-9);
        assert!((contrast_ratio(white, black) - 21.).abs() < 1e-9);
        assert!((contrast_ratio(white, white) - 1.).abs() < 1e-12);
        // #767676 is the classic lightest gray passing AA on white (4.54:1); #777777 fails (4.48:1).
        let passing = contrast_ratio([0x76; 3], white);
        let failing = contrast_ratio([0x77; 3], white);
        assert!((passing - 4.54).abs() < 0.01, "{passing}");
        assert!((failing - 4.48).abs() < 0.01, "{failing}");
        assert!(passing >= AA_TEXT && failing < AA_TEXT);
        assert!((relative_luminance([255, 0, 0]) - 0.2126).abs() < 1e-9);
    }

    #[test]
    fn picks_the_most_contrasting_candidate() {
        let night = [0x14, 0x12, 0x1c];
        let candidates = [[0x50, 0x50, 0x50], [0xff, 0xff, 0xff], [0xff, 0xff, 0xff]];
        assert_eq!(
            most_contrasting(night, &candidates).map(|(i, _)| i),
            Some(1)
        );
        assert_eq!(most_contrasting(night, &[]), None);
    }
}
