//! Run: `LOOF_GLASS_BENCH_OUT=<dir> cargo test --locked -p loof-shell-native glass_bench::render_scenes -- --ignored --nocapture`
//! `LOOF_GLASS_BENCH_OUT` names the folder that receives the pictures; `LOOF_GLASS_BENCH_DEVICE=warp` forces the software device.
//! Output: `backdrop.png`, one `<scene>.png` per scene (the window over the backdrop), `board-raw-vs-glass.png`, `corners-zoom.png`, `scenes.txt`.
//!
//! Offscreen bench of Custom Glass. A synthetic backdrop stands for the capture: it goes
//! through the pass of the product (`glass_pass::draw_at`: its shader, its constants, its mip chain)
//! and through the Direct2D cut of the regions (`regions`, `region_brush`, `fill_outline`), on a
//! device of its own, with no window, no capture and no process of the shell. What the bench does
//! not reproduce: the tint GPUI lays over the glass, the grain, the DPI scale (lengths are taken at
//! 100 %), a real capture and the Composition surface itself.

use windows::Win32::Foundation::{HMODULE, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_MULTI_THREADED, D2D1_MAP_OPTIONS_READ, D2D1CreateFactory, ID2D1Bitmap1,
    ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1Image,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice,
    ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;

use super::{
    GlassLens, GlassProbeSettings, MotionPattern, MotionPatterns, MotionTarget, Region, RenderMode,
    RenderState, fill_outline, pass_region, region_brush, regions,
};
use crate::composition::GlassGeometry;
use crate::glass_pass::{self, PassDraw};

const OUT_ENV: &str = "LOOF_GLASS_BENCH_OUT";
const DEVICE_ENV: &str = "LOOF_GLASS_BENCH_DEVICE";

/// The registry file that holds the Glass presets.
const EDITOR_REGISTRY: &str = include_str!("../../loof-registry/registry/editor.toml");

/// An opaque or straight-alpha RGBA picture.
#[derive(Clone)]
struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<[u8; 4]>,
}

impl Picture {
    fn new(width: u32, height: u32, fill: [u8; 4]) -> Self {
        Self {
            width,
            height,
            rgba: vec![fill; (width * height) as usize],
        }
    }

    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        self.rgba[(y * self.width + x) as usize]
    }

    fn set(&mut self, x: u32, y: u32, color: [u8; 4]) {
        let width = self.width;
        self.rgba[(y * width + x) as usize] = color;
    }

    fn crop(&self, left: u32, top: u32, width: u32, height: u32) -> Self {
        let mut out = Self::new(width, height, [0, 0, 0, 255]);
        for y in 0..height {
            for x in 0..width {
                out.set(x, y, self.at(left + x, top + y));
            }
        }
        out
    }

    /// The picture `factor` times larger, each pixel a square.
    fn enlarged(&self, factor: u32) -> Self {
        let mut out = Self::new(self.width * factor, self.height * factor, [0, 0, 0, 255]);
        for y in 0..out.height {
            for x in 0..out.width {
                out.set(x, y, self.at(x / factor, y / factor));
            }
        }
        out
    }

    /// The pictures one under the other, `gap` pixels of dark grey apart.
    fn stacked(parts: &[Self], gap: u32) -> Self {
        let width = parts.iter().map(|part| part.width).max().unwrap_or(1);
        let height = parts.iter().map(|part| part.height + gap).sum::<u32>();
        let mut out = Self::new(width, height, [40, 40, 44, 255]);
        let mut top = 0;
        for part in parts {
            for y in 0..part.height {
                for x in 0..part.width {
                    out.set(x, top + y, part.at(x, y));
                }
            }
            top += part.height + gap;
        }
        out
    }

    /// The pictures side by side, `gap` pixels of dark grey apart.
    fn side_by_side(parts: &[Self], gap: u32) -> Self {
        let width = parts.iter().map(|part| part.width + gap).sum::<u32>();
        let height = parts.iter().map(|part| part.height).max().unwrap_or(1);
        let mut out = Self::new(width, height, [40, 40, 44, 255]);
        let mut left = 0;
        for part in parts {
            for y in 0..part.height {
                for x in 0..part.width {
                    out.set(left + x, y, part.at(x, y));
                }
            }
            left += part.width + gap;
        }
        out
    }

    fn bgra(&self) -> Vec<u8> {
        self.rgba
            .iter()
            .flat_map(|&[r, g, b, a]| [b, g, r, a])
            .collect()
    }

    fn write_png(&self, path: &std::path::Path) {
        let file = std::fs::File::create(path)
            .unwrap_or_else(|error| panic!("cannot create {}: {error}", path.display()));
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("PNG header");
        writer
            .write_image_data(self.rgba.as_flattened())
            .expect("PNG data");
    }
}

/// A value in 0..1 that depends only on its three inputs.
fn hash(a: u32, b: u32, c: u32) -> f32 {
    let mut h = a
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(b.wrapping_mul(0x85EB_CA77))
        .wrapping_add(c.wrapping_mul(0xC2B2_AE3D));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1 << 24) as f32
}

fn mix(from: [f32; 3], to: [f32; 3], t: f32) -> [f32; 3] {
    [
        from[0] + (to[0] - from[0]) * t,
        from[1] + (to[1] - from[1]) * t,
        from[2] + (to[2] - from[2]) * t,
    ]
}

fn opaque([r, g, b]: [f32; 3]) -> [u8; 4] {
    let byte = |value: f32| value.round().clamp(0.0, 255.0) as u8;
    [byte(r), byte(g), byte(b), 255]
}

/// The synthetic screen: five columns, each from top to bottom so that a Bar and a Dock cross
/// them all: a fine checkerboard, bands of vivid colors, simulated text, a gradient under a thin
/// grid with diagonals, and a coarser checkerboard. Yellow lines cross the whole screen every 30
/// pixels, to read how the lens bends a straight line.
fn backdrop(width: u32, height: u32) -> Picture {
    const BANDS: [[f32; 3]; 8] = [
        [235.0, 30.0, 40.0],
        [250.0, 140.0, 20.0],
        [250.0, 230.0, 30.0],
        [40.0, 200.0, 70.0],
        [20.0, 210.0, 230.0],
        [30.0, 70.0, 235.0],
        [200.0, 40.0, 210.0],
        [245.0, 245.0, 245.0],
    ];
    let mut picture = Picture::new(width, height, [0, 0, 0, 255]);
    for y in 0..height {
        for x in 0..width {
            let t = (x as f32 / width as f32) * 0.6 + (y as f32 / height as f32) * 0.4;
            let gradient = if t < 0.5 {
                mix([20.0, 30.0, 80.0], [150.0, 40.0, 120.0], t * 2.0)
            } else {
                mix([150.0, 40.0, 120.0], [240.0, 150.0, 40.0], t * 2.0 - 1.0)
            };
            let column = x * 5 / width;
            let mut color = match column {
                0 => {
                    if (x / 4 + y / 4) % 2 == 0 {
                        [235.0, 235.0, 235.0]
                    } else {
                        [25.0, 25.0, 30.0]
                    }
                }
                1 => {
                    if y % 24 == 0 {
                        [0.0, 0.0, 0.0]
                    } else {
                        BANDS[((x / 20) % 8) as usize]
                    }
                }
                2 => {
                    // Lines of text: glyph cells of 6 × 9 pixels, words of a few glyphs.
                    let row = y / 14;
                    let (cell, gx, gy) = (x / 6, x % 6, y % 14);
                    let word = hash(row, cell / 5, 7) < 0.78 && hash(row, cell, 3) < 0.9;
                    let ink = word && gx < 5 && (2..11).contains(&gy) && {
                        let stroke = hash(row, cell, gx * 16 + gy);
                        // Upright strokes on the sides, bars across, scattered dots.
                        (gx == 0 || gx == 4) && stroke < 0.75
                            || (gy == 2 || gy == 6 || gy == 10) && stroke < 0.6
                            || stroke < 0.12
                    };
                    if ink {
                        [30.0, 30.0, 40.0]
                    } else {
                        [240.0, 240.0, 232.0]
                    }
                }
                3 => {
                    if x % 16 == 0 || y % 16 == 0 {
                        [255.0, 255.0, 255.0]
                    } else if (x + y) % 48 < 2 {
                        [20.0, 230.0, 220.0]
                    } else {
                        gradient
                    }
                }
                _ => {
                    if (x / 8 + y / 8) % 2 == 0 {
                        mix(gradient, [255.0, 255.0, 255.0], 0.7)
                    } else {
                        mix(gradient, [0.0, 0.0, 0.0], 0.6)
                    }
                }
            };
            if y % 30 == 15 {
                color = [255.0, 230.0, 0.0];
            }
            picture.set(x, y, opaque(color));
        }
    }
    picture
}

/// The devices of the bench: Direct3D for the pass, Direct2D over it for the cut.
struct Gpu {
    device: ID3D11Device,
    /// The Direct2D device, which a Composition graphics device draws with (the wave timing).
    d2d_device: ID2D1Device,
    d2d: ID2D1DeviceContext,
    /// Which device serves, and its adapter.
    name: String,
}

fn gpu(only_warp: bool) -> windows::core::Result<Gpu> {
    let drivers: &[(D3D_DRIVER_TYPE, &str)] = if only_warp {
        &[(D3D_DRIVER_TYPE_WARP, "WARP")]
    } else {
        &[
            (D3D_DRIVER_TYPE_HARDWARE, "hardware"),
            (D3D_DRIVER_TYPE_WARP, "WARP"),
        ]
    };
    let mut last = None;
    for &(driver, kind) in drivers {
        let mut device = None;
        let made = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        };
        let device: ID3D11Device = match made {
            Ok(()) => device.expect("D3D11CreateDevice succeeded without a device"),
            Err(error) => {
                last = Some(error);
                continue;
            }
        };
        let dxgi: IDXGIDevice = device.cast()?;
        let adapter = unsafe { dxgi.GetAdapter()?.GetDesc()? };
        let length = adapter
            .Description
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(adapter.Description.len());
        let adapter = String::from_utf16_lossy(&adapter.Description[..length]);
        let factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
        let d2d_device = unsafe { factory.CreateDevice(&dxgi)? };
        let d2d = unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
        return Ok(Gpu {
            device,
            d2d_device,
            d2d,
            name: format!("{kind} ({adapter})"),
        });
    }
    Err(last.expect("at least one driver was tried"))
}

/// The backdrop as the texture of a capture frame.
fn frame_texture(
    device: &ID3D11Device,
    picture: &Picture,
) -> windows::core::Result<ID3D11Texture2D> {
    let bytes = picture.bgra();
    let mut texture = None;
    unsafe {
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: picture.width,
                Height: picture.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: bytes.as_ptr().cast(),
                SysMemPitch: picture.width * 4,
                SysMemSlicePitch: 0,
            }),
            Some(&mut texture),
        )?;
    }
    Ok(texture.expect("backdrop texture"))
}

/// One window of glass on the screen.
#[derive(Clone, Debug)]
struct Scene {
    name: String,
    /// Client origin of the window on the screen, and its client size, pixels.
    origin: (u32, u32),
    size: (u32, u32),
    /// Regions in client pixels, `[left, top, right, bottom]`, with their four radii.
    regions: Vec<([f32; 4], [f32; 4])>,
    glass: GlassProbeSettings,
    phase: f32,
}

fn bitmap_properties(options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    }
}

/// Draws the window of `scene` as the material surface does: the pass into its texture, then each
/// region cut out of it on a transparent surface. Returns the surface as premultiplied BGRA.
fn draw_window(
    gpu: &Gpu,
    frame: &ID3D11Texture2D,
    scene: &Scene,
) -> windows::core::Result<Vec<u8>> {
    let (width, height) = scene.size;
    let state = RenderState {
        size: SIZE {
            cx: width as i32,
            cy: height as i32,
        },
        geometries: scene
            .regions
            .iter()
            .map(|&(shape, radii)| GlassGeometry {
                left: shape[0],
                top: shape[1],
                right: shape[2],
                bottom: shape[3],
                radius_top_left: radii[0],
                radius_top_right: radii[1],
                radius_bottom_right: radii[2],
                radius_bottom_left: radii[3],
            })
            .collect(),
        hill: None,
        more_hills: Vec::new(),
        mode: RenderMode::Glass(scene.glass),
    };
    let drawn: Vec<Region> = regions(&state).collect();
    let pass_regions: Vec<_> = drawn.iter().copied().map(pass_region).collect();
    let mut pass = None;
    let image = glass_pass::draw_at(
        &mut pass,
        &gpu.d2d,
        Some(frame),
        &PassDraw {
            size: (width, height),
            origin: (scene.origin.0 as f32, scene.origin.1 as f32),
            screen: (scene.origin.0 as f32, scene.origin.1 as f32),
            glass: scene.glass,
            regions: &pass_regions,
        },
        Some(scene.phase),
    )?
    .expect("the pass draws once it has a frame");
    let image: ID2D1Image = image.cast()?;
    let size = D2D_SIZE_U { width, height };
    let target: ID2D1Bitmap1 = unsafe {
        gpu.d2d.CreateBitmap(
            size,
            None,
            0,
            &bitmap_properties(D2D1_BITMAP_OPTIONS_TARGET),
        )?
    };
    let mut kept = vec![None; drawn.len()];
    unsafe {
        gpu.d2d.SetTarget(&target);
        gpu.d2d.BeginDraw();
        gpu.d2d.Clear(Some(&D2D1_COLOR_F::default()));
    }
    let filled = drawn.iter().zip(&mut kept).try_for_each(|(region, kept)| {
        let brush = region_brush(&gpu.d2d, &image, region.rect, region.rect)?;
        fill_outline(&gpu.d2d, region, &brush, kept)
    });
    unsafe {
        let ended = gpu.d2d.EndDraw(None, None);
        gpu.d2d.SetTarget(None::<&ID2D1Image>);
        filled?;
        ended?;
    }
    let readable: ID2D1Bitmap1 = unsafe {
        gpu.d2d.CreateBitmap(
            size,
            None,
            0,
            &bitmap_properties(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
        )?
    };
    unsafe { readable.CopyFromBitmap(None, &target, None)? };
    let mapped = unsafe { readable.Map(D2D1_MAP_OPTIONS_READ)? };
    let mut bytes = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height {
        let start = unsafe { mapped.bits.add((row * mapped.pitch) as usize) };
        bytes.extend_from_slice(unsafe { std::slice::from_raw_parts(start, (width * 4) as usize) });
    }
    unsafe { readable.Unmap()? };
    Ok(bytes)
}

/// The window, premultiplied BGRA, laid over the backdrop where it stands: the screen as it would
/// show, cropped to the window.
fn composed(backdrop: &Picture, scene: &Scene, window: &[u8]) -> Picture {
    let (width, height) = scene.size;
    let mut out = backdrop.crop(scene.origin.0, scene.origin.1, width, height);
    for y in 0..height {
        for x in 0..width {
            let at = ((y * width + x) * 4) as usize;
            let [b, g, r, a] = [window[at], window[at + 1], window[at + 2], window[at + 3]];
            let under = out.at(x, y);
            let over = |glass: u8, behind: u8| {
                (glass as f32 + behind as f32 * (255 - a) as f32 / 255.0)
                    .round()
                    .min(255.0) as u8
            };
            out.set(
                x,
                y,
                [over(r, under[0]), over(g, under[1]), over(b, under[2]), 255],
            );
        }
    }
    out
}

/// The `writes` of a Glass preset of the registry, in their order.
fn preset_writes(value: &str) -> Vec<(String, String)> {
    let marker = format!("value = \"{value}\"");
    let start = EDITOR_REGISTRY
        .find(&marker)
        .unwrap_or_else(|| panic!("no preset `{value}` in editor.toml"));
    let line = EDITOR_REGISTRY[start..]
        .lines()
        .find(|line| line.starts_with("writes = {"))
        .expect("the preset writes its values");
    let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    assert!(
        quoted.len().is_multiple_of(2),
        "every key of `{value}` has a value"
    );
    quoted
        .chunks(2)
        .map(|pair| (pair[0].to_owned(), pair[1].to_owned()))
        .collect()
}

fn hex_color(value: &str) -> [f32; 3] {
    let digits = value.strip_prefix('#').expect("a color in #rrggbb");
    assert_eq!(digits.len(), 6, "a color in #rrggbb: {value}");
    let channel = |at: usize| {
        u8::from_str_radix(&digits[at..at + 2], 16).expect("hexadecimal digits") as f32 / 255.0
    };
    [channel(0), channel(2), channel(4)]
}

/// The Glass a preset of the registry gives, read as the GPUI host reads it
/// (`materials::glass_from_style_with`, whose units the bench repeats: lengths in pixels at 100 %,
/// the four shares of the Chromatic motion in percent). The tint (`shell.background.color`) is
/// laid by GPUI, not by the pass, and is left out.
fn glass_of_preset(value: &str) -> GlassProbeSettings {
    let mut glass = GlassProbeSettings::DEFAULT;
    for (key, value) in preset_writes(value) {
        let number = || {
            value
                .trim_end_matches("px")
                .parse::<f32>()
                .unwrap_or_else(|_| panic!("`{key}` = `{value}` is not a number"))
        };
        let lens = &mut glass.lens;
        match key.as_str() {
            "shell.background.color" => {}
            "shell.background.blur-radius" => glass.blur_radius = number(),
            "shell.background.custom-glass.refraction" => glass.refraction = number(),
            "shell.background.custom-glass.depth" => lens.depth = number(),
            "shell.background.custom-glass.curve" => lens.curve = number(),
            "shell.background.custom-glass.outer-ring" => lens.outer_ring = number(),
            "shell.background.custom-glass.dispersion" => lens.dispersion = number(),
            "shell.background.custom-glass.magnify" => lens.magnify = number(),
            "shell.background.custom-glass.thickness" => lens.thickness = number() / 100.0,
            "shell.background.custom-glass.saturation" => lens.saturation = number(),
            "shell.background.custom-glass.light-floor" => lens.light_floor = number(),
            "shell.background.custom-glass.rim" => lens.rim = number(),
            "shell.background.custom-glass.rim-width" => lens.rim_width = number(),
            "shell.background.custom-glass.dark-edge" => lens.dark_edge = number(),
            "shell.background.custom-glass.light-spill" => lens.light_spill = number(),
            "shell.background.custom-glass.inner-glow" => lens.inner_glow = number(),
            "shell.background.custom-glass.inner-shade" => lens.inner_shade = number(),
            "shell.neon.enabled" => glass.neon = number() >= 0.5,
            "shell.neon.intensity" => glass.neon_intensity = number(),
            "shell.neon.sensitivity" => glass.neon_sensitivity = number(),
            "shell.neon.softness" => glass.neon_softness = number(),
            "shell.neon.separation" => glass.neon_separation = number(),
            "shell.neon.primary" => glass.neon_primary = hex_color(&value),
            "shell.neon.secondary" => glass.neon_secondary = hex_color(&value),
            "shell.chromatic-motion.enabled" => {
                glass.motion_enabled = number() >= 0.5;
                glass.motion_animated = glass.motion_enabled;
            }
            "shell.chromatic-motion.target" => {
                glass.motion_target = MotionTarget::parse(&value).expect("a motion target");
            }
            "shell.chromatic-motion.pattern" => {
                glass.motion_patterns = value
                    .split([',', ' '])
                    .filter(|part| !part.is_empty())
                    .map(|part| MotionPattern::parse(part).expect("a motion pattern"))
                    .collect();
            }
            "shell.chromatic-motion.primary" => glass.motion_primary = hex_color(&value),
            "shell.chromatic-motion.secondary" => glass.motion_secondary = hex_color(&value),
            "shell.chromatic-motion.amount" => glass.motion_amount = number(),
            "shell.chromatic-motion.speed" => glass.motion_speed = number(),
            "shell.chromatic-motion.frequency" => glass.motion_frequency = number(),
            "shell.chromatic-motion.intensity" => glass.motion_intensity = number(),
            "shell.chromatic-motion.scale" => glass.motion_scale = number() / 100.0,
            "shell.chromatic-motion.fluidity" => glass.motion_fluidity = number() / 100.0,
            "shell.chromatic-motion.mix" => glass.motion_mix = number() / 100.0,
            "shell.chromatic-motion.image-preservation" => {
                glass.motion_image_preservation = number() / 100.0;
            }
            other => panic!("the bench does not know `{other}`: teach it how the host reads it"),
        }
    }
    glass
}

/// The four corners of the first region of a composed window, in the order of the radii, each a
/// square of 40 pixels with the corner 8 pixels in from its outer sides, four times as large.
fn corner_zoom(picture: &Picture, scene: &Scene) -> Picture {
    const SIDE: u32 = 40;
    const MARGIN: u32 = 8;
    let [left, top, right, bottom] = scene.regions[0].0.map(|edge| edge.round() as u32);
    let side = SIDE.min(picture.width).min(picture.height);
    let near = |edge: u32| edge.saturating_sub(MARGIN);
    let far = |edge: u32, limit: u32| (edge + MARGIN).min(limit).saturating_sub(side);
    let (low_x, high_x) = (near(left), far(right, picture.width));
    let (low_y, high_y) = (near(top), far(bottom, picture.height));
    let corners = [
        (low_x, low_y),
        (high_x, low_y),
        (high_x, high_y),
        (low_x, high_y),
    ];
    let parts: Vec<Picture> = corners
        .into_iter()
        .map(|(x, y)| picture.crop(x, y, side, side).enlarged(4))
        .collect();
    Picture::side_by_side(&parts, 8)
}

/// A Glass that only blurs: no bend, no rim, no light, no shade.
fn blur_only(radius: f32) -> GlassProbeSettings {
    GlassProbeSettings {
        blur_radius: radius,
        refraction: 0.0,
        lens: GlassLens {
            outer_ring: 0.0,
            dispersion: 0.0,
            magnify: 1.0,
            saturation: 1.0,
            light_floor: 0.0,
            rim: 0.0,
            dark_edge: 0.0,
            light_spill: 0.0,
            inner_glow: 0.0,
            inner_shade: 0.0,
            ..GlassLens::DEFAULT
        },
        ..GlassProbeSettings::DEFAULT
    }
}

/// Chromatic motion on the background and the contours with the default recipe, following
/// `patterns`.
fn motion(patterns: &[MotionPattern]) -> GlassProbeSettings {
    GlassProbeSettings {
        motion_enabled: true,
        motion_animated: true,
        motion_patterns: patterns.iter().copied().collect::<MotionPatterns>(),
        ..GlassProbeSettings::DEFAULT
    }
}

const SCREEN: (u32, u32) = (1280, 720);
/// A Bar across the top of the screen, 40 pixels high.
const BAR_ORIGIN: (u32, u32) = (0, 0);
const BAR_SIZE: (u32, u32) = (1280, 40);
/// A Dock capsule of 600 × 72 near the bottom, in a window 10 pixels larger on every side.
const DOCK_ORIGIN: (u32, u32) = (330, 610);
const DOCK_SIZE: (u32, u32) = (620, 92);
const DOCK_SHAPE: [f32; 4] = [10.0, 10.0, 610.0, 82.0];

fn bar(name: &str, radii: [f32; 4], glass: GlassProbeSettings, phase: f32) -> Scene {
    Scene {
        name: name.to_owned(),
        origin: BAR_ORIGIN,
        size: BAR_SIZE,
        regions: vec![([0.0, 0.0, 1280.0, 40.0], radii)],
        glass,
        phase,
    }
}

fn dock(name: &str, radii: [f32; 4], glass: GlassProbeSettings, phase: f32) -> Scene {
    Scene {
        name: name.to_owned(),
        origin: DOCK_ORIGIN,
        size: DOCK_SIZE,
        regions: vec![(DOCK_SHAPE, radii)],
        glass,
        phase,
    }
}

fn scenes() -> Vec<Scene> {
    let capsule = [36.0; 4];
    let vivid = glass_of_preset("vivid-glass");
    let mut scenes = Vec::new();
    for radius in [2.0, 8.0, 32.0] {
        scenes.push(Scene {
            name: format!("blur-{radius:02}px"),
            origin: (232, 192),
            size: (816, 336),
            regions: vec![([8.0, 8.0, 808.0, 328.0], [24.0; 4])],
            glass: blur_only(radius),
            phase: 0.0,
        });
    }
    scenes.push(bar(
        "default-bar",
        [0.0; 4],
        GlassProbeSettings::DEFAULT,
        0.0,
    ));
    scenes.push(dock(
        "default-dock",
        capsule,
        GlassProbeSettings::DEFAULT,
        0.0,
    ));
    scenes.push(bar("vivid-bar", [0.0; 4], vivid, 0.0));
    // Vivid Glass flickers its contours: steady at first, then the first phases where a misfire
    // dims them and where it lights them fully, as the product's own light curve says.
    let light = |phase: f32| {
        glass_pass::motion_gain_set(
            vivid.motion_patterns,
            phase,
            vivid.motion_frequency,
            vivid.motion_intensity,
        )
    };
    let first = |wanted: &dyn Fn(f32) -> bool| {
        (1..20_000)
            .map(|step| step as f32 * 0.01)
            .find(|&phase| wanted(light(phase)))
            .expect("the flicker misfires within 200 phases")
    };
    let phases = [0.0, first(&|gain| gain < 0.5), first(&|gain| gain == 1.0)];
    for (index, phase) in phases.into_iter().enumerate() {
        scenes.push(dock(
            &format!("vivid-dock-phase{index}"),
            capsule,
            vivid,
            phase,
        ));
    }
    scenes.push(dock(
        "motion-orbit-dock",
        capsule,
        motion(&[MotionPattern::Orbit]),
        1.5,
    ));
    scenes.push(dock(
        "motion-orbit-flow-depth-dock",
        capsule,
        motion(&[
            MotionPattern::Orbit,
            MotionPattern::Flow,
            MotionPattern::Depth,
        ]),
        1.5,
    ));
    scenes.push(dock(
        "corners-28-8-0-20-dock",
        [28.0, 8.0, 0.0, 20.0],
        GlassProbeSettings::DEFAULT,
        0.0,
    ));
    scenes.push(bar(
        "corner-200-bar",
        [200.0, 0.0, 0.0, 0.0],
        GlassProbeSettings::DEFAULT,
        0.0,
    ));
    // Thickness: more of the backdrop drawn smaller into the Dock, then with the drop of
    // Magnify (the edges small, the middle large).
    for (name, thickness, magnify) in [
        ("thickness-20-dock", 0.2, 1.0),
        ("thickness-40-dock", 0.4, 1.0),
        ("thickness-30-magnify-1.4-dock", 0.3, 1.4),
    ] {
        let mut glass = GlassProbeSettings::DEFAULT;
        glass.lens.thickness = thickness;
        glass.lens.magnify = magnify;
        scenes.push(dock(name, capsule, glass, 0.0));
    }
    scenes
}

/// The Dock with Windy blowing `wind`, the rest of its glass as the registry has it, at `t`
/// seconds of the wind's clock.
fn windy_dock(wind: crate::wind::Wind, t: f32) -> Scene {
    let mut glass = GlassProbeSettings::DEFAULT;
    glass.wind = wind;
    dock(&format!("windy-{}", wind.intensity), [36.0; 4], glass, t)
}

/// The blur of the frost preview, px: a Custom Blur of the kind a Theme sets.
const FROST_BLUR: f32 = 14.0;

/// The Dock of [`windy_dock`] in Custom Blur, which the wind frosts instead of rippling.
fn frosty_dock(wind: crate::wind::Wind, t: f32) -> Scene {
    dock(
        &format!("frosty-{}", wind.intensity),
        [36.0; 4],
        GlassProbeSettings::frosted(FROST_BLUR, wind),
        t,
    )
}

/// A popup above the Dock of the preview: its window, and its rounded body in it.
const POPUP_ORIGIN: (u32, u32) = (490, 380);
const POPUP_SIZE: (u32, u32) = (300, 200);
const POPUP_SHAPE: [f32; 4] = [8.0, 8.0, 292.0, 192.0];

/// The popup above the Dock, in the same wind, in Custom Glass or (`frost`) in Custom Blur.
fn windy_popup(wind: crate::wind::Wind, frost: bool, t: f32) -> Scene {
    let glass = if frost {
        GlassProbeSettings::frosted(FROST_BLUR, wind)
    } else {
        let mut glass = GlassProbeSettings::DEFAULT;
        glass.wind = wind;
        glass
    };
    Scene {
        name: format!("windy-popup-{}", wind.intensity),
        origin: POPUP_ORIGIN,
        size: POPUP_SIZE,
        regions: vec![(POPUP_SHAPE, [18.0; 4])],
        glass,
        phase: t,
    }
}

/// The middle of the window of `scene` on the screen.
fn middle_of(scene: &Scene) -> crate::wind::Point {
    [
        scene.origin.0 as f32 + scene.size.0 as f32 / 2.0,
        scene.origin.1 as f32 + scene.size.1 as f32 / 2.0,
    ]
}

/// A gale: every gust strong and frequent.
const GALE: crate::wind::Wind = crate::wind::Wind {
    intensity: 1.0,
    frequency: 1.0,
    variability: 1.0,
};

/// The first time, in tenths of a second from 0, when `wind` blows above `level` over the Dock.
fn first_time_above(wind: crate::wind::Wind, level: f32) -> f32 {
    let over = middle_of(&dock("", [0.0; 4], GlassProbeSettings::DEFAULT, 0.0));
    (0..6_000)
        .map(|step| step as f32 * 0.1)
        .find(|t| wind.air(f64::from(*t), over).level > level)
        .expect("the gale blows hard within ten minutes")
}

/// Icons of the preview: side, gap, and where their base rests in the Dock's window.
const ICON: f32 = 48.0;
const ICON_PITCH: f32 = 58.0;
const ICON_BASE: f32 = 70.0;
/// Their colours: the orchid scale, the semantic colours and the text of the design system.
const ICON_COLORS: [[f32; 3]; 10] = [
    [184.0, 83.0, 202.0],
    [76.0, 194.0, 255.0],
    [71.0, 199.0, 138.0],
    [232.0, 179.0, 75.0],
    [229.0, 99.0, 107.0],
    [200.0, 135.0, 211.0],
    [117.0, 40.0, 131.0],
    [201.0, 205.0, 216.0],
    [153.0, 52.0, 170.0],
    [218.0, 185.0, 223.0],
];

/// Is `(x, y)`, from the middle of the base of an icon of side `side`, up negative, inside it;
/// and what does it show there: 0 the tile, 1 the round of its glyph, 2 the bar of its glyph.
fn icon_part(x: f32, y: f32, side: f32) -> Option<u8> {
    let half = side / 2.0;
    let (cx, cy) = (x, y + half);
    let radius = side * 0.25;
    let (qx, qy) = (cx.abs() - (half - radius), cy.abs() - (half - radius));
    let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
    if outside > 0.0 {
        return None;
    }
    if cx.hypot(cy + side * 0.1) < side * 0.2 {
        return Some(1);
    }
    if cx.abs() < side * 0.26 && (cy - side * 0.26).abs() < side * 0.05 {
        return Some(2);
    }
    Some(0)
}

/// Paints an icon whose base sits at `(x, base)` of `picture`, leaning `tilt` degrees clockwise
/// around the middle of its base, antialiased with 3 × 3 samples a pixel.
fn paint_icon(picture: &mut Picture, x: f32, base: f32, tilt: f32, color: [f32; 3]) {
    let (sin, cos) = tilt.to_radians().sin_cos();
    let reach = ICON * 1.5;
    let left = (x - reach).max(0.0) as u32;
    let right = ((x + reach) as u32).min(picture.width);
    let top = (base - reach).max(0.0) as u32;
    let bottom = ((base + reach * 0.5) as u32).min(picture.height);
    for py in top..bottom {
        for px in left..right {
            let mut sum = [0.0f32; 3];
            let mut cover = 0.0;
            for sy in 0..3 {
                for sx in 0..3 {
                    let dx = px as f32 + (sx as f32 + 0.5) / 3.0 - x;
                    let dy = py as f32 + (sy as f32 + 0.5) / 3.0 - base;
                    // Back from the screen to the upright icon: the inverse rotation.
                    let (ux, uy) = (cos * dx + sin * dy, -sin * dx + cos * dy);
                    let Some(part) = icon_part(ux, uy, ICON) else {
                        continue;
                    };
                    let shade = 1.15 - 0.3 * (uy + ICON) / ICON;
                    let sample = match part {
                        0 => color.map(|c| c * shade),
                        1 => [236.0, 238.0, 242.0],
                        _ => [20.0, 22.0, 28.0],
                    };
                    for (total, value) in sum.iter_mut().zip(sample) {
                        *total += value;
                    }
                    cover += 1.0;
                }
            }
            if cover == 0.0 {
                continue;
            }
            let under = picture.at(px, py);
            let alpha = cover / 9.0;
            let blend = |channel: usize| {
                let over = sum[channel] / cover;
                (over * alpha + f32::from(under[channel]) * (1.0 - alpha))
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            picture.set(px, py, [blend(0), blend(1), blend(2), 255]);
        }
    }
}

/// Paints an arrow `length` px long through `(x, y)` toward `dir`, in `color`: where the wind blows
/// over a surface.
fn paint_arrow(
    picture: &mut Picture,
    (x, y): (f32, f32),
    dir: [f32; 2],
    length: f32,
    color: [u8; 4],
) {
    let mut dot = |px: f32, py: f32| {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (ix, iy) = ((px + dx as f32).round(), (py + dy as f32).round());
                if ix >= 0.0
                    && iy >= 0.0
                    && (ix as u32) < picture.width
                    && (iy as u32) < picture.height
                {
                    picture.set(ix as u32, iy as u32, color);
                }
            }
        }
    };
    let half = length / 2.0;
    let head = (x + dir[0] * half, y + dir[1] * half);
    let steps = (length * 2.0) as i32;
    for step in 0..=steps {
        let along = -half + length * step as f32 / steps.max(1) as f32;
        dot(x + dir[0] * along, y + dir[1] * along);
    }
    // The two barbs of the head, 150 degrees off the shaft each way.
    for turn in [150f32, -150.0] {
        let (sin, cos) = turn.to_radians().sin_cos();
        let barb = [dir[0] * cos - dir[1] * sin, dir[0] * sin + dir[1] * cos];
        for step in 0..=20 {
            let along = 10.0 * step as f32 / 20.0;
            dot(head.0 + barb[0] * along, head.1 + barb[1] * along);
        }
    }
}

