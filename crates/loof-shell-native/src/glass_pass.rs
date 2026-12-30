//! The shader pass that draws Custom Glass.
//!
//! The capture is kept as a texture with its mip chain, and one pixel shader draws the glass of a
//! whole window into a texture of ours, which the Direct2D path then lays on the Composition
//! surface. Shape, position, blur and every setting of the glass are shader constants: nothing is
//! rebuilt when they change.
//!
//! The blur reads the mip chain through a cubic B-spline filter, between two levels, so its radius
//! is continuous. The lens follows the signed distance to the outline: near it, what is read moves
//! inwards along the normal, on the profile of a quarter-circle bevel, a little further for red than
//! for blue. Both come from the approach of the `rust-glass` crate (MIT or Apache-2.0).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::{HANDLE, RECT};

use crate::material_geometry::HillEdge;
use crate::material_surface::{GlassProbeSettings, MotionPattern, MotionPatterns, MotionTarget};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1, ID2D1DeviceContext,
    ID2D1Multithread,
};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SHADER_MACRO, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
    D3D11_RASTERIZER_DESC, D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SAMPLER_DESC,
    D3D11_TEXTURE_ADDRESS_BORDER, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_MIRROR,
    D3D11_TEXTURE1D_DESC, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11Buffer,
    ID3D11DepthStencilView, ID3D11Device, ID3D11Device1, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture1D, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{IDXGIKeyedMutex, IDXGISurface};
use windows::core::{Interface, PCSTR, s};

/// A draw of the pass failed: the regions are only blurred for the rest of the session.
static FAILED: AtomicBool = AtomicBool::new(false);

/// A shared content could not be read: said once.
static SHARED_FAILED: AtomicBool = AtomicBool::new(false);

/// Leaves the glass to a plain blur after a failure of the pass.
pub fn give_up(error: &windows::core::Error) {
    if !FAILED.swap(true, Ordering::Relaxed) {
        eprintln!("[loof-native] glass pass given up, Custom Glass is only blurred ({error})");
    }
}

/// Has the pass drawn without failing so far?
pub fn working() -> bool {
    !FAILED.load(Ordering::Relaxed)
}

/// The shader of the pass. `build.rs` compiles it with the shell; the source stays here
/// for a build that could not, which compiles it on the first frame instead.
const SHADER: &str = include_str!("glass_pass.hlsl");

/// Constants of the pass, as the shader lays them out (16-byte rows).
#[repr(C)]
#[derive(Clone, Copy)]
struct Constants {
    origin: [f32; 2],
    backdrop_size: [f32; 2],
    shape: [f32; 4],
    radii: [f32; 4],
    lod: f32,
    refraction: f32,
    depth: f32,
    outer_ring: f32,
    dispersion: f32,
    magnify: f32,
    saturation: f32,
    light_floor: f32,
    rim: f32,
    rim_width: f32,
    dark_edge: f32,
    light_spill: f32,
    inner_glow: f32,
    inner_shade: f32,
    neon_softness: f32,
    neon_separation: f32,
    curve: f32,
    thickness: f32,
    /// x: the highest mip level of the capture, which the frost of Windy blurs up to; y: unused.
    mips: [f32; 2],
    neon_primary: [f32; 4],
    neon_secondary: [f32; 4],
    neon_move_primary: [f32; 4],
    neon_move_secondary: [f32; 4],
    motion_primary: [f32; 4],
    motion_secondary: [f32; 4],
    motion_move_primary: [f32; 4],
    motion_move_secondary: [f32; 4],
    /// Layering and liquid edge; all zero draws the glass as it was.
    tint_color: [f32; 4],
    layer_mode: [f32; 4],
    liquid_mode: [f32; 4],
    /// Share of saturation and light floor put on the content.
    content_mode: [f32; 4],
    /// The strip warp of a popup; all zero draws the region in place.
    warp_frame: [f32; 4],
    warp_rect: [f32; 4],
    warp_state: [f32; 4],
    warp_origin: [f32; 4],
    warp_profile: [[f32; 4]; 4],
    warp_inverse: [[f32; 4]; 3],
    warp_pivot: [f32; 4],
    warp_wave: [f32; 4],
    warp_fold: [f32; 4],
    /// Windy; all zero, no wind.
    wind: [f32; 4],
    wind_flow: [f32; 4],
    wind_frame: [f32; 4],
    wind_grid: [[f32; 4]; 7],
    /// The Rain and the Lightning of Weather ([`loof_style::weather`]); all zero, none.
    weather: [f32; 4],
    weather_frame: [f32; 4],
    weather_light: [f32; 4],
    weather_desk: [f32; 4],
    weather_drop: [f32; 4],
    weather_wind: [[f32; 4]; 8],
    /// The liquid body: read by the variant of the shader that has it only.
    body_ring: [f32; 4],
    body_field: [f32; 4],
    body_optics: [f32; 4],
}

/// A value in 0..1 that changes with each whole `step`, the same for the same step and `salt`.
fn chance(step: f32, salt: f32) -> f32 {
    ((step * 12.9898 + salt * 78.233).sin() * 43_758.547).rem_euclid(1.0)
}

/// How bright a layer of the Chromatic motion is at `phase`, 1 being its own strength: the
/// patterns that crackle, falter or strike do it with the light as much as with the place.
/// `frequency` (0 to 1) says how often they do, `intensity` how far the light departs from 1.
fn motion_gain(pattern: MotionPattern, phase: f32, frequency: f32, intensity: f32) -> f32 {
    let gain = match pattern {
        // A cathode screen: the picture holds, its light crackles a little.
        MotionPattern::Zap => 0.8 + 0.2 * chance((phase * 14.0).floor(), 3.0),
        // A neon that fails: steady, then a moment of misfires.
        MotionPattern::Flicker => {
            if chance((phase * 0.8).floor(), 1.0) > 1.0 - 0.9 * frequency {
                if chance((phase * 20.0).floor(), 2.0) > 0.45 {
                    1.0
                } else {
                    0.12
                }
            } else {
                0.94 + 0.06 * (phase * 9.0).sin()
            }
        }
        // Calm, then a strike that flashes and dies away.
        MotionPattern::Lightning => match strike(phase, frequency) {
            Some((fading, power)) => 0.6 + 1.6 * fading * power,
            None => 0.55,
        },
        _ => 1.0,
    };
    (1.0 + (gain - 1.0) * intensity).max(0.0)
}

/// A lightning strike at `phase`: what is left of it, from 1 as it hits to 0 as it ends, and its
/// power; `None` between two strikes. No two strikes are alike: each draws its own length and
/// power, and wavers as it fades, the way a flash strikes again along its channel.
fn strike(phase: f32, frequency: f32) -> Option<(f32, f32)> {
    let beat = phase * 0.45;
    let (seed, within) = (beat.floor(), beat.rem_euclid(1.0));
    if chance(seed, 4.0) <= 1.0 - 0.8 * frequency {
        return None;
    }
    let length = 0.12 + 0.45 * chance(seed, 10.0);
    let power = 0.4 + 1.3 * chance(seed, 11.0);
    (within < length).then(|| {
        let waver = 0.55 + 0.45 * chance((phase * 9.0).floor(), 12.0);
        ((1.0 - within / length) * waver, power)
    })
}

/// Slide, in pixels, and zoom of a layer of the Chromatic motion at `phase`. `channel` is -1 for
/// the first color and 1 for the second: they move against each other.
fn motion_move(
    pattern: MotionPattern,
    phase: f32,
    glass: &GlassProbeSettings,
    scale: f32,
    channel: f32,
) -> [f32; 3] {
    let amount = glass.motion_amount * channel;
    let (frequency, intensity) = (glass.motion_frequency, glass.motion_intensity);
    let (dx, dy, pulse) = match pattern {
        MotionPattern::Drift => (phase.sin() * amount, phase.sin() * amount * 0.18, 0.0),
        MotionPattern::Orbit => (
            phase.sin() * amount,
            (phase * 0.73).cos() * amount * 0.67,
            0.0,
        ),
        MotionPattern::Flow => (
            (phase.sin() + (phase * 0.37 + channel).sin() * 0.55) * amount * 0.7,
            ((phase * 0.61).cos() + (phase * 0.23 - channel).sin() * 0.6) * amount * 0.62,
            (phase * 0.29 + channel).sin() * 0.025,
        ),
        MotionPattern::Random => (
            ((phase * 1.17 + channel).sin() * 0.56 + (phase * 2.71).sin() * 0.29) * amount,
            ((phase * 0.83 - channel).cos() * 0.61 + (phase * 1.93).sin() * 0.24) * amount,
            0.0,
        ),
        // Small jolts, mostly sideways, with a stronger burst now and then: the grain of a
        // cathode screen, not a jump across the glass.
        MotionPattern::Zap => {
            let step = (phase * 14.0).floor();
            let burst = if chance((phase * 3.0).floor(), 5.0) > 1.0 - 0.5 * frequency {
                1.0
            } else {
                0.3
            };
            (
                (chance(step, 6.0 + channel) * 2.0 - 1.0) * amount * 0.3 * burst * intensity,
                (chance(step, 7.0 + channel) * 2.0 - 1.0) * amount * 0.06 * burst * intensity,
                0.0,
            )
        }
        // The light fails, the place does not.
        MotionPattern::Flicker => (0.0, 0.0, 0.0),
        // Still, then thrown about in jagged steps while a strike lasts.
        MotionPattern::Lightning => match strike(phase, frequency) {
            Some((fading, power)) => {
                let step = (phase * 22.0).floor();
                let throw = fading * power * intensity;
                (
                    (chance(step, 8.0 + channel) * 2.0 - 1.0) * amount * 2.2 * throw,
                    (chance(step, 9.0 + channel) * 2.0 - 1.0) * amount * 1.4 * throw,
                    0.04 * throw,
                )
            }
            None => (phase.sin() * amount * 0.05, 0.0, 0.0),
        },
        MotionPattern::Depth => (
            phase.sin() * amount * 0.22,
            (phase * 0.67).cos() * amount * 0.16,
            phase.sin() * 0.055,
        ),
    };
    [dx, dy, (1.0 + scale * 0.6 + pulse).max(0.25)]
}

/// How far a pattern can slide a layer, in pixels, sideways and up or down: the largest `dx` and
/// `dy` that [`motion_move`] gives it for any phase, with the amount and intensity of `glass`.
fn motion_reach(pattern: MotionPattern, glass: &GlassProbeSettings) -> [f32; 2] {
    let amount = glass.motion_amount.abs();
    // Zap and Lightning throw harder with the intensity; a strike's power reaches 1.7.
    let intensity = glass.motion_intensity.max(0.0);
    let (x, y) = match pattern {
        MotionPattern::Drift => (1.0, 0.18),
        MotionPattern::Orbit => (1.0, 0.67),
        MotionPattern::Flow => (1.55 * 0.7, 1.6 * 0.62),
        MotionPattern::Random => (0.56 + 0.29, 0.61 + 0.24),
        MotionPattern::Zap => (0.3 * intensity, 0.06 * intensity),
        MotionPattern::Flicker => (0.0, 0.0),
        MotionPattern::Lightning => ((2.2 * 1.7 * intensity).max(0.05), 1.4 * 1.7 * intensity),
        MotionPattern::Depth => (0.22, 0.16),
    };
    [x * amount, y * amount]
}

/// `value` drawn smoothly back within `reach` on either side: unchanged near rest (its slope is 1
/// at 0), it nears `reach` without ever passing it.
fn within(value: f32, reach: f32) -> f32 {
    if reach > 0.0 {
        reach * (value / reach).tanh()
    } else {
        0.0
    }
}

/// Slide and zoom of a layer that follows several patterns at once. The slides add up, the
/// zooms multiply around the layer's own zoom: each pattern's pulse scales the zoom it shares
/// with the others. The sum is then drawn back within the reach of the farthest-reaching pattern
/// of the set, per axis: whatever the set, the wash travels no further than that pattern alone
/// can, so it stays in the glass as each single pattern does. A single pattern is
/// [`motion_move`] itself, to the bit.
fn motion_move_set(
    patterns: MotionPatterns,
    phase: f32,
    glass: &GlassProbeSettings,
    scale: f32,
    channel: f32,
) -> [f32; 3] {
    let own = (1.0 + scale * 0.6).max(0.25);
    let mut each = patterns.iter();
    let Some(first) = each.next() else {
        return [0.0, 0.0, own];
    };
    let mut moved = motion_move(first, phase, glass, scale, channel);
    if patterns.len() == 1 {
        return moved;
    }
    for pattern in each {
        let [dx, dy, zoom] = motion_move(pattern, phase, glass, scale, channel);
        moved[0] += dx;
        moved[1] += dy;
        moved[2] *= zoom / own;
    }
    let reach = patterns
        .iter()
        .map(|pattern| motion_reach(pattern, glass))
        .fold([0.0f32; 2], |[x, y], [rx, ry]| [x.max(rx), y.max(ry)]);
    [
        within(moved[0], reach[0]),
        within(moved[1], reach[1]),
        moved[2].max(0.25),
    ]
}

