//! Glass grain (`.glass-decoration` of `theme.css`): one image per frame size,
//! painted under the content and rounded like it, above the background whatever the material.
//!
//! - Grain (`::before`): `feTurbulence type=fractalNoise baseFrequency=.9 numOctaves=4
//!   stitchTiles`, tile of `grain-size`, at 75% then in `soft-light` at `grain-opacity`. GPUI
//!   only blends in `normal`: the `soft-light` becomes a colored veil that gives the same delta on
//!   a mid-tone background.
//!
//! The image is made at a quantized size then stretched to the frame: frames that animate
//! only redo one image per step of a few percent.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use gpui::{Corners, IntoElement, ParentElement, Pixels, RenderImage, Styled, canvas, div};
use loof_style::{Material, Style};

/// Effective settings of a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    pub grain_opacity: f32,
    /// Side of the grain tile, in logical pixels.
    pub grain_size: f32,
    /// The grain in grey only, without the specks of color of its three noises.
    pub grain_grey: bool,
}

impl Default for Glass {
    /// `--glass-grain-opacity: .08`, `--glass-grain-size: 160px`.
    fn default() -> Self {
        Self {
            grain_opacity: 0.08,
            grain_size: 160.,
            grain_grey: false,
        }
    }
}

impl Glass {
    pub fn from_style(style: &Style, tokens: loof_style::glass::Glass) -> Self {
        let base = Self::default();
        // `Style` is indexed by canonical id: each `Token` carries its own.
        let read = crate::style_reader::Reader::new(style);
        let grain_size = read.length(tokens.grain_size.id, base.grain_size);
        Self {
            grain_opacity: read
                .number(tokens.grain_opacity.id, base.grain_opacity)
                .clamp(0., 1.),
            grain_size: if grain_size > 0. {
                grain_size
            } else {
                base.grain_size
            },
            grain_grey: read.number(tokens.grain_grey.id, 0.) >= 0.5,
        }
    }

    /// Settings to paint under this surface material: "No material" (`off`) draws no grain,
    /// as the editor then hides it (`when = "… material != off"` of the registry); all the other
    /// materials keep the surface's settings. The tokens stay read and
    /// resolved as they are: only the painting changes.
    pub fn for_material(self, material: Material) -> Self {
        match material {
            Material::Off => Self {
                grain_opacity: 0.,
                ..self
            },
            _ => self,
        }
    }

    fn visible(&self) -> bool {
        self.grain_opacity > 0.
    }
}

/// Decoration to place as the first child of the frame (positioned relative to it): it covers its
/// inner box with the given radii. The caller passes `glass.for_material(surface material)`.
///
/// The grain keeps its own opacity and is not multiplied by anything else:
/// the transparency of a background is only the alpha of its tint.
pub fn decoration(glass: Glass, radii: Corners<Pixels>) -> impl IntoElement {
    let image = canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            if !glass.visible() {
                return;
            }
            let scale = window.scale_factor();
            let width = f32::from(bounds.size.width) * scale;
            let height = f32::from(bounds.size.height) * scale;
            if width < 1. || height < 1. {
                return;
            }
            let key = Key {
                width: quantize(width),
                height: quantize(height),
                tile: (glass.grain_size * scale).round().clamp(1., 2048.) as u32,
                grain: glass.grain_opacity.to_bits(),
                grey: glass.grain_grey,
            };
            let (image, evicted) = image(key);
            for evicted in evicted {
                cx.drop_image(evicted, Some(window));
            }
            let _ = window.paint_image(bounds, radii, image, 0, false);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .bottom_0();
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .child(image)
}

