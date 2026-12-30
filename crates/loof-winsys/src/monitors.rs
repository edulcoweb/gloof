//! Monitor placement helpers. Stable target discovery is shared with the UI host by `loof-monitor`;
//! this module retains window-to-monitor geometry used by the window tracker.
//!
//! The core needs it to **filter** a dock's window list on its monitor (`windows =
//! "this_monitor"`); the host resolves on its own side to **place** its windows (it also
//! needs the rect and the DPI, off-topic here). The resolution rule is stated once:
//! `"primary"` or empty selects the primary monitor; an `edid:...` identity or legacy GDI device
//! selects that monitor; an unknown target falls back to the primary monitor.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromRect,
    MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW, WINDOWPLACEMENT,
};

/// Device name of an `HMONITOR` (`\\.\DISPLAY1`), or `None` if the handle is no longer valid.
fn device_of(hmon: HMONITOR) -> Option<String> {
    // MONITORINFOEXW = MONITORINFO + szDevice; `cbSize` must be the size of the EX version.
    let mut mie: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    mie.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `hmon` comes from the system; `mie` is correctly sized.
    if unsafe { GetMonitorInfoW(hmon, &mut mie.monitorInfo) }.as_bool() {
        Some(wide_to_string(&mie.szDevice))
    } else {
        None
    }
}

fn wide_to_string(w: &[u16]) -> String {
    let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..len])
}

/// Active monitors as `(current GDI device, primary)`.
pub fn list() -> Vec<(String, bool)> {
    loof_monitor::list()
        .into_iter()
        .map(|monitor| (monitor.device, monitor.primary))
        .collect()
}

/// Device name of the **primary** monitor. Empty string if there is no monitor (session without
/// display).
pub fn primary_device() -> String {
    loof_monitor::primary_device()
}

/// Monitor that **carries** a window (the nearest one if it overflows). Empty string if
/// undeterminable.
///
/// **Minimized window**: its rect is `(-32000, -32000)` — `MonitorFromWindow` would attach it to
/// the leftmost monitor of the virtual desktop, not its own. We then take its **restored position**
/// (`rcNormalPosition`), which is the monitor where it will reopen, and therefore the dock where it
/// must appear.
pub fn device_of_window(id: i64) -> String {
    let hwnd = HWND(id as *mut core::ffi::c_void);
    if crate::filter::is_iconic(hwnd) {
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: `wp.length` set; failure → we fall back to `MonitorFromWindow` below.
        if unsafe { GetWindowPlacement(hwnd, &mut wp) }.is_ok() {
            // `rcNormalPosition` is in WORKSPACE coordinates (origin = top-left corner of the
            // primary's work area) for a non-toolwindow window, whereas `MonitorFromRect` expects
            // VIRTUAL-SCREEN coordinates. With a top/left reservation (loof sets one), the two
            // differ: a minimized window near a border would be assigned to the wrong monitor. We
            // convert by the primary work area's offset.
            let mut r = wp.rcNormalPosition;
            let mut work = RECT::default();
            // SAFETY: SPI_GETWORKAREA writes the primary's work area (screen coords) into `work`.
            if unsafe {
                SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    Some(&mut work as *mut RECT as *mut core::ffi::c_void),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
            }
            .is_ok()
            {
                r.left += work.left;
                r.right += work.left;
                r.top += work.top;
                r.bottom += work.top;
            }
            let hmon = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) };
            return device_of(hmon).unwrap_or_default();
        }
    }
    // SAFETY: `MONITOR_DEFAULTTONEAREST` never returns NULL for a valid HWND; a dead HWND gives a
    // default handle, for which `device_of` will fail cleanly.
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    device_of(hmon).unwrap_or_default()
}

/// Resolves a config **target** (`"primary"`, `""`, or a device name) to the effective device.
///
/// An unknown device falls back to the primary — the same rule the host applies when folding the
/// window back. The two decisions must coincide, otherwise a dock folded onto the primary monitor
/// would filter on an absent monitor and display nothing anymore.
pub fn resolve(target: &str) -> String {
    loof_monitor::resolve(target)
}

/// The work area (`[left, top, right, bottom]`, physical pixels of the virtual desktop) and the scale
/// (1.0 at 96 dpi) of the monitor the pointer is on, or `None` when the pointer cannot be read. The
/// keyboard Launcher opens on that monitor, which is where a Carve called from it is born.
pub fn pointer_work_area() -> Option<([i32; 4], f32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITORINFO, MonitorFromPoint};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT::default();
    // SAFETY: writes the pointer position into a local.
    unsafe { GetCursorPos(&mut point) }.ok()?;
    // SAFETY: plain queries on a monitor handle; a stale one fails without effect.
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dpi_x, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let work = info.rcWork;
        Some((
            [work.left, work.top, work.right, work.bottom],
            dpi_x as f32 / 96.,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a machine with a monitor, `primary_device()` must appear in the list and be primary
    /// there. Without a monitor (headless CI), everything is empty — and nothing panics.
    #[test]
    fn primary_is_consistent_with_the_enumeration() {
        let all = list();
        let primary = primary_device();
        if all.is_empty() {
            assert!(primary.is_empty());
            return;
        }
        assert!(all.iter().any(|(d, p)| *p && *d == primary));
    }

    /// `"primary"` (whatever the case) and the empty string designate the primary monitor.
    #[test]
    fn primary_aliases_resolve_to_the_primary_device() {
        let primary = primary_device();
        assert_eq!(resolve("primary"), primary);
        assert_eq!(resolve("PRIMARY"), primary);
        assert_eq!(resolve("  "), primary);
        assert_eq!(resolve(""), primary);
    }

    /// An unknown monitor (unplugged, misspelled) never returns an unknown string: it folds back
    /// onto the primary, exactly like the surface's window.
    #[test]
    fn an_unknown_device_falls_back_to_primary() {
        assert_eq!(resolve("\\\\.\\DISPLAY_ABSENT_42"), primary_device());
    }

    /// A real device resolves to itself, case-insensitively.
    #[test]
    fn a_known_device_resolves_to_itself() {
        let Some((device, _)) = list().into_iter().next() else {
            return; // CI headless
        };
        assert_eq!(resolve(&device), device);
        assert_eq!(resolve(&device.to_lowercase()), device);
    }

    /// **Probe** (not a test): what one resolution of a target costs. The window list pays one per
    /// Dock and per published change.
    /// `cargo test -p loof-winsys -- --ignored --nocapture resolve_cost`
    #[test]
    #[ignore = "probe: depends on the hardware, run by hand"]
    fn resolve_cost() {
        let rounds = 20;
        let start = std::time::Instant::now();
        for _ in 0..rounds {
            let _ = resolve("primary");
        }
        println!("one resolution: {:?}", start.elapsed() / rounds);
    }

    /// **Probe** (not a test): prints the machine's monitors, as they would be written in
    /// `monitor = '...'`. `cargo test -p loof-winsys -- --ignored --nocapture display_devices`
    #[test]
    #[ignore = "probe: depends on the hardware, run by hand"]
    fn display_devices() {
        println!("primary monitor: {}", primary_device());
        for (device, primary) in list() {
            println!("  {device}{}", if primary { "   [primary]" } else { "" });
        }
    }
}
