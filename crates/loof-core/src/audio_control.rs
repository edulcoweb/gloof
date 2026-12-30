//! The Volume Flyout's commands: the active outputs, the volume and mute of the default one,
//! and the switch to another output.
//!
//! Volume and mute use the documented `IAudioEndpointVolume` of the default render endpoint, so
//! Windows shows no volume OSD; the provider of [`crate::audio`] then publishes the change on the
//! `vol` topic like any other. Outputs come from the documented `IMMDeviceEnumator`; switching the
//! default one goes through [`crate::policy_config`], the only undocumented call.
//!
//! The commands run on the worker of [`crate::system_worker`], never on a connection's read
//! thread. That thread joins the multithreaded apartment once and keeps the device enumerator
//! between calls (a volume drag sends them at 25 Hz); an enumerator that fails is dropped and
//! rebuilt by the next call.

use loof_ipc::module_detail::{AudioDetail, AudioOutput};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoTaskMemFree, STGM_READ,
};

use crate::service_supervisor::ComApartment;

/// The multithreaded apartment of the calling thread. A thread already in another apartment keeps
/// it: the calls below work from either.
fn apartment() -> Option<ComApartment> {
    ComApartment::initialize(COINIT_MULTITHREADED).ok()
}

/// The enumerator of a thread and the apartment it lives in. The enumerator is declared first, so
/// it is released before the apartment is left.
struct Session {
    enumerator: IMMDeviceEnumerator,
    _com: Option<ComApartment>,
}

thread_local! {
    static SESSION: std::cell::RefCell<Option<Session>> = const { std::cell::RefCell::new(None) };
}

/// Runs `run` on the cached enumerator of this thread, creating it (and joining the apartment) on
/// first use. An error drops the cache, so a stale enumerator never outlives one failed call.
pub(crate) fn with_enumerator<T>(
    run: impl FnOnce(&IMMDeviceEnumerator) -> Result<T, String>,
) -> Result<T, String> {
    SESSION.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let com = apartment();
            *slot = Some(Session {
                enumerator: enumerator()?,
                _com: com,
            });
        }
        let outcome = match slot.as_ref() {
            Some(session) => run(&session.enumerator),
            None => Err("audio enumerator unavailable".to_owned()),
        };
        if outcome.is_err() {
            *slot = None;
        }
        outcome
    })
}

fn enumerator() -> Result<IMMDeviceEnumerator, String> {
    // SAFETY: a plain class activation, inside the apartment of the caller.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|error| format!("audio enumerator unavailable: {error}"))
}

/// The endpoint id of `device`.
pub(crate) fn device_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: GetId allocates the string with CoTaskMemAlloc; it is copied, then freed once.
    unsafe {
        let id = device.GetId().ok()?;
        let text = id.to_string().ok();
        CoTaskMemFree(Some(id.0.cast_const().cast()));
        text
    }
}

/// The name Windows shows for `device` (`Speakers (Realtek Audio)`).
pub(crate) fn friendly_name(device: &IMMDevice) -> Option<String> {
    // SAFETY: the property store and the PROPVARIANT are owned here; the string
    // PropVariantToStringAlloc allocates is copied and freed, and the PROPVARIANT is cleared.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let mut value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let text = PropVariantToStringAlloc(&value).ok().map(|text| {
            let copy = text.to_string().ok();
            CoTaskMemFree(Some(text.0.cast_const().cast()));
            copy
        });
        let _ = PropVariantClear(&mut value);
        text.flatten()
    }
}

/// The outputs as the Flyout lists them: enumeration order, the default one marked, a name for
/// each (an unnamed output still has a row).
fn outputs_from(default: Option<&str>, devices: Vec<(String, Option<String>)>) -> Vec<AudioOutput> {
    devices
        .into_iter()
        .map(|(id, name)| AudioOutput {
            default: default == Some(id.as_str()),
            name: name
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Audio output".to_owned()),
            id,
        })
        .collect()
}

fn active_outputs(enumerator: &IMMDeviceEnumerator) -> Result<Vec<AudioOutput>, String> {
    // SAFETY: COM calls on interfaces owned here, inside the apartment of the caller.
    unsafe {
        let default = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|device| device_id(&device));
        let collection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|error| format!("audio outputs unavailable: {error}"))?;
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
        Ok(outputs_from(default.as_deref(), devices))
    }
}

/// `system.module_detail` for the Volume Flyout.
pub fn detail() -> Result<AudioDetail, String> {
    with_enumerator(|enumerator| {
        let outputs = active_outputs(enumerator)?;
        Ok(AudioDetail {
            switchable: outputs.len() > 1 && crate::policy_config::available(),
            outputs,
        })
    })
}

fn default_volume(enumerator: &IMMDeviceEnumerator) -> Result<IAudioEndpointVolume, String> {
    // SAFETY: COM calls on interfaces owned here, inside the apartment of the caller.
    unsafe {
        enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
            .map_err(|error| format!("no default audio output: {error}"))
    }
}

/// `system.set_volume`: `pct` between 0 and 100.
pub fn set_volume(pct: f64) -> Result<(), String> {
    if !pct.is_finite() {
        return Err("set_volume: pct must be a number".to_owned());
    }
    let level = (pct.clamp(0., 100.) / 100.) as f32;
    with_enumerator(|enumerator| {
        // SAFETY: a documented call on the endpoint owned here; no event context.
        unsafe { default_volume(enumerator)?.SetMasterVolumeLevelScalar(level, std::ptr::null()) }
            .map_err(|error| format!("set_volume refused: {error}"))
    })
}

/// `system.set_mute`.
pub fn set_mute(muted: bool) -> Result<(), String> {
    with_enumerator(|enumerator| {
        // SAFETY: a documented call on the endpoint owned here; no event context.
        unsafe { default_volume(enumerator)?.SetMute(muted, std::ptr::null()) }
            .map_err(|error| format!("set_mute refused: {error}"))
    })
}

/// `system.set_output`: `id` must name an active output, so the undocumented call never sees an
/// id that did not come from Windows.
pub fn set_output(id: &str) -> Result<(), String> {
    with_enumerator(|enumerator| {
        let outputs = active_outputs(enumerator)?;
        if !outputs.iter().any(|output| output.id == id) {
            return Err("set_output: not an active audio output".to_owned());
        }
        crate::policy_config::set_default_endpoint(id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_mark_the_default_and_name_every_row() {
        let outputs = outputs_from(
            Some("b"),
            vec![
                ("a".into(), Some("Speakers (Realtek Audio)".into())),
                ("b".into(), Some("  Headphones ".into())),
                ("c".into(), None),
            ],
        );
        let rows: Vec<(&str, &str, bool)> = outputs
            .iter()
            .map(|output| (output.id.as_str(), output.name.as_str(), output.default))
            .collect();
        assert_eq!(
            rows,
            [
                ("a", "Speakers (Realtek Audio)", false),
                ("b", "Headphones", true),
                ("c", "Audio output", false)
            ]
        );
        assert!(outputs_from(None, Vec::new()).is_empty());
    }

    #[test]
    fn a_volume_that_is_not_a_number_is_refused_before_any_call() {
        assert!(set_volume(f64::NAN).is_err());
    }

    #[test]
    #[ignore = "requires a live Windows audio output"]
    fn live_outputs_list_the_default_one() {
        let detail = detail().unwrap();
        assert!(detail.outputs.iter().any(|output| output.default));
    }
}
