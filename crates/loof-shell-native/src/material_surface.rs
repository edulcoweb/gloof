use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, HTCAPTION, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SWP_NOZORDER, SetWindowPos, WM_CAPTURECHANGED, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY,
    WM_NCLBUTTONDOWN,
};

use windows::Foundation::{Size, TimeSpan};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionGraphicsDevice, CompositionSurfaceBrush, Compositor,
    ContainerVisual, SpriteVisual, VisualCollection,
};
use windows::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D1_ALPHA_MODE_IGNORE, D2D1_BORDER_MODE_HARD, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_PROPERTIES1, D2D1_EXTEND_MODE_CLAMP, D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED,
    D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION,
    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_IMAGE_BRUSH_PROPERTIES,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT,
    D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Bitmap1, ID2D1Brush,
    ID2D1DeviceContext, ID2D1Factory, ID2D1Image, ID2D1ImageBrush, ID2D1PathGeometry,
};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositionGraphicsDeviceInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::HSTRING;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::capture::{
    CaptureConsumer, CaptureDevice, POSE_SPEED_BAR_GAIN, PoseStalenessTelemetry,
    dwm_probe_requested, now_qpc_100ns, pose_damping_tau_ms, pose_delay_100ns, pose_grid_requested,
    pose_lead_100ns, pose_owned_drag_requested, pose_poll_interval, pose_vsync_requested,
    sample_presentation_timing,
};
use crate::composition::GlassGeometry;
use crate::glass_pass::{self, GlassPass, Layers, LiquidEdge, SharedContent, SharedStats};
use crate::material_geometry::Hill;

const PROBE_ENV: &str = "LOOF_MATERIAL_SURFACE_PROBE";
const RENDER_ENV: &str = "LOOF_CAPTURE_RENDER";
const BLUR_RADIUS_ENV: &str = "LOOF_CAPTURE_BLUR_RADIUS";
const GLASS_REFRACTION_ENV: &str = "LOOF_CAPTURE_GLASS_REFRACTION";

pub fn probe_requested_for(kind: &str) -> bool {
    std::env::var(PROBE_ENV).is_ok_and(|value| {
        value.split(',').map(str::trim).any(|candidate| {
            candidate.eq_ignore_ascii_case("all") || candidate.eq_ignore_ascii_case(kind)
        })
    })
}

// The Glass settings are a few hundred bytes of plain floats, copied once a frame at most: boxing
// them would only add an allocation.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum RenderMode {
    Mire,
    Off,
    Raw,
    Blur(f32),
    Glass(GlassProbeSettings),
}

impl RenderMode {
    /// A Glass whose Chromatic motion runs: it follows every frame of the capture.
    fn runs_motion(&self) -> bool {
        matches!(self, Self::Glass(settings) if settings.motion_animated)
    }

    /// A Glass that runs a wind, rain or lightning without a Chromatic motion: the clock
    /// of the weather redraws it ([`WEATHER_FRAME`]).
    fn runs_weather(&self) -> bool {
        matches!(
            self,
            Self::Glass(settings) if !settings.motion_animated
                && (settings.wind.is_on() || settings.weather.is_on())
        )
    }
}

/// The pace of the clock of the weather: the drops, the strikes and the gusts are drawn 30
/// times a second, whatever the screen's rate. The glass still follows every capture frame that
/// changes behind it.
const WEATHER_FRAME: Duration = Duration::from_nanos(1_000_000_000 / 30);

/// The clock of the weather of a surface, until the surface is gone or its glass runs no
/// weather any more. It draws the reserve, never a fresh copy of the screen: what is behind the
/// glass comes with the capture frames that change it.
fn run_weather_clock(weak: &std::sync::Weak<MaterialSurfaceInner>) {
    let mut next = Instant::now() + WEATHER_FRAME;
    loop {
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        next = (next + WEATHER_FRAME).max(Instant::now());
        let Some(inner) = weak.upgrade() else {
            return;
        };
        if !inner.runs_weather() {
            inner.weather_clock.store(false, Ordering::Release);
            // The weather came back between the check and the store: this thread goes on, unless
            // another one has started since.
            if inner.runs_weather() && !inner.weather_clock.swap(true, Ordering::AcqRel) {
                continue;
            }
            return;
        }
        if !inner.fed.load(Ordering::Acquire) || inner.held.load(Ordering::Relaxed) {
            continue;
        }
        let drawn_lately = inner
            .last_drawn
            .lock()
            .ok()
            .and_then(|at| *at)
            .is_some_and(|at| at.elapsed() < WEATHER_FRAME * 3 / 4);
        if !drawn_lately {
            inner.redraw_shape();
        }
    }
}

/// The lens of a Custom Glass as the shader pass draws it: every field is a constant of
/// the shader, so none of them rebuilds anything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassLens {
    /// Width of the curved rim, pixels.
    pub depth: f32,
    /// How the bend spreads over that width: 0 hugs the edge, 1 is even across it.
    pub curve: f32,
    /// Bend of a thin ring at the very edge, the other way, pixels.
    pub outer_ring: f32,
    /// Share of the bend added for red and removed for blue.
    pub dispersion: f32,
    pub magnify: f32,
    /// How much wider an area the Glass shows, drawn into its bounds: 0.1 is 10 % more
    /// around it. 0: what is behind stays in place.
    pub thickness: f32,
    pub saturation: f32,
    /// Darkest tone the background may show through the Glass.
    pub light_floor: f32,
    /// Strength and thickness, in pixels, of the light caught by the edge.
    pub rim: f32,
    pub rim_width: f32,
    pub dark_edge: f32,
    pub light_spill: f32,
    pub inner_glow: f32,
    pub inner_shade: f32,
}

impl GlassLens {
    /// The defaults of the registry.
    pub const DEFAULT: Self = Self {
        depth: 14.0,
        curve: 0.0,
        outer_ring: 0.0,
        dispersion: 0.3,
        magnify: 1.0,
        thickness: 0.0,
        saturation: 1.0,
        light_floor: 0.0,
        rim: 0.5,
        rim_width: 1.2,
        dark_edge: 0.3,
        light_spill: 0.0,
        inner_glow: 0.15,
        inner_shade: 0.1,
    };

    fn is_valid(self) -> bool {
        let within =
            |value: f32, low: f32, high: f32| value.is_finite() && (low..=high).contains(&value);
        within(self.depth, 0.0, 60.0)
            && within(self.curve, 0.0, 1.0)
            && within(self.outer_ring, 0.0, 20.0)
            && within(self.dispersion, 0.0, 1.0)
            && within(self.magnify, 1.0, 2.0)
            && within(self.thickness, 0.0, 0.5)
            && within(self.saturation, 0.0, 2.0)
            && within(self.light_floor, 0.0, 1.0)
            && within(self.rim, 0.0, 1.0)
            && within(self.rim_width, 0.5, 6.0)
            && within(self.dark_edge, 0.0, 1.0)
            && within(self.light_spill, 0.0, 1.0)
            && within(self.inner_glow, 0.0, 1.0)
            && within(self.inner_shade, 0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassProbeSettings {
    pub blur_radius: f32,
    /// How far the rim moves what it shows, pixels.
    pub refraction: f32,
    pub lens: GlassLens,
    pub neon: bool,
    pub neon_intensity: f32,
    pub neon_sensitivity: f32,
    pub neon_softness: f32,
    pub neon_separation: f32,
    pub neon_primary: [f32; 3],
    pub neon_secondary: [f32; 3],
    pub motion_enabled: bool,
    pub motion_animated: bool,
    /// The patterns the motion follows together.
    pub motion_patterns: MotionPatterns,
    pub motion_target: MotionTarget,
    pub motion_amount: f32,
    pub motion_speed: f32,
    /// How often the patterns that act by fits do so, 0 to 1, and how strongly, 0 to 2.
    pub motion_frequency: f32,
    pub motion_intensity: f32,
    pub motion_scale: f32,
    pub motion_fluidity: f32,
    pub motion_mix: f32,
    pub motion_image_preservation: f32,
    pub motion_primary: [f32; 3],
    pub motion_secondary: [f32; 3],
    /// Windy: the wind that runs over the surface; off by default.
    pub wind: Wind,
    /// Windy on Custom Blur: the wind frosts the blur instead of rippling a Glass. Only
    /// [`GlassProbeSettings::frosted`] sets it, with a plain lens that draws a blur.
    pub frost: bool,
    /// The Rain and the Lightning of Weather: the drops and the strikes drawn on the surface;
    /// clear by default.
    pub weather: Weather,
}

/// The Rain and the Lightning of Weather: what the glass pass draws of the weather.
pub use loof_style::weather::Weather;

/// Windy: the wind that runs over the glass, its three settings and its clock.
pub use crate::wind::Wind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionPattern {
    Drift,
    Orbit,
    Flow,
    Random,
    Zap,
    Depth,
    Flicker,
    Lightning,
}

impl MotionPattern {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "drift" => Some(Self::Drift),
            "orbit" => Some(Self::Orbit),
            "flow" => Some(Self::Flow),
            "random" => Some(Self::Random),
            "zap" => Some(Self::Zap),
            "depth" => Some(Self::Depth),
            "flicker" => Some(Self::Flicker),
            "lightning" => Some(Self::Lightning),
            _ => None,
        }
    }

    /// Every pattern, in the order of the registry's values.
    pub const ALL: [Self; 8] = [
        Self::Drift,
        Self::Orbit,
        Self::Flow,
        Self::Random,
        Self::Zap,
        Self::Flicker,
        Self::Lightning,
        Self::Depth,
    ];

    const fn bit(self) -> u8 {
        match self {
            Self::Drift => 1,
            Self::Orbit => 1 << 1,
            Self::Flow => 1 << 2,
            Self::Random => 1 << 3,
            Self::Zap => 1 << 4,
            Self::Flicker => 1 << 5,
            Self::Lightning => 1 << 6,
            Self::Depth => 1 << 7,
        }
    }
}

/// The patterns Chromatic motion follows together: their slides add up, their zooms and
/// lights multiply (`glass_pass::stages`).
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct MotionPatterns(u8);

impl MotionPatterns {
    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn only(pattern: MotionPattern) -> Self {
        Self(pattern.bit())
    }

    pub fn with(self, pattern: MotionPattern) -> Self {
        Self(self.0 | pattern.bit())
    }

    pub fn contains(self, pattern: MotionPattern) -> bool {
        self.0 & pattern.bit() != 0
    }

    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The patterns of the set, in the order of [`MotionPattern::ALL`].
    pub fn iter(self) -> impl Iterator<Item = MotionPattern> {
        MotionPattern::ALL
            .into_iter()
            .filter(move |pattern| self.contains(*pattern))
    }
}

impl From<MotionPattern> for MotionPatterns {
    fn from(pattern: MotionPattern) -> Self {
        Self::only(pattern)
    }
}

impl FromIterator<MotionPattern> for MotionPatterns {
    fn from_iter<I: IntoIterator<Item = MotionPattern>>(patterns: I) -> Self {
        patterns
            .into_iter()
            .fold(Self::empty(), |set, pattern| set.with(pattern))
    }
}

impl std::fmt::Debug for MotionPatterns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionTarget {
    Background,
    Neon,
    Both,
}

impl MotionTarget {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "background" => Some(Self::Background),
            "neon" => Some(Self::Neon),
            "both" => Some(Self::Both),
            _ => None,
        }
    }
}

impl GlassLens {
    fn blended(self, to: Self, progress: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * progress;
        Self {
            depth: mix(self.depth, to.depth),
            curve: mix(self.curve, to.curve),
            outer_ring: mix(self.outer_ring, to.outer_ring),
            dispersion: mix(self.dispersion, to.dispersion),
            magnify: mix(self.magnify, to.magnify),
            thickness: mix(self.thickness, to.thickness),
            saturation: mix(self.saturation, to.saturation),
            light_floor: mix(self.light_floor, to.light_floor),
            rim: mix(self.rim, to.rim),
            rim_width: mix(self.rim_width, to.rim_width),
            dark_edge: mix(self.dark_edge, to.dark_edge),
            light_spill: mix(self.light_spill, to.light_spill),
            inner_glow: mix(self.inner_glow, to.inner_glow),
            inner_shade: mix(self.inner_shade, to.inner_shade),
        }
    }
}

impl GlassProbeSettings {
    /// The defaults of the registry.
    pub const DEFAULT: Self = Self {
        blur_radius: 0.25,
        refraction: 3.5,
        lens: GlassLens::DEFAULT,
        neon: false,
        neon_intensity: 1.0,
        neon_sensitivity: 0.9,
        neon_softness: 1.25,
        neon_separation: 1.5,
        neon_primary: [0.08, 0.96, 1.0],
        neon_secondary: [1.0, 0.08, 0.78],
        motion_enabled: false,
        motion_animated: false,
        motion_patterns: MotionPatterns::only(MotionPattern::Orbit),
        motion_target: MotionTarget::Both,
        motion_amount: 1.8,
        motion_speed: 0.75,
        motion_frequency: 0.5,
        motion_intensity: 1.0,
        motion_scale: 0.15,
        motion_fluidity: 0.2,
        motion_mix: 0.35,
        motion_image_preservation: 1.0,
        motion_primary: [0.08, 0.96, 1.0],
        motion_secondary: [1.0, 0.08, 0.78],
        wind: Wind::OFF,
        frost: false,
        weather: Weather::CLEAR,
    };

