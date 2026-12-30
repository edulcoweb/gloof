//! The screens of the desktop and the DDC/CI of the external ones (`dxva2.dll`, the monitor
//! configuration API): `GetPhysicalMonitorsFromHMONITOR` turns a screen into the physical
//! monitors behind it, `GetMonitorBrightness` and `SetMonitorBrightness` talk to the first of
//! them over the display cable. The talk is slow (50 to 100 ms a call, more for a monitor that is
//! waking up) and a monitor answers one call at a time: every call on a screen takes its lock.
//!
//! A screen is named by its GDI device (`\\.\DISPLAY2`), which is what a surface's `monitor`
//! target resolves to. A handle to a screen (`HMONITOR`) is looked up by that name at every call,
//! because it does not survive a change of the layout.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, PHYSICAL_MONITOR, SetMonitorBrightness,
};
use windows::Win32::Foundation::{HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
use windows::core::{BOOL, PCWSTR};

use super::model::{Bounds, Screen, monitor_key, percent_of, raw_of};
use super::{Backend, Route, wmi};

const PRIMARY: u32 = 1;

/// A screen as `EnumDisplayMonitors` lists it.
struct Monitor {
    device: String,
    handle: HMONITOR,
    /// Left, top, width, height.
    bounds: Bounds,
    primary: bool,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn string(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// The screens of the desktop, the primary one first (the order of `loof_monitor::list`).
fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Vec` `monitors` passes, alive during the enumeration.
        let list = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: a local structure whose `cbSize` is its size.
        if unsafe { GetMonitorInfoW(handle, &mut info.monitorInfo) }.as_bool() {
            let area = info.monitorInfo.rcMonitor;
            list.push(Monitor {
                device: string(&info.szDevice),
                handle,
                bounds: (
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                ),
                primary: info.monitorInfo.dwFlags & PRIMARY != 0,
            });
        }
        BOOL(1)
    }
    let mut list: Vec<Monitor> = Vec::new();
    // SAFETY: the callback only touches `list`, which outlives the synchronous call.
    let _ = unsafe {
        EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut list as *mut _ as isize))
    };
    list.sort_by_key(|monitor| !monitor.primary);
    list
}

/// The device interface of the monitor behind a screen (`\\?\DISPLAY#BOE0A3F#4&...#{guid}`): the
/// name the device tree knows it by, which WMI's instance names are made of.
fn interface_of(device: &str) -> Option<String> {
    let device = wide(device);
    for index in 0.. {
        let mut monitor = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: a local structure whose `cb` is its size, and a NUL-ended device name.
        let found = unsafe {
            EnumDisplayDevicesW(
                PCWSTR(device.as_ptr()),
                index,
                &mut monitor,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
        }
        .as_bool();
        if !found {
            return None;
        }
        let path = string(&monitor.DeviceID);
        if !path.is_empty() {
            return Some(path);
        }
    }
    None
}

/// The devices and rectangles of the desktop: cheap, and enough to see that the layout changed.
pub(super) fn layout() -> Vec<(String, Bounds)> {
    monitors()
        .into_iter()
        .map(|monitor| (monitor.device, monitor.bounds))
        .collect()
}

/// The screens with their identities (the EDID is read for each: not for a poll).
pub(super) fn screens() -> Vec<Screen> {
    let identities = loof_monitor::list();
    monitors()
        .into_iter()
        .map(|monitor| {
            let identity = identities
                .iter()
                .find(|identity| identity.device.eq_ignore_ascii_case(&monitor.device));
            Screen {
                key: interface_of(&monitor.device)
                    .map(|path| monitor_key(&path))
                    .unwrap_or_default(),
                physical_id: identity.and_then(|identity| identity.physical_id.clone()),
                friendly_name: identity.and_then(|identity| identity.friendly_name.clone()),
                primary: monitor.primary,
                bounds: monitor.bounds,
                device: monitor.device,
            }
        })
        .collect()
}

/// One lock per screen: DDC/CI is a conversation, two at once garble it.
fn lock_of(device: &str) -> Arc<Mutex<()>> {
    static LOCKS: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);
    LOCKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(device.to_ascii_uppercase())
        .or_default()
        .clone()
}

/// What a physical monitor said of its brightness: `(minimum, current, maximum)`.
type Range = (u32, u32, u32);

/// Runs `action` on the first physical monitor behind the screen `device`.
fn with_monitor<T>(
    device: &str,
    action: impl FnOnce(HANDLE) -> Result<T, String>,
) -> Result<T, String> {
    let lock = lock_of(device);
    let _held = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let handle = monitors()
        .into_iter()
        .find(|monitor| monitor.device.eq_ignore_ascii_case(device))
        .ok_or_else(|| format!("brightness: no screen {device}"))?
        .handle;
    let mut count = 0;
    // SAFETY: a live screen handle and an out count.
    unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(handle, &mut count) }
        .map_err(|error| format!("brightness: {device} has no physical monitor ({error})"))?;
    if count == 0 {
        return Err(format!("brightness: {device} has no physical monitor"));
    }
    let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
    // SAFETY: the array has the size the system asked for.
    unsafe { GetPhysicalMonitorsFromHMONITOR(handle, &mut monitors) }
        .map_err(|error| format!("brightness: {device} has no physical monitor ({error})"))?;
    let outcome = action(monitors[0].hPhysicalMonitor);
    // SAFETY: the handles are those just obtained and are not used again.
    let _ = unsafe { DestroyPhysicalMonitors(&monitors) };
    outcome
}

/// The range and the level of the screen's monitor over DDC/CI.
pub(super) fn read_range(device: &str) -> Result<Range, String> {
    with_monitor(device, |monitor| {
        let (mut min, mut current, mut max) = (0, 0, 0);
        // SAFETY: a live physical monitor handle and three out values.
        let answered = unsafe { GetMonitorBrightness(monitor, &mut min, &mut current, &mut max) };
        if answered == 0 {
            Err(format!("brightness: {device} does not answer DDC/CI"))
        } else {
            Ok((min, current, max))
        }
    })
}

fn read(device: &str) -> Option<u8> {
    let (min, current, max) = read_range(device).ok()?;
    percent_of(min, current, max)
}

fn write(device: &str, percent: u8) -> Result<(), String> {
    with_monitor(device, |monitor| {
        let (mut min, mut current, mut max) = (0, 0, 0);
        // SAFETY: as `read_range`; the monitor is asked its range to write in it.
        if unsafe { GetMonitorBrightness(monitor, &mut min, &mut current, &mut max) } == 0 {
            return Err(format!("brightness: {device} does not answer DDC/CI"));
        }
        // SAFETY: a live physical monitor handle.
        if unsafe { SetMonitorBrightness(monitor, raw_of(percent, min, max)) } == 0 {
            return Err(format!("brightness: {device} refused the new brightness"));
        }
        Ok(())
    })
}

/// The real system: WMI for the panel, DDC/CI for the others.
pub(super) struct System;

impl Backend for System {
    fn layout(&self) -> Vec<(String, Bounds)> {
        layout()
    }

    fn screens(&self) -> Vec<Screen> {
        screens()
    }

    fn panels(&self) -> Result<Vec<(String, u8)>, String> {
        wmi::panels()
    }

    fn read_external(&self, device: &str) -> Option<u8> {
        read(device)
    }

    fn write(&self, route: Route<'_>, percent: u8) -> Result<(), String> {
        match route {
            Route::Panel(instance) => wmi::set_level(instance, percent),
            Route::External(device) => write(device, percent),
        }
    }
}
