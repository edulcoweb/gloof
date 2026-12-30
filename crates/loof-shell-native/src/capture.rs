use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::UI::WindowId;
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_MULTI_THREADED, D2D1CreateFactory, ID2D1Device, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
    IDXGIAdapter3, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{IInspectable, Interface};
use windows_collections::IIterable;

use crate::capture_exclusion::IDisplayGraphicsCaptureSession;

const CAPTURE_PROBE_ENV: &str = "LOOF_CAPTURE_PROBE";
const MIN_CAPTURE_EXCLUSION_BUILD: u32 = 28_000;
const BUFFER_COUNT: i32 = 2;
const FRAME_INTERVAL_60_HZ: i64 = 10_000_000 / 60;
/// Cadence of the economy mode (4 frames/s), when a fullscreen application has the foreground:
/// Windows delivers at most one frame per interval, always the most recent.
const FRAME_INTERVAL_ECONOMY: i64 = 10_000_000 / 4;
/// Units of a `TimeSpan` (100 ns) in one second.
const TIME_SPAN_PER_SECOND: i64 = 10_000_000;
/// Highest cadence asked of a capture, whatever the screen: its cost follows the frames it
/// delivers. Above 240 Hz, the interval of this cadence exceeds the period of the screen:
/// the capture skips compositions by construction, and a material behind a moving window can lag
/// one screen frame behind.
const CAPTURE_RATE_MAX: i64 = 240;
/// Rate assumed for a slower screen or one whose rate Windows does not tell.
const CAPTURE_RATE_MIN: i64 = 60;
/// The full interval is the period of the screen divided by this (half a period): see
/// [`full_interval`].
const FULL_INTERVAL_DIVISOR: i64 = 2;
/// Overrides the cadence of every capture, in frames per second: for measurements, where the same
/// screen has to be captured at two cadences.
const CAPTURE_RATE_ENV: &str = "LOOF_CAPTURE_FPS";

/// Incremented on each display change: a capture at full cadence reads the rate of its screen
/// again when it sees a new value.
static DISPLAY_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Refresh rate of a screen, as Windows reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefreshRate {
    /// Exact rate of the display configuration, `numerator / denominator` hertz (143981/1000).
    Rational { numerator: u32, denominator: u32 },
    /// Whole hertz of the display mode, rounded down by Windows (143 for 143.98 Hz).
    Rounded(u32),
    /// Neither source answered.
    Unknown,
}

impl std::fmt::Display for RefreshRate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Rational {
                numerator,
                denominator,
            } if denominator > 0 => write!(
                formatter,
                "{:.3} Hz ({numerator}/{denominator}, display configuration)",
                f64::from(numerator) / f64::from(denominator)
            ),
            Self::Rational { .. } => formatter.write_str("invalid rational rate"),
            Self::Rounded(hz) => write!(formatter, "{hz} Hz (rounded display mode)"),
            Self::Unknown => formatter.write_str("unknown rate"),
        }
    }
}

/// Interval between two frames of a capture at full cadence, in units of 100 ns.
///
/// `MinUpdateInterval` is a floor between two delivered frames, and Windows Graphics Capture
/// delivers at most one frame per composition of the screen. An interval above the period of the
/// screen makes it skip a composition from time to time, and a skipped composition is a background
/// one frame late behind a moving window. The interval is therefore half the period. A
/// floor of seven eighths of the period still lost one frame in six: measured on 2 Dec. 2026 on a
/// 144 Hz screen, 596 to 640 frames in 5 s at 6.08 ms, 716 to 719 at 4.17 ms, and 55 of 60 on a
/// 60 Hz screen at 14.6 ms. Half a period does not raise the cadence: Windows delivers at most one
/// frame per composition, and the compositions of a screen at its own rate are a period apart.
///
/// A rate read rounded down (143 for 143.98 Hz) gives a slightly longer half period, still far
/// below the real period. Slower screens and unknown rates count 60 Hz. A screen faster than [`CAPTURE_RATE_MAX`] gets
/// the interval of that cadence, a whole one: the capture then skips compositions by construction.
/// `forced_fps` (`LOOF_CAPTURE_FPS`) sets the cadence as is.
fn full_interval(refresh: RefreshRate, forced_fps: Option<i64>) -> i64 {
    if let Some(fps) = forced_fps.filter(|fps| *fps > 0) {
        return TIME_SPAN_PER_SECOND / fps;
    }
    let (numerator, denominator) = match refresh {
        RefreshRate::Rational {
            numerator,
            denominator,
        } if numerator > 0 && denominator > 0 => (u64::from(numerator), u64::from(denominator)),
        RefreshRate::Rounded(hz) if hz > 0 => (u64::from(hz), 1),
        _ => (CAPTURE_RATE_MIN as u64, 1),
    };
    let (numerator, denominator) = if numerator < CAPTURE_RATE_MIN as u64 * denominator {
        (CAPTURE_RATE_MIN as u64, 1)
    } else {
        (numerator, denominator)
    };
    let period = (TIME_SPAN_PER_SECOND as u64 * denominator / numerator) as i64;
    let ceiling = TIME_SPAN_PER_SECOND / CAPTURE_RATE_MAX;
    if period < ceiling {
        ceiling
    } else {
        period / FULL_INTERVAL_DIVISOR
    }
}

/// The full interval to apply after a display change: `None` under the economy cadence (leaving it
/// reads the rate anyway) or when the rate gives the interval already applied. `read` is only
/// called at full cadence.
fn refreshed_full_interval(economy: bool, applied: i64, read: impl FnOnce() -> i64) -> Option<i64> {
    if economy {
        return None;
    }
    let interval = read();
    (interval != applied).then_some(interval)
}

/// Refresh rate of a monitor in its current mode: exact from the display configuration, rounded
/// from the display mode when the configuration does not answer.
fn monitor_refresh_rate(monitor: HMONITOR) -> RefreshRate {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: fills a local structure of the size it announces.
    if !unsafe { GetMonitorInfoW(monitor, std::ptr::from_mut(&mut info).cast()) }.as_bool() {
        return RefreshRate::Unknown;
    }
    if let Some(rate) = configured_refresh_rate(&info.szDevice) {
        return rate;
    }
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: the device name is nul-terminated and the mode has the size it announces.
    let known = unsafe {
        EnumDisplaySettingsW(
            windows::core::PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
    }
    .as_bool();
    if known {
        RefreshRate::Rounded(mode.dmDisplayFrequency)
    } else {
        RefreshRate::Unknown
    }
}

/// Exact refresh rate of the active display path whose source is the GDI device `device`
/// (`\\.\DISPLAY1`), from `QueryDisplayConfig`.
fn configured_refresh_rate(device: &[u16]) -> Option<RefreshRate> {
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
        GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};

    let device = &device[..device.iter().position(|unit| *unit == 0)?];
    // The configuration may change between the two calls: a few attempts, then the fallback.
    for _ in 0..3 {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        // SAFETY: both counts are local.
        if unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        } != ERROR_SUCCESS
        {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![
            // SAFETY: a plain C structure, all zero is a valid value.
            unsafe { std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>() };
            mode_count as usize
        ];
        // SAFETY: the arrays hold the counts passed with them.
        let status = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if status != ERROR_SUCCESS {
            return None;
        }
        paths.truncate(path_count as usize);
        return paths.iter().find_map(|path| {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source.header.adapterId = path.sourceInfo.adapterId;
            source.header.id = path.sourceInfo.id;
            // SAFETY: the header announces the size of the structure that holds it.
            if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } != 0 {
                return None;
            }
            let name = &source.viewGdiDeviceName;
            let name = &name[..name
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(name.len())];
            let rate = path.targetInfo.refreshRate;
            (name == device && rate.Numerator > 0 && rate.Denominator > 0).then_some(
                RefreshRate::Rational {
                    numerator: rate.Numerator,
                    denominator: rate.Denominator,
                },
            )
        });
    }
    None
}

/// The cadence forced by `LOOF_CAPTURE_FPS`, read once.
fn forced_capture_rate() -> Option<i64> {
    static OVERRIDE: OnceLock<Option<i64>> = OnceLock::new();
    *OVERRIDE.get_or_init(|| {
        std::env::var(CAPTURE_RATE_ENV)
            .ok()
            .and_then(|value| value.trim().parse::<i64>().ok())
            .filter(|rate| (30..=360).contains(rate))
    })
}

/// Interval between two frames of a capture of `monitor` at full cadence, in units of 100 ns, and
/// the rate it comes from (for the log).
fn full_interval_100ns(monitor: HMONITOR) -> (i64, RefreshRate) {
    let forced = forced_capture_rate();
    // A forced cadence does not need the rate of the screen.
    let refresh = if forced.is_some() {
        RefreshRate::Unknown
    } else {
        monitor_refresh_rate(monitor)
    };
    (full_interval(refresh, forced), refresh)
}

/// Describes a full interval and its origin in the log. The floor taken from a screen allows more
/// frames than the screen composes: the cadence received is that of the screen.
fn describe_full_interval(interval: i64, refresh: RefreshRate) -> String {
    match forced_capture_rate() {
        Some(fps) => format!("at most {fps} frames/s, forced by {CAPTURE_RATE_ENV}"),
        None => format!(
            "one frame per composition of the screen at {refresh}, floor {interval} x 100 ns"
        ),
    }
}

/// The screens changed (`WM_DISPLAYCHANGE`): each capture at full cadence reads the refresh rate of
/// its screen again and follows it. A capture busy in a reentrant call follows on its next
/// check of its screen ([`CaptureSubscription::matches_window`]).
pub fn display_changed() {
    DISPLAY_GENERATION.fetch_add(1, Ordering::AcqRel);
    let captures = CAPTURE_MANAGER.with(|manager| {
        manager
            .try_borrow()
            .map(|manager| {
                manager
                    .monitors
                    .values()
                    .filter_map(Weak::upgrade)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    for capture in captures {
        capture.follow_display_change();
    }
}

const FRAME_INTERVAL_60_HZ_DURATION: Duration =
    Duration::from_nanos((FRAME_INTERVAL_60_HZ * 100) as u64);
const TELEMETRY_REPORT_EVERY_FRAMES: u64 = 600;
const TELEMETRY_SAMPLE_CAPACITY: usize = 600;
/// Short window: one point every ~2.4 s at 50 fps. Fine enough to place a perceived glitch within
/// the session, wide enough for the percentiles to keep a meaning. The capacity equals the period,
/// so that a report does not overlap the previous one and does not smooth out what we are looking
/// for.
const POSE_REPORT_EVERY_SAMPLES: u64 = 120;
const POSE_SAMPLE_CAPACITY: usize = 120;
/// Frames of lead applied to the background crop, **signed**. Positive aims at the future position,
/// negative at the past position; 0 disables the compensation.
///
/// The first attempt showed that a positive lead worsens the defect monotonically, from 1 to 3
/// frames. The crop is therefore already ahead, which is explained if `ClientToScreen` returns the
/// window's logical position, updated immediately during the drag, whereas DWM composes its visual
/// move later. The background then runs ahead of the displayed window, and the correction consists
/// in delaying the crop, not in advancing it.
const POSE_LEAD_ENV: &str = "LOOF_POSE_LEAD_FRAMES";
/// Safeguard: beyond it, the extrapolation would make jumps worse than the defect it corrects.
const POSE_LEAD_MAX_PIXELS: f64 = 240.0;
/// Overlays a grid aligned on the desktop coordinates. Its lines exist at every multiple of the
/// mesh in the screen frame: their position in the window therefore only depends on
/// `client_origin`. If the crop is right, the grid stays pinned to the desktop while the window
/// slides; any offset can then be read in pixels on a capture, instead of being judged.
const POSE_GRID_ENV: &str = "LOOF_POSE_GRID";
/// The speed bar is drawn at this multiple of a frame's displacement. A slow displacement is worth
/// 2 to 5 px, a length that measures nothing: amplifying it brings the uncertainty from ±50% down
/// to a few percent, without changing what is measured.
pub const POSE_SPEED_BAR_GAIN: f32 = 10.0;
/// Position polling period, in milliseconds; 0 disables. The crop is only recomputed when a WGC
/// frame arrives, i.e. ~50 Hz, whereas DWM moves the window much more often. Between two
/// recomputations the error climbs up to `speed × period` and then falls back: a sawtooth whose
/// amplitude, not its phase, is what is visible. Polling faster reduces it accordingly. Since the
/// background behind is static, redrawing requires a fresh position, not fresh pixels.
const POSE_POLL_ENV: &str = "LOOF_POSE_POLL_MS";
/// Time constant of the crop smoothing, in milliseconds; 0 disables. The remaining residual no
/// longer depends on speed: it is an offset of about ten pixels readjusted in jerks, which the eye
/// reads as a crackle. Filtering the position with a low-pass gives the background an inertia: the
/// discrete corrections become a continuous glide. We trade instantaneous accuracy for smoothness,
/// which is a rendering trade-off, not a correction — the background is decorative, not
/// informative.
const POSE_DAMPING_ENV: &str = "LOOF_POSE_DAMPING_MS";
/// Reasonable starting point: long enough to smooth jerks of a few milliseconds, short enough for
/// the added lag to stay under one frame. To be tuned by visual observation.
const POSE_DAMPING_DEFAULT_MS: f64 = 12.0;
/// Beyond it, we resync without filtering: a jump of this size is a deliberate move or a monitor
/// change, not a jerk to smooth, and damping it would give a long drift.
const POSE_DAMPING_SNAP_PIXELS: f64 = 300.0;
/// Probes the actual display instant at DWM; 1 enables, absent disables. The only link of the chain
/// never measured: the position is sampled at an arbitrary instant of the display cycle, but it is
/// only seen at the next vertical sweep. The gap between the two is the position's age when it
/// reaches the screen, and only that age is visible.
const POSE_DWM_ENV: &str = "LOOF_POSE_DWM";
/// Exact crop delay, in decimal milliseconds; 0 disables. Replaces `LOOF_POSE_LEAD_FRAMES` when
/// set.
///
/// A negative lead aims at a past position, but extrapolated it from the previous draw alone.
/// Polled at 1 ms, this displacement is worth 0, 1 or 2 whole px, multiplied by `lead / 1 ms`: a
/// quantization noise proportional to the lead, which prevented reaching the ~13 ms measured. A
/// past position does not have to be predicted: it was recorded. We re-read it from the history.
const POSE_DELAY_ENV: &str = "LOOF_POSE_DELAY_MS";
/// Locks the poller onto the DWM composition instead of a fixed period; 1 enables.
///
/// Polled every millisecond, the draws land at an arbitrary phase of the cycle: depending on the
/// case, the surface leaves in the same composition as the window's move or in the next one. Two
/// latencies alternate, and a fixed delay can only aim at their midpoint — the "ghost" effect
/// observed under 4 ms. Drawing right after each composition fixes the phase, hence the latency,
/// which a constant delay can then compensate.
const POSE_VSYNC_ENV: &str = "LOOF_POSE_VSYNC";
/// gloof drives the window drag itself; 1 enables, and implies `LOOF_POSE_VSYNC`.
///
/// Left to Windows's modal loop, the HWND's move happens at an instant we do not choose, and the
/// crop runs behind. Driven, it happens on the same tick as the draw: `SetWindowPos` then crop at
/// that position, both before the composition deadline, hence in the same frame. The price: the
/// window follows the cursor with at most one frame of lag.
const POSE_OWNED_DRAG_ENV: &str = "LOOF_POSE_OWNED_DRAG";
/// History bound: well beyond the maximum delay, so that a position earlier than the target always
/// exists as long as the window moves.
const POSE_HISTORY_CAPACITY: usize = 512;

pub fn pose_damping_tau_ms() -> Option<f64> {
    static TAU: OnceLock<Option<f64>> = OnceLock::new();
    *TAU.get_or_init(|| {
        let millis = std::env::var(POSE_DAMPING_ENV)
            .ok()
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(POSE_DAMPING_DEFAULT_MS)
            .clamp(0.0, 200.0);
        if millis <= 0.0 {
            eprintln!("[loof-native] damping: disabled");
            return None;
        }
        eprintln!("[loof-native] damping: {millis:.1} ms");
        Some(millis)
    })
}

pub fn pose_poll_interval() -> Option<Duration> {
    static POLL: OnceLock<Option<Duration>> = OnceLock::new();
    *POLL.get_or_init(|| {
        let millis = std::env::var(POSE_POLL_ENV)
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(0)
            .clamp(0, 100);
        if millis == 0 {
            return None;
        }
        eprintln!("[loof-native] position polling: {millis} ms");
        Some(Duration::from_millis(millis))
    })
}

pub fn pose_grid_requested() -> bool {
    static GRID: OnceLock<bool> = OnceLock::new();
    *GRID.get_or_init(|| {
        let requested = std::env::var(POSE_GRID_ENV).is_ok_and(|value| value.trim() == "1");
        if requested {
            eprintln!("[loof-native] screen grid active: 50 and 200 px cells");
        }
        requested
    })
}

pub fn dwm_probe_requested() -> bool {
    static PROBE: OnceLock<bool> = OnceLock::new();
    *PROBE.get_or_init(|| {
        let requested = std::env::var(POSE_DWM_ENV).is_ok_and(|value| value.trim() == "1");
        if requested {
            eprintln!("[loof-native] DWM presentation probe active");
        }
        requested
    })
}

/// Display instants read at DWM, converted into the unit common to the other measurements.
///
/// `vblank_100ns` is the last vertical sweep *known to the compositor*: DWM updates it
/// asynchronously, so it can date back several periods. This lag does not prevent placing an
/// instant in the cycle, the phase being read modulo `period_100ns`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentationTiming {
    pub vblank_100ns: i64,
    pub period_100ns: i64,
}

/// The queried cycle is the whole desktop's: since Windows 8.1, the API rejects any non-null HWND
/// with `E_INVALIDARG`. A single display clock exists per monitor, the window changes nothing to
/// it.
pub fn sample_presentation_timing() -> Option<PresentationTiming> {
    static FAILURE_LOGGED: AtomicBool = AtomicBool::new(false);
    let mut info = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    if let Err(error) = unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut info) } {
        if !FAILURE_LOGGED.swap(true, Ordering::Relaxed) {
            eprintln!("[loof-native] DWM probe rejected: {error}");
        }
        return None;
    }
    Some(PresentationTiming {
        vblank_100ns: qpc_ticks_to_100ns(info.qpcVBlank as i64),
        period_100ns: qpc_ticks_to_100ns(info.qpcRefreshPeriod as i64),
    })
}

pub fn pose_owned_drag_requested() -> bool {
    static OWNED: OnceLock<bool> = OnceLock::new();
    *OWNED.get_or_init(|| {
        let requested = std::env::var(POSE_OWNED_DRAG_ENV).is_ok_and(|value| value.trim() == "1");
        if requested {
            eprintln!("[loof-native] driven window drag requested");
        }
        requested
    })
}

pub fn pose_vsync_requested() -> bool {
    static VSYNC: OnceLock<bool> = OnceLock::new();
    *VSYNC.get_or_init(|| {
        let requested = pose_owned_drag_requested()
            || std::env::var(POSE_VSYNC_ENV).is_ok_and(|value| value.trim() == "1");
        if requested {
            eprintln!("[loof-native] prober locked to the DWM composition");
        }
        requested
    })
}

pub fn pose_delay_100ns() -> Option<i64> {
    static DELAY: OnceLock<Option<i64>> = OnceLock::new();
    *DELAY.get_or_init(|| {
        let millis = std::env::var(POSE_DELAY_ENV)
            .ok()
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
            .clamp(0.0, 50.0);
        if millis <= 0.0 {
            return None;
        }
        eprintln!("[loof-native] exact alignment delay: {millis:.2} ms (lead ignored)");
        Some((millis * 10_000.0) as i64)
    })
}

pub fn pose_lead_100ns() -> i64 {
    static LEAD: OnceLock<i64> = OnceLock::new();
    *LEAD.get_or_init(|| {
        // Decimal: the measurement places the optimum around -0.8 frame, which integers cannot aim
        // at.
        let frames = std::env::var(POSE_LEAD_ENV)
            .ok()
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
            .clamp(-8.0, 8.0);
        eprintln!("[loof-native] alignment lead: {frames:.2} frame(s)");
        (frames * FRAME_INTERVAL_60_HZ as f64) as i64
    })
}
/// Beyond ten intervals at 60 fps, the gap no longer describes a crop offset but a capture resume
/// or a dormant frame: another phenomenon, which would skew the p95.
const POSE_STALENESS_CEILING_100NS: i64 = FRAME_INTERVAL_60_HZ * 10;
const FORCED_FAILURE_ENV: &str = "LOOF_CAPTURE_FAIL_AFTER_FRAMES";
/// Interval of a paused capture: an hour, in units of 100 ns.
const PAUSED_INTERVAL: i64 = 3_600 * TIME_SPAN_PER_SECOND;

static FORCED_FAILURE_USED: AtomicBool = AtomicBool::new(false);
static DEVICE_RESET_REQUESTED: AtomicBool = AtomicBool::new(false);
static DEVICE_GENERATION: AtomicU64 = AtomicU64::new(1);
static SYSTEM_SUSPENDED: AtomicBool = AtomicBool::new(false);

/// The process's dedicated GPU memory on the first adapter, in MB, for the capture's diagnostic
/// lines. Read only when a capture starts or stops, never per frame.
pub fn gpu_usage_mb() -> Option<u64> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let adapter: IDXGIAdapter3 = unsafe { factory.EnumAdapters1(0) }.ok()?.cast().ok()?;
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
    Some(info.CurrentUsage / (1024 * 1024))
}

