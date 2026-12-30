//! Pictures of a liquid popup entering, drawn off screen: the outline of its body at a few
//! moments of a spring entrance, over the glass of Blur and Custom Glass (the glass pass on the
//! software device) and as the plain background and border GPUI paints along it. Nothing of the
//! screen is read or shown. One test per process, under a profile of its own:
//! `LOOF_PROFILE=popup-liquid LOOF_POPUP_LIQUID_OUT=<folder> cargo test a_liquid_flyout_entering -- --ignored --nocapture`.

use std::path::{Path, PathBuf};

use loof_shell_native::material_surface::GlassProbeSettings;
use loof_shell_native::offscreen_glass::OffscreenGlass;
use loof_style::DockLiquid;
use loof_style::popup_score::{Act, Score, Span};

use super::*;
use crate::material_geometry::{BodyShape, Hill, HillEdge};

const OUT_ENV: &str = "LOOF_POPUP_LIQUID_OUT";
/// The picture: a 360 x 480 Flyout, corners of 12 px, 40 px of backdrop all round.
const SIZE: (f32, f32) = (360., 480.);
const RADIUS: f32 = 12.;
const AROUND: f32 = 40.;

/// An opaque backdrop (BGRA): a gradient with stripes and a grid, so the lens has lines to bend.
fn backdrop(width: u32, height: u32) -> Vec<u8> {
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let mut color = [60. + 160. * u, 90. + 100. * (1. - v), 200. - 150. * u];
            if (x + y) % 40 < 3 {
                color = [250., 230., 60.];
            }
            if x % 32 == 0 || y % 32 == 0 {
                color = [255., 255., 255.];
            }
            bgra.extend_from_slice(&[color[2] as u8, color[1] as u8, color[0] as u8, 255]);
        }
    }
    bgra
}

/// `over` (premultiplied BGRA) laid on `under` (opaque BGRA) at `opacity`, as RGBA.
fn laid(under: &[u8], over: &[u8], opacity: f32) -> Vec<u8> {
    under
        .chunks_exact(4)
        .zip(over.chunks_exact(4))
        .flat_map(|(under, over)| {
            let alpha = f32::from(over[3]) * opacity / 255.;
            let mix = |at: usize| {
                (f32::from(over[at]) * opacity + f32::from(under[at]) * (1. - alpha))
                    .clamp(0., 255.) as u8
            };
            [mix(2), mix(1), mix(0), 255]
        })
        .collect()
}

