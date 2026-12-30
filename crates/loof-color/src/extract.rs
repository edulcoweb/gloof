//! Palette extraction: RGBA8 pixels in, ranked colorful swatches out.

use std::cmp::Ordering;

use crate::space::{Oklch, clamp_lenient, finite_or_zero};
use crate::wu::Histogram;

/// Hard ceiling on [`Options::max_samples`]: keeps every histogram moment far inside `i64` and
/// every weight sum exactly representable in `f64`.
pub const MAX_SAMPLES_CAP: u32 = 1 << 22;

/// Tuning of [`extract`]. The defaults are provisional starting points (see the crate docs); the
/// final constants are to be set on a reference set of icons and wallpapers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// At most this many pixels are read, on a regular grid (default 4096, capped at
    /// [`MAX_SAMPLES_CAP`], at least 1). A 4K wallpaper then costs about what an icon costs.
    pub max_samples: u32,
    /// Pixels whose alpha is below this are ignored; the others weigh their alpha (default 32).
    pub alpha_floor: u8,
    /// Number of clusters the quantizer may produce, 1 to 256 (default 12).
    pub max_colors: usize,
    /// Clusters whose OKLCH chroma is below this are grays and never become swatches (default
    /// 0.03).
    pub chroma_floor: f64,
    /// Clusters weighing less than this share of the counted pixels are noise (default 0.01).
    pub share_floor: f64,
    /// Chroma at which the chroma term of the score is full (default 0.15). Above it, more chroma
    /// earns nothing more, so a vivid speck cannot beat a large, clearly colored area.
    pub chroma_target: f64,
    /// Weight of the population term in the score, 0 to 1; the chroma term gets the rest
    /// (default 0.7).
    pub share_weight: f64,
    /// Swatches closer than this in hue (degrees) are one candidate: the score of each counts the
    /// population of its hue neighbors, and only the best of a neighborhood is returned
    /// (default 15).
    pub min_hue_distance: f64,
    /// Number of swatches wanted, best first (default 5; 1 for an icon color, 3 to 5 for wallpaper
    /// candidates). 0 is allowed and returns none.
    pub wanted: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_samples: 4096,
            alpha_floor: 32,
            max_colors: 12,
            chroma_floor: 0.03,
            share_floor: 0.01,
            chroma_target: 0.15,
            share_weight: 0.7,
            min_hue_distance: 15.,
            wanted: 5,
        }
    }
}

/// One extracted color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swatch {
    /// Mean color of the cluster, 8-bit sRGB.
    pub rgb: [u8; 3],
    /// The same color in OKLCH.
    pub oklch: Oklch,
    /// Share of the counted (alpha-weighted) pixels in this cluster, 0 to 1. Grays count in the
    /// total, so the shares of the swatches do not have to add up to 1.
    pub share: f64,
    /// Ranking score, higher is better. Compare ranks, not values: the formula may be tuned.
    pub score: f64,
}

/// The distance in OKLab under which [`extract_wallpaper`] takes two swatches for one color: two
/// colors this far apart are told apart at a glance, any closer they read as one.
pub const WALLPAPER_COLOR_DISTANCE: f64 = 0.08;

/// How many swatches [`extract_wallpaper`] returns at most.
pub const WALLPAPER_WANTED: usize = 3;

/// The result of [`extract`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extraction {
    /// Best first, at most [`Options::wanted`], hues at least [`Options::min_hue_distance`] apart
    /// (or colors at least the distance of [`extract_apart`] apart, for that function).
    pub swatches: Vec<Swatch>,
    /// True when no color passed the filters: gray, white, black or transparent image, or an empty
    /// one. Independent of `wanted`. The function never invents a fallback color; the caller knows
    /// its own (a fixed token for an icon, no proposal for a wallpaper).
    pub monochrome: bool,
    /// Pixels read on the sampling grid.
    pub sampled: u32,
    /// Sampled pixels that passed the alpha filter.
    pub counted: u32,
}

/// The pixel buffer does not match the stated size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    /// `pixels.len()` must be `width * height * 4`.
    BufferSize {
        expected: Option<usize>,
        actual: usize,
    },
}

impl std::fmt::Display for InputError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BufferSize {
                expected: Some(expected),
                actual,
            } => write!(formatter, "expected {expected} RGBA bytes, got {actual}"),
            Self::BufferSize {
                expected: None,
                actual,
            } => write!(formatter, "image size overflows, got {actual} bytes"),
        }
    }
}

impl std::error::Error for InputError {}

/// The grid step that keeps the number of samples at or below `max_samples`.
fn grid_step(width: u64, height: u64, max_samples: u64) -> u64 {
    if width * height <= max_samples {
        return 1;
    }
    let mut step = ((width * height) as f64 / max_samples as f64)
        .sqrt()
        .floor() as u64;
    step = step.max(1);
    while width.div_ceil(step) * height.div_ceil(step) > max_samples {
        step += 1;
    }
    step
}