/// A diagnostic line of glass.log with the GPU memory at this step.
pub fn log_gpu_step(step: &str) {
    let usage = gpu_usage_mb().map_or_else(|| "?".to_owned(), |mb| mb.to_string());
    crate::glass_log::line(&format!("gpu {usage} MB: {step}"));
}

thread_local! {
    static CAPTURE_MANAGER: RefCell<CaptureManager> = RefCell::new(CaptureManager::default());
    static CAPTURE_EXCLUDED_WINDOWS: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
}

pub fn probe_requested_for(kind: &str) -> bool {
    std::env::var(CAPTURE_PROBE_ENV).is_ok_and(|value| {
        value.split(',').map(str::trim).any(|candidate| {
            candidate.eq_ignore_ascii_case("all") || candidate.eq_ignore_ascii_case(kind)
        })
    })
}

fn require_capture_exclusion_support() -> windows::core::Result<u32> {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    let status = unsafe { RtlGetVersion(&mut version) };
    if status.0 < 0 {
        return Err(windows::core::Error::new(
            windows::core::HRESULT(0x8000_4005u32 as i32),
            "Unable to determine the Windows build required by Custom Blur",
        ));
    }
    if !capture_exclusion_supported(version.dwBuildNumber) {
        return Err(windows::core::Error::new(
            windows::core::HRESULT(0x8000_4001u32 as i32),
            format!(
                "Custom Blur requires Windows 11 26H1 (build {MIN_CAPTURE_EXCLUSION_BUILD}) or newer; detected build {}",
                version.dwBuildNumber
            ),
        ));
    }
    Ok(version.dwBuildNumber)
}

fn capture_exclusion_supported(build: u32) -> bool {
    build >= MIN_CAPTURE_EXCLUSION_BUILD
}

/// Whether this Windows can run Custom Blur and Custom Glass (build 28000 or newer); read once.
pub fn custom_blur_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| require_capture_exclusion_support().is_ok())
}

/// All the shell's windows are removed from gloof's single Windows.Graphics.Capture session, even
/// if they do not consume Blur themselves. They therefore remain visible in external captures
/// without being able to be fed back into another surface's material.
pub struct CaptureWindowRegistration {
    hwnd: HWND,
}

impl CaptureWindowRegistration {
    pub fn new(hwnd: HWND) -> windows::core::Result<Self> {
        CAPTURE_EXCLUDED_WINDOWS.with(|windows| {
            windows.borrow_mut().insert(hwnd.0 as isize);
        });
        if let Err(error) = refresh_window_exclusions() {
            CAPTURE_EXCLUDED_WINDOWS.with(|windows| {
                windows.borrow_mut().remove(&(hwnd.0 as isize));
            });
            return Err(error);
        }
        Ok(Self { hwnd })
    }
}

impl Drop for CaptureWindowRegistration {
    fn drop(&mut self) {
        CAPTURE_EXCLUDED_WINDOWS.with(|windows| {
            windows.borrow_mut().remove(&(self.hwnd.0 as isize));
        });
        if let Err(error) = refresh_window_exclusions() {
            eprintln!("[loof-native] cannot update the WGC exclusion ({error})");
        }
    }
}

/// Copy, readable from the capture threads, of the excluded gloof windows: their redraws are
/// reported as dirty regions whereas their pixels are not in the capture.
static OWN_WINDOWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// Removes the dirty regions entirely contained in a gloof window visible on the `monitor` screen:
/// they are only our own redraws (glass, content), with no captured pixel. Without this sorting, a
/// surface's glass redraws, this redraw reports a modification, which redraws the glass, in a loop.
fn without_own_redraws(
    regions: Vec<windows::Graphics::RectInt32>,
    monitor: HMONITOR,
) -> Vec<windows::Graphics::RectInt32> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible};
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Win32 state read into a local structure.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return regions;
    }
    let origin = info.rcMonitor;
    let own: Vec<RECT> = OWN_WINDOWS
        .lock()
        .map(|windows| windows.clone())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|window| {
            let hwnd = HWND(window as *mut _);
            let mut rect = RECT::default();
            // SAFETY: Win32 state reads of a window that may have been destroyed since.
            unsafe { IsWindowVisible(hwnd).as_bool() && GetWindowRect(hwnd, &mut rect).is_ok() }
                .then_some(rect)
        })
        .collect();
    regions
        .into_iter()
        .filter(|region| {
            let (left, top) = (region.X + origin.left, region.Y + origin.top);
            let (right, bottom) = (left + region.Width, top + region.Height);
            !own.iter().any(|window| {
                window.left <= left
                    && window.top <= top
                    && window.right >= right
                    && window.bottom >= bottom
            })
        })
        .collect()
}

fn excluded_window_ids() -> Vec<WindowId> {
    CAPTURE_EXCLUDED_WINDOWS.with(|windows| {
        windows
            .borrow()
            .iter()
            .copied()
            .map(|value| WindowId {
                Value: value as u64,
            })
            .collect()
    })
}

pub fn refresh_window_exclusions() -> windows::core::Result<()> {
    let windows = excluded_window_ids();
    if let Ok(mut own) = OWN_WINDOWS.lock() {
        *own = windows.iter().map(|window| window.Value as isize).collect();
    }
    CAPTURE_MANAGER.with(|manager| {
        let mut manager = manager
            .try_borrow_mut()
            .map_err(|_| capture_manager_reentrant_error())?;
        manager
            .monitors
            .retain(|_, capture| capture.strong_count() > 0);
        for capture in manager.monitors.values().filter_map(Weak::upgrade) {
            capture.set_window_exclusions(&windows)?;
        }
        Ok(())
    })
}

pub trait CaptureConsumer: Send + Sync {
    /// `captured_at` is the `SystemRelativeTime` of the consumed WGC frame. It lets the consumer
    /// date the pixels it receives, instead of assuming them contemporary with the instant at which
    /// it samples its window's position.
    fn render_frame(
        &self,
        surface: &windows::Graphics::DirectX::Direct3D11::IDirect3DSurface,
        captured_at: TimeSpan,
        delivered_at: i64,
    ) -> windows::core::Result<()>;

    fn suspend_capture(&self) -> windows::core::Result<()>;

    /// The capture feeds this consumer at full cadence (`true`), or no longer does: it accepts the
    /// economy, or its subscription ends. An animation the consumer runs on its own clock rests
    /// meanwhile (the weather of a glass).
    fn set_fed(&self, _fed: bool) {}

    /// Area of the captured screen (capture pixels) this render depends on, or `None` when every
    /// frame counts. A frame none of whose dirty regions touches it is not rendered for this
    /// consumer: a video in the middle of the screen no longer recomputes the glass of a
    /// bar at the edge.
    fn capture_interest(&self) -> Option<windows::Graphics::RectInt32> {
        None
    }

    /// Diagnostic (`LOOF_TRACE_FRAMES`): the consumer's identity and the reason for its interest.
    fn trace_label(&self) -> String {
        String::new()
    }
}

/// Diagnostic of the dirty-region filtering (`LOOF_TRACE_FRAMES`): per monitor and per
/// second, frames received, lost, without regions, and renders performed or avoided per consumer.
#[derive(Default)]
struct DirtyTrace {
    state: Mutex<DirtyCounts>,
}

#[derive(Default)]
struct DirtyCounts {
    since: Option<Instant>,
    frames: u32,
    lost: u32,
    whole: u32,
    max_regions: usize,
    last_regions: String,
    /// Per consumer: (renders, avoided).
    consumers: std::collections::BTreeMap<String, (u32, u32)>,
}

impl DirtyTrace {
    fn enabled() -> bool {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        *ENABLED.get_or_init(|| std::env::var_os("LOOF_TRACE_FRAMES").is_some())
    }

    fn frame(&self, lost: bool, regions: Option<&[windows::Graphics::RectInt32]>) {
        if !Self::enabled() {
            return;
        }
        let mut state = self.state.lock().expect("dirty trace mutex poisoned");
        state.frames += 1;
        state.lost += u32::from(lost);
        state.whole += u32::from(regions.is_none());
        state.max_regions = state.max_regions.max(regions.map_or(0, <[_]>::len));
        state.last_regions = regions
            .unwrap_or_default()
            .iter()
            .map(|r| format!("({},{} {}x{})", r.X, r.Y, r.Width, r.Height))
            .collect::<Vec<_>>()
            .join(" ");
    }

    fn consumer(&self, label: String, rendered: bool) {
        if !Self::enabled() {
            return;
        }
        let mut state = self.state.lock().expect("dirty trace mutex poisoned");
        let counts = state.consumers.entry(label).or_default();
        if rendered {
            counts.0 += 1;
        } else {
            counts.1 += 1;
        }
    }

    /// One line per monitor and per second.
    fn flush(&self, monitor: usize) {
        if !Self::enabled() {
            return;
        }
        let now = Instant::now();
        let mut state = self.state.lock().expect("dirty trace mutex poisoned");
        let since = *state.since.get_or_insert(now);
        if now.duration_since(since) < Duration::from_secs(1) {
            return;
        }
        let consumers = state
            .consumers
            .iter()
            .map(|(label, (rendered, skipped))| {
                format!("{label}: rendered {rendered}, skipped {skipped}")
            })
            .collect::<Vec<_>>()
            .join(" ; ");
        eprintln!(
            "[loof-native] monitor capture {monitor:#x}: {} frames/s (lost {}, no regions {}, max regions {}, last {}) — {consumers}",
            state.frames, state.lost, state.whole, state.max_regions, state.last_regions
        );
        *state = DirtyCounts {
            since: Some(now),
            ..DirtyCounts::default()
        };
    }
}

/// Do the two rectangles overlap?
fn overlaps(a: &windows::Graphics::RectInt32, b: &windows::Graphics::RectInt32) -> bool {
    a.X < b.X + b.Width && b.X < a.X + a.Width && a.Y < b.Y + b.Height && b.Y < a.Y + a.Height
}

/// Full refresh owed by the next frame processed, settled by [`WholeFrameDue::take`].
#[derive(Debug, Default, PartialEq, Eq)]
struct WholeFrameDebt {
    /// Every consumer renders the frame, whatever its regions.
    all: bool,
    /// These consumers render the frame, whatever its regions.
    consumers: HashSet<u64>,
}

impl WholeFrameDebt {
    /// Does this consumer render the frame whatever its dirty regions?
    fn owes(&self, consumer: u64) -> bool {
        self.all || self.consumers.contains(&consumer)
    }
}

/// Full refresh owed to the consumers of a capture. Windows reports with each frame only the
/// regions of its last composition, and a glass filtered by its zone keeps its old background as
/// long as nothing changes there. The first frame processed therefore counts everywhere:
/// - for every consumer, after the economy cadence, whose skipped compositions took their regions
///   with them, and at the start of a session (resume after sleep, device loss), whatever Windows
///   reports as regions for its first frame;
/// - for a consumer that joins a running capture (a glass back from standby), whose glass and
///   reserve date from before its subscription; the others keep their filtering.
struct WholeFrameDue(Mutex<WholeFrameDebt>);

