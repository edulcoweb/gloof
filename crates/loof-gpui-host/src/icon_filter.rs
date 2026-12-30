//! Color treatment of application icons: the `feColorMatrix` matrix that
//! `syncApplicationIconColorMatrix` builds in `bar.html` and `dock.html`, then `brightness()` and
//! `contrast()`, applied to non-premultiplied RGBA pixels, in sRGB, with the saturation of each
//! filter primitive. The alpha is never touched: silhouettes and halos stay valid.
//!
//! Then the adaptive contrast: a monochrome icon that would disappear into what lies behind
//! it, like a white one on a light tile, is redrawn in the ink of its surface. A colored icon is
//! left alone even when its luminance is close to the ground, because its hue still sets it apart.
//!
//! Then the choice made for one application: [`IconFilter::for_choice`] gives the filter of
//! an icon from the surface's own, the choice and the ground. `Auto` is the surface's filter;
//! `Inverted` redraws the icon whatever [`Legibility::fades_out`] says, even with the switch off;
//! `Original` never redraws, even with the switch on. The Theme's treatment applies to all three.

use loof_ipc::dock::IconContrast;
use loof_style::{Rgba, Style, Token};
use std::sync::LazyLock;

/// Effective treatment of a surface; absent when both its switches are off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconFilter {
    treatment: Option<Treatment>,
    /// The switch of the adaptive contrast, kept for [`IconFilter::on_ground`].
    adaptive: bool,
    /// What the adaptive contrast compares with: absent while it is off or the ground is unknown.
    legibility: Option<Legibility>,
    /// The icon is redrawn for its ground whatever the switch says (`Inverted`).
    forced: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Treatment {
    /// R, G, B rows applied to (r, g, b).
    matrix: [[f32; 3]; 3],
    brightness: f32,
    contrast: f32,
}

/// What an icon is drawn on: its color with the alpha of what is known of it, and the text there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    pub background: Rgba,
    pub text: Rgba,
}

