//! The Bluetooth Bar Module: the state of the Bluetooth radio, the devices paired with this
//! computer, which are connected and the battery they report.
//!
//! - Sources, all public Windows.Devices APIs and all events ([`winrt`]): `Radio` and its
//!   `StateChanged`, a `DeviceWatcher` on the radios of the computer, one on the paired classic
//!   devices and one on the paired low-energy ones (their `IsConnected` changes arrive as
//!   updates), and, for each connected device, a watcher on the device nodes of its container for
//!   the battery property `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2`.
//! - Isolated: the watchers and their callbacks on Windows' pool run in the
//!   Module's own process (`gloof-core.exe --module-host bluetooth`, [`crate::module_host`]), as
//!   Media's do: a native crash in Windows.Devices costs the Module, not the shell.
//! - Topic `bluetooth`: [`loof_ipc::bluetooth::BluetoothStatus`], published when it changes. The
//!   core starts the Module's process with the first subscriber and stops it with the last:
//!   without a Bar declaring the Module nothing is hooked and nothing is kept. The thread wakes on
//!   an event, and otherwise every [`WATCH`] (a battery may be due a read).
//! - Battery, in order of trust: the notifications of the watcher; a read every 15 minutes while a
//!   device is connected, for a device whose nodes send none.
//! - Commands: `module.bluetooth.set_power` with `{ "on": bool }`, `Radio::SetStateAsync`. There is
//!   no public API that connects or disconnects a device (Windows' own Quick Settings uses a
//!   private one), so the Flyout's device rows lead to Bluetooth & devices instead.
//! - Detail: none. The list is short and in the topic, so the Flyout reads it from there.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use loof_ipc::bluetooth::{BluetoothStatus, Power};
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_MULTITHREADED;

use crate::service_supervisor::ComApartment;

mod model;
mod winrt;

use model::Table;
use winrt::{Change, Event, Inbox, Radios, Watch};

/// How long the provider sleeps when no event comes before it looks again whether a battery is due
/// a read. Not a poll of Bluetooth: an event wakes it at once.
const WATCH: Duration = Duration::from_secs(10);

/// What exists while a Bar declares the Module.
struct Session {
    inbox: Arc<Inbox>,
    radios: Radios,
    /// `None`: this computer has no Bluetooth radio.
    power: Option<Power>,
    table: Table,
    _paired: Vec<Watch>,
    /// The battery watchers of the connected devices, by container, and when each was last read.
    batteries: HashMap<String, (Watch, Instant)>,
}

impl Session {
    fn open(inbox: &Arc<Inbox>) -> Self {
        let mut radios = Radios::open(inbox);
        let power = radios.read();
        Self {
            inbox: inbox.clone(),
            radios,
            power,
            table: Table::default(),
            _paired: winrt::watch_paired(inbox),
            batteries: HashMap::new(),
        }
    }

    /// Takes in what the callbacks learned.
    fn apply(&mut self, events: Vec<Event>) {
        let mut radio = false;
        for event in events {
            match event {
                Event::Radio => radio = true,
                Event::Device(Change::Added { id, name, props }) => {
                    self.table.added(&id, &name, &props);
                }
                Event::Device(Change::Updated { id, props }) => self.table.updated(&id, &props),
                Event::Device(Change::Removed { id }) => self.table.removed(&id),
                Event::Battery { container, battery } => {
                    self.table.set_battery(&container, Some(battery));
                    if let Some((_, read)) = self.batteries.get_mut(&container) {
                        *read = Instant::now();
                    }
                }
            }
        }
        if radio {
            self.power = self.radios.read();
        }
        self.follow_batteries();
    }

    /// One battery watcher per connected device's container, no more: it starts when the device
    /// connects and stops when it goes.
    fn follow_batteries(&mut self) {
        let wanted = self.table.connected_containers();
        let gone: Vec<String> = self
            .batteries
            .keys()
            .filter(|container| !wanted.contains(container))
            .cloned()
            .collect();
        for container in gone {
            self.batteries.remove(&container);
            self.table.set_battery(&container, None);
        }
        for container in wanted {
            if !self.batteries.contains_key(&container)
                && let Some(watch) = winrt::watch_battery(&container, &self.inbox)
            {
                self.batteries.insert(container, (watch, Instant::now()));
            }
        }
    }