/// Circular distance between two hues, 0 to 180 degrees.
fn hue_distance(a: f64, b: f64) -> f64 {
    let difference = (a - b).rem_euclid(360.);
    difference.min(360. - difference)
}

fn packed([r, g, b]: [u8; 3]) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

/// Distance between two colors in OKLab.
fn color_distance(a: &Oklch, b: &Oklch) -> f64 {
    let (a, b) = (a.to_oklab(), b.to_oklab());
    ((a.l - b.l).powi(2) + (a.a - b.a).powi(2) + (a.b - b.b).powi(2)).sqrt()
}

/// Total order: score descending, then share descending, then packed RGB ascending. No tie
/// depends on iteration order.
fn rank(a: &Swatch, b: &Swatch) -> Ordering {
    b.score
        .total_cmp(&a.score)
        .then(b.share.total_cmp(&a.share))
        .then(packed(a.rgb).cmp(&packed(b.rgb)))
}

/// Extracts the ranked colorful swatches of an image, no two of them closer than
/// `min_color_distance` in OKLab.
///
/// The same as [`extract`], except for the last step: the near swatches are merged by their
/// distance in OKLab (lightness and the two opponent axes) and not by hue, so that a picture of one
/// hue still gives its light, middle and dark tones, which [`Options::min_hue_distance`] would
/// merge into one. The score counts the population of the neighborhood in the same sense (the
/// swatches within that distance, not within the hue distance), so that a broad tone outranks the
/// thin transition between two broad tones. A distance of 0 or less, or one that is not finite,
/// falls back to the separation by hue of [`extract`].
pub fn extract_apart(
    pixels: &[u8],
    width: u32,
    height: u32,
    options: &Options,
    min_color_distance: f64,
) -> Result<Extraction, InputError> {
    extract_with(
        pixels,
        width,
        height,
        options,
        finite_or_zero(min_color_distance).max(0.),
    )
}

/// The swatches of a wallpaper, as accent candidates: at most [`WALLPAPER_WANTED`] (three), kept
/// apart by [`WALLPAPER_COLOR_DISTANCE`] in OKLab (see [`extract_apart`]).
///
/// `chroma_floor` is 0.015, half the default of [`Options`]: a soft background (a beige, a
/// gray-brown, a dusty blue) has a chroma of 0.015 to 0.04, under the default's 0.03, and would
/// offer nothing. 0.015 is still far above the chroma a gray pixel keeps after a lossy codec (under
/// 0.005), so a gray picture still gives none.
pub fn extract_wallpaper(pixels: &[u8], width: u32, height: u32) -> Result<Extraction, InputError> {
    let options = Options {
        wanted: WALLPAPER_WANTED,
        chroma_floor: 0.015,
        ..Options::default()
    };
    extract_apart(pixels, width, height, &options, WALLPAPER_COLOR_DISTANCE)
}

/// Extracts the ranked colorful swatches of an image.
///
/// `pixels` is RGBA8, straight (not premultiplied) alpha, sRGB, row by row, `width * height * 4`
/// bytes. A zero width or height gives an empty, monochrome extraction.
///
/// Pipeline: grid sampling (at most [`Options::max_samples`] pixels, no randomness) → alpha
/// filter and alpha weighting → 5-bit histogram → Wu quantization into at most
/// [`Options::max_colors`] clusters → OKLCH filters (chroma, share) → score → total order → hue
/// de-duplication by hue → the first [`Options::wanted`].
///
/// Deterministic: the same input always gives the same output, on any machine (integer
/// arithmetic up to the clusters, then a fixed sequence of IEEE operations). When the image has
/// no more pixels than `max_samples`, the result depends only on the multiset of pixels: shuffling
/// them or adding a fully transparent frame changes nothing.
pub fn extract(
    pixels: &[u8],
    width: u32,
    height: u32,
    options: &Options,
) -> Result<Extraction, InputError> {
    extract_with(pixels, width, height, options, 0.)
}

