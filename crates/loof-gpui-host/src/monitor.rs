//! Target screen of a surface, resolved by `loof-monitor`: `"primary"`, a GDI device
//! name (`\\.\DISPLAYn`) or a stable EDID identity; absent target → main screen.
//! GPUI numbers its screens in the order of `EnumDisplayMonitors`: the index of the device in that
//! enumeration is therefore its `DisplayId`.

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::core::BOOL;

/// What the resolution knows about a screen: GDI device, EDID identity, primary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub device: String,
    pub physical_id: Option<String>,
    pub primary: bool,
}

/// GDI device targeted by `target` among `monitors`, or `None` if the target is absent.
pub fn device_for<'a>(target: &str, monitors: &'a [Candidate]) -> Option<&'a str> {
    let target = target.trim();
    let found = if target.is_empty() || target.eq_ignore_ascii_case("primary") {
        monitors.iter().find(|monitor| monitor.primary)
    } else {
        monitors.iter().find(|monitor| {
            monitor.device.eq_ignore_ascii_case(target)
                || monitor
                    .physical_id
                    .as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case(target))
        })
    };
    found.map(|monitor| monitor.device.as_str())
}

/// GDI devices in the order of `EnumDisplayMonitors`, that of GPUI's `DisplayId`s.
fn gdi_order() -> Vec<String> {
    unsafe extern "system" fn callback(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // SAFETY: `data` is the `Vec` passed by `gdi_order`, alive during the enumeration.
        let list = unsafe { &mut *(data.0 as *mut Vec<String>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: local extended structure, `cbSize` set to its size.
        let device = if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
            let end = info
                .szDevice
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(info.szDevice.len());
            String::from_utf16_lossy(&info.szDevice[..end])
        } else {
            String::new()
        };
        // Always one entry per screen: the index must stay GPUI's.
        list.push(device);
        BOOL(1)
    }
    let mut list = Vec::new();
    // SAFETY: the callback only touches `list`, which outlives the synchronous call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut list as *mut _ as isize),
        )
    };
    list
}

/// Resolved screen: GPUI index (`DisplayId`) and physical rectangle in the virtual desktop.
pub struct Target {
    pub index: Option<u32>,
    pub bounds: loof_monitor::MonitorBounds,
}

/// Every connected screen with what identifies it and its place in GPUI's numbering, from one
/// enumeration (the primary first).
pub fn screens() -> Vec<(Candidate, Target)> {
    let order = gdi_order();
    loof_monitor::list()
        .into_iter()
        .map(|monitor| {
            let index = order
                .iter()
                .position(|name| name.eq_ignore_ascii_case(&monitor.device))
                .map(|index| index as u32);
            (
                Candidate {
                    device: monitor.device,
                    physical_id: monitor.physical_id,
                    primary: monitor.primary,
                },
                Target {
                    index,
                    bounds: monitor.bounds,
                },
            )
        })
        .collect()
}

/// Targeted screen if it is connected, without fallback.
pub fn find(target: &str) -> Option<Target> {
    let list = loof_monitor::list();
    let monitors: Vec<Candidate> = list
        .iter()
        .map(|monitor| Candidate {
            device: monitor.device.clone(),
            physical_id: monitor.physical_id.clone(),
            primary: monitor.primary,
        })
        .collect();
    let device = device_for(target, &monitors)?;
    let bounds = list.iter().find(|monitor| monitor.device == device)?.bounds;
    let index = gdi_order()
        .iter()
        .position(|name| name.eq_ignore_ascii_case(device))
        .map(|index| index as u32);
    Some(Target { index, bounds })
}

/// Targeted screen, or the main screen if the target is absent; `None` without any screen.
pub fn resolve(target: &str) -> Option<Target> {
    let list = loof_monitor::list();
    let monitors: Vec<Candidate> = list
        .iter()
        .map(|monitor| Candidate {
            device: monitor.device.clone(),
            physical_id: monitor.physical_id.clone(),
            primary: monitor.primary,
        })
        .collect();
    let device = device_for(target, &monitors).or_else(|| {
        eprintln!(
            "[loof-gpui-host] monitor \"{target}\" not found → falling back to the primary; monitors: {}",
            monitors
                .iter()
                .map(|monitor| monitor.device.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        device_for("primary", &monitors)
    })?;
    let bounds = list.iter().find(|monitor| monitor.device == device)?.bounds;
    let index = gdi_order()
        .iter()
        .position(|name| name.eq_ignore_ascii_case(device))
        .map(|index| index as u32);
    Some(Target { index, bounds })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitors() -> Vec<Candidate> {
        vec![
            Candidate {
                device: r"\\.\DISPLAY1".into(),
                physical_id: Some("edid:DEL-A1B2-1234".into()),
                primary: true,
            },
            Candidate {
                device: r"\\.\DISPLAY2".into(),
                physical_id: None,
                primary: false,
            },
            Candidate {
                device: r"\\.\DISPLAY3".into(),
                physical_id: Some("edid:SAM-0F0F-99".into()),
                primary: false,
            },
        ]
    }

    #[test]
    fn primary_device_or_edid_identity_resolve_to_a_device() {
        let monitors = monitors();
        assert_eq!(device_for("primary", &monitors), Some(r"\\.\DISPLAY1"));
        assert_eq!(device_for(" Primary ", &monitors), Some(r"\\.\DISPLAY1"));
        assert_eq!(device_for("", &monitors), Some(r"\\.\DISPLAY1"));
        assert_eq!(
            device_for(r"\\.\display2", &monitors),
            Some(r"\\.\DISPLAY2")
        );
        assert_eq!(
            device_for("EDID:sam-0f0f-99", &monitors),
            Some(r"\\.\DISPLAY3")
        );
    }

    #[test]
    fn missing_target_falls_back_to_none() {
        assert_eq!(device_for(r"\\.\DISPLAY9", &monitors()), None);
        assert_eq!(device_for("primary", &[]), None);
    }
}
