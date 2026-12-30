//! Extraction for the colors of a wallpaper (`extract_wallpaper`, `extract_apart`): a picture of one
//! hue gives its tones, a gray one gives nothing, and the separation by hue of `extract` is untouched.

use loof_color::{
    Options, WALLPAPER_COLOR_DISTANCE, WALLPAPER_WANTED, extract, extract_apart, extract_wallpaper,
};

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
}

const RED: [u8; 4] = [0xe0, 0x30, 0x30, 0xff];
const BLUE: [u8; 4] = [0x30, 0x50, 0xe0, 0xff];

/// The wallpaper tuning: up to three swatches, kept apart by color distance.
fn wallpaper_swatches(image: &Image) -> Vec<[u8; 3]> {
    let result = extract_wallpaper(&image.pixels, image.width, image.height).unwrap();
    assert!(result.swatches.len() <= WALLPAPER_WANTED);
    for pair in result.swatches.windows(2) {
        assert!(pair[0].score >= pair[1].score, "not ranked: {pair:?}");
    }
    for (index, a) in result.swatches.iter().enumerate() {
        for b in &result.swatches[index + 1..] {
            let (a, b) = (a.oklch.to_oklab(), b.oklch.to_oklab());
            let distance = ((a.l - b.l).powi(2) + (a.a - b.a).powi(2) + (a.b - b.b).powi(2)).sqrt();
            assert!(distance >= WALLPAPER_COLOR_DISTANCE, "{distance}");
        }
    }
    result.swatches.iter().map(|swatch| swatch.rgb).collect()
}

/// Three flat bands of one brown: light, middle and dark.
fn brown_bands(light: [u8; 3], middle: [u8; 3], dark: [u8; 3]) -> Image {
    Image::new(90, 30, |x, _| {
        let [r, g, b] = if x < 30 {
            light
        } else if x < 60 {
            middle
        } else {
            dark
        };
        [r, g, b, 0xff]
    })
}

#[test]
fn the_default_options_still_merge_one_hue_into_one_swatch() {
    // The reason `min_color_distance` exists: by hue alone, the three browns are one candidate.
    let image = brown_bands([0xc9, 0xa7, 0x7c], [0x8a, 0x6a, 0x45], [0x3b, 0x2a, 0x1a]);
    let result = extract(
        &image.pixels,
        image.width,
        image.height,
        &Options::default(),
    )
    .unwrap();
    assert_eq!(result.swatches.len(), 1);
}

#[test]
fn a_picture_of_one_brown_gives_three_swatches() {
    for (light, middle, dark) in [
        // Browns of a desk, light to dark.
        ([0xc9, 0xa7, 0x7c], [0x8a, 0x6a, 0x45], [0x3b, 0x2a, 0x1a]),
        // A soft beige and gray-brown, of low chroma.
        ([0xcd, 0xc4, 0xb8], [0x8f, 0x84, 0x76], [0x4a, 0x40, 0x36]),
    ] {
        let found = wallpaper_swatches(&brown_bands(light, middle, dark));
        assert_eq!(found.len(), 3, "{found:?}");
        for color in [light, middle, dark] {
            assert!(found.contains(&color), "{color:?} in {found:?}");
        }
    }
}

#[test]
fn a_brown_gradient_gives_three_swatches_apart_from_each_other() {
    // Light to dark brown along x: many neighboring clusters, three kept.
    let image = Image::new(240, 40, |x, _| {
        let t = f64::from(x) / 239.;
        let mix = |light: f64, dark: f64| (light + (dark - light) * t).round() as u8;
        [mix(210., 50.), mix(170., 32.), mix(120., 18.), 0xff]
    });
    assert_eq!(wallpaper_swatches(&image).len(), 3);
}

#[test]
fn three_vivid_hues_give_three_swatches() {
    let image = Image::new(90, 30, |x, _| match x / 30 {
        0 => RED,
        1 => [0x30, 0xc0, 0x40, 0xff],
        _ => BLUE,
    });
    let found = wallpaper_swatches(&image);
    assert_eq!(found.len(), 3, "{found:?}");
}

#[test]
fn a_gray_picture_gives_no_swatch_and_two_tones_give_two() {
    let ramp = Image::new(256, 8, |x, _| [x as u8, x as u8, x as u8, 0xff]);
    assert!(wallpaper_swatches(&ramp).is_empty());
    assert!(
        extract_wallpaper(&ramp.pixels, ramp.width, ramp.height)
            .unwrap()
            .monochrome
    );
    let flat = Image::new(8, 8, |_, _| [0x80, 0x80, 0x80, 0xff]);
    assert!(wallpaper_swatches(&flat).is_empty());
    // A flat color gives one: no invented companions.
    let solid = Image::new(8, 8, |_, _| [0x8a, 0x6a, 0x45, 0xff]);
    assert_eq!(wallpaper_swatches(&solid).len(), 1);
    // Two tones of one brown, no third.
    let two = Image::new(60, 30, |x, _| {
        if x < 30 {
            [0xc9, 0xa7, 0x7c, 0xff]
        } else {
            [0x3b, 0x2a, 0x1a, 0xff]
        }
    });
    assert_eq!(wallpaper_swatches(&two).len(), 2);
}

#[test]
fn nearly_the_same_brown_is_one_swatch() {
    // Two browns a couple of steps apart are one color to the eye.
    let image = Image::new(60, 30, |x, _| {
        if x < 30 {
            [0x8a, 0x6a, 0x45, 0xff]
        } else {
            [0x8c, 0x6c, 0x47, 0xff]
        }
    });
    assert_eq!(wallpaper_swatches(&image).len(), 1);
}

#[test]
fn no_distance_falls_back_to_the_separation_by_hue() {
    let image = brown_bands([0xc9, 0xa7, 0x7c], [0x8a, 0x6a, 0x45], [0x3b, 0x2a, 0x1a]);
    let options = Options::default();
    let by_hue = extract(&image.pixels, image.width, image.height, &options).unwrap();
    for distance in [0., -1., f64::NAN] {
        let apart =
            extract_apart(&image.pixels, image.width, image.height, &options, distance).unwrap();
        assert_eq!(apart, by_hue, "{distance}");
    }
    let apart = extract_apart(&image.pixels, image.width, image.height, &options, 0.08).unwrap();
    assert_eq!(apart.swatches.len(), 3);
}

#[test]
fn a_soft_beige_needs_the_lower_chroma_floor() {
    let image = brown_bands([0xcd, 0xc4, 0xb8], [0x8f, 0x84, 0x76], [0x4a, 0x40, 0x36]);
    let default = extract(
        &image.pixels,
        image.width,
        image.height,
        &Options::default(),
    )
    .unwrap();
    assert!(
        default.swatches.len() < 3,
        "the default floor drops them: {:?}",
        default.swatches
    );
    assert_eq!(wallpaper_swatches(&image).len(), 3);
}