impl WholeFrameDue {
    /// Debt of a new session: its first frame renders every consumer.
    fn new_session() -> Self {
        Self(Mutex::new(WholeFrameDebt {
            all: true,
            consumers: HashSet::new(),
        }))
    }

    fn debt(&self) -> std::sync::MutexGuard<'_, WholeFrameDebt> {
        self.0.lock().expect("whole frame debt mutex poisoned")
    }

    /// Records a change of cadence: leaving the economy owes one frame counted everywhere.
    fn cadence_changed(&self, was_economy: bool, economy: bool) {
        if was_economy && !economy {
            self.debt().all = true;
        }
    }

    /// Records a consumer that joins the capture: it owes it one frame counted everywhere. Called
    /// once the consumer is registered, so that the frame that settles the debt reaches it.
    fn consumer_joined(&self, consumer: u64) {
        self.debt().consumers.insert(consumer);
    }

    /// Settles the debt for the frame being processed; an empty debt allocates nothing.
    fn take(&self) -> WholeFrameDebt {
        std::mem::take(&mut *self.debt())
    }
}

/// Shortest gap between two renders of a consumer that accepts the economy cadence while the
/// capture it shares runs at full cadence for another: three quarters of the economy
/// interval, so that a capture whose every subscriber accepts it (one frame per interval at the
/// earliest) never loses a frame to this gate.
const ECONOMY_PACE: Duration = Duration::from_nanos((FRAME_INTERVAL_ECONOMY * 100 / 4 * 3) as u64);

/// Pace of a consumer in economy: its last render, and whether a frame it wanted was let go since.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct EconomyPace {
    last: Option<Instant>,
    missed: bool,
}

impl EconomyPace {
    /// Does this consumer render the frame at `now`? `wants` says whether the frame concerns it
    /// (owed or touching its zone). Before [`ECONOMY_PACE`] since its last render, the frame is let
    /// go, and a wanted one is remembered: the next frame admitted then counts for it whatever its
    /// regions, since the regions of the frames let go are lost.
    fn admits(&mut self, now: Instant, wants: bool) -> bool {
        let due = self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) >= ECONOMY_PACE);
        if !due {
            self.missed |= wants;
            return false;
        }
        let render = wants || self.missed;
        if render {
            *self = Self {
                last: Some(now),
                missed: false,
            };
        }
        render
    }
}

/// The consumers of a capture that accept the economy cadence, readable from the capture
/// thread. The cadence of a capture is shared: one subscriber that refuses the economy keeps
/// it at the cadence of the screen for all. A hidden popup accepts it
/// ([`CaptureSubscription::set_economy`]), and without this pace it still drew every frame of a
/// capture kept at full cadence by a Bar, at 144 frames/s with an animated glass, for nothing seen.
#[derive(Default)]
struct EconomyPacer(Mutex<HashMap<u64, EconomyPace>>);

impl EconomyPacer {
    fn paces(&self) -> std::sync::MutexGuard<'_, HashMap<u64, EconomyPace>> {
        self.0.lock().expect("economy pacer mutex poisoned")
    }

    /// Records that `consumer` accepts the economy or no longer does; returns whether it changed.
    fn set(&self, consumer: u64, economy: bool) -> bool {
        let mut paces = self.paces();
        if economy {
            paces.insert(consumer, EconomyPace::default()).is_none()
        } else {
            paces.remove(&consumer).is_some()
        }
    }

    /// Does `consumer` render the frame at `now`? A consumer at full cadence renders every frame
    /// that concerns it (`wants`); one in economy follows [`EconomyPace::admits`].
    fn admits(&self, consumer: u64, now: Instant, wants: bool) -> bool {
        match self.paces().get_mut(&consumer) {
            Some(pace) => pace.admits(now, wants),
            None => wants,
        }
    }
}

/// Dirty regions that select the consumers of a frame; `None` counts everywhere. A lost frame took
/// its regions with it, and a frame owed to every consumer ignores its own; `regions` is
/// only read otherwise.
fn frame_dirty_regions(
    lost: bool,
    whole_due: bool,
    regions: impl FnOnce() -> Option<Vec<windows::Graphics::RectInt32>>,
) -> Option<Vec<windows::Graphics::RectInt32>> {
    if lost || whole_due { None } else { regions() }
}

/// Does a consumer interested in `interest` render a frame with these dirty regions? `None` on
/// either side counts everywhere.
fn consumer_renders(
    dirty: Option<&[windows::Graphics::RectInt32]>,
    interest: Option<windows::Graphics::RectInt32>,
) -> bool {
    match (dirty, interest) {
        (Some(dirty), Some(interest)) => dirty.iter().any(|region| overlaps(region, &interest)),
        _ => true,
    }
}

/// Dirty regions since the previous frame; `None` if Windows does not provide them or reports
/// none: the frame then counts everywhere.
fn dirty_regions(
    frame: &windows::Graphics::Capture::Direct3D11CaptureFrame,
) -> Option<Vec<windows::Graphics::RectInt32>> {
    let regions: Vec<_> = frame.DirtyRegions().ok()?.into_iter().collect();
    (!regions.is_empty()).then_some(regions)
}

const CAPTURE_STARTING: u64 = 0;
const CAPTURE_RUNNING: u64 = 1;
const CAPTURE_SUSPENDED: u64 = 2;
const CAPTURE_FAILED: u64 = 3;
const CAPTURE_RECOVERING: u64 = 4;

pub fn graphics_device() -> windows::core::Result<CaptureDevice> {
    prepare_device_reset();
    CAPTURE_MANAGER.with(|manager| {
        manager
            .try_borrow_mut()
            .map_err(|_| capture_manager_reentrant_error())?
            .device()
            .cloned()
    })
}

pub fn system_is_suspended() -> bool {
    SYSTEM_SUSPENDED.load(Ordering::Acquire)
}

/// Immediately stops the sessions before lock, sign-out or sleep. The UI timer will attempt no
/// rebuild until `system_resume` has observed the session's return.
pub fn system_suspend(reason: &str) {
    if SYSTEM_SUSPENDED.swap(true, Ordering::AcqRel) {
        return;
    }
    let captures = CAPTURE_MANAGER.with(|manager| {
        let mut manager = manager.borrow_mut();
        let captures = manager
            .monitors
            .values()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>();
        manager.monitors.clear();
        manager.paused.clear();
        captures
    });
    for capture in captures {
        capture.suspend(CAPTURE_SUSPENDED);
    }
    eprintln!("[loof-native] capture suspended ({reason})");
    crate::glass_log::line(&format!("capture suspended: {reason}"));
}

/// Allows the timer to rebuild the same material. The device is deliberately recreated: after a
/// sleep or a session change, its validity can no longer be presumed.
pub fn system_resume(reason: &str) -> bool {
    if !SYSTEM_SUSPENDED.swap(false, Ordering::AcqRel) {
        crate::glass_log::line(&format!("resume without prior suspension: {reason}"));
        return false;
    }
    crate::glass_log::line(&format!("resume requested: {reason}"));
    DEVICE_RESET_REQUESTED.store(true, Ordering::Release);
    eprintln!("[loof-native] capture resume requested ({reason})");
    true
}

pub fn subscribe(
    hwnd: HWND,
    consumer: Arc<dyn CaptureConsumer>,
) -> windows::core::Result<CaptureSubscription> {
    let (monitor, _, _) = capture_target(hwnd)?;
    // The device is only rebuilt in `graphics_device`, before the caller attaches its render to it.
    // Rebuilding it here would leave this render on the old device: its first draw would fail and
    // request a rebuild again, which would invalidate the other subscribers in turn (loop observed
    // after a session lock).
    if DEVICE_RESET_REQUESTED.load(Ordering::Acquire) {
        crate::glass_log::line("subscription rejected: device rebuild pending");
        return Err(windows::core::Error::new(
            windows::core::HRESULT(0x8000_000Au32 as i32), // E_PENDING
            "Graphics device reset pending: call graphics_device and reattach before subscribing",
        ));
    }
    CAPTURE_MANAGER.with(|manager| {
        manager
            .try_borrow_mut()
            .map_err(|_| capture_manager_reentrant_error())?
            .subscribe(monitor, consumer)
    })
}

fn prepare_device_reset() {
    if !DEVICE_RESET_REQUESTED.swap(false, Ordering::AcqRel) {
        return;
    }
    let Some(captures) = CAPTURE_MANAGER.with(|manager| {
        let Ok(mut manager) = manager.try_borrow_mut() else {
            DEVICE_RESET_REQUESTED.store(true, Ordering::Release);
            return None;
        };
        let captures = manager
            .monitors
            .values()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>();
        manager.monitors.clear();
        manager.paused.clear();
        manager.device = None;
        Some(captures)
    }) else {
        return;
    };
    for capture in captures {
        capture.suspend(CAPTURE_FAILED);
    }
    eprintln!("[loof-native] rebuilding the shared D3D11/Direct2D device");
    crate::glass_log::line("shared device dropped, rebuild on next use");
}

fn capture_manager_reentrant_error() -> windows::core::Error {
    windows::core::Error::new(
        windows::core::HRESULT(0x8000_000Au32 as i32), // E_PENDING
        "Capture manager is temporarily busy during a reentrant Windows callback",
    )
}

fn capture_target(hwnd: HWND) -> windows::core::Result<(HMONITOR, i32, i32)> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_invalid() {
        return Err(windows::core::Error::from_thread());
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err(windows::core::Error::from_thread());
    }
    Ok((
        monitor,
        info.rcMonitor.right - info.rcMonitor.left,
        info.rcMonitor.bottom - info.rcMonitor.top,
    ))
}

#[derive(Default)]
struct CaptureManager {
    device: Option<CaptureDevice>,
    monitors: HashMap<usize, Weak<MonitorCapture>>,
    /// Captures nobody subscribes to, paused instead of stopped: every capture session Windows
    /// starts keeps about one screen of GPU memory in the process until it exits (build
    /// 28020), so a session is reused for as long as its screen and device last.
    paused: HashMap<usize, Rc<MonitorCapture>>,
}

impl CaptureManager {
    fn device(&mut self) -> windows::core::Result<&CaptureDevice> {
        if self.device.is_none() {
            self.device = Some(CaptureDevice::new()?);
        }
        Ok(self
            .device
            .as_ref()
            .expect("capture device was initialized"))
    }

    fn subscribe(
        &mut self,
        monitor: HMONITOR,
        consumer: Arc<dyn CaptureConsumer>,
    ) -> windows::core::Result<CaptureSubscription> {
        self.monitors
            .retain(|_, capture| capture.strong_count() > 0);
        let key = monitor.0 as usize;
        let expected_size = monitor_size(monitor)?;
        let reusable = |capture: &Rc<MonitorCapture>| {
            (capture.width, capture.height) == expected_size
                && capture.lifecycle.load(Ordering::Acquire) == CAPTURE_RUNNING
        };
        // A paused capture resumes if it still fits its screen; otherwise it stops here.
        let paused = self.paused.remove(&key).filter(reusable);
        if let Some(capture) = paused.or_else(|| {
            self.monitors
                .get(&key)
                .and_then(Weak::upgrade)
                .filter(reusable)
        }) {
            eprintln!(
                "[loof-native] capture reused: HMONITOR={key:#x}, subscribers={}",
                Rc::strong_count(&capture)
            );
            crate::glass_log::line(&format!(
                "monitor capture {key:#x} reused, subscribers {}",
                Rc::strong_count(&capture)
            ));
            let consumer_id = capture.add_consumer(consumer);
            return Ok(CaptureSubscription {
                key,
                capture,
                consumer_id,
            });
        }

        let device = self.device()?.clone();
        log_gpu_step(&format!("before capture {key:#x} starts"));
        let capture = Rc::new(MonitorCapture::start(monitor, &device)?);
        log_gpu_step(&format!("capture {key:#x} started"));
        let consumer_id = capture.add_consumer(consumer);
        self.monitors.insert(key, Rc::downgrade(&capture));
        eprintln!(
            "[loof-native] capture started: HMONITOR={key:#x}, {}x{}, subscribers=1",
            capture.width, capture.height
        );
        crate::glass_log::line(&format!(
            "monitor capture {key:#x} started on device {}",
            device.generation
        ));
        Ok(CaptureSubscription {
            key,
            capture,
            consumer_id,
        })
    }
}

fn monitor_size(monitor: HMONITOR) -> windows::core::Result<(i32, i32)> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err(windows::core::Error::from_thread());
    }
    Ok((
        info.rcMonitor.right - info.rcMonitor.left,
        info.rcMonitor.bottom - info.rcMonitor.top,
    ))
}

#[derive(Clone)]
pub struct CaptureDevice {
    _native: ID3D11Device,
    pub d2d: ID2D1Device,
    pub winrt: IDirect3DDevice,
    pub generation: u64,
}

impl CaptureDevice {
    fn new() -> windows::core::Result<Self> {
        let mut native = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut native),
                None,
                None,
            )?;
        }
        let native = native.expect("D3D11CreateDevice succeeded without a device");
        let dxgi: IDXGIDevice = native.cast()?;
        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
        let d2d = unsafe { d2d_factory.CreateDevice(&dxgi)? };
        let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? };
        let winrt = inspectable.cast()?;
        Ok(Self {
            _native: native,
            d2d,
            winrt,
            generation: DEVICE_GENERATION.fetch_add(1, Ordering::Relaxed),
        })
    }
}

struct LatestFrame<T> {
    value: Mutex<Option<T>>,
    received: AtomicU64,
    replaced: AtomicU64,
}

impl<T> Default for LatestFrame<T> {
    fn default() -> Self {
        Self {
            value: Mutex::new(None),
            received: AtomicU64::new(0),
            replaced: AtomicU64::new(0),
        }
    }
}

impl<T> LatestFrame<T> {
    fn replace(&self, value: T) -> bool {
        self.received.fetch_add(1, Ordering::Relaxed);
        let replaced = self
            .value
            .lock()
            .expect("latest capture frame mutex poisoned")
            .replace(value)
            .is_some();
        if replaced {
            self.replaced.fetch_add(1, Ordering::Relaxed);
        }
        replaced
    }

    fn take(&self) -> Option<T> {
        self.value
            .lock()
            .expect("latest capture frame mutex poisoned")
            .take()
    }

    /// Takes the latest frame, and tells whether a frame was replaced without being processed since
    /// the previous take: its dirty regions are then lost.
    fn take_lossy(&self, seen_replaced: &AtomicU64) -> Option<(T, bool)> {
        let value = self.take()?;
        let replaced = self.replaced.load(Ordering::Relaxed);
        let lost = seen_replaced.swap(replaced, Ordering::Relaxed) != replaced;
        Some((value, lost))
    }

    /// Does a frame wait to be taken?
    fn is_pending(&self) -> bool {
        self.value
            .lock()
            .expect("latest capture frame mutex poisoned")
            .is_some()
    }
}

/// Runs `drain` as the only renderer of `latest`, then again as long as a frame waits once the
/// flag is released.
///
/// A callback that finds the flag taken leaves its frame in `latest` for the renderer in place. If
/// that frame lands after the renderer's last take but before it releases the flag, nobody draws
/// it: it waits for the next frame of the screen, a whole capture period, or for ever when the
/// screen goes still after it, the glass then showing the background one frame behind. The check
/// after the release closes that gap: the frame's callback either sees the flag free, or put its
/// frame under the mutex before the check reads it.
///
/// `drain` returns false when it leaves the frame on purpose (the pacing of the fallback without
/// `MinUpdateInterval`): the frame then waits for the next one, as before, instead of spinning.
fn render_latest<T>(
    latest: &LatestFrame<T>,
    rendering: &AtomicBool,
    mut drain: impl FnMut() -> bool,
) {
    while rendering
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
    {
        let drained = drain();
        rendering.store(false, Ordering::Release);
        if !drained || !latest.is_pending() {
            break;
        }
    }
}

/// Mean, 95th percentile and maximum of a set of durations, in their unit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LatencySummary {
    mean: f64,
    p95: i64,
    max: i64,
}