    /// A Custom Blur of `blur_radius` px that the wind of Windy frosts: the pass draws it
    /// with a lens that bends nothing and catches no light, so that it is the blur as Direct2D draws
    /// it, plus the frost the gusts carry.
    pub fn frosted(blur_radius: f32, wind: Wind) -> Self {
        Self {
            blur_radius,
            refraction: 0.0,
            lens: GlassLens {
                depth: 0.0,
                dispersion: 0.0,
                rim: 0.0,
                dark_edge: 0.0,
                inner_glow: 0.0,
                inner_shade: 0.0,
                ..GlassLens::DEFAULT
            },
            wind,
            frost: true,
            ..Self::DEFAULT
        }
    }

    /// The Glass `progress` of the way from this one to `to`. Every amount is a constant of the
    /// shader, so it blends; a switch or a choice (Neon contours, Chromatic motion, its pattern)
    /// cannot, and turns at the half. A stage that comes or goes fades with its strength. Both ends
    /// are the two Glasses as they are.
    pub fn blended(self, to: Self, progress: f32) -> Self {
        if progress.is_nan() || progress <= 0.0 {
            return self;
        }
        if progress >= 1.0 {
            return to;
        }
        let mix = |from: f32, to: f32| from + (to - from) * progress;
        let mix3 = |from: [f32; 3], to: [f32; 3]| {
            [
                mix(from[0], to[0]),
                mix(from[1], to[1]),
                mix(from[2], to[2]),
            ]
        };
        let half = if progress >= 0.5 { to } else { self };
        // A stage that is off counts for nothing, whatever strength it kept.
        let strength = |on: bool, value: f32| if on { value } else { 0.0 };
        Self {
            blur_radius: mix(self.blur_radius, to.blur_radius),
            refraction: mix(self.refraction, to.refraction),
            lens: self.lens.blended(to.lens, progress),
            neon: self.neon || to.neon,
            neon_intensity: mix(
                strength(self.neon, self.neon_intensity),
                strength(to.neon, to.neon_intensity),
            ),
            neon_sensitivity: mix(self.neon_sensitivity, to.neon_sensitivity),
            neon_softness: mix(self.neon_softness, to.neon_softness),
            neon_separation: mix(self.neon_separation, to.neon_separation),
            neon_primary: mix3(self.neon_primary, to.neon_primary),
            neon_secondary: mix3(self.neon_secondary, to.neon_secondary),
            motion_enabled: self.motion_enabled || to.motion_enabled,
            motion_animated: self.motion_animated || to.motion_animated,
            motion_patterns: half.motion_patterns,
            motion_target: half.motion_target,
            motion_amount: mix(self.motion_amount, to.motion_amount),
            motion_speed: half.motion_speed,
            motion_frequency: mix(self.motion_frequency, to.motion_frequency),
            motion_intensity: mix(self.motion_intensity, to.motion_intensity),
            motion_scale: mix(self.motion_scale, to.motion_scale),
            motion_fluidity: mix(self.motion_fluidity, to.motion_fluidity),
            motion_mix: mix(
                strength(self.motion_enabled, self.motion_mix),
                strength(to.motion_enabled, to.motion_mix),
            ),
            motion_image_preservation: mix(
                if self.motion_enabled {
                    self.motion_image_preservation
                } else {
                    1.0
                },
                if to.motion_enabled {
                    to.motion_image_preservation
                } else {
                    1.0
                },
            ),
            motion_primary: mix3(self.motion_primary, to.motion_primary),
            motion_secondary: mix3(self.motion_secondary, to.motion_secondary),
            wind: self.wind.blended(to.wind, progress),
            frost: half.frost,
            weather: self.weather.blended(to.weather, progress),
        }
    }

    fn is_valid(self) -> bool {
        self.lens.is_valid()
            && self.blur_radius.is_finite()
            && (0.0..=250.0).contains(&self.blur_radius)
            && self.refraction.is_finite()
            && (0.0..=60.0).contains(&self.refraction)
            && self.neon_intensity.is_finite()
            && (0.0..=2.0).contains(&self.neon_intensity)
            && self.neon_sensitivity.is_finite()
            && (0.0..=2.0).contains(&self.neon_sensitivity)
            && self.neon_softness.is_finite()
            && (0.0..=5.0).contains(&self.neon_softness)
            && self.neon_separation.is_finite()
            && (0.0..=8.0).contains(&self.neon_separation)
            && self
                .neon_primary
                .into_iter()
                .all(|value| value.is_finite() && (0.0..=1.0).contains(&value))
            && self
                .neon_secondary
                .into_iter()
                .all(|value| value.is_finite() && (0.0..=1.0).contains(&value))
            && self.motion_amount.is_finite()
            && (0.0..=40.0).contains(&self.motion_amount)
            && self.motion_speed.is_finite()
            && (0.0..=5.0).contains(&self.motion_speed)
            && self.motion_frequency.is_finite()
            && (0.0..=1.0).contains(&self.motion_frequency)
            && self.motion_intensity.is_finite()
            && (0.0..=2.0).contains(&self.motion_intensity)
            && [
                self.motion_scale,
                self.motion_fluidity,
                self.motion_mix,
                self.motion_image_preservation,
            ]
            .into_iter()
            .all(|value| value.is_finite() && (0.0..=1.0).contains(&value))
            && self
                .motion_primary
                .into_iter()
                .chain(self.motion_secondary)
                .all(|value| value.is_finite() && (0.0..=1.0).contains(&value))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialMode {
    Off,
    Wallpaper,
    Raw,
    Blur,
    CustomGlass,
    Acrylic,
    Thin,
    Mica,
    MicaAlt,
}

impl MaterialMode {
    pub fn is_system(self) -> bool {
        matches!(
            self,
            Self::Acrylic | Self::Thin | Self::Mica | Self::MicaAlt
        )
    }
}

/// Regions of a single material: the Dock's capsules, or the pills of an islands Bar. One blurred
/// capture serves all the regions; in Custom Glass, each keeps its own cache.
pub const MAX_REGIONS: usize = 32;

/// Default veil color of the system materials (`#58506e`).
pub const VEIL_DEFAULT_COLOR: (u8, u8, u8) = (88, 80, 110);
/// Default veil strength: the tint opacity of the system material.
pub const VEIL_DEFAULT_STRENGTH: f32 = 0.35;
/// Default veil depth: the luminosity opacity of the system material.
pub const VEIL_DEFAULT_DEPTH: f32 = 0.25;

/// The veil Windows lays over the Acrylic and Thin system materials: a tint color, the
/// tint opacity (`strength`) and the luminosity opacity (`depth`). Mica ignores it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemVeil {
    pub color: (u8, u8, u8),
    pub strength: f32,
    pub depth: f32,
}

impl Default for SystemVeil {
    fn default() -> Self {
        Self {
            color: VEIL_DEFAULT_COLOR,
            strength: VEIL_DEFAULT_STRENGTH,
            depth: VEIL_DEFAULT_DEPTH,
        }
    }
}

impl SystemVeil {
    /// What the acrylic controller receives: `(tint color, tint opacity, luminosity opacity)`, both
    /// opacities clamped to `0..=1` (a non-finite one falls back to its default).
    pub fn controller_values(&self) -> ((u8, u8, u8), f32, f32) {
        let clamp = |value: f32, default: f32| {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                default
            }
        };
        (
            self.color,
            clamp(self.strength, VEIL_DEFAULT_STRENGTH),
            clamp(self.depth, VEIL_DEFAULT_DEPTH),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialSurfaceSpec {
    pub mode: MaterialMode,
    pub blur_radius: f32,
    pub glass: Option<GlassProbeSettings>,
    pub regions: Vec<GlassGeometry>,
    /// The hill of the outline of the first region, sampled at the instant of `regions`:
    /// Blur and Custom Glass cut the first region along it. System materials keep the fixed outline.
    pub hill: Option<Hill>,
    /// The liquid bodies of the other regions: `more_hills[i]` is the outline of region
    /// `i + 1`, a Bar's islands or zones, each with a body of its own. Empty: only the first region
    /// may rise, as a Dock or a popup has it.
    pub more_hills: Vec<Option<Hill>>,
    /// Veil of Acrylic and Thin; ignored by the other materials.
    pub veil: SystemVeil,
}

impl MaterialSurfaceSpec {
    pub fn off() -> Self {
        Self {
            mode: MaterialMode::Off,
            blur_radius: 0.0,
            glass: None,
            regions: Vec::new(),
            hill: None,
            more_hills: Vec::new(),
            veil: SystemVeil::default(),
        }
    }

    /// The same surface without the wind of Windy, for a surface whose capture runs at the
    /// economy cadence: at 4 frames/s the ripples and the crests the gusts whiten read as
    /// a still milky veil that comes and goes. A Custom Glass keeps its lens and its Chromatic
    /// motion, a frosted Custom Blur goes back to the plain blur Direct2D draws.
    pub fn calmed(mut self) -> Self {
        self.glass = match self.glass {
            Some(glass) if glass.frost => None,
            Some(glass) => Some(GlassProbeSettings {
                wind: Wind::OFF,
                ..glass
            }),
            None => None,
        };
        self
    }

    /// The hill of region `index`: the first region's [`Self::hill`], then [`Self::more_hills`].
    pub fn hill_at(&self, index: usize) -> Option<&Hill> {
        hill_at(&self.hill, &self.more_hills, index)
    }

    pub fn is_valid(&self) -> bool {
        let valid_hill = |hill: &Hill| {
            hill.heights.len() <= 4096
                && hill.heights.iter().all(|height| height.is_finite())
                && hill.body.as_ref().is_none_or(|body| {
                    body.ring.len() <= 8192
                        && body.ring.iter().all(|d| d.is_finite())
                        && body.thickness.len() == (body.grid.0 * body.grid.1) as usize
                        && body.thickness.iter().all(|h| h.is_finite())
                        && body.cell > 0.0
                })
        };
        self.blur_radius.is_finite()
            && (0.0..=250.0).contains(&self.blur_radius)
            && self.regions.len() <= MAX_REGIONS
            && self.regions.iter().copied().all(GlassGeometry::is_valid)
            && self.hill.as_ref().is_none_or(valid_hill)
            && self.more_hills.len() < MAX_REGIONS
            && self.more_hills.iter().flatten().all(valid_hill)
            && (self.mode == MaterialMode::Off || !self.regions.is_empty())
            // Custom Glass has its settings; a Custom Blur may only have those of its frost.
            && match self.mode {
                MaterialMode::CustomGlass => self.glass.is_some(),
                MaterialMode::Blur => self.glass.is_none_or(|glass| glass.frost),
                _ => self.glass.is_none(),
            }
            && self.glass.is_none_or(GlassProbeSettings::is_valid)
    }
}

/// The hill of region `index`, from the first region's and the others'.
pub fn hill_at<'a>(
    first: &'a Option<Hill>,
    more: &'a [Option<Hill>],
    index: usize,
) -> Option<&'a Hill> {
    match index {
        0 => first.as_ref(),
        _ => more.get(index - 1).and_then(Option::as_ref),
    }
}

impl RenderMode {
    fn capture_probe() -> Self {
        let render = std::env::var(RENDER_ENV).unwrap_or_default();
        if render.eq_ignore_ascii_case("raw") {
            return Self::Raw;
        }
        if render.eq_ignore_ascii_case("glass") {
            return Self::Glass(GlassProbeSettings {
                blur_radius: finite_env(BLUR_RADIUS_ENV, 0.25, 0.0, 250.0),
                refraction: finite_env(GLASS_REFRACTION_ENV, 3.5, 0.0, 60.0),
                ..GlassProbeSettings::DEFAULT
            });
        }
        Self::Blur(finite_env(BLUR_RADIUS_ENV, 12.0, 0.0, 250.0))
    }
}

fn finite_env(name: &str, default: f32, minimum: f32, maximum: f32) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(default)
        .clamp(minimum, maximum)
}

pub struct MaterialSurfaceProbe {
    graphics_device: CompositionGraphicsDevice,
    _surface: CompositionDrawingSurface,
    brush: CompositionSurfaceBrush,
    visual: SpriteVisual,
    children: VisualCollection,
    attached: Cell<bool>,
    capture_probe: bool,
    inner: Arc<MaterialSurfaceInner>,
    device_generation: Cell<u64>,
}

/// What the glass drawn over the content of its window needs: the colour and opacity of the
/// background the content lies on, which the shader applies, and how the content takes the lens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassOver {
    /// Premultiplied is not asked: straight colour, opacity in the fourth.
    pub tint: [f32; 4],
    /// How much of the bend the content takes, 0 to 1.
    pub content_lens: f32,
    /// How much of the saturation and the light floor of the glass the content takes, 0 to 1.
    pub content_tone: f32,
    /// The content lies on the glass rather than in it: only the lens of a liquid body
    /// moves it, `content_lens` of it, and the glass's lights stay under it. A calm body then shows
    /// exactly the glass with its window drawn over it. The Dock and the Bar keep `false`.
    pub content_on_top: bool,
}

/// Where the content of a window gets to its glass: held by whoever presents the window (the UI
/// thread), which publishes each new image, or withdraws it when there is none any more.
#[derive(Clone)]
pub struct ContentSink(Arc<dyn Fn(Option<SharedContent>) + Send + Sync>);

impl ContentSink {
    pub fn new(sink: impl Fn(Option<SharedContent>) + Send + Sync + 'static) -> Self {
        Self(Arc::new(sink))
    }

    /// A new image of the content is in the shared texture.
    pub fn publish(&self, source: SharedContent) {
        (self.0)(Some(source));
    }

    /// The content is gone (the window stops presenting): the glass draws without it.
    pub fn withdraw(&self) {
        (self.0)(None);
    }
}