/// The light of a layer that follows several patterns at once: their gains multiply. A single
/// pattern is [`motion_gain`] itself.
pub(crate) fn motion_gain_set(
    patterns: MotionPatterns,
    phase: f32,
    frequency: f32,
    intensity: f32,
) -> f32 {
    patterns
        .iter()
        .map(|pattern| motion_gain(pattern, phase, frequency, intensity))
        .reduce(|light, gain| light * gain)
        .unwrap_or(1.0)
}

/// The constants of Neon contours and Chromatic motion at `phase`, for a chain of `levels` mips.
fn stages(glass: &GlassProbeSettings, phase: f32, levels: u32) -> Stages {
    let still = [0.0, 0.0, 1.0];
    let on_background = matches!(
        glass.motion_target,
        MotionTarget::Background | MotionTarget::Both
    );
    let on_neon = matches!(glass.motion_target, MotionTarget::Neon | MotionTarget::Both);
    let slide = |scale: f32, channel: f32| {
        motion_move_set(glass.motion_patterns, phase, glass, scale, channel)
    };
    let with = |[x, y, z]: [f32; 3], w: f32| [x, y, z, w];
    let gain = if glass.motion_enabled {
        motion_gain_set(
            glass.motion_patterns,
            phase,
            glass.motion_frequency,
            glass.motion_intensity,
        )
    } else {
        1.0
    };
    let neon = if glass.neon {
        glass.neon_intensity * if on_neon { gain } else { 1.0 }
    } else {
        0.0
    };
    let (first, second) = if glass.motion_enabled && on_neon {
        (slide(0.0, -1.0), slide(0.0, 1.0))
    } else {
        (still, still)
    };
    let wash = glass.motion_enabled && on_background && glass.motion_mix > 0.0;
    let wash_level = blur_level(2.0 + glass.motion_fluidity * 78.0, levels);
    Stages {
        wind: WindConstants::CALM,
        weather: loof_style::weather::WeatherConstants::default(),
        desk: [0.0; 4],
        weather_wind: [[0.0; 4]; 8],
        top_level: levels.saturating_sub(1) as f32,
        neon_softness: glass.neon_softness,
        neon_separation: glass.neon_separation,
        neon_primary: with(glass.neon_primary, neon),
        neon_secondary: with(glass.neon_secondary, 0.0),
        neon_move_primary: with(first, glass.neon_sensitivity * 2.0),
        neon_move_secondary: with(second, 0.0),
        motion_primary: with(
            glass.motion_primary,
            if wash {
                (glass.motion_mix * gain).min(1.0)
            } else {
                0.0
            },
        ),
        motion_secondary: with(glass.motion_secondary, glass.motion_image_preservation),
        // The shader reads the moves of the wash only while it shows: without it, nothing is
        // computed for them.
        motion_move_primary: with(
            if wash {
                slide(glass.motion_scale, -1.0)
            } else {
                still
            },
            wash_level,
        ),
        motion_move_secondary: with(
            if wash {
                slide(glass.motion_scale, 1.0)
            } else {
                still
            },
            wash_level,
        ),
    }
}

struct Stages {
    /// The wind as the shader reads it.
    wind: WindConstants,
    /// The Rain and the Lightning of Weather, as the shader reads them; the whole desktop the
    /// bolt is drawn across; the wind over the window that pushes the drops.
    weather: loof_style::weather::WeatherConstants,
    desk: [f32; 4],
    weather_wind: [[f32; 4]; 8],
    /// The highest mip level of the capture.
    top_level: f32,
    neon_softness: f32,
    neon_separation: f32,
    neon_primary: [f32; 4],
    neon_secondary: [f32; 4],
    neon_move_primary: [f32; 4],
    neon_move_secondary: [f32; 4],
    motion_primary: [f32; 4],
    motion_secondary: [f32; 4],
    motion_move_primary: [f32; 4],
    motion_move_secondary: [f32; 4],
}

/// Standard deviation of the picture a mip level gives through the cubic filter, in pixels of the
/// capture, for level 0: the filter alone. Each level doubles it, the box of the mip chain adding
/// its own share from level 1 on.
const LEVEL_0_DEVIATION: f32 = 0.577;
const LEVEL_DEVIATION: f32 = 0.645;

/// The mip level whose picture has the standard deviation of a Gaussian blur of `deviation`
/// pixels; below 0, no blur at all.
pub fn blur_level(deviation: f32, levels: u32) -> f32 {
    if deviation.is_nan() || deviation <= 0.3 {
        return -1.0;
    }
    if deviation <= LEVEL_0_DEVIATION {
        return 0.0;
    }
    let top = levels.saturating_sub(1) as f32;
    // Between level 0 and level 1 the deviation is not a power of two apart: go straight.
    let first = 2.0 * LEVEL_DEVIATION;
    if deviation < first {
        return ((deviation - LEVEL_0_DEVIATION) / (first - LEVEL_0_DEVIATION)).min(top);
    }
    (deviation / LEVEL_DEVIATION).log2().min(top)
}

/// How long the pass waits for the producer of a shared content to be done with its copy, ms.
const SHARED_WAIT_MS: u32 = 4;

/// The content drawn under the glass: premultiplied BGRA, the size of the target.
struct Content {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
}

/// The height of the liquid top edge along x: one `R32_FLOAT` texel per sample.
struct Profile {
    texture: ID3D11Texture1D,
    view: ID3D11ShaderResourceView,
    len: u32,
}

/// The thickness of the liquid body: one `R32_FLOAT` texel per cell.
struct Thickness {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
}

struct Backdrop {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
    levels: u32,
}

struct Target {
    texture: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
    bitmap: ID2D1Bitmap1,
    width: u32,
    height: u32,
    /// Direct2D reads its alpha (the shader writes the coverage of the outline); false ignores it.
    premultiplied: bool,
}

/// The content of a surface another device drew, opened on this pass's device: a texture
/// shared by an NT handle with a keyed mutex.
struct Shared {
    serial: u64,
    texture: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
    /// The frame of the producer last copied into the pass's own content texture.
    frame: u64,
}

/// What a surface that draws on another device shares with the pass: its newest frame as a
/// texture with a keyed mutex. `serial` changes with the texture (a resize makes a new one),
/// `frame` with each image copied into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedContent {
    /// The NT handle of the shared texture, valid in this process.
    pub handle: isize,
    pub serial: u64,
    pub frame: u64,
}

/// How the pass fared with a shared content so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SharedStats {
    /// Images copied from the shared texture.
    pub copied: u64,
    /// Images left behind because the producer held the texture past the wait.
    pub busy: u64,
}

/// The pass of one material surface: its copy of the capture and the texture it draws into.
pub struct GlassPass {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// Direct2D shares this device from several threads: its lock also guards our own calls.
    lock: ID2D1Multithread,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    /// Transparent outside the picture: for the content.
    border: ID3D11SamplerState,
    raster: ID3D11RasterizerState,
    constants: ID3D11Buffer,
    backdrop: Option<Backdrop>,
    target: Option<Target>,
    content: Option<Content>,
    shared: Option<Shared>,
    pub(crate) shared_stats: SharedStats,
    /// The last draw was asked for a shared content it could not open: the glass, which stands over
    /// the window it draws for, must not cover what it cannot show.
    pub(crate) content_missing: bool,
    /// Where the content starts in the target when no warp says it, px: a stage kept around a
    /// surface in place, whose shapes are given in the target.
    pub(crate) content_shift: [f32; 2],
    profile: Option<Profile>,
    /// The variant of the pixel shader with the liquid body, made at its first draw.
    pixel_body: Option<ID3D11PixelShader>,
    /// The ring of the body: one `R32_FLOAT` texel per node.
    ring: Option<Profile>,
    /// The thickness of the body: one `R32_FLOAT` texel per cell.
    thickness: Option<Thickness>,
    /// The rings and thicknesses of the bodies of the other regions, by region from the
    /// second: a Bar's islands or zones.
    more_rings: Vec<Option<Profile>>,
    more_thicknesses: Vec<Option<Thickness>>,
    /// Since when the Chromatic motion of this surface runs.
    started: Instant,
}

struct Locked<'a>(&'a ID2D1Multithread);

impl<'a> Locked<'a> {
    fn enter(lock: &'a ID2D1Multithread) -> Self {
        unsafe { lock.Enter() };
        Self(lock)
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        unsafe { self.0.Leave() };
    }
}

/// Compiles an entry of the shader; `body` selects the variant with the liquid body, whose
/// code the plain variant does not contain at all.
fn compile(entry: PCSTR, target: PCSTR, body: bool) -> windows::core::Result<Vec<u8>> {
    let defines = [
        D3D_SHADER_MACRO {
            Name: s!("BODY"),
            Definition: if body { s!("1") } else { s!("0") },
        },
        D3D_SHADER_MACRO::default(),
    ];
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let began = Instant::now();
    let compiled = unsafe {
        D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            PCSTR::null(),
            Some(defines.as_ptr()),
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(error) = compiled {
        if let Some(errors) = errors {
            let text = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            eprintln!(
                "[loof-native] glass pass shader rejected: {}",
                String::from_utf8_lossy(text)
            );
        }
        return Err(error);
    }
    // Without `glass_precompiled`, the first frame of every surface waits for it.
    eprintln!(
        "[loof-native] glass pass shader {} (body {body}) compiled at run time in {} ms",
        unsafe { entry.display() },
        began.elapsed().as_millis()
    );
    let code = code.expect("D3DCompile succeeded without code");
    Ok(unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    }
    .to_vec())
}

/// The compiled entries of the shader, shared by every pass of the process: compiling one takes
/// far longer than a frame, and each surface has its own pass.
struct Bytecode {
    vertex: OnceLock<windows::core::Result<Vec<u8>>>,
    pixel: OnceLock<windows::core::Result<Vec<u8>>>,
    pixel_body: OnceLock<windows::core::Result<Vec<u8>>>,
}

static BYTECODE: Bytecode = Bytecode {
    vertex: OnceLock::new(),
    pixel: OnceLock::new(),
    pixel_body: OnceLock::new(),
};

/// An entry of the shader.
#[derive(Clone, Copy)]
enum Entry {
    Vertex,
    Pixel,
    PixelBody,
}

/// The entry as `build.rs` compiled it with the shell: nothing left to compile at run time.
#[cfg(glass_precompiled)]
fn embedded(entry: Entry) -> Option<&'static [u8]> {
    Some(match entry {
        Entry::Vertex => include_bytes!(concat!(env!("OUT_DIR"), "/glass_vs.cso")),
        Entry::Pixel => include_bytes!(concat!(env!("OUT_DIR"), "/glass_ps.cso")),
        Entry::PixelBody => include_bytes!(concat!(env!("OUT_DIR"), "/glass_ps_body.cso")),
    })
}

/// A build that could not compile the shader (`build.rs`) compiles it at run time.
#[cfg(not(glass_precompiled))]
fn embedded(_: Entry) -> Option<&'static [u8]> {
    None
}

impl Bytecode {
    fn vertex(&self) -> windows::core::Result<&[u8]> {
        Self::read(&self.vertex, Entry::Vertex, || {
            compile(s!("vs"), s!("vs_4_0"), false)
        })
    }

    fn pixel(&self) -> windows::core::Result<&[u8]> {
        Self::read(&self.pixel, Entry::Pixel, || {
            compile(s!("ps"), s!("ps_4_0"), false)
        })
    }

    /// The variant with the liquid body. Whoever asks while [`Self::warm_body`] compiles it waits
    /// for that one compilation.
    fn pixel_body(&self) -> windows::core::Result<&[u8]> {
        Self::read(&self.pixel_body, Entry::PixelBody, || {
            compile(s!("ps"), s!("ps_4_0"), true)
        })
    }

    fn read(
        slot: &OnceLock<windows::core::Result<Vec<u8>>>,
        entry: Entry,
        compile: impl FnOnce() -> windows::core::Result<Vec<u8>>,
    ) -> windows::core::Result<&[u8]> {
        if let Some(code) = embedded(entry) {
            return Ok(code);
        }
        slot.get_or_init(compile)
            .as_ref()
            .map(Vec::as_slice)
            .map_err(Clone::clone)
    }

