//! The `bluetooth` topic: the state of the Bluetooth radio and the devices paired with this
//! computer, with whether each one is connected and the battery it reports.
//!
//! Every field has a default, so a host and a core of different versions still understand each
//! other: a missing field is empty, an unknown one is ignored. The list is short (the devices a
//! person paired), so the topic carries it whole and the Flyout reads no detail of its own.
//!
//! Its commands are [`SET_POWER`] with `{ "on": bool }` and [`OPEN_SETTINGS`]: Windows has no public
//! way to connect or disconnect a device, so the Flyout leads to Bluetooth & devices instead.

use serde::{Deserialize, Serialize};

/// Topic the core publishes [`BluetoothStatus`] on.
pub const TOPIC: &str = "bluetooth";

/// The command that switches the radio.
pub const SET_POWER: &str = "module.bluetooth.set_power";
/// The command that opens the Windows Bluetooth & devices settings.
pub const OPEN_SETTINGS: &str = "module.bluetooth.open_settings";

/// Battery at or below which the chip warns, in percent.
pub const LOW_BATTERY: u8 = 20;

/// What the radio is doing, as Windows states it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    On,
    /// Switched off by something the person cannot undo from here (a hardware switch, a policy):
    /// the Flyout's switch is shown off and does nothing.
    Disabled,
    /// Off, or a state this version does not know.
    #[default]
    #[serde(other)]
    Off,
}

/// What a device is, for its icon: from its class of device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Headphones,
    Mouse,
    Keyboard,
    Phone,
    Computer,
    #[default]
    #[serde(other)]
    Other,
}

/// One device paired with this computer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BluetoothDevice {
    /// The device's address (`2c:be:ee:42:26:42`), which identifies it whichever local adapter
    /// it was paired through.
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub connected: bool,
    /// The battery in percent, when the device is connected and reports one.
    pub battery: Option<u8>,
}

/// Payload of [`TOPIC`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BluetoothStatus {
    /// This computer has a Bluetooth radio. Without one the Module draws nothing.
    pub present: bool,
    pub power: Power,
    /// Paired devices: the connected ones first, then by name.
    pub devices: Vec<BluetoothDevice>,
}

impl BluetoothStatus {
    /// Reads a payload; `None` for anything that is not an object.
    pub fn from_payload(payload: &serde_json::Value) -> Option<Self> {
        serde_json::from_value(payload.clone()).ok()
    }

    pub fn is_on(&self) -> bool {
        self.power == Power::On
    }

    /// At least one device is connected (always false while the radio is off).
    pub fn any_connected(&self) -> bool {
        self.is_on() && self.devices.iter().any(|device| device.connected)
    }

    /// The lowest battery among the connected devices that report one: what the chip shows.
    pub fn lowest_battery(&self) -> Option<u8> {
        if !self.is_on() {
            return None;
        }
        self.devices
            .iter()
            .filter(|device| device.connected)
            .filter_map(|device| device.battery)
            .min()
    }
}

/// Whether `battery` is low enough for the chip to warn.
pub fn is_low(battery: u8) -> bool {
    battery <= LOW_BATTERY
}

/// The `{ "on": bool }` of `module.bluetooth.set_power`; `None` for anything else.
pub fn power_params(params: &serde_json::Value) -> Option<bool> {
    params.get("on").and_then(serde_json::Value::as_bool)
}