struct MaterialSurfaceInner {
    hwnd: HWND,
    /// Glass over the content: `None` is the glass as it always was.
    over: Mutex<Option<GlassOver>>,
    /// The strip warp the glass over the content is drawn with: `None` draws it in place.
    warp: Mutex<Option<crate::material_geometry::Warp>>,
    /// The window a warp is given in the client area of, when this one is a stage wider than it: 0
    /// is this window itself.
    stage_owner: AtomicIsize,
    /// The glass has drawn over the content at least once since `over` last changed: from then on
    /// what the window shows can be left to it (a liquid popup hides its own picture).
    over_drawn: AtomicBool,
    /// The glass was told to go over the content but still stands under it: it goes on
    /// drawing as it does under, until an image of the content is there and it is raised
    /// ([`MaterialSurface::raise_over`]). A glass that waits is never seen without its material.
    waiting: AtomicBool,
    /// The image of the shared content in what was last drawn over it (`SharedContent::frame`); 0
    /// while nothing is drawn over the content.
    over_frame: AtomicU64,
    /// The image of the content the pass held when the glass went over it: what it draws over the
    /// content is newer, never what an earlier stay over it left. `u64::MAX` until the first draw.
    over_floor: AtomicU64,
    /// The newest shared image of the content, when its window publishes one.
    shared: Mutex<Option<SharedContent>>,
    context: Mutex<ID2D1DeviceContext>,
    surface_interop: ICompositionDrawingSurfaceInterop,
    state: Mutex<RenderState>,
    /// The shader pass that draws Custom Glass: made at the first capture frame, dropped
    /// with the device.
    glass_pass: Mutex<Option<GlassPass>>,
    /// Serializes the surface's draws and resizes. Distinct from `state`: a draw must never
    /// make the UI thread wait, which sets a new shape on every frame
    /// (Dock wave).
    draw_lock: Mutex<()>,
    /// Frozen frame (resize in progress): captures are kept, not drawn.
    held: AtomicBool,
    first_frame_rendered: AtomicBool,
    first_frame_started: Mutex<Option<Instant>>,
    first_spec_received: AtomicBool,
    pose_staleness: PoseStalenessTelemetry,
    /// Persistent copy of the last capture. The desktop behind the window is static: to crop at the
    /// right place a fresh position is needed, not fresh pixels. Keeping this copy allows redrawing
    /// when the window moves, without waiting for the next WGC.
    cached_capture: Mutex<Option<ID2D1Bitmap1>>,
    /// Capture received but not drawn yet: under `LOOF_POSE_VSYNC`, a frame's arrival only
    /// refreshes the copy, and it is the poller that draws, at the composition phase.
    capture_pending: AtomicBool,
    owned_drag: Arc<OwnedDrag>,
    /// Screen rectangle of the window at the last render of a capture: as long as it does not move,
    /// only the frames modified behind it count.
    rendered_at: Mutex<Option<RECT>>,
    /// The thread that redraws the reserve at the current shape (see
    /// [`MaterialSurfaceProbe::set_spec`]).
    reshaper: Reshaper,
    /// Outline of each region whose four radii differ, by index, with the exact region it was built
    /// for: a still surface builds it once, a moving shape once per shape it is drawn at. Dropped
    /// with the device, whose factory made it.
    clip_paths: Mutex<Vec<Option<(Region, ID2D1PathGeometry)>>>,
    /// When the surface last began a draw, from a capture or from the reserve: the clock of the
    /// weather does not redraw a surface drawn less than a frame of its own ago.
    last_drawn: Mutex<Option<Instant>>,
    /// The capture feeds this surface at full cadence: subscribed, not in economy, not suspended.
    /// The clock of the weather draws only then.
    fed: AtomicBool,
    /// The thread of the clock of the weather runs ([`MaterialSurfaceProbe::keep_weather_clock`]).
    weather_clock: AtomicBool,
}

/// State shared between the window subclass, which spots the start and end of the drag, and the
/// poller, which moves the window on every composition.
#[derive(Default)]
struct OwnedDrag {
    active: AtomicBool,
    /// False as soon as the poller stops: the subclass then hands the drag back to Windows,
    /// otherwise the window would become impossible to move.
    driver_alive: AtomicBool,
    grab_x: AtomicI32,
    grab_y: AtomicI32,
}

const OWNED_DRAG_SUBCLASS_ID: usize = 0x3133;

// Declared here rather than imported: the bridge candidate does not enable the
// `Win32_UI_Input_KeyboardAndMouse` feature, and its manifest is part of the sealed inputs.
#[link(name = "user32")]
unsafe extern "system" {
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> windows::core::BOOL;
}

/// Intercepts the click on the title area instead of letting `DefWindowProc` open its modal move
/// loop: the mouse is captured, and it is the poller that moves the window.
unsafe extern "system" fn owned_drag_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let drag = unsafe { &*(data as *const OwnedDrag) };
    match message {
        WM_NCLBUTTONDOWN
            if wparam.0 == HTCAPTION as usize && drag.driver_alive.load(Ordering::Acquire) =>
        {
            let mut cursor = POINT::default();
            let mut frame = RECT::default();
            if unsafe { GetCursorPos(&mut cursor) }.is_ok()
                && unsafe { GetWindowRect(hwnd, &mut frame) }.is_ok()
            {
                drag.grab_x.store(cursor.x - frame.left, Ordering::Relaxed);
                drag.grab_y.store(cursor.y - frame.top, Ordering::Relaxed);
                unsafe { SetCapture(hwnd) };
                drag.active.store(true, Ordering::Release);
                return LRESULT(0);
            }
        }
        WM_MOUSEMOVE if drag.active.load(Ordering::Acquire) => return LRESULT(0),
        WM_LBUTTONUP if drag.active.load(Ordering::Acquire) => {
            drag.active.store(false, Ordering::Release);
            let _ = unsafe { ReleaseCapture() };
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => drag.active.store(false, Ordering::Release),
        WM_NCDESTROY => {
            let _ = unsafe {
                RemoveWindowSubclass(hwnd, Some(owned_drag_proc), OWNED_DRAG_SUBCLASS_ID)
            };
            drop(unsafe { Arc::from_raw(data as *const OwnedDrag) });
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Places the window under the cursor, offset by the initial grab. Called from the poller:
/// a cross-thread `SetWindowPos` waits for the owning thread's reply, so on return the position is
/// settled and `ClientToScreen` already reads it.
fn follow_cursor(hwnd: HWND, drag: &OwnedDrag) {
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) }.is_err() {
        return;
    }
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            cursor.x - drag.grab_x.load(Ordering::Relaxed),
            cursor.y - drag.grab_y.load(Ordering::Relaxed),
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    };
}

/// How long the thread of [`Reshaper`] waits for a new shape before it ends. During a Dock wave a
/// shape comes every frame (7 ms at 144 Hz): the thread lives as long as the wave, then ends once.
const RESHAPE_LINGER: Duration = Duration::from_millis(100);

/// The thread that redraws a surface at the shapes the interface sets. A shape set while it
/// draws is drawn next; once none is left, it waits up to its linger for another before it ends.
/// Starting a thread for each shape cost about 115 µs of CPU, nearly twice the draw of a shape
/// itself, in the offscreen bench (`glass_bench::wave`).
#[derive(Default)]
struct Reshaper {
    /// A thread draws or waits.
    running: AtomicBool,
    /// A shape was set since that thread last started a draw.
    dirty: AtomicBool,
    /// Guards the wait of the thread against a shape set just before it.
    gate: Mutex<()>,
    wake: Condvar,
}

impl Reshaper {
    /// Asks for a redraw of `owner`: the thread that draws or waits takes it, or a new thread calls
    /// `draw` as long as redraws are asked, waiting `linger` for each next one. True when it started
    /// a thread. Never waits for a draw: the interface sets a shape on every frame.
    fn request<T: Send + Sync + 'static>(
        owner: &Arc<T>,
        reshaper: fn(&T) -> &Reshaper,
        draw: fn(&T),
        linger: Duration,
    ) -> bool {
        let this = reshaper(owner);
        this.dirty.store(true, Ordering::Release);
        if this.running.swap(true, Ordering::AcqRel) {
            // The gate is held only while the thread looks at `dirty` before it waits.
            let _gate = this.gate.lock().expect("reshape gate poisoned");
            this.wake.notify_one();
            return false;
        }
        let owner = Arc::clone(owner);
        std::thread::spawn(move || {
            let this = reshaper(&owner);
            loop {
                while this.dirty.swap(false, Ordering::AcqRel) {
                    draw(&owner);
                }
                let gate = this.gate.lock().expect("reshape gate poisoned");
                let (gate, waited) = this
                    .wake
                    .wait_timeout_while(gate, linger, |_| !this.dirty.load(Ordering::Acquire))
                    .expect("reshape gate poisoned");
                drop(gate);
                if !waited.timed_out() {
                    continue;
                }
                this.running.store(false, Ordering::Release);
                // A shape set between the last look and the stop resumes this thread.
                if !this.dirty.load(Ordering::Acquire) || this.running.swap(true, Ordering::AcqRel)
                {
                    break;
                }
            }
        });
        true
    }
}

// The frame pool is explicitly free-threaded, the D2D device was created from a multithreaded
// factory and the Composition drawing surface is agile. `windows` 0.62 does not, however,
// propagate these COM guarantees into the auto-traits of its raw wrappers.
unsafe impl Send for MaterialSurfaceInner {}
unsafe impl Sync for MaterialSurfaceInner {}

#[derive(Clone)]
struct RenderState {
    size: SIZE,
    geometries: Vec<GlassGeometry>,
    /// The hill of the first region's outline, set with `geometries` under one lock.
    hill: Option<Hill>,
    /// The bodies of the other regions, see [`MaterialSurfaceSpec::more_hills`].
    more_hills: Vec<Option<Hill>>,
    mode: RenderMode,
}

