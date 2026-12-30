//! Shared monitor discovery and stable physical targeting for the core and UI host.
//!
//! GDI names (`\\.\DISPLAYn`) describe the current display topology, not a physical monitor. This
//! crate links each active GDI monitor to its SetupAPI interface, reads and validates its EDID, and
//! exposes a human-readable `edid:<manufacturer>:<product>:<serial>` target and the
//! physical-pixel rectangle used by the Settings topology projection.

use std::collections::HashMap;
use std::fmt::Write as _;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DICS_FLAG_GLOBAL, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, DIREG_DEV, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, SetupDiOpenDevRegKey,
};
use windows::Win32::Devices::Display::GUID_DEVINTERFACE_MONITOR;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITORINFOEXW,
};
use windows::Win32::System::Registry::{
    HKEY, KEY_READ, RRF_RT_REG_BINARY, RegCloseKey, RegGetValueW,
};
use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
use windows::core::{BOOL, PCWSTR, w};

const MONITORINFOF_PRIMARY: u32 = 1;
const EDID_HEADER: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
const EDID_BASE_BLOCK_LEN: usize = 128;

/// An active desktop monitor and both of its targeting identities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// Current GDI topology name (`\\.\DISPLAYn`).
    pub device: String,
    pub primary: bool,
    /// Stable target from the validated EDID, when the monitor exposes a usable serial number.
    pub physical_id: Option<String>,
    /// EDID display name, intended only for diagnostics.
    pub friendly_name: Option<String>,
    /// Physical-pixel rectangle in the Windows virtual desktop coordinate space.
    pub bounds: MonitorBounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EdidIdentity {
    physical_id: String,
    friendly_name: Option<String>,
}

/// Returns active desktop monitors with the primary monitor first.
pub fn list() -> Vec<Monitor> {
    let identities = setupapi_edids();
    let mut monitors = gdi_monitors();
    for monitor in &mut monitors {
        let Some(path) = monitor_interface_path(&monitor.device) else {
            continue;
        };
        let Some(identity) = identities.get(&path.to_ascii_lowercase()) else {
            continue;
        };
        monitor.physical_id = Some(identity.physical_id.clone());
        monitor.friendly_name = identity.friendly_name.clone();
    }
    monitors.sort_by_key(|monitor| !monitor.primary);
    monitors
}

/// Current GDI device name of the primary monitor, or an empty string in a headless session.
pub fn primary_device() -> String {
    list()
        .into_iter()
        .find(|monitor| monitor.primary)
        .map(|monitor| monitor.device)
        .unwrap_or_default()
}

/// Resolves `primary`, an EDID target, or a legacy GDI name to the current GDI device.
/// Unknown and disconnected targets fall back to the primary monitor.
pub fn resolve(target: &str) -> String {
    resolve_from(&list(), target)
}

/// Whether a configured target is currently present. `primary` is always considered present so a
/// headless startup does not emit a misleading missing-monitor warning.
pub fn is_present(target: &str) -> bool {
    let target = target.trim();
    if target.is_empty() || target.eq_ignore_ascii_case("primary") {
        return true;
    }
    list().iter().any(|monitor| matches_target(monitor, target))
}

fn resolve_from(monitors: &[Monitor], target: &str) -> String {
    let target = target.trim();
    let primary = monitors
        .iter()
        .find(|monitor| monitor.primary)
        .or_else(|| monitors.first());
    if target.is_empty() || target.eq_ignore_ascii_case("primary") {
        return primary
            .map(|monitor| monitor.device.clone())
            .unwrap_or_default();
    }
    monitors
        .iter()
        .find(|monitor| matches_target(monitor, target))
        .or(primary)
        .map(|monitor| monitor.device.clone())
        .unwrap_or_default()
}

fn matches_target(monitor: &Monitor, target: &str) -> bool {
    monitor.device.eq_ignore_ascii_case(target)
        || monitor
            .physical_id
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case(target))
}

fn gdi_monitors() -> Vec<Monitor> {
    unsafe extern "system" fn callback(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let monitors = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmon, &mut info.monitorInfo) }.as_bool() {
            monitors.push(Monitor {
                device: wide_to_string(&info.szDevice),
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                physical_id: None,
                friendly_name: None,
                bounds: MonitorBounds {
                    x: info.monitorInfo.rcMonitor.left,
                    y: info.monitorInfo.rcMonitor.top,
                    width: info.monitorInfo.rcMonitor.right - info.monitorInfo.rcMonitor.left,
                    height: info.monitorInfo.rcMonitor.bottom - info.monitorInfo.rcMonitor.top,
                },
            });
        }
        BOOL(1)
    }

    let mut monitors = Vec::new();
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut monitors as *mut _ as isize),
        )
    };
    monitors
}

