//! Default render endpoint volume provider using Core Audio COM.
//!
//! Volume/mute updates are event-driven through `IAudioEndpointVolumeCallback`. Default-device
//! changes use a separate `IMMNotificationClient`: its system-thread callback only flips an atomic
//! flag, then the supervised MTA thread activates and subscribes to the new endpoint. Device-change
//! callbacks perform no COM work and never touch the Publisher.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::json;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance};
use windows::core::{PCWSTR, implement};

use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};

/// Starts the provider on its supervised MTA thread.
pub fn register(supervisor: &mut ServiceSupervisor, publisher: Arc<Publisher>) {
    supervisor.spawn("provider-audio", move |context| {
        run(context, publisher.clone())
    });
}

fn run(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    let _com = ComApartment::initialize(COINIT_MULTITHREADED)?;
    let mut audio = unsafe { AudioKeepAlive::setup(publisher) }
        .map_err(|error| format!("audio endpoint initialization failed: {error}"))?;

    while context.wait(Duration::from_secs(1)) {
        if audio.default_changed.swap(false, Ordering::AcqRel)
            && let Err(error) = unsafe { audio.rebind() }
        {
            // A device switch can briefly leave Windows without a default endpoint. Keep the old
            // subscription alive and retry on the next supervised tick.
            eprintln!("[audio] default endpoint rebind deferred: {error}");
            audio.default_changed.store(true, Ordering::Release);
        }
        context.heartbeat();
    }
    Ok(())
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

/// COM objects that must outlive both callback registrations.
struct AudioKeepAlive {
    enumerator: IMMDeviceEnumerator,
    publisher: Arc<Publisher>,
    notification: IMMNotificationClient,
    default_changed: Arc<AtomicBool>,
    binding: Option<EndpointBinding>,
}

impl AudioKeepAlive {
    unsafe fn setup(publisher: Arc<Publisher>) -> windows::core::Result<Self> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let binding = unsafe { bind_default_endpoint(&enumerator, &publisher)? };
        let default_changed = Arc::new(AtomicBool::new(false));
        let notification: IMMNotificationClient = DeviceNotification {
            default_changed: default_changed.clone(),
        }
        .into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&notification)? };

        Ok(Self {
            enumerator,
            publisher,
            notification,
            default_changed,
            binding: Some(binding),
        })
    }

    unsafe fn rebind(&mut self) -> windows::core::Result<()> {
        // Construct and subscribe the replacement first. If activation fails, the previous binding
        // remains live. Replacing the Option then unregisters the old callback deterministically.
        let next = unsafe { bind_default_endpoint(&self.enumerator, &self.publisher)? };
        self.binding.replace(next);
        Ok(())
    }
}

impl Drop for AudioKeepAlive {
    fn drop(&mut self) {
        // Endpoint first, then enumerator notification, while the MTA apartment is still alive.
        self.binding.take();
        // SAFETY: both COM interfaces are owned by this value and outlive the call.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.notification);
        }
    }
}

unsafe fn bind_default_endpoint(
    enumerator: &IMMDeviceEnumerator,
    publisher: &Arc<Publisher>,
) -> windows::core::Result<EndpointBinding> {
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
    let endpoint: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let callback: IAudioEndpointVolumeCallback = VolumeCallback {
        publisher: publisher.clone(),
    }
    .into();
    unsafe { endpoint.RegisterControlChangeNotify(&callback)? };
    unsafe { publish_volume(publisher, &endpoint) };
    Ok(EndpointBinding { endpoint, callback })
}

/// Reads and publishes the initial value from the provider MTA thread.
unsafe fn publish_volume(publisher: &Publisher, endpoint: &IAudioEndpointVolume) {
    let scalar = unsafe { endpoint.GetMasterVolumeLevelScalar() }.unwrap_or(0.0);
    let muted = unsafe { endpoint.GetMute() }
        .map(|value| value.as_bool())
        .unwrap_or(false);
    publisher.publish(
        "vol",
        json!({ "pct": scalar_percent(scalar), "muted": muted }),
    );
}

/// Volume/mute callback. It copies notification data and never calls COM.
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
                "vol",
                json!({
                    "pct": scalar_percent(notification.fMasterVolume),
                    "muted": notification.bMuted.as_bool(),
                }),
            );
        }
        Ok(())
    }
}

pub(crate) fn scalar_percent(value: f32) -> i64 {
    if value.is_finite() {
        (value.clamp(0.0, 1.0) * 100.0).round() as i64
    } else {
        0
    }
}

fn is_default_render_console(flow: EDataFlow, role: ERole) -> bool {
    flow == eRender && role == eConsole
}

/// Device callback. Every method is deliberately constant-time and COM-free.
#[implement(IMMNotificationClient)]
struct DeviceNotification {
    default_changed: Arc<AtomicBool>,
}

impl IMMNotificationClient_Impl for DeviceNotification_Impl {
    fn OnDeviceStateChanged(
        &self,
        _device_id: &PCWSTR,
        _new_state: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _device_id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _device_id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _default_device_id: &PCWSTR,
    ) -> windows::core::Result<()> {
        if is_default_render_console(flow, role) {
            self.default_changed.store(true, Ordering::Release);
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Media::Audio::{eCapture, eCommunications, eMultimedia};

    #[test]
    fn only_default_console_render_changes_rebind_the_provider() {
        assert!(is_default_render_console(eRender, eConsole));
        assert!(!is_default_render_console(eCapture, eConsole));
        assert!(!is_default_render_console(eRender, eMultimedia));
        assert!(!is_default_render_console(eRender, eCommunications));
    }

    #[test]
    fn volume_percent_is_finite_and_bounded() {
        assert_eq!(scalar_percent(-1.0), 0);
        assert_eq!(scalar_percent(0.425), 43);
        assert_eq!(scalar_percent(2.0), 100);
        assert_eq!(scalar_percent(f32::NAN), 0);
    }

    #[test]
    #[ignore = "requires a live Windows default render endpoint"]
    fn live_default_endpoint_can_be_bound_twice() {
        let _com = ComApartment::initialize(COINIT_MULTITHREADED).unwrap();
        let mut audio = unsafe { AudioKeepAlive::setup(Arc::new(Publisher::new())) }.unwrap();
        unsafe { audio.rebind() }.unwrap();
    }
}
