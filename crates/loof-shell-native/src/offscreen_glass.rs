//! The glass pass off screen, for the tests of the host that cannot reach it.
//!
//! A device of its own, no window, no capture: a synthetic backdrop goes through the pass of the
//! product (its shader, its constants, its mip chain), and the texture it draws into is read back.
//! The content may come from a texture another device shares ([`SharedContent`]), which is how the
//! glass over the content of a GPUI window is proved without a screen.

use windows::Win32::Graphics::Direct2D::{
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_MULTI_THREADED, D2D1CreateFactory,
    ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_QUERY, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT,
    D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Query, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
};
use windows::core::Interface;

use crate::glass_pass::{self, BodyDraw, GlassPass, Layers, LiquidEdge, PassDraw, SharedContent};
use crate::material_geometry::{BodyShape, HillEdge};
use crate::material_surface::{GlassOver, GlassProbeSettings};

/// A pass on a Direct3D 11 device of its own.
pub struct OffscreenGlass {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    d2d: ID2D1DeviceContext,
    pass: Option<GlassPass>,
    /// The size of the backdrop the pass has been given.
    seeded: Option<(u32, u32)>,
    /// The adapter this device runs on, as the log of a test says it.
    pub adapter: String,
    /// The locally unique id of that adapter: two devices share textures only on the same one.
    pub luid: (u32, i32),
    /// The profile the first region rises by, samples edge to edge, and the edge that rises.
    hill: Option<(Vec<f32>, HillEdge)>,
    /// The liquid body of the first region and the edge that rises: it takes the place of
    /// the hill.
    body: Option<(BodyShape, HillEdge)>,
    /// The liquid bodies of the other regions, from the second: a Bar's islands or zones.
    more_bodies: Vec<Option<BodyShape>>,
    /// The strip warp of the first region, for the draws that cut the outline themselves.
    warp: Option<crate::material_geometry::Warp>,
}