/// Uses the documented GDI -> SetupAPI bridge exposed by `EDD_GET_DEVICE_INTERFACE_NAME`.
fn monitor_interface_path(gdi_device: &str) -> Option<String> {
    let device = to_wide(gdi_device);
    let mut index = 0;
    loop {
        let mut monitor = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if !unsafe {
            EnumDisplayDevicesW(
                PCWSTR(device.as_ptr()),
                index,
                &mut monitor,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
        }
        .as_bool()
        {
            return None;
        }
        let path = wide_to_string(&monitor.DeviceID);
        if !path.is_empty() {
            return Some(path);
        }
        index += 1;
    }
}

struct DeviceInfoSet(HDEVINFO);

impl Drop for DeviceInfoSet {
    fn drop(&mut self) {
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

struct RegistryKey(HKEY);

impl Drop for RegistryKey {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Enumerates present monitor interfaces once and indexes valid EDIDs by interface path.
fn setupapi_edids() -> HashMap<String, EdidIdentity> {
    let Ok(raw_set) = (unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVINTERFACE_MONITOR),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    }) else {
        return HashMap::new();
    };
    let set = DeviceInfoSet(raw_set);
    let mut found = HashMap::new();
    let mut index = 0;

    loop {
        let mut interface = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        if unsafe {
            SetupDiEnumDeviceInterfaces(
                set.0,
                None,
                &GUID_DEVINTERFACE_MONITOR,
                index,
                &mut interface,
            )
        }
        .is_err()
        {
            break;
        }
        index += 1;

        let mut required = 0u32;
        let _ = unsafe {
            SetupDiGetDeviceInterfaceDetailW(set.0, &interface, None, 0, Some(&mut required), None)
        };
        if required < std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 {
            continue;
        }

        // A Vec<usize> provides sufficient alignment for the variable-length SetupAPI structure.
        let words = (required as usize).div_ceil(std::mem::size_of::<usize>());
        let mut storage = vec![0usize; words];
        let detail = storage
            .as_mut_ptr()
            .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        let mut devinfo = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        unsafe {
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        }
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &interface,
                Some(detail),
                required,
                None,
                Some(&mut devinfo),
            )
        }
        .is_err()
        {
            continue;
        }

        let path = unsafe {
            let start = std::ptr::addr_of!((*detail).DevicePath).cast::<u16>();
            let offset = start.cast::<u8>().offset_from(detail.cast::<u8>()) as usize;
            wide_ptr_to_string(start, (required as usize - offset) / 2)
        };
        let Some(edid) = read_edid(set.0, &devinfo) else {
            continue;
        };
        let Some(identity) = parse_edid(&edid) else {
            continue;
        };
        found.insert(path.to_ascii_lowercase(), identity);
    }

    found
}