/// One frame of the preview: the screen around the Dock and a popup above it, both in `wind` at
/// `t` (glass or, with `frost`, blur), ten icons leaning with the wind where each stands, an arrow
/// by each surface where the wind blows there (its length grows with the level), and under it all
/// a gauge of the gust level over the Dock.
fn windy_frame(
    gpu: &Gpu,
    frame: &ID3D11Texture2D,
    screen: &Picture,
    wind: crate::wind::Wind,
    frost: bool,
    weather: crate::material_surface::Weather,
    t: f32,
) -> Picture {
    const AROUND: (u32, u32, u32, u32) = (250, 360, 780, 360);
    const GAUGE: u32 = 24;
    let mut dock_scene = if frost {
        frosty_dock(wind, t)
    } else {
        windy_dock(wind, t)
    };
    let mut popup_scene = windy_popup(wind, frost, t);
    dock_scene.glass.weather = weather;
    popup_scene.glass.weather = weather;
    let mut out = Picture::new(AROUND.2, AROUND.3 + GAUGE, [8, 9, 10, 255]);
    for y in 0..AROUND.3 {
        for x in 0..AROUND.2 {
            out.set(x, y, screen.at(AROUND.0 + x, AROUND.1 + y));
        }
    }
    for scene in [&popup_scene, &dock_scene] {
        let window = draw_window(gpu, frame, scene).expect("windy scene");
        let drawn = composed(screen, scene, &window);
        let (left, top) = (scene.origin.0 - AROUND.0, scene.origin.1 - AROUND.1);
        for y in 0..drawn.height {
            for x in 0..drawn.width {
                out.set(left + x, top + y, drawn.at(x, y));
            }
        }
    }
    let (left, top) = (DOCK_ORIGIN.0 - AROUND.0, DOCK_ORIGIN.1 - AROUND.1);
    let first = DOCK_SHAPE[0]
        + (DOCK_SHAPE[2] - DOCK_SHAPE[0] - ICON_PITCH * 10.0) / 2.0
        + ICON_PITCH / 2.0;
    let time = f64::from(t);
    for (index, color) in ICON_COLORS.iter().enumerate() {
        let along = first + ICON_PITCH * index as f32;
        // Each icon a damped spring of its own, as the Dock leans them, in the wind where it
        // stands on the screen; the wind across it (along the Dock) leans it.
        let at = [
            DOCK_ORIGIN.0 as f32 + along,
            DOCK_ORIGIN.1 as f32 + ICON_BASE - ICON / 2.0,
        ];
        let tilt = wind.lean_deg(time, at, [1.0, 0.0], crate::wind::Sway::of(index as u32));
        paint_icon(
            &mut out,
            left as f32 + along,
            top as f32 + ICON_BASE,
            tilt,
            *color,
        );
    }
    // Where the wind blows over each surface: the popup's arrow in its corner, the Dock's beside it.
    let arrow = [236, 238, 242, 255];
    for (scene, place) in [
        (
            &popup_scene,
            (
                (POPUP_ORIGIN.0 - AROUND.0) as f32 + 40.0,
                (POPUP_ORIGIN.1 - AROUND.1) as f32 + 40.0,
            ),
        ),
        (
            &dock_scene,
            (left as f32 - 40.0, top as f32 + DOCK_SIZE.1 as f32 / 2.0),
        ),
    ] {
        let air = wind.air(time, middle_of(scene));
        paint_arrow(&mut out, place, air.dir, 14.0 + 30.0 * air.level, arrow);
    }
    // The gauge: the level over the Dock now, in the orchid of the design system on its raised
    // night.
    let level = wind.air(time, middle_of(&dock_scene)).level;
    let (gauge_left, gauge_width) = (
        left + DOCK_SHAPE[0] as u32,
        (DOCK_SHAPE[2] - DOCK_SHAPE[0]) as u32,
    );
    for y in AROUND.3 + 9..AROUND.3 + 15 {
        for x in 0..gauge_width {
            let lit = (x as f32) < level * gauge_width as f32;
            out.set(
                gauge_left + x,
                y,
                if lit {
                    [184, 83, 202, 255]
                } else {
                    [20, 22, 28, 255]
                },
            );
        }
    }
    out
}

/// The wind of the preview: strong and gusty, at the Intensity the owner tried (95 %).
const PREVIEW: crate::wind::Wind = crate::wind::Wind {
    intensity: 0.95,
    frequency: 0.6,
    variability: 1.0,
};

/// How long the preview plays, frames at 30 per second.
const PREVIEW_FRAMES: u32 = 240;

/// Windy: eight seconds at 30 frames per second of a Dock and a popup above it in the wind
/// of [`PREVIEW`], once in Custom Glass (its ripples) and once in Custom Blur (its frost), as
/// `bench/{glass,blur}/frame-NNN.png`, the icons leaning on their springs and an arrow by each
/// surface where the wind blows there. Both start a second before the first strong gust that comes
/// from the right (blows to the left) and veers; `bench/wind.txt` says when and which gusts come,
/// and `bench/sheet-{glass,blur}.png` lay eight frames, one a second, left to right and top down.
#[test]
#[ignore = "writes pictures: needs LOOF_GLASS_BENCH_OUT"]
fn render_wind() {
    let out = std::path::PathBuf::from(
        std::env::var_os(OUT_ENV).unwrap_or_else(|| panic!("{OUT_ENV} names the output folder")),
    )
    .join("bench");
    let only_warp = std::env::var(DEVICE_ENV).is_ok_and(|value| value.eq_ignore_ascii_case("warp"));
    let gpu = gpu(only_warp).expect("a Direct3D 11 device");
    let screen = backdrop(SCREEN.0, SCREEN.1);
    let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
    let wind = PREVIEW;
    let chosen = wind
        .gusts(crate::wind::SEED, 5.0, 3_600.0)
        .find(|gust| gust.peak > 0.75 && gust.angle.cos() < -0.85 && gust.veer.abs() > 0.9)
        .expect("a strong gust from the right that veers");
    // It reaches the Dock that much after its start.
    let over = middle_of(&windy_dock(wind, 0.0));
    let start = ((chosen.start + chosen.delay(over) - 1.0) * 10.0).floor() / 10.0;
    let end = start + f64::from(PREVIEW_FRAMES) / 30.0;
    let gusts: Vec<String> = wind
        .gusts(crate::wind::SEED, start - 8.0, end)
        .map(|gust| {
            format!(
                "{:+.1} s peak {:.2} toward {:.0} deg veering {:+.0} deg over {:.1} s",
                gust.start - start,
                gust.peak,
                gust.angle.to_degrees().rem_euclid(360.0),
                gust.veer.to_degrees(),
                gust.life()
            )
        })
        .collect();
    std::fs::create_dir_all(&out).expect("output folder");
    std::fs::write(
        out.join("wind.txt"),
        format!(
            "{wind:?}, from {start} s (0 deg: toward the right, 90: down)\ngusts at the screen's centre:\n{}\n",
            gusts.join("\n")
        ),
    )
    .expect("wind.txt");
    for (name, frost) in [("glass", false), ("blur", true)] {
        let folder = out.join(name);
        std::fs::create_dir_all(&folder).expect("output folder");
        let mut sheet = Vec::new();
        for index in 0..PREVIEW_FRAMES {
            let t = start as f32 + index as f32 / 30.0;
            let picture = windy_frame(
                &gpu,
                &frame,
                &screen,
                wind,
                frost,
                crate::material_surface::Weather::CLEAR,
                t,
            );
            picture.write_png(&folder.join(format!("frame-{index:03}.png")));
            if index % 30 == 0 {
                sheet.push(picture);
            }
        }
        let rows: Vec<Picture> = sheet
            .chunks(2)
            .map(|pair| Picture::side_by_side(pair, 6))
            .collect();
        Picture::stacked(&rows, 6).write_png(&out.join(format!("sheet-{name}.png")));
        println!("[glass-bench] windy {name}: {PREVIEW_FRAMES} frames from {start} s");
    }
}

/// The Rain and the Lightning of Weather: writes `weather/{glass,blur}-<run>-NN.png`, the
/// Dock and a popup in the rain at moments a second apart (`rain`), in the rain pushed by a gale
/// (`rain-wind`), and through the first strike of a storm, before it, its two strikes and its
/// afterglow, white (`flash`) and tinted (`flash-tint`), with the sheets
/// `weather/sheet-<run>-{glass,blur}.png`.
#[test]
#[ignore = "writes pictures: needs LOOF_GLASS_BENCH_OUT"]
fn render_weather() {
    use loof_style::weather::{Weather, flashes};
    let out = std::path::PathBuf::from(
        std::env::var_os(OUT_ENV).unwrap_or_else(|| panic!("{OUT_ENV} names the output folder")),
    )
    .join("weather");
    std::fs::create_dir_all(&out).expect("output folder");
    let only_warp = std::env::var(DEVICE_ENV).is_ok_and(|value| value.eq_ignore_ascii_case("warp"));
    let gpu = gpu(only_warp).expect("a Direct3D 11 device");
    let screen = backdrop(SCREEN.0, SCREEN.1);
    let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
    let calm = crate::wind::Wind {
        intensity: 0.0,
        ..PREVIEW
    };
    let flash = flashes(0.5, 20.0, 400.0)[0];
    let gale = crate::wind::Wind {
        intensity: 0.9,
        ..PREVIEW
    };
    let runs: [(&str, crate::wind::Wind, Weather, Vec<f32>); 4] = [
        (
            "rain",
            calm,
            Weather {
                rain: 0.8,
                ..Weather::CLEAR
            },
            (0..8).map(|second| 30.0 + second as f32).collect(),
        ),
        (
            "rain-wind",
            gale,
            Weather {
                rain: 0.8,
                drop_speed: 0.9,
                drop_impact: 1.0,
                ..Weather::CLEAR
            },
            (0..8).map(|second| 30.0 + second as f32 * 0.5).collect(),
        ),
        (
            "flash",
            calm,
            Weather {
                lightning: 0.5,
                bolt: 0.8,
                ..Weather::CLEAR
            },
            [-0.3, 0.0, 0.02, 0.05, 0.2, 0.4, 0.8, 1.5]
                .iter()
                .map(|after| flash + after)
                .collect(),
        ),
        (
            "flash-tint",
            calm,
            Weather {
                lightning: 0.7,
                bolt: 1.0,
                light: [0.86, 0.55, 0.9],
                ..Weather::CLEAR
            },
            [-0.3, 0.0, 0.02, 0.05, 0.2, 0.4, 0.8, 1.5]
                .iter()
                .map(|after| flash + after)
                .collect(),
        ),
    ];
    for (run, wind, weather, times) in runs {
        for (name, frost) in [("glass", false), ("blur", true)] {
            let mut sheet = Vec::new();
            for (index, t) in times.iter().enumerate() {
                let picture = windy_frame(&gpu, &frame, &screen, wind, frost, weather, *t);
                picture.write_png(&out.join(format!("{name}-{run}-{index:02}.png")));
                sheet.push(picture);
            }
            let rows: Vec<Picture> = sheet
                .chunks(2)
                .map(|pair| Picture::side_by_side(pair, 6))
                .collect();
            Picture::stacked(&rows, 6).write_png(&out.join(format!("sheet-{run}-{name}.png")));
        }
    }
    println!("[glass-bench] weather: first flash at {flash} s");
}

/// Rainy and Lightning: clear weather draws the glass as it was, rain moves what is seen
/// through its drops, and a flash brightens the glass while it lasts, on Glass and on Blur.
#[test]
fn rain_and_lightning_draw_on_the_glass_and_clear_weather_leaves_it() {
    use loof_style::weather::{Weather, flashes};
    let gpu = gpu(true).expect("a WARP device");
    let screen = backdrop(SCREEN.0, SCREEN.1);
    let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
    let calm = crate::wind::Wind {
        intensity: 0.0,
        ..GALE
    };
    // A flash a second or more into its slot: just before it, its slot has drawn nothing yet.
    let flash = flashes(0.5, 20.0, 700.0)
        .into_iter()
        .find(|start| start.rem_euclid(loof_style::weather::FLASH_SLOT) >= 1.0)
        .expect("a flash late in its slot");
    for frost in [false, true] {
        let draw = |weather: Weather, t: f32| {
            let mut scene = if frost {
                frosty_dock(calm, t)
            } else {
                windy_dock(calm, t)
            };
            scene.glass.weather = weather;
            draw_window(&gpu, &frame, &scene).expect("weather scene")
        };
        let clear = draw(Weather::CLEAR, 33.0);
        let rain = Weather {
            rain: 1.0,
            ..Weather::CLEAR
        };
        let changed = clear
            .chunks(4)
            .zip(draw(rain, 33.0).chunks(4))
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > 8))
            .count();
        assert!(
            changed > clear.len() / 4 / 200,
            "frost {frost}: the drops show ({changed})"
        );
        let storm = Weather {
            lightning: 1.0,
            bolt: 1.0,
            ..Weather::CLEAR
        };
        let light = |pixels: &[u8]| pixels.iter().map(|value| u64::from(*value)).sum::<u64>();
        assert_eq!(
            draw(storm, flash - 0.5),
            draw(Weather::CLEAR, flash - 0.5),
            "frost {frost}: no flash, nothing changes"
        );
        assert!(
            light(&draw(storm, flash + 0.01)) > light(&draw(Weather::CLEAR, flash + 0.01)),
            "frost {frost}: the flash brightens the glass"
        );
    }
}

/// Windy frosts a Custom Blur: no intensity leaves the blur as it is, a gale whitens and
/// blurs a good share of it, and the frost moves with time.
#[test]
fn windy_frosts_a_blur_and_no_wind_leaves_it() {
    let gpu = gpu(true).expect("a WARP device");
    let screen = backdrop(SCREEN.0, SCREEN.1);
    let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
    let draw = |scene: Scene| draw_window(&gpu, &frame, &scene).expect("frosty scene");
    let gust = first_time_above(GALE, 0.8);
    let calm = crate::wind::Wind {
        intensity: 0.0,
        ..GALE
    };
    let plain = draw(frosty_dock(calm, gust));
    let frosted = draw(frosty_dock(GALE, gust));
    let later = draw(frosty_dock(GALE, gust + 0.5));
    let changed = |a: &[u8], b: &[u8]| {
        a.chunks(4)
            .zip(b.chunks(4))
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > 8))
            .count()
    };
    let pixels = plain.len() / 4;
    assert!(
        changed(&plain, &frosted) > pixels / 20,
        "a gale frosts a good share of the blur"
    );
    assert!(changed(&frosted, &later) > pixels / 100, "the frost moves");
    let brightness = |picture: &[u8]| -> f64 {
        picture
            .chunks(4)
            .map(|p| f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2]))
            .sum::<f64>()
    };
    assert!(
        brightness(&frosted) > brightness(&plain),
        "frost whitens what it covers"
    );
}

#[test]
fn windy_moves_what_is_behind_and_no_wind_leaves_it() {
    let gpu = gpu(true).expect("a WARP device");
    let screen = backdrop(SCREEN.0, SCREEN.1);
    let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
    let draw = |scene: Scene| draw_window(&gpu, &frame, &scene).expect("windy scene");
    let gust = first_time_above(GALE, 0.8);
    let still = draw(dock("still", [36.0; 4], GlassProbeSettings::DEFAULT, gust));
    let calm = draw(windy_dock(
        crate::wind::Wind {
            intensity: 0.0,
            ..GALE
        },
        gust,
    ));
    assert_eq!(
        still, calm,
        "a wind of no intensity draws the glass as it was"
    );
    let windy = draw(windy_dock(GALE, gust));
    let later = draw(windy_dock(GALE, gust + 0.5));
    let changed = |a: &[u8], b: &[u8]| {
        a.chunks(4)
            .zip(b.chunks(4))
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > 8))
            .count()
    };
    let pixels = still.len() / 4;
    assert!(
        changed(&still, &windy) > pixels / 20,
        "a gale moves a good share of what is behind"
    );
    assert!(
        changed(&windy, &later) > pixels / 50,
        "the wind runs with time"
    );
}

#[test]
fn an_icon_leans_with_the_gust() {
    let mut upright = Picture::new(120, 120, [0, 0, 0, 255]);
    let mut leaning = upright.clone();
    paint_icon(&mut upright, 60.0, 100.0, 0.0, ICON_COLORS[0]);
    paint_icon(
        &mut leaning,
        60.0,
        100.0,
        crate::wind::MAX_TILT_DEG,
        ICON_COLORS[0],
    );
    // Clockwise around the middle of its base: the top goes right, the base stays down.
    let lit = |picture: &Picture, y: u32| -> f32 {
        let xs: Vec<u32> = (0..120).filter(|x| picture.at(*x, y)[0] > 40).collect();
        xs.iter().sum::<u32>() as f32 / xs.len().max(1) as f32
    };
    let top = lit(&leaning, 60) - lit(&upright, 60);
    assert!(top > 4.0, "{top}");
    let lowest = |picture: &Picture| -> u32 {
        (0..120)
            .rev()
            .find(|y| (0..120).any(|x| picture.at(x, *y)[0] > 40))
            .expect("a painted icon")
    };
    assert!(lowest(&leaning).abs_diff(lowest(&upright)) <= 4);
}