impl Ground {
    /// What reads on this ground, for what a surface draws itself on it: the rule of an icon that
    /// would fade out. The text of the surface where the ground is not known.
    pub fn ink(self) -> Rgba {
        Legibility::new(self).map_or(self.text, |legibility| {
            let [r, g, b] = legibility.ink;
            Rgba::new(r, g, b, self.text.a)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Legibility {
    ground: [f32; 3],
    ink: [f32; 3],
}

/// Rec. 709 luminance of the former web hosts' matrix.
const LUMINANCE: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// Below this alpha the desktop shows through more than the Theme's color: the ground is unknown,
/// and an icon is better left as it is than redrawn on a guess.
const KNOWN_GROUND_ALPHA: f32 = 0.35;
/// A pixel this far from the ground, as a WCAG contrast ratio, can be told apart from it.
const VISIBLE_RATIO: f32 = 2.;
/// An icon fades out when at most this share of what it paints can be told apart from the ground.
const VISIBLE_SHARE: f32 = 0.03;
/// Spread of the channels from which a pixel counts as colored.
const COLORED_SPREAD: u8 = 64;
/// An icon is monochrome when at most this share of what it paints is colored: a small accent
/// stays allowed.
const COLORED_SHARE: f32 = 0.06;
/// Fewer painted pixels than this say nothing.
const MIN_PAINTED: u32 = 8;
/// The contrast of the text color with the ground below which a tone of the ground replaces it.
const INK_RATIO: f32 = 3.;
/// OKLab lightness of that tone, on a light ground and on a dark one: far enough to read, softer
/// than black or white.
const DARK_INK: f32 = 0.32;
const LIGHT_INK: f32 = 0.93;

impl IconFilter {
    /// The eight tokens of a surface, in the order of `loof_style::bar::application_icon`. `Style`
    /// is indexed by id: each `Token` carries its own.
    pub fn from_style(style: &Style, tokens: &[Token; 8], ground: Ground) -> Option<Self> {
        let read = crate::style_reader::Reader::new(style);
        let number = |token: Token, fallback: f32| read.number(token.id, fallback);
        let [
            enabled,
            tint_color,
            tint,
            saturation,
            brightness,
            contrast,
            grayscale,
            adaptive,
        ] = *tokens;
        // The eight tokens are always read (even with the switches off): a declared id of the slice
        // stays read even when the treatment does not apply — see the "declared ⇔ read" test.
        let is_enabled = number(enabled, 0.) >= 1.;
        let color = read.color(tint_color.id, Rgba::new(1., 1., 1., 1.));
        let tint = number(tint, 0.) / 100.;
        let saturation = number(saturation, 100.) / 100.;
        let grayscale = number(grayscale, 0.) / 100.;
        let brightness = number(brightness, 100.) / 100.;
        let contrast = number(contrast, 100.) / 100.;
        let adaptive = number(adaptive, 0.) >= 1.;
        if !is_enabled && !adaptive {
            return None;
        }
        let treatment = is_enabled.then(|| {
            Treatment::new(
                [color.r, color.g, color.b],
                tint,
                saturation,
                grayscale,
                brightness,
                contrast,
            )
        });
        Some(
            Self {
                treatment,
                adaptive,
                legibility: None,
                forced: false,
            }
            .on_ground(ground),
        )
    }

    /// The filter of an icon whose application has the `contrast` choice, from the filter
    /// `base` of its surface (`None` when both switches are off) and the `ground` it lies on. The
    /// treatment of the Theme is kept for every choice, and the alpha never changes.
    pub fn for_choice(
        base: Option<IconFilter>,
        contrast: IconContrast,
        ground: Ground,
    ) -> Option<IconFilter> {
        let treatment = base.and_then(|filter| filter.treatment);
        match contrast {
            IconContrast::Auto => base.map(|filter| filter.on_ground(ground)),
            IconContrast::Inverted => Some(
                Self {
                    treatment,
                    adaptive: false,
                    legibility: None,
                    forced: true,
                }
                .on_ground(ground),
            ),
            IconContrast::Original => treatment.map(|treatment| Self {
                treatment: Some(treatment),
                adaptive: false,
                legibility: None,
                forced: false,
            }),
        }
    }

    /// Fractions: `tint`, `saturation` and `grayscale` bounded as in the former web hosts.
    #[cfg(test)]
    pub fn new(
        color: [f32; 3],
        tint: f32,
        saturation: f32,
        grayscale: f32,
        brightness: f32,
        contrast: f32,
    ) -> Self {
        Self {
            treatment: Some(Treatment::new(
                color, tint, saturation, grayscale, brightness, contrast,
            )),
            adaptive: false,
            legibility: None,
            forced: false,
        }
    }

    /// The same filter for icons that lie on `ground`.
    pub fn on_ground(self, ground: Ground) -> Self {
        let legibility = if self.forced {
            Some(Legibility::forced(ground))
        } else {
            self.adaptive.then(|| Legibility::new(ground)).flatten()
        };
        Self { legibility, ..self }
    }

    /// Does what an icon becomes depend on what lies behind it?
    pub fn is_adaptive(&self) -> bool {
        self.adaptive || self.forced
    }

    /// In-place filter of non-premultiplied 8-bit RGBA pixels.
    pub fn apply(&self, rgba: &mut [u8]) {
        if let Some(treatment) = &self.treatment {
            treatment.apply(rgba);
        }
        if let Some(legibility) = &self.legibility
            && (self.forced || legibility.fades_out(rgba))
        {
            legibility.redraw(rgba);
        }
    }
}

impl Treatment {
    fn new(
        color: [f32; 3],
        tint: f32,
        saturation: f32,
        grayscale: f32,
        brightness: f32,
        contrast: f32,
    ) -> Self {
        let tint = tint.clamp(0., 1.);
        let chroma = saturation.clamp(0., 2.) * (1. - grayscale.clamp(0., 1.));
        let matrix = std::array::from_fn(|output| {
            let channel = color[output].clamp(0., 1.);
            std::array::from_fn(|input| {
                let identity = if output == input { 1. } else { 0. };
                (1. - tint) * (chroma * identity + (1. - chroma) * LUMINANCE[input])
                    + tint * channel * LUMINANCE[input]
            })
        });
        Self {
            matrix,
            brightness: brightness.max(0.),
            contrast: contrast.max(0.),
        }
    }

    fn apply(&self, rgba: &mut [u8]) {
        for pixel in rgba.chunks_exact_mut(4) {
            if pixel[3] == 0 {
                continue;
            }
            let rgb = [pixel[0], pixel[1], pixel[2]].map(|value| value as f32 / 255.);
            for (output, row) in self.matrix.iter().enumerate() {
                let mixed = (row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2]).clamp(0., 1.);
                let bright = (mixed * self.brightness).clamp(0., 1.);
                let contrasted = ((bright - 0.5) * self.contrast + 0.5).clamp(0., 1.);
                pixel[output] = (contrasted * 255.).round() as u8;
            }
        }
    }
}

impl Legibility {
    /// `None` when the desktop shows through too much for the ground to be known. The ink is the
    /// text of the surface or, on a ground where that text would not read either (the white text of
    /// a Theme over its light tiles), a dark or light tone of the ground's own hue.
    fn new(ground: Ground) -> Option<Self> {
        if ground.background.a < KNOWN_GROUND_ALPHA {
            return None;
        }
        let rgb = |color: Rgba| [color.r, color.g, color.b].map(|channel| channel.clamp(0., 1.));
        let (color, text) = (rgb(ground.background), rgb(ground.text));
        let luminance = relative_luminance(color.map(linear_of_fraction));
        let reads = |ink: [f32; 3]| {
            contrast_ratio(relative_luminance(ink.map(linear_of_fraction)), luminance)
        };
        let ink = if reads(text) >= INK_RATIO {
            text
        } else {
            let [_, a, b] = oklab(color.map(linear_of_fraction));
            let lightness = if reads([0.; 3]) >= reads([1.; 3]) {
                DARK_INK
            } else {
                LIGHT_INK
            };
            srgb_of_oklab([lightness, a, b]).map(|value| value as f32 / 255.)
        };
        Some(Self { ground: color, ink })
    }

    /// What an icon asked to be redrawn is redrawn from. Where the ground is not known (the desktop
    /// shows through), the ink is the text of the surface, which is what [`Ground::ink`] says: the
    /// icon reads like the words beside it.
    fn forced(ground: Ground) -> Self {
        Self::new(ground).unwrap_or_else(|| {
            let rgb =
                |color: Rgba| [color.r, color.g, color.b].map(|channel| channel.clamp(0., 1.));
            Self {
                ground: rgb(ground.background),
                ink: rgb(ground.text),
            }
        })
    }

    /// Would this icon disappear? Decided on what it paints, its soft edges aside.
    fn fades_out(&self, rgba: &[u8]) -> bool {
        let ground = relative_luminance(self.ground.map(linear_of_fraction));
        let (mut painted, mut visible, mut colored) = (0u32, 0u32, 0u32);
        for pixel in rgba.chunks_exact(4).filter(|pixel| pixel[3] > 127) {
            painted += 1;
            let channels = [pixel[0], pixel[1], pixel[2]];
            let luminance = relative_luminance(channels.map(|value| LINEAR[value as usize]));
            if contrast_ratio(luminance, ground) >= VISIBLE_RATIO {
                visible += 1;
            }
            let spread = channels.iter().max().unwrap_or(&0) - channels.iter().min().unwrap_or(&0);
            if spread > COLORED_SPREAD {
                colored += 1;
            }
        }
        painted >= MIN_PAINTED
            && visible as f32 <= painted as f32 * VISIBLE_SHARE
            && colored as f32 <= painted as f32 * COLORED_SHARE
    }

    /// Draws the icon in the ink, in OKLab. What was furthest from the ground takes the ink itself
    /// and the rest keeps its distance from it towards the ground, so an inner shade or a small
    /// accent survives. The alpha, hence the silhouette, does not move.
    fn redraw(&self, rgba: &mut [u8]) {
        let ground = oklab(self.ground.map(linear_of_fraction));
        let ink = oklab(self.ink.map(linear_of_fraction));
        let (mut darkest, mut lightest, mut sum, mut count) = (1f32, 0f32, 0f32, 0u32);
        for pixel in rgba.chunks_exact(4).filter(|pixel| pixel[3] > 127) {
            let lightness = oklab_of_pixel(pixel)[0];
            darkest = darkest.min(lightness);
            lightest = lightest.max(lightness);
            sum += lightness;
            count += 1;
        }
        let farthest = if sum / count.max(1) as f32 >= ground[0] {
            lightest
        } else {
            darkest
        };
        for pixel in rgba.chunks_exact_mut(4).filter(|pixel| pixel[3] != 0) {
            let [lightness, a, b] = oklab_of_pixel(pixel);
            let relief = (lightness - farthest).abs().min(1.);
            let redrawn = srgb_of_oklab([
                ink[0] + (ground[0] - ink[0]) * relief,
                ink[1] + a,
                ink[2] + b,
            ]);
            pixel[..3].copy_from_slice(&redrawn);
        }
    }
}

/// sRGB channel to linear light, once per possible byte: the test runs on every pixel of an icon
/// each time its image is built.
static LINEAR: LazyLock<[f32; 256]> =
    LazyLock::new(|| std::array::from_fn(|value| linear_of_fraction(value as f32 / 255.)));

fn linear_of_fraction(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(linear: [f32; 3]) -> f32 {
    LUMINANCE[0] * linear[0] + LUMINANCE[1] * linear[1] + LUMINANCE[2] * linear[2]
}

/// WCAG contrast ratio of two relative luminances.
fn contrast_ratio(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn oklab_of_pixel(pixel: &[u8]) -> [f32; 3] {
    oklab([pixel[0], pixel[1], pixel[2]].map(|value| LINEAR[value as usize]))
}

/// Linear sRGB to OKLab.
fn oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab to 8-bit sRGB, clamped to its gamut.
fn srgb_of_oklab([lightness, a, b]: [f32; 3]) -> [u8; 3] {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(|linear| {
        let linear = linear.clamp(0., 1.);
        let encoded = if linear <= 0.003_130_8 {
            linear * 12.92
        } else {
            1.055 * linear.powf(1. / 2.4) - 0.055
        };
        (encoded * 255.).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neutral() -> IconFilter {
        IconFilter::new([1., 1., 1.], 0., 1., 0., 1., 1.)
    }

    fn opaque(hex: u32) -> Rgba {
        let channel = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.;
        Rgba::new(channel(16), channel(8), channel(0), 1.)
    }

    /// The adaptive contrast alone, on the measured tile of the issue or on a dark one.
    fn adaptive(background: Rgba, text: Rgba) -> IconFilter {
        IconFilter {
            treatment: None,
            adaptive: true,
            legibility: None,
            forced: false,
        }
        .on_ground(Ground { background, text })
    }

    const CREAM: u32 = 0xe7dbd1;
    const NIGHT: u32 = 0x26262c;
    const BROWN: u32 = 0x403832;

    fn icon(pixels: &[([u8; 4], usize)]) -> Vec<u8> {
        pixels
            .iter()
            .flat_map(|(pixel, count)| pixel.repeat(*count))
            .collect()
    }

    fn near(actual: &[u8], expected: [u8; 3]) -> bool {
        actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= 1)
    }

    #[test]
    fn neutral_values_change_no_pixel() {
        let mut pixels = vec![12, 200, 97, 255, 250, 3, 64, 128, 0, 0, 0, 0];
        let before = pixels.clone();
        neutral().apply(&mut pixels);
        assert_eq!(pixels, before);
    }

    #[test]
    fn full_recolorize_keeps_luminance_and_alpha() {
        let filter = IconFilter::new([1., 0., 0.], 1., 1., 0., 1., 1.);
        let mut pixels = vec![255, 255, 255, 90];
        filter.apply(&mut pixels);
        assert_eq!(pixels, vec![255, 0, 0, 90]);
    }

    #[test]
    fn grayscale_uses_the_rec_709_luminance() {
        let filter = IconFilter::new([1., 1., 1.], 0., 1., 1., 1., 1.);
        let mut pixels = vec![0, 255, 0, 255];
        filter.apply(&mut pixels);
        let gray = (0.7152f32 * 255.).round() as u8;
        assert_eq!(pixels, vec![gray, gray, gray, 255]);
    }

    #[test]
    fn brightness_then_contrast_clamp_each_step() {
        // brightness(200%) saturates 0.8 to 1 before contrast(50%) brings it back to 0.75.
        let filter = IconFilter::new([1., 1., 1.], 0., 1., 0., 2., 0.5);
        let mut pixels = vec![204, 204, 204, 255];
        filter.apply(&mut pixels);
        assert_eq!(pixels, vec![191, 191, 191, 255]);
    }

    #[test]
    fn a_disabled_switch_yields_no_filter() {
        let style = Style::default();
        let ground = Ground {
            background: opaque(CREAM),
            text: opaque(BROWN),
        };
        assert_eq!(
            IconFilter::from_style(&style, &loof_style::bar::application_icon(), ground),
            None
        );
    }

    #[test]
    fn a_white_icon_on_a_light_tile_takes_the_ink_and_keeps_its_alpha() {
        let filter = adaptive(opaque(CREAM), opaque(BROWN));
        let mut pixels = icon(&[([255, 255, 255, 255], 40), ([255, 255, 255, 90], 2)]);
        filter.apply(&mut pixels);
        assert!(near(&pixels[..3], [0x40, 0x38, 0x32]), "{:?}", &pixels[..4]);
        assert_eq!(pixels[3], 255);
        assert_eq!(pixels[pixels.len() - 1], 90, "the soft edge stays soft");
    }

    #[test]
    fn the_same_white_icon_stays_white_on_a_dark_tile() {
        let filter = adaptive(opaque(NIGHT), opaque(0xeceef2));
        let mut pixels = icon(&[([255, 255, 255, 255], 40)]);
        let before = pixels.clone();
        filter.apply(&mut pixels);
        assert_eq!(pixels, before);
    }

    #[test]
    fn a_black_icon_on_a_dark_tile_takes_the_light_ink() {
        let filter = adaptive(opaque(NIGHT), opaque(0xeceef2));
        let mut pixels = icon(&[([0, 0, 0, 255], 40)]);
        filter.apply(&mut pixels);
        assert!(near(&pixels[..3], [0xec, 0xee, 0xf2]), "{:?}", &pixels[..4]);
    }

    #[test]
    fn a_colored_icon_close_to_the_ground_stays_as_it_is() {
        // The green of WhatsApp under its white mark: below 2:1 on the tile, yet it reads.
        let filter = adaptive(opaque(CREAM), opaque(BROWN));
        let mut pixels = icon(&[([37, 211, 102, 255], 30), ([255, 255, 255, 255], 10)]);
        let before = pixels.clone();
        filter.apply(&mut pixels);
        assert_eq!(pixels, before);
    }

    #[test]
    fn a_small_accent_keeps_its_hue_in_a_redrawn_icon() {
        let filter = adaptive(opaque(CREAM), opaque(BROWN));
        let mut pixels = icon(&[([255, 255, 255, 255], 97), ([120, 220, 150, 255], 3)]);
        filter.apply(&mut pixels);
        let accent = &pixels[pixels.len() - 4..];
        assert!(pixels[0] < 90, "the body takes the ink: {:?}", &pixels[..4]);
        assert!(accent[1] > accent[0] && accent[1] > accent[2], "{accent:?}");
    }

    #[test]
    fn an_icon_with_visible_ink_stays_as_it_is() {
        let filter = adaptive(opaque(CREAM), opaque(BROWN));
        let mut pixels = icon(&[([255, 255, 255, 255], 80), ([20, 20, 20, 255], 20)]);
        let before = pixels.clone();
        filter.apply(&mut pixels);
        assert_eq!(pixels, before);
    }

    #[test]
    fn a_text_color_that_does_not_read_on_the_ground_gives_way_to_a_tone_of_the_ground() {
        let ratio = |pixel: &[u8], ground: u32| {
            let channel = |shift: u32| LINEAR[((ground >> shift) & 0xff) as usize];
            contrast_ratio(
                relative_luminance([pixel[0], pixel[1], pixel[2]].map(|v| LINEAR[v as usize])),
                relative_luminance([channel(16), channel(8), channel(0)]),
            )
        };
        // White text over a cream tile, as in Daylight: a warm dark brown, not black.
        let filter = adaptive(opaque(CREAM), opaque(0xffffff));
        let mut pixels = icon(&[([255, 255, 255, 255], 40)]);
        filter.apply(&mut pixels);
        assert!(ratio(&pixels, CREAM) >= 4.5, "{:?}", &pixels[..4]);
        assert!(pixels[0] > pixels[2] && pixels[0] > 0, "{:?}", &pixels[..4]);
        // Dark text over a dark tile: a light tone.
        let filter = adaptive(opaque(NIGHT), opaque(0x101014));
        let mut pixels = icon(&[([0, 0, 0, 255], 40)]);
        filter.apply(&mut pixels);
        assert!(ratio(&pixels, NIGHT) >= 4.5, "{:?}", &pixels[..4]);
        assert!(pixels[0] < 255, "{:?}", &pixels[..4]);
    }

    #[test]
    fn a_ground_the_desktop_shows_through_leaves_the_icon_alone() {
        let mut veil = opaque(CREAM);
        veil.a = 0.2;
        let filter = adaptive(veil, opaque(BROWN));
        let mut pixels = icon(&[([255, 255, 255, 255], 40)]);
        let before = pixels.clone();
        filter.apply(&mut pixels);
        assert_eq!(pixels, before);
    }

    #[test]
    fn a_few_stray_pixels_say_nothing() {
        let filter = adaptive(opaque(CREAM), opaque(BROWN));
        let mut pixels = icon(&[([255, 255, 255, 255], 3), ([0, 0, 0, 0], 40)]);
        let before = pixels.clone();
        filter.apply(&mut pixels);
        assert_eq!(pixels, before);
    }

    #[test]
    fn the_test_reads_the_treated_icon() {
        // Tinted red first: what reaches the test is colored, so it is left alone.
        let mut filter = adaptive(opaque(CREAM), opaque(BROWN));
        filter.treatment = Some(Treatment::new([1., 0., 0.], 1., 1., 0., 1., 1.));
        let mut pixels = icon(&[([255, 255, 255, 255], 40)]);
        filter.apply(&mut pixels);
        assert_eq!(&pixels[..4], [255, 0, 0, 255]);
    }

    #[test]
    fn on_ground_follows_the_new_ground_only_when_adaptive() {
        let ground = Ground {
            background: opaque(CREAM),
            text: opaque(BROWN),
        };
        assert_eq!(neutral().on_ground(ground), neutral());
        let filter = adaptive(opaque(NIGHT), opaque(0xeceef2)).on_ground(ground);
        assert_eq!(filter, adaptive(opaque(CREAM), opaque(BROWN)));
    }

    fn ground(background: Rgba, text: Rgba) -> Ground {
        Ground { background, text }
    }

    #[test]
    fn auto_is_the_filter_of_the_surface_whatever_the_ground() {
        let cream = ground(opaque(CREAM), opaque(BROWN));
        assert_eq!(
            IconFilter::for_choice(None, IconContrast::Auto, cream),
            None
        );
        let base = adaptive(opaque(NIGHT), opaque(0xeceef2));
        assert_eq!(
            IconFilter::for_choice(Some(base), IconContrast::Auto, cream),
            Some(adaptive(opaque(CREAM), opaque(BROWN)))
        );
    }

    #[test]
    fn inverted_redraws_even_with_the_switch_off_and_even_visible_ink() {
        let cream = ground(opaque(CREAM), opaque(BROWN));
        let filter = IconFilter::for_choice(None, IconContrast::Inverted, cream).unwrap();
        // The switch is off: the surface has no filter, yet the icon is redrawn.
        let mut white = icon(&[([255, 255, 255, 128], 40)]);
        filter.apply(&mut white);
        assert!(white[0] < 90, "{:?}", &white[..4]);
        assert_eq!(white[3], 128, "the alpha never changes");
        // A black icon that reads on cream is redrawn too (`fades_out` is not asked).
        let mut black = icon(&[([0, 0, 0, 255], 40)]);
        filter.apply(&mut black);
        assert_ne!(&black[..3], [0, 0, 0], "{:?}", &black[..4]);
        // On a dark ground the same white icon barely moves.
        let night = ground(opaque(NIGHT), opaque(0xeceef2));
        let filter = IconFilter::for_choice(None, IconContrast::Inverted, night).unwrap();
        let mut white = icon(&[([255, 255, 255, 255], 40)]);
        filter.apply(&mut white);
        assert!(white[0] > 200, "{:?}", &white[..4]);
    }

    #[test]
    fn inverted_on_an_unknown_ground_is_drawn_in_the_text_of_the_surface() {
        let mut veil = opaque(CREAM);
        veil.a = 0.03;
        let text = opaque(BROWN);
        let filter = IconFilter::for_choice(None, IconContrast::Inverted, ground(veil, text))
            .expect("forced");
        let mut pixels = icon(&[([255, 255, 255, 255], 40)]);
        filter.apply(&mut pixels);
        let ink = ground(veil, text).ink();
        let expected = [ink.r, ink.g, ink.b].map(|channel| (channel * 255.).round() as u8);
        assert!(near(&pixels[..3], expected), "{:?}", &pixels[..4]);
        // Auto and Original leave it alone there.
        let base = adaptive(veil, text);
        for contrast in [IconContrast::Auto, IconContrast::Original] {
            let filter = IconFilter::for_choice(Some(base), contrast, ground(veil, text));
            let mut pixels = icon(&[([255, 255, 255, 255], 40)]);
            if let Some(filter) = filter {
                filter.apply(&mut pixels);
            }
            assert_eq!(&pixels[..4], [255, 255, 255, 255], "{contrast:?}");
        }
    }

    #[test]
    fn original_is_never_redrawn_even_with_the_switch_on_but_keeps_the_theme() {
        let cream = ground(opaque(CREAM), opaque(BROWN));
        let base = adaptive(opaque(CREAM), opaque(BROWN));
        let original = IconFilter::for_choice(Some(base), IconContrast::Original, cream);
        // Switch on, no treatment: nothing to apply at all.
        assert_eq!(original, None);
        let mut white = icon(&[([255, 255, 255, 255], 40)]);
        let before = white.clone();
        adaptive(opaque(CREAM), opaque(BROWN)).apply(&mut white);
        assert_ne!(white, before, "Auto redraws it");
        // The Theme's treatment stays: a grayscale one still grays an Original icon.
        let theme = IconFilter {
            adaptive: true,
            ..IconFilter::new([1., 1., 1.], 0., 0., 1., 1., 1.).on_ground(cream)
        };
        let original = IconFilter::for_choice(Some(theme), IconContrast::Original, cream)
            .expect("the treatment remains");
        let mut pixels = icon(&[([200, 40, 40, 255], 40)]);
        original.apply(&mut pixels);
        assert_eq!(pixels[0], pixels[1], "grayed: {:?}", &pixels[..4]);
        assert_eq!(pixels[1], pixels[2]);
        // Inverted keeps it too.
        let inverted = IconFilter::for_choice(Some(theme), IconContrast::Inverted, cream).unwrap();
        assert!(inverted.treatment.is_some());
    }
}