impl LatencySummary {
    /// `None` without any sample. Sorts `samples` in place.
    fn of(samples: &mut [i64]) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        samples.sort_unstable();
        let sum: i128 = samples.iter().map(|sample| i128::from(*sample)).sum();
        Some(Self {
            mean: sum as f64 / samples.len() as f64,
            p95: percentile_signed_micros(samples, 0.95),
            max: samples[samples.len() - 1],
        })
    }

    /// `mean=… p95=… max=… ms` from units of 100 ns.
    fn describe_100ns(self) -> String {
        format!(
            "mean={:.2} p95={:.2} max={:.2} ms",
            self.mean / 10_000.0,
            self.p95 as f64 / 10_000.0,
            self.max as f64 / 10_000.0
        )
    }
}

/// Width of a [`ChainTrace`] window, in units of 100 ns.
const CHAIN_TRACE_WINDOW_100NS: i64 = 5 * TIME_SPAN_PER_SECOND;

/// One draw of a capture frame for one consumer, instants on the clock of [`now_qpc_100ns`].
#[derive(Clone, Copy, Debug)]
struct ChainSample {
    /// The frame's `SystemRelativeTime`: when Windows composed it.
    captured_at: i64,
    /// Start of the `FrameArrived` callback that brought the frame into the process.
    arrived_at: i64,
    /// The consumer's draw starts.
    started_at: i64,
    /// The consumer's draw returns, after its `EndDraw`.
    ended_at: i64,
    /// Display cycle read at DWM right after the draw, `None` when DWM does not answer.
    timing: Option<PresentationTiming>,
}

/// Samples of the current window of a [`ChainTrace`].
#[derive(Default)]
struct ChainWindow {
    /// Instant of the first event of the window; 0 before it.
    since: i64,
    received: u32,
    /// Arrival in the process → draw start: time spent in `LatestFrame` and behind the other
    /// consumers' draws.
    wait: Vec<i64>,
    /// Draw start → `EndDraw` returned.
    draw: Vec<i64>,
    /// `SystemRelativeTime` → `EndDraw` returned: the whole age of the frame when our surface
    /// hands it to the compositor.
    age: Vec<i64>,
    /// Phase of the `EndDraw` in the DWM cycle, in microseconds after the last vertical blank.
    phase: Vec<i64>,
    period_100ns: i64,
}

impl ChainWindow {
    /// Starts the window at its first event.
    fn open(&mut self, now: i64) {
        if self.since == 0 {
            self.since = now;
        }
    }

    fn record(&mut self, sample: ChainSample) {
        self.open(sample.ended_at);
        if sample.arrived_at > 0 {
            self.wait
                .push(sample.started_at.saturating_sub(sample.arrived_at));
        }
        self.draw
            .push(sample.ended_at.saturating_sub(sample.started_at));
        if sample.captured_at > 0 {
            self.age
                .push(sample.ended_at.saturating_sub(sample.captured_at));
        }
        if let Some(timing) = sample.timing {
            if let PresentationPhase::Measured(micros) =
                classify_presentation_phase(timing, sample.ended_at)
            {
                self.phase.push(micros);
            }
            self.period_100ns = timing.period_100ns;
        }
    }

    /// Is the window `now` over?
    fn is_due(&self, now: i64) -> bool {
        self.since > 0 && now.saturating_sub(self.since) >= CHAIN_TRACE_WINDOW_100NS
    }

    /// The report of the window, ended at `now`.
    fn describe(&mut self, now: i64, deferred: bool) -> String {
        let seconds = now.saturating_sub(self.since) as f64 / TIME_SPAN_PER_SECOND as f64;
        let draws = self.draw.len();
        let describe = |samples: &mut Vec<i64>| {
            LatencySummary::of(samples)
                .map_or_else(|| "none".to_owned(), LatencySummary::describe_100ns)
        };
        let wait = describe(&mut self.wait);
        let draw = describe(&mut self.draw);
        let age = match LatencySummary::of(&mut self.age) {
            Some(age) if self.period_100ns > 0 => format!(
                "{} ({:.2} frames of {:.2} ms)",
                age.describe_100ns(),
                age.mean / self.period_100ns as f64,
                self.period_100ns as f64 / 10_000.0
            ),
            Some(age) => age.describe_100ns(),
            None => "none".to_owned(),
        };
        self.phase.sort_unstable();
        let phase = if self.phase.is_empty() {
            "unavailable".to_owned()
        } else {
            format!(
                "p05={:.2} p50={:.2} p95={:.2} ms",
                percentile_signed_micros(&self.phase, 0.05) as f64 / 1_000.0,
                percentile_signed_micros(&self.phase, 0.50) as f64 / 1_000.0,
                percentile_signed_micros(&self.phase, 0.95) as f64 / 1_000.0
            )
        };
        let how = if deferred {
            "draws deferred to the poller (LOOF_POSE_VSYNC): the callback only copies the frame"
        } else {
            "drawn in the capture callback"
        };
        format!(
            "over {seconds:.1} s: received {} frames, {draws} draws; wait arrival→draw {wait}; draw→EndDraw {draw}; frame age at EndDraw {age}; EndDraw after vblank {phase}; {how}",
            self.received
        )
    }
}

/// Diagnostic of our own chain (`LOOF_TRACE_FRAMES`): per monitor, every 5 s, how long a
/// frame waits between its arrival in the process and its draw, how long the draw takes until
/// `EndDraw` returns, the age of the frame then, from the instant Windows composed it, and where
/// the `EndDraw` falls in the display cycle. Nothing is read or locked while the trace is off.
#[derive(Default)]
struct ChainTrace {
    window: Mutex<ChainWindow>,
}

impl ChainTrace {
    fn enabled() -> bool {
        DirtyTrace::enabled()
    }

    fn received(&self, now: i64) {
        if !Self::enabled() {
            return;
        }
        let mut window = self.window.lock().expect("chain trace mutex poisoned");
        window.open(now);
        window.received += 1;
    }

    fn record(&self, sample: ChainSample) {
        if !Self::enabled() {
            return;
        }
        self.window
            .lock()
            .expect("chain trace mutex poisoned")
            .record(sample);
    }

    /// One line per monitor and per window of 5 s, written by the callback that ends it.
    fn flush(&self, monitor: usize) {
        if !Self::enabled() {
            return;
        }
        let now = now_qpc_100ns();
        let mut window = self.window.lock().expect("chain trace mutex poisoned");
        if !window.is_due(now) {
            return;
        }
        let line = window.describe(now, pose_vsync_requested());
        *window = ChainWindow::default();
        drop(window);
        eprintln!("[loof-native] chain HMONITOR={monitor:#x} {line}");
    }
}

struct CaptureTelemetry {
    started: Instant,
    rendered: AtomicU64,
    last_report_received: AtomicU64,
    render_micros: Mutex<VecDeque<u64>>,
    /// Callback's lag relative to the presentation instant of the frame it receives. Separates what
    /// happens before the consumer from what happens inside it.
    arrival_micros: Mutex<VecDeque<i64>>,
    last_error: Mutex<Option<String>>,
}

impl Default for CaptureTelemetry {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            rendered: AtomicU64::new(0),
            last_report_received: AtomicU64::new(0),
            render_micros: Mutex::new(VecDeque::with_capacity(TELEMETRY_SAMPLE_CAPACITY)),
            arrival_micros: Mutex::new(VecDeque::with_capacity(TELEMETRY_SAMPLE_CAPACITY)),
            last_error: Mutex::new(None),
        }
    }
}

impl CaptureTelemetry {
    fn record_render(&self, elapsed: Duration) {
        self.rendered.fetch_add(1, Ordering::Relaxed);
        let mut samples = self
            .render_micros
            .lock()
            .expect("capture telemetry mutex poisoned");
        if samples.len() == TELEMETRY_SAMPLE_CAPACITY {
            samples.pop_front();
        }
        samples.push_back(elapsed.as_micros().min(u128::from(u64::MAX)) as u64);
    }

    fn record_arrival(&self, micros: i64) {
        let mut samples = self
            .arrival_micros
            .lock()
            .expect("capture arrival telemetry mutex poisoned");
        if samples.len() == TELEMETRY_SAMPLE_CAPACITY {
            samples.pop_front();
        }
        samples.push_back(micros);
    }

    fn record_error(&self, error: &windows::core::Error) {
        *self
            .last_error
            .lock()
            .expect("capture telemetry error mutex poisoned") = Some(error.to_string());
    }