/// The radii of the inner box of a frame, for [`decoration`]: each corner of the frame (top left,
/// top right, bottom right, bottom left) less the wider of the two sides of the border that meet
/// there (`borders`: top, right, bottom, left), never below zero.
///
/// GPUI rounds the inside of a border as a quarter ellipse of radii `corner − side`, and square as
/// soon as one side is as wide as the corner. A decoration rounded like the outside would leave a
/// wedge without grain in the corners under a wide side. A corner is a circle here, so the
/// smaller radius of the ellipse is taken: the decoration never passes under the border.
pub fn inner_radii(corners: [f32; 4], borders: [f32; 4]) -> Corners<Pixels> {
    let [top, right, bottom, left] = borders;
    let inner = |corner: f32, a: f32, b: f32| gpui::px((corner - a.max(b).max(0.)).max(0.));
    Corners {
        top_left: inner(corners[0], top, left),
        top_right: inner(corners[1], top, right),
        bottom_right: inner(corners[2], bottom, right),
        bottom_left: inner(corners[3], bottom, left),
    }
}

/// Step of about 3% (at least 4 px): the stretch stays invisible on noise and a gradient.
fn quantize(side: f32) -> u32 {
    let side = side.ceil().clamp(1., 8192.) as u32;
    let step = (side / 32).max(4);
    side.div_ceil(step) * step
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    width: u32,
    height: u32,
    tile: u32,
    grain: u32,
    grey: bool,
}

/// Bytes of images kept: beyond that, the oldest also leave the windows' atlas. A Theme
/// change fades the grain through ever new opacities, each one an image the size of its surface
/// (a Dock is about 1 MiB): a bound by count kept 48 of them, some 40 MiB, long after the fade.
/// The images of the Theme in use fit well below it.
const KEPT_BYTES: usize = 16 << 20;

/// Images always kept, whatever their size: those painted now are never rendered again each frame.
const KEPT_MIN: usize = 8;

/// Veils and noise tiles kept: only what renders the next images. A veil is made for each
/// distinct opacity and a noise tile for each distinct tile size, and a session meets ever new ones
/// (the steps of each Theme change, a slider dragged while editing a style): a 240 px tile, 160 px
/// at 150 %, is 225 KiB of veil and 900 KiB of noise. Past the bound, the cache starts over.
const KEPT_TILES: usize = 8;

/// Images rendered by key, and their order of arrival for eviction.
type Images = RefCell<(HashMap<Key, Arc<RenderImage>>, VecDeque<Key>)>;
/// Veils by size, strength and whether they are grey.
type Veils = RefCell<HashMap<(u32, u32, bool), Arc<Vec<u8>>>>;

thread_local! {
    static IMAGES: Images = RefCell::new(Default::default());
    static VEILS: Veils = RefCell::new(HashMap::new());
    static NOISE: RefCell<HashMap<u32, Arc<Vec<[f32; 4]>>>> = RefCell::new(HashMap::new());
}

fn image(key: Key) -> (Arc<RenderImage>, Vec<Arc<RenderImage>>) {
    IMAGES.with(|cache| {
        let (images, order) = &mut *cache.borrow_mut();
        if let Some(image) = images.get(&key) {
            return (image.clone(), Vec::new());
        }
        let image = Arc::new(render(key));
        images.insert(key, image.clone());
        order.push_back(key);
        let mut kept: usize = order.iter().map(Key::bytes).sum();
        let mut evicted = Vec::new();
        while kept > KEPT_BYTES && order.len() > KEPT_MIN {
            let Some(old) = order.pop_front() else { break };
            kept -= old.bytes();
            evicted.extend(images.remove(&old));
        }
        (image, evicted)
    })
}