/// The kind of a device from the major and minor of its class of device (Bluetooth Assigned
/// Numbers: the major class, and the 6-bit minor class of the major's own table), and the
/// categories Windows gives it as a hint.
pub fn kind_of(major: Option<u16>, minor: Option<u16>, categories: &[String]) -> DeviceKind {
    match major {
        Some(1) => return DeviceKind::Computer,
        Some(2) => return DeviceKind::Phone,
        // Audio and video: headsets, hands-free, headphones, speakers.
        Some(4) => return DeviceKind::Headphones,
        // Peripheral: the two high bits of the minor class tell the pointing devices (`10`) from
        // the keyboards (`01`) and the combined ones (`11`, a keyboard with a trackpad).
        Some(5) => {
            return match minor.map(|minor| minor & 0x30) {
                Some(0x20) => DeviceKind::Mouse,
                Some(0x10 | 0x30) => DeviceKind::Keyboard,
                _ => DeviceKind::Other,
            };
        }
        _ => {}
    }
    let has = |prefix: &str| {
        categories
            .iter()
            .any(|category| category.starts_with(prefix))
    };
    if has("Audio") || has("Communication.Headset") {
        DeviceKind::Headphones
    } else if has("Input.Mouse") {
        DeviceKind::Mouse
    } else if has("Input.Keyboard") {
        DeviceKind::Keyboard
    } else if has("Communication.Phone") {
        DeviceKind::Phone
    } else {
        DeviceKind::Other
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn device(connected: bool, battery: Option<u8>) -> BluetoothDevice {
        BluetoothDevice {
            connected,
            battery,
            ..BluetoothDevice::default()
        }
    }

    #[test]
    fn a_payload_reads_with_defaults_from_an_older_or_newer_peer() {
        let status = BluetoothStatus::from_payload(&json!({
            "present": true,
            "power": "on",
            "devices": [{ "name": "Buds", "kind": "gadget", "future": 1 }],
            "later": true
        }))
        .unwrap();
        assert!(status.present && status.is_on());
        assert_eq!(status.devices[0].kind, DeviceKind::Other);
        assert!(!status.devices[0].connected);
        assert_eq!(status.devices[0].battery, None);
        assert_eq!(BluetoothStatus::from_payload(&json!(3)), None);
        // An unknown power reads as off.
        let status = BluetoothStatus::from_payload(&json!({ "power": "ajar" })).unwrap();
        assert_eq!(status.power, Power::Off);
    }

    #[test]
    fn the_chip_shows_the_lowest_battery_of_the_connected_devices() {
        let status = BluetoothStatus {
            present: true,
            power: Power::On,
            devices: vec![
                device(true, Some(82)),
                device(true, Some(64)),
                device(true, None),
                // A device that is not connected reports nothing worth showing.
                device(false, Some(5)),
            ],
        };
        assert!(status.any_connected());
        assert_eq!(status.lowest_battery(), Some(64));
        let none = BluetoothStatus {
            devices: vec![device(true, None)],
            ..status.clone()
        };
        assert!(none.any_connected());
        assert_eq!(none.lowest_battery(), None);
    }

    #[test]
    fn nothing_is_connected_while_the_radio_is_off() {
        let status = BluetoothStatus {
            present: true,
            power: Power::Off,
            devices: vec![device(true, Some(40))],
        };
        assert!(!status.any_connected());
        assert_eq!(status.lowest_battery(), None);
    }

    #[test]
    fn a_battery_is_low_from_twenty_percent_down() {
        assert!(is_low(20));
        assert!(is_low(0));
        assert!(!is_low(21));
    }

    #[test]
    fn the_commands_are_in_the_namespace_of_the_module() {
        use crate::module_detail::DetailModule;
        for (method, name) in [(SET_POWER, "set_power"), (OPEN_SETTINGS, "open_settings")] {
            assert_eq!(
                crate::bar_modules::parse_module_command(method),
                Some((DetailModule::Bluetooth, name))
            );
        }
    }

    #[test]
    fn the_power_command_takes_a_boolean() {
        assert_eq!(power_params(&json!({ "on": true })), Some(true));
        assert_eq!(power_params(&json!({ "on": false })), Some(false));
        for bad in [
            json!({}),
            json!({ "on": "yes" }),
            json!({ "on": 1 }),
            json!(null),
        ] {
            assert_eq!(power_params(&bad), None, "{bad}");
        }
    }

    #[test]
    fn a_device_is_known_by_its_class_then_by_its_categories() {
        let none: [String; 0] = [];
        assert_eq!(kind_of(Some(4), Some(1), &none), DeviceKind::Headphones);
        assert_eq!(kind_of(Some(2), Some(3), &none), DeviceKind::Phone);
        assert_eq!(kind_of(Some(1), None, &none), DeviceKind::Computer);
        assert_eq!(kind_of(Some(5), Some(0x10), &none), DeviceKind::Keyboard);
        assert_eq!(kind_of(Some(5), Some(0x20), &none), DeviceKind::Mouse);
        assert_eq!(kind_of(Some(5), Some(0x30), &none), DeviceKind::Keyboard);
        assert_eq!(kind_of(Some(5), Some(0x00), &none), DeviceKind::Other);
        assert_eq!(kind_of(None, None, &none), DeviceKind::Other);
        let headset = ["Communication.Headset.Bluetooth".to_owned()];
        assert_eq!(kind_of(None, None, &headset), DeviceKind::Headphones);
        // The class wins over the categories.
        assert_eq!(kind_of(Some(2), None, &headset), DeviceKind::Phone);
        // A class of another kind does not take the hint either.
        assert_eq!(kind_of(Some(7), None, &headset), DeviceKind::Headphones);
    }
}