    fn maybe_report(&self, monitor_key: usize, received: u64, replaced: u64) {
        let previous = self.last_report_received.load(Ordering::Relaxed);
        if received.saturating_sub(previous) < TELEMETRY_REPORT_EVERY_FRAMES
            || self
                .last_report_received
                .compare_exchange(previous, received, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        let rendered = self.rendered.load(Ordering::Relaxed);
        let elapsed = self.started.elapsed().as_secs_f64().max(f64::EPSILON);
        let mut samples = self
            .render_micros
            .lock()
            .expect("capture telemetry mutex poisoned")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        samples.sort_unstable();
        let p50 = percentile_micros(&samples, 0.50) as f64 / 1_000.0;
        let p95 = percentile_micros(&samples, 0.95) as f64 / 1_000.0;
        let mut arrivals = self
            .arrival_micros
            .lock()
            .expect("capture arrival telemetry mutex poisoned")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        arrivals.sort_unstable();
        let a50 = percentile_signed_micros(&arrivals, 0.50) as f64 / 1_000.0;
        let a95 = percentile_signed_micros(&arrivals, 0.95) as f64 / 1_000.0;
        let last_error = self
            .last_error
            .lock()
            .expect("capture telemetry error mutex poisoned")
            .clone()
            .unwrap_or_else(|| "none".to_owned());
        eprintln!(
            "[loof-native] capture HMONITOR={monitor_key:#x}: received={:.1} f/s, rendered={:.1} f/s, replaced={replaced}, processing p50={p50:.2} ms p95={p95:.2} ms, arrival p50={a50:.2} ms p95={a95:.2} ms, last error={last_error}",
            received as f64 / elapsed,
            rendered as f64 / elapsed,
        );
    }
}

/// Clock common to the continuity measurements. A WGC frame's `SystemRelativeTime` is expressed on
/// the performance counter in units of 100 ns; this sample is too, which makes the two instants
/// directly comparable without any time zone or origin conversion.
/// Performance counter frequency: fixed at system startup, hence read only once.
fn qpc_frequency() -> i64 {
    static FREQUENCY: OnceLock<i64> = OnceLock::new();
    *FREQUENCY.get_or_init(|| {
        let mut frequency = 0i64;
        unsafe {
            if QueryPerformanceFrequency(&mut frequency).is_err() {
                return 0;
            }
        }
        frequency
    })
}

/// The instants returned by DWM are in raw counter ticks, whereas the rest of these measurements
/// are in units of 100 ns. Comparing them without conversion would give plausible and wrong
/// figures.
fn qpc_ticks_to_100ns(ticks: i64) -> i64 {
    let frequency = qpc_frequency();
    if frequency <= 0 {
        return 0;
    }
    (i128::from(ticks) * 10_000_000 / i128::from(frequency)) as i64
}

pub fn now_qpc_100ns() -> i64 {
    let mut counter = 0i64;
    let mut frequency = 0i64;
    unsafe {
        if QueryPerformanceCounter(&mut counter).is_err()
            || QueryPerformanceFrequency(&mut frequency).is_err()
        {
            return 0;
        }
    }
    if frequency <= 0 {
        return 0;
    }
    (i128::from(counter) * 10_000_000 / i128::from(frequency)) as i64
}

/// Signed gap between the capture instant of the background pixels and the instant at which the
/// client position that crops them is sampled.
///
/// The sign matters. `SystemRelativeTime` is the *scheduled* presentation instant of a WGC frame,
/// paced exactly at the refresh rate: in normal operation it leads by ~1 ms the moment at which we
/// draw, so the gap is legitimately negative. Excluding these values would keep only the high tail
/// and would hide precisely the transition from a stable to an unstable regime.
///
/// A constant offset produces no jitter; it is its **dispersion** that is visible.
#[derive(Debug, PartialEq, Eq)]
pub enum PoseStaleness {
    Measured(i64),
    /// `SystemRelativeTime` absent: the callback substituted 0.
    Undated,
    /// Beyond the ceiling, in either direction: capture resume or dormant frame, a phenomenon other
    /// than the crop offset.
    BeyondCeiling,
}

pub fn classify_pose_staleness(captured_at: i64, sampled_at: i64) -> PoseStaleness {
    if captured_at <= 0 {
        return PoseStaleness::Undated;
    }
    let Some(elapsed) = sampled_at.checked_sub(captured_at) else {
        return PoseStaleness::BeyondCeiling;
    };
    if elapsed.abs() > POSE_STALENESS_CEILING_100NS {
        return PoseStaleness::BeyondCeiling;
    }
    PoseStaleness::Measured(elapsed / 10)
}

/// Position of the draw in the display cycle: time elapsed since the previous vertical sweep at the
/// moment the position was sampled.
///
/// What the measurement settles: a position sampled just before the sweep is displayed almost
/// intact, a position sampled just after waits a whole period before being seen. If this phase is
/// dispersed, every frame brought to the screen shows a position of a different age — a jitter that
/// no correction of the computed position can remove, since the position itself is right. If the
/// phase is stable, the lead is closed and the residual crackle comes from elsewhere.
#[derive(Debug, PartialEq, Eq)]
pub enum PresentationPhase {
    /// Measured phase, in microseconds since the previous sweep.
    Measured(i64),
    /// Nothing usable at DWM: composition stopped, or null refresh period.
    Unavailable,
    /// Sample and sweep too far apart to describe the same display regime.
    OutOfRange,
}

/// Beyond one second of gap between the reported sweep and the sample, the drift of the two clocks
/// exceeds the period we are trying to place: the modulo remainder no longer means anything.
const PRESENTATION_PHASE_CEILING_100NS: i64 = 10_000_000;

pub fn classify_presentation_phase(
    timing: PresentationTiming,
    sampled_at: i64,
) -> PresentationPhase {
    if timing.period_100ns <= 0 || timing.vblank_100ns <= 0 || sampled_at <= 0 {
        return PresentationPhase::Unavailable;
    }
    let Some(elapsed) = sampled_at.checked_sub(timing.vblank_100ns) else {
        return PresentationPhase::OutOfRange;
    };
    if elapsed.abs() > PRESENTATION_PHASE_CEILING_100NS {
        return PresentationPhase::OutOfRange;
    }
    // DWM sometimes reports the upcoming sweep: the gap is then negative, and `%` would keep that
    // sign. The Euclidean remainder brings the instant back into the cycle, counted from the
    // previous sweep.
    PresentationPhase::Measured(elapsed.rem_euclid(timing.period_100ns) / 10)
}

/// Bounded collector, modeled on `CaptureTelemetry`: a sliding window of samples and a periodic
/// summary, rather than one line per frame.
#[derive(Default)]
pub struct PoseStalenessTelemetry {
    /// The report is triggered on attempts, not on successes: a probe of which everything is
    /// excluded must say so, instead of being confused with a probe that was never called.
    attempted: AtomicU64,
    undated: AtomicU64,
    beyond_ceiling: AtomicU64,
    /// Number of draws where the client origin changed since the previous one: without it, we
    /// cannot tell a dispersion due to the movement from a temporal coincidence.
    moved: AtomicU64,
    raw_probed: AtomicU64,
    last_report: AtomicU64,
    /// Client origin and instant of the previous draw: together they give a speed, without which a
    /// dispersion in milliseconds cannot be converted into visible pixels.
    last_draw: Mutex<Option<((i32, i32), i64)>>,
    /// Filtered position and instant of its last update, in units of 100 ns.
    damped: Mutex<Option<((f64, f64), i64)>>,
    /// Movement speed in pixels per second, sampled only when the window moves: including still
    /// draws would crush the median to zero.
    velocity_px_per_s: Mutex<VecDeque<i64>>,
    samples: Mutex<VecDeque<i64>>,
    /// Duration between the pose sample and the end of the draw. If it shifts at the same time as
    /// the capture/pose gap, the half-frame is born in the draw; if it stays stable, it is
    /// upstream, in the delivery of frames.
    draw_micros: Mutex<VecDeque<i64>>,
    /// Gap between the frame's presentation instant and its handover to the consumer. The draw
    /// costing 30 µs, this is where the half-frame offset must be read if it is upstream.
    delivery_micros: Mutex<VecDeque<i64>>,
    /// Phase of the draw in the display cycle, in microseconds. Empty as long as the DWM probe is
    /// not requested: its absence is thus distinguished from an always-null phase.
    presentation_phase_micros: Mutex<VecDeque<i64>>,
    phase_unavailable: AtomicU64,
    phase_out_of_range: AtomicU64,
    /// Recorded positions and their instant, the oldest first.
    history: Mutex<VecDeque<(i64, (i32, i32))>>,
    /// Signed horizontal speed between the last two draws, in px/s. Under `LOOF_POSE_VSYNC` the
    /// draws are spaced one composition apart: it is an instantaneous speed, without the median
    /// that skewed the bar at every reversal.
    velocity_x: Mutex<f64>,
    /// True as long as the delayed position has not caught up with the current position: the window
    /// may be still while the background must still slide for the duration of the delay.
    settling: AtomicBool,
}

impl PoseStalenessTelemetry {
    pub fn record(
        &self,
        captured_at: i64,
        sampled_at: i64,
        origin: (i32, i32),
        draw_done_at: i64,
        delivered_at: i64,
    ) {
        if captured_at > 0 {
            let mut deliveries = self
                .delivery_micros
                .lock()
                .expect("pose staleness delivery mutex poisoned");
            if deliveries.len() == POSE_SAMPLE_CAPACITY {
                deliveries.pop_front();
            }
            deliveries.push_back(delivered_at.saturating_sub(captured_at) / 10);
        }
        {
            let mut draws = self
                .draw_micros
                .lock()
                .expect("pose staleness draw mutex poisoned");
            if draws.len() == POSE_SAMPLE_CAPACITY {
                draws.pop_front();
            }
            draws.push_back(draw_done_at.saturating_sub(sampled_at) / 10);
        }
        self.attempted.fetch_add(1, Ordering::Relaxed);
        {
            let mut last = self
                .last_draw
                .lock()
                .expect("pose staleness origin mutex poisoned");
            if let Some((previous_origin, previous_at)) = *last {
                let elapsed = sampled_at.saturating_sub(previous_at);
                *self
                    .velocity_x
                    .lock()
                    .expect("pose velocity mutex poisoned") = if elapsed > 0 {
                    f64::from(origin.0 - previous_origin.0) * 10_000_000.0 / elapsed as f64
                } else {
                    0.0
                };
            }
            if let Some((previous_origin, previous_at)) = *last
                && previous_origin != origin
            {
                self.moved.fetch_add(1, Ordering::Relaxed);
                let dx = f64::from(origin.0 - previous_origin.0);
                let dy = f64::from(origin.1 - previous_origin.1);
                let elapsed = sampled_at.saturating_sub(previous_at);
                if elapsed > 0 {
                    let pixels_per_second = dx.hypot(dy) * 10_000_000.0 / elapsed as f64;
                    let mut speeds = self
                        .velocity_px_per_s
                        .lock()
                        .expect("pose staleness velocity mutex poisoned");
                    if speeds.len() == POSE_SAMPLE_CAPACITY {
                        speeds.pop_front();
                    }
                    speeds.push_back(pixels_per_second as i64);
                }
            }
            *last = Some((origin, sampled_at));
        }
        if self.raw_probed.fetch_add(1, Ordering::Relaxed) < 3 {
            eprintln!(
                "[loof-native] raw pair: capture={captured_at} pose={sampled_at} gap={} units of 100 ns",
                sampled_at.wrapping_sub(captured_at)
            );
        }
        let micros = match classify_pose_staleness(captured_at, sampled_at) {
            PoseStaleness::Measured(micros) => micros,
            PoseStaleness::Undated => {
                self.undated.fetch_add(1, Ordering::Relaxed);
                return;
            }
            PoseStaleness::BeyondCeiling => {
                self.beyond_ceiling.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let mut samples = self
            .samples
            .lock()
            .expect("pose staleness telemetry mutex poisoned");
        if samples.len() == POSE_SAMPLE_CAPACITY {
            samples.pop_front();
        }
        samples.push_back(micros);
    }

    /// Places the position sample in DWM's display cycle. Without effect on the crop: this probe
    /// observes, it corrects nothing.
    ///
    /// Called after the draw and not during it, so that its Win32 cost stays out of the path that
    /// produces the frame. The delay introduced is harmless: the phase is read modulo the period,
    /// and a few tens of microseconds later the same cycle is described.
    pub fn record_presentation(&self, timing: Option<PresentationTiming>, sampled_at: i64) {
        let phase = match timing {
            Some(timing) => classify_presentation_phase(timing, sampled_at),
            None => PresentationPhase::Unavailable,
        };
        let micros = match phase {
            PresentationPhase::Measured(micros) => micros,
            PresentationPhase::Unavailable => {
                self.phase_unavailable.fetch_add(1, Ordering::Relaxed);
                return;
            }
            PresentationPhase::OutOfRange => {
                self.phase_out_of_range.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let mut phases = self
            .presentation_phase_micros
            .lock()
            .expect("presentation phase mutex poisoned");
        if phases.len() == POSE_SAMPLE_CAPACITY {
            phases.pop_front();
        }
        phases.push_back(micros);
    }

    /// Position recorded `delay` ago, read from the history.
    ///
    /// The position is held between two records, not interpolated: the poller only redraws when it
    /// changes, so an interval without a record is a still interval. Interpolating across such a
    /// gap would make the background slide while the window was not moving.
    pub fn delayed_origin(&self, origin: (i32, i32), now: i64, delay: i64) -> (i32, i32) {
        let mut history = self.history.lock().expect("pose history mutex poisoned");
        if history.back().is_none_or(|&(at, _)| at < now) {
            if history.len() == POSE_HISTORY_CAPACITY {
                history.pop_front();
            }
            history.push_back((now, origin));
        }
        let target = now.saturating_sub(delay);
        // Keep a single record earlier than or equal to the target: it is the one that is
        // displayed.
        while history.len() > 1 && history[1].0 <= target {
            history.pop_front();
        }
        let delayed = match history.front() {
            Some(&(at, position)) if at <= target => position,
            // No record old enough: the window has not moved since, its position back then was the
            // oldest known.
            Some(&(_, position)) => position,
            None => origin,
        };
        self.settling.store(delayed != origin, Ordering::Relaxed);
        delayed
    }

    pub fn is_settling(&self) -> bool {
        self.settling.load(Ordering::Relaxed)
    }

    /// Displacement to add to the crop to aim at the position the window will have in `lead`.
    /// Reads the previous state without modifying it: `record` alone advances it, and the measured
    /// speed keeps bearing on the real positions, not the extrapolated ones.
    pub fn lead_offset(&self, origin: (i32, i32), sampled_at: i64, lead: i64) -> (i32, i32) {
        let last = self
            .last_draw
            .lock()
            .expect("pose staleness origin mutex poisoned");
        let Some((previous_origin, previous_at)) = *last else {
            return (0, 0);
        };
        let elapsed = sampled_at.saturating_sub(previous_at);
        if elapsed <= 0 {
            return (0, 0);
        }
        let scale = lead as f64 / elapsed as f64;
        let dx = (f64::from(origin.0 - previous_origin.0) * scale)
            .clamp(-POSE_LEAD_MAX_PIXELS, POSE_LEAD_MAX_PIXELS);
        let dy = (f64::from(origin.1 - previous_origin.1) * scale)
            .clamp(-POSE_LEAD_MAX_PIXELS, POSE_LEAD_MAX_PIXELS);
        (dx.round() as i32, dy.round() as i32)
    }

    /// Signed horizontal displacement over one 60 Hz frame, instantaneous. The sign gives the glide
    /// direction, without which an offset read on the grid does not say whether the background is
    /// late or ahead of the window.
    pub fn signed_frame_displacement_x(&self) -> f32 {
        let velocity = *self
            .velocity_x
            .lock()
            .expect("pose velocity mutex poisoned");
        (velocity * FRAME_INTERVAL_60_HZ as f64 / 10_000_000.0) as f32
    }

    /// Brings the filtered position closer to `target` by a fraction depending on the elapsed time.
    ///
    /// The coefficient is `1 - exp(-dt/tau)`, which makes the filter independent of the call rate:
    /// polling at 1 ms or at 20 ms gives the same observed time constant, only the fineness of the
    /// tracking changes. A zero or negative time step leaves the value unchanged.
    pub fn damp(&self, target: (i32, i32), now: i64, tau_ms: f64) -> (i32, i32) {
        let target = (f64::from(target.0), f64::from(target.1));
        let mut state = self.damped.lock().expect("pose damping mutex poisoned");
        let Some((previous, previous_at)) = *state else {
            *state = Some((target, now));
            return (target.0 as i32, target.1 as i32);
        };
        let jump = (target.0 - previous.0).hypot(target.1 - previous.1);
        let elapsed_ms = now.saturating_sub(previous_at) as f64 / 10_000.0;
        if jump > POSE_DAMPING_SNAP_PIXELS || elapsed_ms <= 0.0 {
            *state = Some((target, now));
            return (target.0.round() as i32, target.1.round() as i32);
        }
        let alpha = 1.0 - (-elapsed_ms / tau_ms).exp();
        let next = (
            previous.0 + (target.0 - previous.0) * alpha,
            previous.1 + (target.1 - previous.1) * alpha,
        );
        *state = Some((next, now));
        (next.0.round() as i32, next.1.round() as i32)
    }

    pub fn maybe_report(&self, hwnd_key: usize, mode: &str) {
        let attempted = self.attempted.load(Ordering::Relaxed);
        let previous = self.last_report.load(Ordering::Relaxed);
        if attempted.saturating_sub(previous) < POSE_REPORT_EVERY_SAMPLES
            || self
                .last_report
                .compare_exchange(previous, attempted, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        let mut samples = self
            .samples
            .lock()
            .expect("pose staleness telemetry mutex poisoned")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        samples.sort_unstable();
        let p05 = percentile_signed_micros(&samples, 0.05) as f64 / 1_000.0;
        let p50 = percentile_signed_micros(&samples, 0.50) as f64 / 1_000.0;
        let p95 = percentile_signed_micros(&samples, 0.95) as f64 / 1_000.0;
        let mut draws = self
            .draw_micros
            .lock()
            .expect("pose staleness draw mutex poisoned")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        draws.sort_unstable();
        let draw50 = percentile_signed_micros(&draws, 0.50) as f64 / 1_000.0;
        let draw95 = percentile_signed_micros(&draws, 0.95) as f64 / 1_000.0;
        let mut deliveries = self
            .delivery_micros
            .lock()
            .expect("pose staleness delivery mutex poisoned")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        deliveries.sort_unstable();
        let liv50 = percentile_signed_micros(&deliveries, 0.50) as f64 / 1_000.0;
        let liv95 = percentile_signed_micros(&deliveries, 0.95) as f64 / 1_000.0;
        let mut speeds = self
            .velocity_px_per_s
            .lock()
            .expect("pose staleness velocity mutex poisoned")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        speeds.sort_unstable();
        let v50 = percentile_signed_micros(&speeds, 0.50);
        let v95 = percentile_signed_micros(&speeds, 0.95);
        // Predicted error: the temporal dispersion only becomes visible when multiplied by the
        // speed. Still, it is worth zero pixels whatever its value in milliseconds.
        let predicted_px = v50 as f64 * (p95 - p05) / 1_000.0;
        eprintln!(
            "[loof-native] capture/pose gap HWND={hwnd_key:#x} mode={mode}: p05={p05:.2} ms p50={p50:.2} ms p95={p95:.2} ms spread={:.2} ms over {} samples; delivery p50={liv50:.2} ms p95={liv95:.2} ms; speed p50={v50} px/s p95={v95} px/s, predicted error={predicted_px:.1} px; draw p50={draw50:.2} ms p95={draw95:.2} ms; {attempted} attempts, {} with movement, excluded: undated={} beyond ceiling={}",
            p95 - p05,
            samples.len(),
            self.moved.load(Ordering::Relaxed),
            self.undated.load(Ordering::Relaxed),
            self.beyond_ceiling.load(Ordering::Relaxed),
        );
        self.report_presentation_phase(hwnd_key, mode, v50);
    }

    /// Separate line, and only if the probe produced something: mixed into the main report, an
    /// absent phase would read as a null phase.
    fn report_presentation_phase(&self, hwnd_key: usize, mode: &str, velocity_px_per_s: i64) {
        let mut phases = self
            .presentation_phase_micros
            .lock()
            .expect("presentation phase mutex poisoned")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        let unavailable = self.phase_unavailable.load(Ordering::Relaxed);
        let out_of_range = self.phase_out_of_range.load(Ordering::Relaxed);
        if phases.is_empty() && unavailable == 0 && out_of_range == 0 {
            return;
        }
        phases.sort_unstable();
        let p05 = percentile_signed_micros(&phases, 0.05) as f64 / 1_000.0;
        let p50 = percentile_signed_micros(&phases, 0.50) as f64 / 1_000.0;
        let p95 = percentile_signed_micros(&phases, 0.95) as f64 / 1_000.0;
        // A dispersed phase converts into pixels the same way as a capture gap: what is visible is
        // the spread, multiplied by the movement speed.
        let predicted_px = velocity_px_per_s as f64 * (p95 - p05) / 1_000.0;
        eprintln!(
            "[loof-native] display phase HWND={hwnd_key:#x} mode={mode}: p05={p05:.2} ms p50={p50:.2} ms p95={p95:.2} ms range={:.2} ms over {} samples, predicted error={predicted_px:.1} px; excluded: DWM silent={unavailable} beyond ceiling={out_of_range}",
            p95 - p05,
            phases.len(),
        );
    }
}

fn percentile_signed_micros(sorted_samples: &[i64], percentile: f64) -> i64 {
    if sorted_samples.is_empty() {
        return 0;
    }
    let index = ((sorted_samples.len() - 1) as f64 * percentile).ceil() as usize;
    sorted_samples[index.min(sorted_samples.len() - 1)]
}

fn percentile_micros(sorted_samples: &[u64], percentile: f64) -> u64 {
    if sorted_samples.is_empty() {
        return 0;
    }
    let index = ((sorted_samples.len() - 1) as f64 * percentile).ceil() as usize;
    sorted_samples[index.min(sorted_samples.len() - 1)]
}

type ConsumerRegistry = Arc<Mutex<HashMap<u64, std::sync::Weak<dyn CaptureConsumer>>>>;

fn suspend_consumers(consumers: &ConsumerRegistry) {
    let active = {
        let mut registry = consumers
            .lock()
            .expect("capture consumer registry mutex poisoned");
        registry.retain(|_, consumer| consumer.strong_count() > 0);
        registry
            .values()
            .filter_map(std::sync::Weak::upgrade)
            .collect::<Vec<_>>()
    };
    for consumer in active {
        let _ = consumer.suspend_capture();
    }
}

struct MonitorCapture {
    /// The screen captured: its refresh rate sets the full cadence.
    monitor: HMONITOR,
    item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_token: i64,
    closed_token: i64,
    /// The frame not drawn yet, with the instant its callback started (0 while the trace is off).
    latest: Arc<LatestFrame<(Direct3D11CaptureFrame, i64)>>,
    telemetry: Arc<CaptureTelemetry>,
    lifecycle: Arc<AtomicU64>,
    consumers: ConsumerRegistry,
    next_consumer_id: AtomicU64,
    /// Subscribers that accept the economy cadence; it only applies if all of them do.
    economy: std::cell::RefCell<std::collections::HashSet<u64>>,
    economy_applied: std::cell::Cell<bool>,
    /// Paused: nobody subscribes, the session waits at [`PAUSED_INTERVAL`].
    paused: std::cell::Cell<bool>,
    /// Interval of the full cadence last read from the screen, in units of 100 ns.
    full_interval: std::cell::Cell<i64>,
    /// [`DISPLAY_GENERATION`] when the rate of the screen was last considered.
    rate_generation: std::cell::Cell<u64>,
    /// Owed at the start of the session, when the cadence leaves the economy and when a consumer
    /// joins; settled by the next frame processed.
    whole_frame_due: Arc<WholeFrameDue>,
    /// Pace of the subscribers that accept the economy, read by the capture thread.
    pacer: Arc<EconomyPacer>,
    width: i32,
    height: i32,
}

impl MonitorCapture {
    fn start(monitor: HMONITOR, device: &CaptureDevice) -> windows::core::Result<Self> {
        let windows_build = require_capture_exclusion_support()?;
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(0x8000_4001u32 as i32),
                "Windows.Graphics.Capture is unavailable",
            ));
        }
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(monitor)? };
        let size = item.Size()?;
        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            BUFFER_COUNT,
            size,
        )?;
        let latest = Arc::new(LatestFrame::default());
        let callback_latest = Arc::clone(&latest);
        let telemetry = Arc::new(CaptureTelemetry::default());
        let callback_telemetry = Arc::clone(&telemetry);
        let consumers: ConsumerRegistry = Arc::new(Mutex::new(HashMap::new()));
        let callback_consumers = Arc::clone(&consumers);
        let lifecycle = Arc::new(AtomicU64::new(CAPTURE_STARTING));
        let callback_lifecycle = Arc::clone(&lifecycle);
        let rendering = Arc::new(AtomicBool::new(false));
        let callback_rendering = Arc::clone(&rendering);
        let consumer_throttle = Arc::new(AtomicBool::new(true));
        let callback_consumer_throttle = Arc::clone(&consumer_throttle);
        let last_render = Arc::new(Mutex::new(None::<Instant>));
        let callback_last_render = Arc::clone(&last_render);
        let seen_replaced = Arc::new(AtomicU64::new(0));
        let trace = Arc::new(DirtyTrace::default());
        let chain = ChainTrace::default();
        let whole_frame_due = Arc::new(WholeFrameDue::new_session());
        let callback_whole_frame_due = Arc::clone(&whole_frame_due);
        let pacer = Arc::new(EconomyPacer::default());
        let callback_pacer = Arc::clone(&pacer);
        let monitor_key = monitor.0 as usize;
        let forced_failure_after = std::env::var(FORCED_FAILURE_ENV)
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value > 0);
        let frame_handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
            // The pool comes as the sender: a handler that owned it would keep the pool, its
            // buffers and the frame left in `latest` alive after the capture stops.
            move |pool, _| {
                let Some(pool) = pool.as_ref() else {
                    return Ok(());
                };
                let frame = match pool.TryGetNextFrame() {
                    Ok(frame) => frame,
                    Err(error) => {
                        callback_telemetry.record_error(&error);
                        callback_lifecycle.store(CAPTURE_FAILED, Ordering::Release);
                        DEVICE_RESET_REQUESTED.store(true, Ordering::Release);
                        return Ok(());
                    }
                };
                if callback_lifecycle.load(Ordering::Acquire) != CAPTURE_RUNNING {
                    return Ok(());
                }
                let arrived_at = now_qpc_100ns();
                if let Ok(stamp) = frame.SystemRelativeTime()
                    && stamp.Duration > 0
                {
                    callback_telemetry
                        .record_arrival(arrived_at.saturating_sub(stamp.Duration) / 10);
                }
                let first = callback_latest.received.load(Ordering::Relaxed) == 0;
                chain.received(arrived_at);
                let traced_arrival = if ChainTrace::enabled() { arrived_at } else { 0 };
                callback_latest.replace((frame, traced_arrival));
                if forced_failure_after.is_some_and(|threshold| {
                    callback_latest.received.load(Ordering::Relaxed) >= threshold
                        && !FORCED_FAILURE_USED.swap(true, Ordering::AcqRel)
                }) {
                    callback_lifecycle.store(CAPTURE_SUSPENDED, Ordering::Release);
                    suspend_consumers(&callback_consumers);
                    DEVICE_RESET_REQUESTED.store(true, Ordering::Release);
                    eprintln!(
                        "[loof-native] diagnostic device/capture failure injected on HMONITOR={monitor_key:#x}"
                    );
                    return Ok(());
                }
                render_latest(&callback_latest, &callback_rendering, || {
                    let throttled = if callback_consumer_throttle.load(Ordering::Relaxed) {
                        let now = Instant::now();
                        let mut previous = callback_last_render
                            .lock()
                            .expect("capture frame pacer mutex poisoned");
                        if previous.is_some_and(|instant| {
                            now.duration_since(instant) < FRAME_INTERVAL_60_HZ_DURATION
                        }) {
                            true
                        } else {
                            *previous = Some(now);
                            false
                        }
                    } else {
                        false
                    };
                    if !throttled {
                        loop {
                            let Some(((frame, arrived_at), lost)) =
                                callback_latest.take_lossy(&seen_replaced)
                            else {
                                break;
                            };
                            // A lost frame takes its regions with it, and so do the economy cadence,
                            // a new session and a new consumer: the next frame counts everywhere,
                            // for every consumer or for the new one.
                            let debt = callback_whole_frame_due.take();
                            let dirty = frame_dirty_regions(lost, debt.all, || {
                                dirty_regions(&frame).map(|regions| {
                                    without_own_redraws(regions, HMONITOR(monitor_key as *mut _))
                                })
                            });
                            trace.frame(lost, dirty.as_deref());
                            // Read before `Surface()`: only the frame carries this instant, and it
                            // is released as soon as the surface is extracted from it.
                            let captured_at = frame.SystemRelativeTime().unwrap_or_default();
                            let delivered_at = now_qpc_100ns();
                            let render_started = Instant::now();
                            let surface = match frame.Surface() {
                                Ok(surface) => surface,
                                Err(error) => {
                                    callback_telemetry.record_error(&error);
                                    callback_lifecycle.store(CAPTURE_FAILED, Ordering::Release);
                                    DEVICE_RESET_REQUESTED.store(true, Ordering::Release);
                                    crate::glass_log::line(&format!(
                                        "unreadable capture frame on monitor {monitor_key:#x}: {error}"
                                    ));
                                    continue;
                                }
                            };
                            let active = {
                                let mut registry = callback_consumers
                                    .lock()
                                    .expect("capture consumer registry mutex poisoned");
                                registry.retain(|_, consumer| consumer.strong_count() > 0);
                                registry
                                    .iter()
                                    .filter_map(|(id, consumer)| Some((*id, consumer.upgrade()?)))
                                    .collect::<Vec<_>>()
                            };
                            for (id, consumer) in active {
                                let label = if DirtyTrace::enabled() {
                                    consumer.trace_label()
                                } else {
                                    String::new()
                                };
                                let wants = debt.owes(id)
                                    || consumer_renders(
                                        dirty.as_deref(),
                                        consumer.capture_interest(),
                                    );
                                // A consumer in economy renders at its own pace, whatever the
                                // cadence the others keep.
                                if !callback_pacer.admits(id, Instant::now(), wants) {
                                    trace.consumer(label, false);
                                    continue;
                                }
                                trace.consumer(label, true);
                                let started_at = if ChainTrace::enabled() {
                                    now_qpc_100ns()
                                } else {
                                    0
                                };
                                let rendered =
                                    consumer.render_frame(&surface, captured_at, delivered_at);
                                if ChainTrace::enabled() {
                                    chain.record(ChainSample {
                                        captured_at: captured_at.Duration,
                                        arrived_at,
                                        started_at,
                                        ended_at: now_qpc_100ns(),
                                        timing: sample_presentation_timing(),
                                    });
                                }
                                if let Err(error) = rendered {
                                    callback_telemetry.record_error(&error);
                                    callback_lifecycle.store(CAPTURE_FAILED, Ordering::Release);
                                    DEVICE_RESET_REQUESTED.store(true, Ordering::Release);
                                    let _ = consumer.suspend_capture();
                                    eprintln!("[loof-native] render failed ({error})");
                                    crate::glass_log::line(&format!(
                                        "cannot render on monitor {monitor_key:#x}: {error}"
                                    ));
                                }
                            }
                            callback_telemetry.record_render(render_started.elapsed());
                        }
                        trace.flush(monitor_key);
                        chain.flush(monitor_key);
                    }
                    !throttled
                });
                let received = callback_latest.received.load(Ordering::Relaxed);
                callback_telemetry.maybe_report(
                    monitor_key,
                    received,
                    callback_latest.replaced.load(Ordering::Relaxed),
                );
                if first {
                    log_gpu_step(&format!("first frame of capture {monitor_key:#x} drawn"));
                    eprintln!("[loof-native] first frame received on the capture worker");
                }
                Ok(())
            },
        );
        let frame_token = frame_pool.FrameArrived(&frame_handler)?;
        let closed_consumers = Arc::clone(&consumers);
        let closed_lifecycle = Arc::clone(&lifecycle);
        let closed_handler =
            TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                closed_lifecycle.store(CAPTURE_SUSPENDED, Ordering::Release);
                suspend_consumers(&closed_consumers);
                eprintln!("[loof-native] capture suspended by Windows; recovery scheduled");
                crate::glass_log::line("capture closed by Windows");
                Ok(())
            });
        let closed_token = item.Closed(&closed_handler)?;
        let session = frame_pool.CreateCaptureSession(&item)?;
        let display_session: IDisplayGraphicsCaptureSession = session.cast().map_err(|_| {
            windows::core::Error::new(
                windows::core::HRESULT(0x8000_4001u32 as i32),
                "Custom Blur requires Windows 11 26H1 (build 28000) or newer",
            )
        })?;
        let window_ids = excluded_window_ids();
        let exclusions: IIterable<WindowId> = window_ids.clone().into();
        let exclusion_iteration = display_session.set_window_exclusion_list(&exclusions)?;
        eprintln!(
            "[loof-native] per-session WGC exclusion applied: {} HWND, iteration={exclusion_iteration}, Windows build={windows_build}",
            window_ids.len(),
        );
        session.SetIsCursorCaptureEnabled(false)?;
        // Dirty regions reported with each frame, full content kept.
        let _ = session.SetDirtyRegionMode(
            windows::Graphics::Capture::GraphicsCaptureDirtyRegionMode::ReportOnly,
        );
        let _ = session.SetIsBorderRequired(false);
        let rate_generation = DISPLAY_GENERATION.load(Ordering::Acquire);
        let (interval, refresh) = full_interval_100ns(monitor);
        if session
            .SetMinUpdateInterval(TimeSpan { Duration: interval })
            .is_ok()
        {
            consumer_throttle.store(false, Ordering::Relaxed);
            eprintln!(
                "[loof-native] capture at full rate: {}",
                describe_full_interval(interval, refresh)
            );
        } else {
            eprintln!(
                "[loof-native] MinUpdateInterval unavailable: 60 f/s cap applied on the consumer side"
            );
        }
        session.StartCapture()?;
        lifecycle.store(CAPTURE_RUNNING, Ordering::Release);
        Ok(Self {
            monitor,
            item,
            frame_pool,
            session,
            frame_token,
            closed_token,
            latest,
            telemetry,
            lifecycle,
            consumers,
            next_consumer_id: AtomicU64::new(1),
            economy: Default::default(),
            economy_applied: std::cell::Cell::new(false),
            paused: std::cell::Cell::new(false),
            full_interval: std::cell::Cell::new(interval),
            rate_generation: std::cell::Cell::new(rate_generation),
            whole_frame_due,
            pacer,
            width: size.Width,
            height: size.Height,
        })
    }

    /// The consumer registered as `id`, while it lasts.
    fn consumer(&self, id: u64) -> Option<Arc<dyn CaptureConsumer>> {
        self.consumers
            .lock()
            .expect("capture consumer registry mutex poisoned")
            .get(&id)
            .and_then(std::sync::Weak::upgrade)
    }

    fn add_consumer(&self, consumer: Arc<dyn CaptureConsumer>) -> u64 {
        let id = self.next_consumer_id.fetch_add(1, Ordering::Relaxed);
        self.consumers
            .lock()
            .expect("capture consumer registry mutex poisoned")
            .insert(id, Arc::downgrade(&consumer));
        consumer.set_fed(true);
        // Owed once registered: the frame that settles the debt finds the consumer.
        self.whole_frame_due.consumer_joined(id);
        // A new subscriber is at full cadence as long as it does not accept the economy.
        self.apply_interval();
        id
    }

    /// Economy cadence if all subscribers accept it, full cadence otherwise.
    fn apply_interval(&self) {
        let economy = {
            let consumers = self
                .consumers
                .lock()
                .expect("capture consumer registry mutex poisoned");
            let accepted = self.economy.borrow();
            !consumers.is_empty() && consumers.keys().all(|id| accepted.contains(id))
        };
        let was_economy = self.economy_applied.replace(economy);
        let resumed = self.paused.replace(false);
        if was_economy == economy && !resumed {
            return;
        }
        // Owed before the new cadence applies: whichever frame comes next counts everywhere.
        self.whole_frame_due.cadence_changed(was_economy, economy);
        if economy {
            let _ = self.session.SetMinUpdateInterval(TimeSpan {
                Duration: FRAME_INTERVAL_ECONOMY,
            });
            eprintln!(
                "[loof-native] capture in economy mode: at most {} frames/s",
                TIME_SPAN_PER_SECOND / FRAME_INTERVAL_ECONOMY
            );
            return;
        }
        // Read again: the mode of the screen may have changed since the capture started.
        self.rate_generation
            .set(DISPLAY_GENERATION.load(Ordering::Acquire));
        let (interval, refresh) = full_interval_100ns(self.monitor);
        self.full_interval.set(interval);
        let _ = self
            .session
            .SetMinUpdateInterval(TimeSpan { Duration: interval });
        eprintln!(
            "[loof-native] capture at full rate: {}",
            describe_full_interval(interval, refresh)
        );
    }

    /// After a display change, a capture at full cadence follows the refresh rate of its screen.
    /// Without a new display change since the last reading, it only compares two counters.
    fn follow_display_change(&self) {
        let generation = DISPLAY_GENERATION.load(Ordering::Acquire);
        if self.rate_generation.replace(generation) == generation {
            return;
        }
        let mut refresh = RefreshRate::Unknown;
        let Some(interval) =
            refreshed_full_interval(self.economy_applied.get(), self.full_interval.get(), || {
                let (interval, read) = full_interval_100ns(self.monitor);
                refresh = read;
                interval
            })
        else {
            return;
        };
        self.full_interval.set(interval);
        let _ = self
            .session
            .SetMinUpdateInterval(TimeSpan { Duration: interval });
        eprintln!(
            "[loof-native] capture rate follows the display change: {}",
            describe_full_interval(interval, refresh)
        );
    }

    fn set_window_exclusions(&self, windows: &[WindowId]) -> windows::core::Result<()> {
        let display_session: IDisplayGraphicsCaptureSession = self.session.cast()?;
        let exclusions: IIterable<WindowId> = windows.to_vec().into();
        display_session.set_window_exclusion_list(&exclusions)?;
        Ok(())
    }

    /// Nobody subscribes any more: the session stays open but sends a frame an hour at most.
    fn pause(&self) {
        self.paused.set(true);
        let paused = self.session.SetMinUpdateInterval(TimeSpan {
            Duration: PAUSED_INTERVAL,
        });
        crate::glass_log::line(&format!(
            "capture {:#x} paused{}",
            self.monitor.0 as usize,
            paused
                .err()
                .map_or_else(String::new, |error| format!(" (interval refused: {error})"))
        ));
    }

    fn suspend(&self, state: u64) {
        self.lifecycle.store(state, Ordering::Release);
        suspend_consumers(&self.consumers);
    }
}

