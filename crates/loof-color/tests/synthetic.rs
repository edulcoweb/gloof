//! Extraction on synthetic images generated in code: flat, two colors, gradients, a
//! transparent-heavy icon, noise, and the invariants and limits of the research note.

use loof_color::{Extraction, InputError, Oklch, Options, extract};

/// A straight-alpha RGBA8 image built pixel by pixel.
struct Image {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Image {
    fn new(width: u32, height: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Self {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                pixels.extend_from_slice(&paint(x, y));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    fn extract(&self, options: &Options) -> Extraction {
        extract(&self.pixels, self.width, self.height, options).unwrap()
    }
}

/// xorshift64*, fixed seed: reproducible noise without a dependency.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 56) as u8
    }

    /// `value` moved by up to ± `amplitude`, saturating.
    fn jitter(&mut self, value: u8, amplitude: i16) -> u8 {
        let offset = (self.next() % (2 * amplitude as u64 + 1)) as i16 - amplitude;
        (i16::from(value) + offset).clamp(0, 255) as u8
    }
}

fn hue_distance(a: f64, b: f64) -> f64 {
    let difference = (a - b).rem_euclid(360.);
    difference.min(360. - difference)
}

fn hue_of(rgb: [u8; 3]) -> f64 {
    Oklch::from_srgb8(rgb).h
}

/// Structural checks every extraction must pass.
fn assert_well_formed(result: &Extraction, options: &Options) {
    assert!(result.swatches.len() <= options.wanted);
    if result.monochrome {
        assert!(result.swatches.is_empty());
    }
    assert!(result.counted <= result.sampled);
    assert!(result.sampled <= options.max_samples.max(1));
    for swatch in &result.swatches {
        let Oklch { l, c, h } = swatch.oklch;
        for value in [l, c, h, swatch.share, swatch.score] {
            assert!(value.is_finite(), "{swatch:?}");
        }
        assert!((0.0..=1.).contains(&swatch.share), "{swatch:?}");
        assert!(c >= options.chroma_floor && swatch.share >= options.share_floor);
        assert_eq!(swatch.oklch, Oklch::from_srgb8(swatch.rgb));
    }
    for pair in result.swatches.windows(2) {
        assert!(pair[0].score >= pair[1].score, "not ranked: {pair:?}");
    }
    for (index, a) in result.swatches.iter().enumerate() {
        for b in &result.swatches[index + 1..] {
            assert!(hue_distance(a.oklch.h, b.oklch.h) >= options.min_hue_distance);
        }
    }
}

const RED: [u8; 4] = [0xe0, 0x30, 0x30, 0xff];
const BLUE: [u8; 4] = [0x30, 0x50, 0xe0, 0xff];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

#[test]
fn flat_color() {
    let options = Options::default();
    let result = Image::new(16, 16, |_, _| RED).extract(&options);
    assert_well_formed(&result, &options);
    assert_eq!(result.swatches.len(), 1);
    assert_eq!(result.swatches[0].rgb, [0xe0, 0x30, 0x30]);
    assert_eq!(result.swatches[0].share, 1.);
}

#[test]
fn two_colors_rank_by_population_and_tie_stably() {
    let options = Options::default();
    // 60 % red, 40 % blue.
    let result = Image::new(10, 10, |x, _| if x < 6 { RED } else { BLUE }).extract(&options);
    assert_well_formed(&result, &options);
    let rgbs: Vec<_> = result.swatches.iter().map(|s| s.rgb).collect();
    assert_eq!(rgbs, vec![[0xe0, 0x30, 0x30], [0x30, 0x50, 0xe0]]);
    assert!((result.swatches[0].share - 0.6).abs() < 1e-12);
    assert!((result.swatches[1].share - 0.4).abs() < 1e-12);

    // Two equal halves, both above the chroma target: equal scores and shares, broken by the
    // packed RGB, so blue (0x3050e0) comes before red (0xe03030), always.
    let tie = Image::new(10, 10, |x, _| if x < 5 { RED } else { BLUE }).extract(&options);
    assert_eq!(tie.swatches[0].score, tie.swatches[1].score);
    assert_eq!(tie.swatches[0].rgb, [0x30, 0x50, 0xe0]);
    let mirrored = Image::new(10, 10, |x, _| if x < 5 { BLUE } else { RED }).extract(&options);
    assert_eq!(tie, mirrored);
}

#[test]
fn a_vivid_minority_beats_a_dull_majority_only_when_large_enough() {
    let options = Options::default();
    let dull = [0x8a, 0x80, 0x70, 0xff]; // warm gray, chroma ≈ 0.02 < floor
    let vivid = [0x10, 0xa0, 0x60, 0xff];
    let result =
        Image::new(20, 20, |x, y| if x < 4 && y < 4 { vivid } else { dull }).extract(&options);
    assert_well_formed(&result, &options);
    // The warm gray is filtered out as a gray: the 4 % green is the only candidate.
    assert_eq!(result.swatches.len(), 1);
    assert_eq!(result.swatches[0].rgb, [0x10, 0xa0, 0x60]);

    let speck =
        Image::new(20, 20, |x, y| if x == 0 && y == 0 { vivid } else { dull }).extract(&options);
    // 1 pixel of 400 is under the share floor: nothing usable.
    assert!(speck.monochrome);
}

#[test]
fn gray_and_white_images_are_monochrome() {
    let options = Options::default();
    let ramp = Image::new(256, 4, |x, _| [x as u8, x as u8, x as u8, 0xff]).extract(&options);
    assert!(ramp.monochrome && ramp.swatches.is_empty());
    assert_eq!(ramp.counted, 1024);

    // White disk on transparency: the shape of a monochrome symbol icon.
    let disk = Image::new(32, 32, |x, y| {
        let (dx, dy) = (x as i32 - 16, y as i32 - 16);
        if dx * dx + dy * dy < 144 {
            [0xff, 0xff, 0xff, 0xff]
        } else {
            CLEAR
        }
    })
    .extract(&options);
    assert!(disk.monochrome);
    assert!(disk.counted > 0);
}

#[test]
fn a_red_to_blue_gradient_gives_distinct_hues_on_its_arc() {
    let options = Options::default();
    let image = Image::new(256, 16, |x, _| {
        let t = x as u8;
        [255 - t, 0x20, t, 0xff]
    });
    let result = image.extract(&options);
    assert_well_formed(&result, &options);
    assert!(result.swatches.len() >= 3, "{:?}", result.swatches);
    // Every candidate lies on the red → magenta → blue arc, never in greens or yellows.
    let (red, blue) = (hue_of([0xff, 0x20, 0]), hue_of([0, 0x20, 0xff]));
    for swatch in &result.swatches {
        let h = swatch.oklch.h;
        assert!(h >= blue - 1. || h <= red + 1., "hue {h} off the arc");
    }
    assert_eq!(result, image.extract(&options));
}

/// A 64 × 64 icon: a large transparent margin, a few faint pixels under the alpha floor, an
/// anti-aliased orange disk with a white highlight and a darker orange shade.
fn transparent_heavy_icon() -> Image {
    Image::new(64, 64, |x, y| {
        let (dx, dy) = (x as f64 - 32., y as f64 - 32.);
        let distance = (dx * dx + dy * dy).sqrt();
        if distance < 14. {
            if dx < -6. && dy < -6. {
                [0xff, 0xff, 0xff, 0xff]
            } else if dy > 6. {
                [0xc0, 0x5a, 0x10, 0xff]
            } else {
                [0xf5, 0x84, 0x1f, 0xff]
            }
        } else if distance < 15. {
            [0xf5, 0x84, 0x1f, 0x80] // anti-aliased edge
        } else if (x + y) % 7 == 0 {
            [0x00, 0xff, 0x00, 0x10] // faint green haze, under the alpha floor
        } else {
            CLEAR
        }
    })
}

#[test]
fn a_transparent_heavy_icon_gives_its_orange() {
    let options = Options {
        wanted: 1,
        ..Options::default()
    };
    let icon = transparent_heavy_icon();
    let result = icon.extract(&options);
    assert_well_formed(&result, &options);
    assert_eq!(result.swatches.len(), 1);
    let orange = hue_of([0xf5, 0x84, 0x1f]);
    let found = result.swatches[0];
    assert!(hue_distance(found.oklch.h, orange) < 8., "{found:?}");
    assert!(found.oklch.c > 0.1);
    // The green haze is under the alpha floor and never counted.
    let counted_area = icon.pixels.chunks(4).filter(|p| p[3] >= 32).count();
    assert_eq!(result.counted as usize, counted_area);

    // Lowering the alpha floor lets the haze in, but it stays a minority hue.
    let haze = icon.extract(&Options {
        alpha_floor: 1,
        ..Options::default()
    });
    assert!(hue_distance(haze.swatches[0].oklch.h, orange) < 8.);
}

#[test]
fn noisy_images_are_stable_and_sensible() {
    let options = Options::default();
    // Red subject over a blue background, both with ± 24 per-channel noise.
    let mut noise = Noise(0x9e37_79b9_7f4a_7c15);
    let mut pixels = Vec::new();
    for y in 0..48u32 {
        for x in 0..48u32 {
            let base = if (12..36).contains(&x) && (8..40).contains(&y) {
                RED
            } else {
                BLUE
            };
            for channel in &base[..3] {
                pixels.push(noise.jitter(*channel, 24));
            }
            pixels.push(0xff);
        }
    }
    let image = Image {
        width: 48,
        height: 48,
        pixels,
    };
    let result = image.extract(&options);
    assert_well_formed(&result, &options);
    let top_two: Vec<f64> = result.swatches.iter().take(2).map(|s| s.oklch.h).collect();
    let (red, blue) = (hue_of([0xe0, 0x30, 0x30]), hue_of([0x30, 0x50, 0xe0]));
    assert!(
        hue_distance(top_two[0], blue) < 10.,
        "{:?}",
        result.swatches
    );
    assert!(hue_distance(top_two[1], red) < 10., "{:?}", result.swatches);
    assert_eq!(result, image.extract(&options));

    // Pure RGB noise: no NaN, a full set of well-separated candidates, reproducible.
    let mut noise = Noise(42);
    let pixels = (0..64 * 64)
        .flat_map(|_| [noise.byte(), noise.byte(), noise.byte(), 0xff])
        .collect();
    let static_noise = Image {
        width: 64,
        height: 64,
        pixels,
    };
    let first = static_noise.extract(&options);
    assert_well_formed(&first, &options);
    assert!(!first.monochrome);
    assert!(first.swatches.len() >= 3, "{:?}", first.swatches);
    assert_eq!(first, static_noise.extract(&options));
}

#[test]
fn shuffling_pixels_or_adding_a_transparent_frame_changes_nothing() {
    let options = Options::default();
    let icon = transparent_heavy_icon();
    let reference = icon.extract(&options);

    // Fisher-Yates with a fixed seed over whole pixels.
    let mut noise = Noise(0xdead_beef);
    let mut shuffled = icon.pixels.clone();
    let count = shuffled.len() / 4;
    for i in (1..count).rev() {
        let j = (noise.next() % (i as u64 + 1)) as usize;
        for channel in 0..4 {
            shuffled.swap(i * 4 + channel, j * 4 + channel);
        }
    }
    assert_eq!(
        extract(&shuffled, icon.width, icon.height, &options).unwrap(),
        reference
    );

    let unframed = Image {
        width: 58,
        height: 58,
        pixels: solid_icon_pixels(),
    };
    let framed = Image::new(64, 64, |x, y| {
        if (3..61).contains(&x) && (3..61).contains(&y) {
            let at = (((y - 3) * 58 + (x - 3)) * 4) as usize;
            let source = &unframed.pixels[at..at + 4];
            [source[0], source[1], source[2], source[3]]
        } else {
            CLEAR
        }
    });
    let a = unframed.extract(&options);
    let b = framed.extract(&options);
    assert_eq!(a.swatches, b.swatches);
    assert_eq!(a.counted, b.counted);
}

/// A 58 × 58 two-tone badge used by the frame invariant.
fn solid_icon_pixels() -> Vec<u8> {
    Image::new(58, 58, |x, y| {
        if x < 20 {
            [0x2a, 0x9d, 0x8f, 0xff]
        } else if y < 10 {
            [0xe9, 0xc4, 0x6a, 0xff]
        } else {
            [0x26, 0x46, 0x53, 0xc0]
        }
    })
    .pixels
}

#[test]
fn a_4k_wallpaper_is_sampled_within_budget() {
    let options = Options::default();
    let wallpaper = Image::new(3840, 2160, |x, y| {
        if x < 1920 {
            [0xf0, 0x90, 0x30, 0xff]
        } else if y < 200 {
            [0x10, 0x10, 0x18, 0xff]
        } else {
            [0x20, 0xa0, 0xa8, 0xff]
        }
    });
    let started = std::time::Instant::now();
    let result = wallpaper.extract(&options);
    let elapsed = started.elapsed();
    assert_well_formed(&result, &options);
    assert!(
        result.sampled <= 4096 && result.sampled > 3000,
        "{}",
        result.sampled
    );
    assert_eq!(result.swatches.len(), 2);
    assert!((result.swatches[0].share - 0.5).abs() < 0.02);
    // Generous ceiling (debug build, shared machine): the work is bounded by max_samples, not by
    // the 8.3 M pixels.
    assert!(elapsed.as_millis() < 500, "{elapsed:?}");
}

#[test]
fn limits() {
    let options = Options::default();
    // Empty images.
    for (width, height) in [(0, 0), (0, 10), (10, 0)] {
        let result = extract(&[], width, height, &options).unwrap();
        assert!(result.monochrome && result.swatches.is_empty() && result.sampled == 0);
    }
    // Wrong buffer sizes.
    assert_eq!(
        extract(&[0; 7], 1, 2, &options),
        Err(InputError::BufferSize {
            expected: Some(8),
            actual: 7
        })
    );
    assert!(extract(&[], u32::MAX, u32::MAX, &options).is_err());
    // One pixel.
    let one = extract(&[0x30, 0x50, 0xe0, 0xff], 1, 1, &options).unwrap();
    assert_eq!(one.swatches[0].rgb, [0x30, 0x50, 0xe0]);
    // Fully transparent.
    let clear = Image::new(8, 8, |_, _| CLEAR).extract(&options);
    assert!(clear.monochrome && clear.counted == 0 && clear.sampled == 64);
    // wanted = 0: nothing returned, but the image is still known to be colorful.
    let none = Image::new(8, 8, |_, _| RED).extract(&Options {
        wanted: 0,
        ..options
    });
    assert!(none.swatches.is_empty() && !none.monochrome);
    // Absurd options: no panic, no NaN.
    let absurd = Options {
        max_samples: 0,
        alpha_floor: 0,
        max_colors: 0,
        chroma_floor: f64::NAN,
        share_floor: -1.,
        chroma_target: 0.,
        share_weight: f64::INFINITY,
        min_hue_distance: -5.,
        wanted: usize::MAX,
    };
    let result = transparent_heavy_icon().extract(&absurd);
    assert_eq!(result.sampled, 1);
    for swatch in &result.swatches {
        assert!(swatch.score.is_finite() && swatch.share.is_finite());
    }
    let result = transparent_heavy_icon().extract(&Options {
        max_colors: 10_000,
        max_samples: u32::MAX,
        ..options
    });
    assert!(!result.monochrome);
}
