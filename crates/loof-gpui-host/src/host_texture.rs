//! Textures of the host painted by GPUI as content.
//!
//! GPUI draws images from its own atlas. A picture the host makes on the renderer's device (the
//! capture of the window previews' thumbnails) is painted through a slot instead: the host gives
//! the view of its texture for a slot, and an element paints a part of that slot as it would an
//! image, under its content mask, with its corners, its opacity and its group (patch 16 of the
//! bridge). What is painted is in the frame GPUI presents, so it is in the image the glass bends
//! and recomposes (`content_bridge`), like the rest of the content.
//!
//! The views belong to the renderer's device: they are withdrawn when it is lost.

use gpui::{Bounds, Corners, DevicePixels, Pixels, Window};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::core::Interface;

/// The slot of the window previews' thumbnails.
pub const THUMBNAILS: u32 = 1;

/// Gives the texture painted for `slot` from the next frame on, or withdraws it (UI thread).
pub fn set(slot: u32, view: Option<&ID3D11ShaderResourceView>) {
    let raw = view.map_or(std::ptr::null_mut(), Interface::as_raw);
    // SAFETY: null or a live view, which GPUI takes its own reference of.
    unsafe { Window::loof_set_host_texture(slot, raw) };
}

/// Paints the part `source` (pixels of the texture) of the texture of `slot` in `bounds`. Paint
/// phase only; nothing is drawn while the slot has no texture.
pub fn paint(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    slot: u32,
    source: Bounds<DevicePixels>,
) {
    window.loof_paint_host_texture(bounds, corner_radii, slot, source, false);
}