impl MaterialSurfaceProbe {
    pub fn attach(
        hwnd: HWND,
        compositor: &Compositor,
        children: &windows::UI::Composition::VisualCollection,
        device: &CaptureDevice,
        material_probe: bool,
        capture_probe: bool,
    ) -> windows::core::Result<Self> {
        let size = client_size(hwnd)?;
        let context = unsafe { device.d2d.CreateDeviceContext(Default::default())? };
        let compositor_interop: ICompositorInterop = compositor.cast()?;
        let graphics_device = unsafe { compositor_interop.CreateGraphicsDevice(&device.d2d)? };
        let surface = graphics_device.CreateDrawingSurface(
            Size {
                Width: size.cx as f32,
                Height: size.cy as f32,
            },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let surface_interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetBrush(&brush)?;
        visual.SetSize(Vector2 {
            X: size.cx as f32,
            Y: size.cy as f32,
        })?;
        visual.SetIsVisible(false)?;
        let mode = if capture_probe {
            RenderMode::capture_probe()
        } else if material_probe {
            RenderMode::Mire
        } else {
            RenderMode::Off
        };
        eprintln!(
            "[loof-native] MaterialSurface attached: {}x{} px, mode={mode:?}",
            size.cx, size.cy
        );
        let probe = Self {
            graphics_device,
            _surface: surface,
            brush,
            visual,
            children: children.clone(),
            attached: Cell::new(false),
            capture_probe,
            inner: Arc::new(MaterialSurfaceInner {
                hwnd,
                over: Mutex::new(None),
                warp: Mutex::new(None),
                stage_owner: AtomicIsize::new(0),
                over_drawn: AtomicBool::new(false),
                waiting: AtomicBool::new(false),
                over_frame: AtomicU64::new(0),
                over_floor: AtomicU64::new(u64::MAX),
                shared: Mutex::new(None),
                context: Mutex::new(context),
                surface_interop,
                state: Mutex::new(RenderState {
                    size,
                    geometries: Vec::new(),
                    hill: None,
                    more_hills: Vec::new(),
                    mode,
                }),
                glass_pass: Mutex::new(None),
                draw_lock: Mutex::new(()),
                held: AtomicBool::new(false),
                first_frame_rendered: AtomicBool::new(false),
                pose_staleness: PoseStalenessTelemetry::default(),
                cached_capture: Mutex::new(None),
                capture_pending: AtomicBool::new(false),
                owned_drag: Arc::new(OwnedDrag::default()),
                rendered_at: Mutex::new(None),
                reshaper: Reshaper::default(),
                clip_paths: Mutex::new(Vec::new()),
                first_frame_started: Mutex::new(None),
                first_spec_received: AtomicBool::new(false),
                last_drawn: Mutex::new(None),
                fed: AtomicBool::new(false),
                weather_clock: AtomicBool::new(false),
            }),
            device_generation: Cell::new(device.generation),
        };
        let vsync = pose_vsync_requested();
        if let Some(period) = pose_poll_interval().or(vsync.then_some(Duration::ZERO)) {
            let drag = Arc::clone(&probe.inner.owned_drag);
            if pose_owned_drag_requested() {
                drag.driver_alive.store(true, Ordering::Release);
                let data = Arc::into_raw(Arc::clone(&drag)) as usize;
                // A subclass can only be installed from the HWND's owning thread; a refusal is
                // logged and leaves the drag to Windows.
                let installed = unsafe {
                    SetWindowSubclass(hwnd, Some(owned_drag_proc), OWNED_DRAG_SUBCLASS_ID, data)
                }
                .as_bool();
                if installed {
                    eprintln!("[loof-native] driven window drag active");
                } else {
                    drop(unsafe { Arc::from_raw(data as *const OwnedDrag) });
                    drag.driver_alive.store(false, Ordering::Release);
                    eprintln!("[loof-native] driven drag rejected: cannot subclass");
                }
            }
            // Weak reference: the poller observes the surface, it does not keep it alive.
            let watched = Arc::downgrade(&probe.inner);
            std::thread::spawn(move || {
                let mut previous = POINT::default();
                loop {
                    // DwmFlush returns right after the next composition: the position is then
                    // re-read and drawn at a fixed phase of the cycle. In case of refusal (DWM
                    // stopped), the fixed period resumes, with a floor of one millisecond.
                    if !vsync || unsafe { DwmFlush() }.is_err() {
                        std::thread::sleep(period.max(Duration::from_millis(1)));
                    }
                    let Some(surface) = watched.upgrade() else {
                        drag.driver_alive.store(false, Ordering::Release);
                        drag.active.store(false, Ordering::Release);
                        return;
                    };
                    // Move first, then re-read: the crop aims at the position the window has just
                    // received, in the same composition interval.
                    if drag.active.load(Ordering::Acquire) {
                        follow_cursor(surface.hwnd, &drag);
                    }
                    let mut origin = POINT::default();
                    if !unsafe { ClientToScreen(surface.hwnd, &mut origin) }.as_bool() {
                        continue;
                    }
                    // Window still, but delayed background still on its way: redraw anyway,
                    // otherwise it would stay frozen at the position from one delay ago.
                    // Read unconditionally: the received frame is consumed by this draw, even when
                    // it is the move that triggers it.
                    if surface.held.load(Ordering::Relaxed) {
                        continue;
                    }
                    let capture_pending = surface.capture_pending.swap(false, Ordering::Relaxed);
                    if origin.x == previous.x
                        && origin.y == previous.y
                        && !surface.pose_staleness.is_settling()
                        && !capture_pending
                    {
                        continue;
                    }
                    previous = origin;
                    let state = surface
                        .state
                        .lock()
                        .expect("material surface mutex poisoned")
                        .clone();
                    if !matches!(
                        state.mode,
                        RenderMode::Raw | RenderMode::Blur(_) | RenderMode::Glass(_)
                    ) {
                        continue;
                    }
                    // Without a capture: the same pixels, redrawn at the current position.
                    if let Err(error) =
                        surface.draw_capture(None, &state, TimeSpan::default(), now_qpc_100ns())
                    {
                        eprintln!("[loof-native] cannot redraw on move ({error})");
                        return;
                    }
                }
            });
        }
        Ok(probe)
    }

    /// Keeps the captured desktop pixels locked to the HWND while its parent visual animates.
    /// The SpriteVisual geometry still follows the parent (and therefore reveals the material at
    /// the animated size), while the brush applies the exact inverse transform to its contents.
    pub fn lock_content_to_window(
        &self,
        compositor: &Compositor,
        root: &ContainerVisual,
        origin: Vector2,
    ) -> windows::core::Result<()> {
        self.unlock_content_from_window();
        self.brush.SetCenterPoint(origin)?;

        let scale = compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(
            "Vector2(1.0 / root.Scale.X, 1.0 / root.Scale.Y)",
        ))?;
        scale.SetReferenceParameter(&HSTRING::from("root"), root)?;
        self.brush.StartAnimation(&HSTRING::from("Scale"), &scale)?;

        let offset = compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(
            "Vector2(-root.Offset.X / root.Scale.X, -root.Offset.Y / root.Scale.Y)",
        ))?;
        offset.SetReferenceParameter(&HSTRING::from("root"), root)?;
        self.brush
            .StartAnimation(&HSTRING::from("Offset"), &offset)?;
        Ok(())
    }

    pub fn unlock_content_from_window(&self) {
        for property in ["Scale", "Offset"] {
            let _ = self.brush.StopAnimation(&HSTRING::from(property));
        }
        let _ = self.brush.SetScale(Vector2 { X: 1.0, Y: 1.0 });
        let _ = self.brush.SetOffset(Vector2 { X: 0.0, Y: 0.0 });
        let _ = self.brush.SetCenterPoint(Vector2 { X: 0.0, Y: 0.0 });
    }

    pub fn consumer(&self) -> Arc<dyn CaptureConsumer> {
        self.inner.clone()
    }

    /// Draws the glass over the content of the window (`Some`) or as it always was (`None`).
    /// A change redraws the last capture at once.
    pub fn set_over(&self, over: Option<GlassOver>) {
        let changed = {
            let mut kept = self.inner.over.lock().expect("glass over mutex poisoned");
            let changed = *kept != over;
            // A new tint or new shares keep what was drawn over the content; going over or back
            // under does not.
            if kept.is_some() != over.is_some() {
                self.inner.over_drawn.store(false, Ordering::Relaxed);
                self.inner.over_frame.store(0, Ordering::Relaxed);
                self.inner.over_floor.store(u64::MAX, Ordering::Relaxed);
                self.inner.waiting.store(false, Ordering::Relaxed);
            }
            *kept = over;
            changed
        };
        if changed {
            self.reshape();
        }
    }

    /// [`Self::set_over`] for a glass whose window stays over it until the content is in the glass:
    /// it draws as it does under its window until [`Self::raise_over`], which the caller
    /// asks for once [`Self::over_ready`]. Going over at once, the glass drew nothing until the
    /// content came, and the window was seen without its material for a frame.
    pub fn arm_over(&self, over: GlassOver) {
        let held = self
            .inner
            .glass_pass
            .lock()
            .expect("glass pass mutex poisoned")
            .as_ref()
            .map_or(0, GlassPass::content_frame);
        {
            let mut kept = self.inner.over.lock().expect("glass over mutex poisoned");
            if kept.is_none() {
                self.inner.over_drawn.store(false, Ordering::Relaxed);
                self.inner.over_frame.store(0, Ordering::Relaxed);
                self.inner.over_floor.store(held, Ordering::Relaxed);
                self.inner.waiting.store(true, Ordering::Relaxed);
            }
            *kept = Some(over);
        }
        self.reshape();
    }

    /// Has the window published an image of its content since the glass was armed
    /// ([`Self::arm_over`])? It can then be raised.
    pub fn over_ready(&self) -> bool {
        self.inner.waiting.load(Ordering::Relaxed)
            && self
                .inner
                .shared
                .lock()
                .expect("shared content mutex poisoned")
                .is_some_and(|shared| shared.frame > self.inner.over_floor.load(Ordering::Relaxed))
    }

    /// Draws the armed glass over the content, now and on this thread: the caller raises its
    /// window right after, so that the image and the order of the windows change together. False
    /// when the content could not be drawn: the glass waits on, drawn as it does under.
    pub fn raise_over(&self) -> bool {
        self.inner.waiting.store(false, Ordering::Relaxed);
        self.draw_now();
        if self.over_frame().is_some() {
            return true;
        }
        self.inner.waiting.store(true, Ordering::Relaxed);
        self.draw_now();
        false
    }

    /// The glass goes back under its content, in place and unwarped, without a draw: the caller
    /// draws it ([`Self::draw_now`]) and lowers its window in one go.
    pub fn lower_over(&self) {
        *self.inner.over.lock().expect("glass over mutex poisoned") = None;
        *self.inner.warp.lock().expect("glass warp mutex poisoned") = None;
        self.inner.over_drawn.store(false, Ordering::Relaxed);
        self.inner.over_frame.store(0, Ordering::Relaxed);
        self.inner.over_floor.store(u64::MAX, Ordering::Relaxed);
        self.inner.waiting.store(false, Ordering::Relaxed);
    }

    /// [`Self::redraw`] on this thread: the image is there when it returns. For the few changes
    /// that must be seen together with a move of the window (a stage, a glass going over or under);
    /// a shape that changes at each frame is never drawn so.
    pub fn draw_now(&self) -> bool {
        let state = self
            .inner
            .state
            .lock()
            .expect("material surface mutex poisoned")
            .clone();
        let drawable = matches!(
            state.mode,
            RenderMode::Raw | RenderMode::Blur(_) | RenderMode::Glass(_)
        ) && self
            .inner
            .cached_capture
            .lock()
            .expect("cached capture mutex poisoned")
            .is_some();
        if drawable {
            match self
                .inner
                .draw_capture(None, &state, TimeSpan::default(), now_qpc_100ns())
            {
                Ok(()) => self
                    .inner
                    .first_frame_rendered
                    .store(true, Ordering::Relaxed),
                Err(error) => eprintln!("[loof-native] cannot draw the reserve now ({error})"),
            }
        }
        drawable
    }

    /// Has the glass over the content warped toward an origin (`Some`), surface and content
    /// as one, or draws it in place again (`None`). Only a glass over its content follows it. A
    /// change redraws the last capture at once.
    pub fn set_warp(&self, warp: Option<crate::material_geometry::Warp>) {
        let changed = {
            let mut kept = self.inner.warp.lock().expect("glass warp mutex poisoned");
            let changed = *kept != warp;
            *kept = warp;
            changed
        };
        if changed {
            self.reshape();
        }
    }

    /// This window is a stage for `owner` (`Some`): a warp is given in the client area of
    /// `owner`, wherever it stands inside this window, so that the warped surface can be drawn
    /// beyond it. `None`: the two share their client area, as they always did.
    pub fn set_stage_owner(&self, owner: Option<isize>) {
        self.inner
            .stage_owner
            .store(owner.unwrap_or(0), Ordering::Relaxed);
    }

    /// Has the glass drawn over the content of its window since it was set over it? Not
    /// before its first image with the content in it, nor while it draws nothing (see `veiled`).
    pub fn over_drawn(&self) -> bool {
        self.inner.over_drawn.load(Ordering::Relaxed)
    }

    /// Which image of the content of its window the glass shows over it: the
    /// [`SharedContent::frame`] in what it drew last. `None` while it draws nothing over the
    /// content. The window reads it to know that what it published is what is seen.
    pub fn over_frame(&self) -> Option<u64> {
        match self.inner.over_frame.load(Ordering::Relaxed) {
            0 => None,
            frame => Some(frame),
        }
    }

    /// Where the window publishes the images of its content: the surface redraws from each
    /// one at once.
    pub fn content_sink(&self) -> ContentSink {
        let inner = Arc::clone(&self.inner);
        ContentSink::new(move |source| {
            let published = source.is_some();
            *inner.shared.lock().expect("shared content mutex poisoned") = source;
            if published {
                Reshaper::request(
                    &inner,
                    |inner| &inner.reshaper,
                    MaterialSurfaceInner::redraw_shape,
                    RESHAPE_LINGER,
                );
            }
        })
    }

    /// What the pass has taken from the shared content so far; `None` before its first draw.
    pub fn shared_stats(&self) -> Option<SharedStats> {
        self.inner
            .glass_pass
            .lock()
            .ok()?
            .as_ref()
            .map(|pass| pass.shared_stats)
    }

    pub fn set_geometries(&self, geometries: &[GlassGeometry]) -> windows::core::Result<()> {
        let size = client_size(self.inner.hwnd)?;
        let mut state = self
            .inner
            .state
            .lock()
            .expect("material surface mutex poisoned");
        if size != state.size {
            let _drawing = self
                .inner
                .draw_lock
                .lock()
                .expect("material draw mutex poisoned");
            unsafe { self.inner.surface_interop.Resize(size)? };
            self.visual.SetSize(Vector2 {
                X: size.cx as f32,
                Y: size.cy as f32,
            })?;
            state.size = size;
        }
        state.geometries.clear();
        state.geometries.extend_from_slice(geometries);
        let visible = state.mode == RenderMode::Mire
            && state
                .geometries
                .iter()
                .copied()
                .any(GlassGeometry::is_valid);
        if state.mode == RenderMode::Mire {
            self.inner.draw_mire(&state)?;
        }
        self.set_attached(visible)?;
        self.visual.SetIsVisible(visible)?;
        Ok(())
    }

    pub fn set_spec(&self, spec: &MaterialSurfaceSpec) -> windows::core::Result<()> {
        if !spec.is_valid() {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(0x8007_0057u32 as i32),
                "invalid material surface specification",
            ));
        }
        if !self.inner.first_spec_received.swap(true, Ordering::Relaxed) {
            eprintln!(
                "[loof-native] atomic spec received: mode={:?}, radius={}, regions={}",
                spec.mode,
                spec.blur_radius,
                spec.regions.len()
            );
        }
        let size = client_size(self.inner.hwnd)?;
        let mut state = self
            .inner
            .state
            .lock()
            .expect("material surface mutex poisoned");
        if size != state.size {
            let _drawing = self
                .inner
                .draw_lock
                .lock()
                .expect("material draw mutex poisoned");
            unsafe { self.inner.surface_interop.Resize(size)? };
            self.visual.SetSize(Vector2 {
                X: size.cx as f32,
                Y: size.cy as f32,
            })?;
            state.size = size;
        }
        let next_mode = match spec.mode {
            MaterialMode::Raw => RenderMode::Raw,
            MaterialMode::Blur if self.capture_probe => RenderMode::capture_probe(),
            // Windy frosts a Custom Blur: the shader pass draws it, or Direct2D blurs it
            // when the pass failed.
            MaterialMode::Blur => match spec.glass {
                Some(frosted) if frosted.frost && glass_pass::working() => {
                    RenderMode::Glass(frosted)
                }
                _ => RenderMode::Blur(spec.blur_radius),
            },
            MaterialMode::CustomGlass => RenderMode::Glass(
                spec.glass
                    .expect("validated Custom Glass specification requires settings"),
            ),
            MaterialMode::Off
            | MaterialMode::Wallpaper
            | MaterialMode::Acrylic
            | MaterialMode::Thin
            | MaterialMode::Mica
            | MaterialMode::MicaAlt => RenderMode::Off,
        };
        let changed = state.mode != next_mode
            || state.geometries != spec.regions
            || state.hill != spec.hill
            || state.more_hills != spec.more_hills;
        state.geometries.clone_from(&spec.regions);
        // The samples keep their buffer from one frame to the next.
        match (&mut state.hill, &spec.hill) {
            (Some(kept), Some(next)) => kept.copy_from(next),
            (kept, next) => kept.clone_from(next),
        }
        state.more_hills.resize_with(spec.more_hills.len(), || None);
        for (kept, next) in state.more_hills.iter_mut().zip(&spec.more_hills) {
            match (kept, next) {
                (Some(kept), Some(next)) => kept.copy_from(next),
                (kept, next) => kept.clone_from(next),
            }
        }
        state.mode = next_mode;
        let visible = matches!(
            state.mode,
            RenderMode::Raw | RenderMode::Blur(_) | RenderMode::Glass(_)
        ) && state
            .geometries
            .iter()
            .copied()
            .any(GlassGeometry::is_valid);
        if changed && visible {
            self.inner
                .first_frame_rendered
                .store(false, Ordering::Relaxed);
            *self
                .inner
                .first_frame_started
                .lock()
                .expect("first frame timer mutex poisoned") = Some(Instant::now());
        }
        if !visible {
            self.inner.clear()?;
        }
        self.set_attached(visible)?;
        self.visual.SetIsVisible(visible)?;
        let weather = state.mode.runs_weather();
        drop(state);
        if changed && visible {
            self.reshape();
        }
        if weather {
            self.keep_weather_clock();
        }
        Ok(())
    }

    /// Starts the clock of the weather of this surface unless it runs: a thread that
    /// redraws the reserve every [`WEATHER_FRAME`] as long as the surface's glass runs a wind, rain
    /// or lightning, the capture feeds it and nothing else drew it meanwhile. The drops and the
    /// gusts move at the pace of this clock instead of the screen's: before it, every frame of the
    /// capture (144 a second) redrew every surface with a fresh copy of the screen and its mips.
    fn keep_weather_clock(&self) {
        if self.inner.weather_clock.swap(true, Ordering::AcqRel) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        let started = std::thread::Builder::new()
            .name("loof-weather-clock".to_owned())
            .spawn(move || run_weather_clock(&weak));
        if let Err(error) = started {
            self.inner.weather_clock.store(false, Ordering::Release);
            eprintln!("[loof-native] the clock of the weather did not start ({error})");
        }
    }

    /// Redraws the last capture at the set shape, without waiting for the screen to change: in
    /// front of a still background, no capture arrives, and the glass kept its previous shape
    /// during the Dock wave until the next capture. A single thread per surface, which
    /// picks up the latest shape as long as it changes ([`Reshaper`]).
    fn reshape(&self) {
        let inner = &self.inner;
        if inner.held.load(Ordering::Relaxed)
            || inner
                .cached_capture
                .lock()
                .expect("cached capture mutex poisoned")
                .is_none()
        {
            return;
        }
        Reshaper::request(
            inner,
            |inner| &inner.reshaper,
            MaterialSurfaceInner::redraw_shape,
            RESHAPE_LINGER,
        );
    }

    fn set_attached(&self, attached: bool) -> windows::core::Result<()> {
        if self.attached.get() == attached {
            return Ok(());
        }
        // The capture surface must not remain in the wallpaper composition tree while inactive.
        // Custom Blur reattaches it on demand without removing that mode from the product.
        if attached {
            self.children.InsertAtBottom(&self.visual)?;
        } else {
            self.children.Remove(&self.visual)?;
        }
        self.attached.set(attached);
        Ok(())
    }

    /// Redraws the last received capture at the window's current size and position, without waiting
    /// for the screen to change, on a separate thread: a first full-screen Custom Glass draw builds
    /// its cache in several hundred milliseconds. False without a capture in reserve;
    /// [`Self::is_ready`] says when the draw is done.
    pub fn redraw(&self) -> bool {
        let state = self
            .inner
            .state
            .lock()
            .expect("material surface mutex poisoned")
            .clone();
        let drawable = matches!(
            state.mode,
            RenderMode::Raw | RenderMode::Blur(_) | RenderMode::Glass(_)
        ) && self
            .inner
            .cached_capture
            .lock()
            .expect("cached capture mutex poisoned")
            .is_some();
        if drawable {
            self.inner
                .first_frame_rendered
                .store(false, Ordering::Relaxed);
            let inner = Arc::clone(&self.inner);
            std::thread::spawn(move || {
                match inner.draw_capture(None, &state, TimeSpan::default(), now_qpc_100ns()) {
                    Ok(()) => inner.first_frame_rendered.store(true, Ordering::Relaxed),
                    Err(error) => {
                        eprintln!("[loof-native] cannot redraw the reserve ({error})");
                    }
                }
            });
        }
        drawable
    }

    /// Freezes the displayed image (true): neither capture nor move redraws it, for the duration of
    /// a resize where it is stretched. False resumes the draws.
    pub fn hold(&self, held: bool) {
        self.inner.held.store(held, Ordering::Relaxed);
    }

    /// Opacity of the captured decoration, for the cross-fade of one material into another.
    pub fn set_opacity(&self, opacity: f32) -> windows::core::Result<()> {
        self.visual.SetOpacity(opacity.clamp(0., 1.))
    }

    /// Has an image been drawn since the last change of shape or settings?
    pub fn is_ready(&self) -> bool {
        self.inner.first_frame_rendered.load(Ordering::Relaxed)
    }

    pub fn refresh_size(&self) -> windows::core::Result<()> {
        let size = client_size(self.inner.hwnd)?;
        let mut state = self
            .inner
            .state
            .lock()
            .expect("material surface mutex poisoned");
        if size != state.size {
            let _drawing = self
                .inner
                .draw_lock
                .lock()
                .expect("material draw mutex poisoned");
            unsafe { self.inner.surface_interop.Resize(size)? };
            self.visual.SetSize(Vector2 {
                X: size.cx as f32,
                Y: size.cy as f32,
            })?;
            state.size = size;
        }
        Ok(())
    }

    pub fn ensure_device(&self, device: &CaptureDevice) -> windows::core::Result<()> {
        if self.device_generation.get() == device.generation {
            return Ok(());
        }
        let interop: ICompositionGraphicsDeviceInterop = self.graphics_device.cast()?;
        unsafe { interop.SetRenderingDevice(&device.d2d)? };
        let context = unsafe { device.d2d.CreateDeviceContext(Default::default())? };
        *self
            .inner
            .context
            .lock()
            .expect("material source context mutex poisoned") = context;
        *self
            .inner
            .glass_pass
            .lock()
            .expect("glass pass mutex poisoned") = None;
        // The last capture's copy belongs to the old device: copying a capture of the new one into
        // it would fail (D2DERR_WRONG_FACTORY) and request a rebuild again, in a loop.
        *self
            .inner
            .cached_capture
            .lock()
            .expect("cached capture mutex poisoned") = None;
        self.inner
            .clip_paths
            .lock()
            .expect("clip paths mutex poisoned")
            .clear();
        self.inner
            .first_frame_rendered
            .store(false, Ordering::Relaxed);
        crate::glass_log::line(&format!(
            "render {:#x} attached to device {} (was {})",
            self.inner.hwnd.0 as usize,
            device.generation,
            self.device_generation.get()
        ));
        self.device_generation.set(device.generation);
        self.inner.clear()?;
        eprintln!(
            "[loof-native] drawing surface attached to device generation {}",
            device.generation
        );
        Ok(())
    }
}