    /// The slow fallback: a connected device whose battery was not heard of for a quarter of an
    /// hour is asked once.
    fn reread_batteries(&mut self, now: Instant) {
        for (container, (_, read)) in &mut self.batteries {
            if winrt::reread_due(*read, now) {
                *read = now;
                if let Some(battery) = winrt::read_battery(container) {
                    self.table.set_battery(container, Some(battery));
                }
            }
        }
    }

    fn status(&self) -> BluetoothStatus {
        match self.power {
            Some(power) => BluetoothStatus {
                present: true,
                power,
                devices: self.table.devices(),
            },
            None => BluetoothStatus::default(),
        }
    }
}

/// The provider, in the Module's process ([`crate::module_host`]): it publishes through `publish`
/// until the process ends.
pub(super) fn serve(publish: &dyn Fn(Value)) -> Result<(), String> {
    // The callbacks of Windows run on its own pool: this thread only needs to be able to wait for
    // an asynchronous call.
    let _apartment = ComApartment::initialize(COINIT_MULTITHREADED)?;
    let inbox = Arc::new(Inbox::default());
    // Declared after the apartment: released before it is left.
    let mut session = Session::open(&inbox);
    let mut published: Option<BluetoothStatus> = None;
    let mut events = Vec::new();
    loop {
        session.apply(std::mem::take(&mut events));
        session.reread_batteries(Instant::now());
        let status = session.status();
        if published.as_ref() != Some(&status) {
            if let Ok(payload) = serde_json::to_value(&status) {
                publish(payload);
            }
            published = Some(status);
        }
        events = inbox.take(WATCH);
    }
}

/// What the topic says when the Module's process keeps dying: no radio known.
pub(super) fn empty_state() -> Value {
    serde_json::to_value(BluetoothStatus::default()).unwrap_or_else(|_| json!({ "present": false }))
}

/// What the Flyout reads on demand (`system.module_detail` with `{ "module": "bluetooth" }`), in the
/// Module's process: nothing, the topic holds the devices.
pub(super) fn detail() -> Result<Value, String> {
    Ok(json!({}))
}

/// The command `module.bluetooth.<name>`, in the Module's process: `set_power` with `{ "on": bool }`
/// switches the radio, `open_settings` opens Bluetooth & devices.
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    match name {
        "set_power" => {
            let on = loof_ipc::bluetooth::power_params(params)
                .ok_or("bluetooth: set_power takes { \"on\": bool }")?;
            // The request thread is not the provider's: a call that waits needs its own apartment
            // (an error means this thread already has one).
            let _apartment = ComApartment::initialize(COINIT_MULTITHREADED).ok();
            winrt::set_power(on)?;
            Ok(json!({}))
        }
        "open_settings" => {
            loof_winsys::shell::open_settings_uri("bluetooth")?;
            Ok(json!({}))
        }
        _ => Err(super::unknown_command("bluetooth", name)),
    }
}

#[cfg(test)]
mod spike;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_power_takes_a_boolean_and_nothing_else_is_a_command() {
        for bad in [
            json!({}),
            json!({ "on": "yes" }),
            json!({ "on": 1 }),
            json!(null),
        ] {
            let error = command("set_power", &bad).unwrap_err();
            assert!(error.contains("set_power"), "{error}");
        }
        let error = command("connect", &json!({})).unwrap_err();
        assert!(error.contains("bluetooth") && error.contains("connect"));
    }

    #[test]
    fn the_detail_is_empty() {
        assert_eq!(detail().unwrap(), json!({}));
    }

    /// The provider on a machine of any kind: its first publication reads (a machine without a
    /// radio publishes an empty status). It reads this machine; it never changes it. The thread is
    /// left running: in the Module's process, only the end of the process stops it.
    #[test]
    fn the_provider_publishes_a_status_that_reads() {
        let (sender, published) = std::sync::mpsc::channel::<Value>();
        std::thread::spawn(move || {
            let publish = |value: Value| {
                let _ = sender.send(value);
            };
            let _ = serve(&publish);
        });
        let payload = published
            .recv_timeout(Duration::from_secs(10))
            .expect("no payload was published");
        let status = BluetoothStatus::from_payload(&payload).expect("a payload that reads");
        println!("first payload on this machine: {status:?}");
        if !status.present {
            assert!(status.devices.is_empty());
        }
    }

    #[test]
    fn the_empty_state_says_no_radio() {
        let status = BluetoothStatus::from_payload(&empty_state()).expect("a payload that reads");
        assert!(!status.present);
    }
}