/// The frame GPUI last drew for `hwnd`: its size and its BGRA pixels.
#[cfg(test)]
pub(crate) fn frame(hwnd: isize) -> (u32, u32, Vec<u8>) {
    let chain = crate::presentation::chain_of(hwnd).expect("the swap chain");
    // SAFETY: Direct3D 11 calls on the renderer's device, on its thread.
    unsafe {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_STAGING, ID3D11Device, ID3D11Texture2D,
        };
        let buffer: ID3D11Texture2D = chain.GetBuffer(0).expect("buffer");
        let device: ID3D11Device = buffer.GetDevice().expect("device");
        let context = device.GetImmediateContext().expect("context");
        let mut description = D3D11_TEXTURE2D_DESC::default();
        buffer.GetDesc(&mut description);
        let mut staging = None;
        device
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                    ..description
                },
                None,
                Some(&mut staging),
            )
            .expect("staging");
        let staging: ID3D11Texture2D = staging.expect("staging");
        context.CopyResource(&staging, &buffer);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .expect("map");
        let pitch = mapped.RowPitch as usize;
        let mut pixels =
            Vec::with_capacity(description.Width as usize * description.Height as usize * 4);
        for row in 0..description.Height as usize {
            pixels.extend_from_slice(std::slice::from_raw_parts(
                mapped.pData.cast::<u8>().add(row * pitch),
                description.Width as usize * 4,
            ));
        }
        context.Unmap(&staging, 0);
        (description.Width, description.Height, pixels)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use gpui::{
        AppContext, Application, Context, IntoElement, ParentElement, Render, Styled,
        WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, canvas, div, point,
        px, rgb, size,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
        ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    use super::*;

    const SLOT: u32 = 7;
    /// The texture: its left half red, its right half green.
    const TEXTURE: (u32, u32) = (64, 32);
    /// Where its right half is painted, logical pixels, and the width its mask leaves of it.
    const BOX: (f32, f32, f32, f32) = (20., 20., 100., 60.);
    const MASKED: f32 = 80.;
    const RADIUS: f32 = 16.;

    struct Probe;

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(rgb(0x000000)).child(
                div()
                    .absolute()
                    .left(px(BOX.0))
                    .top(px(BOX.1))
                    .w(px(MASKED))
                    .h(px(BOX.3))
                    .overflow_hidden()
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            |_, bounds, window, _| {
                                paint(
                                    window,
                                    Bounds::new(bounds.origin, size(px(BOX.2), px(BOX.3))),
                                    Corners::all(px(RADIUS)),
                                    SLOT,
                                    Bounds::new(
                                        point(DevicePixels(TEXTURE.0 as i32 / 2), DevicePixels(0)),
                                        size(
                                            DevicePixels(TEXTURE.0 as i32 / 2),
                                            DevicePixels(TEXTURE.1 as i32),
                                        ),
                                    ),
                                );
                            },
                        )
                        .w(px(BOX.2))
                        .h(px(BOX.3)),
                    ),
            )
        }
    }

    /// The red and green texture on `device`, and its view.
    fn texture(device: &ID3D11Device) -> ID3D11ShaderResourceView {
        let mut pixels: Vec<u8> = Vec::with_capacity((TEXTURE.0 * TEXTURE.1 * 4) as usize);
        for _ in 0..TEXTURE.1 {
            for x in 0..TEXTURE.0 {
                let bgra = if x < TEXTURE.0 / 2 {
                    [0, 0, 255, 255]
                } else {
                    [0, 255, 0, 255]
                };
                pixels.extend_from_slice(&bgra);
            }
        }
        let (mut made, mut view) = (None, None);
        // SAFETY: Direct3D 11 calls on the renderer's device, on its thread; `pixels` outlives them.
        unsafe {
            device
                .CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: TEXTURE.0,
                        Height: TEXTURE.1,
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
                    None,
                    Some(&mut made),
                )
                .expect("a texture");
            let made: ID3D11Texture2D = made.expect("a texture");
            device
                .GetImmediateContext()
                .expect("context")
                .UpdateSubresource(&made, 0, None, pixels.as_ptr().cast(), TEXTURE.0 * 4, 0);
            device
                .CreateShaderResourceView(&made, None, Some(&mut view))
                .expect("a view");
        }
        view.expect("a view")
    }

    /// A texture of the host is in the frame GPUI draws: the part asked, where asked, cut by the
    /// content mask and by its corners; and gone once withdrawn.
    #[test]
    #[ignore = "opens a GPUI window outside every screen; one per process"]
    fn a_texture_of_the_host_is_painted_as_content_under_its_mask_and_corners() {
        type Seen = Vec<(String, [u8; 3])>;
        let report: Rc<RefCell<Seen>> = Rc::default();
        let seen = report.clone();
        Application::new().run(move |cx| {
            std::mem::forget(crate::presentation::register().expect("presentation"));
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.), px(0.)),
                            size(px(200.), px(120.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Transparent,
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| Probe),
                )
                .expect("window");
            cx.spawn(async move |cx| {
                let draw = async |cx: &mut gpui::AsyncApp| {
                    // Three buffers in the swap chain: each holds the picture after this many.
                    for _ in 0..6 {
                        let _ = handle.update(cx, |_, window, _| window.refresh());
                        cx.background_executor()
                            .timer(Duration::from_millis(120))
                            .await;
                    }
                };
                for _ in 0..2 {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, (200., 120.))
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                }
                let (hwnd, scale) = handle
                    .update(cx, |_, window, _| {
                        (
                            crate::native::hwnd_of(window).expect("hwnd") as isize,
                            window.scale_factor(),
                        )
                    })
                    .expect("window");
                let chain = crate::presentation::chain_of(hwnd).expect("the swap chain");
                // SAFETY: the device of the renderer, read from its swap chain on its thread.
                let device: ID3D11Device = unsafe {
                    chain
                        .GetBuffer::<ID3D11Texture2D>(0)
                        .and_then(|buffer| buffer.GetDevice())
                }
                .expect("device");
                set(SLOT, Some(&texture(&device)));
                draw(cx).await;
                let (width, _, pixels) = frame(hwnd);
                let at = |x: f32, y: f32| {
                    let index = ((y * scale) as usize * width as usize + (x * scale) as usize) * 4;
                    [pixels[index + 2], pixels[index + 1], pixels[index]]
                };
                {
                    let mut seen = seen.borrow_mut();
                    seen.push(("middle".into(), at(BOX.0 + 40., BOX.1 + 30.)));
                    seen.push(("left edge".into(), at(BOX.0 + 2., BOX.1 + 30.)));
                    seen.push(("corner".into(), at(BOX.0 + 1., BOX.1 + 1.)));
                    seen.push(("masked".into(), at(BOX.0 + MASKED + 6., BOX.1 + 30.)));
                    seen.push(("outside".into(), at(BOX.0 - 6., BOX.1 + 30.)));
                }
                set(SLOT, None);
                draw(cx).await;
                let (width, _, pixels) = frame(hwnd);
                let index = (((BOX.1 + 30.) * scale) as usize * width as usize
                    + ((BOX.0 + 40.) * scale) as usize)
                    * 4;
                seen.borrow_mut().push((
                    "withdrawn".into(),
                    [pixels[index + 2], pixels[index + 1], pixels[index]],
                ));
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let seen = report.borrow().clone();
        eprintln!("[host texture] {seen:?}");
        let of = |name: &str| {
            seen.iter()
                .find(|(label, _)| label == name)
                .unwrap_or_else(|| panic!("the scenario did not reach `{name}`"))
                .1
        };
        let (green, black) = ([0, 255, 0], [0, 0, 0]);
        assert_eq!(
            of("middle"),
            green,
            "the right half of the texture, in its box"
        );
        assert_eq!(
            of("left edge"),
            green,
            "the part asked starts at the box's edge"
        );
        assert_eq!(of("corner"), black, "the corner is rounded");
        assert_eq!(of("masked"), black, "the content mask cuts it");
        assert_eq!(of("outside"), black);
        assert_eq!(of("withdrawn"), black, "nothing is drawn once withdrawn");
    }
}