/// Screen rectangle of a window.
fn window_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: Win32 state read into a local structure.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rect) }
        .ok()
        .map(|()| rect)
}

/// Screen rectangle of a window, origin of that monitor's capture.
fn monitor_rect(hwnd: HWND) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Win32 state reads into a local structure.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some(info.rcMonitor)
    }
}

impl CaptureConsumer for MaterialSurfaceInner {
    fn render_frame(
        &self,
        surface: &IDirect3DSurface,
        captured_at: TimeSpan,
        delivered_at: i64,
    ) -> windows::core::Result<()> {
        let state = self
            .state
            .lock()
            .expect("material surface mutex poisoned")
            .clone();
        if matches!(
            state.mode,
            RenderMode::Raw | RenderMode::Blur(_) | RenderMode::Glass(_)
        ) {
            if self.held.load(Ordering::Relaxed) {
                // Frozen frame: the capture stays in reserve for the release's redraw.
                self.store_capture(surface)?;
                self.capture_pending.store(true, Ordering::Relaxed);
                return Ok(());
            }
            if let Some(window) = window_rect(self.hwnd)
                && let Ok(mut rendered_at) = self.rendered_at.lock()
            {
                *rendered_at = Some(window);
            }
            if pose_vsync_requested() {
                // Drawing here would give this draw the capture's arrival phase, not the
                // composition's: the latency would alternate between two values again.
                self.store_capture(surface)?;
                self.capture_pending.store(true, Ordering::Relaxed);
            } else {
                self.draw_capture(Some(surface), &state, captured_at, delivered_at)?;
            }
            if state
                .geometries
                .iter()
                .copied()
                .any(GlassGeometry::is_valid)
                && !self.first_frame_rendered.swap(true, Ordering::Relaxed)
            {
                let latency_ms = self
                    .first_frame_started
                    .lock()
                    .expect("first frame timer mutex poisoned")
                    .take()
                    .map(|started| started.elapsed().as_secs_f64() * 1_000.0)
                    .unwrap_or_default();
                let pixels = state
                    .geometries
                    .iter()
                    .map(|geometry| {
                        f64::from((geometry.right - geometry.left).max(0.0))
                            * f64::from((geometry.bottom - geometry.top).max(0.0))
                    })
                    .sum::<f64>();
                eprintln!(
                    "[loof-native] first frame actually rendered: {:?}, HWND={:#x}, area={pixels:.0} px, latency={latency_ms:.2} ms",
                    state.mode, self.hwnd.0 as usize,
                );
            }
        }
        Ok(())
    }

    fn capture_interest(&self) -> Option<windows::Graphics::RectInt32> {
        // Sampling around the window (blur, refraction, neon): margin in pixels.
        const MARGIN: i32 = 128;
        // Frozen frame, synchronized pose or a Chromatic motion that runs: every frame counts.
        if self.held.load(Ordering::Relaxed) || pose_vsync_requested() || self.animated() {
            return None;
        }
        let window = window_rect(self.hwnd)?;
        // Window moved since the last render, or never rendered: the frame counts everywhere.
        if *self.rendered_at.lock().ok()? != Some(window) {
            return None;
        }
        let monitor = monitor_rect(self.hwnd)?;
        Some(windows::Graphics::RectInt32 {
            X: window.left - monitor.left - MARGIN,
            Y: window.top - monitor.top - MARGIN,
            Width: window.right - window.left + 2 * MARGIN,
            Height: window.bottom - window.top + 2 * MARGIN,
        })
    }

    fn trace_label(&self) -> String {
        let why = if self.held.load(Ordering::Relaxed) {
            "frozen".to_owned()
        } else if pose_vsync_requested() {
            "pose".to_owned()
        } else if self.animated() {
            "animated".to_owned()
        } else if let Some(zone) = self.capture_interest() {
            format!(
                "zone ({},{} {}x{})",
                zone.X, zone.Y, zone.Width, zone.Height
            )
        } else {
            format!(
                "moved (window {:?}, render {:?})",
                window_rect(self.hwnd).map(|r| (r.left, r.top, r.right, r.bottom)),
                self.rendered_at
                    .lock()
                    .ok()
                    .and_then(|at| *at)
                    .map(|r| (r.left, r.top, r.right, r.bottom))
            )
        };
        format!("{:#x} {why}", self.hwnd.0 as usize)
    }

    fn set_fed(&self, fed: bool) {
        self.fed.store(fed, Ordering::Release);
    }

    fn suspend_capture(&self) -> windows::core::Result<()> {
        self.fed.store(false, Ordering::Release);
        let _state = self.state.lock().expect("material surface mutex poisoned");
        *self.glass_pass.lock().expect("glass pass mutex poisoned") = None;
        self.clear()
    }
}

impl MaterialSurfaceInner {
    /// Redraws the reserve at the current shape, unless the image is frozen or nothing is drawn.
    fn redraw_shape(&self) {
        if self.held.load(Ordering::Relaxed) {
            return;
        }
        let state = self
            .state
            .lock()
            .expect("material surface mutex poisoned")
            .clone();
        if !matches!(
            state.mode,
            RenderMode::Raw | RenderMode::Blur(_) | RenderMode::Glass(_)
        ) {
            return;
        }
        match self.draw_capture(None, &state, TimeSpan::default(), now_qpc_100ns()) {
            Ok(()) => self.first_frame_rendered.store(true, Ordering::Relaxed),
            Err(error) => {
                eprintln!("[loof-native] cannot redraw to the new shape ({error})");
            }
        }
    }

