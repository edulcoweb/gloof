//! The Microphone Bar Module: the level and mute state of the default capture endpoint and
//! the other inputs (Core Audio), a separate Module on the audio core of `vol` with `eCapture`.
//!
//! - Topic `mic` ([`loof_ipc::mic::MicState`]): level and mute through `IAudioEndpointVolume`'s
//!   callback, the default input through `IMMNotificationClient` (whose callback only flips a flag,
//!   like [`crate::audio`]). Nothing is registered, and nothing is read, while no Bar subscribes to
//!   the topic: [`register`] only wakes up to look at [`Publisher::has_subscribers`].
//! - Detail ([`loof_ipc::mic::MicDetail`]): the inputs, whether Windows lets gloof switch them, and
//!   the peak of `IAudioMeterInformation`. It is asked only while the Flyout is open, at the
//!   Flyout's cadence, which is what samples the meter.
//! - Commands `module.mic.<name>` ([`loof_ipc::mic::command`]).
//!
//! Detail and commands run on the audio lane of [`crate::system_worker`], which keeps the
//! multithreaded apartment and the device enumerator of [`crate::audio_control`]; a level drag
//! sends 25 `set_level` per second and a meter 10 detail requests, neither of which must wait behind
//! a disk query of the detail lane. The meter reads no stream: nothing is captured, so Windows shows
//! no "microphone in use" indicator because of gloof.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use loof_ipc::mic::{MicDetail, MicInput, MicState, TOPIC, command as names};
use serde_json::{Value, json};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    IAudioMeterInformation,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    eCapture, eConsole,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance};
use windows::core::{PCWSTR, implement};

use crate::audio::scalar_percent;
use crate::audio_control::{device_id, friendly_name, with_enumerator};
use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};

/// How often the provider looks at the subscribers while a Bar declares the Module and the
/// callbacks are registered. Level and mute never wait for it (they are callbacks); it only bounds
/// how late a flag set by the device callback, or the last Bar leaving, is acted on.
const BOUND_TICK: Duration = Duration::from_secs(1);
/// The same while no Bar declares the Module: the only cost of the Module in a configuration
/// that does not use it, and how long a Bar that wakes up (or starts) waits for the first value.
/// Core has no notification of a subscription, so this is the justified poll (as the CPU provider).
const IDLE_TICK: Duration = Duration::from_secs(2);

/// Starts what publishes the `mic` topic.
pub(super) fn register(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    let publisher = publisher.clone();
    supervisor.spawn("provider-mic", move |context| {
        run(context, publisher.clone())
    });
}

fn run(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    let _com = ComApartment::initialize(COINIT_MULTITHREADED)?;
    // Declared after the apartment: released before it is left.
    let mut live: Option<Live> = None;
    loop {
        context.heartbeat();
        if publisher.has_subscribers(TOPIC) {
            match live.as_mut() {
                None => match unsafe { Live::start(&publisher) } {
                    Ok(started) => live = Some(started),
                    Err(error) => eprintln!("[mic] initialization failed: {error}"),
                },
                Some(live) => {
                    if live.changed.swap(false, Ordering::AcqRel)
                        && let Err(error) = unsafe { live.rebind() }
                    {
                        // A device switch can briefly leave Windows without an answer: retry on
                        // the next tick, the old binding stays.
                        eprintln!("[mic] default input rebind deferred: {error}");
                        live.changed.store(true, Ordering::Release);
                    }
                }
            }
        } else {
            // Nobody listens (no Bar declares the Module, or its surfaces sleep under a full
            // screen): the callbacks are unregistered, not merely ignored.
            live = None;
        }
        let tick = if live.is_some() {
            BOUND_TICK
        } else {
            IDLE_TICK
        };
        if !context.wait(tick) {
            return Ok(());
        }
    }
}