impl Drop for MonitorCapture {
    fn drop(&mut self) {
        log_gpu_step("before the capture stops");
        // No new frame first, then no handler, then the frame still waiting: only then can the
        // pool give its buffers back to the device.
        let _ = self.session.Close();
        if let Err(error) = self.frame_pool.RemoveFrameArrived(self.frame_token) {
            crate::glass_log::line(&format!("capture handler not removed: {error}"));
        }
        let _ = self.item.RemoveClosed(self.closed_token);
        if let Some((frame, _)) = self.latest.take() {
            let _ = frame.Close();
        }
        let _ = self.frame_pool.Close();
        log_gpu_step("capture stopped");
        let received = self.latest.received.load(Ordering::Relaxed);
        let replaced = self.latest.replaced.load(Ordering::Relaxed);
        let rendered = self.telemetry.rendered.load(Ordering::Relaxed);
        eprintln!(
            "[loof-native] capture stopped: frames received={received}, rendered={rendered}, replaced={replaced}"
        );
        crate::glass_log::line(&format!(
            "capture stopped: received {received}, rendered {rendered}"
        ));
    }
}

pub struct CaptureSubscription {
    key: usize,
    capture: Rc<MonitorCapture>,
    consumer_id: u64,
}

impl CaptureSubscription {
    pub fn is_running(&self) -> bool {
        self.capture.lifecycle.load(Ordering::Acquire) == CAPTURE_RUNNING
    }