    /// Does the Glass of this surface run a Chromatic motion, which redraws it on every frame of
    /// the capture? A wind, rain or lightning has its own clock instead.
    fn animated(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.mode.runs_motion())
    }

    /// Does the Glass of this surface run the weather on its own clock ([`run_weather_clock`])?
    fn runs_weather(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.mode.runs_weather())
    }

    /// Fills the region drawn at `index` with `brush` ([`fill_outline`]), with the outline this
    /// index keeps.
    fn fill_region(
        &self,
        context: &ID2D1DeviceContext,
        index: usize,
        region: &Region,
        brush: &ID2D1Brush,
    ) -> windows::core::Result<()> {
        let mut paths = self.clip_paths.lock().expect("clip paths mutex poisoned");
        if paths.len() <= index {
            paths.resize(index + 1, None);
        }
        fill_outline(context, region, brush, &mut paths[index])
    }

    fn begin_draw(&self) -> windows::core::Result<(ID2D1DeviceContext, POINT)> {
        let mut offset = POINT::default();
        let context = unsafe { self.surface_interop.BeginDraw(None, &mut offset)? };
        Ok((context, offset))
    }

    fn clear(&self) -> windows::core::Result<()> {
        let _drawing = self.draw_lock.lock().expect("material draw mutex poisoned");
        let (context, offset) = self.begin_draw()?;
        set_draw_transform(&context, offset);
        unsafe { context.Clear(Some(&D2D1_COLOR_F::default())) };
        unsafe { self.surface_interop.EndDraw() }
    }

    fn draw_mire(&self, state: &RenderState) -> windows::core::Result<()> {
        let _drawing = self.draw_lock.lock().expect("material draw mutex poisoned");
        let (context, offset) = self.begin_draw()?;
        let result = (|| {
            set_draw_transform(&context, offset);
            unsafe { context.Clear(Some(&D2D1_COLOR_F::default())) };
            const COLORS: [D2D1_COLOR_F; 3] = [
                D2D1_COLOR_F {
                    r: 0.05,
                    g: 0.72,
                    b: 1.0,
                    a: 0.78,
                },
                D2D1_COLOR_F {
                    r: 0.72,
                    g: 0.18,
                    b: 0.95,
                    a: 0.78,
                },
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.55,
                    b: 0.08,
                    a: 0.78,
                },
            ];
            for (index, region) in regions(state).enumerate() {
                let brush =
                    unsafe { context.CreateSolidColorBrush(&COLORS[index % COLORS.len()], None)? };
                self.fill_region(&context, index, &region, &brush)?;
            }
            Ok(())
        })();
        let end = unsafe { self.surface_interop.EndDraw() };
        result.and(end)
    }

    /// Copies the frame into the persistent cache, without drawing.
    fn store_capture(&self, surface: &IDirect3DSurface) -> windows::core::Result<()> {
        let source_context = self
            .context
            .lock()
            .expect("material source context mutex poisoned");
        let mut cache = self
            .cached_capture
            .lock()
            .expect("cached capture mutex poisoned");
        import_capture(&source_context, &mut cache, surface).map(drop)
    }

    fn draw_capture(
        &self,
        surface: Option<&IDirect3DSurface>,
        state: &RenderState,
        captured_at: TimeSpan,
        delivered_at: i64,
    ) -> windows::core::Result<()> {
        let _drawing = self.draw_lock.lock().expect("material draw mutex poisoned");
        if let Ok(mut last_drawn) = self.last_drawn.lock() {
            *last_drawn = Some(Instant::now());
        }
        let source_context = self
            .context
            .lock()
            .expect("material source context mutex poisoned");
        let mut cache = self
            .cached_capture
            .lock()
            .expect("cached capture mutex poisoned");
        let bitmap = match surface {
            Some(surface) => import_capture(&source_context, &mut cache, surface)?,
            None => match cache.as_ref() {
                Some(kept) => kept.clone(),
                None => return Ok(()),
            },
        };
        let blur_radius = match state.mode {
            RenderMode::Blur(radius) => radius,
            RenderMode::Glass(settings) => settings.blur_radius,
            _ => 0.0,
        };
        // The shader pass draws Custom Glass. Were it to fail, the regions are only blurred.
        let glass = match state.mode {
            RenderMode::Glass(settings) if glass_pass::working() => Some(settings),
            _ => None,
        };
        let image: ID2D1Image = if blur_radius > 0.0 && glass.is_none() {
            let effect = unsafe { source_context.CreateEffect(&CLSID_D2D1GaussianBlur)? };
            unsafe {
                effect.SetInput(0, &bitmap, true);
                effect.SetValue(
                    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &blur_radius.to_ne_bytes(),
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
            }
        } else {
            bitmap.cast()?
        };
        // The background crop uses this origin, read now, whereas the cut-out pixels date from
        // `captured_at`. Measuring the gap between these two instants is the subject of
        // Nothing is corrected here, only observed.
        let mut client_origin = POINT::default();
        let pose_sampled_at = now_qpc_100ns();
        if !unsafe { ClientToScreen(self.hwnd, &mut client_origin) }.as_bool() {
            return Err(windows::core::Error::from_thread());
        }
        // The raw position feeds the measurement; only the delayed copy is used for the crop, so
        // that the recorded speed remains the window's and not the prediction's.
        let raw_origin = (client_origin.x, client_origin.y);
        let lead = pose_lead_100ns();
        if let Some(delay) = pose_delay_100ns() {
            (client_origin.x, client_origin.y) =
                self.pose_staleness
                    .delayed_origin(raw_origin, pose_sampled_at, delay);
        } else if lead != 0 {
            let (dx, dy) = self
                .pose_staleness
                .lead_offset(raw_origin, pose_sampled_at, lead);
            client_origin.x += dx;
            client_origin.y += dy;
        }
        // The smoothing comes after the extrapolation: it smooths the finally targeted position,
        // not the raw position that the latter corrects.
        if let Some(tau_ms) = pose_damping_tau_ms() {
            let (x, y) = self.pose_staleness.damp(
                (client_origin.x, client_origin.y),
                pose_sampled_at,
                tau_ms,
            );
            client_origin.x = x;
            client_origin.y = y;
        }
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return Err(windows::core::Error::from_thread());
        }
        // A glass that waits under its window draws as it does there.
        let over = self
            .over
            .lock()
            .expect("glass over mutex poisoned")
            .filter(|_| !self.waiting.load(Ordering::Relaxed));
        let mut warp = over.and(*self.warp.lock().expect("glass warp mutex poisoned"));
        // A stage wider than the window it plays: where that window's client area starts in this
        // one, read now, so that a draw between the two windows' moves is still in place.
        let stage_owner = self.stage_owner.load(Ordering::Relaxed);
        let mut stage = None;
        if stage_owner != 0 {
            let mut played = POINT::default();
            if unsafe { ClientToScreen(HWND(stage_owner as *mut _), &mut played) }.as_bool() {
                stage = Some([
                    (played.x - raw_origin.0) as f32,
                    (played.y - raw_origin.1) as f32,
                ]);
            }
        }
        if let (Some(warp), Some(stage)) = (warp.as_mut(), stage) {
            warp.stage = stage;
        }
        // A stage kept after its warp (a popup in place): the shapes, given in the client area of
        // the window it plays, are drawn where that window stands in this one.
        let shifted;
        let mut content_shift = [0.0; 2];
        let state = match stage.filter(|stage| warp.is_none() && *stage != [0.0; 2]) {
            Some([x, y]) => {
                content_shift = [x, y];
                let mut moved = state.clone();
                for geometry in &mut moved.geometries {
                    geometry.left += x;
                    geometry.right += x;
                    geometry.top += y;
                    geometry.bottom += y;
                }
                shifted = moved;
                &shifted
            }
            None => state,
        };
        // The hill of the first region, when it has samples, or its liquid body.
        let hill = state.hill.as_ref().filter(|hill| hill.raised());
        // The bodies of the other regions: a Bar's islands or zones.
        let raised_at = |index: usize| {
            hill_at(&state.hill, &state.more_hills, index).filter(|hill| hill.raised())
        };
        let any_hill = hill.is_some() || state.more_hills.iter().flatten().any(Hill::raised);
        let shared = *self.shared.lock().expect("shared content mutex poisoned");
        let mut content_missing = false;
        let mut content_frame = 0;
        // The pass draws into a texture of its own, before Direct2D opens the Composition surface.
        let pass_image = match glass {
            Some(glass) => {
                let frame = surface
                    .map(|surface| {
                        let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
                        unsafe { access.GetInterface::<ID3D11Texture2D>() }
                    })
                    .transpose()?;
                let regions = regions(state).map(pass_region).collect::<Vec<_>>();
                let pass_draw = glass_pass::PassDraw {
                    size: (state.size.cx.max(1) as u32, state.size.cy.max(1) as u32),
                    origin: (
                        (client_origin.x - info.rcMonitor.left) as f32,
                        (client_origin.y - info.rcMonitor.top) as f32,
                    ),
                    screen: (client_origin.x as f32, client_origin.y as f32),
                    glass,
                    regions: &regions,
                };
                let mut pass = self.glass_pass.lock().expect("glass pass mutex poisoned");
                if let Some(pass) = pass.as_mut() {
                    pass.content_shift = content_shift;
                }
                let liquid = hill
                    .filter(|hill| hill.body.is_none())
                    .map(|hill| LiquidEdge {
                        heights: &hill.heights,
                        scale: 1.0,
                        side: hill.edge,
                        first_only: true,
                    });
                // The liquid body takes the place of the hill: its ring is the whole outline.
                let body = hill.and_then(glass_pass::BodyDraw::of);
                let more_bodies: Vec<Option<glass_pass::BodyDraw>> = state
                    .more_hills
                    .iter()
                    .map(|hill| {
                        hill.as_ref()
                            .filter(|hill| hill.raised())
                            .and_then(glass_pass::BodyDraw::of)
                    })
                    .collect();
                let cut =
                    liquid.is_some() || body.is_some() || more_bodies.iter().any(Option::is_some);
                if over.is_some() {
                    // The first draw since the glass went over the content: what the pass holds
                    // of it is from before.
                    let held = pass.as_ref().map_or(0, GlassPass::content_frame);
                    let _ = self.over_floor.compare_exchange(
                        u64::MAX,
                        held,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    );
                }
                let drawn = match over {
                    // The glass over the content of the window, and the tint the content lies on.
                    // The outline is cut by Direct2D, which fills the very regions the pass drew;
                    // with a hill, by the pass, which writes the coverage.
                    Some(over) => glass_pass::draw_layered(
                        &mut pass,
                        &source_context,
                        frame.as_ref(),
                        &pass_draw,
                        None,
                        &Layers {
                            content: None,
                            tint: over.tint,
                            layering: true,
                            lights_on_content: false,
                            coverage: cut || warp.is_some(),
                            liquid,
                            content_lens: over.content_lens,
                            content_tone: over.content_tone,
                            content_on_top: over.content_on_top,
                            shared,
                            body,
                            more_bodies: &more_bodies,
                            warp,
                        },
                        &mut |_| {},
                    ),
                    // The glass under its content, with a hill: the glass as it is, its outline cut
                    // by the pass.
                    None if cut => glass_pass::draw_layered(
                        &mut pass,
                        &source_context,
                        frame.as_ref(),
                        &pass_draw,
                        None,
                        &Layers {
                            content: None,
                            tint: [0.0; 4],
                            layering: false,
                            lights_on_content: false,
                            coverage: true,
                            liquid,
                            content_lens: 1.0,
                            content_tone: 0.0,
                            content_on_top: false,
                            shared: None,
                            body,
                            more_bodies: &more_bodies,
                            warp: None,
                        },
                        &mut |_| {},
                    ),
                    None => {
                        glass_pass::draw(&mut pass, &source_context, frame.as_ref(), &pass_draw)
                    }
                };
                content_missing = pass.as_ref().is_some_and(|pass| pass.content_missing);
                content_frame = pass.as_ref().map_or(0, GlassPass::content_frame);
                drop(pass);
                match drawn {
                    Ok(image) => image,
                    Err(error) => {
                        glass_pass::give_up(&error);
                        *self.glass_pass.lock().expect("glass pass mutex poisoned") = None;
                        None
                    }
                }
            }
            None => None,
        };
        // A glass that stands over its window draws nothing it cannot draw over the content of: its
        // window, which it would hide, shows as it is until the content is there.
        // Nor an image of the content from an earlier stay over it: a popup shown again
        // would be seen as it last was until its first image came through.
        let stale = content_frame <= self.over_floor.load(Ordering::Relaxed);
        let veiled = over.is_some()
            && (pass_image.is_none() || shared.is_none() || content_missing || stale);
        if over.is_some() {
            self.over_drawn.store(!veiled, Ordering::Relaxed);
            let frame = if veiled { 0 } else { content_frame };
            self.over_frame.store(frame, Ordering::Relaxed);
        }
        let (context, offset) = self.begin_draw()?;
        let result = (|| {
            set_draw_transform(&context, offset);
            unsafe { context.Clear(Some(&D2D1_COLOR_F::default())) };
            for (index, region) in regions(state).enumerate() {
                if veiled {
                    break;
                }
                let mut dest = region.rect;
                // A region with a hill is drawn and cut along it: the first one, or any of a
                // Bar's islands and zones with a body of its own.
                let raised = raised_at(index);
                if let Some(hill) = raised {
                    let rect = hill.bounds([dest.left, dest.top, dest.right, dest.bottom]);
                    dest = D2D_RECT_F {
                        left: rect[0].max(0.0),
                        top: rect[1].max(0.0),
                        right: rect[2].min(state.size.cx as f32),
                        bottom: rect[3].min(state.size.cy as f32),
                    };
                }
                // The pass has drawn in client coordinates; the capture is read where the window
                // stands on its monitor.
                let (region_image, source) = match &pass_image {
                    Some(drawn) => (drawn.cast::<ID2D1Image>()?, dest),
                    None => (
                        image.clone(),
                        D2D_RECT_F {
                            left: (client_origin.x - info.rcMonitor.left) as f32 + dest.left,
                            top: (client_origin.y - info.rcMonitor.top) as f32 + dest.top,
                            right: (client_origin.x - info.rcMonitor.left) as f32 + dest.right,
                            bottom: (client_origin.y - info.rcMonitor.top) as f32 + dest.bottom,
                        },
                    ),
                };
                if warp.is_some() && index == 0 && pass_image.is_some() {
                    // The pass drew the warped surface anywhere between its place and its origin,
                    // coverage included: the whole window is painted from it.
                    let whole = D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: state.size.cx as f32,
                        bottom: state.size.cy as f32,
                    };
                    let brush = region_brush(&context, &region_image, whole, whole)?;
                    unsafe { context.FillRectangle(&whole, &brush) };
                    continue;
                }
                if any_hill && pass_image.is_some() {
                    // The pass wrote the coverage of every outline it drew, the hill's included:
                    // the whole rectangle is painted, a pixel wider than the outline.
                    let whole = D2D_RECT_F {
                        left: dest.left.floor() - 1.0,
                        top: dest.top.floor() - 1.0,
                        right: dest.right.ceil() + 1.0,
                        bottom: dest.bottom.ceil() + 1.0,
                    };
                    let whole = D2D_RECT_F {
                        left: whole.left.max(0.0),
                        top: whole.top.max(0.0),
                        right: whole.right.min(state.size.cx as f32),
                        bottom: whole.bottom.min(state.size.cy as f32),
                    };
                    let brush = region_brush(&context, &region_image, whole, whole)?;
                    unsafe { context.FillRectangle(&whole, &brush) };
                    continue;
                }
                if let Some(hill) = raised {
                    // No pass drew this region (Blur, or a pass that gave up): the blurred capture
                    // fills the outline of the hill as a path.
                    let rect = [
                        region.rect.left,
                        region.rect.top,
                        region.rect.right,
                        region.rect.bottom,
                    ];
                    let mut points = Vec::new();
                    hill.outline(rect, region.radii, &mut points);
                    let path = hill_path(&unsafe { context.GetFactory()? }, &points)?;
                    let brush = region_brush(&context, &region_image, source, dest)?;
                    unsafe { context.FillGeometry(&path, &brush, None) };
                    continue;
                }
                let brush = region_brush(&context, &region_image, source, dest)?;
                self.fill_region(&context, index, &region, &brush)?;
            }
            if pose_grid_requested() {
                let width = state.size.cx as f32;
                let height = state.size.cy as f32;
                let minor = unsafe {
                    context.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 0.10,
                            g: 1.0,
                            b: 0.90,
                            a: 0.55,
                        },
                        None,
                    )?
                };
                let major = unsafe {
                    context.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 1.0,
                            g: 0.0,
                            b: 0.85,
                            a: 0.95,
                        },
                        None,
                    )?
                };
                for (step, brush, thickness) in [(50.0f32, &minor, 1.0f32), (200.0f32, &major, 3.0)]
                {
                    // A screen line falls at local_x ≡ -client_origin.x modulo the mesh.
                    let mut x = (-(client_origin.x as f32)).rem_euclid(step);
                    while x < width {
                        unsafe {
                            context.DrawLine(
                                Vector2 { X: x, Y: 0.0 },
                                Vector2 { X: x, Y: height },
                                brush,
                                thickness,
                                None,
                            )
                        };
                        x += step;
                    }
                    let mut y = (-(client_origin.y as f32)).rem_euclid(step);
                    while y < height {
                        unsafe {
                            context.DrawLine(
                                Vector2 { X: 0.0, Y: y },
                                Vector2 { X: width, Y: y },
                                brush,
                                thickness,
                                None,
                            )
                        };
                        y += step;
                    }
                }
            }
            if pose_grid_requested() {
                // Two gauges in the image. The first is exactly 100 px and reveals the capture's
                // scale factor; the second is worth one frame's displacement and converts the grid
                // offset into frames. The capture is self-sufficient.
                let reference = unsafe {
                    context.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 1.0,
                            g: 0.95,
                            b: 0.0,
                            a: 1.0,
                        },
                        None,
                    )?
                };
                let speed = unsafe {
                    context.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 0.10,
                            g: 1.0,
                            b: 0.25,
                            a: 1.0,
                        },
                        None,
                    )?
                };
                // Green to the right, orange to the left: the color carries the direction.
                let signed = self.pose_staleness.signed_frame_displacement_x();
                let speed = if signed < 0.0 {
                    unsafe {
                        context.CreateSolidColorBrush(
                            &D2D1_COLOR_F {
                                r: 1.0,
                                g: 0.45,
                                b: 0.0,
                                a: 1.0,
                            },
                            None,
                        )?
                    }
                } else {
                    speed
                };
                let travel = (signed.abs() * POSE_SPEED_BAR_GAIN).min(state.size.cx as f32 - 12.0);
                unsafe {
                    context.FillRectangle(
                        &D2D_RECT_F {
                            left: 6.0,
                            top: 6.0,
                            right: 106.0,
                            bottom: 12.0,
                        },
                        &reference,
                    );
                    if travel >= 1.0 {
                        context.FillRectangle(
                            &D2D_RECT_F {
                                left: 6.0,
                                top: 16.0,
                                right: 6.0 + travel,
                                bottom: 22.0,
                            },
                            &speed,
                        );
                    }
                };
            }
            Ok(())
        })();
        // Recorded before EndDraw: the measured duration excludes its flush.
        self.pose_staleness.record(
            captured_at.Duration,
            pose_sampled_at,
            raw_origin,
            now_qpc_100ns(),
            delivered_at,
        );
        if dwm_probe_requested() {
            self.pose_staleness
                .record_presentation(sample_presentation_timing(), pose_sampled_at);
        }
        self.pose_staleness.maybe_report(
            self.hwnd.0 as usize,
            match state.mode {
                RenderMode::Glass(_) => "Glass",
                RenderMode::Blur(_) => "Blur",
                _ => "Raw",
            },
        );
        let end = unsafe { self.surface_interop.EndDraw() };
        result.and(end)
    }
}

