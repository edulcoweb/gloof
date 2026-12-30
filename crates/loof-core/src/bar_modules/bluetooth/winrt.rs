//! The boundary of the Bluetooth Module with Windows.Devices: the radio, and the watchers of
//! the paired devices and of the batteries. Everything a Windows callback learns is turned into an
//! [`Event`] and put in the [`Inbox`], which the provider's thread drains: a callback runs on a
//! thread of the system's pool and does nothing else, so the state has a single owner.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use loof_ipc::bluetooth::Power;
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Foundation::{IReference, IReferenceArray, TypedEventHandler};
use windows::core::{GUID, HSTRING, IInspectable, Interface};
use windows_collections::IIterable;

use super::model::{
    ADDRESS, BATTERY, CATEGORY, COD_MAJOR, COD_MINOR, CONNECTED, CONTAINER, PAIRED, Prop, Props,
};

/// What a callback of Windows learned.
#[derive(Debug)]
pub(super) enum Event {
    /// A radio came or went, or one changed state: read the radios again.
    Radio,
    /// A paired endpoint was added, changed or removed.
    Device(Change),
    /// A device node of a connected device reports this battery.
    Battery { container: String, battery: u8 },
}

#[derive(Debug)]
pub(super) enum Change {
    Added {
        id: String,
        name: String,
        props: Props,
    },
    Updated {
        id: String,
        props: Props,
    },
    Removed {
        id: String,
    },
}

/// The events of the callbacks, waiting for the provider's thread. Bounded: a storm of updates
/// (an adapter enumerating dozens of devices) never grows it past what the provider can digest.
#[derive(Default)]
pub(super) struct Inbox {
    state: Mutex<InboxState>,
    wake: Condvar,
}

#[derive(Default)]
struct InboxState {
    events: Vec<Event>,
}

/// Events kept at most; the oldest radio-state hints are not worth more than that.
const INBOX_LIMIT: usize = 512;

impl Inbox {
    pub(super) fn push(&self, event: Event) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.events.len() < INBOX_LIMIT {
            state.events.push(event);
        }
        self.wake.notify_all();
    }

    /// The events that came, waiting at most `timeout` for the first one.
    pub(super) fn take(&self, timeout: Duration) -> Vec<Event> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let (mut state, _) = self
            .wake
            .wait_timeout_while(state, timeout, |state| state.events.is_empty())
            .unwrap_or_else(|poison| poison.into_inner());
        std::mem::take(&mut state.events)
    }
}

// ── Properties ───────────────────────────────────────────────────────────────────────────────

/// The properties of a device the Module reads; the others are left alone.
const KEYS: [&str; 7] = [
    CONNECTED, PAIRED, CONTAINER, CATEGORY, COD_MAJOR, COD_MINOR, ADDRESS,
];

fn guid_text(guid: GUID) -> String {
    format!("{{{guid:?}}}")
}

/// A property of Windows in the types of the table; `None` for one of another type.
fn prop_of(value: &IInspectable) -> Option<Prop> {
    if let Ok(value) = value.cast::<IReference<bool>>() {
        return value.Value().ok().map(Prop::Bool);
    }
    if let Ok(value) = value.cast::<IReference<u8>>() {
        return value.Value().ok().map(Prop::U8);
    }
    if let Ok(value) = value.cast::<IReference<u16>>() {
        return value.Value().ok().map(Prop::U16);
    }
    if let Ok(value) = value.cast::<IReference<GUID>>() {
        return value.Value().ok().map(|guid| Prop::Text(guid_text(guid)));
    }
    if let Ok(value) = value.cast::<IReference<HSTRING>>() {
        return value.Value().ok().map(|text| Prop::Text(text.to_string()));
    }
    if let Ok(value) = value.cast::<IReferenceArray<HSTRING>>() {
        return value
            .Value()
            .ok()
            .map(|texts| Prop::Texts(texts.iter().map(|text| text.to_string()).collect()));
    }
    None
}