/// [`extract`] and [`extract_apart`]: `min_color_distance` is 0 for the separation by hue.
fn extract_with(
    pixels: &[u8],
    width: u32,
    height: u32,
    options: &Options,
    min_color_distance: f64,
) -> Result<Extraction, InputError> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|count| count.checked_mul(4));
    if expected != Some(pixels.len()) {
        return Err(InputError::BufferSize {
            expected,
            actual: pixels.len(),
        });
    }
    let mut extraction = Extraction {
        monochrome: true,
        ..Extraction::default()
    };
    if width == 0 || height == 0 {
        return Ok(extraction);
    }

    let max_samples = u64::from(options.max_samples.clamp(1, MAX_SAMPLES_CAP));
    let (width, height) = (u64::from(width), u64::from(height));
    let step = grid_step(width, height, max_samples);
    // Sample the middle of each grid cell, so that a border never dominates.
    let first_x = (step / 2).min(width - 1);
    let first_y = (step / 2).min(height - 1);

    let mut histogram = Histogram::new();
    let mut total_weight: i64 = 0;
    for y in (first_y..height).step_by(step as usize) {
        for x in (first_x..width).step_by(step as usize) {
            let at = ((y * width + x) * 4) as usize;
            let [r, g, b, a] = [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]];
            extraction.sampled += 1;
            if a == 0 || a < options.alpha_floor {
                continue;
            }
            extraction.counted += 1;
            histogram.add([r, g, b], i64::from(a));
            total_weight += i64::from(a);
        }
    }
    if total_weight == 0 {
        return Ok(extraction);
    }

    let chroma_floor = finite_or_zero(options.chroma_floor);
    let share_floor = finite_or_zero(options.share_floor);
    let chroma_target = finite_or_zero(options.chroma_target);
    let share_weight = clamp_lenient(finite_or_zero(options.share_weight), 0., 1.);
    let min_hue_distance = clamp_lenient(finite_or_zero(options.min_hue_distance), 0., 180.);

    let mut candidates: Vec<Swatch> = histogram
        .quantize(options.max_colors.clamp(1, 256))
        .into_iter()
        .map(|cluster| {
            let rgb = cluster.mean();
            Swatch {
                rgb,
                oklch: Oklch::from_srgb8(rgb),
                share: cluster.weight as f64 / total_weight as f64,
                score: 0.,
            }
        })
        .filter(|swatch| swatch.oklch.c >= chroma_floor && swatch.share >= share_floor)
        .filter(|swatch| swatch.oklch.c > 0.)
        .collect();
    if candidates.is_empty() {
        return Ok(extraction);
    }
    extraction.monochrome = false;

    // Score with the population of the hue neighborhood (of the color neighborhood, when the
    // swatches are kept apart by color), so that one hue split by the quantizer into a light and a
    // dark cluster is not under-rated against a single flat color.
    let scores: Vec<f64> = candidates
        .iter()
        .map(|swatch| {
            let neighborhood: f64 = candidates
                .iter()
                .filter(|other| {
                    if min_color_distance > 0. {
                        color_distance(&swatch.oklch, &other.oklch) <= min_color_distance
                    } else {
                        hue_distance(swatch.oklch.h, other.oklch.h) <= min_hue_distance
                    }
                })
                .map(|other| other.share)
                .sum();
            let chroma = if chroma_target > 0. {
                (swatch.oklch.c / chroma_target).min(1.)
            } else {
                1.
            };
            share_weight * neighborhood.min(1.) + (1. - share_weight) * chroma
        })
        .collect();
    for (swatch, score) in candidates.iter_mut().zip(scores) {
        swatch.score = score;
    }
    candidates.sort_by(rank);

    for candidate in candidates {
        if extraction.swatches.len() >= options.wanted {
            break;
        }
        let distinct = extraction.swatches.iter().all(|kept| {
            if min_color_distance > 0. {
                color_distance(&kept.oklch, &candidate.oklch) >= min_color_distance
            } else {
                hue_distance(kept.oklch.h, candidate.oklch.h) >= min_hue_distance
            }
        });
        if distinct {
            extraction.swatches.push(candidate);
        }
    }
    Ok(extraction)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_step_respects_the_budget() {
        for (width, height, budget) in [
            (3840, 2160, 4096),
            (1, 100_000, 4096),
            (100_000, 1, 10),
            (17, 13, 1),
            (64, 64, 4096),
            (65, 64, 4096),
        ] {
            let step = grid_step(width, height, budget);
            assert!(width.div_ceil(step) * height.div_ceil(step) <= budget);
            if step > 1 {
                let finer = step - 1;
                assert!(width.div_ceil(finer) * height.div_ceil(finer) > budget);
            }
        }
    }

    #[test]
    fn color_distance_is_euclidean_in_oklab() {
        let black = Oklch::from_srgb8([0, 0, 0]);
        let white = Oklch::from_srgb8([255, 255, 255]);
        assert!((color_distance(&black, &white) - 1.).abs() < 1e-3);
        assert_eq!(color_distance(&white, &white), 0.);
        let red = Oklch::from_srgb8([255, 0, 0]);
        assert_eq!(color_distance(&red, &white), color_distance(&white, &red));
    }

    #[test]
    fn hue_distance_wraps() {
        assert_eq!(hue_distance(350., 10.), 20.);
        assert_eq!(hue_distance(10., 350.), 20.);
        assert_eq!(hue_distance(0., 180.), 180.);
        assert_eq!(hue_distance(90., 90.), 0.);
    }
}