impl OffscreenGlass {
    /// A device on the adapter `luid` names (the one the producer of a shared content runs on), or
    /// the software device when `luid` is `None`.
    pub fn new(luid: Option<(u32, i32)>) -> windows::core::Result<Self> {
        let mut device = None;
        let mut context = None;
        match luid {
            Some(luid) => {
                let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
                let mut index = 0;
                let adapter: IDXGIAdapter1 = loop {
                    let adapter = unsafe { factory.EnumAdapters1(index)? };
                    let description = unsafe { adapter.GetDesc1()? };
                    if (
                        description.AdapterLuid.LowPart,
                        description.AdapterLuid.HighPart,
                    ) == luid
                    {
                        break adapter;
                    }
                    index += 1;
                };
                unsafe {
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
                    )?;
                }
            }
            None => unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    Default::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )?;
            },
        }
        let device: ID3D11Device = device.expect("D3D11CreateDevice succeeded without a device");
        let context = context.expect("D3D11CreateDevice succeeded without a context");
        let dxgi: IDXGIDevice = device.cast()?;
        let description = unsafe { dxgi.GetAdapter()?.GetDesc()? };
        let length = description
            .Description
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(description.Description.len());
        let adapter = String::from_utf16_lossy(&description.Description[..length]);
        let factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
        let d2d = unsafe {
            factory
                .CreateDevice(&dxgi)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?
        };
        Ok(Self {
            device,
            context,
            d2d,
            pass: None,
            seeded: None,
            adapter,
            luid: (
                description.AdapterLuid.LowPart,
                description.AdapterLuid.HighPart,
            ),
            hill: None,
            body: None,
            more_bodies: Vec::new(),
            warp: None,
        })
    }

    /// Has the first region of the next draws rise by `heights` along `side`, or stop.
    pub fn set_hill(&mut self, hill: Option<(Vec<f32>, HillEdge)>) {
        self.hill = hill;
    }

    /// Has the first region of the next draws follow a liquid body, or stop.
    pub fn set_body(&mut self, body: Option<(BodyShape, HillEdge)>) {
        self.body = body;
    }

    /// Has the regions after the first follow liquid bodies of their own: `bodies[i]` is
    /// the body of region `i + 1`, in the frame of its top edge. Empty: none.
    pub fn set_more_bodies(&mut self, bodies: Vec<Option<BodyShape>>) {
        self.more_bodies = bodies;
    }

    /// Has the first region of the next draws warped toward its origin, or stop. Only a draw
    /// with `coverage` shows it.
    pub fn set_warp(&mut self, warp: Option<crate::material_geometry::Warp>) {
        self.warp = warp;
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// What the pass has taken from a shared content so far.
    pub fn shared_stats(&self) -> Option<crate::SharedStats> {
        self.pass.as_ref().map(|pass| pass.shared_stats)
    }

    /// Gives the pass its backdrop: premultiplied or opaque BGRA, `width` x `height`.
    pub fn set_backdrop(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
    ) -> windows::core::Result<()> {
        assert_eq!(bgra.len(), (width * height * 4) as usize, "backdrop size");
        let mut texture = None;
        unsafe {
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: bgra.as_ptr().cast(),
                    SysMemPitch: width * 4,
                    SysMemSlicePitch: 0,
                }),
                Some(&mut texture),
            )?;
        }
        let frame: ID3D11Texture2D = texture.expect("backdrop texture");
        // The pass keeps its own copy of the frame: it is made here, drawn once, and kept.
        let regions: [([f32; 4], [f32; 4]); 0] = [];
        glass_pass::draw(
            &mut self.pass,
            &self.d2d,
            Some(&frame),
            &PassDraw {
                size: (1, 1),
                origin: (0.0, 0.0),
                screen: (0.0, 0.0),
                glass: GlassProbeSettings::DEFAULT,
                regions: &regions,
            },
        )?;
        self.seeded = Some((width, height));
        Ok(())
    }

    /// Draws `regions` (client pixels and radii) of a window of `size` that stands at `origin` of
    /// the backdrop, the glass over the content when `over` is given, and reads the texture of the
    /// pass back: premultiplied BGRA, `size.0 * size.1 * 4` bytes. `coverage` has the shader cut the
    /// outline itself and write its coverage as alpha.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        size: (u32, u32),
        origin: (f32, f32),
        regions: &[([f32; 4], [f32; 4])],
        glass: GlassProbeSettings,
        over: Option<GlassOver>,
        shared: Option<SharedContent>,
        coverage: bool,
    ) -> windows::core::Result<Vec<u8>> {
        assert!(self.seeded.is_some(), "the backdrop comes first");
        self.draw_only(size, origin, regions, glass, over, shared, coverage)?;
        self.read_target()
    }

    /// [`Self::draw`] without the readback: the cost of a frame.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_only(
        &mut self,
        size: (u32, u32),
        origin: (f32, f32),
        regions: &[([f32; 4], [f32; 4])],
        glass: GlassProbeSettings,
        over: Option<GlassOver>,
        shared: Option<SharedContent>,
        coverage: bool,
    ) -> windows::core::Result<()> {
        let pass_draw = PassDraw {
            size,
            origin,
            screen: origin,
            glass,
            regions,
        };
        let hill = self.hill.take();
        let body = self.body.take();
        let liquid = hill
            .as_ref()
            .filter(|_| body.is_none())
            .map(|(heights, side)| LiquidEdge {
                heights,
                scale: 1.0,
                side: *side,
                first_only: true,
            });
        let more_bodies = std::mem::take(&mut self.more_bodies);
        let more_draws: Vec<Option<BodyDraw>> = more_bodies
            .iter()
            .map(|shape| {
                shape
                    .as_ref()
                    .map(|shape| body_draw_of(shape, HillEdge::Top))
            })
            .collect();
        let any_more = more_draws.iter().any(Option::is_some);
        let body_draw = body
            .as_ref()
            .map(|(shape, edge)| body_draw_of(shape, *edge));
        let result = match over {
            Some(over) => glass_pass::draw_layered(
                &mut self.pass,
                &self.d2d,
                None,
                &pass_draw,
                Some(0.0),
                &Layers {
                    content: None,
                    tint: over.tint,
                    layering: true,
                    lights_on_content: false,
                    coverage,
                    liquid,
                    content_lens: over.content_lens,
                    content_tone: over.content_tone,
                    content_on_top: over.content_on_top,
                    shared,
                    body: body_draw,
                    more_bodies: &more_draws,
                    warp: self.warp,
                },
                &mut |_| {},
            ),
            // The glass under its content with a body: the glass as it is, its outline cut by the
            // pass, as the material surface draws it.
            None if body_draw.is_some() || any_more => glass_pass::draw_layered(
                &mut self.pass,
                &self.d2d,
                None,
                &pass_draw,
                Some(0.0),
                &Layers {
                    content: None,
                    tint: [0.0; 4],
                    layering: false,
                    lights_on_content: false,
                    coverage: true,
                    liquid: None,
                    content_lens: 1.0,
                    content_tone: 0.0,
                    content_on_top: false,
                    shared: None,
                    body: body_draw,
                    more_bodies: &more_draws,
                    warp: self.warp,
                },
                &mut |_| {},
            ),
            None => glass_pass::draw_at(&mut self.pass, &self.d2d, None, &pass_draw, Some(0.0)),
        };
        drop(more_draws);
        self.hill = hill;
        self.body = body;
        self.more_bodies = more_bodies;
        result.map(|_| ())
    }

    pub fn context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    /// The content as the pass saw it (premultiplied BGRA), read back; `None` before it had one.
    pub fn read_content(&self) -> Option<windows::core::Result<Vec<u8>>> {
        let texture = self.pass.as_ref().and_then(GlassPass::content_texture)?;
        Some(read_texture(&self.device, &self.context, &texture))
    }

    /// The texture the pass draws into, read back.
    pub fn read_target(&self) -> windows::core::Result<Vec<u8>> {
        let texture = self
            .pass
            .as_ref()
            .and_then(GlassPass::target_texture)
            .expect("the pass has drawn");
        read_texture(&self.device, &self.context, &texture)
    }
}