fn props_of(
    map: windows::core::Result<windows_collections::IMapView<HSTRING, IInspectable>>,
) -> Props {
    let Ok(map) = map else {
        return Props::new();
    };
    KEYS.iter()
        .chain(std::iter::once(&BATTERY))
        .filter_map(|key| {
            let value = map.Lookup(&HSTRING::from(*key)).ok()?;
            Some(((*key).to_owned(), prop_of(&value)?))
        })
        .collect()
}

// ── Watchers ─────────────────────────────────────────────────────────────────────────────────

/// A device watcher, stopped and unhooked when dropped.
pub(super) struct Watch {
    watcher: DeviceWatcher,
    tokens: [i64; 3],
}

/// Starts a watcher of `selector` and `kind` that asks for `properties` and turns what it learns
/// into events with `convert`; `None` when Windows refuses it (no Bluetooth stack).
fn watch(
    selector: &HSTRING,
    kind: DeviceInformationKind,
    properties: &[&str],
    inbox: &Arc<Inbox>,
    convert: impl Fn(Change) -> Option<Event> + Clone + Send + 'static,
) -> Option<Watch> {
    let properties = IIterable::<HSTRING>::from(
        properties
            .iter()
            .map(|name| HSTRING::from(*name))
            .collect::<Vec<_>>(),
    );
    let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        selector,
        &properties,
        kind,
    )
    .ok()?;
    let send = {
        let inbox = inbox.clone();
        move |change: Change, convert: &dyn Fn(Change) -> Option<Event>| {
            if let Some(event) = convert(change) {
                inbox.push(event);
            }
        }
    };
    let added = {
        let (send, convert) = (send.clone(), convert.clone());
        TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, info| {
            if let Some(info) = info.as_ref() {
                send(
                    Change::Added {
                        id: info.Id().map(|id| id.to_string()).unwrap_or_default(),
                        name: info.Name().map(|name| name.to_string()).unwrap_or_default(),
                        props: props_of(info.Properties()),
                    },
                    &convert,
                );
            }
            Ok(())
        })
    };
    let updated = {
        let (send, convert) = (send.clone(), convert.clone());
        TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
            if let Some(update) = update.as_ref() {
                send(
                    Change::Updated {
                        id: update.Id().map(|id| id.to_string()).unwrap_or_default(),
                        props: props_of(update.Properties()),
                    },
                    &convert,
                );
            }
            Ok(())
        })
    };
    let removed = {
        let (send, convert) = (send, convert);
        TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
            if let Some(update) = update.as_ref() {
                send(
                    Change::Removed {
                        id: update.Id().map(|id| id.to_string()).unwrap_or_default(),
                    },
                    &convert,
                );
            }
            Ok(())
        })
    };
    let tokens = [
        watcher.Added(&added).ok()?,
        watcher.Updated(&updated).ok()?,
        watcher.Removed(&removed).ok()?,
    ];
    let watch = Watch { watcher, tokens };
    watch.watcher.Start().ok()?;
    Some(watch)
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Stopping a watcher that never started, or already stopped, is an error nobody needs.
        let _ = self.watcher.Stop();
        let _ = self.watcher.RemoveAdded(self.tokens[0]);
        let _ = self.watcher.RemoveUpdated(self.tokens[1]);
        let _ = self.watcher.RemoveRemoved(self.tokens[2]);
    }
}

/// The watchers of the paired devices, classic and low energy: each endpoint with its connection,
/// its container, its class and its address, as it changes.
pub(super) fn watch_paired(inbox: &Arc<Inbox>) -> Vec<Watch> {
    let mut properties: Vec<&str> = KEYS.to_vec();
    properties.dedup();
    [
        BluetoothDevice::GetDeviceSelectorFromPairingState(true),
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
    ]
    .into_iter()
    .filter_map(|selector| selector.ok())
    .filter_map(|selector| {
        watch(
            &selector,
            DeviceInformationKind::AssociationEndpoint,
            &properties,
            inbox,
            |change| Some(Event::Device(change)),
        )
    })
    .collect()
}