    pub fn matches_window(&self, hwnd: HWND) -> bool {
        // A display change missed while the capture manager was busy is caught up here.
        self.capture.follow_display_change();
        capture_target(hwnd).is_ok_and(|(monitor, width, height)| {
            self.key == monitor.0 as usize
                && self.capture.width == width
                && self.capture.height == height
                && self.capture.lifecycle.load(Ordering::Acquire) == CAPTURE_RUNNING
        })
    }

    /// Accepts (or not) the economy cadence for this subscriber.
    pub fn set_economy(&self, economy: bool) {
        let changed = {
            let mut accepted = self.capture.economy.borrow_mut();
            if economy {
                accepted.insert(self.consumer_id)
            } else {
                accepted.remove(&self.consumer_id)
            }
        };
        if changed {
            if let Some(consumer) = self.capture.consumer(self.consumer_id) {
                consumer.set_fed(!economy);
            }
            self.capture.pacer.set(self.consumer_id, economy);
            if !economy {
                // Back at full cadence (a popup shown again): its first frame counts everywhere,
                // the frames let go by its pace took their regions with them.
                self.capture
                    .whole_frame_due
                    .consumer_joined(self.consumer_id);
            }
            self.capture.apply_interval();
        }
    }

    pub fn mark_recovering(&self) {
        self.capture
            .lifecycle
            .store(CAPTURE_RECOVERING, Ordering::Release);
    }

    pub fn mark_failed(&self) {
        self.capture
            .lifecycle
            .store(CAPTURE_FAILED, Ordering::Release);
    }
}

impl Drop for CaptureSubscription {
    fn drop(&mut self) {
        if let Some(consumer) = self.capture.consumer(self.consumer_id) {
            consumer.set_fed(false);
        }
        self.capture
            .consumers
            .lock()
            .expect("capture consumer registry mutex poisoned")
            .remove(&self.consumer_id);
        self.capture.economy.borrow_mut().remove(&self.consumer_id);
        self.capture.pacer.set(self.consumer_id, false);
        self.capture.apply_interval();
        eprintln!(
            "[loof-native] unsubscribe: HMONITOR={:#x}, subscribers left={}",
            self.key,
            Rc::strong_count(&self.capture).saturating_sub(1)
        );
        // The last subscriber leaves: the session is paused, never closed while its screen and
        // device last.
        if Rc::strong_count(&self.capture) == 1
            && self.capture.lifecycle.load(Ordering::Acquire) == CAPTURE_RUNNING
            && !system_is_suspended()
        {
            let kept = CAPTURE_MANAGER.with(|manager| {
                manager.try_borrow_mut().is_ok_and(|mut manager| {
                    manager.paused.insert(self.key, Rc::clone(&self.capture));
                    true
                })
            });
            if kept {
                self.capture.pause();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CAPTURE_MANAGER, FRAME_INTERVAL_60_HZ, LatestFrame, POSE_STALENESS_CEILING_100NS,
        PRESENTATION_PHASE_CEILING_100NS, PoseStaleness, PoseStalenessTelemetry, PresentationPhase,
        PresentationTiming, capture_exclusion_supported, classify_pose_staleness,
        classify_presentation_phase, graphics_device, percentile_micros, percentile_signed_micros,
    };
    use std::sync::atomic::Ordering;

    /// `interval` (100 ns) is strictly shorter than the period of `numerator / denominator` Hz.
    fn below_period(interval: i64, numerator: u32, denominator: u32) -> bool {
        i128::from(interval) * i128::from(numerator)
            < i128::from(super::TIME_SPAN_PER_SECOND) * i128::from(denominator)
    }

    /// Whether `interval` is half the period of a screen at `numerator / denominator` Hz at most.
    fn half_period_at_most(interval: i64, numerator: u32, denominator: u32) -> bool {
        i128::from(interval) * 2 * i128::from(numerator)
            <= i128::from(super::TIME_SPAN_PER_SECOND) * i128::from(denominator)
    }

    #[test]
    fn the_full_interval_is_half_the_period_of_the_screen_up_to_the_ceiling() {
        use super::{CAPTURE_RATE_MAX, RefreshRate, TIME_SPAN_PER_SECOND, full_interval};
        let ceiling = TIME_SPAN_PER_SECOND / CAPTURE_RATE_MAX;
        // 59.94, 60, 119.88, 143.98, 144, 165, 239.76 and 240 Hz.
        let rates = [
            (60_000, 1_001),
            (60, 1),
            (120_000, 1_001),
            (143_981, 1_000),
            (144, 1),
            (165, 1),
            (240_000, 1_001),
            (240, 1),
        ];
        for (numerator, denominator) in rates {
            let interval = full_interval(
                RefreshRate::Rational {
                    numerator,
                    denominator,
                },
                None,
            );
            assert!(
                below_period(interval, numerator, denominator),
                "{numerator}/{denominator} Hz: {interval}"
            );
            // Half a period at most: a composition that comes early is still delivered.
            assert!(
                half_period_at_most(interval, numerator, denominator),
                "{numerator}/{denominator} Hz: {interval}"
            );
            // The rate read rounded down, as `dmDisplayFrequency` gives it, stays below the
            // period of the real rate too.
            let rounded = full_interval(RefreshRate::Rounded(numerator / denominator), None);
            assert!(
                below_period(rounded, numerator, denominator),
                "{numerator}/{denominator} Hz rounded: {rounded}"
            );
        }
        // 144 Hz: half the period, 3.47 ms.
        assert_eq!(
            full_interval(
                RefreshRate::Rational {
                    numerator: 144,
                    denominator: 1
                },
                None
            ),
            34_722
        );
        // Above the ceiling, the interval of the ceiling: the capture skips by construction.
        for hz in [241, 280, 360, 500] {
            assert_eq!(
                full_interval(
                    RefreshRate::Rational {
                        numerator: hz,
                        denominator: 1
                    },
                    None
                ),
                ceiling
            );
            assert_eq!(full_interval(RefreshRate::Rounded(hz), None), ceiling);
        }
        // Slower screens and unknown rates count 60 Hz.
        let sixty = full_interval(
            RefreshRate::Rational {
                numerator: 60,
                denominator: 1,
            },
            None,
        );
        assert_eq!(
            full_interval(
                RefreshRate::Rational {
                    numerator: 50,
                    denominator: 1
                },
                None
            ),
            sixty
        );
        assert_eq!(
            full_interval(
                RefreshRate::Rational {
                    numerator: 0,
                    denominator: 1
                },
                None
            ),
            sixty
        );
        assert_eq!(
            full_interval(
                RefreshRate::Rational {
                    numerator: 60,
                    denominator: 0
                },
                None
            ),
            sixty
        );
        assert_eq!(full_interval(RefreshRate::Rounded(0), None), sixty);
        assert_eq!(full_interval(RefreshRate::Rounded(1), None), sixty);
        assert_eq!(full_interval(RefreshRate::Unknown, None), sixty);
        // `LOOF_CAPTURE_FPS` sets the cadence as is, whatever the screen.
        let forced = full_interval(
            RefreshRate::Rational {
                numerator: 144,
                denominator: 1,
            },
            Some(60),
        );
        assert_eq!(forced, TIME_SPAN_PER_SECOND / 60);
        assert_eq!(
            full_interval(RefreshRate::Unknown, Some(360)),
            TIME_SPAN_PER_SECOND / 360
        );
    }

    #[test]
    fn a_display_change_applies_a_new_full_interval_only_when_it_differs() {
        use super::refreshed_full_interval;
        // At full cadence, a new rate gives a new interval.
        assert_eq!(
            refreshed_full_interval(false, 60_764, || 60_768),
            Some(60_768)
        );
        // The same rate changes nothing.
        assert_eq!(refreshed_full_interval(false, 60_764, || 60_764), None);
        // Under the economy cadence, the rate is not even read: leaving it reads it anyway.
        assert_eq!(
            refreshed_full_interval(true, 60_764, || panic!("read under the economy cadence")),
            None
        );
    }

    /// Prints the refresh rate of each screen of this computer and the full interval it gives.
    /// Read-only: `cargo test -p loof-shell-native -- --ignored --nocapture refresh_rates`.
    #[test]
    #[ignore = "reads the display configuration of this computer"]
    fn print_the_refresh_rates_of_this_computer() {
        use super::{RefreshRate, TIME_SPAN_PER_SECOND, full_interval, monitor_refresh_rate};
        use windows::Win32::Foundation::{LPARAM, RECT};
        use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
        use windows::core::BOOL;

        unsafe extern "system" fn collect(
            monitor: HMONITOR,
            _: HDC,
            _: *mut RECT,
            monitors: LPARAM,
        ) -> BOOL {
            // SAFETY: `monitors` is the vector passed to `EnumDisplayMonitors` below.
            unsafe { &mut *(monitors.0 as *mut Vec<HMONITOR>) }.push(monitor);
            true.into()
        }
        let mut monitors = Vec::<HMONITOR>::new();
        // SAFETY: the callback only runs during the call, while `monitors` lives.
        let _ = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(collect),
                LPARAM(std::ptr::from_mut(&mut monitors) as isize),
            )
        };
        assert!(!monitors.is_empty(), "no screen enumerated");
        for monitor in monitors {
            let started = std::time::Instant::now();
            let refresh = monitor_refresh_rate(monitor);
            let elapsed = started.elapsed();
            let interval = full_interval(refresh, None);
            println!(
                "HMONITOR={:#x}: {refresh}; floor {interval} x 100 ns, period {:.1} x 100 ns; read in {} us",
                monitor.0 as usize,
                match refresh {
                    RefreshRate::Rational {
                        numerator,
                        denominator,
                    } if numerator > 0 => {
                        TIME_SPAN_PER_SECOND as f64 * f64::from(denominator) / f64::from(numerator)
                    }
                    RefreshRate::Rounded(hz) if hz > 0 =>
                        TIME_SPAN_PER_SECOND as f64 / f64::from(hz),
                    _ => f64::NAN,
                },
                elapsed.as_micros()
            );
        }
    }

    #[test]
    fn a_replaced_frame_marks_the_next_one_as_lost() {
        let latest = LatestFrame::default();
        let seen = std::sync::atomic::AtomicU64::new(0);
        latest.replace(1);
        assert_eq!(latest.take_lossy(&seen), Some((1, false)));
        latest.replace(2);
        latest.replace(3);
        assert_eq!(latest.take_lossy(&seen), Some((3, true)));
        latest.replace(4);
        assert_eq!(latest.take_lossy(&seen), Some((4, false)));
        assert_eq!(latest.take_lossy(&seen), None);
    }

    #[test]
    fn a_frame_that_lands_while_the_renderer_releases_is_drawn_at_once() {
        use std::sync::atomic::AtomicBool;
        let latest = LatestFrame::default();
        let rendering = AtomicBool::new(false);
        latest.replace(1);
        let mut drawn = Vec::new();
        super::render_latest(&latest, &rendering, || {
            while let Some(frame) = latest.take() {
                drawn.push(frame);
            }
            // A frame lands after the last take: its callback finds the flag taken and leaves it
            // to this renderer.
            if drawn.len() == 1 {
                latest.replace(2);
                assert!(rendering.load(Ordering::Relaxed));
            }
            true
        });
        assert_eq!(drawn, [1, 2]);
        assert!(!latest.is_pending());
        assert!(!rendering.load(Ordering::Relaxed));
    }

    #[test]
    fn a_frame_left_on_purpose_waits_for_the_next_one_without_spinning() {
        use std::sync::atomic::AtomicBool;
        let latest = LatestFrame::default();
        let rendering = AtomicBool::new(false);
        latest.replace(1);
        let mut calls = 0;
        super::render_latest(&latest, &rendering, || {
            calls += 1;
            false
        });
        assert_eq!(calls, 1);
        assert!(latest.is_pending());
        assert!(!rendering.load(Ordering::Relaxed));
        // A renderer already in place: the caller leaves its frame and returns.
        rendering.store(true, Ordering::Relaxed);
        super::render_latest(&latest, &rendering, || unreachable!());
    }

