//! Bindings for the experimental display-scoped capture exclusion contract introduced with
//! Universal API Contract 20 (Windows 11 26H1). Keep this isolated until the API graduates into
//! the regular `windows` crate metadata.

#![allow(non_snake_case)]

windows_core::imp::define_interface!(
    IDisplayGraphicsCaptureSession,
    IDisplayGraphicsCaptureSession_Vtbl,
    0xbb91f61b_218a_587d_8580_2701a74c0525
);

impl windows_core::RuntimeType for IDisplayGraphicsCaptureSession {
    const SIGNATURE: windows_core::imp::ConstBuffer =
        windows_core::imp::ConstBuffer::for_interface::<Self>();
}

windows_core::imp::interface_hierarchy!(
    IDisplayGraphicsCaptureSession,
    windows_core::IUnknown,
    windows_core::IInspectable
);

impl IDisplayGraphicsCaptureSession {
    pub fn set_window_exclusion_list<P0>(&self, excluded_windows: P0) -> windows_core::Result<u64>
    where
        P0: windows_core::Param<windows_collections::IIterable<windows::UI::WindowId>>,
    {
        unsafe {
            let mut iteration = 0;
            (windows_core::Interface::vtable(self).SetWindowExclusionList)(
                windows_core::Interface::as_raw(self),
                excluded_windows.param().abi(),
                &mut iteration,
            )
            .map(|| iteration)
        }
    }
}

impl windows_core::RuntimeName for IDisplayGraphicsCaptureSession {
    const NAME: &'static str = "Windows.Graphics.Capture.IDisplayGraphicsCaptureSession";
}

#[repr(C)]
#[doc(hidden)]
pub struct IDisplayGraphicsCaptureSession_Vtbl {
    pub base__: windows_core::IInspectable_Vtbl,
    pub SetWindowExclusionList: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *mut u64,
    ) -> windows_core::HRESULT,
    pub GetWindowExclusionList: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut *mut core::ffi::c_void,
    ) -> windows_core::HRESULT,
}