/// Imports a WGC frame and keeps a copy of it: the frame pool recycles its DXGI surface as soon as
/// the callback returns, whereas the poller redraws later from those pixels.
fn import_capture(
    source_context: &ID2D1DeviceContext,
    cache: &mut Option<ID2D1Bitmap1>,
    surface: &IDirect3DSurface,
) -> windows::core::Result<ID2D1Bitmap1> {
    let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
    let dxgi: IDXGISurface = unsafe { access.GetInterface()? };
    // Screen capture frames have no guaranteed useful alpha channel. Importing them with the
    // implicit properties may interpret their pixels as fully transparent: the render then succeeds
    // without error, but the CompositionDrawingSurface remains invisible.
    let properties = capture_bitmap_properties();
    let fresh = unsafe { source_context.CreateBitmapFromDxgiSurface(&dxgi, Some(&properties))? };
    let size = unsafe { fresh.GetPixelSize() };
    let reusable = cache
        .as_ref()
        .is_some_and(|kept| unsafe { kept.GetPixelSize() } == size);
    if !reusable {
        *cache = Some(unsafe { source_context.CreateBitmap(size, None, 0, &properties)? });
    }
    let kept = cache.as_ref().expect("cached capture was just created");
    unsafe { kept.CopyFromBitmap(None, &fresh, None)? };
    Ok(fresh)
}

fn capture_bitmap_properties() -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    }
}

fn set_draw_transform(context: &ID2D1DeviceContext, offset: POINT) {
    unsafe {
        context.SetTransform(&Matrix3x2 {
            M11: 1.0,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            M31: offset.x as f32,
            M32: offset.y as f32,
        })
    }
}

/// A region as it is drawn: its rectangle within the client area, and its corner radii in the order
/// of [`GlassGeometry::radii`], bounded on that rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Region {
    rect: D2D_RECT_F,
    radii: [f32; 4],
}

impl Region {
    /// The radius of all four corners, when they share one.
    fn uniform_radius(&self) -> Option<f32> {
        let [first, ..] = self.radii;
        self.radii
            .iter()
            .all(|&radius| radius == first)
            .then_some(first)
    }
}

fn regions(state: &RenderState) -> impl Iterator<Item = Region> + '_ {
    state.geometries.iter().copied().filter_map(|geometry| {
        if !geometry.is_valid() {
            return None;
        }
        let left = geometry.left.clamp(0.0, state.size.cx as f32);
        let top = geometry.top.clamp(0.0, state.size.cy as f32);
        let right = geometry.right.clamp(left, state.size.cx as f32);
        let bottom = geometry.bottom.clamp(top, state.size.cy as f32);
        if right <= left || bottom <= top {
            return None;
        }
        Some(Region {
            rect: D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            },
            radii: geometry.corner_radii(right - left, bottom - top),
        })
    })
}

/// A region as the shader pass takes it: left, top, right, bottom, and the four radii.
fn pass_region(region: Region) -> ([f32; 4], [f32; 4]) {
    let rect = region.rect;
    ([rect.left, rect.top, rect.right, rect.bottom], region.radii)
}

/// A brush that lays the `source` rectangle of `image` on the `dest` rectangle of the client area.
fn region_brush(
    context: &ID2D1DeviceContext,
    image: &ID2D1Image,
    source: D2D_RECT_F,
    dest: D2D_RECT_F,
) -> windows::core::Result<ID2D1ImageBrush> {
    let properties = D2D1_IMAGE_BRUSH_PROPERTIES {
        sourceRectangle: source,
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
    };
    let brush = unsafe { context.CreateImageBrush(image, &properties, None)? };
    unsafe {
        brush.SetTransform(&Matrix3x2 {
            M11: 1.0,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            // Direct2D already places the top-left corner of `sourceRectangle` at the brush's
            // origin. All that remains is to move this origin to the client destination;
            // subtracting `source` a second time forces sampling outside the tile and smears its
            // edge pixels.
            M31: dest.left,
            M32: dest.top,
        });
    }
    Ok(brush)
}

/// Fills `region` with `brush`. Four equal radii take Direct2D's rounded rectangle; otherwise the
/// outline is a path of four arcs, kept in `kept` while the region keeps its shape.
fn fill_outline(
    context: &ID2D1DeviceContext,
    region: &Region,
    brush: &ID2D1Brush,
    kept: &mut Option<(Region, ID2D1PathGeometry)>,
) -> windows::core::Result<()> {
    if let Some(radius) = region.uniform_radius() {
        let rounded = D2D1_ROUNDED_RECT {
            rect: region.rect,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe { context.FillRoundedRectangle(&rounded, brush) };
        return Ok(());
    }
    let path = match kept {
        Some((built_for, path)) if built_for == region => path.clone(),
        _ => {
            let path = region_path(&unsafe { context.GetFactory()? }, region)?;
            *kept = Some((*region, path.clone()));
            path
        }
    };
    unsafe { context.FillGeometry(&path, brush, None) };
    Ok(())
}

/// One step of the outline of a region, clockwise with y down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum OutlineStep {
    Line((f32, f32)),
    /// A quarter circle of `radius` ending at `to`.
    Arc {
        to: (f32, f32),
        radius: f32,
    },
}

/// The outline of a region with its own radius at each corner: where it starts, at the end of the
/// top left corner, then a side and a corner four times. A corner without radius is a line to the
/// point it already stands on.
fn outline_steps(region: &Region) -> ((f32, f32), [OutlineStep; 8]) {
    let D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    } = region.rect;
    let [top_left, top_right, bottom_right, bottom_left] = region.radii;
    let corner = |to: (f32, f32), radius: f32| {
        if radius > 0.0 {
            OutlineStep::Arc { to, radius }
        } else {
            OutlineStep::Line(to)
        }
    };
    (
        (left + top_left, top),
        [
            OutlineStep::Line((right - top_right, top)),
            corner((right, top + top_right), top_right),
            OutlineStep::Line((right, bottom - bottom_right)),
            corner((right - bottom_right, bottom), bottom_right),
            OutlineStep::Line((left + bottom_left, bottom)),
            corner((left, bottom - bottom_left), bottom_left),
            OutlineStep::Line((left, top + top_left)),
            corner((left + top_left, top), top_left),
        ],
    )
}

/// The outline of [`outline_steps`] as a Direct2D path.
fn region_path(
    factory: &ID2D1Factory,
    region: &Region,
) -> windows::core::Result<ID2D1PathGeometry> {
    let point = |(x, y): (f32, f32)| Vector2 { X: x, Y: y };
    let path = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { path.Open()? };
    let (start, steps) = outline_steps(region);
    unsafe {
        sink.BeginFigure(point(start), D2D1_FIGURE_BEGIN_FILLED);
        for step in steps {
            match step {
                OutlineStep::Line(to) => sink.AddLine(point(to)),
                OutlineStep::Arc { to, radius } => sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: point(to),
                    size: D2D_SIZE_F {
                        width: radius,
                        height: radius,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                }),
            }
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
    }
    Ok(path)
}

/// The outline of a hill as a path: a polygon through its points.
fn hill_path(
    factory: &ID2D1Factory,
    points: &[(f32, f32)],
) -> windows::core::Result<ID2D1PathGeometry> {
    let point = |&(x, y): &(f32, f32)| Vector2 { X: x, Y: y };
    let path = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { path.Open()? };
    unsafe {
        if let Some((first, rest)) = points.split_first() {
            sink.BeginFigure(point(first), D2D1_FIGURE_BEGIN_FILLED);
            for next in rest {
                sink.AddLine(point(next));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.Close()?;
    }
    Ok(path)
}

fn client_size(hwnd: HWND) -> windows::core::Result<SIZE> {
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect)? };
    Ok(SIZE {
        cx: (rect.right - rect.left).max(1),
        cy: (rect.bottom - rect.top).max(1),
    })
}

#[cfg(test)]
#[path = "glass_bench.rs"]
mod glass_bench;

#[cfg(test)]
mod tests {
    use super::{
        MaterialMode, MaterialSurfaceSpec, capture_bitmap_properties, probe_requested_for,
    };
    use windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_IGNORE;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    #[test]
    fn absent_probe_is_disabled() {
        if std::env::var_os("LOOF_MATERIAL_SURFACE_PROBE").is_none() {
            assert!(!probe_requested_for("dock"));
        }
    }