impl Key {
    /// Bytes of the BGRA image this key renders.
    fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

fn render(key: Key) -> RenderImage {
    let pixels = bgra(
        key.width,
        key.height,
        key.tile,
        f32::from_bits(key.grain),
        key.grey,
    );
    let buffer = image::RgbaImage::from_raw(key.width, key.height, pixels)
        .expect("buffer matching the image size");
    RenderImage::new([image::Frame::new(buffer)])
}

/// Non-premultiplied BGRA pixels of the decoration, as GPUI expects them: the grain.
fn bgra(width: u32, height: u32, tile: u32, grain: f32, grey: bool) -> Vec<u8> {
    let (width, height, tile) = (width as usize, height as usize, tile as usize);
    let mut out = vec![0u8; width * height * 4];
    if grain > 0. {
        let veil = veil_tile(tile as u32, grain, grey);
        for (y, row) in out.chunks_exact_mut(width * 4).enumerate() {
            let source = &veil[(y % tile) * tile * 4..][..tile * 4];
            for chunk in row.chunks_mut(tile * 4) {
                chunk.copy_from_slice(&source[..chunk.len()]);
            }
        }
    }
    out
}

/// Grain tile in BGRA: fractal noise at 75% then `grain-opacity`, as a veil. The noise has one
/// layer per channel, hence specks of color; `grey` keeps the first layer for the three.
fn veil_tile(tile: u32, grain: f32, grey: bool) -> Arc<Vec<u8>> {
    VEILS.with(|veils| {
        let mut veils = veils.borrow_mut();
        let key = (tile, grain.to_bits(), grey);
        if veils.len() >= KEPT_TILES && !veils.contains_key(&key) {
            veils.clear();
        }
        veils
            .entry(key)
            .or_insert_with(|| {
                let mut out = Vec::with_capacity((tile * tile * 4) as usize);
                let noise = NOISE.with_borrow_mut(|noise| {
                    if noise.len() >= KEPT_TILES && !noise.contains_key(&tile) {
                        noise.clear();
                    }
                    noise
                        .entry(tile)
                        .or_insert_with(|| Arc::new(fractal_tile(tile)))
                        .clone()
                });
                for &[r, g, b, a] in noise.iter() {
                    let (g, b) = if grey { (r, r) } else { (g, b) };
                    let ([r, g, b], alpha) = soft_light_veil([r, g, b], a * 0.75 * grain);
                    out.extend([b, g, r, alpha].map(|value| (value * 255.).round() as u8));
                }
                Arc::new(out)
            })
            .clone()
    })
}

/// Veil that reproduces, on a 50% background, the delta of a `soft-light` layer of color `source`
/// laid at opacity `coverage`: `soft-light` lightens by `(2s − 1)(√.5 − .5)` and darkens by
/// `(1 − 2s)/4` at mid-tone.
fn soft_light_veil(source: [f32; 3], coverage: f32) -> ([f32; 3], f32) {
    let shift = source.map(|s| {
        let d = 2. * s - 1.;
        coverage
            * if d >= 0. {
                d * (0.5f32.sqrt() - 0.5)
            } else {
                d * 0.25
            }
    });
    let alpha = (2. * shift.iter().fold(0f32, |most, s| most.max(s.abs()))).min(1.);
    if alpha <= 0. {
        return ([0.5; 3], 0.);
    }
    (shift.map(|s| 0.5 + s / alpha), alpha)
}

/// `baseFrequency=.9` over the 180 units of the `viewBox`: 162 periods per tile, stitched
/// (`stitchTiles`), doubled at each of the four octaves.
const BASE_PERIODS: u32 = 162;
const OCTAVES: u32 = 4;

fn fractal_tile(tile: u32) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity((tile * tile) as usize);
    for y in 0..tile {
        for x in 0..tile {
            let (u, v) = (
                (x as f32 + 0.5) / tile as f32,
                (y as f32 + 0.5) / tile as f32,
            );
            out.push(std::array::from_fn(|channel| {
                let mut sum = 0.;
                for octave in 0..OCTAVES {
                    let periods = BASE_PERIODS << octave;
                    let seed = channel as u32 * OCTAVES + octave;
                    sum += value_noise(u * periods as f32, v * periods as f32, periods, seed)
                        / (1 << octave) as f32;
                }
                // `fractalNoise`: (sum + 1) / 2; the amplitude follows that of Perlin noise.
                (sum * 0.35 + 1.) / 2.
            }));
        }
    }
    out
}