    /// Compiles the variant with the liquid body aside, once, as soon as a pass exists:
    /// the first surface the pointer disturbs, the first liquid popup, no longer wait for it.
    fn warm_body(&'static self) {
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(|| {
            let spawned = std::thread::Builder::new()
                .name("loof glass shader".into())
                .spawn(move || {
                    let _ = self.pixel_body();
                });
            if let Err(error) = spawned {
                eprintln!("[loof-native] glass pass shader not compiled ahead: {error}");
            }
        });
    }
}

impl GlassPass {
    /// A pass on the device that owns `frame`, the texture of a capture frame.
    fn new(frame: &ID3D11Texture2D, d2d: &ID2D1DeviceContext) -> windows::core::Result<Self> {
        let device = unsafe { frame.GetDevice()? };
        let context = unsafe { device.GetImmediateContext()? };
        let lock: ID2D1Multithread = unsafe { d2d.GetFactory()? }.cast()?;
        let vertex_code = BYTECODE.vertex()?;
        let pixel_code = BYTECODE.pixel()?;
        BYTECODE.warm_body();
        let mut vertex = None;
        let mut pixel = None;
        let mut sampler = None;
        let mut border = None;
        let mut raster = None;
        let mut constants = None;
        unsafe {
            device.CreateVertexShader(vertex_code, None, Some(&mut vertex))?;
            device.CreatePixelShader(pixel_code, None, Some(&mut pixel))?;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                    // Past the edge of the screen there is nothing to read: the picture is mirrored
                    // there, so that a bend or a contour that reaches out does not smear or double
                    // the last row of pixels.
                    AddressU: D3D11_TEXTURE_ADDRESS_MIRROR,
                    AddressV: D3D11_TEXTURE_ADDRESS_MIRROR,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                    AddressU: D3D11_TEXTURE_ADDRESS_BORDER,
                    AddressV: D3D11_TEXTURE_ADDRESS_BORDER,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut border),
            )?;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    ScissorEnable: true.into(),
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: std::mem::size_of::<Constants>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
        }
        eprintln!("[loof-native] glass pass ready");
        Ok(Self {
            device,
            context,
            lock,
            vertex: vertex.expect("vertex shader"),
            pixel: pixel.expect("pixel shader"),
            sampler: sampler.expect("sampler"),
            border: border.expect("border sampler"),
            raster: raster.expect("rasterizer state"),
            constants: constants.expect("constant buffer"),
            backdrop: None,
            target: None,
            content: None,
            shared: None,
            shared_stats: SharedStats::default(),
            content_missing: false,
            content_shift: [0.0; 2],
            profile: None,
            pixel_body: None,
            ring: None,
            thickness: None,
            more_rings: Vec::new(),
            more_thicknesses: Vec::new(),
            started: Instant::now(),
        })
    }

    /// Copies a capture frame into the pass and redoes its mip chain.
    fn set_backdrop(&mut self, frame: &ID3D11Texture2D) -> windows::core::Result<()> {
        let mut description = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.GetDesc(&mut description) };
        let (width, height) = (description.Width, description.Height);
        if self
            .backdrop
            .as_ref()
            .is_none_or(|kept| (kept.width, kept.height) != (width, height))
        {
            let levels = (32 - width.max(height).max(1).leading_zeros()).min(9);
            let mut texture = None;
            let mut view = None;
            unsafe {
                self.device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: width,
                        Height: height,
                        MipLevels: levels,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0)
                            as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                    },
                    None,
                    Some(&mut texture),
                )?;
                let texture: ID3D11Texture2D = texture.expect("backdrop texture");
                self.device
                    .CreateShaderResourceView(&texture, None, Some(&mut view))?;
                self.backdrop = Some(Backdrop {
                    texture,
                    view: view.expect("backdrop view"),
                    width,
                    height,
                    levels,
                });
            }
        }
        let backdrop = self.backdrop.as_ref().expect("backdrop was just ensured");
        unsafe {
            self.context
                .CopySubresourceRegion(&backdrop.texture, 0, 0, 0, 0, frame, 0, None);
            self.context.GenerateMips(&backdrop.view);
        }
        Ok(())
    }

    /// Makes the texture the pass draws into at `width` × `height` unless it already has that size;
    /// true when it was made.
    fn ensure_target(
        &mut self,
        d2d: &ID2D1DeviceContext,
        width: u32,
        height: u32,
        premultiplied: bool,
    ) -> windows::core::Result<bool> {
        if self.target.as_ref().is_some_and(|kept| {
            (kept.width, kept.height, kept.premultiplied) == (width, height, premultiplied)
        }) {
            return Ok(false);
        }
        let mut texture = None;
        let mut view = None;
        unsafe {
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                },
                None,
                Some(&mut texture),
            )?;
            let texture: ID3D11Texture2D = texture.expect("target texture");
            self.device
                .CreateRenderTargetView(&texture, None, Some(&mut view))?;
            let surface: IDXGISurface = texture.cast()?;
            let bitmap = d2d.CreateBitmapFromDxgiSurface(
                &surface,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: if premultiplied {
                            D2D1_ALPHA_MODE_PREMULTIPLIED
                        } else {
                            D2D1_ALPHA_MODE_IGNORE
                        },
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                    ..Default::default()
                }),
            )?;
            self.target = Some(Target {
                texture,
                view: view.expect("target view"),
                bitmap,
                width,
                height,
                premultiplied,
            });
        }
        Ok(true)
    }

    /// The texture the content of the last draw sits in, as the pass saw it.
    pub(crate) fn content_texture(&self) -> Option<ID3D11Texture2D> {
        self.content.as_ref().map(|content| content.texture.clone())
    }

    /// The texture the pass draws into: premultiplied BGRA, for a reader of the bench.
    #[allow(dead_code)] // the bench reads it back, the product goes through the bitmap
    pub(crate) fn target_texture(&self) -> Option<ID3D11Texture2D> {
        self.target.as_ref().map(|target| target.texture.clone())
    }

    /// Makes the texture of the content at `width` x `height` unless it already has that size.
    fn ensure_content(&mut self, width: u32, height: u32) -> windows::core::Result<()> {
        if self
            .content
            .as_ref()
            .is_none_or(|kept| (kept.width, kept.height) != (width, height))
        {
            let mut texture = None;
            let mut view = None;
            unsafe {
                self.device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: width,
                        Height: height,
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
                    None,
                    Some(&mut texture),
                )?;
                let texture: ID3D11Texture2D = texture.expect("content texture");
                self.device
                    .CreateShaderResourceView(&texture, None, Some(&mut view))?;
                self.content = Some(Content {
                    texture,
                    view: view.expect("content view"),
                    width,
                    height,
                });
            }
        }
        Ok(())
    }

    /// Uploads the content of a draw (premultiplied BGRA, `width` x `height`), making its texture
    /// when the size changed.
    fn set_content(&mut self, bytes: &[u8], width: u32, height: u32) -> windows::core::Result<()> {
        assert_eq!(bytes.len(), (width * height * 4) as usize, "content size");
        self.ensure_content(width, height)?;
        let content = self.content.as_ref().expect("content was just ensured");
        unsafe {
            self.context.UpdateSubresource(
                &content.texture,
                0,
                None,
                bytes.as_ptr().cast(),
                width * 4,
                0,
            );
        }
        Ok(())
    }

    /// The image of the shared content the pass holds in its own texture of it
    /// ([`SharedContent::frame`]); 0 before the first one.
    pub(crate) fn content_frame(&self) -> u64 {
        self.shared.as_ref().map_or(0, |shared| shared.frame)
    }

    /// Copies the newest image of a shared content into the pass's own texture of it, on the GPU,
    /// while holding the keyed mutex (key 0 on both sides: a plain mutual exclusion that also orders
    /// the two devices' work). The producer holds it for one copy: if it still does after
    /// [`SHARED_WAIT_MS`], the image is left for the next draw. True when an image was copied.
    fn import_shared(&mut self, source: SharedContent) -> windows::core::Result<bool> {
        if self
            .shared
            .as_ref()
            .is_none_or(|kept| kept.serial != source.serial)
        {
            let device: ID3D11Device1 = self.device.cast()?;
            // SAFETY: a handle of this process made for sharing a texture; the producer keeps it
            // open for as long as it publishes it.
            let texture: ID3D11Texture2D =
                unsafe { device.OpenSharedResource1(HANDLE(source.handle as *mut _))? };
            let mutex: IDXGIKeyedMutex = texture.cast()?;
            self.shared = Some(Shared {
                serial: source.serial,
                texture,
                mutex,
                frame: u64::MAX,
            });
        }
        let (width, height) = {
            let kept = self.shared.as_ref().expect("shared was just ensured");
            if kept.frame == source.frame && self.content.is_some() {
                return Ok(false);
            }
            let mut description = D3D11_TEXTURE2D_DESC::default();
            unsafe { kept.texture.GetDesc(&mut description) };
            (description.Width, description.Height)
        };
        self.ensure_content(width, height)?;
        let kept = self.shared.as_mut().expect("shared was just ensured");
        let content = self.content.as_ref().expect("content was just ensured");
        // `AcquireSync` answers WAIT_TIMEOUT (0x102) as a success code, which `Result` would take
        // for an acquisition: the code itself is read.
        // SAFETY: the vtable call of a live COM object, with its own pointer.
        let acquired = unsafe {
            (Interface::vtable(&kept.mutex).AcquireSync)(
                Interface::as_raw(&kept.mutex),
                0,
                SHARED_WAIT_MS,
            )
        };
        if acquired.0 != 0 {
            if acquired.0 >= 0 {
                self.shared_stats.busy += 1;
                return Ok(false);
            }
            return Err(windows::core::Error::from(acquired));
        }
        unsafe {
            self.context.CopyResource(&content.texture, &kept.texture);
            kept.mutex.ReleaseSync(0)?;
        }
        kept.frame = source.frame;
        self.shared_stats.copied += 1;
        Ok(true)
    }

    /// Uploads the height profile of the liquid top edge, making its texture when the length
    /// changed.
    fn set_profile(&mut self, heights: &[f32]) -> windows::core::Result<()> {
        let mut slot = self.profile.take();
        let done = self.upload_row(&mut slot, heights);
        self.profile = slot;
        done
    }

    /// Uploads the ring of the liquid body.
    fn set_ring(&mut self, ring: &[f32]) -> windows::core::Result<()> {
        let mut slot = self.ring.take();
        let done = self.upload_row(&mut slot, ring);
        self.ring = slot;
        done
    }

    /// Uploads the thickness of the liquid body, `width` x `height` cells row by row, making
    /// its texture when the grid changed.
    fn set_thickness(
        &mut self,
        cells: &[f32],
        width: u32,
        height: u32,
    ) -> windows::core::Result<()> {
        let mut slot = self.thickness.take();
        let done = self.upload_thickness(&mut slot, cells, width, height);
        self.thickness = slot;
        done
    }

    /// Uploads the ring and the thickness of the body of region `index + 1`, each in a
    /// texture of its own, kept from one draw to the next.
    fn set_more_body(&mut self, index: usize, body: &BodyDraw) -> windows::core::Result<()> {
        if self.more_rings.len() <= index {
            self.more_rings.resize_with(index + 1, || None);
            self.more_thicknesses.resize_with(index + 1, || None);
        }
        let mut ring = self.more_rings[index].take();
        let done = self.upload_row(&mut ring, body.ring);
        self.more_rings[index] = ring;
        done?;
        let mut thickness = self.more_thicknesses[index].take();
        let done = self.upload_thickness(&mut thickness, body.thickness, body.grid.0, body.grid.1);
        self.more_thicknesses[index] = thickness;
        done
    }

    /// Uploads `cells` into `slot`, making its texture when the grid changed.
    fn upload_thickness(
        &self,
        slot: &mut Option<Thickness>,
        cells: &[f32],
        width: u32,
        height: u32,
    ) -> windows::core::Result<()> {
        assert_eq!(cells.len(), (width * height) as usize, "thickness size");
        if slot
            .as_ref()
            .is_none_or(|kept| (kept.width, kept.height) != (width, height))
        {
            let mut texture = None;
            let mut view = None;
            unsafe {
                self.device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: width,
                        Height: height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_R32_FLOAT,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                    },
                    None,
                    Some(&mut texture),
                )?;
                let texture: ID3D11Texture2D = texture.expect("thickness texture");
                self.device
                    .CreateShaderResourceView(&texture, None, Some(&mut view))?;
                *slot = Some(Thickness {
                    texture,
                    view: view.expect("thickness view"),
                    width,
                    height,
                });
            }
        }
        let kept = slot.as_ref().expect("thickness was just ensured");
        unsafe {
            self.context.UpdateSubresource(
                &kept.texture,
                0,
                None,
                cells.as_ptr().cast(),
                width * 4,
                0,
            );
        }
        Ok(())
    }

    /// The variant of the pixel shader with the liquid body, made at its first use from the code
    /// the process compiled ahead.
    fn pixel_body(&mut self) -> windows::core::Result<ID3D11PixelShader> {
        if let Some(pixel) = &self.pixel_body {
            return Ok(pixel.clone());
        }
        let code = BYTECODE.pixel_body()?;
        let mut pixel = None;
        unsafe {
            self.device
                .CreatePixelShader(code, None, Some(&mut pixel))?
        };
        let pixel = pixel.expect("pixel shader of the body");
        self.pixel_body = Some(pixel.clone());
        Ok(pixel)
    }

    /// Uploads a row of `R32_FLOAT` values into `slot`, making its texture when the length changed.
    fn upload_row(&self, slot: &mut Option<Profile>, heights: &[f32]) -> windows::core::Result<()> {
        let len = heights.len() as u32;
        if slot.as_ref().is_none_or(|kept| kept.len != len) {
            let mut texture = None;
            let mut view = None;
            unsafe {
                self.device.CreateTexture1D(
                    &D3D11_TEXTURE1D_DESC {
                        Width: len,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_R32_FLOAT,
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                    },
                    None,
                    Some(&mut texture),
                )?;
                let texture: ID3D11Texture1D = texture.expect("profile texture");
                self.device
                    .CreateShaderResourceView(&texture, None, Some(&mut view))?;
                *slot = Some(Profile {
                    texture,
                    view: view.expect("profile view"),
                    len,
                });
            }
        }
        let profile = slot.as_ref().expect("profile was just ensured");
        unsafe {
            self.context.UpdateSubresource(
                &profile.texture,
                0,
                None,
                heights.as_ptr().cast(),
                len * 4,
                0,
            );
        }
        Ok(())
    }
}