fn read_edid(set: HDEVINFO, devinfo: &SP_DEVINFO_DATA) -> Option<Vec<u8>> {
    let raw_key =
        unsafe { SetupDiOpenDevRegKey(set, devinfo, DICS_FLAG_GLOBAL.0, 0, DIREG_DEV, KEY_READ.0) }
            .ok()?;
    let key = RegistryKey(raw_key);
    let mut size = 0u32;
    if unsafe {
        RegGetValueW(
            key.0,
            PCWSTR::null(),
            w!("EDID"),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
    }
    .is_err()
        || size < EDID_BASE_BLOCK_LEN as u32
        || size > 64 * 1024
    {
        return None;
    }
    let mut bytes = vec![0u8; size as usize];
    if unsafe {
        RegGetValueW(
            key.0,
            PCWSTR::null(),
            w!("EDID"),
            RRF_RT_REG_BINARY,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .is_err()
    {
        return None;
    }
    bytes.truncate(size as usize);
    Some(bytes)
}

fn parse_edid(edid: &[u8]) -> Option<EdidIdentity> {
    let block = edid.get(..EDID_BASE_BLOCK_LEN)?;
    if block[..8] != EDID_HEADER || block.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0
    {
        return None;
    }

    let manufacturer = manufacturer_code(u16::from_be_bytes([block[8], block[9]]))?;
    let product = u16::from_le_bytes([block[10], block[11]]);
    let text_serial =
        descriptor_text(block, 0xff).filter(|serial| serial.bytes().any(|b| b != b'0'));
    let numeric_serial = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
    let serial = text_serial.or_else(|| {
        (numeric_serial != 0 && numeric_serial != u32::MAX).then(|| format!("{numeric_serial:08X}"))
    })?;
    let serial = encode_component(serial.as_bytes());
    if serial.is_empty() {
        return None;
    }

    Some(EdidIdentity {
        physical_id: format!("edid:{manufacturer}:{product:04X}:{serial}"),
        friendly_name: descriptor_text(block, 0xfc),
    })
}

fn manufacturer_code(raw: u16) -> Option<String> {
    if raw & 0x8000 != 0 {
        return None;
    }
    let values = [(raw >> 10) & 0x1f, (raw >> 5) & 0x1f, raw & 0x1f];
    if values.iter().any(|value| !(1..=26).contains(value)) {
        return None;
    }
    Some(
        values
            .into_iter()
            .map(|value| char::from(b'A' + value as u8 - 1))
            .collect(),
    )
}

fn descriptor_text(block: &[u8], tag: u8) -> Option<String> {
    block[54..126]
        .chunks_exact(18)
        .find(|descriptor| descriptor[..5] == [0, 0, 0, tag, 0])
        .and_then(|descriptor| {
            let text = descriptor[5..18]
                .iter()
                .copied()
                .take_while(|byte| *byte != 0 && *byte != b'\n' && *byte != b'\r')
                .collect::<Vec<_>>();
            let text = String::from_utf8_lossy(&text).trim().to_string();
            (!text.is_empty()).then_some(text)
        })
}

fn encode_component(bytes: &[u8]) -> String {
    let mut encoded = String::new();
    for byte in bytes {
        let byte = byte.to_ascii_uppercase();
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

unsafe fn wide_ptr_to_string(ptr: *const u16, capacity: usize) -> String {
    let slice = unsafe { std::slice::from_raw_parts(ptr, capacity) };
    wide_to_string(slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(manufacturer: u16, product: u16, serial: &[u8], name: &[u8]) -> Vec<u8> {
        let mut edid = vec![0u8; EDID_BASE_BLOCK_LEN];
        edid[..8].copy_from_slice(&EDID_HEADER);
        edid[8..10].copy_from_slice(&manufacturer.to_be_bytes());
        edid[10..12].copy_from_slice(&product.to_le_bytes());
        descriptor(&mut edid[54..72], 0xff, serial);
        descriptor(&mut edid[72..90], 0xfc, name);
        edid[127] = 0u8.wrapping_sub(edid[..127].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)));
        edid
    }

    fn descriptor(out: &mut [u8], tag: u8, text: &[u8]) {
        out[..5].copy_from_slice(&[0, 0, 0, tag, 0]);
        out[5..].fill(b' ');
        let len = text.len().min(13);
        out[5..5 + len].copy_from_slice(&text[..len]);
    }

    #[test]
    fn parses_and_normalizes_a_text_serial() {
        // LEN = 12, 5, 14 packed into the E-EDID manufacturer field.
        let edid = fixture(0x30ae, 0x68c7, b"utp03b6c\n", b"R27qe Gen2\n");
        let identity = parse_edid(&edid).expect("valid identity");
        assert_eq!(identity.physical_id, "edid:LEN:68C7:UTP03B6C");
        assert_eq!(identity.friendly_name.as_deref(), Some("R27qe Gen2"));
    }

    #[test]
    fn encodes_serial_delimiters_without_ambiguity() {
        let edid = fixture(0x222b, 0x2721, b"A:B 1", b"G2721P");
        let identity = parse_edid(&edid).expect("valid identity");
        assert!(identity.physical_id.ends_with(":A%3AB%201"));
    }

    #[test]
    fn rejects_corrupt_or_unidentified_edids() {
        let mut corrupt = fixture(0x30ae, 0x68c7, b"SERIAL", b"R27qe Gen2");
        corrupt[20] ^= 1;
        assert_eq!(parse_edid(&corrupt), None);

        let missing_serial = fixture(0x30ae, 0x68c7, b"0000000000000", b"R27qe Gen2");
        assert_eq!(parse_edid(&missing_serial), None);
    }

    #[test]
    fn resolves_physical_and_legacy_targets_with_the_same_fallback() {
        let monitors = vec![
            Monitor {
                device: r"\\.\DISPLAY9".into(),
                primary: true,
                physical_id: Some("edid:LEN:68C7:UTP03B6C".into()),
                friendly_name: Some("R27qe Gen2".into()),
                bounds: MonitorBounds {
                    x: 0,
                    y: 0,
                    width: 2560,
                    height: 1440,
                },
            },
            Monitor {
                device: r"\\.\DISPLAY8".into(),
                primary: false,
                physical_id: Some("edid:LEN:68C7:UTP03B7C".into()),
                friendly_name: Some("R27qe Gen2".into()),
                bounds: MonitorBounds {
                    x: -1920,
                    y: 240,
                    width: 1920,
                    height: 1080,
                },
            },
        ];
        assert_eq!(resolve_from(&monitors, "primary"), r"\\.\DISPLAY9");
        assert_eq!(
            resolve_from(&monitors, "EDID:len:68c7:utp03b7c"),
            r"\\.\DISPLAY8"
        );
        assert_eq!(resolve_from(&monitors, r"\\.\DISPLAY8"), r"\\.\DISPLAY8");
        assert_eq!(
            resolve_from(&monitors, "edid:ABSENT:0000:X"),
            r"\\.\DISPLAY9"
        );
    }

    /// Hardware probe: prints copyable physical targets for the current machine.
    #[test]
    #[ignore = "probe: depends on connected physical monitors"]
    fn display_identities() {
        for monitor in list() {
            println!(
                "{}{}  {}x{}@{},{}  {}  {}",
                monitor.device,
                if monitor.primary { " [primary]" } else { "" },
                monitor.bounds.width,
                monitor.bounds.height,
                monitor.bounds.x,
                monitor.bounds.y,
                monitor.physical_id.as_deref().unwrap_or("EDID unavailable"),
                monitor.friendly_name.as_deref().unwrap_or("")
            );
        }
    }
}