    #[test]
    fn captured_monitor_pixels_ignore_the_undefined_alpha_channel() {
        let properties = capture_bitmap_properties();
        assert_eq!(properties.pixelFormat.format, DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(properties.pixelFormat.alphaMode, D2D1_ALPHA_MODE_IGNORE);
    }

    #[test]
    fn default_veil_is_the_historical_hard_coded_one() {
        let veil = super::SystemVeil::default();
        assert_eq!(veil.controller_values(), ((88, 80, 110), 0.35, 0.25));
        assert_eq!(MaterialSurfaceSpec::off().veil, veil);
    }

    #[test]
    fn a_calmed_surface_carries_no_wind_and_no_frost() {
        use super::{GlassProbeSettings, Wind};
        let gale = Wind {
            intensity: 1.0,
            frequency: 1.0,
            variability: 1.0,
        };
        let regions = vec![shape((0.0, 0.0, 400.0, 64.0), [12.0; 4])];
        // Custom Glass: the wind stops, the lens and the Chromatic motion stay.
        let glass = GlassProbeSettings {
            wind: gale,
            motion_animated: true,
            ..GlassProbeSettings::DEFAULT
        };
        let spec = MaterialSurfaceSpec {
            mode: MaterialMode::CustomGlass,
            blur_radius: glass.blur_radius,
            glass: Some(glass),
            regions: regions.clone(),
            ..MaterialSurfaceSpec::off()
        };
        let calmed = spec.clone().calmed();
        assert!(calmed.is_valid());
        let calmed_glass = calmed.glass.expect("Custom Glass keeps its settings");
        assert!(!calmed_glass.wind.is_on());
        assert_eq!(
            calmed_glass,
            GlassProbeSettings {
                wind: Wind::OFF,
                ..glass
            }
        );
        // Custom Blur frosted by Windy: back to the plain blur.
        let frosted = MaterialSurfaceSpec {
            mode: MaterialMode::Blur,
            blur_radius: 24.0,
            glass: Some(GlassProbeSettings::frosted(24.0, gale)),
            regions,
            ..MaterialSurfaceSpec::off()
        };
        let calmed = frosted.calmed();
        assert!(calmed.is_valid());
        assert_eq!(calmed.mode, MaterialMode::Blur);
        assert!(calmed.glass.is_none());
        // Without a Glass, nothing changes.
        assert_eq!(
            MaterialSurfaceSpec::off().calmed(),
            MaterialSurfaceSpec::off()
        );
    }

    #[test]
    fn veil_values_are_clamped_and_never_non_finite() {
        let veil = super::SystemVeil {
            color: (1, 2, 3),
            strength: 1.7,
            depth: -0.4,
        };
        assert_eq!(veil.controller_values(), ((1, 2, 3), 1.0, 0.0));
        let veil = super::SystemVeil {
            color: (1, 2, 3),
            strength: f32::NAN,
            depth: f32::INFINITY,
        };
        assert_eq!(veil.controller_values(), ((1, 2, 3), 0.35, 0.25));
    }

    fn glass(refraction: f32, neon: bool) -> super::GlassProbeSettings {
        super::GlassProbeSettings {
            blur_radius: 2.0,
            refraction,
            neon,
            motion_image_preservation: 0.5,
            ..super::GlassProbeSettings::DEFAULT
        }
    }

    #[test]
    fn a_glass_blends_into_another_and_a_stage_fades_in() {
        let (from, to) = (glass(10.0, false), glass(30.0, true));
        assert_eq!(from.blended(to, 0.0), from);
        // Neon contours come in with their strength, from nothing.
        let early = from.blended(to, 0.01);
        assert!(early.neon && early.neon_intensity < 0.02);
        let quarter = from.blended(to, 0.25);
        assert!((quarter.refraction - 15.0).abs() < 1e-4);
        assert!((quarter.neon_intensity - 0.25).abs() < 1e-4);
        assert_eq!(from.blended(to, 1.0), to);
        // No Chromatic motion on either side: the picture stays whole all along.
        assert_eq!(quarter.motion_image_preservation, 1.0);
        assert_eq!(quarter.motion_mix, 0.0);
        assert!(quarter.is_valid());
    }

    #[test]
    fn off_spec_is_valid_and_has_no_regions() {
        let spec = MaterialSurfaceSpec::off();
        assert_eq!(spec.mode, MaterialMode::Off);
        assert!(spec.regions.is_empty());
        assert!(spec.is_valid());
    }

    fn region_state(geometries: Vec<crate::composition::GlassGeometry>) -> super::RenderState {
        super::RenderState {
            size: windows::Win32::Foundation::SIZE { cx: 400, cy: 120 },
            geometries,
            hill: None,
            more_hills: Vec::new(),
            mode: super::RenderMode::Off,
        }
    }

    fn shape(
        (left, top, right, bottom): (f32, f32, f32, f32),
        radii: [f32; 4],
    ) -> crate::composition::GlassGeometry {
        crate::composition::GlassGeometry {
            left,
            top,
            right,
            bottom,
            radius_top_left: radii[0],
            radius_top_right: radii[1],
            radius_bottom_right: radii[2],
            radius_bottom_left: radii[3],
        }
    }

    #[test]
    fn four_equal_radii_draw_and_reach_the_pass_as_before() {
        let edges = (10.25, 4.5, 210.75, 60.0);
        let state = region_state(vec![
            shape(edges, [16.0; 4]),
            shape(edges, [100.0; 4]),
            shape((-20.0, -5.0, 450.0, 130.0), [12.0; 4]),
            shape(edges, [0.0; 4]),
            shape((5.0, 5.0, 6.5, 9.0), [3.0; 4]),
            shape((0.3, 0.7, 399.6, 37.2), [18.6; 4]),
        ]);
        // Rectangle and radius of each region before four radii were drawn, as bits: the single
        // rounded rectangle of the clip, and the pass took the radius four times.
        const BEFORE: [[u32; 5]; 6] = [
            [0x41240000, 0x40900000, 0x4352c000, 0x42700000, 0x41800000],
            [0x41240000, 0x40900000, 0x4352c000, 0x42700000, 0x41de0000],
            [0x0, 0x0, 0x43c80000, 0x42f00000, 0x41400000],
            [0x41240000, 0x40900000, 0x4352c000, 0x42700000, 0x0],
            [0x40a00000, 0x40a00000, 0x40d00000, 0x41100000, 0x3f400000],
            [0x3e99999a, 0x3f333333, 0x43c7cccd, 0x4214cccd, 0x41920000],
        ];
        let regions = super::regions(&state).collect::<Vec<_>>();
        assert_eq!(regions.len(), BEFORE.len());
        for (region, before) in regions.into_iter().zip(BEFORE) {
            let radius = region.uniform_radius().expect("four equal radii stay one");
            let rect = region.rect;
            assert_eq!(
                [rect.left, rect.top, rect.right, rect.bottom, radius].map(f32::to_bits),
                before
            );
            let (pass_shape, pass_radii) = super::pass_region(region);
            assert_eq!(
                pass_shape.map(f32::to_bits),
                [before[0], before[1], before[2], before[3]]
            );
            assert_eq!(pass_radii.map(f32::to_bits), [before[4]; 4]);
        }
    }

    #[test]
    fn unequal_radii_reach_the_pass_at_their_corners() {
        let state = region_state(vec![
            shape((10.0, 20.0, 110.0, 60.0), [1.0, 2.0, 3.0, 4.0]),
            shape((10.0, 20.0, 110.0, 60.0), [0.0, 19.0, 35.0, 500.0]),
        ]);
        let regions = super::regions(&state).collect::<Vec<_>>();
        assert_eq!(regions[0].uniform_radius(), None);
        assert_eq!(
            super::pass_region(regions[0]),
            ([10.0, 20.0, 110.0, 60.0], [1.0, 2.0, 3.0, 4.0])
        );
        // Beyond half the shorter side (20), a radius is bounded as the shader bounds it.
        assert_eq!(regions[1].radii, [0.0, 19.0, 20.0, 20.0]);
        assert_eq!(super::pass_region(regions[1]).1, [0.0, 19.0, 20.0, 20.0]);
    }

    #[test]
    fn the_outline_turns_each_corner_by_its_own_radius() {
        use super::OutlineStep::{Arc, Line};
        let region = super::Region {
            rect: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
                left: 10.0,
                top: 20.0,
                right: 110.0,
                bottom: 60.0,
            },
            radii: [0.0, 12.0, 4.0, 20.0],
        };
        assert_eq!(
            super::outline_steps(&region),
            (
                (10.0, 20.0),
                [
                    Line((98.0, 20.0)),
                    Arc {
                        to: (110.0, 32.0),
                        radius: 12.0
                    },
                    Line((110.0, 56.0)),
                    Arc {
                        to: (106.0, 60.0),
                        radius: 4.0
                    },
                    Line((30.0, 60.0)),
                    Arc {
                        to: (10.0, 40.0),
                        radius: 20.0
                    },
                    Line((10.0, 20.0)),
                    // A square corner: a line to where the outline already stands.
                    Line((10.0, 20.0)),
                ]
            )
        );
    }

    #[test]
    fn the_clip_path_cuts_each_corner_by_its_own_radius() {
        use windows::Win32::Graphics::Direct2D::{
            D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Factory,
        };
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .expect("a Direct2D factory");
        // Top left square, top right 12, bottom right 4, bottom left 500 (bounded to 20).
        let state = region_state(vec![shape(
            (10.0, 20.0, 110.0, 60.0),
            [0.0, 12.0, 4.0, 500.0],
        )]);
        let region = super::regions(&state).next().expect("one region");
        let path = super::region_path(&factory, &region).expect("a path");
        let inside = |x: f32, y: f32| {
            unsafe { path.FillContainsPoint(windows_numerics::Vector2 { X: x, Y: y }, None, 0.01) }
                .expect("a hit test")
                .as_bool()
        };
        assert!(inside(10.5, 20.5), "a square corner keeps its tip");
        assert!(
            !inside(109.0, 21.0),
            "a radius of 12 cuts the top right tip"
        );
        assert!(inside(106.0, 24.0));
        assert!(
            !inside(109.5, 59.5),
            "a radius of 4 cuts the bottom right tip"
        );
        assert!(inside(108.0, 58.0));
        assert!(
            !inside(13.0, 57.0),
            "a radius of 20 cuts the bottom left tip"
        );
        assert!(inside(18.0, 50.0));
        // The 20 of the bottom left corner reaches the middle of the left side, not beyond.
        assert!(inside(10.5, 39.0));
        assert!(!inside(10.5, 45.0));
    }
}

#[cfg(test)]
mod reshaper_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::Reshaper;

    #[derive(Default)]
    struct Owner {
        reshaper: Reshaper,
        draws: AtomicUsize,
    }

    fn draw(owner: &Owner) {
        owner.draws.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_micros(200));
    }

    fn request(owner: &Arc<Owner>, linger: Duration) -> bool {
        Reshaper::request(owner, |owner| &owner.reshaper, draw, linger)
    }

    /// Waits up to two seconds for `done`.
    fn eventually(done: impl Fn() -> bool) -> bool {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        done()
    }

    #[test]
    fn a_wave_of_shapes_is_drawn_by_a_single_thread() {
        let owner = Arc::new(Owner::default());
        let linger = Duration::from_millis(300);
        let started: usize = (0..40)
            .map(|_| {
                let started = request(&owner, linger);
                // A shape every 2 ms, as a wave sets one on every frame.
                std::thread::sleep(Duration::from_millis(2));
                usize::from(started)
            })
            .sum();
        assert_eq!(started, 1, "one thread for the whole wave");
        // The last shape is drawn.
        let asked = owner.draws.load(Ordering::SeqCst);
        assert!(!request(&owner, linger), "the running thread takes it");
        assert!(eventually(|| owner.draws.load(Ordering::SeqCst) > asked));
        assert!(owner.draws.load(Ordering::SeqCst) <= 41);
    }

    #[test]
    fn the_thread_ends_after_its_linger_and_a_new_shape_starts_another() {
        let owner = Arc::new(Owner::default());
        let linger = Duration::from_millis(20);
        assert!(request(&owner, linger));
        assert!(eventually(|| owner.draws.load(Ordering::SeqCst) == 1));
        assert!(eventually(|| !owner
            .reshaper
            .running
            .load(Ordering::SeqCst)));
        // Only the test holds the owner once the thread has ended.
        assert!(eventually(|| Arc::strong_count(&owner) == 1));
        assert!(request(&owner, linger), "a new thread after the linger");
        assert!(eventually(|| owner.draws.load(Ordering::SeqCst) == 2));
    }

    #[test]
    fn shapes_set_from_many_threads_are_all_drawn_at_last() {
        let owner = Arc::new(Owner::default());
        let linger = Duration::from_millis(5);
        for round in 0..20 {
            let setters: Vec<_> = (0..4)
                .map(|_| {
                    let owner = Arc::clone(&owner);
                    std::thread::spawn(move || {
                        for _ in 0..25 {
                            request(&owner, linger);
                        }
                    })
                })
                .collect();
            for setter in setters {
                setter.join().expect("a setter");
            }
            assert!(
                eventually(|| !owner.reshaper.dirty.load(Ordering::SeqCst)),
                "round {round}: no shape left undrawn"
            );
            // Every other round, let the thread end, so that requests race with its stop.
            if round % 2 == 0 {
                std::thread::sleep(Duration::from_millis(6));
            }
        }
    }
}