fn write_png(folder: &Path, name: &str, width: u32, height: u32, rgba: &[u8]) {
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

/// Fills `polygon` (even-odd, by scanline) on `rgba` with `color` at `alpha`.
fn fill(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    polygon: &[(f32, f32)],
    color: [u8; 3],
    alpha: f32,
) {
    let mut crossings = Vec::new();
    for y in 0..height {
        let row = y as f32 + 0.5;
        crossings.clear();
        for (i, a) in polygon.iter().enumerate() {
            let b = polygon[(i + 1) % polygon.len()];
            if (a.1 <= row) != (b.1 <= row) {
                crossings.push(a.0 + (row - a.1) / (b.1 - a.1) * (b.0 - a.0));
            }
        }
        crossings.sort_by(f32::total_cmp);
        for pair in crossings.chunks_exact(2) {
            let from = pair[0].round().max(0.) as u32;
            let to = (pair[1].round().max(0.) as u32).min(width);
            for x in from..to {
                let at = ((y * width + x) * 4) as usize;
                for (channel, value) in color.iter().enumerate() {
                    let under = f32::from(rgba[at + channel]);
                    rgba[at + channel] = (under + (f32::from(*value) - under) * alpha) as u8;
                }
            }
        }
    }
}

/// The spring entrance of Popup motion the brief plays: 360 ms, a zoom from 0.92, a slide of 32 px
/// and a fade over the first 60 % of the time, then a bounce of 3.5 % (the score of what
/// version 2 called a spring).
fn spring() -> Score {
    let main = Span::over(0., 0.6, Span::EMPHASIZED);
    Score {
        enter_ms: 360.,
        enter: Act {
            zoom: main,
            zoom_from: 0.92,
            slide: main,
            slide_distance: 32.,
            fade: main,
            bounce: Span::over(0.6, 1., Span::LINEAR),
            bounce_overshoot: 3.5,
            ..Act::STILL
        },
        ..Score::DEFAULT
    }
}

/// The pose of `motion` `t` seconds into its entrance.
fn entering(motion: &Score, t: f32, shift: (f32, f32)) -> Pose {
    motion
        .enter_frame(
            entry_progress(t * 1_000., motion.enter_duration_ms()),
            shift,
        )
        .pose
}

/// The warp of Popup motion, the glass alone: a Flyout coming from a point below it (a click
/// on a Bar, left of its middle) by each kind of component, six moments side by side. Through a
/// funnel, the far end leaves the neck first and lands alone, then the rest unrolls.
#[test]
#[ignore = "draws pictures off screen: LOOF_POPUP_LIQUID_OUT=<folder>, one test per process"]
fn a_flyout_comes_in_warped_by_each_component() {
    use loof_style::popup_warp::{Deform, Place, Strip};
    let out = PathBuf::from(std::env::var(OUT_ENV).expect("LOOF_POPUP_LIQUID_OUT"));
    std::fs::create_dir_all(&out).expect("output folder");
    let below = 60.;
    let (width, height) = (
        (SIZE.0 + 2. * AROUND) as u32,
        (SIZE.1 + 2. * AROUND + below) as u32,
    );
    let rect = [AROUND, AROUND, AROUND + SIZE.0, AROUND + SIZE.1];
    let origin = (AROUND + 90., AROUND + SIZE.1 + below);
    let center = (AROUND + SIZE.0 / 2., AROUND + SIZE.1 / 2.);
    let screen = backdrop(width, height);
    let mut glass = OffscreenGlass::new(None).expect("the software device");
    glass
        .set_backdrop(&screen, width, height)
        .expect("backdrop");
    let mut look = GlassProbeSettings::DEFAULT;
    look.blur_radius = 4.;
    let over = loof_shell_native::material_surface::GlassOver {
        tint: [0.1, 0.1, 0.14, 0.35],
        content_lens: 0.,
        content_tone: 0.,
        content_on_top: true,
    };
    // Each component of the warp alone, over the whole entrance, linearly.
    let warp = Span::whole(Span::LINEAR);
    let eased = Span::whole(Span::EMPHASIZED);
    let alone = |act: Act| Score {
        enter_ms: 400.,
        enter: act,
        ..Score::DEFAULT
    };
    // The name, the score (the warp and the pose it combines with) and the point the pose is about.
    let cases = [
        (
            "genie",
            alone(Act {
                funnel: warp,
                deform: Deform::GENIE,
                ..Act::STILL
            }),
            origin,
        ),
        (
            "magic-lamp",
            alone(Act {
                funnel: warp,
                deform: Deform::MAGIC_LAMP,
                ..Act::STILL
            }),
            origin,
        ),
        (
            "spiral",
            alone(Act {
                rotation: warp,
                zoom: eased,
                zoom_from: 0.,
                deform: Deform {
                    turns: 1.,
                    ..Deform::NEUTRAL
                },
                ..Act::STILL
            }),
            center,
        ),
        (
            "glide",
            alone(Act {
                tilt: warp,
                zoom: eased,
                zoom_from: 0.85,
                fade: eased,
                deform: Deform {
                    tilt_x: -60.,
                    ..Deform::NEUTRAL
                },
                ..Act::STILL
            }),
            center,
        ),
        (
            "dream",
            alone(Act {
                waves: warp,
                fade: eased,
                deform: Deform {
                    wave_amplitude: 14.,
                    ..Deform::NEUTRAL
                },
                ..Act::STILL
            }),
            center,
        ),
        (
            "folds",
            alone(Act {
                folds: warp,
                deform: Deform {
                    fold_count: 5.,
                    ..Deform::NEUTRAL
                },
                ..Act::STILL
            }),
            center,
        ),
    ];
    for (name, motion, pivot) in cases {
        let mut sheet: Option<Vec<u8>> = None;
        let mut sheet_width = 0;
        let place = Place {
            rect,
            origin,
            pivot,
            unit: 1.,
        };
        for progress in [0.08f32, 0.25, 0.45, 0.6, 0.8, 1.] {
            let frame = motion.enter_frame(progress, (0., 0.));
            let strip = Strip::at_each(&motion.enter.played(), place, frame.pose, frame.gone);
            glass.set_warp(Some(warp_of(&strip)));
            let drawn = glass
                .draw(
                    (width, height),
                    (0., 0.),
                    &[(rect, [RADIUS; 4])],
                    look,
                    Some(over),
                    None,
                    true,
                )
                .expect("glass");
            let mut frame = laid(&screen, &drawn, 1.);
            // The origin, in red.
            for dy in -3i32..=3 {
                for dx in -3i32..=3 {
                    let (x, y) = (
                        origin.0 as i32 + dx,
                        (origin.1 as i32 + dy).min(height as i32 - 1),
                    );
                    let at = ((y as u32 * width + x as u32) * 4) as usize;
                    frame[at..at + 4].copy_from_slice(&[255, 40, 40, 255]);
                }
            }
            // Something is drawn at every moment, and the whole surface, in place, at the end.
            let covered = drawn.chunks_exact(4).filter(|p| p[3] > 8).count();
            assert!(covered > 0, "{name} at {progress}: nothing drawn");
            if progress == 1. {
                assert!(strip.at_rest(), "{name}");
                let whole = (SIZE.0 * SIZE.1) as usize;
                assert!(
                    covered.abs_diff(whole) < whole / 50,
                    "{name}: {covered} of {whole}"
                );
            }
            sheet = Some(match sheet {
                None => {
                    sheet_width = width;
                    frame
                }
                Some(sheet) => {
                    let joined = joined(&sheet, sheet_width, &frame, width, height);
                    sheet_width += width + 8;
                    joined
                }
            });
        }
        write_png(
            &out,
            &format!("warp-{name}.png"),
            sheet_width,
            height,
            &sheet.expect("six moments"),
        );
    }
}

/// Two RGBA pictures of the same height side by side, a white column of 8 px between them.
fn joined(a: &[u8], a_width: u32, b: &[u8], b_width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(((a_width + 8 + b_width) * height * 4) as usize);
    for y in 0..height {
        out.extend_from_slice(&a[(y * a_width * 4) as usize..((y + 1) * a_width * 4) as usize]);
        out.extend(std::iter::repeat_n(255u8, 32));
        out.extend_from_slice(&b[(y * b_width * 4) as usize..((y + 1) * b_width * 4) as usize]);
    }
    out
}

#[test]
#[ignore = "draws pictures off screen: LOOF_POPUP_LIQUID_OUT=<folder>, one test per process"]
fn a_liquid_flyout_entering_with_a_spring_bends_its_outline_and_its_glass() {
    let out = PathBuf::from(std::env::var(OUT_ENV).expect("LOOF_POPUP_LIQUID_OUT"));
    std::fs::create_dir_all(&out).expect("output folder");
    let motion = spring();
    // A Flyout above a Bar: it grows from its bottom middle, rising 32 px.
    let origin = (0.5, 1.);
    let pivot = (SIZE.0 * origin.0, SIZE.1 * origin.1);
    let shift = entry_shift(pivot, SIZE, motion.enter.slid());
    let pose_at = |t: f32| entering(&motion, t, shift);
    let inset = PopupBody::window_margin(&Tuning::DEFAULT, SIZE, [RADIUS; 4]);
    let liquid = PopupLiquid::preset(DockLiquid::Water, 1.);
    let mut body =
        PopupBody::new(&liquid, SIZE, [RADIUS; 4], [inset; 4]).expect("water at amount 1 moves");
    body.enter(pivot, pose_at(0.));
    let (width, height) = ((SIZE.0 + 2. * AROUND) as u32, (SIZE.1 + 2. * AROUND) as u32);
    let screen = backdrop(width, height);
    let mut glass = OffscreenGlass::new(None).expect("the software device");
    glass
        .set_backdrop(&screen, width, height)
        .expect("backdrop");
    let mut look = GlassProbeSettings::DEFAULT;
    look.blur_radius = 4.;
    let mut text = format!(
        "flyout {SIZE:?} r{RADIUS}, water amount 1, window margin {inset} px, bound {} px\n",
        body.bound_px()
    );
    let (mut shape, mut hill) = (BodyShape::default(), Hill::default());
    let (mut outer, mut inner) = (Vec::new(), Vec::new());
    let (step, mut clock) = (1. / 120., 0.);
    for at in [0.05f32, 0.1, 0.18, 0.3, 0.5, 0.9] {
        while clock < at - 1e-4 {
            clock += step;
            body.advance(clock, pose_at);
        }
        let pose = pose_at(clock);
        body_shape(&mut body, &mut shape);
        // The surface as the pose draws it, in the picture.
        let place = |(x, y): (f32, f32)| {
            (
                AROUND + pivot.0 + (x - pivot.0) * pose.scale + pose.offset.0,
                AROUND + pivot.1 + (y - pivot.1) * pose.scale + pose.offset.1,
            )
        };
        let (left, top) = place((0., 0.));
        let (right, bottom) = place(SIZE);
        let rect = [left, top, right, bottom];
        let radii = [RADIUS * pose.scale; 4];
        let name = format!("t{:03}", (at * 1_000.).round() as u32);
        text.push_str(&format!(
            "{name}: pose scale {:.3} offset {:?} opacity {:.2}, peak {:.2} px, reach {:?}, active {}\n",
            pose.scale,
            pose.offset,
            pose.opacity,
            body.peak(),
            body.reach().map(|side| (side * 100.).round() / 100.),
            body.active()
        ));
        // The glass: the body in pixels at the scale of the pose.
        let mut pixels = BodyShape::default();
        crate::liquid_skin::body_in_pixels(
            &shape,
            pose.scale,
            [inset; 4],
            HillEdge::Top,
            &mut pixels,
        );
        glass.set_body(Some((pixels, HillEdge::Top)));
        let drawn = glass
            .draw(
                (width, height),
                (0., 0.),
                &[(rect, radii)],
                look,
                None,
                None,
                true,
            )
            .expect("glass");
        write_png(
            &out,
            &format!("glass-{name}.png"),
            width,
            height,
            &laid(&screen, &drawn, pose.opacity),
        );
        // The plain frame: its background and its border along the same outline.
        hill.edge = HillEdge::Top;
        hill.body = Some({
            let mut scaled = BodyShape::default();
            crate::liquid_skin::body_in_pixels(
                &shape,
                pose.scale,
                [inset; 4],
                HillEdge::Top,
                &mut scaled,
            );
            scaled
        });
        hill.outline(rect, radii, &mut outer);
        hill.outline_inset(rect, radii, 1.5, &mut inner);
        let mut plain: Vec<u8> = screen
            .chunks_exact(4)
            .flat_map(|p| [p[2], p[1], p[0], 255])
            .collect();
        fill(
            &mut plain,
            width,
            height,
            &outer,
            [32, 34, 44],
            0.92 * pose.opacity,
        );
        // The border: the outline in its colour, then the inside of the ring back in the fill.
        fill(
            &mut plain,
            width,
            height,
            &outer,
            [230, 230, 240],
            0.9 * pose.opacity,
        );
        fill(
            &mut plain,
            width,
            height,
            &inner,
            [32, 34, 44],
            0.97 * pose.opacity,
        );
        // The resting rectangle of this pose, in red, to see where the outline stands from it.
        for x in left.round() as u32..right.round() as u32 {
            for y in [top.round() as u32, bottom.round() as u32 - 1] {
                if (x / 3) % 2 == 0 && y < height && x < width {
                    let at = ((y * width + x) * 4) as usize;
                    plain[at..at + 4].copy_from_slice(&[255, 40, 40, 255]);
                }
            }
        }
        write_png(&out, &format!("plain-{name}.png"), width, height, &plain);
        // The bottom middle, where it grows from, at 4x.
        let (zoom, zw, zh) = (4u32, 90u32, 30u32);
        let (zx, zy) = (
            (AROUND + pivot.0) as u32 - zw / 2,
            (bottom.round() as u32).saturating_sub(zh / 2),
        );
        let mut zoomed = Vec::with_capacity((zw * zoom * zh * zoom * 4) as usize);
        for y in 0..zh * zoom {
            for x in 0..zw * zoom {
                let (sx, sy) = (zx + x / zoom, (zy + y / zoom).min(height - 1));
                let at = ((sy * width + sx) * 4) as usize;
                zoomed.extend_from_slice(&plain[at..at + 4]);
            }
        }
        write_png(
            &out,
            &format!("plain-{name}-bottom-4x.png"),
            zw * zoom,
            zh * zoom,
            &zoomed,
        );
    }
    std::fs::write(out.join("report.txt"), &text).expect("report");
    println!("{text}");
}

// ---- The content seen through the liquid -------------------------------------------------
//
// A hidden GPUI window, parked outside every screen, draws a Flyout with text and lines as the Stage
// draws it while its body moves: the pose of a spring entrance, the background and the border along
// the body. Its frames go through the content bridge into the glass pass of a second device on the
// same adapter, with the body the motion sloshed, the content laid on top of the glass and moved by
// the liquid's lens (Content depth). Nothing of the screen is read or shown. One test per process:
// `LOOF_PROFILE=popup-liquid LOOF_POPUP_LIQUID_OUT=<folder> cargo test the_content_of_a_liquid_flyout -- --ignored --nocapture`.

mod content {
    use std::cell::{Cell, RefCell};
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use gpui::{
        AppContext as _, Application, Bounds, Context, IntoElement, ParentElement, Render, Styled,
        Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, px,
    };
    use loof_shell_native::SharedContent;
    use loof_shell_native::material_surface::{ContentSink, GlassOver, GlassProbeSettings};
    use loof_shell_native::offscreen_glass::{OffscreenGlass, gpu_micros};

    use super::*;

    /// The Panel of the cost: as large as a popup gets.
    const PANEL: (f32, f32) = (1_200., 800.);
    /// Content depth of the pictures: the default of the setting, and all of it.
    const DEPTHS: [f32; 2] = [0.5, 1.];

    const ROWS: [(&str, &str); 9] = [
        ("Home network", "Connected"),
        ("Office 5G", "Secured"),
        ("Guest", "Open"),
        ("Neighbour's Wi-Fi", "Secured"),
        ("Phone hotspot", "Secured"),
        ("Printer DIRECT-42", "Open"),
        ("Cafe Lumiere", "Open"),
        ("Library", "Secured"),
        ("Airport free Wi-Fi", "Open"),
    ];

    /// What the Stage draws while the body moves: the content under the pose, the background and
    /// the border painted along the body.
    struct Sample {
        pose: Rc<Cell<Pose>>,
        origin: (f32, f32),
        paint: Rc<RefCell<crate::liquid_skin::Paint>>,
        surface: crate::popup_theme::Surface,
        inset: f32,
    }

    impl Render for Sample {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let pose = self.pose.get();
            let surface = self.surface;
            let color = crate::dock_theme::color;
            let [top, right, bottom, left] = surface.border_width;
            let skin = div()
                .absolute()
                .top(px(top))
                .right(px(right))
                .bottom(px(bottom))
                .left(px(left))
                .child(crate::liquid_skin::skin(
                    Rc::clone(&self.paint),
                    [surface.radius; 4],
                    surface.border_width,
                    Some(color(surface.background)),
                    color(surface.border),
                ));
            let line = || div().h(px(1.)).bg(color(surface.ink.muted)).opacity(0.6);
            let rows = div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(9.))
                .p(px(18.))
                .text_color(color(surface.ink.text))
                .text_size(px(13.))
                .child(div().text_size(px(20.)).child("Wi-Fi"))
                .child(line())
                .children(ROWS.iter().flat_map(|(name, state)| {
                    [
                        div()
                            .flex()
                            .justify_between()
                            .child(*name)
                            .child(div().text_color(color(surface.ink.muted)).child(*state)),
                        line(),
                    ]
                }))
                .child(div().child("More Wi-Fi settings"));
            div()
                .size_full()
                .p(px(self.inset))
                .child(crate::dock::Transformed::around(
                    div().relative().size_full().child(skin).child(rows),
                    pose.scale,
                    self.origin,
                    pose.offset,
                ))
        }
    }

    /// How thick the liquid stands, and how far its lens moves what is seen through it at most, as
    /// the shader reads it: the slope of the thickness over a cell on either side, times the lens,
    /// within the bound. Logical px.
    fn lens_reach(shape: &BodyShape) -> String {
        let (cols, rows) = (shape.grid.0 as usize, shape.grid.1 as usize);
        let at = |x: usize, y: usize| shape.thickness[y.min(rows - 1) * cols + x.min(cols - 1)];
        let (mut thickest, mut steepest) = (0f32, 0f32);
        for y in 2..rows.saturating_sub(2) {
            for x in 2..cols.saturating_sub(2) {
                thickest = thickest.max(at(x, y).abs());
                let gx = (at(x + 1, y) - at(x.saturating_sub(1), y)) / (2. * shape.cell);
                let gy = (at(x, y + 1) - at(x, y.saturating_sub(1))) / (2. * shape.cell);
                steepest = steepest.max(gx.hypot(gy));
            }
        }
        let [lens, _, _, most] = shape.optics;
        format!(
            "thickness up to {thickest:.2} px, steepest slope {steepest:.4}, lens shift up to {:.2} px",
            (lens * steepest).min(most)
        )
    }

    fn mean(values: &[f64]) -> f64 {
        values.iter().sum::<f64>() / values.len().max(1) as f64
    }

    fn quantile(values: &[f64], at: f64) -> f64 {
        let mut sorted = values.to_vec();
        sorted.sort_by(f64::total_cmp);
        let index = ((sorted.len() as f64 - 1.) * at).round() as usize;
        sorted.get(index).copied().unwrap_or(f64::NAN)
    }

    /// `over` (premultiplied BGRA) over `under` (premultiplied BGRA), premultiplied BGRA.
    fn over_premultiplied(over: &[u8], under: &[u8]) -> Vec<u8> {
        over.chunks_exact(4)
            .zip(under.chunks_exact(4))
            .flat_map(|(over, under)| {
                let keep = 255 - u32::from(over[3]);
                let mix = |at: usize| {
                    (u32::from(over[at]) + (u32::from(under[at]) * keep + 127) / 255).min(255) as u8
                };
                [mix(0), mix(1), mix(2), mix(3)]
            })
            .collect()
    }

    /// The `rect` (x, y, width, height, physical px) of an RGBA picture `width` wide, `zoom` times.
    fn zoomed(rgba: &[u8], width: u32, rect: (u32, u32, u32, u32), zoom: u32) -> Vec<u8> {
        let (x0, y0, w, h) = rect;
        let mut out = Vec::with_capacity((w * zoom * h * zoom * 4) as usize);
        for y in 0..h * zoom {
            for x in 0..w * zoom {
                let at = (((y0 + y / zoom) * width + x0 + x / zoom) * 4) as usize;
                out.extend_from_slice(&rgba[at..at + 4]);
            }
        }
        out
    }

    /// Two RGBA pictures of the same size side by side, a white column between them.
    fn side_by_side(a: &[u8], b: &[u8], width: u32, height: u32) -> Vec<u8> {
        let gap = 8;
        let mut out = Vec::with_capacity(((2 * width + gap) * height * 4) as usize);
        for y in 0..height {
            let row = (y * width * 4) as usize..((y + 1) * width * 4) as usize;
            out.extend_from_slice(&a[row.clone()]);
            out.extend(std::iter::repeat_n(255u8, (gap * 4) as usize));
            out.extend_from_slice(&b[row]);
        }
        out
    }

    struct Scene {
        name: &'static str,
        size: (f32, f32),
        handle: gpui::WindowHandle<Sample>,
        pose: Rc<Cell<Pose>>,
        paint: Rc<RefCell<crate::liquid_skin::Paint>>,
        inset: f32,
        origin: (f32, f32),
    }

    fn open(cx: &mut gpui::App, name: &'static str, size: (f32, f32)) -> Scene {
        let mut surface =
            *crate::popup_theme::Theme::default().surface(crate::popup_theme::Kind::Flyout);
        surface.material = loof_style::Material::CustomGlass;
        surface.radius = RADIUS;
        let inset = PopupBody::window_margin(&Tuning::DEFAULT, size, [RADIUS; 4]);
        let window = (size.0 + 2. * inset, size.1 + 2. * inset);
        let pose = Rc::new(Cell::new(Pose::REST));
        let paint: Rc<RefCell<crate::liquid_skin::Paint>> = Rc::default();
        // A Flyout above a Bar grows from its bottom middle.
        let origin = (0.5, 1.);
        let (sample_pose, sample_paint) = (pose.clone(), paint.clone());
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(window.0), px(window.1)),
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
                    cx.new(|_| Sample {
                        pose: sample_pose,
                        origin,
                        paint: sample_paint,
                        surface,
                        inset,
                    })
                },
            )
            .expect("window");
        Scene {
            name,
            size,
            handle,
            pose,
            paint,
            inset,
            origin,
        }
    }

    /// The glass of the pictures, at `scale`: the default Custom Glass, a little blurred.
    fn look(scale: f32) -> GlassProbeSettings {
        let mut look = crate::materials::default_glass();
        look.blur_radius = 4. * scale;
        look.refraction *= scale;
        look.lens.depth *= scale;
        look.lens.rim_width = (look.lens.rim_width * scale).clamp(0.5, 6.);
        look
    }

    fn on_top(depth: f32) -> GlassOver {
        GlassOver {
            tint: [0.; 4],
            content_lens: depth,
            content_tone: 0.,
            content_on_top: true,
        }
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen; needs LOOF_POPUP_LIQUID_OUT, one per process"]
    fn the_content_of_a_liquid_flyout_is_seen_through_the_liquid() {
        let out = std::path::PathBuf::from(std::env::var(OUT_ENV).expect("LOOF_POPUP_LIQUID_OUT"));
        std::fs::create_dir_all(&out).expect("output folder");
        let report = Rc::new(RefCell::new(String::new()));
        let kept_report = report.clone();
        Application::new().run(move |cx| {
            std::mem::forget(crate::presentation::register().expect("presentation"));
            let scenes = [open(cx, "flyout", SIZE), open(cx, "panel", PANEL)];
            let report = kept_report;
            cx.spawn(async move |cx| {
                let mut text = String::new();
                for (index, scene) in scenes.iter().enumerate() {
                    let window = (
                        scene.size.0 + 2. * scene.inset,
                        scene.size.1 + 2. * scene.inset,
                    );
                    for _ in 0..2 {
                        let _ = scene.handle.update(cx, |_, window_, _| {
                            crate::module_flyout::capture::park(window_, window)
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(300))
                            .await;
                    }
                    let (hwnd, scale) = scene
                        .handle
                        .update(cx, |_, window_, _| {
                            (
                                crate::native::hwnd_of(window_).expect("hwnd"),
                                window_.scale_factor(),
                            )
                        })
                        .expect("window");
                    let latest: Arc<Mutex<Option<SharedContent>>> = Arc::default();
                    let kept = latest.clone();
                    crate::content_bridge::register(
                        hwnd,
                        ContentSink::new(move |source| *kept.lock().unwrap() = source),
                    );
                    let pictures = index == 0;
                    let lines = run(cx, scene, hwnd, scale, &latest, &out, pictures).await;
                    text.push_str(&lines);
                    crate::content_bridge::unregister(hwnd);
                }
                std::fs::write(out.join("content-report.txt"), &text).expect("report");
                *report.borrow_mut() = text;
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let text = report.borrow().clone();
        println!("{text}");
        assert!(!text.is_empty(), "the scenario did not finish");
    }

    /// The scenario of one popup: the pictures of the entrance (the Flyout only), then what a frame
    /// costs. Returns its lines of the report.
    #[allow(clippy::too_many_arguments)]
    async fn run(
        cx: &mut gpui::AsyncApp,
        scene: &Scene,
        hwnd: isize,
        scale: f32,
        latest: &Arc<Mutex<Option<SharedContent>>>,
        out: &Path,
        pictures: bool,
    ) -> String {
        let name = scene.name;
        let size = scene.size;
        let inset = scene.inset;
        let motion = spring();
        let pivot = (size.0 * scene.origin.0, size.1 * scene.origin.1);
        let shift = entry_shift(pivot, size, motion.enter.slid());
        let pose_at = |t: f32| entering(&motion, t, shift);
        let liquid = PopupLiquid::preset(DockLiquid::Water, 1.);
        let tuning = Tuning::DEFAULT;
        let mut body = PopupBody::tuned(tuning, &liquid, size, [RADIUS; 4], [inset; 4])
            .expect("water at amount 1 moves");
        body.enter(pivot, pose_at(0.));
        let text = format!(
            "== {name} {size:?} r{RADIUS}, water amount 1, window margin {inset} px, bound {} px, scale {scale}\n\
             tuning: splash_depth {} inertia_depth {}\n",
            body.bound_px(),
            tuning.splash_depth,
            tuning.inertia_depth,
        );
        let mut text = text;
        let window = (size.0 + 2. * inset, size.1 + 2. * inset);
        let (width, height) = (
            (window.0 * scale).round() as u32,
            (window.1 * scale).round() as u32,
        );
        let screen = backdrop(width, height);
        // The adapter of GPUI is known once the bridge has copied a frame.
        for _ in 0..4 {
            let _ = scene.handle.update(cx, |_, window_, _| window_.refresh());
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        let stats = crate::content_bridge::stats(hwnd);
        assert!(
            stats.copied >= 1 && stats.luid.is_some(),
            "the bridge copied nothing: {stats:?}"
        );
        let mut glass = OffscreenGlass::new(stats.luid).expect("a device on the adapter of GPUI");
        text.push_str(&format!("glass device: {}\n", glass.adapter));
        glass
            .set_backdrop(&screen, width, height)
            .expect("backdrop");
        let look = look(scale);
        let mut shape = BodyShape::default();
        let (step, mut clock) = (1. / 120., 0.);
        let viewport = gpui::size(px(window.0), px(window.1));
        // Draws the frame of `pose` with the body as it stands, and the glass over it.
        let mut source = None;
        let times: &[f32] = if pictures {
            &[0.05, 0.1, 0.18, 0.3, 0.5, 0.9]
        } else {
            &[0.18]
        };
        let mut last = None;
        for &at in times {
            while clock < at - 1e-4 {
                clock += step;
                body.advance(clock, pose_at);
            }
            let pose = pose_at(clock);
            body_shape(&mut body, &mut shape);
            {
                let mut paint = scene.paint.borrow_mut();
                paint.on = true;
                paint.hill.edge = HillEdge::Top;
                paint.hill.heights.clear();
                paint.hill.body = Some(shape.clone());
            }
            scene.pose.set(pose);
            let before = latest.lock().unwrap().map(|content| content.frame);
            for _ in 0..3 {
                let _ = scene.handle.update(cx, |_, window_, _| window_.refresh());
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
            source = *latest.lock().unwrap();
            let shared = source.expect("a content was published");
            assert_ne!(Some(shared.frame), before, "no new frame reached the glass");
            let geometry = posed_geometry(viewport, scale, RADIUS, [inset; 4], pose, scene.origin);
            let regions = [(
                [geometry.left, geometry.top, geometry.right, geometry.bottom],
                [geometry.radius_top_left; 4],
            )];
            let mut pixels = BodyShape::default();
            crate::liquid_skin::body_in_pixels(
                &shape,
                scale * pose.scale,
                [inset; 4],
                HillEdge::Top,
                &mut pixels,
            );
            let mut draw = |over: Option<GlassOver>| {
                glass.set_body(Some((pixels.clone(), HillEdge::Top)));
                glass
                    .draw(
                        (width, height),
                        (0., 0.),
                        &regions,
                        look,
                        over,
                        Some(shared),
                        true,
                    )
                    .expect("the pass draws")
            };
            let flat = draw(Some(on_top(0.)));
            let under = draw(None);
            let bent: Vec<Vec<u8>> = DEPTHS
                .iter()
                .map(|&depth| draw(Some(on_top(depth))))
                .collect();
            let content = glass
                .read_content()
                .expect("the pass has a content")
                .expect("readback");
            // Inside the outline, away from its rim: how far the liquid moves the content.
            let label = format!("t{:03}", (at * 1_000.).round() as u32);
            let inner = 14. * scale;
            let inside = |x: u32, y: u32| {
                (x as f32) > geometry.left + inner
                    && (x as f32) < geometry.right - inner
                    && (y as f32) > geometry.top + inner
                    && (y as f32) < geometry.bottom - inner
            };
            let mut line = format!(
                "{label}: pose scale {:.3} offset ({:.1}, {:.1}) opacity {:.2}, peak {:.2} px, active {}, {}",
                pose.scale,
                pose.offset.0,
                pose.offset.1,
                pose.opacity,
                body.peak(),
                body.active(),
                lens_reach(&shape)
            );
            for (depth, image) in DEPTHS.iter().zip(&bent) {
                let (mut moved, mut most, mut total) = (0u32, 0i32, 0u32);
                for y in 0..height {
                    for x in 0..width {
                        if !inside(x, y) {
                            continue;
                        }
                        total += 1;
                        let at = ((y * width + x) * 4) as usize;
                        let d = (0..3)
                            .map(|c| (i32::from(image[at + c]) - i32::from(flat[at + c])).abs())
                            .max()
                            .unwrap_or(0);
                        most = most.max(d);
                        if d > 24 {
                            moved += 1;
                        }
                    }
                }
                line.push_str(&format!(
                    "; depth {depth}: {moved} of {total} pixels differ by more than 24 from depth 0 (most {most})"
                ));
            }
            // Depth 0 is the glass with the window drawn over it, pixel for pixel, inside the
            // outline: the picture of a calm popup.
            let today = over_premultiplied(&content, &under);
            let mut worst = 0i32;
            for (at, pixel) in under.chunks_exact(4).enumerate() {
                if pixel[3] == 255 {
                    let at = at * 4;
                    worst = worst.max(
                        (0..4)
                            .map(|c| (i32::from(today[at + c]) - i32::from(flat[at + c])).abs())
                            .max()
                            .unwrap_or(0),
                    );
                }
            }
            line.push_str(&format!(
                "; depth 0 against the glass with the window over it: worst {worst}\n"
            ));
            text.push_str(&line);
            if pictures {
                let picture = |image: &[u8]| laid(&screen, image, pose.opacity);
                for (depth, image) in DEPTHS.iter().zip(&bent) {
                    write_png(
                        out,
                        &format!("content-{label}-depth{}.png", (depth * 100.) as u32),
                        width,
                        height,
                        &picture(image),
                    );
                }
                write_png(
                    out,
                    &format!("content-{label}-depth0.png"),
                    width,
                    height,
                    &picture(&flat),
                );
                // Where the liquid moves the content (depth 1 against depth 0), eight times as bright.
                let moved: Vec<u8> = bent[1]
                    .chunks_exact(4)
                    .zip(flat.chunks_exact(4))
                    .flat_map(|(a, b)| {
                        let d = (0..3)
                            .map(|c| (i32::from(a[c]) - i32::from(b[c])).unsigned_abs())
                            .max()
                            .unwrap_or(0);
                        let v = (d * 8).min(255) as u8;
                        [v, v, v, 255]
                    })
                    .collect();
                write_png(
                    out,
                    &format!("content-{label}-moved-x8.png"),
                    width,
                    height,
                    &moved,
                );
                // Text near where it grows from (the bottom middle), at 4x: the wave, then the same
                // frame with the content out of the glass.
                let (zw, zh) = ((150. * scale) as u32, (60. * scale) as u32);
                let zx = (geometry.left + 8. * scale) as u32;
                let zy = (geometry.bottom as u32).saturating_sub(zh + (26. * scale) as u32);
                let rect = (zx, zy, zw, zh);
                let wave = zoomed(&picture(&bent[1]), width, rect, 4);
                let still = zoomed(&picture(&flat), width, rect, 4);
                write_png(
                    out,
                    &format!("content-{label}-bottom-4x-depth100-vs-depth0.png"),
                    2 * zw * 4 + 8,
                    zh * 4,
                    &side_by_side(&wave, &still, zw * 4, zh * 4),
                );
                // And a band of rows higher up, where the wave has gone by then.
                let zy = (geometry.top as u32) + (150. * scale) as u32;
                let rect = (zx, zy, zw, zh);
                let wave = zoomed(&picture(&bent[1]), width, rect, 4);
                let still = zoomed(&picture(&flat), width, rect, 4);
                write_png(
                    out,
                    &format!("content-{label}-middle-4x-depth100-vs-depth0.png"),
                    2 * zw * 4 + 8,
                    zh * 4,
                    &side_by_side(&wave, &still, zw * 4, zh * 4),
                );
            }
            last = Some((regions, pixels));
        }

        // ---- what a frame costs while the body moves ---------------------------------------------
        // The body: a step at 60 Hz, its shape for the frame and the glass, as the Stage does.
        let mut fresh = PopupBody::new(&liquid, size, [RADIUS; 4], [inset; 4]).expect("body");
        fresh.enter(pivot, pose_at(0.));
        let (mut stepped, mut clock) = (Vec::new(), 0.);
        let (mut shape, mut pixels) = (BodyShape::default(), BodyShape::default());
        while clock < 1.2 {
            clock += 1. / 60.;
            let started = Instant::now();
            let moving = fresh.advance(clock, pose_at);
            body_shape(&mut fresh, &mut shape);
            crate::liquid_skin::body_in_pixels(
                &shape,
                scale,
                [inset; 4],
                HillEdge::Top,
                &mut pixels,
            );
            stepped.push(started.elapsed().as_secs_f64() * 1e6);
            if !moving {
                break;
            }
        }
        text.push_str(&format!(
            "body step + shape, UI thread, {} frames: mean {:.0} us, p95 {:.0} us, most {:.0} us\n",
            stepped.len(),
            mean(&stepped),
            quantile(&stepped, 0.95),
            quantile(&stepped, 1.)
        ));
        // The copy of each frame for the glass, UI thread, right before the present.
        let chain = crate::presentation::chain_of(hwnd).expect("the swap chain");
        let mut bridge = crate::content_bridge::Bridge::default();
        let buffer: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D =
            unsafe { chain.GetBuffer(0) }.expect("buffer");
        let device: windows::Win32::Graphics::Direct3D11::ID3D11Device =
            unsafe { buffer.GetDevice() }.expect("device");
        let context = unsafe { device.GetImmediateContext() }.expect("context");
        let (mut cpu, mut gpu) = (Vec::new(), Vec::new());
        for round in 0..140 {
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
            "copy of the frame {width}x{height}, UI thread: CPU mean {:.0} us p95 {:.0} us; GPU mean {:.0} us\n",
            mean(&cpu),
            quantile(&cpu, 0.95),
            mean(&gpu)
        ));
        // The glass drawn over each new frame, on the glass's own thread.
        let (regions, pixels) = last.expect("a frame was drawn");
        let shared = source.expect("content");
        let (glass_device, glass_context) = (glass.device().clone(), glass.context().clone());
        let (mut cpu, mut gpu) = (Vec::new(), Vec::new());
        for round in 0..140u64 {
            let new = SharedContent {
                frame: shared.frame + 1 + round,
                ..shared
            };
            glass.set_body(Some((pixels.clone(), HillEdge::Top)));
            let started = Instant::now();
            let ((), micros) = gpu_micros(&glass_device, &glass_context, || {
                glass
                    .draw_only(
                        (width, height),
                        (0., 0.),
                        &regions,
                        look,
                        Some(on_top(DEPTHS[0])),
                        Some(new),
                        true,
                    )
                    .expect("draw");
            })
            .expect("timing");
            let elapsed = started.elapsed().as_secs_f64() * 1e6;
            if round >= 20 {
                cpu.push(elapsed);
                gpu.push(micros);
            }
        }
        text.push_str(&format!(
            "glass over a new frame, glass thread: CPU (with the wait for the GPU) mean {:.0} us p95 {:.0} us; GPU mean {:.0} us p95 {:.0} us\n",
            mean(&cpu),
            quantile(&cpu, 0.95),
            mean(&gpu),
            quantile(&gpu, 0.95)
        ));
        text
    }
}

/// A glass whose window is a stage wider than the window it plays draws the warp where that
/// window stands in it: the same picture, moved by the room left and above.
#[test]
#[ignore = "draws pictures off screen: LOOF_POPUP_LIQUID_OUT=<folder>, one test per process"]
fn a_stage_wider_than_the_window_draws_the_warp_where_the_window_stands() {
    use loof_style::popup_warp::{Deform, Place, Strip};
    let (width, height) = (
        (SIZE.0 + 2. * AROUND) as u32,
        (SIZE.1 + 2. * AROUND + 60.) as u32,
    );
    let rect = [AROUND, AROUND, AROUND + SIZE.0, AROUND + SIZE.1];
    let origin = (AROUND + 90., AROUND + SIZE.1 + 60.);
    let screen = backdrop(width, height);
    let mut glass = OffscreenGlass::new(None).expect("the software device");
    glass
        .set_backdrop(&screen, width, height)
        .expect("backdrop");
    let over = loof_shell_native::material_surface::GlassOver {
        tint: [0.1, 0.1, 0.14, 0.35],
        content_lens: 0.,
        content_tone: 0.,
        content_on_top: true,
    };
    let place = Place {
        rect,
        origin,
        pivot: origin,
        unit: 1.,
    };
    let strip = Strip::at(&Deform::MAGIC_LAMP, place, Pose::REST, 0.5);
    let mut draw = |stage: [f32; 2]| {
        let mut warp = warp_of(&strip);
        warp.stage = stage;
        glass.set_warp(Some(warp));
        glass
            .draw(
                (width, height),
                (0., 0.),
                &[(rect, [RADIUS; 4])],
                GlassProbeSettings::DEFAULT,
                Some(over),
                None,
                true,
            )
            .expect("glass")
    };
    let plain = draw([0., 0.]);
    // The window stands 24 px right and 16 px down of where the stage starts.
    let (dx, dy) = (24u32, 16u32);
    let staged = draw([dx as f32, dy as f32]);
    let alpha = |image: &[u8], x: u32, y: u32| image[((y * width + x) * 4 + 3) as usize];
    let mut covered = 0;
    for y in 0..height - dy {
        for x in 0..width - dx {
            let (was, is) = (alpha(&plain, x, y), alpha(&staged, x + dx, y + dy));
            assert!(was.abs_diff(is) <= 2, "at {x}, {y}: {was} then {is}");
            covered += usize::from(was > 8);
        }
    }
    assert!(covered > 1_000, "the warp is drawn: {covered}");
}