#[test]
#[ignore = "writes pictures: needs LOOF_GLASS_BENCH_OUT"]
fn render_scenes() {
    let out = std::path::PathBuf::from(
        std::env::var_os(OUT_ENV).unwrap_or_else(|| panic!("{OUT_ENV} names the output folder")),
    );
    std::fs::create_dir_all(&out).expect("output folder");
    let only_warp = std::env::var(DEVICE_ENV).is_ok_and(|value| value.eq_ignore_ascii_case("warp"));
    let gpu = gpu(only_warp).expect("a Direct3D 11 device");
    println!("[glass-bench] device: {}", gpu.name);
    let screen = backdrop(SCREEN.0, SCREEN.1);
    screen.write_png(&out.join("backdrop.png"));
    let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
    let mut report = format!("device: {}\nscreen: {}x{}\n", gpu.name, SCREEN.0, SCREEN.1);
    let mut pictures = std::collections::HashMap::new();
    for scene in scenes() {
        let window = draw_window(&gpu, &frame, &scene)
            .unwrap_or_else(|error| panic!("scene {} failed: {error}", scene.name));
        let picture = composed(&screen, &scene, &window);
        picture.write_png(&out.join(format!("{}.png", scene.name)));
        println!("[glass-bench] {}.png", scene.name);
        report.push_str(&format!("\n{scene:?}\n"));
        let zoom = corner_zoom(&picture, &scene);
        pictures.insert(scene.name.clone(), (picture, zoom));
    }
    // The corners of the regions, four times as large: one row per scene.
    let corners: Vec<Picture> = [
        "default-dock",
        "corners-28-8-0-20-dock",
        "default-bar",
        "corner-200-bar",
        "vivid-dock-phase0",
    ]
    .iter()
    .map(|name| pictures[*name].1.clone())
    .collect();
    Picture::stacked(&corners, 8).write_png(&out.join("corners-zoom.png"));
    println!("[glass-bench] corners-zoom.png");
    let pictures: std::collections::HashMap<String, Picture> = pictures
        .into_iter()
        .map(|(name, (picture, _))| (name, picture))
        .collect();
    // The board: each window raw, then through the glass, twice as large.
    let raw_dock = screen.crop(DOCK_ORIGIN.0, DOCK_ORIGIN.1, DOCK_SIZE.0, DOCK_SIZE.1);
    let raw_bar = screen.crop(BAR_ORIGIN.0, BAR_ORIGIN.1, 620, BAR_SIZE.1);
    let bar_part = |name: &str| pictures[name].crop(0, 0, 620, BAR_SIZE.1).enlarged(2);
    let board = Picture::stacked(
        &[
            raw_dock.enlarged(2),
            pictures["default-dock"].enlarged(2),
            pictures["vivid-dock-phase0"].enlarged(2),
            raw_bar.enlarged(2),
            bar_part("default-bar"),
            bar_part("vivid-bar"),
        ],
        8,
    );
    board.write_png(&out.join("board-raw-vs-glass.png"));
    println!("[glass-bench] board-raw-vs-glass.png");
    std::fs::write(out.join("scenes.txt"), report).expect("scenes.txt");
}

/// The software device, which every Windows has: the cut of the corners read in the pixels.
#[test]
fn a_round_corner_is_cut_where_a_square_corner_is_painted() {
    let gpu = gpu(true).expect("the WARP device");
    let mut screen = Picture::new(160, 96, [0, 0, 0, 255]);
    for y in 0..96 {
        for x in 0..160 {
            screen.set(x, y, opaque([x as f32 * 1.5, y as f32 * 2.5, 128.0]));
        }
    }
    let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
    let scene = Scene {
        name: "corners".to_owned(),
        origin: (16, 12),
        size: (128, 72),
        regions: vec![([8.0, 8.0, 120.0, 64.0], [28.0, 0.0, 0.0, 0.0])],
        glass: GlassProbeSettings::DEFAULT,
        phase: 0.0,
    };
    let window = draw_window(&gpu, &frame, &scene).expect("the scene draws");
    let alpha = |x: u32, y: u32| window[((y * 128 + x) * 4 + 3) as usize];
    // Top left, radius 28: the corner of the rectangle lies outside the arc.
    assert_eq!(alpha(9, 9), 0, "the round corner is cut");
    // Top right and bottom right, radius 0: painted to the corner.
    assert_eq!(alpha(118, 9), 255, "the square corner is painted");
    assert_eq!(alpha(118, 62), 255, "the square corner is painted");
    // Outside the region, nothing.
    assert_eq!(alpha(4, 40), 0);
    // The middle of a default glass shows the backdrop where the window stands on it.
    let picture = composed(&screen, &scene, &window);
    let (x, y) = (64, 36);
    let through = picture.at(x, y);
    let behind = screen.at(scene.origin.0 + x, scene.origin.1 + y);
    for channel in 0..3 {
        assert!(
            through[channel].abs_diff(behind[channel]) <= 3,
            "the middle shows the backdrop: {through:?} over {behind:?}"
        );
    }
}

/// A thick glass shows more of what is behind it, drawn smaller about its middle: away from
/// the middle a point shows the backdrop from further out, the middle stays in place.
#[test]
fn a_thick_glass_shows_a_wider_backdrop_drawn_smaller() {
    let gpu = gpu(true).expect("the WARP device");
    let mut screen = Picture::new(160, 96, [0, 0, 0, 255]);
    for y in 0..96 {
        for x in 0..160 {
            screen.set(x, y, opaque([x as f32 * 1.5, y as f32 * 2.5, 128.0]));
        }
    }
    let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
    let seen = |thickness: f32| {
        let mut glass = blur_only(0.0);
        glass.lens.thickness = thickness;
        let scene = Scene {
            name: "thickness".to_owned(),
            origin: (16, 12),
            size: (128, 72),
            regions: vec![([8.0, 8.0, 120.0, 64.0], [0.0; 4])],
            glass,
            phase: 0.0,
        };
        let window = draw_window(&gpu, &frame, &scene).expect("the scene draws");
        composed(&screen, &scene, &window)
    };
    let (flat, thick) = (seen(0.0), seen(0.3));
    // The middle of the region, (64, 36): in place.
    for channel in 0..3 {
        assert!(
            flat.at(64, 36)[channel].abs_diff(thick.at(64, 36)[channel]) <= 3,
            "the middle stays: {:?} vs {:?}",
            flat.at(64, 36),
            thick.at(64, 36)
        );
    }
    // 34 px left of it the backdrop is read about 10 px further left: darker in red, which grows
    // 1.5 a pixel to the right.
    let (left, left_thick) = (flat.at(30, 36)[0], thick.at(30, 36)[0]);
    assert!(
        left > left_thick && left - left_thick >= 10,
        "further out on the left: {left} vs {left_thick}"
    );
    // And below it, further down: more green.
    let (low, low_thick) = (flat.at(64, 58)[1], thick.at(64, 58)[1]);
    assert!(low_thick > low, "further out below: {low} vs {low_thick}");
}

#[test]
fn the_glass_presets_of_the_registry_read_into_valid_glasses() {
    let vivid = glass_of_preset("vivid-glass");
    assert!(vivid.is_valid(), "{vivid:?}");
    assert!(vivid.neon && vivid.motion_enabled);
    assert_eq!(vivid.motion_target, MotionTarget::Neon);
    assert_eq!(
        vivid.motion_patterns,
        MotionPatterns::only(MotionPattern::Flicker)
    );
    let clear = glass_of_preset("clear-glass");
    assert!(clear.is_valid(), "{clear:?}");
    assert!(!clear.neon && !clear.motion_enabled);
}