struct EndpointBinding {
    endpoint: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl Drop for EndpointBinding {
    fn drop(&mut self) {
        // SAFETY: callback and endpoint remain alive for the duration of the unregister call.
        unsafe {
            let _ = self.endpoint.UnregisterControlChangeNotify(&self.callback);
        }
    }
}

/// What is registered while a Bar declares the Module: the notification of the default input and
/// the callback of its volume.
struct Live {
    enumerator: IMMDeviceEnumerator,
    publisher: Arc<Publisher>,
    notification: IMMNotificationClient,
    changed: Arc<AtomicBool>,
    binding: Option<EndpointBinding>,
}

impl Live {
    unsafe fn start(publisher: &Arc<Publisher>) -> windows::core::Result<Self> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let changed = Arc::new(AtomicBool::new(false));
        let notification: IMMNotificationClient = DeviceNotification {
            changed: changed.clone(),
        }
        .into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&notification)? };
        let mut live = Self {
            enumerator,
            publisher: publisher.clone(),
            notification,
            changed,
            binding: None,
        };
        unsafe { live.rebind()? };
        Ok(live)
    }

    /// Binds the default input and publishes its state; without one, publishes that there is none.
    unsafe fn rebind(&mut self) -> windows::core::Result<()> {
        // The replacement is built first: if it fails, the previous binding stays live. Replacing
        // the Option then unregisters the old callback deterministically.
        let next = unsafe { bind_default_input(&self.enumerator, &self.publisher)? };
        if next.is_none() {
            self.publisher
                .publish(TOPIC, state_json(MicState::default()));
        }
        self.binding = next;
        Ok(())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        // Endpoint first, then the notification, while the apartment is still alive.
        self.binding.take();
        // SAFETY: both COM interfaces are owned by this value and outlive the call.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.notification);
        }
    }
}

/// The binding of the default input, `None` when Windows has none (E_NOTFOUND and the like).
unsafe fn bind_default_input(
    enumerator: &IMMDeviceEnumerator,
    publisher: &Arc<Publisher>,
) -> windows::core::Result<Option<EndpointBinding>> {
    let Ok(device) = (unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }) else {
        return Ok(None);
    };
    let endpoint: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let callback: IAudioEndpointVolumeCallback = VolumeCallback {
        publisher: publisher.clone(),
    }
    .into();
    unsafe { endpoint.RegisterControlChangeNotify(&callback)? };
    publisher.publish(TOPIC, state_json(unsafe { read_endpoint(&endpoint) }));
    Ok(Some(EndpointBinding { endpoint, callback }))
}

/// The state of an input endpoint that exists.
unsafe fn read_endpoint(endpoint: &IAudioEndpointVolume) -> MicState {
    let scalar = unsafe { endpoint.GetMasterVolumeLevelScalar() }.unwrap_or(0.0);
    let muted = unsafe { endpoint.GetMute() }
        .map(|value| value.as_bool())
        .unwrap_or(false);
    MicState {
        present: true,
        pct: scalar_percent(scalar),
        muted,
    }
}

fn state_json(state: MicState) -> Value {
    serde_json::to_value(state).unwrap_or_else(|_| json!({ "present": false }))
}

/// Level/mute callback. It copies the notification and never calls COM.
#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCallback {
    publisher: Arc<Publisher>,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
    fn OnNotify(
        &self,
        notification: *mut AUDIO_VOLUME_NOTIFICATION_DATA,
    ) -> windows::core::Result<()> {
        if let Some(notification) = unsafe { notification.as_ref() } {
            self.publisher.publish(
                TOPIC,
                state_json(MicState {
                    present: true,
                    pct: scalar_percent(notification.fMasterVolume),
                    muted: notification.bMuted.as_bool(),
                }),
            );
        }
        Ok(())
    }
}

/// Whether a default-device change concerns the input the Module follows.
fn is_default_capture_console(flow: EDataFlow, role: ERole) -> bool {
    flow == eCapture && role == eConsole
}

/// Device callback. Every method is constant-time and COM-free: it only raises a flag that the
/// provider thread acts on. A device added, removed or enabled may be the first or the last input,
/// which no default-change event tells.
#[implement(IMMNotificationClient)]
struct DeviceNotification {
    changed: Arc<AtomicBool>,
}

