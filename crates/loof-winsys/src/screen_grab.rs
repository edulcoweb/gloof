//! One picture of a rectangle of the composed screen (DXGI desktop duplication), for the still
//! picture that holds the place of a window restored from its icon (flight). Unlike a GDI
//! copy or `PrintWindow`, it has the colors the user sees: a thumbnail of a window drawn on a
//! backdrop material (Mica) renders lighter through those (measured on Notepad: `#444444` printed
//! for `#202020` on screen).
//!
//! On an HDR screen, the 8-bit duplication is tone-mapped and does not come back to what was
//! shown (measured: a `#0f0f0f` taken and shown again reads `#030303`): the picture is then taken
//! in scRGB (16-bit float) and brought back to the SDR values DWM was given, through the screen's
//! SDR white level.
//!
//! Prepared ahead (device and duplication: tens of milliseconds, during the flight), taken once.
//! The device's context is not shared: prepare and take on one thread.

use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_OUTDUPL_FRAME_INFO, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5,
    IDXGIOutputDuplication, IDXGIResource,
};
use windows::core::Interface;

use crate::flight::{Picture, Rect};

/// How long a take waits for the composed frame.
const WAIT_MS: u32 = 100;

pub(crate) struct Grab {
    duplication: IDXGIOutputDuplication,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    /// The rectangle, relative to its output.
    area: D3D11_BOX,
    /// scRGB → SDR: the factor that brings the SDR white back to 1 (`None`: 8-bit picture).
    hdr: Option<f32>,
}

impl Grab {
    /// Prepares a grab of `rect` (physical pixels), which one monitor must hold whole. `None` when
    /// the duplication is refused (another session's desktop, a rotated screen, no adapter).
    pub(crate) fn prepare(rect: Rect) -> Option<Self> {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return None;
        }
        // SAFETY: COM objects made and kept here; descriptors are local.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            let mut adapter_index = 0;
            while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
                adapter_index += 1;
                let mut output_index = 0;
                while let Ok(output) = adapter.EnumOutputs(output_index) {
                    output_index += 1;
                    let Ok(desc) = output.GetDesc() else {
                        continue;
                    };
                    let screen = desc.DesktopCoordinates;
                    let holds = rect.left >= screen.left
                        && rect.top >= screen.top
                        && rect.right <= screen.right
                        && rect.bottom <= screen.bottom;
                    if !holds {
                        continue;
                    }
                    if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                        && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
                    {
                        return None;
                    }
                    let mut device: Option<ID3D11Device> = None;
                    let mut context: Option<ID3D11DeviceContext> = None;
                    D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        Default::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                    .ok()?;
                    let (device, context) = (device?, context?);
                    let output: IDXGIOutput1 = output.cast().ok()?;
                    // scRGB first: what an HDR screen composes in; the 8-bit format otherwise.
                    let formats = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM];
                    let duplication = match output.cast::<IDXGIOutput5>() {
                        Ok(output5) => output5.DuplicateOutput1(&device, 0, &formats),
                        Err(_) => output.DuplicateOutput(&device),
                    };
                    let duplication = match duplication {
                        Ok(duplication) => duplication,
                        Err(e) => {
                            crate::flight::trace(|| format!("duplication refused: {e}"));
                            return None;
                        }
                    };
                    let format: DXGI_FORMAT = duplication.GetDesc().ModeDesc.Format;
                    let hdr = if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
                        Some(sdr_white_scale(&desc.DeviceName).unwrap_or(1.))
                    } else if format == DXGI_FORMAT_B8G8R8A8_UNORM {
                        None
                    } else {
                        return None;
                    };
                    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: width as u32,
                        Height: height as u32,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: format,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                    };
                    let mut staging = None;
                    device
                        .CreateTexture2D(&desc, None, Some(&mut staging))
                        .ok()?;
                    let area = D3D11_BOX {
                        left: (rect.left - screen.left) as u32,
                        top: (rect.top - screen.top) as u32,
                        front: 0,
                        right: (rect.right - screen.left) as u32,
                        bottom: (rect.bottom - screen.top) as u32,
                        back: 1,
                    };
                    return Some(Self {
                        duplication,
                        context,
                        staging: staging?,
                        area,
                        hdr,
                    });
                }
            }
            None
        }
    }

    /// The rectangle as composed now (the first frame of a duplication is the screen's current
    /// picture).
    pub(crate) fn take(&self) -> Option<Picture> {
        let width = (self.area.right - self.area.left) as i32;
        let height = (self.area.bottom - self.area.top) as i32;
        // SAFETY: the objects prepared above, on their thread; the mapped memory is read within
        // its row pitch and unmapped before return.
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            if let Err(e) = self
                .duplication
                .AcquireNextFrame(WAIT_MS, &mut info, &mut resource)
            {
                crate::flight::trace(|| format!("no composed frame: {e}"));
                return None;
            }
            let copied = resource
                .and_then(|resource| resource.cast::<ID3D11Texture2D>().ok())
                .map(|texture| {
                    self.context.CopySubresourceRegion(
                        &self.staging,
                        0,
                        0,
                        0,
                        0,
                        &texture,
                        0,
                        Some(&self.area),
                    );
                });
            let _ = self.duplication.ReleaseFrame();
            copied?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
            let mut pixels = Vec::with_capacity((width * height) as usize);
            match self.hdr {
                None => {
                    let pitch = mapped.RowPitch as usize / 4;
                    let rows = std::slice::from_raw_parts(
                        mapped.pData as *const u32,
                        pitch * height as usize,
                    );
                    for row in rows.chunks(pitch).take(height as usize) {
                        pixels.extend_from_slice(&row[..width as usize]);
                    }
                }
                Some(scale) => {
                    let pitch = mapped.RowPitch as usize / 2;
                    let rows = std::slice::from_raw_parts(
                        mapped.pData as *const u16,
                        pitch * height as usize,
                    );
                    let table = srgb_table();
                    for row in rows.chunks(pitch).take(height as usize) {
                        for px in row[..width as usize * 4].chunks(4) {
                            let channel = |half: u16| encode(&table, half_to_f32(half) * scale);
                            pixels.push(
                                0xff00_0000
                                    | channel(px[0]) << 16
                                    | channel(px[1]) << 8
                                    | channel(px[2]),
                            );
                        }
                    }
                }
            }
            self.context.Unmap(&self.staging, 0);
            Some(Picture {
                width,
                height,
                pixels,
            })
        }
    }
}