/// Run: `cargo test --release --locked -p loof-shell-native glass_bench::wave::wave_cost -- --ignored --nocapture`
/// (`LOOF_GLASS_BENCH_DEVICE=warp` forces the software device; `LOOF_GLASS_BENCH_OUT`, when set,
/// also receives `wave-cost.txt`).
///
/// The draw of a Dock during its wave, timed step by step on the CPU. The Dock capsule
/// changes its width, height and place by fractions of a pixel at every draw, as the GPUI host sets
/// it about 185 times a second during the wave. Each draw repeats what
/// `MaterialSurfaceInner::draw_capture` does, with the functions of the product (`import_capture`,
/// the pass, `region_brush`, `fill_outline`) and a real Composition drawing surface on the device of
/// the bench, without any window: the state and its locks, the capture (a fresh frame, or the one in
/// reserve as `reshape` draws it), the blur effect of Direct2D or the pass and each of its steps,
/// then `BeginDraw`, the cut of each region and `EndDraw`. What it leaves out: the GPUI host
/// (`set_spec`, the window region and place of the background window), the reads of the window
/// (`ClientToScreen`, timed here on a point), the capture itself and the pose telemetry.
mod wave {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use windows::Foundation::Size;
    use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
    use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
    use windows::System::DispatcherQueueController;
    use windows::UI::Composition::{
        CompositionDrawingSurface, CompositionGraphicsDevice, Compositor, SpriteVisual,
    };
    use windows::Win32::Foundation::{HANDLE, POINT, RECT, SIZE};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D1_BORDER_MODE_HARD, D2D1_COLOR_F,
    };
    use windows::Win32::Graphics::Direct2D::{
        CLSID_D2D1GaussianBlur, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1_BITMAP_OPTIONS_TARGET, D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED,
        D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION,
        D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_PROPERTY_TYPE_ENUM,
        D2D1_PROPERTY_TYPE_FLOAT, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Image, ID2D1PathGeometry,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_QUERY, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP,
        D3D11_QUERY_TIMESTAMP_DISJOINT, ID3D11DeviceContext, ID3D11Query, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
        DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice,
        IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread};
    use windows::Win32::System::WinRT::Composition::{
        ICompositionDrawingSurfaceInterop, ICompositorInterop,
    };
    use windows::Win32::System::WinRT::Direct3D11::{
        CreateDirect3D11SurfaceFromDXGISurface, IDirect3DDxgiInterfaceAccess,
    };
    use windows::Win32::System::WinRT::{
        CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
        DispatcherQueueOptions,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };
    use windows::core::Interface;
    use windows_numerics::Vector3;

    use super::super::{
        GlassProbeSettings, MotionPattern, RESHAPE_LINGER, Region, RenderMode, RenderState,
        Reshaper, fill_outline, import_capture, pass_region, region_brush, regions,
        set_draw_transform,
    };
    use super::{
        DEVICE_ENV, Gpu, OUT_ENV, backdrop, bitmap_properties, blur_only, frame_texture, gpu,
        motion,
    };
    use crate::composition::GlassGeometry;
    use crate::glass_pass::{self, GlassPass, PassDraw, PassStep};

    /// The screen of the wave, and the client area of the Dock window, centered at its bottom.
    const SCREEN: (u32, u32) = (2560, 1440);
    const WINDOW: (u32, u32) = (900, 140);
    const ORIGIN: (u32, u32) = ((SCREEN.0 - WINDOW.0) / 2, SCREEN.1 - WINDOW.1);
    /// Draws a second during the wave: one per frame of the interface at 144 Hz, and one
    /// per capture frame.
    const RATE: f64 = 185.0;
    /// Timed draws per scenario, after `WARM_UP` that are not: the first makes the pass.
    const DRAWS: usize = 1200;
    const WARM_UP: usize = 30;
    /// Draws per scenario whose GPU time is read, each waited for: a run of its own.
    const GPU_DRAWS: usize = 200;
    /// Radius of the corners of the capsule.
    const RADIUS: f32 = 20.0;

    /// The capsule of the Dock at `draw`: one swell a second, as the measured pointer swept the
    /// Dock once a second; 406 to 446 pixels wide (41 whole widths, 42 sizes), 67 high
    /// give or take 0.4, centered, its bottom 8 pixels above the bottom of the window. `resized`:
    /// the window follows the capsule, 10 pixels larger on every side.
    fn capsule(draw: usize, resized: bool) -> (SIZE, GlassGeometry) {
        let t = draw as f32 / RATE as f32;
        let swell = 0.5 - 0.5 * (std::f32::consts::TAU * t).cos();
        let width = 406.0 + 40.0 * swell + 0.3 * (t * 17.3).sin();
        let height = 67.0 + 0.4 * (std::f32::consts::TAU * 0.7 * t).sin();
        let (window, left, top) = if resized {
            (
                SIZE {
                    cx: width.ceil() as i32 + 20,
                    cy: height.ceil() as i32 + 20,
                },
                10.0,
                10.0,
            )
        } else {
            (
                SIZE {
                    cx: WINDOW.0 as i32,
                    cy: WINDOW.1 as i32,
                },
                (WINDOW.0 as f32 - width) / 2.0,
                WINDOW.1 as f32 - 8.0 - height,
            )
        };
        (
            window,
            GlassGeometry {
                left,
                top,
                right: left + width,
                bottom: top + height,
                radius_top_left: RADIUS,
                radius_top_right: RADIUS,
                radius_bottom_right: RADIUS,
                radius_bottom_left: RADIUS,
            },
        )
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Step {
        /// The state cloned under its lock, then the draw, source context and reserve locks.
        State,
        /// A fresh frame imported and copied into the reserve, or the reserve taken.
        Import,
        /// The Gaussian blur effect of Direct2D made on the whole capture (Blur).
        BlurEffect,
        /// Where the window stands on its monitor.
        Monitor,
        /// The resize of the Composition surface, when the window changes size.
        Resize,
        /// The regions of the pass, and the texture of a fresh frame.
        PassInputs,
        PassLock,
        PassBackdrop,
        PassTarget,
        PassConstants,
        PassBind,
        PassDraw,
        PassClear,
        PassRelease,
        BeginDraw,
        /// The transform and the clear of the surface.
        Clear,
        /// `region_brush`, for each region.
        Brush,
        /// `fill_outline`, for each region.
        Fill,
        EndDraw,
        /// A flush of the Direct3D context after `EndDraw` (`Variant::Flushed`).
        Flush,
        /// The present of a swap chain (`Variant::SwapChain`).
        Present,
        /// The messages of the thread: the commits of the compositor. Not in the draw.
        Commit,
    }

    const STEPS: [Step; 22] = [
        Step::State,
        Step::Import,
        Step::BlurEffect,
        Step::Monitor,
        Step::Resize,
        Step::PassInputs,
        Step::PassLock,
        Step::PassBackdrop,
        Step::PassTarget,
        Step::PassConstants,
        Step::PassBind,
        Step::PassDraw,
        Step::PassClear,
        Step::PassRelease,
        Step::BeginDraw,
        Step::Clear,
        Step::Brush,
        Step::Fill,
        Step::EndDraw,
        Step::Flush,
        Step::Present,
        Step::Commit,
    ];

    impl Step {
        fn label(self) -> &'static str {
            match self {
                Step::State => "state + locks",
                Step::Import => "import_capture / reserve",
                Step::BlurEffect => "D2D blur effect",
                Step::Monitor => "monitor reads",
                Step::Resize => "surface Resize",
                Step::PassInputs => "pass inputs",
                Step::PassLock => "pass: ID2D1Multithread Enter",
                Step::PassBackdrop => "pass: set_backdrop (copy+mips)",
                Step::PassTarget => "pass: ensure_target",
                Step::PassConstants => "pass: stages+region_constants",
                Step::PassBind => "pass: bind state",
                Step::PassDraw => "pass: upload+Draw",
                Step::PassClear => "pass: ClearState",
                Step::PassRelease => "pass: Leave",
                Step::BeginDraw => "surface BeginDraw",
                Step::Clear => "transform + Clear",
                Step::Brush => "region_brush",
                Step::Fill => "fill_outline",
                Step::EndDraw => "surface EndDraw",
                Step::Flush => "D3D11 Flush",
                Step::Present => "swap chain Present",
                Step::Commit => "(commit: thread messages)",
            }
        }
    }

    impl From<PassStep> for Step {
        fn from(step: PassStep) -> Self {
            match step {
                PassStep::Locked => Step::PassLock,
                PassStep::Backdrop => Step::PassBackdrop,
                PassStep::Target { .. } => Step::PassTarget,
                PassStep::Constants => Step::PassConstants,
                PassStep::Bound => Step::PassBind,
                PassStep::Drawn => Step::PassDraw,
                PassStep::Cleared => Step::PassClear,
                PassStep::Released => Step::PassRelease,
            }
        }
    }

    /// The time each step of a draw takes: the time since the previous mark goes to the step that
    /// ends.
    struct Clock {
        last: Instant,
        spent: [Duration; STEPS.len()],
        targets_made: usize,
    }

    impl Clock {
        fn new() -> Self {
            Self {
                last: Instant::now(),
                spent: [Duration::ZERO; STEPS.len()],
                targets_made: 0,
            }
        }

        fn start(&mut self) {
            self.spent = [Duration::ZERO; STEPS.len()];
            self.last = Instant::now();
        }

        fn mark(&mut self, step: Step) {
            let now = Instant::now();
            self.spent[step as usize] += now - self.last;
            self.last = now;
        }
    }

    // A bench scenario: the size of a Glass's settings does not matter here.
    #[allow(clippy::large_enum_variant)]
    #[derive(Clone, Copy)]
    enum Material {
        /// Blur as the product draws it: the Gaussian blur effect of Direct2D.
        BlurEffect(f32),
        /// A Glass drawn by the pass.
        Pass(GlassProbeSettings),
    }

    struct Scenario {
        name: String,
        material: Material,
        /// A fresh capture frame at every draw, or the reserve only (the `reshape` path).
        fresh: bool,
        /// The window follows the capsule.
        resized: bool,
        /// Draws between two dispatches of the messages of the thread, where the compositor
        /// commits: 1 as a thread that commits after each draw.
        commit_every: usize,
        variant: Variant,
        /// The wall clock of the first draw, seconds: where the weather and the wind start.
        start: f32,
    }

    /// What the draw does besides the product's, to find where the commit spends its time.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Variant {
        /// The draw of the product.
        Product,
        /// The product, then the Direct3D context flushed by hand after `EndDraw`.
        Flushed,
        /// The surface only cleared: no region is filled.
        ClearOnly,
        /// Each region filled with a solid color instead of the material.
        Solid,
        /// `BeginDraw` on the bounds of the previous and the current capsule only.
        UpdateRect,
        /// A swap chain for composition, drawn by Direct2D and presented, instead of the drawing
        /// surface: no commit of the compositor carries the drawing.
        SwapChain,
    }

    /// The swap chain of `Variant::SwapChain`, its back buffer as a Direct2D target, and the visual
    /// that shows it.
    struct SwapTarget {
        chain: IDXGISwapChain1,
        bitmap: ID2D1Bitmap1,
        context: ID2D1DeviceContext,
        _visual: SpriteVisual,
    }

    impl SwapTarget {
        fn new(gpu: &Gpu, compositor: &Compositor) -> windows::core::Result<Self> {
            let dxgi: IDXGIDevice = gpu.device.cast()?;
            let factory: IDXGIFactory2 = unsafe { dxgi.GetAdapter()?.GetParent()? };
            let chain = unsafe {
                factory.CreateSwapChainForComposition(
                    &gpu.device,
                    &DXGI_SWAP_CHAIN_DESC1 {
                        Width: WINDOW.0,
                        Height: WINDOW.1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                        BufferCount: 2,
                        Scaling: DXGI_SCALING_STRETCH,
                        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                        ..Default::default()
                    },
                    None,
                )?
            };
            let context = unsafe { gpu.d2d_device.CreateDeviceContext(Default::default())? };
            let buffer: IDXGISurface = unsafe { chain.GetBuffer(0)? };
            let bitmap = unsafe {
                context.CreateBitmapFromDxgiSurface(
                    &buffer,
                    Some(&bitmap_properties(
                        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    )),
                )?
            };
            let interop: ICompositorInterop = compositor.cast()?;
            let surface = unsafe { interop.CreateCompositionSurfaceForSwapChain(&chain)? };
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetBrush(&compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
            Ok(Self {
                chain,
                bitmap,
                context,
                _visual: visual,
            })
        }
    }

    /// One material surface, as `MaterialSurfaceInner` keeps it.
    struct Surface {
        _graphics: CompositionGraphicsDevice,
        _drawing: CompositionDrawingSurface,
        interop: ICompositionDrawingSurfaceInterop,
        size: SIZE,
        state: Mutex<RenderState>,
        draw_lock: Mutex<()>,
        context: Mutex<ID2D1DeviceContext>,
        cache: Mutex<Option<ID2D1Bitmap1>>,
        pass: Option<GlassPass>,
        paths: Vec<Option<(Region, ID2D1PathGeometry)>>,
        /// The immediate context of the device (`Variant::Flushed`).
        d3d: ID3D11DeviceContext,
        /// The bounds of the regions drawn last (`Variant::UpdateRect`).
        previous: Option<RECT>,
        swap: Option<SwapTarget>,
    }

    impl Surface {
        fn new(
            gpu: &Gpu,
            compositor: &Compositor,
            mode: RenderMode,
            variant: Variant,
        ) -> windows::core::Result<Self> {
            let interop: ICompositorInterop = compositor.cast()?;
            let graphics = unsafe { interop.CreateGraphicsDevice(&gpu.d2d_device)? };
            let drawing = graphics.CreateDrawingSurface(
                Size {
                    Width: WINDOW.0 as f32,
                    Height: WINDOW.1 as f32,
                },
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let size = SIZE {
                cx: WINDOW.0 as i32,
                cy: WINDOW.1 as i32,
            };
            let context = unsafe { gpu.d2d_device.CreateDeviceContext(Default::default())? };
            Ok(Self {
                interop: drawing.cast()?,
                _graphics: graphics,
                _drawing: drawing,
                size,
                state: Mutex::new(RenderState {
                    size,
                    geometries: Vec::new(),
                    hill: None,
                    more_hills: Vec::new(),
                    mode,
                }),
                draw_lock: Mutex::new(()),
                context: Mutex::new(context),
                cache: Mutex::new(None),
                pass: None,
                paths: Vec::new(),
                d3d: unsafe { gpu.device.GetImmediateContext()? },
                previous: None,
                swap: if variant == Variant::SwapChain {
                    Some(SwapTarget::new(gpu, compositor)?)
                } else {
                    None
                },
            })
        }

        /// What `set_spec` does with a new shape: the surface follows the size of the window.
        fn set_shape(
            &mut self,
            window: SIZE,
            geometry: GlassGeometry,
            clock: &mut Clock,
        ) -> windows::core::Result<()> {
            if window != self.size {
                unsafe { self.interop.Resize(window)? };
                self.size = window;
                clock.mark(Step::Resize);
            }
            let mut state = self.state.lock().expect("state lock");
            state.size = window;
            state.geometries.clear();
            state.geometries.push(geometry);
            Ok(())
        }
    }

    /// The draw of `MaterialSurfaceInner::draw_capture`, marked step by step. `stamp` is told when
    /// the material is ready (1) and when the surface is drawn (2).
    #[allow(clippy::too_many_arguments)]
    fn draw(
        surface: &mut Surface,
        material: Material,
        variant: Variant,
        frame: Option<&IDirect3DSurface>,
        phase: f32,
        clock: &mut Clock,
        stamp: &mut dyn FnMut(usize),
    ) -> windows::core::Result<()> {
        let state = surface.state.lock().expect("state lock").clone();
        let _drawing = surface.draw_lock.lock().expect("draw lock");
        let source = surface.context.lock().expect("context lock");
        let mut cache = surface.cache.lock().expect("reserve lock");
        clock.mark(Step::State);
        let bitmap = match frame {
            Some(frame) => import_capture(&source, &mut cache, frame)?,
            None => cache.clone().expect("a capture in reserve"),
        };
        clock.mark(Step::Import);
        let image: ID2D1Image = match material {
            Material::BlurEffect(radius) => {
                let effect = unsafe { source.CreateEffect(&CLSID_D2D1GaussianBlur)? };
                let output = unsafe {
                    effect.SetInput(0, &bitmap, true);
                    effect.SetValue(
                        D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                        D2D1_PROPERTY_TYPE_FLOAT,
                        &radius.to_ne_bytes(),
                    )?;
                    effect.SetValue(
                        D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32,
                        D2D1_PROPERTY_TYPE_ENUM,
                        &D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0.to_ne_bytes(),
                    )?;
                    effect.SetValue(
                        D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                        D2D1_PROPERTY_TYPE_ENUM,
                        &D2D1_BORDER_MODE_HARD.0.to_ne_bytes(),
                    )?;
                    effect.GetOutput()?
                };
                clock.mark(Step::BlurEffect);
                output
            }
            Material::Pass(_) => bitmap.cast()?,
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let origin = POINT {
            x: ORIGIN.0 as i32,
            y: ORIGIN.1 as i32,
        };
        unsafe {
            let monitor = MonitorFromPoint(origin, MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(monitor, &mut info);
        }
        clock.mark(Step::Monitor);
        let pass_image = match material {
            Material::Pass(glass) => {
                let texture = frame
                    .map(|frame| {
                        let access: IDirect3DDxgiInterfaceAccess = frame.cast()?;
                        unsafe { access.GetInterface::<ID3D11Texture2D>() }
                    })
                    .transpose()?;
                let pass_regions = regions(&state).map(pass_region).collect::<Vec<_>>();
                clock.mark(Step::PassInputs);
                glass_pass::draw_marked(
                    &mut surface.pass,
                    &source,
                    texture.as_ref(),
                    &PassDraw {
                        size: (state.size.cx as u32, state.size.cy as u32),
                        origin: (ORIGIN.0 as f32, ORIGIN.1 as f32),
                        screen: (ORIGIN.0 as f32, ORIGIN.1 as f32),
                        glass,
                        regions: &pass_regions,
                    },
                    Some(phase),
                    &mut |step| {
                        if step == (PassStep::Target { made: true }) {
                            clock.targets_made += 1;
                        }
                        clock.mark(step.into());
                    },
                )?
            }
            Material::BlurEffect(_) => None,
        };
        stamp(1);
        // The bounds of the capsule, and of the one drawn before it, in whole pixels.
        let bounds = regions(&state).fold(None::<RECT>, |all, region| {
            let rect = RECT {
                left: region.rect.left.floor() as i32,
                top: region.rect.top.floor() as i32,
                right: region.rect.right.ceil() as i32,
                bottom: region.rect.bottom.ceil() as i32,
            };
            Some(all.map_or(rect, |all| RECT {
                left: all.left.min(rect.left),
                top: all.top.min(rect.top),
                right: all.right.max(rect.right),
                bottom: all.bottom.max(rect.bottom),
            }))
        });
        let update = match (variant, bounds, surface.previous) {
            (Variant::UpdateRect, Some(now), Some(before)) => Some(RECT {
                left: now.left.min(before.left),
                top: now.top.min(before.top),
                right: now.right.max(before.right),
                bottom: now.bottom.max(before.bottom),
            }),
            _ => None,
        };
        surface.previous = bounds;
        let mut offset = POINT::default();
        let context: ID2D1DeviceContext = match &surface.swap {
            Some(swap) => unsafe {
                swap.context.SetTarget(&swap.bitmap);
                swap.context.BeginDraw();
                swap.context.clone()
            },
            None => unsafe {
                surface
                    .interop
                    .BeginDraw(update.as_ref().map(std::ptr::from_ref), &mut offset)?
            },
        };
        clock.mark(Step::BeginDraw);
        if let Some(update) = update {
            // The context draws the update rectangle at `offset`.
            set_draw_transform(
                &context,
                POINT {
                    x: offset.x - update.left,
                    y: offset.y - update.top,
                },
            );
            let clip = D2D_RECT_F {
                left: update.left as f32,
                top: update.top as f32,
                right: update.right as f32,
                bottom: update.bottom as f32,
            };
            unsafe {
                context.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                context.Clear(Some(&D2D1_COLOR_F::default()));
                context.PopAxisAlignedClip();
            }
        } else {
            set_draw_transform(&context, offset);
            unsafe { context.Clear(Some(&D2D1_COLOR_F::default())) };
        }
        clock.mark(Step::Clear);
        let paths = &mut surface.paths;
        let filled = (|| {
            if variant == Variant::ClearOnly {
                return Ok(());
            }
            for (index, region) in regions(&state).enumerate() {
                if variant == Variant::Solid {
                    let brush = unsafe {
                        context.CreateSolidColorBrush(
                            &D2D1_COLOR_F {
                                r: 0.5,
                                g: 0.6,
                                b: 0.7,
                                a: 1.0,
                            },
                            None,
                        )?
                    };
                    clock.mark(Step::Brush);
                    if paths.len() <= index {
                        paths.resize(index + 1, None);
                    }
                    fill_outline(&context, &region, &brush, &mut paths[index])?;
                    clock.mark(Step::Fill);
                    continue;
                }
                let dest = region.rect;
                let (region_image, source_rect) = match &pass_image {
                    Some(drawn) => (drawn.cast::<ID2D1Image>()?, dest),
                    None => (
                        image.clone(),
                        D2D_RECT_F {
                            left: ORIGIN.0 as f32 + dest.left,
                            top: ORIGIN.1 as f32 + dest.top,
                            right: ORIGIN.0 as f32 + dest.right,
                            bottom: ORIGIN.1 as f32 + dest.bottom,
                        },
                    ),
                };
                let brush = region_brush(&context, &region_image, source_rect, dest)?;
                clock.mark(Step::Brush);
                if paths.len() <= index {
                    paths.resize(index + 1, None);
                }
                fill_outline(&context, &region, &brush, &mut paths[index])?;
                clock.mark(Step::Fill);
            }
            Ok(())
        })();
        let ended = match &surface.swap {
            Some(swap) => unsafe {
                let ended = context.EndDraw(None, None);
                clock.mark(Step::EndDraw);
                ended.and(swap.chain.Present(0, DXGI_PRESENT(0)).ok())
            },
            None => unsafe { surface.interop.EndDraw() },
        };
        clock.mark(if surface.swap.is_some() {
            Step::Present
        } else {
            Step::EndDraw
        });
        if variant == Variant::Flushed {
            unsafe { surface.d3d.Flush() };
            clock.mark(Step::Flush);
        }
        stamp(2);
        filled.and(ended)
    }

    /// Dispatches the messages of the thread: the compositor commits through them.
    fn pump() {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    // Declared here: `QueryThreadCycleTime` and `QueryProcessCycleTime` live behind a feature of
    // `windows` the crate does not enable.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryThreadCycleTime(thread: HANDLE, cycles: *mut u64) -> windows::core::BOOL;
        fn QueryProcessCycleTime(process: HANDLE, cycles: *mut u64) -> windows::core::BOOL;
    }

    fn thread_cycles() -> u64 {
        let mut cycles = 0;
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) }
            .ok()
            .expect("thread cycles");
        cycles
    }

    /// Cycles of the processor a µs, read on this thread while it spins for 200 ms.
    fn cycles_per_micro() -> f64 {
        static RATE: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
        *RATE.get_or_init(|| {
            let (started, cycles) = (Instant::now(), thread_cycles());
            while started.elapsed() < Duration::from_millis(200) {
                std::hint::spin_loop();
            }
            (thread_cycles() - cycles) as f64 / (started.elapsed().as_secs_f64() * 1e6)
        })
    }

    /// CPU time of the whole process so far, µs, read in cycles: driver and compositor threads
    /// included.
    fn process_time() -> f64 {
        let mut cycles = 0;
        unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) }
            .ok()
            .expect("process cycles");
        cycles as f64 / cycles_per_micro()
    }

    /// CPU time of this thread so far, µs, read in cycles.
    fn thread_time() -> f64 {
        thread_cycles() as f64 / cycles_per_micro()
    }

    /// What a tick without drawing does to a visual before it dispatches the messages of the thread.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Tick {
        /// Nothing: the messages only.
        Messages,
        /// Moves it: a commit that carries no drawing.
        Moved,
        /// Shows it again, as `set_spec` does on every shape.
        SameVisibility,
        /// Sets its scale to 1 again, as the host's `apply_regions` does on every new shape.
        SameScale,
    }

    /// CPU time per tick of the process and of this thread, µs, over `TICKS` ticks at `RATE` a
    /// second, each doing `tick`.
    fn tick_cost(compositor: &Compositor, tick: Tick) -> windows::core::Result<(f64, f64)> {
        const TICKS: usize = 600;
        let visual = compositor.CreateSpriteVisual()?;
        let (process_start, thread_start) = (process_time(), thread_time());
        let started = Instant::now();
        for index in 0..TICKS {
            pace(started, index);
            match tick {
                Tick::Messages => {}
                Tick::Moved => visual.SetOffset(Vector3 {
                    X: index as f32 * 0.25,
                    Y: 0.0,
                    Z: 0.0,
                })?,
                Tick::SameVisibility => visual.SetIsVisible(true)?,
                Tick::SameScale => visual.SetScale(Vector3 {
                    X: 1.0,
                    Y: 1.0,
                    Z: 1.0,
                })?,
            }
            pump();
        }
        let per_tick = |spent: f64| spent / TICKS as f64;
        Ok((
            per_tick(process_time() - process_start),
            per_tick(thread_time() - thread_start),
        ))
    }

    /// A frame of the capture as Windows hands it: a texture behind a WinRT surface.
    fn frame_surface(texture: &ID3D11Texture2D) -> windows::core::Result<IDirect3DSurface> {
        let dxgi: IDXGISurface = texture.cast()?;
        unsafe { CreateDirect3D11SurfaceFromDXGISurface(&dxgi)? }.cast()
    }

    struct Timing {
        /// Per step, the time of each timed draw, µs.
        steps: Vec<Vec<f64>>,
        /// The sum of the steps of each draw but the commit, µs.
        totals: Vec<f64>,
        /// CPU time of the process per draw over the timed draws, µs.
        process_per_draw: f64,
        /// CPU time of the drawing thread per draw, commits included, µs.
        thread_per_draw: f64,
        targets_made: usize,
        sizes: usize,
    }

    fn quantile(values: &[f64], at: f64) -> f64 {
        let mut sorted = values.to_vec();
        sorted.sort_by(f64::total_cmp);
        sorted
            .get(((sorted.len() as f64 - 1.0) * at).round() as usize)
            .copied()
            .unwrap_or(f64::NAN)
    }

    fn mean(values: &[f64]) -> f64 {
        values.iter().sum::<f64>() / values.len().max(1) as f64
    }

    fn mode_of(material: Material) -> RenderMode {
        match material {
            Material::BlurEffect(radius) => RenderMode::Blur(radius),
            Material::Pass(glass) => RenderMode::Glass(glass),
        }
    }

    /// Waits for the time of draw `index` at `RATE` draws a second from `started`.
    fn pace(started: Instant, index: usize) {
        let due = started + Duration::from_secs_f64(index as f64 / RATE);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }

    fn run(
        gpu: &Gpu,
        compositor: &Compositor,
        frames: &[IDirect3DSurface],
        scenario: &Scenario,
    ) -> windows::core::Result<Timing> {
        let mut surface = Surface::new(
            gpu,
            compositor,
            mode_of(scenario.material),
            scenario.variant,
        )?;
        let mut clock = Clock::new();
        let mut steps = vec![Vec::with_capacity(DRAWS); STEPS.len()];
        let mut totals = Vec::with_capacity(DRAWS);
        let mut sizes = std::collections::HashSet::new();
        let (mut process_start, mut thread_start) = (0.0, 0.0);
        let started = Instant::now();
        for index in 0..WARM_UP + DRAWS {
            if index == WARM_UP {
                (process_start, thread_start) = (process_time(), thread_time());
                clock.targets_made = 0;
            }
            pace(started, index);
            let (window, geometry) = capsule(index, scenario.resized);
            clock.start();
            surface.set_shape(window, geometry, &mut clock)?;
            clock.last = Instant::now();
            // The first draw has a frame: it fills the reserve and makes the pass.
            let frame = (scenario.fresh || index == 0).then(|| &frames[index % frames.len()]);
            let phase = scenario.start + index as f32 / RATE as f32;
            draw(
                &mut surface,
                scenario.material,
                scenario.variant,
                frame,
                phase,
                &mut clock,
                &mut |_| {},
            )?;
            if (index + 1) % scenario.commit_every == 0 {
                pump();
                clock.mark(Step::Commit);
            }
            if index >= WARM_UP {
                sizes.insert((
                    (geometry.right - geometry.left).round() as i32,
                    (geometry.bottom - geometry.top).round() as i32,
                ));
                let micros = |spent: Duration| spent.as_secs_f64() * 1e6;
                for (values, &spent) in steps.iter_mut().zip(&clock.spent) {
                    values.push(micros(spent));
                }
                totals.push(
                    STEPS
                        .iter()
                        .filter(|&&step| step != Step::Commit)
                        .map(|&step| micros(clock.spent[step as usize]))
                        .sum(),
                );
            }
        }
        let per_draw = |spent: f64| spent / DRAWS as f64;
        Ok(Timing {
            steps,
            totals,
            process_per_draw: per_draw(process_time() - process_start),
            thread_per_draw: per_draw(thread_time() - thread_start),
            targets_made: clock.targets_made,
            sizes: sizes.len(),
        })
    }

    /// GPU time of the material (copy, mips, pass or blur) and of the surface (cut, `EndDraw`, commit) of
    /// each draw, median in µs, each draw waited for.
    fn run_gpu(
        gpu: &Gpu,
        compositor: &Compositor,
        frames: &[IDirect3DSurface],
        scenario: &Scenario,
    ) -> windows::core::Result<(f64, f64)> {
        let mut surface = Surface::new(
            gpu,
            compositor,
            mode_of(scenario.material),
            scenario.variant,
        )?;
        let context: ID3D11DeviceContext = unsafe { gpu.device.GetImmediateContext()? };
        let query = |kind: D3D11_QUERY| -> windows::core::Result<ID3D11Query> {
            let mut query = None;
            unsafe {
                gpu.device.CreateQuery(
                    &D3D11_QUERY_DESC {
                        Query: kind,
                        MiscFlags: 0,
                    },
                    Some(&mut query),
                )?
            };
            Ok(query.expect("query"))
        };
        let disjoint = query(D3D11_QUERY_TIMESTAMP_DISJOINT)?;
        let stamps = [
            query(D3D11_QUERY_TIMESTAMP)?,
            query(D3D11_QUERY_TIMESTAMP)?,
            query(D3D11_QUERY_TIMESTAMP)?,
        ];
        let mut clock = Clock::new();
        let (mut materials, mut cuts) = (Vec::new(), Vec::new());
        let started = Instant::now();
        for index in 0..WARM_UP + GPU_DRAWS {
            pace(started, index);
            let (window, geometry) = capsule(index, scenario.resized);
            surface.set_shape(window, geometry, &mut clock)?;
            let frame = (scenario.fresh || index == 0).then(|| &frames[index % frames.len()]);
            unsafe {
                context.Begin(&disjoint);
                context.End(&stamps[0]);
            }
            draw(
                &mut surface,
                scenario.material,
                scenario.variant,
                frame,
                scenario.start + index as f32 / RATE as f32,
                &mut clock,
                &mut |at| {
                    if at == 1 {
                        unsafe { context.End(&stamps[1]) }
                    }
                },
            )?;
            // The compositor may submit the drawing of its surface at the commit: the last stamp
            // comes after it.
            pump();
            unsafe {
                context.End(&stamps[2]);
                context.End(&disjoint);
            }
            let mut times = [0u64; 3];
            for (stamp, time) in stamps.iter().zip(&mut times) {
                while *time == 0 {
                    unsafe {
                        context.GetData(
                            stamp,
                            Some(std::ptr::from_mut(time).cast()),
                            std::mem::size_of::<u64>() as u32,
                            0,
                        )?
                    };
                }
            }
            let mut timing = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
            while timing.Frequency == 0 {
                unsafe {
                    context.GetData(
                        &disjoint,
                        Some(std::ptr::from_mut(&mut timing).cast()),
                        std::mem::size_of::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>() as u32,
                        0,
                    )?
                };
            }
            if index < WARM_UP || timing.Disjoint.as_bool() {
                continue;
            }
            let micros =
                |from: u64, to: u64| to.saturating_sub(from) as f64 * 1e6 / timing.Frequency as f64;
            materials.push(micros(times[0], times[1]));
            cuts.push(micros(times[1], times[2]));
        }
        Ok((quantile(&materials, 0.5), quantile(&cuts, 0.5)))
    }

    /// CPU time for each shape asked of a [`Reshaper`] at `RATE` a second, µs, its draw doing
    /// nothing: the asking thread plus the one thread that waits between the shapes. What
    /// `reshape` pays during a wave besides the draw, to set against [`spawn_cost`].
    fn reshaper_cost() -> f64 {
        const SHAPES: usize = 300;
        /// The reshaper, and the cycles of its thread at its last draw.
        struct Owner(Reshaper, std::sync::atomic::AtomicU64);
        let owner = Arc::new(Owner(Reshaper::default(), Default::default()));
        let mut asking = 0;
        let started = Instant::now();
        for index in 0..SHAPES {
            pace(started, index);
            // The pacing is left out: only the request counts.
            let before = thread_cycles();
            Reshaper::request(
                &owner,
                |owner| &owner.0,
                |owner| {
                    owner
                        .1
                        .store(thread_cycles(), std::sync::atomic::Ordering::Relaxed)
                },
                RESHAPE_LINGER,
            );
            asking += thread_cycles() - before;
        }
        // Let the last shape be drawn.
        std::thread::sleep(Duration::from_millis(20));
        let drawing = owner.1.load(std::sync::atomic::Ordering::Relaxed);
        (asking + drawing) as f64 / cycles_per_micro() / SHAPES as f64
    }

    /// Median and 95th percentile of spawning and joining a thread that does nothing, then the CPU
    /// time of each spawn in the spawning thread and in the new thread, µs: what `reshape` paid
    /// when it started a thread for each shape that came after its thread had ended (every frame
    /// of a wave).
    fn spawn_cost() -> (f64, f64, f64) {
        const SPAWNS: usize = 300;
        let mut cpu = 0.0;
        let times: Vec<f64> = (0..SPAWNS)
            .map(|_| {
                let (started, spawning) = (Instant::now(), thread_cycles());
                let spawned = std::thread::spawn(thread_cycles)
                    .join()
                    .expect("an empty thread");
                cpu += (thread_cycles() - spawning + spawned) as f64 / cycles_per_micro();
                started.elapsed().as_secs_f64() * 1e6
            })
            .collect();
        (
            quantile(&times, 0.5),
            quantile(&times, 0.95),
            cpu / SPAWNS as f64,
        )
    }

    fn scenarios() -> Vec<Scenario> {
        let blur = 12.0;
        let materials = [
            ("blur-d2d", Material::BlurEffect(blur)),
            ("blur-pass", Material::Pass(blur_only(blur))),
            ("glass", Material::Pass(GlassProbeSettings::DEFAULT)),
            (
                "glass+motion",
                Material::Pass(motion(&[MotionPattern::Orbit])),
            ),
        ];
        let mut scenarios = Vec::new();
        for fresh in [false, true] {
            for (name, material) in materials {
                scenarios.push(Scenario {
                    name: if fresh {
                        format!("{name} fresh")
                    } else {
                        format!("{name} shape")
                    },
                    material,
                    fresh,
                    resized: false,
                    commit_every: 1,
                    variant: Variant::Product,
                    start: 0.0,
                });
            }
        }
        let glass = materials[2].1;
        scenarios.push(Scenario {
            name: "glass resized".to_owned(),
            material: glass,
            fresh: false,
            resized: true,
            commit_every: 1,
            variant: Variant::Product,
            start: 0.0,
        });
        for (name, material) in [materials[0], materials[2]] {
            scenarios.push(Scenario {
                name: format!("{name} shape, 1 commit per 4 draws"),
                material,
                fresh: false,
                resized: false,
                commit_every: 4,
                variant: Variant::Product,
                start: 0.0,
            });
        }
        for variant in [
            Variant::Flushed,
            Variant::ClearOnly,
            Variant::Solid,
            Variant::UpdateRect,
            Variant::SwapChain,
        ] {
            scenarios.push(Scenario {
                name: format!("glass shape, {variant:?}"),
                material: glass,
                fresh: false,
                resized: false,
                commit_every: 1,
                variant,
                start: 0.0,
            });
        }
        scenarios.extend(weather_scenarios());
        scenarios
    }

    /// The Effect Weather on the Dock, against the same glass without it, each drawn from
    /// the reserve (`shape`: what an animated surface redraws when only the time moves) and from a
    /// fresh capture (`fresh`: the copy and the mip chain besides): what a surface pays per frame
    /// once Weather redraws it on every frame of the capture. `LOOF_GLASS_BENCH_WAVE=weather`
    /// keeps only these.
    fn weather_scenarios() -> Vec<Scenario> {
        use loof_style::weather::{Weather, flashes};
        let calm = crate::wind::Wind {
            intensity: 0.0,
            ..super::GALE
        };
        let rain = Weather {
            rain: 0.8,
            ..Weather::CLEAR
        };
        let storm_rain = Weather {
            rain: 0.8,
            drop_speed: 0.9,
            drop_impact: 1.0,
            ..Weather::CLEAR
        };
        let lightning = Weather {
            lightning: 0.7,
            bolt: 1.0,
            ..Weather::CLEAR
        };
        // A flash early enough in its slot that the timed draws, about a second, stay within it.
        let flash = flashes(0.5, 20.0, 700.0)
            .into_iter()
            .find(|start| start.rem_euclid(loof_style::weather::FLASH_SLOT) < 2.0)
            .expect("a flash early in its slot");
        let glass = |wind, weather| GlassProbeSettings {
            wind,
            weather,
            ..GlassProbeSettings::DEFAULT
        };
        let blur = |wind, weather| GlassProbeSettings {
            weather,
            ..GlassProbeSettings::frosted(12.0, wind)
        };
        let cases = [
            ("glass", glass(calm, Weather::CLEAR), 30.0),
            ("glass+rain", glass(calm, rain), 30.0),
            (
                "glass+rain+impact+gale",
                glass(super::GALE, storm_rain),
                30.0,
            ),
            ("glass+gale", glass(super::GALE, Weather::CLEAR), 30.0),
            ("glass+lightning (strike)", glass(calm, lightning), flash),
            (
                "glass+lightning (afterglow)",
                glass(calm, lightning),
                flash + 1.5,
            ),
            ("blur+rain", blur(calm, rain), 30.0),
            ("blur+rain+impact+gale", blur(super::GALE, storm_rain), 30.0),
        ];
        let mut scenarios = Vec::new();
        for fresh in [false, true] {
            for (name, settings, start) in cases {
                scenarios.push(Scenario {
                    name: format!("weather: {name} {}", if fresh { "fresh" } else { "shape" }),
                    material: Material::Pass(settings),
                    fresh,
                    resized: false,
                    commit_every: 1,
                    variant: Variant::Product,
                    start,
                });
            }
        }
        scenarios
    }

    #[test]
    #[ignore = "times the Dock wave: run in release"]
    fn wave_cost() {
        let only_warp =
            std::env::var(DEVICE_ENV).is_ok_and(|value| value.eq_ignore_ascii_case("warp"));
        let gpu = gpu(only_warp).expect("a Direct3D 11 device");
        let _queue: DispatcherQueueController = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            })
        }
        .expect("a dispatcher queue on this thread");
        let compositor = Compositor::new().expect("a compositor");
        let screen = backdrop(SCREEN.0, SCREEN.1);
        let textures = [
            frame_texture(&gpu.device, &screen).expect("frame texture"),
            frame_texture(&gpu.device, &screen).expect("frame texture"),
        ];
        let frames: Vec<IDirect3DSurface> = textures
            .iter()
            .map(|texture| frame_surface(texture).expect("frame surface"))
            .collect();
        let mut report = format!(
            "device: {}\nbuild: {}\nscreen {}x{}, window {}x{}, {DRAWS} timed draws at {RATE}/s after {WARM_UP}, capsule radius {RADIUS}\n",
            gpu.name,
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
            SCREEN.0,
            SCREEN.1,
            WINDOW.0,
            WINDOW.1,
        );
        // `LOOF_GLASS_BENCH_WAVE` keeps the scenarios whose name holds it.
        let only = std::env::var("LOOF_GLASS_BENCH_WAVE").unwrap_or_default();
        let scenarios: Vec<Scenario> = scenarios()
            .into_iter()
            .filter(|scenario| scenario.name.contains(&only))
            .collect();
        let mut timings = Vec::new();
        for scenario in &scenarios {
            let timing = run(&gpu, &compositor, &frames, scenario)
                .unwrap_or_else(|error| panic!("{} failed: {error}", scenario.name));
            let (material_gpu, cut_gpu) = run_gpu(&gpu, &compositor, &frames, scenario)
                .unwrap_or_else(|error| panic!("{} (GPU) failed: {error}", scenario.name));
            let total_mean = mean(&timing.totals);
            report.push_str(&format!(
                "\n## {}\ndraw total: median {:.1} µs, p95 {:.1} µs, mean {:.1} µs; process CPU {:.1} µs/draw, drawing thread {:.1} µs/draw; GPU median: material {:.1} µs, surface {:.1} µs; targets made {}; whole sizes {}\n",
                scenario.name,
                quantile(&timing.totals, 0.5),
                quantile(&timing.totals, 0.95),
                total_mean,
                timing.process_per_draw,
                timing.thread_per_draw,
                material_gpu,
                cut_gpu,
                timing.targets_made,
                timing.sizes,
            ));
            for (step, values) in STEPS.iter().zip(&timing.steps) {
                let step_mean = mean(values);
                if step_mean < 0.05 {
                    continue;
                }
                let share = if *step == Step::Commit {
                    "-".to_owned()
                } else {
                    format!("{:.1} %", 100.0 * step_mean / total_mean)
                };
                report.push_str(&format!(
                    "  {:<34} median {:>8.1}  p95 {:>8.1}  mean {:>8.1}  {share:>7}\n",
                    step.label(),
                    quantile(values, 0.5),
                    quantile(values, 0.95),
                    step_mean,
                ));
            }
            println!("[wave] {} done", scenario.name);
            timings.push(timing);
        }
        report.push_str("\n## step x scenario, median/p95 µs\n| step |");
        for scenario in &scenarios {
            report.push_str(&format!(" {} |", scenario.name));
        }
        report.push_str("\n|---|");
        report.push_str(&"---|".repeat(scenarios.len()));
        report.push('\n');
        for (index, step) in STEPS.iter().enumerate() {
            if timings
                .iter()
                .all(|timing| mean(&timing.steps[index]) < 0.05)
            {
                continue;
            }
            report.push_str(&format!("| {} |", step.label()));
            for timing in &timings {
                let values = &timing.steps[index];
                if mean(values) < 0.05 {
                    report.push_str(" - |");
                } else {
                    report.push_str(&format!(
                        " {:.1}/{:.1} |",
                        quantile(values, 0.5),
                        quantile(values, 0.95)
                    ));
                }
            }
            report.push('\n');
        }
        report.push_str("| draw total |");
        for timing in &timings {
            report.push_str(&format!(
                " {:.1}/{:.1} |",
                quantile(&timing.totals, 0.5),
                quantile(&timing.totals, 0.95)
            ));
        }
        report.push_str("\n| process CPU per draw (mean) |");
        for timing in &timings {
            report.push_str(&format!(" {:.1} |", timing.process_per_draw));
        }
        report.push_str("\n| drawing thread CPU per draw (mean) |");
        for timing in &timings {
            report.push_str(&format!(" {:.1} |", timing.thread_per_draw));
        }
        let (spawn_median, spawn_p95, spawn_cpu) = spawn_cost();
        report.push_str(&format!(
            "\n\nthread spawn + join (reshape thread): median {spawn_median:.1} µs, p95 {spawn_p95:.1} µs, CPU of both threads {spawn_cpu:.1} µs\n"
        ));
        report.push_str(&format!(
            "shape asked of a waiting Reshaper at {RATE}/s: CPU of both threads {:.1} µs\n",
            reshaper_cost()
        ));
        for tick in [
            Tick::Messages,
            Tick::Moved,
            Tick::SameVisibility,
            Tick::SameScale,
        ] {
            let (process, thread) = tick_cost(&compositor, tick).expect("ticks of the compositor");
            report.push_str(&format!(
                "tick without drawing, {tick:?}: process CPU {process:.1} µs, thread CPU {thread:.1} µs\n"
            ));
        }
        println!("{report}");
        if let Some(out) = std::env::var_os(OUT_ENV) {
            let out = std::path::PathBuf::from(out);
            std::fs::create_dir_all(&out).expect("output folder");
            std::fs::write(out.join("wave-cost.txt"), &report).expect("wave-cost.txt");
        }
    }
}