/// The AQS filter of the device nodes of a container.
fn container_filter(container: &str) -> HSTRING {
    HSTRING::from(format!("System.Devices.ContainerId:=\"{container}\""))
}

/// A watcher of the battery of the device nodes of `container`: the property is on the node of the
/// profile that reports it, whichever it is, so every node of the container is watched.
pub(super) fn watch_battery(container: &str, inbox: &Arc<Inbox>) -> Option<Watch> {
    let owner = container.to_owned();
    watch(
        &container_filter(container),
        DeviceInformationKind::Device,
        &[BATTERY],
        inbox,
        move |change| {
            let props = match change {
                Change::Added { props, .. } | Change::Updated { props, .. } => props,
                Change::Removed { .. } => return None,
            };
            Some(Event::Battery {
                container: owner.clone(),
                battery: super::model::battery_of(&props)?,
            })
        },
    )
}

/// One read of the battery of a container, for the slow fallback of a device whose nodes send no
/// notification.
pub(super) fn read_battery(container: &str) -> Option<u8> {
    let properties = IIterable::<HSTRING>::from(vec![HSTRING::from(BATTERY)]);
    let found = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &container_filter(container),
        &properties,
        DeviceInformationKind::Device,
    )
    .ok()?
    .join()
    .ok()?;
    found
        .into_iter()
        .find_map(|node| super::model::battery_of(&props_of(node.Properties())))
}

// ── The radio ────────────────────────────────────────────────────────────────────────────────

/// The power of a radio state of Windows.
pub(super) fn power_of(state: RadioState) -> Power {
    match state {
        RadioState::On => Power::On,
        RadioState::Disabled => Power::Disabled,
        _ => Power::Off,
    }
}

/// The first Bluetooth radio of this computer.
fn bluetooth_radio() -> Option<Radio> {
    Radio::GetRadiosAsync()
        .ok()?
        .join()
        .ok()?
        .into_iter()
        .find(|radio| radio.Kind() == Ok(RadioKind::Bluetooth))
}

/// The radio, kept with its `StateChanged` hook, and the watcher of the radios of the computer (a
/// dongle plugged in or out). Unhooked when dropped.
pub(super) struct Radios {
    current: Option<(Radio, i64)>,
    inbox: Arc<Inbox>,
    _arrivals: Option<Watch>,
}

impl Radios {
    pub(super) fn open(inbox: &Arc<Inbox>) -> Self {
        let arrivals = Radio::GetDeviceSelector().ok().and_then(|selector| {
            watch(
                &selector,
                DeviceInformationKind::DeviceInterface,
                &[],
                inbox,
                |_| Some(Event::Radio),
            )
        });
        Self {
            current: None,
            inbox: inbox.clone(),
            _arrivals: arrivals,
        }
    }

    /// Reads the radios again: whether this computer has a Bluetooth radio, and its power. The
    /// hook follows the radio when it changes.
    pub(super) fn read(&mut self) -> Option<Power> {
        let radio = bluetooth_radio();
        let same = match (&radio, &self.current) {
            (Some(radio), Some((held, _))) => radio.Name() == held.Name(),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.unhook();
            if let Some(radio) = &radio {
                let inbox = self.inbox.clone();
                let handler = TypedEventHandler::<Radio, IInspectable>::new(move |_, _| {
                    inbox.push(Event::Radio);
                    Ok(())
                });
                if let Ok(token) = radio.StateChanged(&handler) {
                    self.current = Some((radio.clone(), token));
                }
            }
        }
        radio.map(|radio| power_of(radio.State().unwrap_or(RadioState::Unknown)))
    }

    fn unhook(&mut self) {
        if let Some((radio, token)) = self.current.take() {
            let _ = radio.RemoveStateChanged(token);
        }
    }
}