/// Smoothed value noise, periodic with `period` on both axes, in [-1, 1].
fn value_noise(u: f32, v: f32, period: u32, seed: u32) -> f32 {
    let (x0, y0) = (u.floor(), v.floor());
    let smooth = |t: f32| t * t * (3. - 2. * t);
    let (fx, fy) = (smooth(u - x0), smooth(v - y0));
    let wrap = |value: f32| (value as i64).rem_euclid(period as i64) as u32;
    let (x0, y0, x1, y1) = (wrap(x0), wrap(y0), wrap(x0 + 1.), wrap(y0 + 1.));
    let top = lattice(x0, y0, seed) * (1. - fx) + lattice(x1, y0, seed) * fx;
    let bottom = lattice(x0, y1, seed) * (1. - fx) + lattice(x1, y1, seed) * fx;
    top * (1. - fy) + bottom * fy
}

fn lattice(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x.wrapping_mul(0x8da6_b343)
        ^ y.wrapping_mul(0xd816_3841)
        ^ seed.wrapping_add(1).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    h as f32 / u32::MAX as f32 * 2. - 1.
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    /// Each Theme change and each value of a slider dragged through gives the grain an
    /// opacity or a tile size of its own; the veils and noise tiles they need stay bounded, and the
    /// one asked for again is the same.
    #[test]
    fn the_veils_and_noise_tiles_stay_bounded() {
        for step in 0..4 * KEPT_TILES as u32 {
            let grain = 0.01 + step as f32 * 0.001;
            let veil = veil_tile(8 + step % (2 * KEPT_TILES as u32), grain, false);
            assert!(Arc::ptr_eq(
                &veil,
                &veil_tile(8 + step % (2 * KEPT_TILES as u32), grain, false)
            ));
            assert!(VEILS.with_borrow(HashMap::len) <= KEPT_TILES, "step {step}");
            assert!(NOISE.with_borrow(HashMap::len) <= KEPT_TILES, "step {step}");
        }
    }

    /// The fade of each Theme change gives the grain ever new opacities; the images they
    /// render stay within their bytes, and the newest ones stay.
    #[test]
    fn the_images_stay_within_their_bytes() {
        let key = |step: u32| Key {
            width: 1280,
            height: 200,
            tile: 64,
            grain: (0.01 + step as f32 * 0.001).to_bits(),
            grey: false,
        };
        for step in 0..64 {
            image(key(step));
            let (kept, count) = IMAGES.with_borrow(|(images, order)| {
                assert_eq!(images.len(), order.len());
                (order.iter().map(Key::bytes).sum::<usize>(), order.len())
            });
            assert!(kept <= KEPT_BYTES || count <= KEPT_MIN, "step {step}");
        }
        let (again, evicted) = image(key(63));
        assert!(evicted.is_empty());
        assert!(Arc::ptr_eq(&again, &image(key(63)).0));
    }

    #[test]
    fn the_inner_box_is_square_under_a_side_as_wide_as_its_corner() {
        // A popup of radius 26 with a border of 26 at the top, 7 at the right, 1 elsewhere.
        let radii = inner_radii([26.; 4], [26., 7., 1., 1.]);
        assert_eq!(radii.top_left, px(0.));
        assert_eq!(radii.top_right, px(0.));
        assert_eq!(radii.bottom_right, px(19.));
        assert_eq!(radii.bottom_left, px(25.));
        // Equal sides: the corner less the border, and never below zero.
        assert_eq!(inner_radii([8.; 4], [1.; 4]), Corners::all(px(7.)));
        assert_eq!(inner_radii([2.; 4], [5.; 4]), Corners::all(px(0.)));
    }

    #[test]
    fn a_zero_grain_leaves_the_image_transparent() {
        let pixels = bgra(12, 8, 16, 0., false);
        assert!(pixels.chunks_exact(4).all(|pixel| pixel[3] == 0));
    }

    #[test]
    fn noise_tiles_seamlessly_and_stays_centered() {
        let tile = fractal_tile(64);
        let mean = tile.iter().map(|pixel| pixel[0]).sum::<f32>() / tile.len() as f32;
        assert!((mean - 0.5).abs() < 0.02, "mean {mean}");
        assert!(
            tile.iter()
                .all(|pixel| pixel.iter().all(|c| (0. ..=1.).contains(c)))
        );
        // Seam: the noise at u = 1 equals that at u = 0.
        assert!((value_noise(162., 3.3, 162, 0) - value_noise(0., 3.3, 162, 0)).abs() < 1e-6);
    }

    #[test]
    fn the_veil_lightens_and_darkens_like_soft_light_on_mid_grey() {
        let (rgb, alpha) = soft_light_veil([1., 0.5, 0.], 1.);
        let shifted = rgb.map(|c| 0.5 + alpha * (c - 0.5));
        assert!((shifted[0] - (0.5 + (0.5f32.sqrt() - 0.5))).abs() < 1e-5);
        assert!((shifted[1] - 0.5).abs() < 1e-5);
        assert!((shifted[2] - 0.25).abs() < 1e-5);
    }

    #[test]
    fn sizes_are_quantized_to_a_few_percent() {
        assert_eq!(quantize(40.), 40);
        assert_eq!(quantize(41.), 44);
        assert_eq!(quantize(2560.), 2560);
        assert_eq!(quantize(1000.), 1023);
    }

    const MATERIALS: [(&str, Material); 8] = [
        ("off", Material::Off),
        ("wallpaper", Material::Wallpaper),
        ("blur", Material::Blur),
        ("custom-glass", Material::CustomGlass),
        ("acrylic", Material::Acrylic),
        ("thin", Material::Thin),
        ("mica", Material::Mica),
        ("mica-alt", Material::MicaAlt),
    ];

    fn resolved(tokens: &'static [loof_style::Token], declarations: &[(String, String)]) -> Style {
        loof_style::resolve(
            tokens,
            &[loof_style::Layer {
                origin: loof_style::Origin::Theme,
                declarations: declarations
                    .iter()
                    .map(|(name, raw)| loof_style::Declaration {
                        name: name.clone(),
                        raw: raw.clone(),
                    })
                    .collect(),
            }],
        )
    }

    /// Decoration settings that a surface paints for a material, from its resolved tokens.
    fn painted(
        prefix: &str,
        tokens: &'static [loof_style::Token],
        material: &str,
    ) -> (Material, Glass) {
        let style = resolved(
            tokens,
            &[
                (
                    format!("--{prefix}-background-material"),
                    material.to_owned(),
                ),
                (format!("--{prefix}-glass-grain-opacity"), ".2".to_owned()),
            ],
        );
        match prefix {
            "bar" => {
                let theme = crate::bar_theme::Theme::from_style(&style);
                (theme.material, theme.glass.for_material(theme.material))
            }
            "dock" => {
                let theme = crate::dock_theme::Theme::from_style(&style);
                (theme.material, theme.glass.for_material(theme.material))
            }
            kind => {
                let theme = crate::popup_theme::Theme::from_style(&style);
                let kind = match kind {
                    "flyout" => crate::popup_theme::Kind::Flyout,
                    "panel" => crate::popup_theme::Kind::Panel,
                    _ => crate::popup_theme::Kind::Overlay,
                };
                let surface = theme.surface(kind);
                (
                    surface.material,
                    surface.glass.for_material(surface.material),
                )
            }
        }
    }

    #[test]
    fn no_material_paints_no_grain_on_every_surface() {
        for (prefix, tokens) in [
            ("bar", loof_style::bar::tokens()),
            ("dock", loof_style::dock::tokens()),
            ("flyout", loof_style::popup::tokens()),
            ("panel", loof_style::popup::tokens()),
            ("overlay", loof_style::popup::tokens()),
        ] {
            let (material, glass) = painted(prefix, tokens, "off");
            assert_eq!(material, Material::Off, "{prefix}");
            assert!(
                !glass.visible(),
                "{prefix}: decoration painted without material"
            );
            assert_eq!(glass.grain_opacity, 0.);
        }
    }

    #[test]
    fn every_other_material_keeps_the_surface_glass_unchanged() {
        for (prefix, tokens) in [
            ("bar", loof_style::bar::tokens()),
            ("dock", loof_style::dock::tokens()),
            ("flyout", loof_style::popup::tokens()),
            ("panel", loof_style::popup::tokens()),
            ("overlay", loof_style::popup::tokens()),
        ] {
            for (name, expected) in MATERIALS.iter().filter(|(_, m)| *m != Material::Off) {
                let (material, glass) = painted(prefix, tokens, name);
                assert_eq!(material, *expected, "{prefix} {name}");
                assert!(glass.visible(), "{prefix} {name}");
                assert!((glass.grain_opacity - 0.2).abs() < 1e-6, "{prefix} {name}");
            }
        }
    }

    #[test]
    fn for_material_only_zeroes_the_grain_for_off() {
        let glass = Glass {
            grain_opacity: 0.3,
            grain_size: 96.,
            grain_grey: false,
        };
        for (_, material) in MATERIALS {
            let effective = glass.for_material(material);
            if material == Material::Off {
                assert!(!effective.visible());
                assert_eq!(effective.grain_size, 96.);
            } else {
                assert_eq!(effective, glass);
            }
        }
    }

    /// The transparency of a background is the alpha of its tint alone. The grain
    /// keeps its own value on every surface that has a glass, and a decor at 0 paints nothing.
    #[test]
    fn the_tint_alpha_is_its_own_and_the_decor_keeps_its_own_opacity() {
        for (prefix, name, tokens) in [
            ("bar", "bar-background", loof_style::bar::tokens()),
            ("dock", "dock-frame-background", loof_style::dock::tokens()),
            ("flyout", "flyout-background", loof_style::popup::tokens()),
            ("panel", "panel-background", loof_style::popup::tokens()),
            ("overlay", "overlay-background", loof_style::popup::tokens()),
        ] {
            let style = |grain: &str| {
                resolved(
                    tokens,
                    &[
                        (format!("--{prefix}-background-material"), "blur".to_owned()),
                        (format!("--{name}-color"), "#10203066".to_owned()),
                        (format!("--{prefix}-glass-grain-opacity"), grain.to_owned()),
                    ],
                )
            };
            let glass_and_tint = |style: &Style| match prefix {
                "bar" => {
                    let theme = crate::bar_theme::Theme::from_style(style);
                    (theme.glass, theme.background)
                }
                "dock" => {
                    let theme = crate::dock_theme::Theme::from_style(style);
                    (theme.glass, theme.background)
                }
                kind => {
                    let theme = crate::popup_theme::Theme::from_style(style);
                    let kind = match kind {
                        "flyout" => crate::popup_theme::Kind::Flyout,
                        "panel" => crate::popup_theme::Kind::Panel,
                        _ => crate::popup_theme::Kind::Overlay,
                    };
                    let surface = theme.surface(kind);
                    (surface.glass, surface.background)
                }
            };
            let (glass, tint) = glass_and_tint(&style(".2"));
            assert!((glass.grain_opacity - 0.2).abs() < 1e-6, "{prefix}");
            assert!(
                (tint.a - 0.4).abs() < 1e-2,
                "{prefix}: the tint alpha is the colour's own"
            );
            assert!(glass.visible(), "{prefix}");
        }
    }

    /// A decor with no grain paints nothing.
    #[test]
    fn the_decor_is_painted_when_the_grain_is_visible() {
        let none = Glass {
            grain_opacity: 0.,
            ..Glass::default()
        };
        assert!(!none.visible());
        assert!(
            Glass {
                grain_opacity: 0.1,
                ..none
            }
            .visible()
        );
    }
}