/// Run: `LOOF_GLASS_BENCH_OUT=<dir> cargo test -j 4 --locked -p loof-shell-native glass_bench::render_layering -- --ignored --nocapture`
/// (`LOOF_GLASS_BENCH_DEVICE=warp` forces the software device).
///
/// Layering and liquid edge of the Dock glass (a spike). The glass is drawn over a content
/// layer (icons) and a background colour, and its top edge follows a liquid height profile. The
/// scenes are frame sequences at 60 fps in one folder each under the output folder:
/// `layers-still` (stills and their comparison), `magnify-sweep-b1-today`,
/// `magnify-sweep-b2-layered-fixed`, `magnify-sweep-b3-layered-liquid`, `drop-in`, `remove`,
/// `reorder`. Each sequence also gets a `contact.png` (every 8th frame, tiled). The cost of the
/// variants is timed by `glass_bench::layering_cost`.
mod layering {
    use std::f32::consts::{FRAC_PI_2, TAU};
    use std::path::{Path, PathBuf};

    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_QUERY,
        D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP,
        D3D11_QUERY_TIMESTAMP_DISJOINT, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        ID3D11DeviceContext, ID3D11Query, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    use super::{
        DEVICE_ENV, GlassProbeSettings, Gpu, OUT_ENV, Picture, Scene, backdrop, composed,
        frame_texture, glass_of_preset, gpu, hash, mix, opaque,
    };
    use crate::glass_pass::{self, BodyDraw, GlassPass, Layers, LiquidEdge, PassDraw};
    use crate::material_geometry::{BodyShape, Hill, HillEdge};

    /// The pass target, standing for the window of a Dock, and where it sits on the backdrop.
    const TARGET: (u32, u32) = (1200, 360);
    const ORIGIN: (u32, u32) = (40, 340);
    /// The capsule: left, top, right, bottom in the target, and its radius.
    const CAPSULE: [f32; 4] = [220.0, 246.0, 980.0, 330.0];
    const RADIUS: f32 = 26.0;
    const ICONS: usize = 9;
    const ICON_SIZE: f32 = 56.0;
    const GAP: f32 = 14.0;
    /// Where the icons stand: their bottom edge.
    const BASELINE: f32 = 316.0;
    const ROW_CENTER: f32 = 600.0;
    const FPS: usize = 60;
    /// The magnification of the product: `1 + (SCALE - 1) * cos(|d| / RANGE * PI / 2)`.
    const SCALE: f32 = 2.0;
    const RANGE: f32 = 100.0;
    /// Samples of the height profile across the capsule.
    const PROFILE: usize = 256;
    /// The dark background colour laid under the content.
    const DARK: [f32; 3] = [0.04, 0.05, 0.09];

    // ---- the liquid ------------------------------------------------------------------------

    // The real simulation of `loof-style`, included as a file: the bench takes no dependency.
    #[allow(dead_code)]
    #[path = "../../../loof-style/src/fluid.rs"]
    mod fluid;

    /// A physical character of the liquid, for the comparison of the three presets.
    #[derive(Clone, Copy)]
    struct Character {
        name: &'static str,
        params: fluid::SurfaceParams,
    }

    const WATER: Character = Character {
        name: "water",
        params: fluid::SurfaceParams::WATER,
    };
    const HONEY: Character = Character {
        name: "honey",
        params: fluid::SurfaceParams::HONEY,
    };
    const MERCURY: Character = Character {
        name: "mercury",
        params: fluid::SurfaceParams::MERCURY,
    };