/// What the pass draws of a body in the frame of `edge`.
fn body_draw_of(shape: &BodyShape, edge: HillEdge) -> BodyDraw<'_> {
    BodyDraw {
        ring: &shape.ring,
        edge,
        thickness: &shape.thickness,
        grid: shape.grid,
        origin: shape.origin,
        cell: shape.cell,
        lens: shape.optics[0],
        swell: shape.optics[1],
        glint: shape.optics[2],
        lens_max: shape.optics[3],
    }
}

/// A texture of `device` read back, rows without padding.
pub fn read_texture(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
) -> windows::core::Result<Vec<u8>> {
    let mut description = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut description) };
    let mut staging = None;
    unsafe {
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..description
            },
            None,
            Some(&mut staging),
        )?;
    }
    let staging: ID3D11Texture2D = staging.expect("staging texture");
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let (width, height) = (description.Width as usize, description.Height as usize);
    let mut bytes = Vec::with_capacity(width * height * 4);
    unsafe {
        context.CopyResource(&staging, texture);
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        for row in 0..height {
            let start = (mapped.pData as *const u8).add(row * mapped.RowPitch as usize);
            bytes.extend_from_slice(std::slice::from_raw_parts(start, width * 4));
        }
        context.Unmap(&staging, 0);
    }
    Ok(bytes)
}

/// Runs `work` and tells how long the GPU of `device` spent on what it queued, microseconds. The
/// work must queue its commands on the immediate context of `device`.
pub fn gpu_micros<T>(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    work: impl FnOnce() -> T,
) -> windows::core::Result<(T, f64)> {
    let query = |kind: D3D11_QUERY| -> windows::core::Result<ID3D11Query> {
        let mut query = None;
        unsafe {
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: kind,
                    MiscFlags: 0,
                },
                Some(&mut query),
            )?;
        }
        Ok(query.expect("query"))
    };
    let disjoint = query(D3D11_QUERY_TIMESTAMP_DISJOINT)?;
    let start = query(D3D11_QUERY_TIMESTAMP)?;
    let end = query(D3D11_QUERY_TIMESTAMP)?;
    unsafe {
        context.Begin(&disjoint);
        context.End(&start);
    }
    let result = work();
    unsafe {
        context.End(&end);
        context.End(&disjoint);
    }
    // `GetData` answers S_FALSE while the GPU is not there yet, which `Result` reads as done: the
    // data is polled until it is not zero (a timestamp, a frequency).
    let poll =
        |query: &ID3D11Query, size: usize, out: *mut std::ffi::c_void, done: &dyn Fn() -> bool| {
            while !done() {
                let _ = unsafe { context.GetData(query, Some(out), size as u32, 0) };
                std::thread::yield_now();
            }
        };
    let mut frequency = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
    let frequency_ptr = &mut frequency as *mut D3D11_QUERY_DATA_TIMESTAMP_DISJOINT;
    poll(
        &disjoint,
        std::mem::size_of::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>(),
        frequency_ptr.cast(),
        // SAFETY: the pointer is to a local that outlives the closure.
        &|| unsafe { (*frequency_ptr).Frequency != 0 },
    );
    let (mut before, mut after) = (0u64, 0u64);
    let (before_ptr, after_ptr) = (&mut before as *mut u64, &mut after as *mut u64);
    // SAFETY: the pointers are to locals that outlive the closures.
    poll(&start, 8, before_ptr.cast(), &|| unsafe {
        *before_ptr != 0
    });
    poll(&end, 8, after_ptr.cast(), &|| unsafe { *after_ptr != 0 });
    let micros = if frequency.Disjoint.as_bool() {
        f64::NAN
    } else {
        (after - before) as f64 * 1_000_000.0 / frequency.Frequency as f64
    };
    Ok((result, micros))
}
