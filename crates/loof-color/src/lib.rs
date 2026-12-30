//! Pure color math for gloof: color spaces, palette extraction from pixels, seed clamping and
//! contrast. No dependency, no GPUI, no I/O, no randomness.
//!
//! It is the shared base of two features:
//!
//! - **Icon color**: the main color of an application icon, to feed a border, a shadow or a
//!   halo. Call [`extract`] with `wanted: 1` on the decoded icon; fall back to the token's fixed
//!   color when [`Extraction::monochrome`] is true.
//! - **Palette from the wallpaper**: three to five candidate seeds for the harmonized
//!   palette. Call [`extract`] on the decoded wallpaper, then [`clamp_seed`] on the chosen
//!   candidate and measure the resulting pairs with [`contrast_ratio`].
//!
//! Nothing here is wired into the product yet. Pending owner decisions: whether gloofy's eye
//! follows a user Theme's primary, and where this code lives (a new crate, chosen here, or
//! `loof-style`).
//!
//! # Color spaces
//!
//! [`srgb_to_linear`] / [`linear_to_srgb`] are the IEC 61966-2-1 transfer functions. [`Oklab`]
//! and [`Oklch`] use Björn Ottosson's published matrices; the tests check them against his
//! reference table (XYZ → OKLab) and against the CSS Color 4 values of the sRGB primaries.
//! [`Oklch::gamut_clip`] keeps lightness and hue and lowers chroma until the color fits sRGB;
//! [`Oklch::to_srgb8`] applies it, so any OKLCH value, even NaN, gives a valid 8-bit color.
//!
//! ```
//! use loof_color::{Oklch, to_hex};
//!
//! let orchid = Oklch::from_srgb8([0xb8, 0x53, 0xca]);
//! assert!((orchid.h - 320.).abs() < 5.);
//! assert_eq!(to_hex(orchid.to_srgb8()), "#b853ca");
//! ```
//!
//! # Palette extraction
//!
//! [`extract`] takes straight-alpha RGBA8 pixels and returns [`Swatch`]es, best first:
//!
//! 1. **Sampling** on a regular grid, never more than [`Options::max_samples`] pixels.
//! 2. **Alpha**: pixels under [`Options::alpha_floor`] are ignored, the others weigh their alpha,
//!    so the transparent surroundings of an icon and its anti-aliased edge count little or not.
//! 3. **Quantization** with Xiaolin Wu's algorithm (5 bits per channel, cumulative moments) into
//!    at most [`Options::max_colors`] clusters. Wu was chosen over k-means because it is
//!    deterministic by construction (no seed, integer moments, one pass) and its boxes follow the
//!    variance of the image rather than its most populated region. The research note's
//!    k-means-style refinement (Celebi) stays optional: the synthetic cases below are already
//!    stable and sensible without it, and it would add iterations to tune.
//! 4. **Filtering in OKLCH**: clusters under [`Options::chroma_floor`] (grays, white, black) or
//!    [`Options::share_floor`] (specks) are dropped.
//! 5. **Score** = `share_weight × hue-neighborhood share + (1 − share_weight) × min(chroma /
//!    chroma_target, 1)`: population and bounded chroma, as Material's `Score` does, with gloof's
//!    own provisional constants. The neighborhood share adds the clusters within
//!    [`Options::min_hue_distance`], so one hue split in a light and a dark cluster keeps its weight.
//! 6. **Total order**: score, then share, then packed RGB; then near hues are de-duplicated and the
//!    first [`Options::wanted`] are returned. [`extract_apart`] and [`extract_wallpaper`] keep the
//!    swatches apart by their OKLab distance instead of their hue.
//!
//! When nothing passes, [`Extraction::monochrome`] is true and no color is invented.
//!
//! ```
//! use loof_color::{Options, extract};
//!
//! // A 2 × 1 image: one orange pixel and one fully transparent pixel.
//! let pixels = [0xf0, 0x80, 0x20, 0xff, 0, 0, 0, 0];
//! let result = extract(&pixels, 2, 1, &Options { wanted: 1, ..Options::default() }).unwrap();
//! assert_eq!(result.swatches[0].rgb, [0xf0, 0x80, 0x20]);
//! assert_eq!(result.swatches[0].share, 1.);
//! assert!(!result.monochrome);
//! ```
//!
//! # Seeds and contrast
//!
//! [`clamp_seed`] limits a seed's OKLCH lightness and chroma to [`SeedBounds`] (hue kept), fits it
//! into sRGB and reports what changed, so that the difference can be shown. The bounds themselves
//! are still to be measured against the design system's contrast pairs, so there is no default.
//! [`contrast_ratio`] and [`relative_luminance`] follow WCAG 2.x; [`most_contrasting`] picks the
//! most legible "on" color among candidates.
//!
//! # Numeric safety
//!
//! No function panics on any input value and none returns NaN: non-finite OKLCH fields are read as
//! 0, bounds given in the wrong order are reordered, and the only error is a pixel buffer whose
//! length does not match `width × height × 4` ([`InputError`]).

mod contrast;
mod extract;
mod seed;
mod space;
mod wu;

pub use contrast::{
    AA_LARGE_TEXT, AA_TEXT, AAA_TEXT, contrast_ratio, most_contrasting, relative_luminance,
};
pub use extract::{
    Extraction, InputError, MAX_SAMPLES_CAP, Options, Swatch, WALLPAPER_COLOR_DISTANCE,
    WALLPAPER_WANTED, extract, extract_apart, extract_wallpaper,
};
pub use seed::{ClampedSeed, SeedBounds, clamp_seed};
pub use space::{
    ACHROMATIC_CHROMA, Oklab, Oklch, linear_to_srgb, parse_hex, srgb_to_linear, to_hex,
};
