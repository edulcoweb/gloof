//! What the Bluetooth Module knows of the paired devices, without a line of Windows: the properties
//! a watcher reports are turned into [`Props`] at the boundary ([`super::winrt`]), and the table
//! here merges them, whatever their order, into the devices of the `bluetooth` topic. Pure, and
//! tested as such.

use std::collections::HashMap;

use loof_ipc::bluetooth::{BluetoothDevice, kind_of};

/// The properties asked of an endpoint (`DeviceInformationKind::AssociationEndpoint`).
pub(super) const CONNECTED: &str = "System.Devices.Aep.IsConnected";
pub(super) const PAIRED: &str = "System.Devices.Aep.IsPaired";
pub(super) const CONTAINER: &str = "System.Devices.Aep.ContainerId";
pub(super) const CATEGORY: &str = "System.Devices.Aep.Category";
pub(super) const COD_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
pub(super) const COD_MINOR: &str = "System.Devices.Aep.Bluetooth.Cod.Minor";
pub(super) const ADDRESS: &str = "System.Devices.Aep.DeviceAddress";
/// The battery of a device node of the PnP tree, in percent (`DEVPKEY_Bluetooth_Battery`).
pub(super) const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

/// One property of a device, in the types Windows gives these ones.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Prop {
    Bool(bool),
    U8(u8),
    U16(u16),
    Text(String),
    Texts(Vec<String>),
}

pub(super) type Props = HashMap<String, Prop>;

fn boolean(props: &Props, key: &str) -> Option<bool> {
    match props.get(key) {
        Some(Prop::Bool(value)) => Some(*value),
        _ => None,
    }
}

fn number(props: &Props, key: &str) -> Option<u16> {
    match props.get(key) {
        Some(Prop::U16(value)) => Some(*value),
        Some(Prop::U8(value)) => Some(u16::from(*value)),
        _ => None,
    }
}

fn text<'a>(props: &'a Props, key: &str) -> Option<&'a str> {
    match props.get(key) {
        Some(Prop::Text(value)) if !value.is_empty() => Some(value),
        _ => None,
    }
}

/// The battery a property map carries, in percent: a value above 100 is not one.
pub(super) fn battery_of(props: &Props) -> Option<u8> {
    match props.get(BATTERY) {
        Some(Prop::U8(value)) if *value <= 100 => Some(*value),
        _ => None,
    }
}

/// One endpoint as the watchers last described it. A device paired through two local adapters, or
/// through both radios of a dual-mode device, has several; the table shows it once.
#[derive(Clone, Debug, Default, PartialEq)]
struct Entry {
    name: String,
    connected: bool,
    paired: bool,
    container: Option<String>,
    address: Option<String>,
    major: Option<u16>,
    minor: Option<u16>,
    categories: Vec<String>,
}

impl Entry {
    /// Merges the properties a watcher sent: the ones it left out keep their value, because an
    /// update only carries what changed.
    fn merge(&mut self, props: &Props) {
        if let Some(connected) = boolean(props, CONNECTED) {
            self.connected = connected;
        }
        if let Some(paired) = boolean(props, PAIRED) {
            self.paired = paired;
        }
        if let Some(container) = text(props, CONTAINER) {
            self.container = Some(container.to_owned());
        }
        if let Some(address) = text(props, ADDRESS) {
            self.address = Some(address.to_ascii_lowercase());
        }
        if let Some(major) = number(props, COD_MAJOR) {
            self.major = Some(major);
        }
        if let Some(minor) = number(props, COD_MINOR) {
            self.minor = Some(minor);
        }
        if let Some(Prop::Texts(categories)) = props.get(CATEGORY) {
            self.categories.clone_from(categories);
        }
    }
}

/// The paired devices by endpoint id, and the battery of each device container.
#[derive(Debug, Default)]
pub(super) struct Table {
    entries: HashMap<String, Entry>,
    batteries: HashMap<String, u8>,
}

impl Table {
    pub(super) fn added(&mut self, id: &str, name: &str, props: &Props) {
        let mut entry = Entry {
            // Windows only lists what it paired.
            paired: true,
            ..Entry::default()
        };
        entry.name = name.trim().to_owned();
        entry.merge(props);
        self.entries.insert(id.to_owned(), entry);
    }