/// What one draw of the pass needs.
pub struct PassDraw<'a> {
    /// Size of the window's client area, pixels.
    pub size: (u32, u32),
    /// Client origin of the window in the capture, pixels.
    pub origin: (f32, f32),
    /// Client origin of the window on the virtual desktop, physical pixels: where it samples the
    /// screen's one wind.
    pub screen: (f32, f32),
    /// Everything the Theme sets of the Glass, lengths in pixels of the screen.
    pub glass: GlassProbeSettings,
    /// Client rectangles to draw (left, top, right, bottom), and the four radii of their corners in
    /// the order of `GlassGeometry::radii`.
    pub regions: &'a [([f32; 4], [f32; 4])],
}

/// The glass drawn over what the surface itself draws (a spike for the bench): the layers of
/// a surface from the bottom up are the backdrop, a background colour, the content (icons,
/// modules), and the glass, which bends and lights all of them.
pub(crate) struct Layers<'a> {
    /// Premultiplied BGRA, `size.0 * size.1 * 4` bytes; `None` keeps the content of the last draw.
    pub content: Option<&'a [u8]>,
    /// The background colour, and its opacity in the fourth.
    pub tint: [f32; 4],
    /// Draw the glass over the content: false is the glass as it was.
    pub layering: bool,
    /// Saturation and light floor on the whole composite, not on the backdrop alone.
    pub lights_on_content: bool,
    /// The shader cuts the outline itself and writes its coverage as the alpha, premultiplied; the
    /// target is then read with its alpha.
    pub coverage: bool,
    /// A liquid top edge, or the rounded box as it was.
    pub liquid: Option<LiquidEdge<'a>>,
    /// How much of the bend the content takes, 0 to 1: 0 leaves the content where it is
    /// drawn with the lights still on top, 1 bends it as the backdrop.
    pub content_lens: f32,
    /// How much of the saturation and the light floor of the glass the content takes, 0 to 1.
    pub content_tone: f32,
    /// The content lies on the glass instead of in it: the glass is drawn as it is under a
    /// window, lights included, and the content is laid over it, moved only by the lens of the
    /// liquid body (`content_lens` of it). With a calm body the result is the glass with the
    /// window drawn on top, pixel for pixel.
    pub content_on_top: bool,
    /// The content as a texture another device shares, copied in when it has a new image.
    pub shared: Option<SharedContent>,
    /// A liquid body: the whole outline moves and the glass refracts through a thickness
    /// field. It takes the place of `liquid` on the first region; `None` is the glass as it was.
    pub body: Option<BodyDraw<'a>>,
    /// The bodies of the other regions: `more_bodies[i]` is the body of region `i + 1`, a
    /// Bar's islands or zones. Empty: only the first region may have one.
    pub more_bodies: &'a [Option<BodyDraw<'a>>],
    /// The strip warp of the first region: it needs `coverage`, the shader then cuts the
    /// warped outline itself. `None` draws the region in place.
    pub warp: Option<crate::material_geometry::Warp>,
}

/// The liquid body of a region: see `loof_style::body`. It lives in the frame of the edge
/// that rises (`HillEdge::local`): there the edge away from the screen is the top.
pub(crate) struct BodyDraw<'a> {
    /// Outward displacement of the outline at evenly spaced arc lengths of the region's rounded
    /// box in that frame, from the left end of its top side, clockwise there, pixels.
    pub ring: &'a [f32],
    /// The edge of the region that rises: which frame the ring and the thickness are in.
    pub edge: HillEdge,
    /// Thickness of the liquid, `grid.0` x `grid.1` cells row by row, pixels.
    pub thickness: &'a [f32],
    pub grid: (u32, u32),
    /// Position of the corner of the first cell from the corner of the region, in that frame, and
    /// the size of a cell, pixels.
    pub origin: [f32; 2],
    pub cell: f32,
    /// Shift of what is seen per unit of thickness slope, pixels.
    pub lens: f32,
    /// Bend of the rim added per pixel of thickness.
    pub swell: f32,
    /// Light caught by the slopes of the liquid.
    pub glint: f32,
    /// The most the slopes shift what is seen, pixels (0: no bound).
    pub lens_max: f32,
}

impl<'a> BodyDraw<'a> {
    /// The body of a hill, when it has one.
    pub(crate) fn of(hill: &'a crate::material_geometry::Hill) -> Option<Self> {
        hill.body.as_ref().map(|body| Self {
            ring: &body.ring,
            edge: hill.edge,
            thickness: &body.thickness,
            grid: body.grid,
            origin: body.origin,
            cell: body.cell,
            lens: body.optics[0],
            swell: body.optics[1],
            glint: body.optics[2],
            lens_max: body.optics[3],
        })
    }
}

/// The height of the edge of the outline that rises, along it, in pixels, positive away from the
/// region.
#[allow(dead_code)]
pub(crate) struct LiquidEdge<'a> {
    /// Samples along the region, edge to edge.
    pub heights: &'a [f32],
    /// Multiplies the samples; the pass also draws that far beyond the region.
    pub scale: f32,
    /// Which edge of the region rises: the top one for the spike.
    pub side: HillEdge,
    /// Only the first region of the draw rises: the others keep the outline they have.
    pub first_only: bool,
}

/// The wind as the shader reads it over one window: `wind`, `wind_flow`, `wind_frame` and
/// `wind_grid`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WindConstants {
    wind: [f32; 4],
    flow: [f32; 4],
    frame: [f32; 4],
    grid: [[f32; 4]; 7],
}

impl WindConstants {
    const CALM: Self = Self {
        wind: [0.0; 4],
        flow: [0.0; 4],
        frame: [0.0; 4],
        grid: [[0.0; 4]; 7],
    };
}

/// How many points the grid of the wind has along each side of a window.
const WIND_GRID: usize = 5;

/// The wind as the shader reads it at `time` (seconds of [`crate::wind::now`]) over a
/// window of `size` whose client area starts at `screen` on the virtual desktop: the screen's one
/// wind, sampled at a grid of 5 x 5 points over it (the level, which a front crosses), and the flow
/// that carries the pattern, read at its middle (the way the wind blows there). All zero without
/// wind. `frost` makes it frost a Custom Blur instead of rippling a Custom Glass.
fn wind_constants(
    wind: &crate::wind::Wind,
    frost: bool,
    time: f64,
    size: (u32, u32),
    screen: (f32, f32),
) -> WindConstants {
    if !wind.is_on() || !time.is_finite() {
        return WindConstants::CALM;
    }
    let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let flow = wind.flow(time, [screen.0 + width * 0.5, screen.1 + height * 0.5]);
    let mut grid = [[0.0; 4]; 7];
    let last = (WIND_GRID - 1) as f32;
    for row in 0..WIND_GRID {
        for column in 0..WIND_GRID {
            let at = [
                screen.0 + width * column as f32 / last,
                screen.1 + height * row as f32 / last,
            ];
            let index = row * WIND_GRID + column;
            grid[index / 4][index % 4] = wind.air(time, at).level;
        }
    }
    WindConstants {
        wind: [
            wind.drive(),
            flow.weight,
            if frost { 1.0 } else { 0.0 },
            crate::wind::RIPPLE,
        ],
        flow: [flow.first[0], flow.first[1], flow.second[0], flow.second[1]],
        frame: [screen.0, screen.1, width, height],
        grid,
    }
}

/// The whole desktop, the virtual screen of every monitor (left, top, width, height, pixels): the
/// bolt of Lightning is drawn across it, so that every surface sees the same one. A window outside
/// it (a bench off screen) widens it.
fn desktop_bounds(screen: (f32, f32), size: (u32, u32)) -> [f32; 4] {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    let (left, top, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN) as f32,
            GetSystemMetrics(SM_YVIRTUALSCREEN) as f32,
            GetSystemMetrics(SM_CXVIRTUALSCREEN) as f32,
            GetSystemMetrics(SM_CYVIRTUALSCREEN) as f32,
        )
    };
    union_of(
        [left, top, left + width.max(1.0), top + height.max(1.0)],
        [
            screen.0,
            screen.1,
            screen.0 + size.0.max(1) as f32,
            screen.1 + size.1.max(1) as f32,
        ],
    )
}

/// The rectangle (left, top, width, height) that holds both `a` and `b` (left, top, right, bottom).
fn union_of(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let left = a[0].min(b[0]);
    let top = a[1].min(b[1]);
    [left, top, a[2].max(b[2]) - left, a[3].max(b[3]) - top]
}

/// The wind over the middle of a window, for the drops of the Rain: where it blows toward,
/// times how hard (its level and its Intensity), now and every [`WIND_STEP`] back, two samples to a
/// row, newest first: a drop is pushed by the wind it met on its way. Calm without wind.
fn weather_wind(
    wind: &crate::wind::Wind,
    time: f64,
    size: (u32, u32),
    screen: (f32, f32),
) -> [[f32; 4]; 8] {
    if !wind.is_on() || !time.is_finite() {
        return [[0.0; 4]; 8];
    }
    let middle = [
        screen.0 + size.0 as f32 * 0.5,
        screen.1 + size.1 as f32 * 0.5,
    ];
    let at = |time: f64| {
        let air = wind.air(time, middle);
        let strength = (air.level * wind.drive()).clamp(0.0, 1.5);
        [air.dir[0] * strength, air.dir[1] * strength]
    };
    let mut history = [[0.0; 4]; 8];
    for (index, pair) in history.iter_mut().enumerate() {
        let newer = at(time - WIND_STEP * (2 * index) as f64);
        let older = at(time - WIND_STEP * (2 * index + 1) as f64);
        *pair = [newer[0], newer[1], older[0], older[1]];
    }
    history
}

/// The step of the wind's past that the drops read, seconds (`weather_wind` of the shader).
const WIND_STEP: f64 = 0.5;