    /// The character of the plain scene names: `LOOF_GLASS_BENCH_LIQUID=water|honey|mercury`.
    fn default_character() -> Character {
        match std::env::var("LOOF_GLASS_BENCH_LIQUID")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "honey" => HONEY,
            "mercury" => MERCURY,
            _ => WATER,
        }
    }

    /// The folder name of a scene under a character: the plain name for the default one.
    fn named(base: &str, character: Character) -> String {
        if character.name == default_character().name {
            base.to_owned()
        } else {
            format!("{base}-{}", character.name)
        }
    }

    /// The liquid top edge of the capsule: `x` in pixels from its left edge, heights in pixels, up.
    struct Liquid {
        surface: fluid::Surface,
        params: fluid::SurfaceParams,
    }

    /// Widest tilt of a floating icon.
    const MAX_TILT: f32 = 6.0 * std::f32::consts::PI / 180.0;

    impl Liquid {
        fn new(params: fluid::SurfaceParams) -> Self {
            let width = CAPSULE[2] - CAPSULE[0];
            Self {
                surface: fluid::Surface::new(width, (width / 4.0) as usize),
                params,
            }
        }

        fn step(&mut self, dt: f32) {
            self.surface.step(dt, &self.params);
        }

        fn height(&self, x: f32) -> f32 {
            self.surface.height(x)
        }

        fn set_rest(&mut self, f: &dyn Fn(f32) -> f32) {
            self.surface.set_rest(f);
        }

        fn impulse(&mut self, x: f32, velocity: f32, width: f32) {
            self.surface.impulse(x, velocity, width);
        }

        fn displace(&mut self, x: f32, height: f32, width: f32) {
            self.surface.displace(x, height, width);
        }

        fn push(&mut self, x: f32, dx: f32, width: f32, amount: f32) {
            self.surface.push(x, dx, width, amount);
        }
    }

    /// The icons as the liquid carries them: lifted by the mean height under each, tilted by the
    /// slope across it (at most 6 degrees). With a `rest` level (one value a pixel along the
    /// capsule), what the rest level already lifts or tilts is left out, so a grown icon is not
    /// lifted twice, and nothing sinks below it.
    fn float_icons(icons: &mut [Icon], liquid: &Liquid, rest: Option<&[f32]>) {
        for icon in icons {
            let width = icon.size * icon.scale;
            let center = icon.x - CAPSULE[0];
            let floating = fluid::float(&liquid.surface, center, width, MAX_TILT);
            let (rest_lift, rest_tilt) = rest.map_or((0.0, 0.0), |rest| {
                let half = width * 0.5;
                let lift = (0..5)
                    .map(|k| sample(rest, center - half + width * k as f32 / 4.0))
                    .sum::<f32>()
                    / 5.0;
                let rise = sample(rest, center + half) - sample(rest, center - half);
                (lift, (rise / width).atan())
            });
            let mut lift = floating.lift - rest_lift;
            if rest.is_some() {
                lift = lift.clamp(0.0, OVERSHOOT);
            }
            icon.lift += lift;
            // The surface rising to the right turns an icon counter-clockwise: negative here.
            icon.tilt -= (floating.tilt - rest_tilt).clamp(-MAX_TILT, MAX_TILT);
        }
    }

    // ---- the content -----------------------------------------------------------------------

    /// An icon: a rounded square with a glyph, standing on `baseline` at `x`, grown by `scale` from
    /// its bottom edge, lifted by `lift`, turned by `tilt` (radians, clockwise on the screen).
    #[derive(Clone, Copy, Debug)]
    struct Icon {
        x: f32,
        baseline: f32,
        size: f32,
        scale: f32,
        lift: f32,
        tilt: f32,
        hue: f32,
        glyph: usize,
    }

    impl Icon {
        fn at(index: usize, x: f32) -> Self {
            Self {
                x,
                baseline: BASELINE,
                size: ICON_SIZE,
                scale: 1.0,
                lift: 0.0,
                tilt: 0.0,
                hue: index as f32 / ICONS as f32,
                glyph: index % 4,
            }
        }
    }

    /// Premultiplied BGRA, the size of the target.
    struct Canvas {
        width: u32,
        height: u32,
        bytes: Vec<u8>,
    }

    fn hsv(hue: f32, saturation: f32, value: f32) -> [f32; 3] {
        let h = hue.rem_euclid(1.0) * 6.0;
        let channel = |offset: f32| {
            let k = (h + offset).rem_euclid(6.0);
            value * (1.0 - saturation * k.min(4.0 - k).clamp(0.0, 1.0))
        };
        [channel(5.0), channel(3.0), channel(1.0)]
    }

    /// Distance to a triangle, exact inside, a good estimate outside.
    fn triangle(p: [f32; 2], v: [[f32; 2]; 3]) -> f32 {
        let centroid = [
            (v[0][0] + v[1][0] + v[2][0]) / 3.0,
            (v[0][1] + v[1][1] + v[2][1]) / 3.0,
        ];
        let mut worst = f32::MIN;
        for i in 0..3 {
            let (a, b) = (v[i], v[(i + 1) % 3]);
            let edge = [b[0] - a[0], b[1] - a[1]];
            let length = edge[0].hypot(edge[1]);
            let mut normal = [edge[1] / length, -edge[0] / length];
            if normal[0] * (centroid[0] - a[0]) + normal[1] * (centroid[1] - a[1]) > 0.0 {
                normal = [-normal[0], -normal[1]];
            }
            worst = worst.max(normal[0] * (p[0] - a[0]) + normal[1] * (p[1] - a[1]));
        }
        worst
    }

    fn box_distance(p: [f32; 2], center: [f32; 2], half: [f32; 2]) -> f32 {
        let q = [
            (p[0] - center[0]).abs() - half[0],
            (p[1] - center[1]).abs() - half[1],
        ];
        q[0].max(q[1]).min(0.0) + q[0].max(0.0).hypot(q[1].max(0.0))
    }

    /// How much of a glyph covers a point of the tile, `u` in tile units (-0.5..0.5).
    fn glyph_cover(kind: usize, u: [f32; 2], side: f32) -> f32 {
        let length = u[0].hypot(u[1]);
        let distance = match kind {
            // A disc.
            0 => length - 0.2,
            // Three bars of different heights.
            1 => [(-0.19, 0.1), (0.0, 0.22), (0.19, 0.15)]
                .iter()
                .map(|&(x, h)| box_distance(u, [x, 0.0], [0.05, h]))
                .fold(f32::MAX, f32::min),
            // A ring.
            2 => (length - 0.2).abs() - 0.055,
            // A play triangle.
            _ => triangle(u, [[-0.13, -0.21], [0.23, 0.0], [-0.13, 0.21]]),
        };
        (0.5 - distance * side).clamp(0.0, 1.0)
    }

    impl Canvas {
        fn new(width: u32, height: u32) -> Self {
            Self {
                width,
                height,
                bytes: vec![0; (width * height * 4) as usize],
            }
        }

        fn clear(&mut self) {
            self.bytes.fill(0);
        }

        /// The icon laid over what is there, anti-aliased, premultiplied.
        fn icon(&mut self, icon: &Icon) {
            let side = icon.size * icon.scale;
            let center_y = icon.baseline - icon.lift - side * 0.5;
            let (sin, cos) = icon.tilt.sin_cos();
            let reach = side * 0.75 + 2.0;
            let x0 = (icon.x - reach).floor().max(0.0) as u32;
            let x1 = ((icon.x + reach).ceil().max(0.0) as u32).min(self.width);
            let y0 = (center_y - reach).floor().max(0.0) as u32;
            let y1 = ((center_y + reach).ceil().max(0.0) as u32).min(self.height);
            let base = hsv(icon.hue, 0.78, 0.95);
            for y in y0..y1 {
                for x in x0..x1 {
                    let (dx, dy) = (x as f32 + 0.5 - icon.x, y as f32 + 0.5 - center_y);
                    let (lx, ly) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                    let half = side * 0.5;
                    let corner = side * 0.23;
                    let q = [lx.abs() - half + corner, ly.abs() - half + corner];
                    let sd = q[0].max(q[1]).min(0.0) + q[0].max(0.0).hypot(q[1].max(0.0)) - corner;
                    let cover = (0.5 - sd).clamp(0.0, 1.0);
                    if cover <= 0.0 {
                        continue;
                    }
                    let u = [lx / side, ly / side];
                    let shade = 1.0 - 0.42 * (u[1] + 0.5);
                    let edge = (1.0 + sd / 2.5).clamp(0.0, 1.0) * 0.22;
                    let glyph = glyph_cover(icon.glyph, u, side);
                    let color = base.map(|v| {
                        let tile = v * shade + (1.0 - v * shade) * edge;
                        tile + (1.0 - tile) * glyph * 0.96
                    });
                    let at = ((y * self.width + x) * 4) as usize;
                    let behind = 1.0 - cover;
                    let store = |old: u8, new: f32| {
                        (new * cover * 255.0 + old as f32 * behind)
                            .round()
                            .clamp(0.0, 255.0) as u8
                    };
                    self.bytes[at] = store(self.bytes[at], color[2]);
                    self.bytes[at + 1] = store(self.bytes[at + 1], color[1]);
                    self.bytes[at + 2] = store(self.bytes[at + 2], color[0]);
                    self.bytes[at + 3] = store(self.bytes[at + 3], 1.0);
                }
            }
        }

        /// The canvas of a Dock at the bottom as the window of the Dock whose `edge` rises sees it
        /// (see [`Layout::on`]).
        fn turned(&self, edge: HillEdge) -> Canvas {
            let (w, h) = (self.width, self.height);
            let (width, height) = if edge.horizontal() { (w, h) } else { (h, w) };
            let mut out = Canvas::new(width, height);
            for y in 0..h {
                for x in 0..w {
                    let (tx, ty) = match edge {
                        HillEdge::Top => (x, y),
                        HillEdge::Bottom => (x, h - 1 - y),
                        HillEdge::Right => (h - 1 - y, x),
                        HillEdge::Left => (y, x),
                    };
                    let from = ((y * w + x) * 4) as usize;
                    let to = ((ty * width + tx) * 4) as usize;
                    out.bytes[to..to + 4].copy_from_slice(&self.bytes[from..from + 4]);
                }
            }
            out
        }

        /// Icons from the smallest to the largest, so that a grown one stands over its neighbours.
        fn icons(&mut self, icons: &[Icon]) {
            let mut order: Vec<&Icon> = icons.iter().collect();
            order.sort_by(|a, b| (a.scale + a.lift * 1e-3).total_cmp(&(b.scale + b.lift * 1e-3)));
            for icon in order {
                self.icon(icon);
            }
        }
    }

    // ---- the rig ---------------------------------------------------------------------------

    /// How one frame of the glass is asked for.
    #[derive(Clone, Copy)]
    struct Look<'a> {
        layering: bool,
        lights_on_content: bool,
        /// Background colour and its opacity, laid by the pass when `layering`.
        tint: [f32; 4],
        heights: Option<&'a [f32]>,
        /// A liquid body instead of the one-edge liquid.
        body: Option<&'a BodyFrame>,
    }

    /// Where the capsule stands in its window and the window on the screen: the Dock at the bottom
    /// of the screen as the spike drew it, or turned to any other edge.
    #[derive(Clone, Copy)]
    struct Layout {
        screen: (u32, u32),
        target: (u32, u32),
        origin: (u32, u32),
        capsule: [f32; 4],
        /// The edge of the capsule that rises into a hill.
        edge: HillEdge,
    }

    impl Layout {
        fn bottom() -> Self {
            Self {
                screen: super::SCREEN,
                target: TARGET,
                origin: ORIGIN,
                capsule: CAPSULE,
                edge: HillEdge::Top,
            }
        }

        /// The Dock of the spike turned so that its `edge` rises: a Dock at the bottom of the screen
        /// raises its top edge, one at the top its bottom edge, one on the left its right edge and
        /// one on the right its left edge. The window turns the way that puts the capsule there.
        fn on(edge: HillEdge) -> Self {
            let [left, top, right, bottom] = CAPSULE;
            let h = TARGET.1 as f32;
            let (target, capsule) = match edge {
                HillEdge::Top => (TARGET, CAPSULE),
                HillEdge::Bottom => (TARGET, [left, h - bottom, right, h - top]),
                HillEdge::Right => ((TARGET.1, TARGET.0), [h - bottom, left, h - top, right]),
                HillEdge::Left => ((TARGET.1, TARGET.0), [top, left, bottom, right]),
            };
            Self {
                screen: (1700, 1700),
                target,
                origin: ORIGIN,
                capsule,
                edge,
            }
        }
    }

    struct Rig {
        layout: Layout,
        gpu: Gpu,
        frame: ID3D11Texture2D,
        screen: Picture,
        scene: Scene,
        staging: ID3D11Texture2D,
        pass: Option<GlassPass>,
        seeded: bool,
        /// Per sequence: the worst depth of the edge into an icon, and the frame.
        worst: Vec<(String, f32, usize)>,
    }

    impl Rig {
        fn new(only_warp: bool, glass: GlassProbeSettings, kind: BackdropKind) -> Self {
            Self::laid(only_warp, glass, kind, Layout::bottom())
        }

        fn laid(
            only_warp: bool,
            glass: GlassProbeSettings,
            kind: BackdropKind,
            layout: Layout,
        ) -> Self {
            let gpu = gpu(only_warp).expect("a Direct3D 11 device");
            println!("[glass-bench] device: {}", gpu.name);
            let screen = match kind {
                BackdropKind::Pattern => backdrop(layout.screen.0, layout.screen.1),
                BackdropKind::Wallpaper => wallpaper(layout.screen.0, layout.screen.1),
            };
            let frame = frame_texture(&gpu.device, &screen).expect("backdrop texture");
            let mut staging = None;
            unsafe {
                gpu.device
                    .CreateTexture2D(
                        &D3D11_TEXTURE2D_DESC {
                            Width: layout.target.0,
                            Height: layout.target.1,
                            MipLevels: 1,
                            ArraySize: 1,
                            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            SampleDesc: DXGI_SAMPLE_DESC {
                                Count: 1,
                                Quality: 0,
                            },
                            Usage: D3D11_USAGE_STAGING,
                            BindFlags: 0,
                            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                            MiscFlags: 0,
                        },
                        None,
                        Some(&mut staging),
                    )
                    .expect("staging texture");
            }
            Self {
                layout,
                gpu,
                frame,
                screen,
                scene: Scene {
                    name: "layering".to_owned(),
                    origin: layout.origin,
                    size: layout.target,
                    regions: vec![(layout.capsule, [RADIUS; 4])],
                    glass,
                    phase: 0.0,
                },
                staging: staging.expect("staging texture"),
                pass: None,
                seeded: false,
                worst: Vec::new(),
            }
        }

        /// The pass for one frame, left in its target.
        fn draw(&mut self, look: &Look, content: Option<&Canvas>) {
            self.draw_in(look, content, 1.0, 0.0);
        }

        /// [`Self::draw`] with the share of the bend (the depth of the content in the glass) and the
        /// share of the tone the content takes.
        fn draw_in(&mut self, look: &Look, content: Option<&Canvas>, lens: f32, tone: f32) {
            let layout = self.layout;
            let regions = [(layout.capsule, [RADIUS; 4])];
            let layers = Layers {
                content: content.map(|canvas| canvas.bytes.as_slice()),
                tint: look.tint,
                layering: look.layering,
                lights_on_content: look.lights_on_content,
                coverage: true,
                liquid: look.heights.map(|heights| LiquidEdge {
                    heights,
                    scale: 1.0,
                    side: layout.edge,
                    first_only: false,
                }),
                content_lens: lens,
                content_tone: tone,
                content_on_top: false,
                shared: None,
                body: look.body.map(|frame| BodyDraw {
                    ring: &frame.ring,
                    edge: layout.edge,
                    thickness: &frame.thickness,
                    grid: frame.grid,
                    origin: frame.origin,
                    cell: frame.cell,
                    lens: frame.optics[0],
                    swell: frame.optics[1],
                    glint: frame.optics[2],
                    lens_max: 0.0,
                }),
                more_bodies: &[],
                warp: None,
            };
            let frame = (!self.seeded).then_some(&self.frame);
            glass_pass::draw_layered(
                &mut self.pass,
                &self.gpu.d2d,
                frame,
                &PassDraw {
                    size: layout.target,
                    origin: (layout.origin.0 as f32, layout.origin.1 as f32),
                    screen: (layout.origin.0 as f32, layout.origin.1 as f32),
                    glass: self.scene.glass,
                    regions: &regions,
                },
                Some(0.0),
                &layers,
                &mut |_| {},
            )
            .expect("the layered pass draws")
            .expect("the pass draws once it has a frame");
            self.seeded = true;
        }

        /// The glass of one frame as premultiplied BGRA, read back from the target of the pass.
        fn window(&mut self, look: &Look, content: Option<&Canvas>) -> Vec<u8> {
            self.window_in(look, content, 1.0, 0.0)
        }

        /// [`Self::window`] with the depth of the content in the glass and its tone.
        fn window_in(
            &mut self,
            look: &Look,
            content: Option<&Canvas>,
            lens: f32,
            tone: f32,
        ) -> Vec<u8> {
            self.draw_in(look, content, lens, tone);
            let texture = self
                .pass
                .as_ref()
                .and_then(GlassPass::target_texture)
                .expect("the pass has a target");
            let context: ID3D11DeviceContext =
                unsafe { self.gpu.device.GetImmediateContext() }.expect("immediate context");
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            let target = self.layout.target;
            let mut bytes = Vec::with_capacity((target.0 * target.1 * 4) as usize);
            unsafe {
                context.CopyResource(&self.staging, &texture);
                context
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .expect("map the staging texture");
                for row in 0..target.1 {
                    let start = mapped
                        .pData
                        .cast::<u8>()
                        .add((row * mapped.RowPitch) as usize);
                    bytes.extend_from_slice(std::slice::from_raw_parts(
                        start,
                        (target.0 * 4) as usize,
                    ));
                }
                context.Unmap(&self.staging, 0);
            }
            bytes
        }

        /// One frame as the screen would show it. `Today`: the glass has no content, the product
        /// lays the background colour and the icons over it flat, and the icons overflow freely.
        /// Otherwise the pass has done the layering.
        fn picture(&mut self, look: &Look, content: &Canvas, today: bool) -> Picture {
            let window = self.window(look, (!today).then_some(content));
            let mut picture = composed(&self.screen, &self.scene, &window);
            if today {
                for y in 0..TARGET.1 {
                    for x in 0..TARGET.0 {
                        let cover = capsule_cover(x as f32 + 0.5, y as f32 + 0.5);
                        let a = look.tint[3] * cover;
                        let at = ((y * TARGET.0 + x) * 4) as usize;
                        let icon = &content.bytes[at..at + 4];
                        let mut out = picture.at(x, y);
                        for channel in 0..3 {
                            let tinted =
                                out[channel] as f32 * (1.0 - a) + look.tint[channel] * 255.0 * a;
                            // The content is stored B, G, R, A.
                            let over =
                                icon[2 - channel] as f32 + tinted * (1.0 - icon[3] as f32 / 255.0);
                            out[channel] = over.round().clamp(0.0, 255.0) as u8;
                        }
                        picture.set(x, y, out);
                    }
                }
            }
            picture
        }
    }

    /// How much of the pixel at (`x`, `y`) of the target the capsule covers.
    fn capsule_cover(x: f32, y: f32) -> f32 {
        let center = [
            (CAPSULE[0] + CAPSULE[2]) * 0.5,
            (CAPSULE[1] + CAPSULE[3]) * 0.5,
        ];
        let half = [
            (CAPSULE[2] - CAPSULE[0]) * 0.5,
            (CAPSULE[3] - CAPSULE[1]) * 0.5,
        ];
        let radius = RADIUS.min(half[0]).min(half[1]);
        let q = [
            (x - center[0]).abs() - half[0] + radius,
            (y - center[1]).abs() - half[1] + radius,
        ];
        let distance = q[0].max(q[1]).min(0.0) + q[0].max(0.0).hypot(q[1].max(0.0)) - radius;
        (0.5 - distance).clamp(0.0, 1.0)
    }

    // ---- layout and motion -----------------------------------------------------------------

    /// Centers of icons whose slots are `pitches` wide, the row centered on the capsule.
    fn centers(pitches: &[f32]) -> Vec<f32> {
        let total: f32 = pitches.iter().sum();
        let mut left = ROW_CENTER - total * 0.5;
        pitches
            .iter()
            .map(|pitch| {
                let center = left + pitch * 0.5;
                left += pitch;
                center
            })
            .collect()
    }

    fn rest_centers() -> Vec<f32> {
        centers(&[ICON_SIZE + GAP; ICONS])
    }

    /// The product's magnification at a distance from the pointer, `peak` at the pointer.
    fn magnification(distance: f32, peak: f32) -> f32 {
        if distance.abs() < RANGE {
            1.0 + (peak - 1.0) * (distance.abs() / RANGE * FRAC_PI_2).cos()
        } else {
            1.0
        }
    }

    /// The icons with the pointer at `pointer`: grown from their bottom edge, spread to make room.
    fn magnified_row(pointer: f32, peak: f32) -> Vec<Icon> {
        let rest = rest_centers();
        let scales: Vec<f32> = rest
            .iter()
            .map(|c| magnification(pointer - c, peak))
            .collect();
        let pitches: Vec<f32> = scales.iter().map(|s| ICON_SIZE * s + GAP).collect();
        centers(&pitches)
            .into_iter()
            .zip(scales)
            .enumerate()
            .map(|(i, (x, scale))| Icon {
                scale,
                ..Icon::at(i, x)
            })
            .collect()
    }

    fn smoothstep(from: f32, to: f32, t: f32) -> f32 {
        let s = ((t - from) / (to - from)).clamp(0.0, 1.0);
        s * s * (3.0 - 2.0 * s)
    }

    /// The rest height of the liquid edge over the icons: for each icon its extra height (what it
    /// stands above its resting top, with lift and the corner of a tilt), as a plateau as wide as
    /// the icon with short shoulders; the largest of them, blurred by a wide gaussian (sigma 0.45 of
    /// a slot) so the result is one soft hill, then lifted by whatever it takes for the blurred hill
    /// to clear every icon top (measured after the blur, not forced per frame). Zero where the icons
    /// are at rest size. One value a pixel along the capsule.
    fn envelope(icons: &[Icon]) -> Vec<f32> {
        let width = (CAPSULE[2] - CAPSULE[0]) as usize + 1;
        let raw: Vec<f32> = (0..width)
            .map(|i| {
                let x = CAPSULE[0] + i as f32;
                icons
                    .iter()
                    .map(|icon| {
                        let half_side = icon.size * icon.scale * 0.5;
                        let extra = icon.size * (icon.scale - 1.0).max(0.0)
                            + icon.lift.max(0.0)
                            + half_side * icon.tilt.abs().sin();
                        let past = ((x - icon.x).abs() - half_side).max(0.0);
                        extra * (1.0 - smoothstep(0.0, 10.0, past))
                    })
                    .fold(0.0, f32::max)
            })
            .collect();
        let sigma = 0.45 * (ICON_SIZE + GAP);
        let radius = (3.0 * sigma) as i32;
        let kernel: Vec<f32> = (-radius..=radius)
            .map(|k| (-0.5 * (k as f32 / sigma).powi(2)).exp())
            .collect();
        let mut env: Vec<f32> = (0..width as i32)
            .map(|i| {
                let (mut sum, mut weight) = (0.0, 0.0);
                for (k, w) in (-radius..=radius).zip(&kernel) {
                    let at = (i + k).clamp(0, width as i32 - 1) as usize;
                    sum += raw[at] * w;
                    weight += w;
                }
                sum / weight
            })
            .collect();
        let peak = env.iter().copied().fold(0.0, f32::max);
        if peak > 1e-3 {
            for _ in 0..3 {
                // 4 px more than the clearance: the liquid dips under it while it moves.
                let short = violation(icons, None, &env) + 4.0;
                if short <= 0.0 {
                    break;
                }
                for h in &mut env {
                    *h += short * (*h / (0.25 * peak)).clamp(0.0, 1.0);
                }
            }
        }
        env
    }

    fn sample(values: &[f32], x: f32) -> f32 {
        let at = x.clamp(0.0, (values.len() - 1) as f32);
        let i = (at.floor() as usize).min(values.len() - 2);
        let t = at - i as f32;
        values[i] * (1.0 - t) + values[i + 1] * t
    }

    /// The profile texture of a rest envelope: `PROFILE` places across the capsule.
    fn resampled(env: &[f32]) -> Vec<f32> {
        (0..PROFILE)
            .map(|i| {
                sample(
                    env,
                    i as f32 / (PROFILE - 1) as f32 * (env.len() - 1) as f32,
                )
            })
            .collect()
    }

    /// The most the liquid may stand above its rest level, px; above it the surface is soft-capped.
    const OVERSHOOT: f32 = 16.0;

    /// The disturbance of the liquid at `PROFILE` places across the capsule, soft-capped both ways.
    /// Nothing holds it over the icons: what the liquid does is what is drawn.
    fn edge(liquid: &Liquid) -> Vec<f32> {
        let width = CAPSULE[2] - CAPSULE[0];
        (0..PROFILE)
            .map(|i| {
                let x = i as f32 / (PROFILE - 1) as f32 * width;
                let d = liquid.height(x);
                OVERSHOOT * (d / OVERSHOOT).tanh()
            })
            .collect()
    }

    fn tint(opacity: f32) -> [f32; 4] {
        [DARK[0], DARK[1], DARK[2], opacity]
    }

    /// How far the edge cuts into the icons: for points along the top of each icon (corners
    /// rounded, turned by its tilt, lifted), the worst `1 - (depth below the outline's top)`, in
    /// pixels. At most 0 means every point is at least 1 px under the edge.
    fn violation(icons: &[Icon], skip: Option<usize>, heights: &[f32]) -> f32 {
        let width = CAPSULE[2] - CAPSULE[0];
        let top_at = |x: f32| {
            let local = (x - CAPSULE[0]).clamp(0.0, width);
            CAPSULE[1] - sample(heights, local / width * (heights.len() - 1) as f32)
        };
        let mut worst = f32::MIN;
        for (i, icon) in icons.iter().enumerate() {
            if Some(i) == skip {
                continue;
            }
            let side = icon.size * icon.scale;
            let center_y = icon.baseline - icon.lift - side * 0.5;
            let corner = 0.23 * side;
            let (sin, cos) = icon.tilt.sin_cos();
            for k in 0..=40 {
                let lx = -side * 0.5 + side * k as f32 / 40.0;
                let past = (lx.abs() - (side * 0.5 - corner)).max(0.0);
                let ly = -side * 0.5 + corner - (corner * corner - past * past).max(0.0).sqrt();
                let (px, py) = (icon.x + lx * cos - ly * sin, center_y + lx * sin + ly * cos);
                if (CAPSULE[0]..=CAPSULE[2]).contains(&px) {
                    worst = worst.max(1.0 - (py - top_at(px)));
                }
            }
        }
        worst
    }

    // ---- the backdrop ----------------------------------------------------------------------

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum BackdropKind {
        /// A wallpaper-like picture: dark gradient, soft blobs, fine light details.
        Wallpaper,
        /// The test pattern of the other scenes of the bench.
        Pattern,
    }

    /// `LOOF_GLASS_BENCH_BACKDROP=pattern` brings the test pattern back; the default is the wallpaper.
    fn default_backdrop() -> BackdropKind {
        if std::env::var("LOOF_GLASS_BENCH_BACKDROP")
            .is_ok_and(|value| value.eq_ignore_ascii_case("pattern"))
        {
            BackdropKind::Pattern
        } else {
            BackdropKind::Wallpaper
        }
    }

    /// A wallpaper like a desktop at night: a smooth gradient of dark colors, a few large soft blobs
    /// of light, and fine details that keep refraction and dispersion visible: thin bright streaks
    /// and small bright dots, some of them where the Dock stands.
    fn wallpaper(width: u32, height: u32) -> Picture {
        let (w, h) = (width as f32, height as f32);
        let mut buffer = vec![[0.0f32; 3]; (width * height) as usize];
        type Blob = ([f32; 2], [f32; 2], [f32; 3], f32);
        const STOPS: [(f32, [f32; 3]); 4] = [
            (0.0, [8.0, 12.0, 36.0]),
            (0.38, [34.0, 20.0, 78.0]),
            (0.7, [16.0, 52.0, 84.0]),
            (1.0, [44.0, 18.0, 60.0]),
        ];
        // Position, radius (as shares of the screen), color, strength.
        const BLOBS: [Blob; 6] = [
            ([0.18, 0.30], [0.30, 0.38], [90.0, 50.0, 190.0], 0.55),
            ([0.78, 0.22], [0.28, 0.32], [30.0, 170.0, 200.0], 0.45),
            ([0.52, 0.90], [0.45, 0.30], [210.0, 70.0, 120.0], 0.50),
            ([0.92, 0.78], [0.22, 0.35], [250.0, 160.0, 70.0], 0.35),
            ([0.45, 0.60], [0.20, 0.16], [70.0, 210.0, 180.0], 0.30),
            ([0.05, 0.85], [0.25, 0.25], [120.0, 40.0, 150.0], 0.40),
        ];
        for y in 0..height {
            for x in 0..width {
                let (u, v) = (x as f32 / w, y as f32 / h);
                let t = (0.6 * u + 0.4 * v).clamp(0.0, 1.0);
                let at = STOPS
                    .windows(2)
                    .position(|pair| t <= pair[1].0)
                    .unwrap_or(STOPS.len() - 2);
                let (from, to) = (STOPS[at], STOPS[at + 1]);
                let mut color = mix(from.1, to.1, (t - from.0) / (to.0 - from.0));
                for (center, radius, tone, strength) in BLOBS {
                    let (dx, dy) = ((u - center[0]) / radius[0], (v - center[1]) / radius[1]);
                    let share = (-(dx * dx + dy * dy) * 2.0).exp() * strength;
                    for channel in 0..3 {
                        color[channel] += tone[channel] * share;
                    }
                }
                buffer[(y * width + x) as usize] = color;
            }
        }
        let mut add = |x: i32, y: i32, color: [f32; 3], amount: f32| {
            if x >= 0 && y >= 0 && (x as u32) < width && (y as u32) < height && amount > 0.0 {
                let pixel = &mut buffer[(y as u32 * width + x as u32) as usize];
                for channel in 0..3 {
                    pixel[channel] += color[channel] * amount;
                }
            }
        };
        // Thin streaks: start, angle, length, width, brightness. The first ones cross the Dock.
        let mut streaks: Vec<([f32; 2], f32, f32, f32, f32)> = vec![
            ([300.0, 640.0], -0.40, 260.0, 1.3, 0.95),
            ([520.0, 600.0], 0.50, 300.0, 1.2, 0.85),
            ([700.0, 668.0], -0.80, 200.0, 1.6, 0.90),
            ([880.0, 610.0], 0.30, 320.0, 1.1, 0.90),
            ([420.0, 665.0], -0.20, 240.0, 1.0, 0.80),
            ([950.0, 650.0], -0.60, 180.0, 1.4, 0.90),
        ];
        for i in 0..18 {
            streaks.push((
                [hash(i, 1, 90) * w, hash(i, 2, 90) * h],
                -0.9 + hash(i, 3, 90) * 1.6,
                120.0 + hash(i, 4, 90) * 300.0,
                0.9 + hash(i, 5, 90) * 0.9,
                0.35 + hash(i, 6, 90) * 0.5,
            ));
        }
        for (start, angle, length, thickness, bright) in streaks {
            let (dx, dy) = (angle.cos(), angle.sin());
            let reach = (length + thickness + 2.0) as i32;
            for oy in -reach..=reach {
                for ox in -reach..=reach {
                    let (px, py) = (start[0] as i32 + ox, start[1] as i32 + oy);
                    let (rx, ry) = (px as f32 + 0.5 - start[0], py as f32 + 0.5 - start[1]);
                    let along = (rx * dx + ry * dy).clamp(0.0, length);
                    let distance = (rx - dx * along).hypot(ry - dy * along);
                    let cover = (thickness * 0.5 + 0.5 - distance).clamp(0.0, 1.0);
                    if cover > 0.0 {
                        let taper = (std::f32::consts::PI * along / length).sin();
                        add(px, py, [240.0, 235.0, 255.0], cover * taper * bright);
                    }
                }
            }
        }
        // Small bright dots, and some more where the Dock stands.
        let mut dots: Vec<([f32; 2], f32, f32, usize)> = Vec::new();
        for i in 0..170 {
            dots.push((
                [hash(i, 1, 91) * w, hash(i, 2, 91) * h],
                0.8 + hash(i, 3, 91) * 1.4,
                0.4 + hash(i, 4, 91) * 0.6,
                (hash(i, 5, 91) * 3.0) as usize,
            ));
        }
        for i in 0..40 {
            dots.push((
                [
                    250.0 + hash(i, 1, 92) * 780.0,
                    580.0 + hash(i, 2, 92) * 105.0,
                ],
                0.9 + hash(i, 3, 92) * 1.6,
                0.6 + hash(i, 4, 92) * 0.4,
                (hash(i, 5, 92) * 3.0) as usize,
            ));
        }
        const TONES: [[f32; 3]; 3] = [
            [255.0, 255.0, 255.0],
            [170.0, 240.0, 255.0],
            [255.0, 190.0, 230.0],
        ];
        for (center, radius, bright, tone) in dots {
            let reach = radius as i32 + 2;
            for oy in -reach..=reach {
                for ox in -reach..=reach {
                    let (px, py) = (center[0] as i32 + ox, center[1] as i32 + oy);
                    let distance = (px as f32 + 0.5 - center[0]).hypot(py as f32 + 0.5 - center[1]);
                    add(
                        px,
                        py,
                        TONES[tone],
                        (radius + 0.5 - distance).clamp(0.0, 1.0) * bright,
                    );
                }
            }
        }
        let mut picture = Picture::new(width, height, [0, 0, 0, 255]);
        for y in 0..height {
            for x in 0..width {
                picture.set(x, y, opaque(buffer[(y * width + x) as usize]));
            }
        }
        picture
    }

    // ---- output ----------------------------------------------------------------------------

    fn out_dir() -> PathBuf {
        let out = PathBuf::from(
            std::env::var_os(OUT_ENV)
                .unwrap_or_else(|| panic!("{OUT_ENV} names the output folder")),
        );
        std::fs::create_dir_all(&out).expect("output folder");
        out
    }

    fn only_warp() -> bool {
        std::env::var(DEVICE_ENV).is_ok_and(|value| value.eq_ignore_ascii_case("warp"))
    }

    /// Every 8th frame of a sequence, cropped around the capsule and tiled three across.
    fn contact_sheet(frames: &[Picture]) -> Picture {
        let tiles: Vec<Picture> = frames
            .iter()
            .step_by(8)
            .map(|frame| frame.crop(180, 110, 840, 240))
            .collect();
        let rows: Vec<Picture> = tiles
            .chunks(3)
            .map(|row| {
                let mut row = row.to_vec();
                while row.len() < 3 {
                    row.push(Picture::new(840, 240, [40, 40, 44, 255]));
                }
                Picture::side_by_side(&row, 6)
            })
            .collect();
        Picture::stacked(&rows, 6)
    }

    /// Writes `frame_0000.png` and the next into a folder of their own, and the contact sheet.
    fn write_sequence(out: &Path, name: &str, frames: &[Picture]) {
        let dir = out.join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("sequence folder");
        for (index, frame) in frames.iter().enumerate() {
            frame.write_png(&dir.join(format!("frame_{index:04}.png")));
        }
        contact_sheet(frames).write_png(&dir.join("contact.png"));
        println!("[glass-bench] {name}: {} frames", frames.len());
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        /// Glass under, the background colour and the icons laid flat over it.
        Today,
        /// Glass over the content, outline fixed.
        Fixed,
        /// Glass over the content, the top edge follows the liquid.
        Liquid,
    }

    /// What a sequence gives for one frame.
    struct Pose {
        icons: Vec<Icon>,
        heights: Option<Vec<f32>>,
        /// An icon that crosses the edge on purpose (dropped in, taken out).
        transit: Option<usize>,
    }

    fn sequence(
        rig: &mut Rig,
        out: &Path,
        name: &str,
        frames: usize,
        kind: Kind,
        opacity: f32,
        mut pose: impl FnMut(usize, f32) -> Pose,
    ) {
        let mut canvas = Canvas::new(TARGET.0, TARGET.1);
        let mut pictures = Vec::with_capacity(frames);
        let mut worst = (f32::MIN, 0);
        for index in 0..frames {
            let posed = pose(index, index as f32 / FPS as f32);
            if kind == Kind::Liquid
                && let Some(heights) = &posed.heights
            {
                let found = violation(&posed.icons, posed.transit, heights);
                if found > worst.0 {
                    worst = (found, index);
                }
            }
            canvas.clear();
            canvas.icons(&posed.icons);
            let look = Look {
                layering: kind != Kind::Today,
                lights_on_content: false,
                tint: tint(opacity),
                heights: if kind == Kind::Liquid {
                    posed.heights.as_deref()
                } else {
                    None
                },
                body: None,
            };
            pictures.push(rig.picture(&look, &canvas, kind == Kind::Today));
        }
        if kind == Kind::Liquid {
            rig.worst.push((name.to_owned(), worst.0, worst.1));
        }
        write_sequence(out, name, &pictures);
    }

    // ---- the scenes ------------------------------------------------------------------------

    fn crop_still(picture: &Picture) -> Picture {
        picture.crop(180, 110, 840, 240)
    }

    /// The stills: today's order against glass over content, at three opacities of a dark
    /// background colour, with the icons at rest and with the pointer on the fourth icon.
    fn stills(rig: &mut Rig, out: &Path, folder: &str) {
        let dir = out.join(folder);
        std::fs::create_dir_all(&dir).expect("folder");
        let mut canvas = Canvas::new(TARGET.0, TARGET.1);
        let states = [
            (
                "rest",
                rest_centers()
                    .into_iter()
                    .enumerate()
                    .map(|(i, x)| Icon::at(i, x))
                    .collect::<Vec<_>>(),
            ),
            ("magnified", magnified_row(rest_centers()[3], SCALE)),
        ];
        for (state, icons) in states {
            canvas.clear();
            canvas.icons(&icons);
            let heights = resampled(&envelope(&icons));
            let mut rows: Vec<Vec<Picture>> = Vec::new();
            for (label, kind, lights) in [
                ("today", Kind::Today, false),
                ("layered", Kind::Fixed, false),
                ("layered-lights-on-all", Kind::Fixed, true),
                ("layered-liquid", Kind::Liquid, false),
            ] {
                let mut row = Vec::new();
                for opacity in [0.2f32, 0.5, 0.8] {
                    let look = Look {
                        layering: kind != Kind::Today,
                        lights_on_content: lights,
                        tint: tint(opacity),
                        heights: (kind == Kind::Liquid).then_some(heights.as_slice()),
                        body: None,
                    };
                    let picture = rig.picture(&look, &canvas, kind == Kind::Today);
                    let tile = crop_still(&picture);
                    tile.write_png(&dir.join(format!(
                        "{state}-{label}-tint{:02}.png",
                        (opacity * 100.0) as u32
                    )));
                    row.push(tile);
                }
                rows.push(row);
            }
            let rows: Vec<Picture> = rows
                .iter()
                .map(|row| Picture::side_by_side(row, 6))
                .collect();
            Picture::stacked(&rows, 6).write_png(&dir.join(format!("comparison-{state}.png")));
            println!("[glass-bench] {folder}/{state}");
        }
    }

    /// The pointer sweeps from the left of the row to its right and back in `seconds`.
    fn pointer_at(t: f32, seconds: f32) -> f32 {
        let rest = rest_centers();
        let (from, to) = (rest[0] - 90.0, rest[ICONS - 1] + 90.0);
        from + (to - from) * (0.5 - 0.5 * (TAU * t / seconds).cos())
    }

    const SWEEP_SECONDS: f32 = 2.0;

    /// b3: the edge hugs the grown icons; the liquid adds its overshoot and ripples. The profile
    /// the shader gets never falls below the rest envelope, so the edge cannot cut an icon.
    fn sweep_liquid(rig: &mut Rig, out: &Path, character: Character) {
        let frames = (SWEEP_SECONDS * FPS as f32) as usize;
        let mut liquid = Liquid::new(character.params);
        let mut last = pointer_at(0.0, SWEEP_SECONDS);
        let mut last_rest = envelope(&magnified_row(last, SCALE));
        let name = named("magnify-sweep-b3-layered-liquid", character);
        sequence(rig, out, &name, frames, Kind::Liquid, 0.5, |_, t| {
            let pointer = pointer_at(t, SWEEP_SECONDS);
            let mut icons = magnified_row(pointer, SCALE);
            let rest = envelope(&icons);
            // The hill is the envelope of the icons; the liquid is the disturbance on top of it
            // (rest 0): the bow wave of the pointer, and a kick wherever the hill rises or falls,
            // so it overshoots as the hill passes and rings behind it.
            liquid.push(pointer - CAPSULE[0], pointer - last, 40.0, 3.0);
            for i in 0..=38 {
                let x = i as f32 * 20.0;
                let rise = (sample(&rest, x) - sample(&last_rest, x)) * FPS as f32;
                liquid.impulse(x, 0.03 * rise, 14.0);
            }
            last = pointer;
            last_rest = rest.clone();
            liquid.step(1.0 / FPS as f32);
            float_icons(&mut icons, &liquid, None);
            for icon in &mut icons {
                icon.lift = icon.lift.clamp(-4.0, OVERSHOOT);
            }
            let disturbance = edge(&liquid);
            let heights = disturbance
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let x = i as f32 / (PROFILE - 1) as f32 * (CAPSULE[2] - CAPSULE[0]);
                    sample(&rest, x) + d
                })
                .collect();
            Pose {
                icons,
                heights: Some(heights),
                transit: None,
            }
        });
    }

    fn sweeps(rig: &mut Rig, out: &Path) {
        let frames = (SWEEP_SECONDS * FPS as f32) as usize;
        sequence(
            rig,
            out,
            "magnify-sweep-b1-today",
            frames,
            Kind::Today,
            0.5,
            |_, t| Pose {
                icons: magnified_row(pointer_at(t, SWEEP_SECONDS), SCALE),
                heights: None,
                transit: None,
            },
        );
        sequence(
            rig,
            out,
            "magnify-sweep-b2-layered-fixed",
            frames,
            Kind::Fixed,
            0.5,
            |_, t| Pose {
                icons: magnified_row(pointer_at(t, SWEEP_SECONDS), SCALE),
                heights: None,
                transit: None,
            },
        );
    }

    /// A row at rest of `ICONS` icons with the slot of `slot` open by `open` (0..1) and that
    /// icon at `lift`.
    fn row_with_slot(slot: usize, open: f32, lift: f32) -> Vec<Icon> {
        let pitches: Vec<f32> = (0..ICONS)
            .map(|i| (ICON_SIZE + GAP) * if i == slot { open } else { 1.0 })
            .collect();
        centers(&pitches)
            .into_iter()
            .enumerate()
            .map(|(i, x)| Icon {
                lift: if i == slot { lift } else { 0.0 },
                ..Icon::at(i, x)
            })
            .collect()
    }

    /// Height at which the bottom of an icon touches the top of the capsule.
    const SURFACE: f32 = BASELINE - CAPSULE[1];
    /// Upward velocity of the splash of a dropped icon, px/s: the liquid it displaces rises in a first crest of about 13 px on water.
    const SPLASH: f32 = 340.0;
    /// Width of the splash, px.
    const SPLASH_WIDTH: f32 = 40.0;

    fn drop_in(rig: &mut Rig, out: &Path, character: Character) {
        let frames = (2.4 * FPS as f32) as usize;
        let mut liquid = Liquid::new(character.params);
        let (mut entered, mut landed) = (false, false);
        let name = named("drop-in", character);
        sequence(rig, out, &name, frames, Kind::Liquid, 0.7, |_, t| {
            let open = smoothstep(0.05, 0.55, t);
            // Falls from about 70 px above the glass, accelerating, and lands at 0.75 s.
            let s = ((t - 0.3) / 0.45).clamp(0.0, 1.0);
            let fall = (SURFACE + 70.0) * (1.0 - s * s);
            let local = row_with_slot(4, open, 0.0)[4].x - CAPSULE[0];
            if !entered && fall <= SURFACE {
                entered = true;
                liquid.impulse(local, SPLASH * 0.3, SPLASH_WIDTH);
            }
            if !landed && s >= 1.0 {
                landed = true;
                liquid.impulse(local, SPLASH, SPLASH_WIDTH);
            }
            liquid.step(1.0 / FPS as f32);
            let mut icons = row_with_slot(4, open, fall);
            float_icons(&mut icons, &liquid, None);
            let heights = edge(&liquid);
            Pose {
                icons,
                heights: Some(heights),
                transit: (!landed).then_some(4),
            }
        });
    }

    fn remove(rig: &mut Rig, out: &Path, character: Character) {
        let frames = (2.4 * FPS as f32) as usize;
        let mut liquid = Liquid::new(character.params);
        let mut left = false;
        let name = named("remove", character);
        sequence(rig, out, &name, frames, Kind::Liquid, 0.7, |_, t| {
            // The icon sinks and shrinks out of sight between 0.3 s and 0.8 s.
            let s = ((t - 0.3) / 0.5).clamp(0.0, 1.0);
            let open = 1.0 - smoothstep(0.75, 1.3, t);
            let local = row_with_slot(4, 1.0, 0.0)[4].x - CAPSULE[0];
            if !left && s >= 0.55 {
                // It is under: a trough where it stood, which the liquid fills and overshoots.
                left = true;
                liquid.displace(local, -14.0, 28.0);
            }
            liquid.step(1.0 / FPS as f32);
            let mut icons = row_with_slot(4, open, 0.0);
            float_icons(&mut icons, &liquid, None);
            let gone = s >= 1.0;
            if gone {
                icons.remove(4);
            } else {
                icons[4].scale = 1.0 - 0.85 * smoothstep(0.0, 1.0, s);
                icons[4].lift -= 6.0 * s * s;
            }
            let heights = edge(&liquid);
            Pose {
                icons,
                heights: Some(heights),
                transit: (!gone).then_some(4),
            }
        });
    }

    fn reorder(rig: &mut Rig, out: &Path, character: Character) {
        const DRAGGED: usize = 1;
        const TARGET_SLOT: usize = 4;
        let frames = (2.2 * FPS as f32) as usize;
        let mut liquid = Liquid::new(character.params);
        let slots = rest_centers();
        let mut x: Vec<f32> = slots.clone();
        let mut last_drag = slots[DRAGGED];
        let name = named("reorder", character);
        sequence(rig, out, &name, frames, Kind::Liquid, 0.5, |_, t| {
            let u = smoothstep(0.25, 1.75, t);
            let drag = slots[DRAGGED] + (slots[TARGET_SLOT] - slots[DRAGGED]) * u;
            let held = smoothstep(0.05, 0.25, t) - smoothstep(1.75, 2.05, t);
            // The slot the dragged icon is over; the others fill the rest in their order.
            let spot = (((drag - slots[0]) / (ICON_SIZE + GAP)).round() as usize).min(ICONS - 1);
            let mut order = 0;
            for (i, current) in x.iter_mut().enumerate() {
                if i == DRAGGED {
                    continue;
                }
                let slot = if order < spot { order } else { order + 1 };
                order += 1;
                *current += (slots[slot] - *current) * (1.0 - (-16.0 / FPS as f32).exp());
            }
            x[DRAGGED] = drag;
            let dx = drag - last_drag;
            if held > 0.5 && dx.abs() > 1e-3 {
                liquid.push(drag - CAPSULE[0], dx, 38.0, 14.0);
            }
            last_drag = drag;
            liquid.step(1.0 / FPS as f32);
            let mut icons: Vec<Icon> = (0..ICONS)
                .map(|i| {
                    let mut icon = Icon::at(i, x[i]);
                    if i == DRAGGED {
                        icon.lift = 6.0 * held;
                        icon.scale = 1.0 + 0.1 * held;
                        icon.tilt = (dx * FPS as f32 / 1800.0).clamp(-0.1, 0.1);
                    }
                    icon
                })
                .collect();
            float_icons(&mut icons, &liquid, None);
            let heights = edge(&liquid);
            Pose {
                icons,
                heights: Some(heights),
                transit: None,
            }
        });
    }

    /// A glass with a stronger lens on purpose, to see what the layering does in the middle of the
    /// glass: a dome of 1.25, a high refraction and dispersion, a wide depth, no neon.
    fn lens_glass() -> GlassProbeSettings {
        let mut glass = glass_of_preset("vivid-glass");
        glass.neon = false;
        glass.motion_enabled = false;
        glass.motion_animated = false;
        glass.refraction = 16.0;
        glass.lens.depth = 30.0;
        glass.lens.curve = 0.5;
        glass.lens.magnify = 1.25;
        glass.lens.dispersion = 0.8;
        glass.lens.outer_ring = 3.0;
        glass.lens.light_spill = 0.2;
        glass
    }

    /// `lens-content`: today's order against glass over content under the stronger lens, in one
    /// pair of stills and in a short sweep (the icons grow to 1.2 so that none leaves the glass).
    fn lens_content(rig: &mut Rig, out: &Path) {
        const PEAK: f32 = 1.2;
        let normal = rig.scene.glass;
        rig.scene.glass = lens_glass();
        let dir = out.join("lens-content");
        std::fs::create_dir_all(&dir).expect("folder");
        let icons = magnified_row(rest_centers()[4], PEAK);
        let mut canvas = Canvas::new(TARGET.0, TARGET.1);
        canvas.icons(&icons);
        let mut tiles = Vec::new();
        for (label, kind) in [("today", Kind::Today), ("layered", Kind::Fixed)] {
            let look = Look {
                layering: kind != Kind::Today,
                lights_on_content: false,
                tint: tint(0.5),
                heights: None,
                body: None,
            };
            let tile = crop_still(&rig.picture(&look, &canvas, kind == Kind::Today));
            tile.write_png(&dir.join(format!("still-{label}.png")));
            tiles.push(tile);
        }
        Picture::stacked(&tiles, 6).write_png(&dir.join("comparison.png"));
        let frames = (1.5 * FPS as f32) as usize;
        for (name, kind) in [
            ("lens-content-sweep-today", Kind::Today),
            ("lens-content-sweep-layered", Kind::Fixed),
        ] {
            sequence(rig, out, name, frames, kind, 0.5, |_, t| Pose {
                icons: magnified_row(pointer_at(t, 1.5), PEAK),
                heights: None,
                transit: None,
            });
        }
        rig.scene.glass = normal;
        println!("[glass-bench] lens-content");
    }

    /// `LOOF_GLASS_BENCH_SCENES=drop-in,remove` renders those scenes only (default: all).
    pub(super) fn render_all() {
        let out = out_dir();
        let glass = glass_of_preset("vivid-glass");
        let wanted = std::env::var("LOOF_GLASS_BENCH_SCENES").unwrap_or_default();
        let wants = |name: &str| wanted.is_empty() || wanted.split(',').any(|part| part == name);
        if wants("stills") {
            for (kind, folder) in [
                (BackdropKind::Wallpaper, "layers-still-wallpaper"),
                (BackdropKind::Pattern, "layers-still-pattern"),
            ] {
                let mut rig = Rig::new(only_warp(), glass, kind);
                stills(&mut rig, &out, folder);
            }
        }
        let mut rig = Rig::new(only_warp(), glass, default_backdrop());
        if wants("sweeps") {
            sweeps(&mut rig, &out);
            for character in [WATER, HONEY, MERCURY] {
                sweep_liquid(&mut rig, &out, character);
            }
        }
        if wants("drop-in") {
            for character in [WATER, HONEY, MERCURY] {
                drop_in(&mut rig, &out, character);
            }
        }
        if wants("remove") {
            remove(&mut rig, &out, default_character());
        }
        if wants("reorder") {
            for character in [WATER, HONEY, MERCURY] {
                reorder(&mut rig, &out, character);
            }
        }
        if wants("lens") {
            lens_content(&mut rig, &out);
        }
        if wanted.split(',').any(|part| part == "hill-edges") {
            hill_edges(&out);
        }
        if wanted.split(',').any(|part| part.starts_with("body")) {
            body_scenes(&out, &wanted);
        }
        let report: String = rig
            .worst
            .iter()
            .map(|(name, worst, frame)| {
                format!(
                    "{name}: worst edge-into-icon {worst:.2} px at frame {frame} (<= 0: clear)\n"
                )
            })
            .collect();
        println!("{report}");
        std::fs::write(out.join("violations.txt"), report).expect("violations.txt");
    }

    // ---- the hill on the four edges ---------------------------------------------------

    /// The hill of the product's profile (`loof-style`'s `hill`), included as a file like the liquid.
    #[allow(dead_code)]
    #[path = "../../../loof-style/src/hill.rs"]
    mod hill;

    /// The bumps of a row of icons, as the Dock hands them to the profile.
    fn bumps(icons: &[Icon]) -> Vec<hill::Bump> {
        icons
            .iter()
            .map(|icon| {
                let rise = icon.size * (icon.scale - 1.0).max(0.0);
                hill::Bump {
                    center: icon.x,
                    half: icon.size * icon.scale * 0.5,
                    rise,
                    top: rise + icon.lift.max(0.0),
                }
            })
            .collect()
    }

    /// The profile the Dock computes for a row, across the capsule.
    fn product_heights(icons: &[Icon]) -> Vec<f32> {
        let mut profile = hill::Profile::default();
        profile.build(
            CAPSULE[0],
            CAPSULE[2] - CAPSULE[0],
            &bumps(icons),
            &hill::Shape::for_stride(ICON_SIZE + GAP, 200.0),
        );
        profile.heights().to_vec()
    }

    impl Rig {
        /// The glass alone as the screen would show it, the pass given no content.
        fn glass_only(&mut self, look: &Look) -> Picture {
            let window = self.window(look, None);
            composed(&self.screen, &self.scene, &window)
        }
    }

    /// The icons laid over a picture, flat, as GPUI draws them over a glass that stands under them.
    fn lay_over(picture: &mut Picture, content: &Canvas) {
        for y in 0..content.height {
            for x in 0..content.width {
                let at = ((y * content.width + x) * 4) as usize;
                let icon = &content.bytes[at..at + 4];
                if icon[3] == 0 {
                    continue;
                }
                let mut out = picture.at(x, y);
                for channel in 0..3 {
                    // The content is stored B, G, R, A.
                    let over = icon[2 - channel] as f32
                        + out[channel] as f32 * (1.0 - icon[3] as f32 / 255.0);
                    out[channel] = over.round().clamp(0.0, 255.0) as u8;
                }
                picture.set(x, y, out);
            }
        }
    }

    /// `hill-edges`: the Dock on each side of the screen with a magnified icon and the hill of the
    /// product's profile, glass over the icons and glass under them, and the row at rest.
    fn hill_edges(out: &Path) {
        let dir = out.join("hill-edges");
        std::fs::create_dir_all(&dir).expect("folder");
        let glass = glass_of_preset("vivid-glass");
        let states = [
            (
                "rest",
                rest_centers()
                    .into_iter()
                    .enumerate()
                    .map(|(i, x)| Icon::at(i, x))
                    .collect::<Vec<_>>(),
            ),
            ("magnified", magnified_row(rest_centers()[3], SCALE)),
            (
                "magnified-edge",
                magnified_row(rest_centers()[ICONS - 1], SCALE),
            ),
        ];
        for (edge, name) in [
            (HillEdge::Top, "bottom-dock"),
            (HillEdge::Bottom, "top-dock"),
            (HillEdge::Right, "left-dock"),
            (HillEdge::Left, "right-dock"),
        ] {
            let layout = Layout::on(edge);
            let mut rig = Rig::laid(only_warp(), glass, BackdropKind::Wallpaper, layout);
            for (state, icons) in &states {
                let mut canvas = Canvas::new(TARGET.0, TARGET.1);
                canvas.icons(icons);
                let canvas = canvas.turned(edge);
                let heights = product_heights(icons);
                for over in [true, false] {
                    let look = Look {
                        layering: over,
                        lights_on_content: false,
                        tint: tint(if over { 0.5 } else { 0.0 }),
                        heights: Some(heights.as_slice()),
                        body: None,
                    };
                    let picture = if over {
                        rig.picture(&look, &canvas, false)
                    } else {
                        let mut picture = rig.glass_only(&look);
                        lay_over(&mut picture, &canvas);
                        picture
                    };
                    let label = if over { "over" } else { "under" };
                    picture.write_png(&dir.join(format!("{name}-{state}-{label}.png")));
                }
            }
            println!("[glass-bench] hill-edges/{name}");
        }
    }

    // ---- the liquid body -------------------------------------------------------------

    /// The body of `loof-style` (outline ring and thickness field), included as a file like the
    /// liquid.
    #[allow(dead_code)]
    #[path = "../../../loof-style/src/body.rs"]
    mod body;

    /// Room the outline may grow into beyond the capsule: left, top (the hill), right, bottom.
    const BODY_MARGINS: [f32; 4] = [16.0, 110.0, 16.0, 8.0];
    /// The Dock stands this far above the edge of the screen: its bottom may not go further down.
    const BOTTOM_ROOM: f32 = 4.0;
    /// Spacing of the nodes of the ring and size of the cells of the thickness, px.
    const BODY_SPACING: f32 = 4.0;
    /// Height of the middle of the icons in the capsule, where the pointer drags its bow wave.
    const ROW_Y: f32 = BASELINE - ICON_SIZE * 0.5 - CAPSULE[1];
    /// Optics of the slab: shift per unit of thickness slope (px), bend added per px of thickness,
    /// light caught by the slopes.
    const OPTICS: [f32; 3] = [40.0, 0.03, 2.5];
    /// Thinning of the liquid at the impact of a dropped icon, px/s for a splash of 1.
    const FIELD_SPLASH: f32 = 200.0;
    /// Share of the thickness under an icon that lifts it, and the most it may be lifted, px.
    const BODY_LIFT: f32 = 1.0;
    const BODY_LIFT_MAX: f32 = 8.0;
    /// Dark background colour of the body scenes: lighter than the other scenes so that the pattern
    /// the liquid bends stays readable.
    const BODY_TINT: f32 = 0.4;

    /// What the pass gets of a body for one frame.
    pub(super) struct BodyFrame {
        ring: Vec<f32>,
        thickness: Vec<f32>,
        grid: (u32, u32),
        origin: [f32; 2],
        cell: f32,
        optics: [f32; 3],
    }

    impl BodyFrame {
        fn new() -> Self {
            Self {
                ring: Vec::new(),
                thickness: Vec::new(),
                grid: (0, 0),
                origin: [0.0; 2],
                cell: 1.0,
                optics: OPTICS,
            }
        }

        fn read(&mut self, body: &mut body::Body) {
            body.outline_into(&mut self.ring);
            body.thickness_into(&mut self.thickness);
            let (cols, rows, origin, cell) = body.grid();
            self.grid = (cols as u32, rows as u32);
            // From the corner of the capsule: the pass adds where the region stands.
            self.origin = origin;
            self.cell = cell;
        }
    }

    fn body_params(character: Character) -> body::BodyParams {
        let p = character.params;
        body::BodyParams {
            stiffness: p.stiffness,
            tension: p.tension,
            damping: p.damping,
            viscosity: p.smoothing,
        }
    }

    /// One frame of a scene, as both liquids receive it.
    #[derive(Clone)]
    struct Beat {
        /// The icons before the liquid floats them.
        icons: Vec<Icon>,
        /// Where the pointer is, along the target, when it drives the magnification.
        pointer: Option<f32>,
        /// The hill of the magnification is the rest shape of the top edge.
        hill: bool,
        /// Icons landing this frame: where, and how hard (1 is the drop of the spike).
        splashes: Vec<(f32, f32)>,
        /// Icons taken out this frame: where, and how deep the hole they leave, px.
        troughs: Vec<(f32, f32)>,
        /// An icon that crosses the edge on purpose.
        transit: Option<usize>,
    }

    impl Beat {
        fn still(icons: Vec<Icon>) -> Self {
            Self {
                icons,
                pointer: None,
                hill: false,
                splashes: Vec::new(),
                troughs: Vec::new(),
                transit: None,
            }
        }
    }

    /// The scenes of the comparison: each gives the beat of a frame.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Script {
        /// The pointer sweeps the row and back with the magnification (2 s).
        Sweep,
        /// An icon falls into a slot that opens for it (2.4 s).
        Drop,
        /// An icon sinks out of the row and the slot closes (2.4 s).
        Remove,
        /// Three icons land at once, two and a half times harder, then one is torn out (2.4 s).
        Big,
    }

    impl Script {
        fn name(self) -> &'static str {
            match self {
                Script::Sweep => "body-sweep",
                Script::Drop => "body-drop",
                Script::Remove => "body-remove",
                Script::Big => "body-big",
            }
        }

        fn frames(self) -> usize {
            let seconds = if self == Script::Sweep {
                SWEEP_SECONDS
            } else {
                2.4
            };
            (seconds * FPS as f32) as usize
        }

        /// The beat of frame `index`; `entered` and `landed` remember what happened before.
        fn beat(self, index: usize, flags: &mut [bool; 2]) -> Beat {
            let t = index as f32 / FPS as f32;
            let rest_row = || -> Vec<Icon> {
                rest_centers()
                    .into_iter()
                    .enumerate()
                    .map(|(i, x)| Icon::at(i, x))
                    .collect()
            };
            match self {
                Script::Sweep => {
                    let pointer = pointer_at(t, SWEEP_SECONDS);
                    Beat {
                        pointer: Some(pointer),
                        hill: true,
                        ..Beat::still(magnified_row(pointer, SCALE))
                    }
                }
                Script::Drop => {
                    let open = smoothstep(0.05, 0.55, t);
                    let s = ((t - 0.3) / 0.45).clamp(0.0, 1.0);
                    let fall = (SURFACE + 70.0) * (1.0 - s * s);
                    let mut beat = Beat::still(row_with_slot(4, open, fall));
                    let x = beat.icons[4].x;
                    if !flags[0] && fall <= SURFACE {
                        flags[0] = true;
                        beat.splashes.push((x, 0.3));
                    }
                    if !flags[1] && s >= 1.0 {
                        flags[1] = true;
                        beat.splashes.push((x, 1.0));
                    }
                    beat.transit = (!flags[1]).then_some(4);
                    beat
                }
                Script::Remove => {
                    let s = ((t - 0.3) / 0.5).clamp(0.0, 1.0);
                    let open = 1.0 - smoothstep(0.75, 1.3, t);
                    let mut beat = Beat::still(row_with_slot(4, open, 0.0));
                    let x = row_with_slot(4, 1.0, 0.0)[4].x;
                    if !flags[0] && s >= 0.55 {
                        flags[0] = true;
                        beat.troughs.push((x, 14.0));
                    }
                    if s >= 1.0 {
                        beat.icons.remove(4);
                    } else {
                        beat.icons[4].scale = 1.0 - 0.85 * smoothstep(0.0, 1.0, s);
                        beat.icons[4].lift -= 6.0 * s * s;
                        beat.transit = Some(4);
                    }
                    beat
                }
                Script::Big => {
                    let mut beat = Beat::still(rest_row());
                    let centers = rest_centers();
                    if !flags[0] && t >= 0.2 {
                        flags[0] = true;
                        for slot in [1, 4, 7] {
                            beat.splashes.push((centers[slot], 2.5));
                        }
                    }
                    if !flags[1] && t >= 1.2 {
                        flags[1] = true;
                        beat.troughs.push((centers[4], 22.0));
                    }
                    beat
                }
            }
        }
    }

    /// The one-edge liquid of today, driven by a beat as `sweep_liquid`, `drop_in` and `remove`
    /// drive it.
    struct OneEdge {
        liquid: Liquid,
        last_pointer: Option<f32>,
        last_rest: Vec<f32>,
    }

    impl OneEdge {
        fn new(character: Character) -> Self {
            Self {
                liquid: Liquid::new(character.params),
                last_pointer: None,
                last_rest: Vec::new(),
            }
        }

        /// The icons as they float, and the heights of the top edge.
        fn frame(&mut self, beat: &Beat) -> (Vec<Icon>, Vec<f32>) {
            let mut icons = beat.icons.clone();
            let rest = if beat.hill {
                envelope(&icons)
            } else {
                Vec::new()
            };
            if let Some(pointer) = beat.pointer {
                if let Some(last) = self.last_pointer {
                    self.liquid
                        .push(pointer - CAPSULE[0], pointer - last, 40.0, 3.0);
                }
                self.last_pointer = Some(pointer);
            }
            if beat.hill {
                if !self.last_rest.is_empty() {
                    for i in 0..=38 {
                        let x = i as f32 * 20.0;
                        let rise = (sample(&rest, x) - sample(&self.last_rest, x)) * FPS as f32;
                        self.liquid.impulse(x, 0.03 * rise, 14.0);
                    }
                }
                self.last_rest = rest.clone();
            }
            for &(x, strength) in &beat.splashes {
                self.liquid
                    .impulse(x - CAPSULE[0], SPLASH * strength, SPLASH_WIDTH);
            }
            for &(x, depth) in &beat.troughs {
                self.liquid.displace(x - CAPSULE[0], -depth, 28.0);
            }
            self.liquid.step(1.0 / FPS as f32);
            float_icons(&mut icons, &self.liquid, None);
            for icon in &mut icons {
                icon.lift = icon.lift.clamp(-4.0, OVERSHOOT);
            }
            let disturbance = edge(&self.liquid);
            let heights = if beat.hill {
                disturbance
                    .iter()
                    .enumerate()
                    .map(|(i, d)| {
                        let x = i as f32 / (PROFILE - 1) as f32 * (CAPSULE[2] - CAPSULE[0]);
                        sample(&rest, x) + d
                    })
                    .collect()
            } else {
                disturbance
            };
            (icons, heights)
        }
    }

    /// The liquid body driven by the same beats.
    struct Bodied {
        body: body::Body,
        params: body::BodyParams,
        last_pointer: Option<f32>,
        started: bool,
        frame: BodyFrame,
    }

    /// How much a node of the ring belongs to the top side: 1 on it, falling to 0 round the corners.
    fn top_share(node: &body::Node) -> f32 {
        (-node.ny).max(0.0)
    }

    impl Bodied {
        fn new(character: Character) -> Self {
            let capsule =
                body::Capsule::new(CAPSULE[2] - CAPSULE[0], CAPSULE[3] - CAPSULE[1], RADIUS);
            Self {
                body: body::Body::new(capsule, BODY_SPACING, BODY_MARGINS),
                params: body_params(character),
                last_pointer: None,
                started: false,
                frame: BodyFrame::new(),
            }
        }

        /// The icons as they float; the frame for the pass is in `self.frame`.
        fn frame(&mut self, beat: &Beat) -> Vec<Icon> {
            let mut icons = beat.icons.clone();
            let rest = if beat.hill {
                envelope(&icons)
            } else {
                vec![0.0; (CAPSULE[2] - CAPSULE[0]) as usize + 1]
            };
            let shape = |node: &body::Node| top_share(node) * sample(&rest, node.x);
            if self.started {
                self.body.set_rest(shape);
            } else {
                self.body.place_rest(shape);
                self.started = true;
            }
            // The icons are solid: over each, the top side may not dip below its top (plus the most
            // the liquid lifts it, and a pixel), rounded as the icon is. The bottom side stops at the
            // edge of the screen.
            let tops: Vec<(f32, f32, f32)> = icons
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != beat.transit)
                .map(|(_, icon)| {
                    let side = icon.size * icon.scale;
                    let top = icon.baseline - icon.lift - side;
                    (
                        icon.x - CAPSULE[0],
                        side,
                        CAPSULE[1] - top + BODY_LIFT_MAX + 1.0,
                    )
                })
                .collect();
            let blocked = |x: f32| -> f32 {
                tops.iter()
                    .map(|&(center, side, above)| {
                        let corner = 0.23 * side + BODY_LIFT_MAX;
                        let past = ((x - center).abs() - (side * 0.5 - corner)).max(0.0);
                        if past >= corner {
                            f32::MIN
                        } else {
                            above - corner + (corner * corner - past * past).sqrt()
                        }
                    })
                    .fold(f32::MIN, f32::max)
            };
            let rooms: Vec<(f32, f32)> = (0..self.body.nodes().len())
                .map(|i| self.body.room(i))
                .collect();
            self.body.set_limits(|i, node| {
                let (mut lo, mut hi) = rooms[i];
                if node.ny < -0.99 {
                    lo = lo.max(blocked(node.x));
                }
                if node.ny > 0.5 {
                    hi = hi.min(BOTTOM_ROOM);
                }
                (lo, hi.max(lo))
            });
            if let Some(pointer) = beat.pointer {
                if let Some(last) = self.last_pointer {
                    self.body
                        .push(pointer - CAPSULE[0], ROW_Y, pointer - last, 0.0, 40.0, 3.0);
                }
                self.last_pointer = Some(pointer);
            }
            for &(x, strength) in &beat.splashes {
                self.body.impulse(
                    x - CAPSULE[0],
                    0.0,
                    SPLASH * strength,
                    -FIELD_SPLASH * strength,
                    SPLASH_WIDTH,
                );
            }
            for &(x, depth) in &beat.troughs {
                self.body
                    .displace(x - CAPSULE[0], 0.0, -depth, -0.3 * depth, 28.0);
            }
            self.body.step(1.0 / FPS as f32, &self.params);
            for icon in &mut icons {
                let floating =
                    self.body
                        .float(icon.x - CAPSULE[0], ROW_Y, icon.size * icon.scale, MAX_TILT);
                icon.lift += (floating.lift * BODY_LIFT).clamp(-4.0, BODY_LIFT_MAX);
                icon.tilt -= floating.tilt;
            }
            self.frame.read(&mut self.body);
            icons
        }

        /// The top edge as heights across the capsule (`PROFILE` places), for the check that it
        /// does not cut an icon.
        fn top_heights(&self) -> Vec<f32> {
            let width = CAPSULE[2] - CAPSULE[0];
            let straight = width - 2.0 * RADIUS;
            (0..PROFILE)
                .map(|i| {
                    let x = i as f32 / (PROFILE - 1) as f32 * width;
                    self.body.outline_at((x - RADIUS).clamp(0.0, straight))
                })
                .collect()
        }

        /// The largest thickness, px, and the largest shift it gives what is seen, px.
        fn strength(&self) -> (f32, f32) {
            let (cols, rows, _, cell) = self.body.grid();
            let at = |c: usize, r: usize| self.frame.thickness[r * cols + c];
            let wet = self.body.wet();
            let mut most = (0.0f32, 0.0f32);
            for r in 1..rows - 1 {
                for c in 1..cols - 1 {
                    if !wet[r * cols + c] {
                        continue;
                    }
                    let g = [
                        (at(c + 1, r) - at(c - 1, r)) / (2.0 * cell),
                        (at(c, r + 1) - at(c, r - 1)) / (2.0 * cell),
                    ];
                    most.0 = most.0.max(at(c, r).abs());
                    most.1 = most.1.max(OPTICS[0] * g[0].hypot(g[1]));
                }
            }
            most
        }
    }

    /// Renders a script under a character, today's one-edge liquid and the body side by side in two
    /// sequences (`<scene>-<character>-edge`, `<scene>-<character>-body`). Returns a line of numbers.
    fn body_scene(rig: &mut Rig, out: &Path, script: Script, character: Character) -> String {
        let mut canvas = Canvas::new(TARGET.0, TARGET.1);
        let (mut edge_frames, mut body_frames) = (Vec::new(), Vec::new());
        let mut one_edge = OneEdge::new(character);
        let mut bodied = Bodied::new(character);
        let (mut flags, mut flags_body) = ([false; 2], [false; 2]);
        let (mut worst_edge, mut worst_body) = (f32::MIN, f32::MIN);
        let (mut thickest, mut shifted, mut deviation) = (0.0f32, 0.0f32, 0.0f32);
        let mut settled_at = None;
        for index in 0..script.frames() {
            let beat = script.beat(index, &mut flags);
            let (icons, heights) = one_edge.frame(&beat);
            worst_edge = worst_edge.max(violation(&icons, beat.transit, &heights));
            canvas.clear();
            canvas.icons(&icons);
            let look = Look {
                layering: true,
                lights_on_content: false,
                tint: tint(BODY_TINT),
                heights: Some(&heights),
                body: None,
            };
            edge_frames.push(rig.picture(&look, &canvas, false));

            let beat = script.beat(index, &mut flags_body);
            let icons = bodied.frame(&beat);
            worst_body = worst_body.max(violation(&icons, beat.transit, &bodied.top_heights()));
            let (thick, shift) = bodied.strength();
            thickest = thickest.max(thick);
            shifted = shifted.max(shift);
            for i in 0..bodied.body.nodes().len() {
                deviation = deviation.max(bodied.body.deviation(i).abs());
            }
            if !bodied.body.settled(0.05) {
                settled_at = Some(index + 1);
            }
            canvas.clear();
            canvas.icons(&icons);
            let look = Look {
                layering: true,
                lights_on_content: false,
                tint: tint(BODY_TINT),
                heights: None,
                body: Some(&bodied.frame),
            };
            body_frames.push(rig.picture(&look, &canvas, false));
        }
        let name = format!("{}-{}", script.name(), character.name);
        write_sequence(out, &format!("{name}-edge"), &edge_frames);
        write_sequence(out, &format!("{name}-body"), &body_frames);
        format!(
            "{name}: edge into icon {worst_edge:.2} px (one edge) / {worst_body:.2} px (body); \
             outline deviation up to {deviation:.1} px; thickness up to {thickest:.2} px, shift up \
             to {shifted:.1} px; body last moved (above 0.05) {}\n",
            match settled_at {
                Some(i) if i >= script.frames() => "until the end of the scene".to_owned(),
                Some(i) => format!("at {:.2} s", i as f32 / FPS as f32),
                None => "never".to_owned(),
            }
        )
    }

    /// How far out the outline of `body-walls` stands on every side, and how deep the trough it
    /// lies over is, px: what a popup that opens or whose content is scrolled reaches.
    const WALLS_REACH: f32 = 6.0;
    const WALLS_TROUGH: f32 = 12.0;

    /// `LOOF_GLASS_BENCH_SCENES=body-walls`: a still of a body whose outline stands out of
    /// its resting capsule on every side over a trough, with no content. `body-walls.png` is the
    /// glass: no streak of light or of shade may run along its walls. `body-walls-frame.png` is
    /// the same with the frame ([`Hill::outline`], what GPUI paints the background and the border
    /// along) drawn over it in magenta: it is the edge of the glass, round the corners too.
    fn body_walls(rig: &mut Rig, out: &Path) {
        let mut bodied = Bodied::new(WATER);
        // Everywhere at once: a gaussian far wider than the capsule. Not stepped, so that the
        // liquid is the one of the frame before, as when the outline moves within a frame.
        bodied.body.displace(
            0.5 * (CAPSULE[2] - CAPSULE[0]),
            0.5 * (CAPSULE[3] - CAPSULE[1]),
            WALLS_REACH,
            -WALLS_TROUGH,
            1e6,
        );
        bodied.frame.read(&mut bodied.body);
        let canvas = Canvas::new(TARGET.0, TARGET.1);
        let look = Look {
            layering: true,
            lights_on_content: false,
            tint: tint(BODY_TINT),
            heights: None,
            body: Some(&bodied.frame),
        };
        let mut picture = rig.picture(&look, &canvas, false);
        picture.write_png(&out.join("body-walls.png"));
        let hill = Hill {
            edge: rig.layout.edge,
            heights: Vec::new(),
            body: Some(BodyShape {
                ring: bodied.frame.ring.clone(),
                ..BodyShape::default()
            }),
        };
        let mut frame = Vec::new();
        hill.outline(rig.layout.capsule, [RADIUS; 4], &mut frame);
        for (x, y) in frame {
            if (0.0..TARGET.0 as f32).contains(&x) && (0.0..TARGET.1 as f32).contains(&y) {
                picture.set(x as u32, y as u32, [255, 0, 255, 255]);
            }
        }
        picture.write_png(&out.join("body-walls-frame.png"));
        println!("[glass-bench] body-walls: 2 pictures");
    }

    /// `LOOF_GLASS_BENCH_SCENES=body` (or `body-sweep`, `body-drop`, `body-remove`, `body-big`,
    /// `body-walls`): the liquid body against today's one-edge liquid, on the test pattern, in the
    /// three characters (or `LOOF_GLASS_BENCH_LIQUID` alone when it is set); then the still of its
    /// walls.
    fn body_scenes(out: &Path, wanted: &str) {
        let glass = glass_of_preset("vivid-glass");
        let mut rig = Rig::new(only_warp(), glass, BackdropKind::Pattern);
        if wanted
            .split(',')
            .any(|part| part == "body" || part == "body-walls")
        {
            body_walls(&mut rig, out);
        }
        let characters: Vec<Character> = if std::env::var("LOOF_GLASS_BENCH_LIQUID").is_ok() {
            vec![default_character()]
        } else {
            vec![WATER, HONEY, MERCURY]
        };
        let mut report = String::new();
        for script in [Script::Sweep, Script::Drop, Script::Remove, Script::Big] {
            if !wanted
                .split(',')
                .any(|part| part == "body" || part == script.name())
            {
                continue;
            }
            for &character in &characters {
                report.push_str(&body_scene(&mut rig, out, script, character));
            }
        }
        println!("{report}");
        std::fs::write(out.join("body-report.txt"), report).expect("body-report.txt");
    }

    /// The numbers of the body scenes without drawing them: the thickness and the shift stay
    /// readable but bounded, the outline never cuts an icon, the body comes to rest.
    #[test]
    fn the_body_scenes_stay_in_bounds() {
        for script in [Script::Sweep, Script::Drop, Script::Remove, Script::Big] {
            for character in [WATER, HONEY, MERCURY] {
                let mut bodied = Bodied::new(character);
                let mut flags = [false; 2];
                let (mut worst, mut thickest, mut shifted) = (f32::MIN, 0.0f32, 0.0f32);
                for index in 0..script.frames() {
                    let beat = script.beat(index, &mut flags);
                    let icons = bodied.frame(&beat);
                    worst = worst.max(violation(&icons, beat.transit, &bodied.top_heights()));
                    let (thick, shift) = bodied.strength();
                    thickest = thickest.max(thick);
                    shifted = shifted.max(shift);
                }
                println!(
                    "{} {}: edge into icon {worst:.2}, thickness {thickest:.2} px, shift {shifted:.1} px",
                    script.name(),
                    character.name
                );
                assert!(worst <= 0.5, "{script:?} {}: {worst}", character.name);
                assert!(shifted < 60.0, "{script:?} {}: {shifted}", character.name);
            }
        }
    }

    // ---- identity --------------------------------------------------------------------------

    /// A look without a body.
    fn plain_look(
        layering: bool,
        lights_on_content: bool,
        tint: [f32; 4],
        heights: Option<&[f32]>,
    ) -> Look<'_> {
        Look {
            layering,
            lights_on_content,
            tint,
            heights,
            body: None,
        }
    }

    /// 64-bit FNV-1a.
    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// Hashes of windows drawn with no body, the glass as it was, layered, with the one-edge liquid,
    /// on both backdrops and on the four edges: the same lines before and after the wave.
    pub(super) fn identity() {
        let glass = glass_of_preset("vivid-glass");
        let mut lines = String::new();
        let states = [
            (
                "rest",
                rest_centers()
                    .into_iter()
                    .enumerate()
                    .map(|(i, x)| Icon::at(i, x))
                    .collect::<Vec<_>>(),
            ),
            ("magnified", magnified_row(rest_centers()[3], SCALE)),
            (
                "magnified-edge",
                magnified_row(rest_centers()[ICONS - 1], SCALE),
            ),
        ];
        for kind in [BackdropKind::Wallpaper, BackdropKind::Pattern] {
            let mut rig = Rig::new(only_warp(), glass, kind);
            for (state, icons) in &states {
                let mut canvas = Canvas::new(TARGET.0, TARGET.1);
                canvas.icons(icons);
                let heights = resampled(&envelope(icons));
                for (label, layering, lights, liquid) in [
                    ("plain", false, false, false),
                    ("layered", true, false, false),
                    ("lights", true, true, false),
                    ("liquid", true, false, true),
                    ("liquid-under", false, false, true),
                ] {
                    let look = plain_look(
                        layering,
                        lights,
                        tint(0.5),
                        liquid.then_some(heights.as_slice()),
                    );
                    let bytes = rig.window(&look, layering.then_some(&canvas));
                    lines.push_str(&format!("{kind:?}-{state}-{label} {:016x}\n", fnv(&bytes)));
                }
            }
        }
        for edge in [
            HillEdge::Top,
            HillEdge::Bottom,
            HillEdge::Right,
            HillEdge::Left,
        ] {
            let layout = Layout::on(edge);
            let mut rig = Rig::laid(only_warp(), glass, BackdropKind::Wallpaper, layout);
            let (state, icons) = &states[1];
            let mut canvas = Canvas::new(TARGET.0, TARGET.1);
            canvas.icons(icons);
            let canvas = canvas.turned(edge);
            let heights = product_heights(icons);
            for over in [true, false] {
                let look = plain_look(over, false, tint(0.5), Some(heights.as_slice()));
                let bytes = rig.window(&look, over.then_some(&canvas));
                lines.push_str(&format!("{edge:?}-{state}-{over} {:016x}\n", fnv(&bytes)));
            }
        }
        println!("{lines}");
        if let Some(out) = std::env::var_os(OUT_ENV) {
            let out = PathBuf::from(out);
            std::fs::create_dir_all(&out).expect("output folder");
            let device = if only_warp() { "warp" } else { "default" };
            std::fs::write(out.join(format!("identity-{device}.txt")), &lines).expect("identity");
        }
    }

    // ---- cost ------------------------------------------------------------------------------

    /// Run: `cargo test --release -j 4 --locked -p loof-shell-native glass_bench::layering_cost -- --ignored --nocapture`
    ///
    /// What the content does at one depth in the glass.
    #[derive(Debug)]
    pub(super) struct DepthProbe {
        pub depth: f32,
        /// Mean and largest difference, over the levels of a channel, between the content as the
        /// glass shows it and as it was painted, inside the opaque squares.
        pub mean_difference: f32,
        pub max_difference: u8,
    }

    /// Checkerboards of 2 px cells in saturated colours, opaque, inside the capsule, drawn through a
    /// glass that bends as hard as it can (refraction, wide bevel, outer ring, full dispersion,
    /// magnify) with every light off, at several depths of the content.
    pub(super) fn depth_probe() -> Vec<DepthProbe> {
        let mut glass = GlassProbeSettings::DEFAULT;
        glass.refraction = 40.0;
        glass.lens.depth = 40.0;
        glass.lens.outer_ring = 6.0;
        glass.lens.dispersion = 1.0;
        glass.lens.magnify = 1.6;
        glass.lens.rim = 0.0;
        glass.lens.dark_edge = 0.0;
        glass.lens.inner_glow = 0.0;
        glass.lens.inner_shade = 0.0;
        let squares: [(u32, u32); 3] = [(400, 268), (600, 268), (800, 268)];
        const SIDE: u32 = 40;
        let mut canvas = Canvas::new(TARGET.0, TARGET.1);
        for (left, top) in squares {
            for y in top..top + SIDE {
                for x in left..left + SIDE {
                    let cell = ((x - left) / 2 + (y - top) / 2) % 2;
                    let (b, g, r) = if cell == 0 {
                        (20, 40, 235)
                    } else {
                        (230, 200, 10)
                    };
                    let at = ((y * TARGET.0 + x) * 4) as usize;
                    canvas.bytes[at..at + 4].copy_from_slice(&[b, g, r, 255]);
                }
            }
        }
        let look = Look {
            layering: true,
            lights_on_content: false,
            tint: [0.0; 4],
            heights: None,
            body: None,
        };
        let mut rig = Rig::new(true, glass, BackdropKind::Pattern);
        [0.0, 0.25, 0.5, 1.0]
            .into_iter()
            .map(|depth| {
                let window = rig.window_in(&look, Some(&canvas), depth, 0.0);
                let (mut total, mut count, mut worst) = (0u64, 0u64, 0u8);
                for (left, top) in squares {
                    for y in top..top + SIDE {
                        for x in left..left + SIDE {
                            let at = ((y * TARGET.0 + x) * 4) as usize;
                            for channel in 0..3 {
                                let difference =
                                    window[at + channel].abs_diff(canvas.bytes[at + channel]);
                                total += u64::from(difference);
                                worst = worst.max(difference);
                                count += 1;
                            }
                        }
                    }
                }
                DepthProbe {
                    depth,
                    mean_difference: total as f32 / count as f32,
                    max_difference: worst,
                }
            })
            .collect()
    }

    /// GPU time of one draw of the pass over the capsule region of a Dock-like window, medians, for
    /// the glass as it was, with the content layer, with the liquid edge, and with both.
    pub(super) fn cost() {
        let glass = glass_of_preset("vivid-glass");
        let mut rig = Rig::new(only_warp(), glass, default_backdrop());
        let icons = magnified_row(rest_centers()[3], SCALE);
        let mut canvas = Canvas::new(TARGET.0, TARGET.1);
        canvas.icons(&icons);
        let heights = resampled(&envelope(&icons));
        let context: ID3D11DeviceContext =
            unsafe { rig.gpu.device.GetImmediateContext() }.expect("immediate context");
        let query = |kind: D3D11_QUERY| -> ID3D11Query {
            let mut query = None;
            unsafe {
                rig.gpu
                    .device
                    .CreateQuery(
                        &D3D11_QUERY_DESC {
                            Query: kind,
                            MiscFlags: 0,
                        },
                        Some(&mut query),
                    )
                    .expect("query");
            }
            query.expect("query")
        };
        let disjoint = query(D3D11_QUERY_TIMESTAMP_DISJOINT);
        let (begin, end) = (query(D3D11_QUERY_TIMESTAMP), query(D3D11_QUERY_TIMESTAMP));
        let mut report = format!(
            "device: {}\nregion: capsule {:?} in {:?}\n",
            rig.gpu.name, CAPSULE, TARGET
        );
        // The CPU of the simulation, per frame of 60 Hz, in the middle of a sweep: today's
        // one-edge liquid against the body, and what the body's textures cost to fill.
        let median = |values: &mut Vec<f64>| {
            values.sort_by(f64::total_cmp);
            values[values.len() / 2]
        };
        let mut one_edge = OneEdge::new(WATER);
        let mut bodied = Bodied::new(WATER);
        let (mut flags, mut flags_body) = ([false; 2], [false; 2]);
        let (mut edge_us, mut body_us, mut fill_us) = (Vec::new(), Vec::new(), Vec::new());
        for index in 0..130 {
            let beat = Script::Sweep.beat(index % Script::Sweep.frames(), &mut flags);
            let started = std::time::Instant::now();
            std::hint::black_box(one_edge.frame(&beat));
            let edge_time = started.elapsed().as_secs_f64() * 1e6;
            let beat = Script::Sweep.beat(index % Script::Sweep.frames(), &mut flags_body);
            let started = std::time::Instant::now();
            std::hint::black_box(bodied.frame(&beat));
            let body_time = started.elapsed().as_secs_f64() * 1e6;
            let started = std::time::Instant::now();
            bodied.frame.read(&mut bodied.body);
            let fill_time = started.elapsed().as_secs_f64() * 1e6;
            if index >= 30 {
                edge_us.push(edge_time);
                body_us.push(body_time);
                fill_us.push(fill_time);
            }
        }
        report.push_str(&format!(
            "simulation, water, a frame of a sweep (CPU, median of {}): one edge {:.0} us (with its \
             envelope and floating), body {:.0} us (the same plus ring, thickness and texture \
             fill), of which the texture fill {:.0} us; inner steps per substep {}\n",
            edge_us.len(),
            median(&mut edge_us),
            median(&mut body_us),
            median(&mut fill_us),
            bodied.body.inner_steps(&bodied.params),
        ));
        report.push_str(&format!(
            "uploads per frame: one edge {} B (1D, {} texels); body {} B (ring {} texels + \
             thickness {}x{} cells)\n",
            PROFILE * 4,
            PROFILE,
            (bodied.frame.ring.len() + bodied.frame.thickness.len()) * 4,
            bodied.frame.ring.len(),
            bodied.frame.grid.0,
            bodied.frame.grid.1,
        ));
        let frame = std::mem::replace(&mut bodied.frame, BodyFrame::new());
        for (label, layering, liquid, body) in [
            ("as it was (coverage by the shader)", false, false, false),
            ("layering", true, false, false),
            ("liquid edge", false, true, false),
            ("layering + liquid edge", true, true, false),
            ("body (ring + thickness)", false, false, true),
            ("layering + body", true, false, true),
        ] {
            let look = Look {
                layering,
                lights_on_content: false,
                tint: tint(0.5),
                heights: liquid.then_some(heights.as_slice()),
                body: body.then_some(&frame),
            };
            let coverage_only = true;
            let _ = coverage_only;
            let mut gpu_us = Vec::new();
            let mut cpu_us = Vec::new();
            for index in 0..130 {
                unsafe {
                    context.Begin(&disjoint);
                    context.End(&begin);
                }
                let started = std::time::Instant::now();
                rig.draw(&look, Some(&canvas));
                cpu_us.push(started.elapsed().as_secs_f64() * 1e6);
                unsafe {
                    context.End(&end);
                    context.End(&disjoint);
                }
                let mut times = [0u64; 2];
                for (stamp, time) in [&begin, &end].into_iter().zip(&mut times) {
                    while *time == 0 {
                        unsafe {
                            context
                                .GetData(
                                    stamp,
                                    Some(std::ptr::from_mut(time).cast()),
                                    std::mem::size_of::<u64>() as u32,
                                    0,
                                )
                                .expect("timestamp");
                        }
                    }
                }
                let mut timing = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
                while timing.Frequency == 0 {
                    unsafe {
                        context
                            .GetData(
                                &disjoint,
                                Some(std::ptr::from_mut(&mut timing).cast()),
                                std::mem::size_of::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>() as u32,
                                0,
                            )
                            .expect("disjoint");
                    }
                }
                if index >= 30 && !timing.Disjoint.as_bool() {
                    gpu_us.push(
                        times[1].saturating_sub(times[0]) as f64 * 1e6 / timing.Frequency as f64,
                    );
                }
            }
            report.push_str(&format!(
                "{label}: GPU median {:.0} us over {} draws, CPU of the call median {:.0} us\n",
                median(&mut gpu_us),
                gpu_us.len(),
                median(&mut cpu_us)
            ));
        }
        println!("{report}");
        if let Some(out) = std::env::var_os(OUT_ENV) {
            let out = PathBuf::from(out);
            std::fs::create_dir_all(&out).expect("output folder");
            let device = if only_warp() { "warp" } else { "default" };
            std::fs::write(out.join(format!("layering-cost-{device}.txt")), &report)
                .expect("layering-cost.txt");
        }
    }

    /// The real liquid settles on its rest and an impulse rings.
    #[test]
    fn the_liquid_settles_on_its_rest_and_rings_after_an_impulse() {
        let mut liquid = Liquid::new(fluid::SurfaceParams::WATER);
        liquid.set_rest(&|x| {
            if (300.0..460.0).contains(&x) {
                20.0
            } else {
                0.0
            }
        });
        for _ in 0..360 {
            liquid.step(1.0 / 60.0);
        }
        assert!(
            (liquid.height(380.0) - 20.0).abs() < 1.0,
            "{}",
            liquid.height(380.0)
        );
        assert!(liquid.height(100.0).abs() < 0.5);
        liquid.set_rest(&|_| 0.0);
        liquid.impulse(380.0, 200.0, 20.0);
        let mut peak = 0.0f32;
        for _ in 0..30 {
            liquid.step(1.0 / 60.0);
            peak = peak.max(liquid.height(380.0).abs());
        }
        assert!(peak > 1.0, "{peak}");
    }

    #[test]
    fn a_drop_makes_a_crest_of_a_readable_size_and_ripples_on_water() {
        let mut liquid = Liquid::new(fluid::SurfaceParams::WATER);
        liquid.set_rest(&|_| 0.0);
        liquid.impulse(380.0, SPLASH, SPLASH_WIDTH);
        let (mut crest, mut trough, mut swings) = (0.0f32, 0.0f32, 0);
        let mut sign = 0.0f32;
        for _ in 0..240 {
            liquid.step(1.0 / 60.0);
            let h = liquid.height(380.0);
            crest = crest.max(h);
            trough = trough.min(h);
            if h.abs() > 0.25 {
                if sign != 0.0 && h.signum() != sign {
                    swings += 1;
                }
                sign = h.signum();
            }
        }
        println!("splash: crest {crest:.1} px, trough {trough:.1} px, {swings} swings");
        assert!((10.0..=16.0).contains(&crest), "{crest}");
        assert!((3..=5).contains(&swings), "{swings}");
    }

    #[test]
    fn the_envelope_hugs_the_icons_and_is_zero_at_rest() {
        let rest: Vec<Icon> = rest_centers()
            .into_iter()
            .enumerate()
            .map(|(i, x)| Icon::at(i, x))
            .collect();
        assert!(envelope(&rest).iter().all(|h| h.abs() < 1e-3));
        let icons = magnified_row(rest_centers()[4], SCALE);
        let env = envelope(&icons);
        let peak = env.iter().copied().fold(0.0f32, f32::max);
        // The grown icon stands 56 px above its resting top.
        assert!(
            (30.0..=ICON_SIZE * (SCALE - 1.0) + 36.0).contains(&peak),
            "{peak}"
        );
        assert!(violation(&icons, None, &env) <= 0.05);
    }

    #[test]
    fn the_wallpaper_has_detail_and_stays_dark() {
        let picture = wallpaper(640, 360);
        let mut sum = 0.0f64;
        let mut bright = 0;
        for y in 0..360 {
            for x in 0..640 {
                let c = picture.at(x, y);
                let luma = 0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64;
                sum += luma;
                bright += (luma > 200.0) as usize;
            }
        }
        let mean = sum / (640.0 * 360.0);
        assert!(mean < 110.0, "{mean}");
        assert!(bright > 50, "{bright}");
    }

    #[test]
    fn the_row_is_centered_and_the_magnification_follows_the_product() {
        let rest = rest_centers();
        assert!((rest[0] + rest[ICONS - 1] - 2.0 * ROW_CENTER).abs() < 1e-3);
        assert!((magnification(0.0, SCALE) - SCALE).abs() < 1e-6);
        assert_eq!(magnification(RANGE, SCALE), 1.0);
        let row = magnified_row(rest[4], SCALE);
        assert!(((row[0].x + row[ICONS - 1].x) * 0.5 - ROW_CENTER).abs() < 1e-3);
        let fits = row[ICONS - 1].x + row[ICONS - 1].size * 0.5 < CAPSULE[2];
        assert!(fits);
    }
}

