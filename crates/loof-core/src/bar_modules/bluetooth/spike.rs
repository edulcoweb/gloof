//! The spike: reads this machine's Bluetooth radio and paired devices once and prints them
//! (`cargo test -p loof-core --bin gloof-core bluetooth_spike -- --ignored --nocapture`). It only
//! reads: it never switches the radio, never connects or disconnects a device.

use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Devices::Radios::{Radio, RadioKind};
use windows::Foundation::IReference;
use windows::Win32::System::Com::COINIT_MULTITHREADED;
use windows::core::{HSTRING, IInspectable, Interface};
use windows_collections::IIterable;

use crate::service_supervisor::ComApartment;

const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

fn describe(value: &IInspectable) -> String {
    if let Ok(v) = value.cast::<IReference<bool>>() {
        return format!("bool {:?}", v.Value());
    }
    if let Ok(v) = value.cast::<IReference<u8>>() {
        return format!("u8 {:?}", v.Value());
    }
    if let Ok(v) = value.cast::<IReference<u16>>() {
        return format!("u16 {:?}", v.Value());
    }
    if let Ok(v) = value.cast::<windows::Foundation::IReferenceArray<HSTRING>>() {
        return format!(
            "strings {:?}",
            v.Value()
                .map(|a| a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        );
    }
    if let Ok(v) = value.cast::<IReference<i32>>() {
        return format!("i32 {:?}", v.Value());
    }
    if let Ok(v) = value.cast::<IReference<u32>>() {
        return format!("u32 {:?}", v.Value());
    }
    if let Ok(v) = value.cast::<IReference<windows::core::GUID>>() {
        return format!("guid {:?}", v.Value());
    }
    if let Ok(v) = value.cast::<IReference<HSTRING>>() {
        return format!("string {:?}", v.Value());
    }
    format!("other: {:?}", value.GetRuntimeClassName())
}

fn list(label: &str, selector: &HSTRING, kind: DeviceInformationKind) {
    let props: Vec<HSTRING> = [
        "System.Devices.Aep.IsConnected",
        "System.Devices.Aep.IsPaired",
        "System.Devices.Aep.ContainerId",
        "System.Devices.Aep.Category",
        "System.Devices.Aep.Bluetooth.Cod.Major",
        "System.Devices.Aep.Bluetooth.Cod.Minor",
        "System.Devices.Aep.DeviceAddress",
        BATTERY,
    ]
    .iter()
    .map(|name| HSTRING::from(*name))
    .collect();
    let props = IIterable::<HSTRING>::from(props);
    let started = std::time::Instant::now();
    let found = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        selector, &props, kind,
    )
    .and_then(|operation| operation.join());
    println!(
        "--- {label}: {:?} in {:?}",
        found.as_ref().map(|f| f.Size()),
        started.elapsed()
    );
    let Ok(found) = found else { return };
    for device in found {
        println!("  {:?} id={:?}", device.Name(), device.Id());
        if let Ok(properties) = device.Properties() {
            for key in [
                "System.Devices.Aep.IsConnected",
                "System.Devices.Aep.IsPaired",
                "System.Devices.Aep.ContainerId",
                "System.Devices.Aep.Category",
                "System.Devices.Aep.Bluetooth.Cod.Major",
                "System.Devices.Aep.Bluetooth.Cod.Minor",
                "System.Devices.Aep.DeviceAddress",
                BATTERY,
            ] {
                match properties.Lookup(&HSTRING::from(key)) {
                    Ok(value) => {
                        println!("      {key} = {}", describe(&value));
                        if key.ends_with("ContainerId")
                            && let Ok(guid) = value.cast::<IReference<windows::core::GUID>>()
                            && let Ok(guid) = guid.Value()
                        {
                            list(
                                "   the device nodes of that container (kind Device)",
                                &HSTRING::from(format!(
                                    "System.Devices.ContainerId:=\"{{{guid:?}}}\""
                                )),
                                DeviceInformationKind::Device,
                            );
                        }
                    }
                    Err(_) => println!("      {key} = (absent)"),
                }
            }
        }
    }
}

#[test]
#[ignore = "reads this machine's Bluetooth radio and paired devices"]
fn bluetooth_spike_prints_what_this_machine_returns() {
    let _apartment = ComApartment::initialize(COINIT_MULTITHREADED).expect("an apartment");
    // Access: what an unpackaged desktop app is told when it asks. Nothing is switched by asking.
    let access = Radio::RequestAccessAsync().and_then(|operation| operation.join());
    println!("RequestAccessAsync: {access:?}");
    let radios = Radio::GetRadiosAsync().and_then(|operation| operation.join());
    println!("GetRadiosAsync: {:?}", radios.as_ref().map(|r| r.Size()));
    if let Ok(radios) = radios {
        for radio in radios {
            println!(
                "  radio name={:?} kind={:?} bluetooth={} state={:?}",
                radio.Name(),
                radio.Kind(),
                radio.Kind() == Ok(RadioKind::Bluetooth),
                radio.State()
            );
        }
    }
    let classic = BluetoothDevice::GetDeviceSelectorFromPairingState(true).unwrap();
    let low_energy = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true).unwrap();
    println!("classic selector: {classic}");
    println!("LE selector: {low_energy}");
    list(
        "classic paired (AEP)",
        &classic,
        DeviceInformationKind::AssociationEndpoint,
    );
    list(
        "LE paired (AEP)",
        &low_energy,
        DeviceInformationKind::AssociationEndpoint,
    );
    // The battery lives on the device node of the PnP tree, not always on the endpoint.
    list(
        "all devices having the battery property (PnP kind Device)",
        &HSTRING::from("System.Devices.ContainerId:[]"),
        DeviceInformationKind::Device,
    );
}