impl Drop for Radios {
    fn drop(&mut self) {
        self.unhook();
    }
}

/// Switches the Bluetooth radio, as Quick Settings does. Windows asks the same permission of every
/// app (`RequestAccessAsync`): an unpackaged desktop app is allowed, unless the radio privacy
/// setting says otherwise, and then the refusal is the user's.
pub(super) fn set_power(on: bool) -> Result<(), String> {
    let access = Radio::RequestAccessAsync()
        .and_then(|operation| operation.join())
        .map_err(|error| format!("bluetooth: radios unavailable ({error})"))?;
    if access != RadioAccessStatus::Allowed {
        return Err(format!(
            "bluetooth: Windows does not let gloof switch the radio ({})",
            access_name(access)
        ));
    }
    let radio = bluetooth_radio().ok_or("bluetooth: no Bluetooth radio")?;
    let wanted = if on { RadioState::On } else { RadioState::Off };
    let outcome = radio
        .SetStateAsync(wanted)
        .and_then(|operation| operation.join())
        .map_err(|error| format!("bluetooth: the radio did not answer ({error})"))?;
    if outcome == RadioAccessStatus::Allowed {
        Ok(())
    } else {
        Err(format!(
            "bluetooth: the radio refused to switch ({})",
            access_name(outcome)
        ))
    }
}

fn access_name(status: RadioAccessStatus) -> &'static str {
    match status {
        RadioAccessStatus::Allowed => "allowed",
        RadioAccessStatus::DeniedByUser => "denied by the user",
        RadioAccessStatus::DeniedBySystem => "denied by the system",
        _ => "unspecified",
    }
}

/// The slow fallback: how long a connected device is trusted to have told its battery change
/// through its notifications before it is read again.
pub(super) const BATTERY_REREAD: Duration = Duration::from_secs(15 * 60);

/// Whether `last` is older than [`BATTERY_REREAD`] at `now`.
pub(super) fn reread_due(last: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last) >= BATTERY_REREAD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_radio_state_is_a_power() {
        assert_eq!(power_of(RadioState::On), Power::On);
        assert_eq!(power_of(RadioState::Off), Power::Off);
        assert_eq!(power_of(RadioState::Disabled), Power::Disabled);
        assert_eq!(power_of(RadioState::Unknown), Power::Off);
    }

    #[test]
    fn a_container_is_filtered_by_its_guid() {
        assert_eq!(
            container_filter("{EDA07CCC-8A27-528F-8D51-96F6C7961C8C}").to_string(),
            "System.Devices.ContainerId:=\"{EDA07CCC-8A27-528F-8D51-96F6C7961C8C}\""
        );
        assert_eq!(
            guid_text(GUID::from_u128(0xEDA07CCC_8A27_528F_8D51_96F6C7961C8C)),
            "{EDA07CCC-8A27-528F-8D51-96F6C7961C8C}"
        );
    }

    #[test]
    fn the_inbox_wakes_for_an_event_and_is_bounded() {
        let inbox = Inbox::default();
        let started = Instant::now();
        assert!(inbox.take(Duration::from_millis(30)).is_empty());
        assert!(started.elapsed() >= Duration::from_millis(25));
        inbox.push(Event::Radio);
        let started = Instant::now();
        assert_eq!(inbox.take(Duration::from_secs(5)).len(), 1);
        assert!(started.elapsed() < Duration::from_secs(1));
        for _ in 0..INBOX_LIMIT + 10 {
            inbox.push(Event::Radio);
        }
        assert_eq!(inbox.take(Duration::from_millis(10)).len(), INBOX_LIMIT);
    }

    #[test]
    fn the_slow_battery_read_is_due_after_fifteen_minutes() {
        let now = Instant::now();
        assert!(!reread_due(now, now));
        // Forwards from `now`: an `Instant` cannot go back before the boot of the machine.
        assert!(reread_due(now, now + BATTERY_REREAD));
    }
}