    /// An update of an endpoint the table does not know is kept as a new one: the watcher is
    /// the authority on what exists.
    pub(super) fn updated(&mut self, id: &str, props: &Props) {
        let entry = self.entries.entry(id.to_owned()).or_insert_with(|| Entry {
            paired: true,
            ..Entry::default()
        });
        entry.merge(props);
    }

    pub(super) fn removed(&mut self, id: &str) {
        if let Some(entry) = self.entries.remove(id)
            && let Some(container) = entry.container
            && !self
                .entries
                .values()
                .any(|other| other.container.as_deref() == Some(&container))
        {
            self.batteries.remove(&container);
        }
    }

    /// The battery a container's device nodes report; `None` forgets it.
    pub(super) fn set_battery(&mut self, container: &str, battery: Option<u8>) {
        match battery {
            Some(battery) => {
                self.batteries.insert(container.to_owned(), battery);
            }
            None => {
                self.batteries.remove(container);
            }
        }
    }

    /// The containers of the connected devices, each once: the ones whose battery is worth
    /// watching.
    pub(super) fn connected_containers(&self) -> Vec<String> {
        let mut containers: Vec<String> = self
            .entries
            .values()
            .filter(|entry| entry.paired && entry.connected)
            .filter_map(|entry| entry.container.clone())
            .collect();
        containers.sort();
        containers.dedup();
        containers
    }

    /// The devices of the topic: each paired device once, the connected ones first, then by name.
    pub(super) fn devices(&self) -> Vec<BluetoothDevice> {
        let mut merged: Vec<(String, BluetoothDevice)> = Vec::new();
        let mut ids: Vec<&String> = self.entries.keys().collect();
        ids.sort();
        for id in ids {
            let entry = &self.entries[id];
            if !entry.paired {
                continue;
            }
            // The address names the device whichever adapter or radio saw it.
            let key = entry.address.clone().unwrap_or_else(|| id.clone());
            let battery = entry
                .container
                .as_ref()
                .and_then(|container| self.batteries.get(container))
                .copied()
                .filter(|_| entry.connected);
            match merged.iter_mut().find(|(known, _)| *known == key) {
                Some((_, device)) => {
                    device.connected |= entry.connected;
                    device.battery = device.battery.or(battery);
                    if device.name.is_empty() {
                        device.name.clone_from(&entry.name);
                    }
                }
                None => merged.push((
                    key.clone(),
                    BluetoothDevice {
                        id: key,
                        name: entry.name.clone(),
                        kind: kind_of(entry.major, entry.minor, &entry.categories),
                        connected: entry.connected,
                        battery,
                    },
                )),
            }
        }
        let mut devices: Vec<BluetoothDevice> =
            merged.into_iter().map(|(_, device)| device).collect();
        for device in &mut devices {
            if device.name.trim().is_empty() {
                device.name = "Bluetooth device".to_owned();
            }
        }
        devices.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        devices
    }
}

#[cfg(test)]
mod tests {
    use loof_ipc::bluetooth::DeviceKind;

    use super::*;

    fn props(items: &[(&str, Prop)]) -> Props {
        items
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect()
    }

    fn buds(connected: bool) -> Props {
        props(&[
            (CONNECTED, Prop::Bool(connected)),
            (PAIRED, Prop::Bool(true)),
            (CONTAINER, Prop::Text("{eda07ccc}".into())),
            (ADDRESS, Prop::Text("2C:BE:EE:42:26:42".into())),
            (COD_MAJOR, Prop::U16(4)),
            (COD_MINOR, Prop::U16(1)),
        ])
    }