impl IMMNotificationClient_Impl for DeviceNotification_Impl {
    fn OnDeviceStateChanged(
        &self,
        _device_id: &PCWSTR,
        _new_state: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        self.changed.store(true, Ordering::Release);
        Ok(())
    }

    fn OnDeviceAdded(&self, _device_id: &PCWSTR) -> windows::core::Result<()> {
        self.changed.store(true, Ordering::Release);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _device_id: &PCWSTR) -> windows::core::Result<()> {
        self.changed.store(true, Ordering::Release);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _default_device_id: &PCWSTR,
    ) -> windows::core::Result<()> {
        if is_default_capture_console(flow, role) {
            self.changed.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _device_id: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

// ── Detail ───────────────────────────────────────────────────────────────────────────────────

/// The inputs as the Flyout lists them: enumeration order, the default one marked, a name for each.
fn inputs_from(default: Option<&str>, devices: Vec<(String, Option<String>)>) -> Vec<MicInput> {
    devices
        .into_iter()
        .map(|(id, name)| MicInput {
            default: default == Some(id.as_str()),
            name: name
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Microphone".to_owned()),
            id,
        })
        .collect()
}

/// A meter reading as the Flyout takes it: finite, 0 to 1.
fn clean_peak(peak: f32) -> f32 {
    if peak.is_finite() {
        peak.clamp(0., 1.)
    } else {
        0.
    }
}

/// The active inputs as Windows lists them, with their names: (endpoint id, friendly name).
type Devices = Vec<(String, Option<String>)>;

/// How long the Flyout's meter reuses the list of inputs: it asks 15 times a second, and a name is
/// a property-store read per device. A switch of input forgets it at once.
const LIST_TTL: Duration = Duration::from_secs(3);

thread_local! {
    /// The list of the audio lane's thread, and when it was read.
    static LISTED: std::cell::RefCell<Option<(Instant, Devices)>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether a list read at `read` still serves at `now`.
fn list_is_fresh(read: Instant, now: Instant) -> bool {
    now.saturating_duration_since(read) < LIST_TTL
}

fn enumerate_inputs(enumerator: &IMMDeviceEnumerator) -> Result<Devices, String> {
    // SAFETY: COM calls on interfaces owned here, inside the apartment of the caller.
    unsafe {
        let collection = enumerator
            .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
            .map_err(|error| format!("audio inputs unavailable: {error}"))?;
        let count = collection.GetCount().unwrap_or(0);
        let mut devices = Vec::new();
        for index in 0..count {
            let Ok(device) = collection.Item(index) else {
                continue;
            };
            if let Some(id) = device_id(&device) {
                devices.push((id, friendly_name(&device)));
            }
        }
        Ok(devices)
    }
}

/// The inputs as the Flyout lists them. `fresh` reads Windows again instead of the list of the last
/// three seconds; the default input is always read now, it is one call.
fn active_inputs(enumerator: &IMMDeviceEnumerator, fresh: bool) -> Result<Vec<MicInput>, String> {
    let now = Instant::now();
    let kept = LISTED.with_borrow(|listed| match listed {
        Some((read, devices)) if !fresh && list_is_fresh(*read, now) => Some(devices.clone()),
        _ => None,
    });
    let devices = match kept {
        Some(devices) => devices,
        None => {
            let devices = enumerate_inputs(enumerator)?;
            LISTED.with_borrow_mut(|listed| *listed = Some((now, devices.clone())));
            devices
        }
    };
    // SAFETY: COM calls on interfaces owned here, inside the apartment of the caller.
    let default = unsafe {
        enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .ok()
            .and_then(|device| device_id(&device))
    };
    Ok(inputs_from(default.as_deref(), devices))
}

/// The volume interface of the default input, `Err` when there is none.
fn default_volume(enumerator: &IMMDeviceEnumerator) -> Result<IAudioEndpointVolume, String> {
    // SAFETY: COM calls on interfaces owned here, inside the apartment of the caller.
    unsafe {
        enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
            .map_err(|error| format!("no default audio input: {error}"))
    }
}

fn read_state(enumerator: &IMMDeviceEnumerator) -> MicState {
    match default_volume(enumerator) {
        // SAFETY: a documented read on the endpoint owned here.
        Ok(endpoint) => unsafe { read_endpoint(&endpoint) },
        Err(_) => MicState::default(),
    }
}

fn peak(enumerator: &IMMDeviceEnumerator) -> f32 {
    // SAFETY: COM calls on interfaces owned here, inside the apartment of the caller.
    unsafe {
        enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .and_then(|device| device.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None))
            .and_then(|meter| meter.GetPeakValue())
            .map_or(0., clean_peak)
    }
}

/// Whether Windows lets gloof change the default input: asked once, the answer does not change.
fn switch_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(crate::policy_config::available)
}

/// What the Flyout reads (module doc), on the audio lane.
pub(super) fn detail() -> Result<Value, String> {
    let detail = with_enumerator(|enumerator| {
        let inputs = active_inputs(enumerator, false)?;
        Ok(MicDetail {
            state: read_state(enumerator),
            switchable: inputs.len() > 1 && switch_available(),
            peak: peak(enumerator),
            inputs,
        })
    })?;
    serde_json::to_value(detail).map_err(|error| format!("mic detail unreadable: {error}"))
}

// ── Commands ─────────────────────────────────────────────────────────────────────────────────

/// `pct` of `set_level`: a finite number, 0 to 100.
fn parse_level(params: &Value) -> Result<f32, String> {
    let pct = params
        .get("pct")
        .and_then(Value::as_f64)
        .filter(|pct| pct.is_finite())
        .ok_or_else(|| "mic set_level: pct must be a number".to_owned())?;
    Ok((pct.clamp(0., 100.) / 100.) as f32)
}

/// `delta` of `adjust_level`: a whole number of percent, -100 to 100.
fn parse_delta(params: &Value) -> Result<i64, String> {
    params
        .get("delta")
        .and_then(Value::as_i64)
        .filter(|delta| (-100..=100).contains(delta))
        .ok_or_else(|| "mic adjust_level: delta must be a whole number from -100 to 100".to_owned())
}

/// `muted` of `set_mute`.
fn parse_muted(params: &Value) -> Result<bool, String> {
    params
        .get("muted")
        .and_then(Value::as_bool)
        .ok_or_else(|| "mic set_mute: muted must be true or false".to_owned())
}

/// `id` of `set_input`: a non-empty text; whether it names an active input is checked against
/// Windows' own list.
fn parse_input(params: &Value) -> Result<&str, String> {
    params
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 512)
        .ok_or_else(|| "mic set_input: id must be an endpoint id".to_owned())
}

/// The level, as a scalar, after a wheel or key step of `delta` percent.
fn level_after(pct: i64, delta: i64) -> f32 {
    (pct + delta).clamp(0, 100) as f32 / 100.
}

/// The command `module.mic.<name>`, on the audio lane of [`crate::system_worker`].
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    match name {
        names::TOGGLE_MUTE => with_enumerator(|enumerator| {
            let endpoint = default_volume(enumerator)?;
            // SAFETY: documented calls on the endpoint owned here; no event context.
            unsafe {
                let muted = endpoint
                    .GetMute()
                    .map_err(refused("toggle_mute"))?
                    .as_bool();
                endpoint
                    .SetMute(!muted, std::ptr::null())
                    .map_err(refused("toggle_mute"))
            }
        }),
        names::SET_MUTE => {
            let muted = parse_muted(params)?;
            with_enumerator(|enumerator| {
                // SAFETY: a documented call on the endpoint owned here; no event context.
                unsafe { default_volume(enumerator)?.SetMute(muted, std::ptr::null()) }
                    .map_err(refused("set_mute"))
            })
        }
        names::SET_LEVEL => {
            let level = parse_level(params)?;
            with_enumerator(|enumerator| {
                // SAFETY: a documented call on the endpoint owned here; no event context.
                unsafe {
                    default_volume(enumerator)?.SetMasterVolumeLevelScalar(level, std::ptr::null())
                }
                .map_err(refused("set_level"))
            })
        }
        names::ADJUST_LEVEL => {
            let delta = parse_delta(params)?;
            with_enumerator(|enumerator| {
                let endpoint = default_volume(enumerator)?;
                // SAFETY: documented calls on the endpoint owned here; no event context.
                unsafe {
                    let now = endpoint
                        .GetMasterVolumeLevelScalar()
                        .map_err(refused("adjust_level"))?;
                    endpoint
                        .SetMasterVolumeLevelScalar(
                            level_after(scalar_percent(now), delta),
                            std::ptr::null(),
                        )
                        .map_err(refused("adjust_level"))
                }
            })
        }
        names::SET_INPUT => {
            let id = parse_input(params)?;
            with_enumerator(|enumerator| {
                // Only an id Windows listed reaches the undocumented call.
                if !active_inputs(enumerator, true)?
                    .iter()
                    .any(|input| input.id == id)
                {
                    return Err("mic set_input: not an active audio input".to_owned());
                }
                crate::policy_config::set_default_endpoint(id)
            })
        }
        other => return Err(super::unknown_command(TOPIC, other)),
    }
    .map(|()| json!({}))
}