#[test]
#[ignore = "writes pictures: needs LOOF_GLASS_BENCH_OUT"]
fn render_layering() {
    layering::render_all();
}

#[test]
#[ignore = "timing: run on the device to measure"]
fn layering_cost() {
    layering::cost();
}

/// The depth of the content in the glass: at 0 the icons and the text stay where GPUI painted
/// them, whatever the glass bends; at 1 they bend as the backdrop does.
#[cfg(test)]
mod content_depth {
    use super::layering::depth_probe;

    #[test]
    fn the_content_at_depth_zero_is_where_it_was_painted() {
        let numbers = depth_probe();
        println!("[content-depth] mean difference by depth: {numbers:?}");
        let (zero, rest) = numbers.split_first().expect("depths");
        assert!(
            zero.max_difference <= 1,
            "depth 0: the content moved ({} levels at most)",
            zero.max_difference
        );
        assert!(zero.mean_difference < 0.01, "depth 0: {zero:?}");
        // A 2 px checkerboard is scrambled by any shift, so the difference saturates: what is
        // asked is that every depth above 0 moves the content, not that it grows evenly.
        for probe in rest {
            assert!(
                probe.mean_difference > 20.0,
                "depth {} must bend the content, or the probe proves nothing: {numbers:?}",
                probe.depth
            );
        }
    }
}

/// Run: `cargo test --release -j 4 --locked -p loof-shell-native glass_bench::body_identity -- --ignored --nocapture`
/// on two checkouts: the lines must be the same (the glass without a body is unchanged).
#[test]
#[ignore = "draws: compare the lines between two checkouts"]
fn body_identity() {
    layering::identity();
}