    #[test]
    fn a_device_paired_through_two_adapters_is_listed_once() {
        let mut table = Table::default();
        table.added("Bluetooth#a-2c", "CMF Buds Pro 2", &buds(false));
        table.added("Bluetooth#b-2c", "CMF Buds Pro 2", &buds(false));
        let devices = table.devices();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, "2c:be:ee:42:26:42");
        assert_eq!(devices[0].name, "CMF Buds Pro 2");
        assert_eq!(devices[0].kind, DeviceKind::Headphones);
        assert!(!devices[0].connected);
    }

    #[test]
    fn the_device_is_connected_when_any_of_its_endpoints_is() {
        let mut table = Table::default();
        table.added("a", "Buds", &buds(false));
        table.added("b", "Buds", &buds(false));
        table.updated("b", &props(&[(CONNECTED, Prop::Bool(true))]));
        assert!(table.devices()[0].connected);
        table.updated("b", &props(&[(CONNECTED, Prop::Bool(false))]));
        assert!(!table.devices()[0].connected);
    }

    #[test]
    fn an_update_keeps_what_it_does_not_mention() {
        let mut table = Table::default();
        table.added("a", "Buds", &buds(false));
        table.updated("a", &props(&[(CONNECTED, Prop::Bool(true))]));
        let device = &table.devices()[0];
        assert_eq!(device.kind, DeviceKind::Headphones);
        assert_eq!(device.id, "2c:be:ee:42:26:42");
        assert!(device.connected);
    }

    #[test]
    fn a_battery_belongs_to_a_connected_device_only() {
        let mut table = Table::default();
        table.added("a", "Buds", &buds(true));
        table.set_battery("{eda07ccc}", Some(82));
        assert_eq!(table.devices()[0].battery, Some(82));
        table.updated("a", &props(&[(CONNECTED, Prop::Bool(false))]));
        assert_eq!(table.devices()[0].battery, None);
        table.updated("a", &props(&[(CONNECTED, Prop::Bool(true))]));
        assert_eq!(table.devices()[0].battery, Some(82));
        table.set_battery("{eda07ccc}", None);
        assert_eq!(table.devices()[0].battery, None);
    }

    #[test]
    fn a_removed_device_takes_its_battery_with_it() {
        let mut table = Table::default();
        table.added("a", "Buds", &buds(true));
        table.set_battery("{eda07ccc}", Some(50));
        table.removed("a");
        assert!(table.devices().is_empty());
        table.added("a", "Buds", &buds(true));
        assert_eq!(table.devices()[0].battery, None);
        // Another endpoint of the container keeps it.
        table.added("b", "Buds", &buds(true));
        table.set_battery("{eda07ccc}", Some(50));
        table.removed("a");
        assert_eq!(table.devices()[0].battery, Some(50));
    }

    #[test]
    fn the_connected_come_first_then_by_name() {
        let mut table = Table::default();
        let device = |address: &str, connected: bool| {
            props(&[
                (CONNECTED, Prop::Bool(connected)),
                (ADDRESS, Prop::Text(address.into())),
            ])
        };
        table.added("1", "phone", &device("00:00:00:00:00:01", false));
        table.added("2", "Keyboard", &device("00:00:00:00:00:02", false));
        table.added("3", "Mouse", &device("00:00:00:00:00:03", true));
        let names: Vec<_> = table.devices().into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Mouse", "Keyboard", "phone"]);
    }

    #[test]
    fn an_unpaired_endpoint_and_a_nameless_one_are_handled() {
        let mut table = Table::default();
        table.added("1", "Stranger", &props(&[(PAIRED, Prop::Bool(false))]));
        table.added("2", "  ", &props(&[(ADDRESS, Prop::Text("aa".into()))]));
        let devices = table.devices();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "Bluetooth device");
    }

    #[test]
    fn the_containers_to_watch_are_those_of_the_connected_devices_once() {
        let mut table = Table::default();
        table.added("a", "Buds", &buds(true));
        table.added("b", "Buds", &buds(true));
        assert_eq!(table.connected_containers(), ["{eda07ccc}"]);
        table.updated("a", &props(&[(CONNECTED, Prop::Bool(false))]));
        table.updated("b", &props(&[(CONNECTED, Prop::Bool(false))]));
        assert!(table.connected_containers().is_empty());
    }

    #[test]
    fn a_battery_is_a_percentage_in_a_byte() {
        assert_eq!(battery_of(&props(&[(BATTERY, Prop::U8(64))])), Some(64));
        assert_eq!(battery_of(&props(&[(BATTERY, Prop::U8(101))])), None);
        assert_eq!(battery_of(&props(&[(BATTERY, Prop::U16(64))])), None);
        assert_eq!(battery_of(&Props::new()), None);
    }

    #[test]
    fn the_categories_name_a_device_whose_class_says_nothing() {
        let mut table = Table::default();
        table.added(
            "a",
            "Mouse",
            &props(&[(CATEGORY, Prop::Texts(vec!["Input.Mouse".into()]))]),
        );
        assert_eq!(table.devices()[0].kind, DeviceKind::Mouse);
    }
}
