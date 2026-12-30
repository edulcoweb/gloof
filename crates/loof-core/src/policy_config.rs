//! `IPolicyConfig`: the interface Windows' own Sound settings use to change the default audio
//! output. It is **not documented**: its identifiers and the order of its methods are the
//! ones every tool that switches outputs relies on (EarTrumpet, SoundSwitch, AudioDeviceCmdlets)
//! and have held since Windows 7. Everything about it stays in this module.
//!
//! The owner accepted the risk with a fallback: when the class cannot be
//! created or the call fails, the Volume Flyout shows its outputs read-only and leads to Sound
//! settings. Nothing else in gloof depends on this interface.
//!
//! # Safety
//!
//! A COM interface is a table of function pointers; calling a slot through the wrong signature is
//! undefined behaviour. Only [`IPolicyConfig::SetDefaultEndpoint`] is ever called. The ten slots
//! before it are declared so that it lands at the right offset (eleventh method after
//! `IUnknown`); their parameter lists are opaque and they are never called. The caller must have
//! initialized COM on its thread.

// The slots keep the names of the COM interface, like every binding of the `windows` crate.
#![allow(non_snake_case)]

use windows::Win32::Media::Audio::{ERole, eCommunications, eConsole, eMultimedia};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{GUID, HRESULT, PCWSTR};

/// `CPolicyConfigClient`.
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// The Windows 7+ `IPolicyConfig` (`f8679f50-850a-41cf-9c72-430f290290c8`).
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows_core::IUnknown {
    // Slots 1–10: never called, declared only for the offset of `SetDefaultEndpoint`.
    unsafe fn GetMixFormat(&self, device: PCWSTR, format: *mut *mut core::ffi::c_void) -> HRESULT;
    unsafe fn GetDeviceFormat(
        &self,
        device: PCWSTR,
        default: i32,
        format: *mut *mut core::ffi::c_void,
    ) -> HRESULT;
    unsafe fn ResetDeviceFormat(&self, device: PCWSTR) -> HRESULT;
    unsafe fn SetDeviceFormat(
        &self,
        device: PCWSTR,
        endpoint: *mut core::ffi::c_void,
        mix: *mut core::ffi::c_void,
    ) -> HRESULT;
    unsafe fn GetProcessingPeriod(
        &self,
        device: PCWSTR,
        default: i32,
        default_period: *mut i64,
        minimum_period: *mut i64,
    ) -> HRESULT;
    unsafe fn SetProcessingPeriod(&self, device: PCWSTR, period: *mut i64) -> HRESULT;
    unsafe fn GetShareMode(&self, device: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
    unsafe fn SetShareMode(&self, device: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
    unsafe fn GetPropertyValue(
        &self,
        device: PCWSTR,
        key: *const core::ffi::c_void,
        value: *mut core::ffi::c_void,
    ) -> HRESULT;
    unsafe fn SetPropertyValue(
        &self,
        device: PCWSTR,
        key: *const core::ffi::c_void,
        value: *mut core::ffi::c_void,
    ) -> HRESULT;
    /// Slot 11: makes `device` (an endpoint id) the default output for `role`.
    unsafe fn SetDefaultEndpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
    unsafe fn SetEndpointVisibility(&self, device: PCWSTR, visible: i32) -> HRESULT;
}

fn client() -> windows::core::Result<IPolicyConfig> {
    // SAFETY: a plain class activation; COM is initialized by the caller (module contract).
    unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }
}

/// Windows provides the interface: outputs can be switched from gloof.
pub fn available() -> bool {
    client().is_ok()
}

/// Makes the endpoint `id` the default output for the console, multimedia and communications
/// roles, as Sound settings does. The caller checks that `id` names an active output.
pub fn set_default_endpoint(id: &str) -> Result<(), String> {
    let policy = client().map_err(|error| format!("IPolicyConfig unavailable: {error}"))?;
    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    for role in [eConsole, eMultimedia, eCommunications] {
        // SAFETY: slot 11 of the interface (module contract); `wide` is a NUL-terminated endpoint
        // id that outlives the call, and `role` is a valid ERole value.
        unsafe { policy.SetDefaultEndpoint(PCWSTR(wide.as_ptr()), role) }
            .ok()
            .map_err(|error| format!("SetDefaultEndpoint refused: {error}"))?;
    }
    Ok(())
}