/// Every output (its desktop rectangle) and whether it shows HDR: DWM blends the flights' shadow
/// texture differently there (`flight::shadow`). A millisecond or so: not on a flight's way.
pub(crate) fn hdr_outputs() -> Vec<(Rect, bool)> {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
    use windows::Win32::Graphics::Dxgi::IDXGIOutput6;
    let mut found = Vec::new();
    // SAFETY: read-only DXGI queries on objects made here.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return found;
        };
        let mut adapter_index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
            adapter_index += 1;
            let mut output_index = 0;
            while let Ok(output) = adapter.EnumOutputs(output_index) {
                output_index += 1;
                let Ok(desc) = output.cast::<IDXGIOutput6>().and_then(|o| o.GetDesc1()) else {
                    continue;
                };
                found.push((
                    desc.DesktopCoordinates.into(),
                    desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
                ));
            }
        }
    }
    found
}

/// A 16-bit float (IEEE half) as an `f32`.
fn half_to_f32(half: u16) -> f32 {
    let sign = if half & 0x8000 != 0 { -1. } else { 1. };
    let exponent = i32::from((half >> 10) & 0x1f);
    let mantissa = f32::from(half & 0x3ff);
    sign * match exponent {
        0 => mantissa * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1. + mantissa / 1024.) * 2f32.powi(exponent - 15),
    }
}

/// The linear values halfway between consecutive 8-bit sRGB values: `encode` looks a linear
/// value up among them.
fn srgb_table() -> [f32; 255] {
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    std::array::from_fn(|k| linear((k as f32 + 0.5) / 255.))
}

/// The 8-bit sRGB value of a linear value (clamped to 0 → 1).
fn encode(table: &[f32; 255], linear: f32) -> u32 {
    table.partition_point(|edge| *edge < linear) as u32
}

/// scRGB → SDR factor of the screen whose GDI device is `device` (`\\.\DISPLAY1`): DWM shows
/// an SDR value at `SDRWhiteLevel / 1000` times the scRGB white (80 nits).
fn sdr_white_scale(device: &[u16]) -> Option<f32> {
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
        QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows::Win32::Foundation::ERROR_SUCCESS;

    let device = &device[..device.iter().position(|unit| *unit == 0)?];
    let (mut path_count, mut mode_count) = (0u32, 0u32);
    // SAFETY: both counts are local.
    if unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
    } != ERROR_SUCCESS
    {
        return None;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![
        // SAFETY: a plain C structure, all zero is a valid value.
        unsafe { std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>() };
        mode_count as usize
    ];
    // SAFETY: the arrays hold the counts passed with them.
    let status = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    paths.truncate(path_count as usize);
    paths.iter().find_map(|path| {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        source.header.adapterId = path.sourceInfo.adapterId;
        source.header.id = path.sourceInfo.id;
        // SAFETY: the header announces the size of the structure that holds it.
        if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } != 0 {
            return None;
        }
        let name = &source.viewGdiDeviceName;
        let name = &name[..name
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(name.len())];
        if name != device {
            return None;
        }
        let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
        white.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
        white.header.size = size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32;
        white.header.adapterId = path.targetInfo.adapterId;
        white.header.id = path.targetInfo.id;
        // SAFETY: the header announces the size of the structure that holds it.
        if unsafe { DisplayConfigGetDeviceInfo(&mut white.header) } != 0 || white.SDRWhiteLevel == 0
        {
            return None;
        }
        Some(1_000. / white.SDRWhiteLevel as f32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_read_as_floats() {
        assert_eq!(half_to_f32(0x3c00), 1.);
        assert_eq!(half_to_f32(0x0000), 0.);
        assert_eq!(half_to_f32(0xc000), -2.);
        assert_eq!(half_to_f32(0x3800), 0.5);
    }

    #[test]
    fn linear_values_come_back_to_their_srgb_values() {
        let table = srgb_table();
        assert_eq!(encode(&table, 0.), 0);
        assert_eq!(encode(&table, -1.), 0);
        assert_eq!(encode(&table, 1.), 255);
        assert_eq!(encode(&table, 7.), 255);
        // #202020 on screen: linear 0.0144.
        assert_eq!(encode(&table, 0.014_444), 32);
        // Every 8-bit value survives the round trip.
        for k in 0..=255u32 {
            let v = k as f32 / 255.;
            let linear = if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            };
            assert_eq!(encode(&table, linear), k);
        }
    }
}