/// The constants of the pass for one region.
fn region_constants(
    draw: &PassDraw,
    backdrop_size: [f32; 2],
    lod: f32,
    stages: &Stages,
    shape: [f32; 4],
    radii: [f32; 4],
) -> Constants {
    let half_side = ((shape[2] - shape[0]) * 0.5).min((shape[3] - shape[1]) * 0.5);
    let lens = draw.glass.lens;
    Constants {
        origin: [draw.origin.0, draw.origin.1],
        backdrop_size,
        shape,
        radii,
        lod,
        refraction: draw.glass.refraction,
        depth: lens.depth.min(half_side.max(0.5)),
        outer_ring: lens.outer_ring,
        dispersion: lens.dispersion,
        magnify: lens.magnify,
        saturation: lens.saturation,
        light_floor: lens.light_floor,
        rim: lens.rim,
        rim_width: lens.rim_width,
        dark_edge: lens.dark_edge,
        light_spill: lens.light_spill,
        inner_glow: lens.inner_glow,
        inner_shade: lens.inner_shade,
        neon_softness: stages.neon_softness,
        neon_separation: stages.neon_separation,
        curve: lens.curve,
        thickness: lens.thickness,
        mips: [stages.top_level, 0.0],
        neon_primary: stages.neon_primary,
        neon_secondary: stages.neon_secondary,
        neon_move_primary: stages.neon_move_primary,
        neon_move_secondary: stages.neon_move_secondary,
        motion_primary: stages.motion_primary,
        motion_secondary: stages.motion_secondary,
        motion_move_primary: stages.motion_move_primary,
        motion_move_secondary: stages.motion_move_secondary,
        tint_color: [0.0; 4],
        layer_mode: [0.0; 4],
        liquid_mode: [0.0; 4],
        content_mode: [0.0; 4],
        warp_frame: [0.0; 4],
        warp_rect: [0.0; 4],
        warp_state: [0.0; 4],
        warp_origin: [0.0; 4],
        warp_profile: [[0.0; 4]; 4],
        warp_inverse: [[0.0; 4]; 3],
        warp_pivot: [0.0; 4],
        warp_wave: [0.0; 4],
        warp_fold: [0.0; 4],
        wind: stages.wind.wind,
        wind_flow: stages.wind.flow,
        wind_frame: stages.wind.frame,
        wind_grid: stages.wind.grid,
        weather: stages.weather.weather,
        weather_frame: [
            draw.screen.0,
            draw.screen.1,
            stages.weather.drops[0],
            stages.weather.drops[1],
        ],
        weather_light: stages.weather.light,
        weather_desk: stages.desk,
        weather_drop: [stages.weather.drops[2], 0.0, 0.0, 0.0],
        weather_wind: stages.weather_wind,
        body_ring: [0.0; 4],
        body_field: [0.0; 4],
        body_optics: [0.0; 4],
    }
}

/// Draws the material of a window and returns it as a bitmap in client coordinates. `frame` is a
/// fresh capture frame, when there is one; without any frame so far, `None`.
pub fn draw(
    pass: &mut Option<GlassPass>,
    d2d: &ID2D1DeviceContext,
    frame: Option<&ID3D11Texture2D>,
    draw: &PassDraw,
) -> windows::core::Result<Option<ID2D1Bitmap1>> {
    draw_at(pass, d2d, frame, draw, None)
}

/// [`draw`], with the Chromatic motion at `phase` when one is given; without, at the phase of the
/// clock the pass keeps since it was made.
pub(crate) fn draw_at(
    pass: &mut Option<GlassPass>,
    d2d: &ID2D1DeviceContext,
    frame: Option<&ID3D11Texture2D>,
    draw: &PassDraw,
    phase: Option<f32>,
) -> windows::core::Result<Option<ID2D1Bitmap1>> {
    draw_marked(pass, d2d, frame, draw, phase, &mut |_| {})
}

/// A step of a draw of the pass, as the offscreen bench times it: `mark` receives each one
/// as it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PassStep {
    /// The lock of Direct2D's factory is held.
    Locked,
    /// A capture frame is copied into the pass and its mip chain redone.
    Backdrop,
    /// The texture the pass draws into is there; `made` when it had to be made at this size.
    Target { made: bool },
    /// The constants of a draw (`stages`) or of one region (`region_constants`) are computed.
    Constants,
    /// The state of the pipeline is bound.
    Bound,
    /// One region is uploaded and drawn.
    Drawn,
    /// The state is cleared for Direct2D.
    Cleared,
    /// The lock of Direct2D's factory is released.
    Released,
}

/// [`draw_at`], telling `mark` where each step ends.
pub(crate) fn draw_marked(
    pass: &mut Option<GlassPass>,
    d2d: &ID2D1DeviceContext,
    frame: Option<&ID3D11Texture2D>,
    draw: &PassDraw,
    phase: Option<f32>,
    mark: &mut impl FnMut(PassStep),
) -> windows::core::Result<Option<ID2D1Bitmap1>> {
    draw_with(pass, d2d, frame, draw, phase, None, mark)
}

/// [`draw_marked`] with the glass over the content and a liquid top edge, as `layers` ask.
pub(crate) fn draw_layered(
    pass: &mut Option<GlassPass>,
    d2d: &ID2D1DeviceContext,
    frame: Option<&ID3D11Texture2D>,
    draw: &PassDraw,
    phase: Option<f32>,
    layers: &Layers,
    mark: &mut impl FnMut(PassStep),
) -> windows::core::Result<Option<ID2D1Bitmap1>> {
    draw_with(pass, d2d, frame, draw, phase, Some(layers), mark)
}