    #[test]
    fn concurrent_callbacks_never_leave_a_frame_behind() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicU64};
        let latest = Arc::new(LatestFrame::default());
        let rendering = Arc::new(AtomicBool::new(false));
        let drawn = Arc::new(AtomicU64::new(0));
        let callbacks = (0..8)
            .map(|thread| {
                let (latest, rendering, drawn) = (
                    Arc::clone(&latest),
                    Arc::clone(&rendering),
                    Arc::clone(&drawn),
                );
                std::thread::spawn(move || {
                    for frame in 0..2_000u64 {
                        latest.replace(thread * 10_000 + frame);
                        super::render_latest(&latest, &rendering, || {
                            while latest.take().is_some() {
                                drawn.fetch_add(1, Ordering::Relaxed);
                            }
                            true
                        });
                    }
                })
            })
            .collect::<Vec<_>>();
        for callback in callbacks {
            callback.join().expect("callback thread");
        }
        // Every frame is drawn or replaced by a newer one, and the last one never waits.
        assert!(!latest.is_pending());
        assert_eq!(
            drawn.load(Ordering::Relaxed) + latest.replaced.load(Ordering::Relaxed),
            latest.received.load(Ordering::Relaxed)
        );
    }

    #[test]
    fn a_latency_summary_gives_the_mean_the_95th_percentile_and_the_maximum() {
        assert_eq!(super::LatencySummary::of(&mut []), None);
        let mut samples = (1..=100).rev().collect::<Vec<i64>>();
        let summary = super::LatencySummary::of(&mut samples).expect("samples");
        assert_eq!(summary.mean, 50.5);
        assert_eq!(summary.p95, 96);
        assert_eq!(summary.max, 100);
        assert_eq!(
            super::LatencySummary {
                mean: 12_500.0,
                p95: 30_000,
                max: 69_444
            }
            .describe_100ns(),
            "mean=1.25 p95=3.00 max=6.94 ms"
        );
    }

    #[test]
    fn the_chain_window_splits_a_frame_age_and_closes_after_five_seconds() {
        let mut window = super::ChainWindow::default();
        assert!(!window.is_due(i64::MAX));
        let second = super::TIME_SPAN_PER_SECOND;
        // Composed at 100 s, in the process 3 ms later, drawn after 0.5 ms more, `EndDraw` back
        // 1 ms later; the last vblank was 2 ms before the composition, at 144 Hz.
        let composed = 100 * second;
        let period = super::TIME_SPAN_PER_SECOND / 144;
        window.received += 1;
        window.record(super::ChainSample {
            captured_at: composed,
            arrived_at: composed + 30_000,
            started_at: composed + 35_000,
            ended_at: composed + 45_000,
            timing: Some(PresentationTiming {
                vblank_100ns: composed - 20_000,
                period_100ns: period,
            }),
        });
        assert_eq!(window.wait, [5_000]);
        assert_eq!(window.draw, [10_000]);
        assert_eq!(window.age, [45_000]);
        assert_eq!(window.phase, [6_500]);
        // Undated pieces stay out of their series, the draw still counts.
        window.record(super::ChainSample {
            captured_at: 0,
            arrived_at: 0,
            started_at: composed + 50_000,
            ended_at: composed + 60_000,
            timing: None,
        });
        assert_eq!(
            (window.wait.len(), window.draw.len(), window.age.len()),
            (1, 2, 1)
        );
        assert!(!window.is_due(composed + 45_000 + 5 * second - 1));
        assert!(window.is_due(composed + 45_000 + 5 * second));
        let line = window.describe(composed + 45_000 + 5 * second, false);
        assert!(
            line.starts_with("over 5.0 s: received 1 frames, 2 draws;"),
            "{line}"
        );
        assert!(
            line.contains(
                "frame age at EndDraw mean=4.50 p95=4.50 max=4.50 ms (0.65 frames of 6.94 ms)"
            ),
            "{line}"
        );
        assert!(
            line.contains("EndDraw after vblank p05=6.50 p50=6.50 p95=6.50 ms"),
            "{line}"
        );
    }

    #[test]
    fn rectangles_overlap_only_when_they_share_area() {
        let rect = |x, y, w, h| windows::Graphics::RectInt32 {
            X: x,
            Y: y,
            Width: w,
            Height: h,
        };
        let bar = rect(0, 0, 1920, 40);
        assert!(super::overlaps(&bar, &rect(100, 20, 10, 10)));
        assert!(!super::overlaps(&bar, &rect(100, 40, 10, 10)));
        assert!(!super::overlaps(&bar, &rect(1920, 0, 10, 10)));
        assert!(super::overlaps(
            &rect(-128, -128, 400, 400),
            &rect(0, 0, 1, 1)
        ));
    }

    #[test]
    fn a_consumer_in_economy_renders_at_its_own_pace_under_a_full_cadence() {
        use super::{ECONOMY_PACE, EconomyPacer};
        use std::time::{Duration, Instant};
        let pacer = EconomyPacer::default();
        let start = Instant::now();
        let frame = Duration::from_nanos(1_000_000_000 / 144);
        // At full cadence, a consumer renders exactly the frames that concern it.
        assert!(pacer.admits(1, start, true));
        assert!(!pacer.admits(1, start + frame, false));
        // A hidden popup accepts the economy: one render, then the frames of the next three
        // quarters of the economy interval are let go, even those that concern it.
        assert!(pacer.set(2, true));
        assert!(!pacer.set(2, true));
        assert!(pacer.admits(2, start, true));
        let rendered = (1..144u32)
            .filter(|&index| pacer.admits(2, start + frame * index, true))
            .count();
        // 143 frames over one second: at most one render per pace.
        assert!(
            rendered <= (Duration::from_secs(1).as_nanos() / ECONOMY_PACE.as_nanos()) as usize,
            "{rendered} renders in a second"
        );
        assert!(rendered >= 3, "{rendered} renders in a second");
        // Back at full cadence: every frame that concerns it again.
        assert!(pacer.set(2, false));
        assert!(!pacer.set(2, false));
        assert!(pacer.admits(2, start + frame * 144, true));
        assert!(pacer.admits(2, start + frame * 145, true));
    }

    #[test]
    fn a_frame_let_go_by_the_economy_pace_is_owed_to_the_next_one_admitted() {
        use super::{ECONOMY_PACE, EconomyPace};
        use std::time::Instant;
        let start = Instant::now();
        let mut pace = EconomyPace::default();
        assert!(pace.admits(start, true));
        // A frame that touches its zone comes too early: let go, but remembered.
        assert!(!pace.admits(start + ECONOMY_PACE / 2, true));
        // The next admitted frame does not touch its zone: rendered anyway, for the one let go.
        assert!(pace.admits(start + ECONOMY_PACE, false));
        // Nothing owed any more: a frame that does not concern it is not rendered.
        assert!(!pace.admits(start + ECONOMY_PACE * 3, false));
        // A frame let go that did not concern it owes nothing.
        let mut quiet = EconomyPace::default();
        assert!(quiet.admits(start, true));
        assert!(!quiet.admits(start + ECONOMY_PACE / 2, false));
        assert!(!quiet.admits(start + ECONOMY_PACE, false));
    }

    #[test]
    fn the_economy_pace_never_holds_back_a_capture_in_economy() {
        use super::{EconomyPace, FRAME_INTERVAL_ECONOMY};
        use std::time::{Duration, Instant};
        // Every subscriber accepts the economy: Windows delivers one frame per interval at the
        // earliest, each of which is rendered.
        let interval = Duration::from_nanos(FRAME_INTERVAL_ECONOMY as u64 * 100);
        let start = Instant::now();
        let mut pace = EconomyPace::default();
        for index in 0..20u32 {
            assert!(pace.admits(start + interval * index, true), "frame {index}");
        }
    }

    #[test]
    fn the_first_frame_of_a_session_after_the_economy_or_for_a_new_consumer_counts_everywhere() {
        let rect = |x, y, w, h| windows::Graphics::RectInt32 {
            X: x,
            Y: y,
            Width: w,
            Height: h,
        };
        let bar = Some(rect(0, 0, 2560, 36));
        // The last composition of the interval touches the middle of the screen only: the change
        // under the Bar in a composition Windows skipped is not among its regions.
        let elsewhere = || Some(vec![rect(800, 600, 200, 200)]);
        // Which of the consumers 1 and 2, both interested in the Bar, render the next frame?
        let renders = |due: &super::WholeFrameDue| {
            let debt = due.take();
            let dirty = super::frame_dirty_regions(false, debt.all, elsewhere);
            [1, 2].map(|id| debt.owes(id) || super::consumer_renders(dirty.as_deref(), bar))
        };
        // A new session: its first frame renders everyone, its regions unread, then only once.
        let due = super::WholeFrameDue::new_session();
        assert!(super::frame_dirty_regions(false, due.take().all, || unreachable!()).is_none());
        let due = super::WholeFrameDue::new_session();
        assert_eq!(renders(&due), [true, true]);
        assert_eq!(renders(&due), [false, false]);
        // Entering the economy owes nothing: the frames keep their regions.
        due.cadence_changed(false, true);
        assert_eq!(renders(&due), [false, false]);
        // Leaving it: the first frame renders everyone, then only once.
        due.cadence_changed(true, false);
        assert_eq!(renders(&due), [true, true]);
        assert_eq!(renders(&due), [false, false]);
        due.cadence_changed(false, false);
        due.cadence_changed(true, true);
        assert_eq!(renders(&due), [false, false]);
        // A consumer joins a running capture (back from standby): it alone renders the first
        // frame, the others keep their filtering, then only once.
        due.consumer_joined(2);
        assert_eq!(renders(&due), [false, true]);
        assert_eq!(renders(&due), [false, false]);
        assert_eq!(due.take(), super::WholeFrameDebt::default());
        // A lost frame and a frame without regions still count everywhere.
        assert!(super::frame_dirty_regions(true, false, || unreachable!()).is_none());
        assert!(super::consumer_renders(None, bar));
        assert!(super::consumer_renders(Some(&[rect(10, 10, 1, 1)]), bar));
        assert!(super::consumer_renders(Some(&[rect(800, 600, 1, 1)]), None));
    }

    #[test]
    fn latest_frame_has_capacity_one_and_counts_replacements() {
        let latest = LatestFrame::default();
        assert!(!latest.replace(1));
        assert!(latest.replace(2));
        assert!(latest.replace(3));
        assert_eq!(*latest.value.lock().unwrap(), Some(3));
        assert_eq!(latest.received.load(Ordering::Relaxed), 3);
        assert_eq!(latest.replaced.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn damping_follows_its_time_constant_and_snaps_on_a_jump() {
        let telemetry = PoseStalenessTelemetry::default();
        // Without a previous state, the target is adopted as is.
        assert_eq!(telemetry.damp((100, 0), 0, 12.0), (100, 0));
        // A time step equal to tau covers 1 - e^-1, i.e. 63.2% of the remaining path.
        let tau = 12 * 10_000;
        assert_eq!(telemetry.damp((200, 0), tau, 12.0), (163, 0));
        // Twice tau from this point: 163 + 37 * (1 - e^-2) = 195.
        assert_eq!(telemetry.damp((200, 0), 3 * tau, 12.0), (195, 0));

        let jumped = PoseStalenessTelemetry::default();
        assert_eq!(jumped.damp((0, 0), 0, 12.0), (0, 0));
        // Beyond the threshold, we resync: such a jump is not a jerk to smooth.
        assert_eq!(jumped.damp((400, 0), tau, 12.0), (400, 0));
    }

    #[test]
    fn lead_offset_scales_the_last_displacement_to_the_requested_lead() {
        let telemetry = PoseStalenessTelemetry::default();
        // Without a previous position, no extrapolation is possible.
        assert_eq!(
            telemetry.lead_offset((0, 0), 1_000, FRAME_INTERVAL_60_HZ),
            (0, 0)
        );
        telemetry.record(1_000, 1_000, (0, 0), 1_000, 1_000);
        let later = 1_000 + FRAME_INTERVAL_60_HZ;
        // Sixteen pixels covered in one frame: one frame of lead aims sixteen pixels further.
        assert_eq!(
            telemetry.lead_offset((16, 0), later, FRAME_INTERVAL_60_HZ),
            (16, 0)
        );
        assert_eq!(
            telemetry.lead_offset((16, 0), later, 2 * FRAME_INTERVAL_60_HZ),
            (32, 0)
        );
        // A very fast gesture stays bounded: the extrapolation must not do worse than the defect.
        assert_eq!(
            telemetry.lead_offset((9_000, 0), later, 4 * FRAME_INTERVAL_60_HZ),
            (240, 0)
        );
    }

    #[test]
    fn pose_staleness_keeps_the_negative_steady_state() {
        // SystemRelativeTime is the scheduled presentation instant: it leads the draw, so the
        // negative gap is the normal regime and must be measured, not excluded.
        assert_eq!(
            classify_pose_staleness(5_000_000, 4_989_375),
            PoseStaleness::Measured(-1_062)
        );
        assert_eq!(
            classify_pose_staleness(1_000, 1_000 + FRAME_INTERVAL_60_HZ),
            PoseStaleness::Measured(FRAME_INTERVAL_60_HZ / 10)
        );
        assert_eq!(
            classify_pose_staleness(1_000, 1_000),
            PoseStaleness::Measured(0)
        );
    }

    #[test]
    fn delayed_origin_replays_the_position_sampled_delay_ago() {
        let telemetry = PoseStalenessTelemetry::default();
        // Still for a long time at (0, 0), then 1 px per millisecond.
        assert_eq!(telemetry.delayed_origin((0, 0), 0, 50_000), (0, 0));
        for ms in 1..=10 {
            let at = 1_000_000 + ms * 10_000;
            let expected = if ms <= 5 { 0 } else { (ms - 5) as i32 };
            assert_eq!(
                telemetry.delayed_origin((ms as i32, 0), at, 50_000),
                (expected, 0),
                "at {ms} ms"
            );
            assert!(telemetry.is_settling());
        }
        // Window stopped at (10, 0): the background catches up with it after the delay, then
        // declares itself settled.
        assert_eq!(
            telemetry.delayed_origin((10, 0), 1_000_000 + 160_000, 50_000),
            (10, 0)
        );
        assert!(!telemetry.is_settling());
    }

    #[test]
    fn presentation_phase_counts_from_the_previous_vblank() {
        let timing = PresentationTiming {
            vblank_100ns: 1_000_000,
            period_100ns: 166_667,
        };
        assert_eq!(
            classify_presentation_phase(timing, 1_000_000 + 50_000),
            PresentationPhase::Measured(5_000)
        );
        // Sweep reported several periods late: same phase.
        assert_eq!(
            classify_presentation_phase(timing, 1_000_000 + 3 * 166_667 + 50_000),
            PresentationPhase::Measured(5_000)
        );
        // Upcoming sweep: the phase stays positive, counted from the previous one.
        assert_eq!(
            classify_presentation_phase(timing, 1_000_000 - 50_000),
            PresentationPhase::Measured(11_666)
        );
    }

    #[test]
    fn presentation_phase_refuses_silent_dwm_and_distant_samples() {
        let silent = PresentationTiming {
            vblank_100ns: 1_000_000,
            period_100ns: 0,
        };
        assert_eq!(
            classify_presentation_phase(silent, 1_000_100),
            PresentationPhase::Unavailable
        );
        let timing = PresentationTiming {
            vblank_100ns: 1_000_000,
            period_100ns: 166_667,
        };
        assert_eq!(
            classify_presentation_phase(timing, 1_000_000 + PRESENTATION_PHASE_CEILING_100NS + 1),
            PresentationPhase::OutOfRange
        );
        assert_eq!(
            classify_presentation_phase(timing, i64::MIN),
            PresentationPhase::Unavailable
        );
    }

    #[test]
    fn pose_staleness_refuses_only_undated_and_out_of_range_samples() {
        assert_eq!(
            classify_pose_staleness(0, 5_000_000),
            PoseStaleness::Undated
        );
        assert_eq!(
            classify_pose_staleness(-1, 5_000_000),
            PoseStaleness::Undated
        );
        // The ceiling is now symmetric: a capture resume is off-topic in both directions, but a lag
        // of one to two frames stays within the measured range.
        assert_eq!(
            classify_pose_staleness(1_000, 1_000 + POSE_STALENESS_CEILING_100NS),
            PoseStaleness::Measured(POSE_STALENESS_CEILING_100NS / 10)
        );
        assert_eq!(
            classify_pose_staleness(1_000, 1_000 + POSE_STALENESS_CEILING_100NS + 1),
            PoseStaleness::BeyondCeiling
        );
        assert_eq!(
            classify_pose_staleness(1_000 + POSE_STALENESS_CEILING_100NS + 1, 1_000),
            PoseStaleness::BeyondCeiling
        );
    }

    #[test]
    fn signed_percentiles_keep_negative_samples_ordered() {
        // Same nearest-rank convention as percentile_micros: the index is
        // ceil((n-1) * p), so p05 on four samples designates the second, not the first.
        assert_eq!(percentile_signed_micros(&[], 0.95), 0);
        let samples = [-3_000, -1_000, 0, 18_000];
        assert_eq!(percentile_signed_micros(&samples, 0.0), -3_000);
        assert_eq!(percentile_signed_micros(&samples, 0.05), -1_000);
        assert_eq!(percentile_signed_micros(&samples, 0.95), 18_000);
    }

    #[test]
    fn telemetry_percentiles_are_nearest_rank_and_accept_empty_samples() {
        assert_eq!(percentile_micros(&[], 0.95), 0);
        assert_eq!(percentile_micros(&[10], 0.95), 10);
        assert_eq!(percentile_micros(&[10, 20, 30, 40, 50], 0.50), 30);
        assert_eq!(percentile_micros(&[10, 20, 30, 40, 50], 0.95), 50);
    }

    #[test]
    fn capture_exclusion_starts_at_windows_build_28000() {
        assert!(!capture_exclusion_supported(27_999));
        assert!(capture_exclusion_supported(28_000));
        assert!(capture_exclusion_supported(28_020));
    }

    #[test]
    fn reentrant_capture_manager_access_returns_pending_instead_of_panicking() {
        CAPTURE_MANAGER.with(|manager| {
            let _borrow = manager.borrow_mut();
            let error = match graphics_device() {
                Ok(_) => panic!("reentrant access must be rejected"),
                Err(error) => error,
            };
            assert_eq!(error.code(), windows::core::HRESULT(0x8000_000Au32 as i32));
        });
    }

    /// Counts the frames it is given, and draws nothing.
    struct CountingConsumer(std::sync::atomic::AtomicU64);

    impl super::CaptureConsumer for CountingConsumer {
        fn render_frame(
            &self,
            _surface: &windows::Graphics::DirectX::Direct3D11::IDirect3DSurface,
            _captured_at: windows::Foundation::TimeSpan,
            _delivered_at: i64,
        ) -> windows::core::Result<()> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn suspend_capture(&self) -> windows::core::Result<()> {
            Ok(())
        }
    }

    /// Bench: starts and stops the capture of the primary screen `LOOF_CAPTURE_CYCLES`
    /// times (10 by default), a consumer drawing nothing, so that the process's GPU counters can
    /// be read from outside between cycles. Run alone: `cargo test -p loof-shell-native capture_restarts_bench -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "captures the real screen; read the GPU counters from outside"]
    fn capture_restarts_bench() {
        use std::time::{Duration, Instant};
        let _ = unsafe {
            windows::Win32::System::WinRT::RoInitialize(
                windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
            )
        };
        let cycles: u32 = std::env::var("LOOF_CAPTURE_CYCLES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(10);
        let desktop = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        graphics_device().expect("graphics device");
        println!("bench pid {}", std::process::id());
        std::thread::sleep(Duration::from_secs(5));
        for cycle in 1..=cycles {
            let consumer = std::sync::Arc::new(CountingConsumer(Default::default()));
            let subscription =
                super::subscribe(desktop, consumer.clone()).expect("capture subscription");
            let started = Instant::now();
            while consumer.0.load(Ordering::Relaxed) == 0
                && started.elapsed() < Duration::from_secs(5)
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_secs(3));
            drop(subscription);
            println!(
                "cycle {cycle}: {} frames, stopped at {:?}",
                consumer.0.load(Ordering::Relaxed),
                std::time::SystemTime::now()
            );
            std::thread::sleep(Duration::from_secs(4));
        }
        println!("bench done");
        std::thread::sleep(Duration::from_secs(10));
    }
}
