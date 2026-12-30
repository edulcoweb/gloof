//! The glass over the content of the Bar: the in-process proof.
//!
//! The Bar is drawn in a transparent window parked outside every screen, with the host's own
//! presentation and the content bridge on (the band paints no colour: the glass lays it). The frame
//! GPUI presents is copied into a texture shared with a second Direct3D device, which runs the glass
//! pass over a synthetic backdrop. What the pass drew is read back and written as pictures; nothing
//! of the screen is read or shown. One test per process, under a profile of its own:
//! `LOOF_PROFILE=bar-over LOOF_CONTENT_OVER_OUT=<folder> cargo test the_text_of_the_bar_band -- --ignored --nocapture`
//! (and `the_text_of_the_bar_zones`).

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AppContext, Application, Bounds, Context, IntoElement, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, px,
};
use loof_shell_native::SharedContent;
use loof_shell_native::material_surface::{ContentSink, GlassOver};
use loof_shell_native::offscreen_glass::{OffscreenGlass, gpu_micros};

use super::*;

const OUT_ENV: &str = "LOOF_CONTENT_OVER_OUT";

/// The window of the Bar, physical pixels: a full-width Bar of a 2560 px screen.
const PHYSICAL: (f32, f32) = (2_560., 40.);

struct Host(gpui::Entity<Bar>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// An opaque backdrop: a colour gradient with stripes and a grid, so the lens has lines to bend.
pub(super) fn backdrop(width: u32, height: u32) -> Vec<u8> {
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let mut color = [
                60.0 + 160.0 * u,
                90.0 + 100.0 * (1.0 - v),
                200.0 - 150.0 * u,
            ];
            if (x + y) % 40 < 3 {
                color = [250.0, 230.0, 60.0];
            }
            if x % 64 == 0 || y % 32 == 0 {
                color = [255.0, 255.0, 255.0];
            }
            bgra.extend_from_slice(&[color[2] as u8, color[1] as u8, color[0] as u8, 255]);
        }
    }
    bgra
}

/// `over` (premultiplied BGRA) laid on `under` (opaque BGRA), as RGBA.
pub(super) fn laid(under: &[u8], over: &[u8]) -> Vec<u8> {
    under
        .chunks_exact(4)
        .zip(over.chunks_exact(4))
        .flat_map(|(under, over)| {
            let keep = 255 - u32::from(over[3]);
            let mix = |at: usize| {
                (u32::from(over[at]) + u32::from(under[at]) * keep / 255).min(255) as u8
            };
            [mix(2), mix(1), mix(0), 255]
        })
        .collect()
}

pub(super) fn write_png(folder: &Path, name: &str, width: u32, height: u32, rgba: &[u8]) {
    let file = std::fs::File::create(folder.join(name)).expect("picture file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("png header")
        .write_image_data(rgba)
        .expect("png data");
}

/// The columns `left..right` of an RGBA picture `width` wide, each pixel made `zoom` times larger.
pub(super) fn zoomed(
    rgba: &[u8],
    width: u32,
    height: u32,
    left: u32,
    right: u32,
    zoom: u32,
) -> (u32, Vec<u8>) {
    let (left, right) = (left.min(width), right.min(width));
    let columns = right - left;
    let mut out = Vec::with_capacity((columns * zoom * height * zoom * 4) as usize);
    for y in 0..height {
        let mut row = Vec::with_capacity((columns * zoom * 4) as usize);
        for x in left..right {
            let at = ((y * width + x) * 4) as usize;
            for _ in 0..zoom {
                row.extend_from_slice(&rgba[at..at + 4]);
            }
        }
        for _ in 0..zoom {
            out.extend_from_slice(&row);
        }
    }
    (columns * zoom, out)
}

pub(super) fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len().max(1) as f64
}

pub(super) fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted.get(sorted.len() / 2).copied().unwrap_or(f64::NAN)
}

/// The largest distance, over `channels` colour channels, between two pixels of BGRA images.
fn distance(a: &[u8], b: &[u8], at: usize, channels: usize) -> i32 {
    (0..channels)
        .map(|c| (i32::from(a[at + c]) - i32::from(b[at + c])).abs())
        .max()
        .unwrap_or(0)
}