fn refused(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |error| format!("mic {what} refused: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Media::Audio::{eCommunications, eMultimedia, eRender};

    #[test]
    fn only_the_default_console_input_is_followed() {
        assert!(is_default_capture_console(eCapture, eConsole));
        assert!(!is_default_capture_console(eRender, eConsole));
        assert!(!is_default_capture_console(eCapture, eMultimedia));
        assert!(!is_default_capture_console(eCapture, eCommunications));
    }

    #[test]
    fn inputs_mark_the_default_and_name_every_row() {
        let inputs = inputs_from(
            Some("b"),
            vec![
                ("a".into(), Some("Microphone Array (Realtek Audio)".into())),
                ("b".into(), Some("  USB Microphone ".into())),
                ("c".into(), None),
                ("d".into(), Some("   ".into())),
            ],
        );
        let rows: Vec<(&str, &str, bool)> = inputs
            .iter()
            .map(|input| (input.id.as_str(), input.name.as_str(), input.default))
            .collect();
        assert_eq!(
            rows,
            [
                ("a", "Microphone Array (Realtek Audio)", false),
                ("b", "USB Microphone", true),
                ("c", "Microphone", false),
                ("d", "Microphone", false),
            ]
        );
        assert!(inputs_from(None, Vec::new()).is_empty());
    }

    #[test]
    fn the_list_of_inputs_serves_for_a_few_seconds_only() {
        let read = Instant::now();
        assert!(list_is_fresh(read, read));
        assert!(list_is_fresh(read, read + Duration::from_secs(2)));
        assert!(!list_is_fresh(read, read + LIST_TTL));
    }

    #[test]
    fn a_meter_reading_is_finite_and_bounded() {
        assert_eq!(clean_peak(-0.5), 0.);
        assert_eq!(clean_peak(0.25), 0.25);
        assert_eq!(clean_peak(3.), 1.);
        assert_eq!(clean_peak(f32::NAN), 0.);
        assert_eq!(clean_peak(f32::INFINITY), 0.);
    }

    #[test]
    fn a_level_is_validated_before_any_call() {
        assert_eq!(parse_level(&json!({ "pct": 50 })), Ok(0.5));
        assert_eq!(parse_level(&json!({ "pct": 250 })), Ok(1.));
        assert_eq!(parse_level(&json!({ "pct": -4.5 })), Ok(0.));
        assert!(parse_level(&json!({})).is_err());
        assert!(parse_level(&json!({ "pct": "50" })).is_err());
        assert!(parse_level(&json!({ "pct": null })).is_err());
    }

    #[test]
    fn a_step_is_a_whole_number_of_percent_within_one_sweep() {
        assert_eq!(parse_delta(&json!({ "delta": 2 })), Ok(2));
        assert_eq!(parse_delta(&json!({ "delta": -100 })), Ok(-100));
        assert!(parse_delta(&json!({ "delta": 101 })).is_err());
        assert!(parse_delta(&json!({ "delta": 1.5 })).is_err());
        assert!(parse_delta(&json!({ "delta": "2" })).is_err());
        assert!(parse_delta(&json!({})).is_err());
    }

    #[test]
    fn the_level_after_a_step_stays_between_zero_and_a_hundred() {
        assert_eq!(level_after(62, 2), 0.64);
        assert_eq!(level_after(99, 2), 1.);
        assert_eq!(level_after(1, -2), 0.);
        assert_eq!(level_after(0, -100), 0.);
    }

    #[test]
    fn mute_and_input_parameters_are_validated() {
        assert_eq!(parse_muted(&json!({ "muted": true })), Ok(true));
        assert!(parse_muted(&json!({ "muted": 1 })).is_err());
        assert!(parse_muted(&json!({})).is_err());
        assert_eq!(
            parse_input(&json!({ "id": "{0.0.1}.{abc}" })),
            Ok("{0.0.1}.{abc}")
        );
        assert!(parse_input(&json!({ "id": "" })).is_err());
        assert!(parse_input(&json!({ "id": 3 })).is_err());
        assert!(parse_input(&json!({ "id": "x".repeat(513) })).is_err());
    }

    #[test]
    fn a_malformed_command_is_refused_before_any_call() {
        let error = command("nothing_yet", &json!({})).unwrap_err();
        assert!(error.contains("mic"), "{error}");
        assert!(command(names::SET_LEVEL, &json!({ "pct": "loud" })).is_err());
        assert!(command(names::SET_MUTE, &json!({})).is_err());
        assert!(command(names::ADJUST_LEVEL, &json!({ "delta": 1000 })).is_err());
        assert!(command(names::SET_INPUT, &json!({ "id": "" })).is_err());
    }

    /// One reading of the real inputs: what this machine answers (run once, by hand). The meter of
    /// each active input is read, not only the default one's: a capture meter may need a stream.
    #[test]
    #[ignore = "requires a live Windows capture endpoint"]
    fn spike_real_default_input() {
        let _com = ComApartment::initialize(COINIT_MULTITHREADED).unwrap();
        let (state, inputs, policy, peaks) = with_enumerator(|enumerator| {
            let meters = unsafe {
                let collection = enumerator
                    .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                    .map_err(|error| error.to_string())?;
                (0..collection.GetCount().unwrap_or(0))
                    .filter_map(|index| {
                        let device = collection.Item(index).ok()?;
                        let meter = device
                            .Activate::<IAudioMeterInformation>(CLSCTX_ALL, None)
                            .ok()?;
                        Some((device_id(&device)?, meter))
                    })
                    .collect::<Vec<_>>()
            };
            let peaks: Vec<(String, Vec<f32>)> = meters
                .iter()
                .map(|(id, meter)| {
                    let readings = (0..10)
                        .map(|_| {
                            std::thread::sleep(Duration::from_millis(100));
                            unsafe { meter.GetPeakValue() }.map_or(-1., clean_peak)
                        })
                        .collect();
                    (id.clone(), readings)
                })
                .collect();
            Ok((
                read_state(enumerator),
                active_inputs(enumerator, true)?,
                crate::policy_config::available(),
                peaks,
            ))
        })
        .unwrap();
        println!("state: {state:?}");
        println!("inputs: {inputs:#?}");
        println!("policy_config available: {policy}");
        println!("peaks over 1 s, per input: {peaks:#?}");
    }

    /// The live provider's registration and release on this machine (run by hand).
    #[test]
    #[ignore = "requires a live Windows capture endpoint"]
    fn live_default_input_can_be_bound_twice() {
        let _com = ComApartment::initialize(COINIT_MULTITHREADED).unwrap();
        let mut live = unsafe { Live::start(&Arc::new(Publisher::new())) }.unwrap();
        unsafe { live.rebind() }.unwrap();
    }
}