fn draw_with(
    pass: &mut Option<GlassPass>,
    d2d: &ID2D1DeviceContext,
    frame: Option<&ID3D11Texture2D>,
    draw: &PassDraw,
    phase: Option<f32>,
    layers: Option<&Layers>,
    mark: &mut impl FnMut(PassStep),
) -> windows::core::Result<Option<ID2D1Bitmap1>> {
    if pass.is_none() {
        let Some(frame) = frame else {
            return Ok(None);
        };
        *pass = Some(GlassPass::new(frame, d2d)?);
    }
    let pass = pass.as_mut().expect("the pass was just ensured");
    let lock = pass.lock.clone();
    let locked = Locked::enter(&lock);
    mark(PassStep::Locked);
    if let Some(frame) = frame {
        pass.set_backdrop(frame)?;
        mark(PassStep::Backdrop);
    }
    if pass.backdrop.is_none() {
        return Ok(None);
    }
    let premultiplied = layers.is_some_and(|layers| layers.coverage);
    let made = pass.ensure_target(d2d, draw.size.0.max(1), draw.size.1.max(1), premultiplied)?;
    mark(PassStep::Target { made });
    if let Some(layers) = layers {
        pass.content_missing = false;
        if let Some(shared) = layers.shared {
            // The content is an extra: without it the glass draws over what it has.
            if let Err(error) = pass.import_shared(shared) {
                pass.content_missing = true;
                if !SHARED_FAILED.swap(true, Ordering::Relaxed) {
                    eprintln!("[loof-native] glass pass cannot read the shared content ({error})");
                }
                pass.shared = None;
            }
        }
        if let Some(bytes) = layers.content {
            pass.set_content(bytes, draw.size.0.max(1), draw.size.1.max(1))?;
        }
        if let Some(liquid) = &layers.liquid {
            pass.set_profile(liquid.heights)?;
        }
        if let Some(body) = &layers.body {
            pass.set_ring(body.ring)?;
            pass.set_thickness(body.thickness, body.grid.0, body.grid.1)?;
        }
        // Each body of the other regions in textures of its own: bound before its draw.
        for (index, body) in layers.more_bodies.iter().enumerate() {
            if let Some(body) = body {
                pass.set_more_body(index, body)?;
            }
        }
    }
    let any_body = layers.is_some_and(|layers| {
        layers.body.is_some() || layers.more_bodies.iter().any(Option::is_some)
    });
    let body_pixel = match any_body {
        true => Some(pass.pixel_body()?),
        false => None,
    };
    let backdrop = pass.backdrop.as_ref().expect("checked above");
    let target = pass.target.as_ref().expect("the target was just ensured");
    let lod = blur_level(draw.glass.blur_radius, backdrop.levels);
    // The wind runs on the wall clock, which every surface and every process reads (the icons of
    // the Dock too); a given phase is its time, so a bench can step it.
    let wind_time = phase.map_or_else(crate::wind::now, f64::from);
    let phase = phase.unwrap_or_else(|| {
        if draw.glass.motion_animated {
            pass.started.elapsed().as_secs_f32() * draw.glass.motion_speed
        } else {
            0.0
        }
    });
    let mut stages = stages(&draw.glass, phase, backdrop.levels);
    stages.wind = wind_constants(
        &draw.glass.wind,
        draw.glass.frost,
        wind_time,
        draw.size,
        draw.screen,
    );
    stages.weather = draw.glass.weather.constants(wind_time);
    if draw.glass.weather.is_on() {
        stages.desk = desktop_bounds(draw.screen, draw.size);
        stages.weather_wind = weather_wind(&draw.glass.wind, wind_time, draw.size, draw.screen);
    }
    mark(PassStep::Constants);
    let context = &pass.context;
    unsafe {
        context.OMSetRenderTargets(
            Some(&[Some(target.view.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        context.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: target.width as f32,
            Height: target.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]));
        if layers.is_some_and(|layers| layers.coverage) {
            // The shader writes the coverage itself: nothing of the last draw may stay around.
            context.ClearRenderTargetView(&target.view, &[0.0; 4]);
        }
        context.RSSetState(&pass.raster);
        context.IASetInputLayout(None);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context.VSSetShader(&pass.vertex, None);
        context.PSSetShader(&pass.pixel, None);
        context.PSSetShaderResources(
            0,
            Some(&[
                Some(backdrop.view.clone()),
                pass.content.as_ref().map(|content| content.view.clone()),
                pass.profile.as_ref().map(|profile| profile.view.clone()),
            ]),
        );
        if body_pixel.is_some() {
            context.PSSetShaderResources(
                3,
                Some(&[
                    pass.ring.as_ref().map(|ring| ring.view.clone()),
                    pass.thickness
                        .as_ref()
                        .map(|thickness| thickness.view.clone()),
                ]),
            );
        }
        context.PSSetSamplers(
            0,
            Some(&[Some(pass.sampler.clone()), Some(pass.border.clone())]),
        );
        context.PSSetConstantBuffers(0, Some(&[Some(pass.constants.clone())]));
        let backdrop_size = [backdrop.width as f32, backdrop.height as f32];
        mark(PassStep::Bound);
        for (index, (shape, radii)) in draw.regions.iter().enumerate() {
            let mut constants = region_constants(draw, backdrop_size, lod, &stages, *shape, *radii);
            // The highest the liquid edge rises beyond the region, pixels, and the edge that does.
            let mut rise = 0.0f32;
            let mut side = HillEdge::Top;
            if let Some(layers) = layers {
                constants.tint_color = layers.tint;
                constants.layer_mode = [
                    f32::from(layers.layering),
                    f32::from(layers.lights_on_content),
                    layers.content_lens.clamp(0.0, 1.0),
                    f32::from(layers.coverage),
                ];
                constants.content_mode = [
                    layers.content_tone.clamp(0.0, 1.0),
                    f32::from(layers.layering && layers.content_on_top),
                    0.0,
                    0.0,
                ];
                if let Some(liquid) = layers
                    .liquid
                    .as_ref()
                    .filter(|liquid| !liquid.first_only || index == 0)
                {
                    // The profile runs along the region: from its left to its right on a top or a
                    // bottom edge, from its top to its bottom on a left or a right one.
                    let along = if matches!(liquid.side, HillEdge::Top | HillEdge::Bottom) {
                        [shape[0], shape[2]]
                    } else {
                        [shape[1], shape[3]]
                    };
                    constants.liquid_mode = [liquid.scale, liquid.side.code(), along[0], along[1]];
                    let tallest = liquid.heights.iter().copied().fold(0.0f32, f32::max);
                    rise = (tallest * liquid.scale).max(0.0);
                    side = liquid.side;
                }
            }
            // The liquid body of the region: its own variant of the shader, and a scissor as far out
            // as the ring reaches on every side. The first region's textures are bound above; each
            // other region with a body binds its own.
            let body = layers.and_then(|layers| match index {
                0 => layers.body.as_ref(),
                _ => layers.more_bodies.get(index - 1).and_then(Option::as_ref),
            });
            if index > 0 && body.is_some() {
                context.PSSetShaderResources(
                    3,
                    Some(&[
                        pass.more_rings
                            .get(index - 1)
                            .and_then(Option::as_ref)
                            .map(|ring| ring.view.clone()),
                        pass.more_thicknesses
                            .get(index - 1)
                            .and_then(Option::as_ref)
                            .map(|thickness| thickness.view.clone()),
                    ]),
                );
            }
            let mut reach = 0.0f32;
            if let Some(body) = body {
                // The resting outline in the frame of the edge, as `loof_style::body::Capsule`
                // holds it: each corner between 0.5 px and half the short side.
                let frame = body.edge.local_rect(*shape);
                let size = [frame[2] - frame[0], frame[3] - frame[1]];
                let most = (0.5 * size[0].min(size[1])).max(0.5);
                let corners = body.edge.local_radii(*radii).map(|r| r.clamp(0.5, most));
                let sides = 2.0 * (size[0] + size[1]) - 2.0 * corners.iter().sum::<f32>();
                let perimeter =
                    sides.max(0.0) + std::f32::consts::FRAC_PI_2 * corners.iter().sum::<f32>();
                constants.liquid_mode = [0.0, body.edge.code(), 0.0, 0.0];
                constants.body_ring = [body.ring.len() as f32, perimeter, 0.0, 0.0];
                constants.body_field = [
                    frame[0] + body.origin[0],
                    frame[1] + body.origin[1],
                    body.cell,
                    0.0,
                ];
                constants.body_optics = [body.lens, body.swell, body.glint, body.lens_max];
                reach = body.ring.iter().copied().fold(0.0f32, f32::max) + 2.0;
                rise = 0.0;
            }
            // The strip warp of the first region: drawn anywhere between the region and its
            // origin, so over the whole target.
            let warp =
                layers.and_then(|layers| layers.warp.filter(|_| layers.coverage && index == 0));
            if warp.is_none() {
                constants.warp_frame = [0.0, 0.0, pass.content_shift[0], pass.content_shift[1]];
            }
            if let Some(warp) = warp {
                constants.warp_frame = [1.0, warp.side, warp.stage[0], warp.stage[1]];
                // The capture is read from the client area the warp is given in.
                constants.origin = [draw.origin.0 + warp.stage[0], draw.origin.1 + warp.stage[1]];
                for (row, widths) in constants
                    .warp_profile
                    .iter_mut()
                    .zip(warp.profile.chunks_exact(4))
                {
                    row.copy_from_slice(widths);
                }
                constants.warp_rect = warp.rect;
                constants.warp_state = [warp.near, warp.far, warp.neck[0], warp.neck[1]];
                constants.warp_origin = [warp.origin, 0.0, 0.0, 0.0];
                for (row, from) in constants.warp_inverse.iter_mut().zip(warp.inverse) {
                    *row = [from[0], from[1], from[2], 0.0];
                }
                constants.warp_pivot =
                    [warp.pivot[0], warp.pivot[1], warp.placed[0], warp.placed[1]];
                constants.warp_wave = [warp.wave[0], warp.wave[1], warp.wave[2], warp.opacity];
                constants.warp_fold = warp.fold;
            }
            let pixel = match (body, &body_pixel) {
                (Some(_), Some(pixel)) => pixel,
                _ => &pass.pixel,
            };
            context.PSSetShader(pixel, None);
            mark(PassStep::Constants);
            context.UpdateSubresource(
                &pass.constants,
                0,
                None,
                std::ptr::from_ref(&constants).cast(),
                0,
                0,
            );
            let mut raised = side.raised(*shape, rise);
            if reach > 0.0 {
                raised = [
                    raised[0] - reach,
                    raised[1] - reach,
                    raised[2] + reach,
                    raised[3] + reach,
                ];
            }
            if warp.is_some() {
                raised = [0.0, 0.0, target.width as f32, target.height as f32];
            }
            context.RSSetScissorRects(Some(&[RECT {
                left: raised[0].floor().max(0.0) as i32,
                top: raised[1].floor().max(0.0) as i32,
                right: raised[2].ceil() as i32,
                bottom: raised[3].ceil() as i32,
            }]));
            context.Draw(3, 0);
            mark(PassStep::Drawn);
        }
        // Direct2D draws on this context too: leave it nothing of ours.
        context.ClearState();
    }
    mark(PassStep::Cleared);
    let bitmap = target.bitmap.clone();
    drop(locked);
    mark(PassStep::Released);
    Ok(Some(bitmap))
}

#[cfg(test)]
mod tests {
    use super::blur_level;

    /// The shell carries its shader compiled: a build on Windows that lost it would hold
    /// every surface's first frame for seconds again.
    #[cfg(windows)]
    #[test]
    #[allow(clippy::assertions_on_constants)] // The value is known at build time, that is the point.
    fn the_glass_shader_comes_compiled_with_the_shell() {
        assert!(
            cfg!(glass_precompiled),
            "build.rs did not compile the glass shader"
        );
        let bytecode = &super::BYTECODE;
        for code in [bytecode.vertex(), bytecode.pixel(), bytecode.pixel_body()] {
            assert!(code.expect("an entry of the shader").starts_with(b"DXBC"));
        }
    }

    #[test]
    fn the_constants_fill_whole_rows_of_the_shader() {
        assert_eq!(std::mem::size_of::<super::Constants>(), 960);
    }

    fn bytes(constants: &super::Constants) -> Vec<u8> {
        // SAFETY: `Constants` is `repr(C)` and made of `f32` only, with no padding.
        unsafe {
            std::slice::from_raw_parts(
                std::ptr::from_ref(constants).cast::<u8>(),
                std::mem::size_of::<super::Constants>(),
            )
        }
        .to_vec()
    }

    /// The constants as the pass wrote them when a region had a single radius.
    fn single_radius_constants(
        draw: &super::PassDraw,
        backdrop_size: [f32; 2],
        lod: f32,
        stages: &super::Stages,
        shape: [f32; 4],
        radius: f32,
    ) -> super::Constants {
        let half_side = ((shape[2] - shape[0]) * 0.5).min((shape[3] - shape[1]) * 0.5);
        let lens = draw.glass.lens;
        super::Constants {
            origin: [draw.origin.0, draw.origin.1],
            backdrop_size,
            shape,
            radii: [radius; 4],
            lod,
            refraction: draw.glass.refraction,
            depth: lens.depth.min(half_side.max(0.5)),
            outer_ring: lens.outer_ring,
            dispersion: lens.dispersion,
            magnify: lens.magnify,
            saturation: lens.saturation,
            light_floor: lens.light_floor,
            rim: lens.rim,
            rim_width: lens.rim_width,
            dark_edge: lens.dark_edge,
            light_spill: lens.light_spill,
            inner_glow: lens.inner_glow,
            inner_shade: lens.inner_shade,
            neon_softness: stages.neon_softness,
            neon_separation: stages.neon_separation,
            curve: lens.curve,
            thickness: lens.thickness,
            mips: [stages.top_level, 0.0],
            neon_primary: stages.neon_primary,
            neon_secondary: stages.neon_secondary,
            neon_move_primary: stages.neon_move_primary,
            neon_move_secondary: stages.neon_move_secondary,
            motion_primary: stages.motion_primary,
            motion_secondary: stages.motion_secondary,
            motion_move_primary: stages.motion_move_primary,
            motion_move_secondary: stages.motion_move_secondary,
            tint_color: [0.0; 4],
            layer_mode: [0.0; 4],
            liquid_mode: [0.0; 4],
            content_mode: [0.0; 4],
            warp_frame: [0.0; 4],
            warp_rect: [0.0; 4],
            warp_state: [0.0; 4],
            warp_origin: [0.0; 4],
            warp_profile: [[0.0; 4]; 4],
            warp_inverse: [[0.0; 4]; 3],
            warp_pivot: [0.0; 4],
            warp_wave: [0.0; 4],
            warp_fold: [0.0; 4],
            wind: [0.0; 4],
            wind_flow: [0.0; 4],
            wind_frame: [0.0; 4],
            wind_grid: [[0.0; 4]; 7],
            weather: stages.weather.weather,
            weather_frame: [
                draw.screen.0,
                draw.screen.1,
                stages.weather.drops[0],
                stages.weather.drops[1],
            ],
            weather_light: stages.weather.light,
            weather_desk: stages.desk,
            weather_drop: [stages.weather.drops[2], 0.0, 0.0, 0.0],
            weather_wind: stages.weather_wind,
            body_ring: [0.0; 4],
            body_field: [0.0; 4],
            body_optics: [0.0; 4],
        }
    }

    /// The wind is the screen's: a Dock and a popup above it read the same level where their
    /// grids meet on the screen, and their patterns run the same way.
    #[test]
    fn a_dock_and_a_popup_read_one_wind() {
        let wind = crate::wind::Wind {
            intensity: 0.9,
            frequency: 0.8,
            variability: 1.0,
        };
        let (mut gusty, mut same_way) = (0, 0);
        for step in 0..400 {
            let time = 1_795_000_000.0 + f64::from(step) * 0.31;
            // The Dock's grid has (1000, 1340) at its third point of the top row; the popup's at
            // the first point of its bottom row.
            let dock = super::wind_constants(&wind, false, time, (800, 100), (600.0, 1_340.0));
            let popup = super::wind_constants(&wind, true, time, (400, 400), (1_000.0, 940.0));
            assert_eq!(dock.grid[0][2], popup.grid[5][0]);
            assert_eq!(dock.wind[0], popup.wind[0]);
            if dock.grid[0][2] > 0.5 {
                gusty += 1;
                let carried =
                    |flow: [f32; 4], later: [f32; 4]| [later[0] - flow[0], later[1] - flow[1]];
                let (dock_later, popup_later) = (
                    super::wind_constants(&wind, false, time + 0.05, (800, 100), (600.0, 1_340.0)),
                    super::wind_constants(&wind, true, time + 0.05, (400, 400), (1_000.0, 940.0)),
                );
                let (a, b) = (
                    carried(dock.flow, dock_later.flow),
                    carried(popup.flow, popup_later.flow),
                );
                let dot = a[0] * b[0] + a[1] * b[1];
                if dot > 0.7 * a[0].hypot(a[1]) * b[0].hypot(b[1]) {
                    same_way += 1;
                }
            }
        }
        assert!(gusty > 10, "{gusty}");
        assert!(same_way * 10 >= gusty * 8, "{same_way} of {gusty}");
        assert_eq!(
            super::wind_constants(&crate::wind::Wind::OFF, false, 10.0, (80, 80), (0.0, 0.0)),
            super::WindConstants::CALM
        );
    }

    #[test]
    fn four_equal_radii_give_the_constants_of_a_single_radius_bit_for_bit() {
        let glass = crate::material_surface::GlassProbeSettings {
            neon: true,
            ..crate::material_surface::GlassProbeSettings::DEFAULT
        };
        let stages = super::stages(&glass, 0.7, 6);
        for (shape, radius) in [
            ([10.25, 4.5, 210.75, 60.0], 16.0),
            ([10.25, 4.5, 210.75, 60.0], 27.75),
            ([0.0, 0.0, 400.0, 120.0], 12.0),
            ([5.0, 5.0, 6.5, 9.0], 0.75),
            ([0.3, 0.7, 399.6, 37.2], 18.6),
        ] {
            let regions = [(shape, [radius; 4])];
            let draw = super::PassDraw {
                size: (400, 120),
                origin: (31.5, 812.0),
                screen: (31.5, 812.0),
                glass,
                regions: &regions,
            };
            let after =
                super::region_constants(&draw, [1920.0, 1080.0], 2.25, &stages, shape, [radius; 4]);
            let before =
                single_radius_constants(&draw, [1920.0, 1080.0], 2.25, &stages, shape, radius);
            assert_eq!(bytes(&after), bytes(&before), "{shape:?} {radius}");
        }
    }

    #[test]
    fn four_radii_reach_the_shader_in_their_order() {
        let glass = crate::material_surface::GlassProbeSettings::DEFAULT;
        let shape = [10.0, 20.0, 110.0, 60.0];
        let regions = [(shape, [1.0, 2.0, 3.0, 4.0])];
        let draw = super::PassDraw {
            size: (400, 120),
            origin: (0.0, 0.0),
            screen: (0.0, 0.0),
            glass,
            regions: &regions,
        };
        let stages = super::stages(&glass, 0.0, 6);
        let constants = super::region_constants(
            &draw,
            [1920.0, 1080.0],
            1.0,
            &stages,
            shape,
            [1.0, 2.0, 3.0, 4.0],
        );
        // x top left, y top right, z bottom right, w bottom left: see `GlassGeometry::radii`.
        assert_eq!(constants.radii, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(constants.shape, shape);
    }

    fn moving(
        amount: f32,
        frequency: f32,
        intensity: f32,
    ) -> crate::material_surface::GlassProbeSettings {
        crate::material_surface::GlassProbeSettings {
            motion_amount: amount,
            motion_frequency: frequency,
            motion_intensity: intensity,
            ..crate::material_surface::GlassProbeSettings::DEFAULT
        }
    }

    #[test]
    fn the_two_colors_of_a_motion_slide_against_each_other() {
        use crate::material_surface::MotionPattern;
        let glass = moving(6.0, 0.5, 1.0);
        for pattern in [MotionPattern::Drift, MotionPattern::Orbit] {
            let first = super::motion_move(pattern, 1.1, &glass, 0.15, -1.0);
            let second = super::motion_move(pattern, 1.1, &glass, 0.15, 1.0);
            assert!((first[0] + second[0]).abs() < 1e-4, "{pattern:?}");
            assert!((first[2] - 1.09).abs() < 1e-4, "{pattern:?}");
        }
        // At rest, a drift has not moved, and no zoom falls under a quarter.
        assert_eq!(
            super::motion_move(MotionPattern::Drift, 0.0, &glass, 0.0, 1.0),
            [0.0, 0.0, 1.0]
        );
        assert_eq!(
            super::motion_move(MotionPattern::Depth, 0.0, &glass, -5.0, 1.0)[2],
            0.25
        );
    }

    #[test]
    fn the_patterns_that_crackle_stay_small_and_the_others_keep_their_light() {
        use crate::material_surface::MotionPattern;
        let glass = moving(10.0, 0.5, 1.0);
        for step in 0..400 {
            let phase = step as f32 * 0.037;
            // A crackle is a fraction of the amount, never a jump across the glass.
            let zap = super::motion_move(MotionPattern::Zap, phase, &glass, 0.0, 1.0);
            assert!(zap[0].abs() <= 3.0 && zap[1].abs() <= 0.6, "{zap:?}");
            // A failing neon does not move.
            let flicker = super::motion_move(MotionPattern::Flicker, phase, &glass, 0.0, 1.0);
            assert_eq!((flicker[0], flicker[1]), (0.0, 0.0));
            for pattern in [
                MotionPattern::Flicker,
                MotionPattern::Lightning,
                MotionPattern::Zap,
            ] {
                let gain = super::motion_gain(pattern, phase, 0.5, 1.0);
                assert!((0.1..=3.4).contains(&gain), "{pattern:?} {gain}");
                // Without intensity the light does not depart from its own strength.
                assert_eq!(super::motion_gain(pattern, phase, 0.5, 0.0), 1.0);
            }
            assert_eq!(
                super::motion_gain(MotionPattern::Orbit, phase, 0.5, 1.0),
                1.0
            );
        }
    }

    #[test]
    fn lightning_strikes_now_and_then_and_never_twice_alike() {
        let strikes = |frequency: f32| {
            (0..4000)
                .filter_map(|step| super::strike(step as f32 * 0.05, frequency))
                .collect::<Vec<_>>()
        };
        let (rare, usual, often) = (strikes(0.1), strikes(0.5), strikes(1.0));
        assert!(rare.len() < usual.len() && usual.len() < often.len());
        assert!(strikes(0.0).is_empty());
        // Each strike draws its own power.
        let powers: std::collections::BTreeSet<u32> = usual
            .iter()
            .map(|(_, power)| (power * 100.0) as u32)
            .collect();
        assert!(powers.len() > 8, "{powers:?}");
        assert!(usual.iter().all(|(fading, power)| {
            (0.0..=1.0).contains(fading) && (0.4..=1.7).contains(power)
        }));
    }

    #[test]
    fn no_blur_reads_the_sharp_capture() {
        assert!(blur_level(0.0, 9) < 0.0);
        assert!(blur_level(0.25, 9) < 0.0);
        assert!(blur_level(f32::NAN, 9) < 0.0);
    }

    #[test]
    fn the_blur_level_grows_with_the_deviation_and_stays_in_the_chain() {
        let levels = [0.5, 1.0, 1.5, 3.0, 8.0, 16.0, 40.0, 250.0].map(|d| blur_level(d, 9));
        assert!(levels.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(levels[0], 0.0);
        // Twice the deviation is one level further.
        assert!((blur_level(16.0, 9) - blur_level(8.0, 9) - 1.0).abs() < 1e-4);
        assert_eq!(blur_level(250.0, 9), 8.0);
        assert_eq!(blur_level(250.0, 3), 2.0);
    }

    #[test]
    fn the_blur_level_is_continuous_where_the_first_level_starts() {
        let first = 2.0 * super::LEVEL_DEVIATION;
        assert!((blur_level(first - 1e-3, 9) - blur_level(first + 1e-3, 9)).abs() < 1e-2);
    }
}

/// Several patterns at once.
#[cfg(test)]
mod pattern_sets {
    use crate::material_surface::{GlassProbeSettings, MotionPattern as P, MotionPatterns};

    fn glass() -> GlassProbeSettings {
        GlassProbeSettings {
            neon: true,
            motion_enabled: true,
            motion_amount: 3.0,
            motion_frequency: 0.6,
            motion_intensity: 1.3,
            ..GlassProbeSettings::DEFAULT
        }
    }

    /// The constants a single pattern gives the shader, recorded from the one-pattern code before
    /// patterns could be combined: neon light, neon moves (two colors), wash moves (two colors),
    /// wash light. A set of one gives them again, to the bit.
    #[rustfmt::skip]
    const TODAY: &[(P, f32, [[f32; 4]; 6])] = &[
        (P::Drift, 0.0, [[0.08, 0.96, 1.0, 1.0], [-0.0, -0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [-0.0, -0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Drift, 0.37, [[0.08, 0.96, 1.0, 1.0], [-1.0848464, -0.19527236, 1.0, 1.8], [1.0848464, 0.19527236, 1.0, 0.0], [-1.0848464, -0.19527236, 1.09, 4.7701325], [1.0848464, 0.19527236, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Drift, 1.1, [[0.08, 0.96, 1.0, 1.0], [-2.6736221, -0.481252, 1.0, 1.8], [2.6736221, 0.481252, 1.0, 0.0], [-2.6736221, -0.481252, 1.09, 4.7701325], [2.6736221, 0.481252, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Drift, 2.9, [[0.08, 0.96, 1.0, 1.0], [-0.7177477, -0.12919459, 1.0, 1.8], [0.7177477, 0.12919459, 1.0, 0.0], [-0.7177477, -0.12919459, 1.09, 4.7701325], [0.7177477, 0.12919459, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Drift, 7.3, [[0.08, 0.96, 1.0, 1.0], [-2.5513103, -0.45923588, 1.0, 1.8], [2.5513103, 0.45923588, 1.0, 0.0], [-2.5513103, -0.45923588, 1.09, 4.7701325], [2.5513103, 0.45923588, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Drift, 13.75, [[0.08, 0.96, 1.0, 1.0], [-2.7779472, -0.5000305, 1.0, 1.8], [2.7779472, 0.5000305, 1.0, 0.0], [-2.7779472, -0.5000305, 1.09, 4.7701325], [2.7779472, 0.5000305, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Drift, 41.2, [[0.08, 0.96, 1.0, 1.0], [1.0548465, 0.18987238, 1.0, 1.8], [-1.0548465, -0.18987238, 1.0, 0.0], [1.0548465, 0.18987238, 1.09, 4.7701325], [-1.0548465, -0.18987238, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Orbit, 0.0, [[0.08, 0.96, 1.0, 1.0], [-0.0, -2.01, 1.0, 1.8], [0.0, 2.01, 1.0, 0.0], [-0.0, -2.01, 1.09, 4.7701325], [0.0, 2.01, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Orbit, 0.37, [[0.08, 0.96, 1.0, 1.0], [-1.0848464, -1.9371259, 1.0, 1.8], [1.0848464, 1.9371259, 1.0, 0.0], [-1.0848464, -1.9371259, 1.09, 4.7701325], [1.0848464, 1.9371259, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Orbit, 1.1, [[0.08, 0.96, 1.0, 1.0], [-2.6736221, -1.3960484, 1.0, 1.8], [2.6736221, 1.3960484, 1.0, 0.0], [-2.6736221, -1.3960484, 1.09, 4.7701325], [2.6736221, 1.3960484, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Orbit, 2.9, [[0.08, 0.96, 1.0, 1.0], [-0.7177477, 1.0440887, 1.0, 1.8], [0.7177477, -1.0440887, 1.0, 0.0], [-0.7177477, 1.0440887, 1.09, 4.7701325], [0.7177477, -1.0440887, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Orbit, 7.3, [[0.08, 0.96, 1.0, 1.0], [-2.5513103, -1.1623307, 1.0, 1.8], [2.5513103, 1.1623307, 1.0, 0.0], [-2.5513103, -1.1623307, 1.09, 4.7701325], [2.5513103, 1.1623307, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Orbit, 13.75, [[0.08, 0.96, 1.0, 1.0], [-2.7779472, 1.6443516, 1.0, 1.8], [2.7779472, -1.6443516, 1.0, 0.0], [-2.7779472, 1.6443516, 1.09, 4.7701325], [2.7779472, -1.6443516, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Orbit, 41.2, [[0.08, 0.96, 1.0, 1.0], [1.0548465, -0.45994103, 1.0, 1.8], [-1.0548465, 0.45994103, 1.0, 0.0], [1.0548465, -0.45994103, 1.09, 4.7701325], [-1.0548465, 0.45994103, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Flow, 0.0, [[0.08, 0.96, 1.0, 1.0], [0.9718989, -2.7990816, 0.97896326, 1.8], [0.9718989, 0.9209184, 1.0210367, 0.0], [0.9718989, -2.7990816, 1.0689633, 4.7701325], [0.9718989, 0.9209184, 1.1110368, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Flow, 0.37, [[0.08, 0.96, 1.0, 1.0], [0.11824755, -2.7997608, 0.9805308, 1.8], [1.8073637, 0.92839426, 1.0223624, 0.0], [0.11824755, -2.7997608, 1.0705308, 4.7701325], [1.8073637, 0.92839426, 1.1123624, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Flow, 1.1, [[0.08, 0.96, 1.0, 1.0], [-1.2260623, -2.5168703, 0.98426074, 1.8], [3.0110762, 0.69849676, 1.0242116, 0.0], [-1.2260623, -2.5168703, 1.0742608, 4.7701325], [3.0110762, 0.69849676, 1.1142117, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Flow, 2.9, [[0.08, 0.96, 1.0, 1.0], [-0.5866636, -0.74458975, 0.9960417, 1.8], [1.5148087, -0.73104763, 1.0240929, 0.0], [-0.5866636, -0.74458975, 1.0860418, 4.7701325], [1.5148087, -0.73104763, 1.114093, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Flow, 7.3, [[0.08, 0.96, 1.0, 1.0], [-2.9311404, -0.020965833, 1.0224698, 1.8], [1.172977, 0.22379364, 1.0006148, 0.0], [-2.9311404, -0.020965833, 1.1124698, 4.7701325], [1.172977, 0.22379364, 1.0906148, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Flow, 13.75, [[0.08, 0.96, 1.0, 1.0], [-1.0078255, 1.8974146, 1.0038371, 1.8], [1.7199863, -0.019661678, 0.9759401, 0.0], [-1.0078255, 1.8974146, 1.0938371, 4.7701325], [1.7199863, -0.019661678, 1.0659401, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Flow, 41.2, [[0.08, 0.96, 1.0, 1.0], [-0.41002247, -0.8912768, 0.9750283, 1.8], [-1.3282882, 2.7669768, 1.0093108, 0.0], [-0.41002247, -0.8912768, 1.0650283, 4.7701325], [-1.3282882, 2.7669768, 1.0993109, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Random, 0.0, [[0.08, 0.96, 1.0, 1.0], [1.4136713, -0.9887532, 1.0, 1.8], [1.4136713, 0.9887532, 1.0, 0.0], [1.4136713, -0.9887532, 1.09, 4.7701325], [1.4136713, 0.9887532, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Random, 0.37, [[0.08, 0.96, 1.0, 1.0], [0.16913009, -0.94854605, 1.0, 1.8], [2.3973985, 1.8795514, 1.0, 0.0], [0.16913009, -0.94854605, 1.09, 4.7701325], [2.3973985, 1.8795514, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Random, 1.1, [[0.08, 0.96, 1.0, 1.0], [-0.6146836, 0.0010948777, 1.0, 1.8], [1.4063456, 2.4360657, 1.0, 0.0], [-0.6146836, 0.0010948777, 1.09, 4.7701325], [1.4063456, 2.4360657, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Random, 2.9, [[0.08, 0.96, 1.0, 1.0], [-2.0134113, 2.2221088, 1.0, 1.8], [-0.7250489, -0.15777643, 1.0, 0.0], [-2.0134113, 2.2221088, 1.09, 4.7701325], [-0.7250489, -0.15777643, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Random, 7.3, [[0.08, 0.96, 1.0, 1.0], [-2.2975824, -2.0255117, 1.0, 1.8], [0.5043827, 1.3408386, 1.0, 0.0], [-2.2975824, -2.0255117, 1.09, 4.7701325], [0.5043827, 1.3408386, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Random, 13.75, [[0.08, 0.96, 1.0, 1.0], [-0.6088752, -2.5184767, 1.0, 1.8], [-2.017264, -0.29748803, 1.0, 0.0], [-0.6088752, -2.5184767, 1.09, 4.7701325], [-2.017264, -0.29748803, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Random, 41.2, [[0.08, 0.96, 1.0, 1.0], [0.9976007, 2.0659175, 1.0, 1.8], [-2.3299363, -0.97660893, 1.0, 0.0], [0.9976007, 2.0659175, 1.09, 4.7701325], [-2.3299363, -0.97660893, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Zap, 0.0, [[0.08, 0.96, 1.0, 0.7755469], [0.32083595, -0.04990781, 1.0, 1.8], [0.12614062, 0.052375786, 1.0, 0.0], [0.32083595, -0.04990781, 1.09, 4.7701325], [0.12614062, 0.052375786, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.2714414]]),
        (P::Zap, 0.37, [[0.08, 0.96, 1.0, 0.93296874], [-0.43875, 0.22531639, 1.0, 1.8], [-0.46560058, 0.03884765, 1.0, 0.0], [-0.43875, 0.22531639, 1.09, 4.7701325], [-0.46560058, 0.03884765, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.32653904]]),
        (P::Zap, 1.1, [[0.08, 0.96, 1.0, 0.9004688], [-0.1828125, -0.17549998, 1.0, 1.8], [0.8226562, 0.09140625, 1.0, 0.0], [-0.1828125, -0.17549998, 1.09, 4.7701325], [0.8226562, 0.09140625, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.3151641]]),
        (P::Zap, 2.9, [[0.08, 0.96, 1.0, 0.74533206], [0.24451172, 0.027421875, 1.0, 1.8], [1.1060156, -0.13528123, 1.0, 0.0], [0.24451172, 0.027421875, 1.09, 4.7701325], [1.1060156, -0.13528123, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.26086622]]),
        (P::Zap, 7.3, [[0.08, 0.96, 1.0, 0.99492186], [-0.045246094, -0.0035648437, 1.0, 1.8], [0.047988284, 0.056009177, 1.0, 0.0], [-0.045246094, -0.0035648437, 1.09, 4.7701325], [0.047988284, 0.056009177, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.34822264]]),
        (P::Zap, 13.75, [[0.08, 0.96, 1.0, 0.7989063], [0.45703122, 0.060328122, 1.0, 1.8], [0.09140625, 0.06352734, 1.0, 0.0], [0.45703122, 0.060328122, 1.09, 4.7701325], [0.09140625, 0.06352734, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.27961722]]),
        (P::Zap, 41.2, [[0.08, 0.96, 1.0, 0.94820315], [0.07952344, -0.03496289, 1.0, 1.8], [-0.25125295, 0.022211717, 1.0, 0.0], [0.07952344, -0.03496289, 1.09, 4.7701325], [-0.25125295, 0.022211717, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.3318711]]),
        (P::Flicker, 0.0, [[0.08, 0.96, 1.0, 0.922], [0.0, 0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.3227]]),
        (P::Flicker, 0.37, [[0.08, 0.96, 1.0, 0.907391], [0.0, 0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.31758684]]),
        (P::Flicker, 1.1, [[0.08, 0.96, 1.0, 0.8863122], [0.0, 0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.31020927]]),
        (P::Flicker, 2.9, [[0.08, 0.96, 1.0, 0.0], [0.0, 0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.0]]),
        (P::Flicker, 7.3, [[0.08, 0.96, 1.0, 0.0], [0.0, 0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.0]]),
        (P::Flicker, 13.75, [[0.08, 0.96, 1.0, 0.0], [0.0, 0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.0]]),
        (P::Flicker, 41.2, [[0.08, 0.96, 1.0, 1.0], [0.0, 0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Lightning, 0.0, [[0.08, 0.96, 1.0, 0.41500002], [-0.0, 0.0, 1.0, 1.8], [0.0, 0.0, 1.0, 0.0], [-0.0, 0.0, 1.09, 4.7701325], [0.0, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.14525001]]),
        (P::Lightning, 0.37, [[0.08, 0.96, 1.0, 0.41500002], [-0.05424232, 0.0, 1.0, 1.8], [0.05424232, 0.0, 1.0, 0.0], [-0.05424232, 0.0, 1.09, 4.7701325], [0.05424232, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.14525001]]),
        (P::Lightning, 1.1, [[0.08, 0.96, 1.0, 0.41500002], [-0.1336811, 0.0, 1.0, 1.8], [0.1336811, 0.0, 1.0, 0.0], [-0.1336811, 0.0, 1.09, 4.7701325], [0.1336811, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.14525001]]),
        (P::Lightning, 2.9, [[0.08, 0.96, 1.0, 0.41500002], [-0.035887387, 0.0, 1.0, 1.8], [0.035887387, 0.0, 1.0, 0.0], [-0.035887387, 0.0, 1.09, 4.7701325], [0.035887387, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.14525001]]),
        (P::Lightning, 7.3, [[0.08, 0.96, 1.0, 0.69566756], [-0.78537524, 0.19018337, 1.0053917, 1.8], [0.6602712, 0.47324702, 1.0053917, 0.0], [-0.78537524, 0.19018337, 1.0953918, 4.7701325], [0.6602712, 0.47324702, 1.0953918, 4.7701325], [0.08, 0.96, 1.0, 0.24348365]]),
        (P::Lightning, 13.75, [[0.08, 0.96, 1.0, 0.41500002], [-0.13889736, 0.0, 1.0, 1.8], [0.13889736, 0.0, 1.0, 0.0], [-0.13889736, 0.0, 1.09, 4.7701325], [0.13889736, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.14525001]]),
        (P::Lightning, 41.2, [[0.08, 0.96, 1.0, 0.41500002], [0.05274233, 0.0, 1.0, 1.8], [-0.05274233, 0.0, 1.0, 0.0], [0.05274233, 0.0, 1.09, 4.7701325], [-0.05274233, 0.0, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.14525001]]),
        (P::Depth, 0.0, [[0.08, 0.96, 1.0, 1.0], [-0.0, -0.48, 1.0, 1.8], [0.0, 0.48, 1.0, 0.0], [-0.0, -0.48, 1.09, 4.7701325], [0.0, 0.48, 1.09, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Depth, 0.37, [[0.08, 0.96, 1.0, 1.0], [-0.2386662, -0.4653263, 1.0198889, 1.8], [0.2386662, 0.4653263, 1.0198889, 0.0], [-0.2386662, -0.4653263, 1.1098889, 4.7701325], [0.2386662, 0.4653263, 1.1098889, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Depth, 1.1, [[0.08, 0.96, 1.0, 1.0], [-0.5881969, -0.35543427, 1.0490164, 1.8], [0.5881969, 0.35543427, 1.0490164, 0.0], [-0.5881969, -0.35543427, 1.1390164, 4.7701325], [0.5881969, 0.35543427, 1.1390164, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Depth, 2.9, [[0.08, 0.96, 1.0, 1.0], [-0.15790449, 0.17456119, 1.0131587, 1.8], [0.15790449, -0.17456119, 1.0131587, 0.0], [-0.15790449, 0.17456119, 1.1031587, 4.7701325], [0.15790449, -0.17456119, 1.1031587, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Depth, 7.3, [[0.08, 0.96, 1.0, 1.0], [-0.56128824, -0.0852783, 1.046774, 1.8], [0.56128824, 0.0852783, 1.046774, 0.0], [-0.56128824, -0.0852783, 1.1367741, 4.7701325], [0.56128824, 0.0852783, 1.1367741, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Depth, 13.75, [[0.08, 0.96, 1.0, 1.0], [-0.61114836, 0.46922573, 1.0509291, 1.8], [0.61114836, -0.46922573, 1.0509291, 0.0], [-0.61114836, 0.46922573, 1.1409291, 4.7701325], [0.61114836, -0.46922573, 1.1409291, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
        (P::Depth, 41.2, [[0.08, 0.96, 1.0, 1.0], [0.23206623, 0.37613544, 0.98066115, 1.8], [-0.23206623, -0.37613544, 0.98066115, 0.0], [0.23206623, 0.37613544, 1.0706612, 4.7701325], [-0.23206623, -0.37613544, 1.0706612, 4.7701325], [0.08, 0.96, 1.0, 0.35]]),
    ];

    #[test]
    fn a_single_pattern_gives_the_constants_of_today() {
        assert_eq!(TODAY.len(), 8 * 7);
        for (pattern, phase, expected) in TODAY {
            let mut glass = glass();
            glass.motion_patterns = MotionPatterns::only(*pattern);
            let s = super::stages(&glass, *phase, 6);
            let got = [
                s.neon_primary,
                s.neon_move_primary,
                s.neon_move_secondary,
                s.motion_move_primary,
                s.motion_move_secondary,
                s.motion_primary,
            ];
            for (row, (got, expected)) in got.iter().zip(expected).enumerate() {
                for (g, e) in got.iter().zip(expected) {
                    assert_eq!(
                        g.to_bits(),
                        e.to_bits(),
                        "{pattern:?} at {phase}, row {row}: {got:?} != {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_reach_of_a_pattern_bounds_its_slides() {
        for intensity in [0.0, 1.0, 2.0] {
            let mut glass = glass();
            glass.motion_amount = 10.0;
            glass.motion_intensity = intensity;
            glass.motion_frequency = 1.0;
            for pattern in P::ALL {
                let [rx, ry] = super::motion_reach(pattern, &glass);
                for step in 0..4000 {
                    let phase = step as f32 * 0.031;
                    for channel in [-1.0, 1.0] {
                        let [dx, dy, _] = super::motion_move(pattern, phase, &glass, 0.15, channel);
                        assert!(dx.abs() <= rx + 1e-4, "{pattern:?} x {dx} > {rx}");
                        assert!(dy.abs() <= ry + 1e-4, "{pattern:?} y {dy} > {ry}");
                    }
                }
            }
        }
    }

    /// Eight patterns at once travel no further than the farthest-reaching single pattern can:
    /// the bound is a factor 1.
    #[test]
    fn every_pattern_at_once_stays_within_the_farthest_single_reach() {
        let mut glass = glass();
        glass.motion_amount = 40.0;
        glass.motion_intensity = 2.0;
        glass.motion_frequency = 1.0;
        let all: MotionPatterns = P::ALL.into_iter().collect();
        let single = P::ALL
            .into_iter()
            .map(|pattern| super::motion_reach(pattern, &glass))
            .fold([0.0f32; 2], |[x, y], [rx, ry]| [x.max(rx), y.max(ry)]);
        let calm: MotionPatterns = [P::Drift, P::Orbit, P::Flow].into_iter().collect();
        let calm_reach = super::motion_reach(P::Flow, &glass);
        for step in 0..4000 {
            let phase = step as f32 * 0.029;
            for channel in [-1.0, 1.0] {
                let [dx, dy, zoom] = super::motion_move_set(all, phase, &glass, 0.15, channel);
                assert!(dx.abs() <= single[0] && dy.abs() <= single[1], "{dx} {dy}");
                assert!(zoom >= 0.25 && zoom.is_finite());
                // Without a fit, the reach is that of the calm patterns chosen.
                let [dx, dy, _] = super::motion_move_set(calm, phase, &glass, 0.15, channel);
                assert!(dx.abs() <= calm_reach[0] && dy.abs() <= calm_reach[1]);
            }
        }
    }

    #[test]
    fn slides_add_up_and_zooms_and_lights_multiply() {
        let glass = glass();
        let pair: MotionPatterns = [P::Drift, P::Depth].into_iter().collect();
        let phase = 0.05;
        let drift = super::motion_move(P::Drift, phase, &glass, 0.15, 1.0);
        let depth = super::motion_move(P::Depth, phase, &glass, 0.15, 1.0);
        let both = super::motion_move_set(pair, phase, &glass, 0.15, 1.0);
        // Small slides add up (the bound is nearly straight near rest).
        assert!((both[0] - (drift[0] + depth[0])).abs() < 0.01, "{both:?}");
        let own: f32 = 1.0 + 0.15 * 0.6;
        assert!((both[2] - drift[2] * depth[2] / own).abs() < 1e-6);
        let fits: MotionPatterns = [P::Flicker, P::Lightning].into_iter().collect();
        for step in 0..200 {
            let phase = step as f32 * 0.07;
            let product = super::motion_gain(P::Flicker, phase, 0.6, 1.3)
                * super::motion_gain(P::Lightning, phase, 0.6, 1.3);
            assert_eq!(super::motion_gain_set(fits, phase, 0.6, 1.3), product);
        }
    }

    /// Without the wash, its moves are not computed: an extinguished Chromatic motion costs nothing
    /// for any set of patterns.
    #[test]
    fn a_hidden_wash_does_not_move() {
        let mut glass = glass();
        glass.motion_enabled = false;
        glass.motion_patterns = P::ALL.into_iter().collect();
        let s = super::stages(&glass, 3.3, 6);
        assert_eq!(&s.motion_move_primary[..3], &[0.0, 0.0, 1.0]);
        assert_eq!(s.motion_primary[3], 0.0);
    }
}