/// The Bar as the shell would show it, with the texts the proof looks at: labels, a workspace row,
/// the clock and two gauges.
pub(super) fn surface() -> serde_json::Value {
    serde_json::json!({
        "edge": "top",
        "start": [
            { "type": "label", "options": { "text": "Field notes, Editor" } },
            { "type": "separator" },
            { "type": "label", "options": { "text": "1  2  3  Workspaces" } }
        ],
        "center": [{ "type": "datetime", "options": {} }],
        "end": [
            { "type": "cpu" }, { "type": "ram" }, { "type": "separator" },
            { "type": "label", "options": { "text": "Aa Gg Qq 0123456789 WMwm" } }
        ]
    })
}

fn the_text_of_the_bar(zones: bool) {
    let out = std::path::PathBuf::from(
        std::env::var_os(OUT_ENV).unwrap_or_else(|| panic!("{OUT_ENV} names the output folder")),
    )
    .join(if zones { "zones" } else { "band" });
    std::fs::create_dir_all(&out).expect("output folder");
    let report = Rc::new(RefCell::new(String::new()));
    let sink_report = report.clone();
    let out_for_run = out.clone();
    Application::new().run(move |cx| {
        let report = sink_report;
        let out = out_for_run;
        std::mem::forget(crate::presentation::register().expect("presentation"));
        let (_, values) = crate::theme_captures::themes()
            .into_iter()
            .next()
            .expect("a Theme");
        let style = crate::theme_captures::style(
            &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
            &values,
        );
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(PHYSICAL.0), px(PHYSICAL.1)),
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
                |_, cx| {
                    let (commands, core) = std::sync::mpsc::channel();
                    std::mem::forget(core);
                    let bar = cx.new(|cx| {
                        let mut bar = Bar::new(
                            loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                            crate::theme_captures::icons(),
                            commands,
                            false,
                        );
                        bar.set_style(&style, true);
                        bar.without_material();
                        // The band paints no colour: a glass is over it.
                        bar.over_forced = true;
                        // A tint with some body: the glass shows through it.
                        bar.theme.background = loof_style::Rgba::new(0.07, 0.08, 0.12, 0.42);
                        if zones {
                            bar.theme.extent = loof_style::DockExtent::Content;
                        }
                        bar.configure(&surface(), true, cx);
                        let now = Instant::now();
                        bar.feed_at("cpu", serde_json::json!({ "pct": 12 }), now);
                        bar.feed_at("ram", serde_json::json!({ "pct": 48 }), now);
                        bar
                    });
                    cx.new(|_| Host(bar))
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let bar = handle
                .read_with(cx, |host, _| host.0.clone())
                .expect("the host");
            let scale = handle
                .update(cx, |_, window, _| window.scale_factor())
                .expect("window");
            // The window is as large as the screen it stands for, in physical pixels.
            let logical = (PHYSICAL.0 / scale, PHYSICAL.1 / scale);
            for _ in 0..2 {
                let _ = handle.update(cx, |_, window, _| {
                    crate::module_flyout::capture::park(window, logical)
                });
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
            }
            let hwnd = handle
                .update(cx, |_, window, _| {
                    crate::native::hwnd_of(window).expect("hwnd") as isize
                })
                .expect("window");
            let latest: Arc<Mutex<Option<SharedContent>>> = Arc::default();
            let kept = latest.clone();
            crate::content_bridge::register(
                hwnd,
                ContentSink::new(move |source| *kept.lock().unwrap() = source),
            );
            for _ in 0..8 {
                let _ = handle.update(cx, |_, window, _| window.refresh());
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
            }
            let first = crate::content_bridge::stats(hwnd);
            let mut text = format!("scale {scale}\nbridge after 8 frames: {first:?}\n");
            assert!(first.copied >= 1, "the bridge copied nothing: {first:?}");
            assert_eq!(first.failed, 0, "a copy failed");

            // ---- the glass, on a second device of the same adapter -----------------------------
            let (width, height) = first.size;
            text.push_str(&format!(
                "shared texture {width}x{height}, adapter {:?}\n",
                first.luid
            ));
            let mut glass = OffscreenGlass::new(first.luid).expect("a device on the adapter of GPUI");
            text.push_str(&format!("glass device: {} {:?}\n", glass.adapter, glass.luid));
            let screen = backdrop(width, height);
            glass.set_backdrop(&screen, width, height).expect("backdrop");
            // The regions, as the Bar computes them for its own glass.
            let (regions, tint, blur, mode) = handle
                .update(cx, |_, window, cx| {
                    {
                        let bar = bar.read(cx);
                        let geometry = if zones {
                            zone_regions(&bar.layout.borrow(), bar.filled, bar.theme.radius, scale)
                        } else {
                            let plate = bar.entrance_play().plate(Instant::now());
                            vec![bar.band_geometry(window.viewport_size(), scale, plate, Instant::now())]
                        };
                        let regions: Vec<([f32; 4], [f32; 4])> = geometry
                            .iter()
                            .map(|region| {
                                (
                                    [region.left, region.top, region.right, region.bottom],
                                    region.corner_radii(
                                        region.right - region.left,
                                        region.bottom - region.top,
                                    ),
                                )
                            })
                            .collect();
                        (
                            regions,
                            bar.theme.background,
                            bar.theme.blur_radius,
                            bar.glass_tint(),
                        )
                    }
                })
                .expect("window");
            assert_eq!(mode, tint, "the tint of the shader is the band's");
            assert!(!regions.is_empty(), "the Bar has no glass region");
            text.push_str(&format!(
                "mode {}: {} region(s) {:?}, tint {tint:?}\n",
                if zones { "zones" } else { "band" },
                regions.len(),
                regions
            ));
            // The glass of the product, in the screen's pixels as `apply_regions` sets it.
            let s = scale;
            let mut look = crate::materials::default_glass();
            look.blur_radius = (blur * s).clamp(0., 250.);
            look.refraction = (look.refraction * s).clamp(0., 60.);
            look.lens.depth = (look.lens.depth * s).clamp(0., 60.);
            look.lens.outer_ring = (look.lens.outer_ring * s).clamp(0., 20.);
            look.lens.rim_width = (look.lens.rim_width * s).clamp(0.5, 6.);
            look.motion_amount = (look.motion_amount * s).clamp(0., 40.);
            look.neon_softness = (look.neon_softness * s).clamp(0., 5.);
            look.neon_separation = (look.neon_separation * s).clamp(0., 8.);
            let tone = 1.0f32;
            text.push_str(&format!(
                "look: blur {} refraction {} depth {} rim {}; tone {tone}\n",
                look.blur_radius,
                look.refraction,
                look.lens.depth,
                look.lens.rim_width,
            ));

            let over = |lens: f32, tone: f32| GlassOver {
                tint: [tint.r, tint.g, tint.b, tint.a],
                content_lens: lens,
                content_tone: tone,
                content_on_top: false,
            };
            let source = latest.lock().unwrap().expect("a content was published");
            let size = (width, height);
            let mut draw = |over: Option<GlassOver>, coverage: bool| {
                glass
                    .draw(size, (0.0, 0.0), &regions, look, over, Some(source), coverage)
                    .expect("the pass draws")
            };
            let lens1 = draw(Some(over(1.0, tone)), true);
            let lens_half = draw(Some(over(0.5, tone)), true);
            let lens0 = draw(Some(over(0.0, tone)), true);
            let lens1_tone0 = draw(Some(over(1.0, 0.0)), true);
            let lens0_tone0 = draw(Some(over(0.0, 0.0)), true);
            let old = draw(None, false);
            let content = glass
                .read_content()
                .expect("the pass has a content")
                .expect("readback");

            let opaque = content.chunks_exact(4).filter(|p| p[3] == 255).count();
            let partial = content
                .chunks_exact(4)
                .filter(|p| p[3] > 0 && p[3] < 255)
                .count();
            text.push_str(&format!("content: {opaque} opaque pixels, {partial} partial\n"));
            assert!(opaque > 100, "the content shows no text ({opaque} opaque pixels)");
            // The band paints no colour: away from any module the content is empty.
            let blank = ((height / 2) * width + width / 2 - 600) as usize * 4;
            text.push_str(&format!(
                "content pixel of the band, away from the modules: {:?}\n",
                &content[blank..blank + 4]
            ));

            // ---- the pictures -------------------------------------------------------------------
            let dark = [40u8, 40, 48, 255].repeat((width * height) as usize);
            let transparent = vec![0; screen.len()];
            let today = {
                let mut rgba = laid(&screen, &old);
                for (rect, _) in &regions {
                    for y in (rect[1] as u32)..(rect[3] as u32).min(height) {
                        for x in (rect[0] as u32)..(rect[2] as u32).min(width) {
                            let at = ((y * width + x) * 4) as usize;
                            for (c, tinted) in [tint.r, tint.g, tint.b].into_iter().enumerate() {
                                let mixed = tinted * 255.0 * tint.a
                                    + f32::from(rgba[at + c]) * (1.0 - tint.a);
                                rgba[at + c] = mixed.clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                }
                let bgra: Vec<u8> = rgba
                    .chunks_exact(4)
                    .flat_map(|p| [p[2], p[1], p[0], 255])
                    .collect();
                laid(&bgra, &content)
            };
            let pictures: Vec<(&str, Vec<u8>)> = vec![
                ("backdrop", laid(&screen, &transparent)),
                ("content", laid(&dark, &content)),
                ("today-glass-then-content", today),
                ("over-lens1", laid(&screen, &lens1)),
                ("over-lens0.5", laid(&screen, &lens_half)),
                ("over-lens0", laid(&screen, &lens0)),
                ("over-lens1-tone0", laid(&screen, &lens1_tone0)),
                ("over-lens0-tone0", laid(&screen, &lens0_tone0)),
            ];
            // Left of the band (labels), its middle (the clock), its right (gauges and the text).
            let third = width / 3;
            let spans = [
                ("left", 0, 760),
                ("clock", width / 2 - 380, width / 2 + 380),
                ("right", width - 860, width),
            ];
            let _ = third;
            for (name, rgba) in &pictures {
                write_png(&out, &format!("{name}.png"), width, height, rgba);
                for (span, from, to) in spans {
                    let (zoomed_width, crop) = zoomed(rgba, width, height, from, to, 4);
                    write_png(
                        &out,
                        &format!("{name}-{span}-x4.png"),
                        zoomed_width,
                        height * 4,
                        &crop,
                    );
                }
            }

            // ---- what the text becomes -----------------------------------------------------------
            // Inside the band, away from its edge (the rim is `rim` pixels wide), an opaque pixel of
            // the content comes out as it is with lens 0 and tone 0.
            let inner = 3.0 * s;
            let rim = (look.lens.depth + look.refraction).max(4.0);
            let inside = |x: u32, y: u32, margin: f32| {
                regions.iter().any(|(rect, _)| {
                    (x as f32) > rect[0] + margin
                        && (x as f32) < rect[2] - margin
                        && (y as f32) > rect[1] + margin
                        && (y as f32) < rect[3] - margin
                })
            };
            let (mut checked, mut worst) = (0u32, 0i32);
            // Text pixels moved by the lens: how many of the opaque ones differ from lens 0 by more
            // than 24 levels (a fringe or a shift the eye sees), by the distance of the pixel to the
            // top or bottom edge of the band.
            let mut moved = [0u32; 3];
            let mut total = [0u32; 3];
            for y in 0..height {
                for x in 0..width {
                    let at = ((y * width + x) * 4) as usize;
                    if content[at + 3] == 255 && inside(x, y, inner) {
                        checked += 1;
                        worst = worst.max(distance(&lens0_tone0, &content, at, 3));
                        let from_edge = regions
                            .iter()
                            .map(|(rect, _)| (y as f32 - rect[1]).min(rect[3] - y as f32))
                            .fold(f32::MAX, f32::min);
                        let zone = if from_edge < rim * 0.5 {
                            0
                        } else if from_edge < rim {
                            1
                        } else {
                            2
                        };
                        total[zone] += 1;
                        if distance(&lens1_tone0, &lens0_tone0, at, 3) > 24 {
                            moved[zone] += 1;
                        }
                    }
                }
            }
            text.push_str(&format!(
                "lens 0 / tone 0: {checked} opaque text pixels, worst distance to the content {worst}\n\
                 rim estimate {rim:.1} px; text pixels moved by lens 1 (>24 levels) near the edge (< rim/2): {}/{}, mid rim: {}/{}, deeper: {}/{}\n",
                moved[0], total[0], moved[1], total[1], moved[2], total[2]
            ));
            assert!(checked > 100, "no text pixel to compare");
            // The coverage: nothing outside the outline, the whole of it inside.
            let alpha_at = |x: f32, y: f32| {
                lens1[((y.max(0.0) as u32 * width + x.max(0.0) as u32) * 4 + 3) as usize]
            };
            let (rect, _) = regions[0];
            let (cx0, cy0) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
            text.push_str(&format!(
                "coverage alpha: centre {}, left of the first region {}\n",
                alpha_at(cx0, cy0),
                alpha_at(rect[0] - 1.0, cy0)
            ));

            // ---- what a frame costs -------------------------------------------------------------
            let chain = crate::presentation::chain_of(hwnd).expect("the swap chain");
            let buffer: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D =
                unsafe { chain.GetBuffer(0) }.expect("buffer");
            let device: windows::Win32::Graphics::Direct3D11::ID3D11Device =
                unsafe { buffer.GetDevice() }.expect("device");
            let context = unsafe { device.GetImmediateContext() }.expect("context");
            let mut bridge = crate::content_bridge::Bridge::default();
            let (mut cpu, mut gpu) = (Vec::new(), Vec::new());
            for round in 0..220 {
                let started = Instant::now();
                let (copied, micros) =
                    gpu_micros(&device, &context, || bridge.copy(&chain)).expect("timing");
                let elapsed = started.elapsed().as_secs_f64() * 1e6;
                copied.expect("copy");
                if round >= 20 {
                    cpu.push(elapsed);
                    gpu.push(micros);
                }
            }
            text.push_str(&format!(
                "producer copy of {width}x{height} (AcquireSync, CopyResource, ReleaseSync): CPU median {:.0} us mean {:.0} us; GPU median {:.0} us mean {:.0} us\n",
                median(&cpu),
                mean(&cpu),
                median(&gpu),
                mean(&gpu)
            ));
            let (glass_device, glass_context) = (glass.device().clone(), glass.context().clone());
            let (mut with, mut without) = (Vec::new(), Vec::new());
            for round in 0..220u64 {
                let new = SharedContent {
                    frame: source.frame + 1 + round,
                    ..source
                };
                let ((), micros) = gpu_micros(&glass_device, &glass_context, || {
                    glass
                        .draw_only(size, (0.0, 0.0), &regions, look, Some(over(1.0, tone)), Some(new), false)
                        .expect("draw");
                })
                .expect("timing");
                let ((), same) = gpu_micros(&glass_device, &glass_context, || {
                    glass
                        .draw_only(size, (0.0, 0.0), &regions, look, Some(over(1.0, tone)), Some(new), false)
                        .expect("draw");
                })
                .expect("timing");
                if round >= 20 {
                    with.push(micros);
                    without.push(same);
                }
            }
            text.push_str(&format!(
                "glass draw, GPU: new image to import: median {:.0} us; same image: median {:.0} us; the import is {:.0} us\n",
                median(&with),
                median(&without),
                median(&with) - median(&without)
            ));
            text.push_str(&format!("pass stats at the end: {:?}\n", glass.shared_stats()));
            std::fs::write(out.join("proof.txt"), &text).expect("proof.txt");
            *report.borrow_mut() = text;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let text = report.borrow().clone();
    eprintln!("{text}");
    assert!(!text.is_empty(), "the scenario did not finish");
}

#[test]
#[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
fn the_text_of_the_bar_band() {
    the_text_of_the_bar(false);
}

#[test]
#[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
fn the_text_of_the_bar_zones() {
    the_text_of_the_bar(true);
}
