//! The Bar made of liquid: the in-process proof.
//!
//! The Bar is drawn in a transparent window parked outside every screen, with the host's own
//! presentation and the content bridge on, as in [`super::over_proof`]. Its style holds the Effect
//! Liquid at the Effect's own defaults, as the core writes it on a Bar it is given. A click
//! is laid on one of its capsules; at a few instants after it, the outlines of the bodies are
//! handed to the glass pass (on a second Direct3D device, over a synthetic backdrop) with what GPUI
//! presented, and the result is written as pictures. Nothing of the screen is read or shown. One
//! test per process, under a profile of its own:
//! `LOOF_PROFILE=bar-liquid LOOF_BAR_LIQUID_OUT=<folder> cargo test a_bar_of_liquid_capsules -- --ignored --nocapture`
//! (and `a_bar_of_liquid_islands`).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AppContext, Application, Bounds, Context, IntoElement, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, px,
};
use loof_shell_native::SharedContent;
use loof_shell_native::material_surface::ContentSink;
use loof_shell_native::offscreen_glass::OffscreenGlass;

use super::over_proof::{backdrop, laid, mean, median, surface, write_png, zoomed};
use super::*;
use crate::bar_liquid::{Capsule, Key, Liquid};
use crate::material_geometry::{BodyShape, HillEdge};

const OUT_ENV: &str = "LOOF_BAR_LIQUID_OUT";

/// The window of the Bar, physical pixels: a full-width Bar of a 2560 px screen.
const PHYSICAL: (f32, f32) = (2_560., 48.);

/// When the pictures are taken after the click, in milliseconds.
const INSTANTS: [u64; 6] = [40, 100, 200, 400, 800, 1_600];

struct Host(gpui::Entity<Bar>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// What the glass drew (premultiplied BGRA) and the content it drew over.
type Shot = (Vec<u8>, Vec<u8>);

/// What the Bar shows of its liquid at one frame.
struct Snapshot {
    keys: Vec<Key>,
    /// Physical pixels, with their corner radii, as the glass pass takes them.
    regions: Vec<([f32; 4], [f32; 4])>,
    geometry: Vec<crate::material_geometry::GlassGeometry>,
    capsules: Vec<Capsule>,
    /// The body of each capsule for the glass, physical pixels: `None` at rest.
    bodies: Vec<Option<BodyShape>>,
    /// The Bar has a liquid, and nothing of it moves or waits.
    idle: Option<bool>,
    /// For each capsule that moves: how far its outline reaches beyond the capsule, how far any
    /// point of it stands from where it rests, in or out (logical px), and the bound it is held
    /// within.
    reach: Vec<(Key, f32, f32, f32)>,
}

fn snapshot(bar: &Bar, window: &Window) -> Snapshot {
    let scale = window.scale_factor();
    let size = window.viewport_size();
    let now = Instant::now();
    let plate = bar.entrance_play().plate(now);
    let (keys, geometry) = bar.glass_regions(size, scale, plate, now);
    let regions = geometry
        .iter()
        .map(|region| {
            (
                [region.left, region.top, region.right, region.bottom],
                region.corner_radii(region.right - region.left, region.bottom - region.top),
            )
        })
        .collect();
    let capsules = crate::bar_liquid::capsules(&keys, &geometry, scale, size);
    let liquid = bar.liquid.borrow();
    let bodies = match liquid.as_ref() {
        Some(liquid) => liquid
            .hills(&keys)
            .map(|hill| hill.and_then(|hill| hill.body.clone()))
            .collect(),
        None => vec![None; keys.len()],
    };
    let reach = keys
        .iter()
        .filter_map(|key| {
            let body = liquid.as_ref()?.body(*key)?;
            Some((
                *key,
                body.reach().into_iter().fold(0., f32::max),
                body.peak(),
                body.bound_px(),
            ))
        })
        .collect();
    Snapshot {
        keys,
        regions,
        geometry,
        capsules,
        bodies,
        idle: liquid.as_ref().map(Liquid::idle),
        reach,
    }
}

fn a_bar_of_liquid(islands: bool) {
    let out = std::path::PathBuf::from(
        std::env::var_os(OUT_ENV).unwrap_or_else(|| panic!("{OUT_ENV} names the output folder")),
    )
    .join(if islands { "islands" } else { "capsules" });
    std::fs::create_dir_all(&out).expect("output folder");
    let report = Rc::new(RefCell::new(String::new()));
    let sink_report = report.clone();
    let out_for_run = out.clone();
    Application::new().run(move |cx| {
        let report = sink_report;
        let out = out_for_run;
        std::mem::forget(crate::presentation::register().expect("presentation"));
        let reduced = crate::materials::reduced_motion();
        assert!(
            !reduced,
            "Windows animation effects are off on this machine: the liquid stays still"
        );
        let (_, mut values) = crate::theme_captures::themes()
            .into_iter()
            .next()
            .expect("a Theme");
        if islands {
            values.insert("modules.common.chip.enabled".to_owned(), "1".to_owned());
            values.insert("bar.background.islands".to_owned(), "1".to_owned());
        } else {
            values.insert("bar.frame.extent".to_owned(), "content".to_owned());
        }
        // The Effect Liquid given to this Bar, at its own defaults: what the core writes there.
        values.insert("bar.motion.liquid.enabled".to_owned(), "1".to_owned());
        let style = crate::theme_captures::style(
            &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
            &values,
        );
        let own = crate::bar_theme::liquid(&style);
        assert!(own.is_some(), "the Bar's style holds no liquid");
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
                        assert!(bar.theme.liquid.is_some(), "the Bar does not read its liquid");
                        // No material surface (it would capture the screen): the glass is drawn
                        // here, over the content, as Custom Glass with some Content depth does.
                        bar.without_material();
                        bar.over_forced = true;
                        bar.islands_forced = islands;
                        bar.theme.content_depth = 1.;
                        bar.theme.background = loof_style::Rgba::new(0.07, 0.08, 0.12, 0.42);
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
            for _ in 0..10 {
                let _ = handle.update(cx, |_, window, _| window.refresh());
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
            }
            let stats = crate::content_bridge::stats(hwnd);
            let (width, height) = stats.size;
            let mut text = format!(
                "scale {scale}; window {width}x{height}; mode {}\n\
                 liquid of the Bar: {own:?}\nreduced motion: {reduced}\n",
                if islands { "islands" } else { "capsules" }
            );
            assert!(stats.copied >= 1, "the bridge copied nothing: {stats:?}");

            // ---- at rest -----------------------------------------------------------------------
            let calm = handle
                .update(cx, |_, window, cx| snapshot(bar.read(cx), window))
                .expect("window");
            text.push_str(&format!(
                "at rest: {} capsule(s) {:?}\n  liquid idle: {:?}; bodies: {}\n",
                calm.keys.len(),
                calm.capsules,
                calm.idle,
                calm.bodies.iter().filter(|body| body.is_some()).count()
            ));
            assert_eq!(calm.idle, Some(true), "a calm Bar holds or waits for something");
            assert!(calm.bodies.iter().all(Option::is_none), "a calm Bar has a body");
            assert!(!calm.capsules.is_empty(), "the Bar has no capsule");

            // ---- the glass ---------------------------------------------------------------------
            let mut glass = OffscreenGlass::new(stats.luid).expect("a device on the adapter of GPUI");
            let screen = backdrop(width, height);
            glass.set_backdrop(&screen, width, height).expect("backdrop");
            let (over, blur) = handle
                .update(cx, |_, _, cx| {
                    let bar = bar.read(cx);
                    (bar.glass_over_of(), bar.theme.blur_radius)
                })
                .expect("window");
            let over = over.expect("the glass is over the content");
            text.push_str(&format!("glass over: {over:?}\n"));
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
            let size = (width, height);
            // The capsule clicked: the middle one, at its centre.
            let target = calm.capsules[calm.capsules.len() / 2];
            let center = (
                (target.rect[0] + target.rect[2]) / 2.,
                (target.rect[1] + target.rect[3]) / 2.,
            );
            let crop = {
                let middle = (center.0 * scale) as u32;
                let from = middle.saturating_sub(320).min(width.saturating_sub(640));
                (from, from + 640)
            };
            text.push_str(&format!(
                "click on {:?} at {center:?} (logical); pictures x4 of the columns {crop:?}\n",
                target.key
            ));
            // The glass is drawn at once, over the frame GPUI presented last; the pictures are
            // written at the end, so that writing them does not hold the liquid between two shots.
            let shoot = |shot: &Snapshot, glass: &mut OffscreenGlass| {
                let source = latest.lock().unwrap().expect("a content was published");
                let mut bodies = shot.bodies.clone().into_iter();
                glass.set_body(bodies.next().flatten().map(|body| (body, HillEdge::Top)));
                glass.set_more_bodies(bodies.collect());
                let drawn = glass
                    .draw(size, (0., 0.), &shot.regions, look, Some(over), Some(source), true)
                    .expect("the pass draws");
                let content = glass
                    .read_content()
                    .expect("the pass has a content")
                    .expect("readback");
                (drawn, content)
            };
            let mut pictures: Vec<(String, Shot)> = Vec::new();
            pictures.push(("calm".to_owned(), shoot(&calm, &mut glass)));

            // ---- a first click, to prepare the pass for a body (its first draw takes long) ------
            let _ = handle.update(cx, |_, window, cx| {
                if let Some(liquid) = bar.read(cx).liquid.borrow_mut().as_mut() {
                    liquid.tap(center);
                }
                window.refresh();
            });
            for _ in 0..4 {
                let _ = handle.update(cx, |_, window, _| window.refresh());
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
            let warm = handle
                .update(cx, |_, window, cx| snapshot(bar.read(cx), window))
                .expect("window");
            let started = Instant::now();
            let _ = shoot(&warm, &mut glass);
            text.push_str(&format!(
                "first draw with a body: {} ms\n",
                started.elapsed().as_millis()
            ));
            let settling = Instant::now();
            while settling.elapsed() < Duration::from_secs(8)
                && handle
                    .update(cx, |_, _, cx| {
                        bar.read(cx).liquid.borrow().as_ref().map(Liquid::idle)
                    })
                    .expect("window")
                    != Some(true)
            {
                let _ = handle.update(cx, |_, window, _| window.refresh());
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
            text.push_str(&format!(
                "back to rest after the first click: {} ms\n",
                settling.elapsed().as_millis()
            ));

            // ---- a click ---------------------------------------------------------------------
            let _ = handle.update(cx, |_, window, cx| {
                if let Some(liquid) = bar.read(cx).liquid.borrow_mut().as_mut() {
                    liquid.tap(center);
                }
                window.refresh();
            });
            let clicked = Instant::now();
            let mut most = 0f32;
            for instant in INSTANTS {
                while clicked.elapsed() < Duration::from_millis(instant) {
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                }
                let shot = handle
                    .update(cx, |_, window, cx| snapshot(bar.read(cx), window))
                    .expect("window");
                let moving: Vec<&Key> = shot
                    .keys
                    .iter()
                    .zip(&shot.bodies)
                    .filter_map(|(key, body)| body.as_ref().map(|_| key))
                    .collect();
                for (key, reach, _, bound) in &shot.reach {
                    most = most.max(*reach);
                    assert!(*reach <= bound + 1e-3, "{key:?} beyond its bound: {reach} > {bound}");
                }
                text.push_str(&format!(
                    "t+{} ms (asked {instant}): moving {moving:?}; reach/peak/bound {:?}\n",
                    clicked.elapsed().as_millis(),
                    shot.reach
                ));
                pictures.push((format!("click-t{instant:04}"), shoot(&shot, &mut glass)));
            }
            assert!(most > 0.05, "the click moved no outline ({most} px)");

            // ---- the pointer that sweeps along the capsule --------------------------------------
            for step in 0..12 {
                let at = (center.0 - 60. + step as f32 * 10., center.1);
                let _ = handle.update(cx, |_, window, cx| {
                    if let Some(liquid) = bar.read(cx).liquid.borrow_mut().as_mut() {
                        liquid.pointer(at);
                    }
                    window.refresh();
                });
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
            let swept = handle
                .update(cx, |_, window, cx| snapshot(bar.read(cx), window))
                .expect("window");
            text.push_str(&format!("after a sweep: reach/peak/bound {:?}\n", swept.reach));
            pictures.push(("sweep".to_owned(), shoot(&swept, &mut glass)));

            // ---- back to rest ----------------------------------------------------------------
            let settling = Instant::now();
            let mut back = None;
            while settling.elapsed() < Duration::from_secs(8) {
                let _ = handle.update(cx, |_, window, _| window.refresh());
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let idle = handle
                    .update(cx, |_, _, cx| {
                        bar.read(cx).liquid.borrow().as_ref().map(Liquid::idle)
                    })
                    .expect("window");
                if idle == Some(true) {
                    back = Some(settling.elapsed());
                    break;
                }
            }
            text.push_str(&format!("back to rest after the sweep: {back:?}\n"));
            assert!(back.is_some(), "the liquid never came back to rest");
            let rest = handle
                .update(cx, |_, window, cx| snapshot(bar.read(cx), window))
                .expect("window");
            assert!(rest.bodies.iter().all(Option::is_none), "a body stays at rest");
            pictures.push(("rest-again".to_owned(), shoot(&rest, &mut glass)));
            let dark = [40u8, 40, 48, 255].repeat((width * height) as usize);
            for (name, (drawn, content)) in &pictures {
                for (suffix, rgba) in [
                    ("", laid(&screen, drawn)),
                    ("-content", laid(&dark, content)),
                ] {
                    write_png(&out, &format!("{name}{suffix}.png"), width, height, &rgba);
                    let (zoomed_width, crop) = zoomed(&rgba, width, height, crop.0, crop.1, 4);
                    write_png(
                        &out,
                        &format!("{name}{suffix}-x4.png"),
                        zoomed_width,
                        height * 4,
                        &crop,
                    );
                }
            }

            // ---- what a frame of the liquid costs (CPU, this debug build) ---------------------
            let settings = crate::bar_liquid::settings(own, false).expect("settings");
            let frames = |taps: &[(f32, f32)]| {
                let mut liquid = Liquid::new(settings);
                for at in taps {
                    liquid.tap(*at);
                }
                let mut now = Instant::now();
                let mut costs = Vec::new();
                for _ in 0..600 {
                    now += Duration::from_micros(16_667);
                    let started = Instant::now();
                    let moving = liquid.frame(&rest.capsules, scale, now);
                    costs.push(started.elapsed().as_secs_f64() * 1e6);
                    if !moving {
                        break;
                    }
                }
                costs
            };
            let centers: Vec<(f32, f32)> = rest
                .capsules
                .iter()
                .map(|capsule| {
                    (
                        (capsule.rect[0] + capsule.rect[2]) / 2.,
                        (capsule.rect[1] + capsule.rect[3]) / 2.,
                    )
                })
                .collect();
            for (label, costs) in [("one capsule", frames(&[center])), ("every capsule", frames(&centers))]
            {
                let worst = costs.iter().copied().fold(0., f64::max);
                text.push_str(&format!(
                    "CPU per frame, {label} clicked: {} frames to rest; median {:.0} us, mean {:.0} us, worst {:.0} us{}\n",
                    costs.len(),
                    median(&costs),
                    mean(&costs),
                    worst,
                    if median(&costs) > 2_000. { " (over 2 ms)" } else { "" }
                ));
            }
            // Of which the simulation alone: the body of the capsule clicked, stepped.
            {
                let mut body = loof_style::bar_body::BarBody::new(
                    &settings,
                    (target.rect[2] - target.rect[0], target.rect[3] - target.rect[1]),
                    target.radii,
                    target.room,
                )
                .expect("a body");
                body.tap((target.rect[2] - target.rect[0]) / 2.);
                let mut now = Instant::now();
                let mut costs = Vec::new();
                for _ in 0..60 {
                    now += Duration::from_micros(16_667);
                    let started = Instant::now();
                    body.step(now);
                    costs.push(started.elapsed().as_secs_f64() * 1e6);
                }
                text.push_str(&format!(
                    "of which the simulation of the body clicked ({} nodes): median {:.0} us, worst {:.0} us\n",
                    body.body().nodes().len(),
                    median(&costs),
                    costs.iter().copied().fold(0., f64::max)
                ));
            }
            text.push_str(&format!(
                "capsule geometry (physical): {:?}\n",
                rest.geometry
                    .iter()
                    .map(|g| [g.left, g.top, g.right, g.bottom])
                    .collect::<Vec<_>>()
            ));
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
#[ignore = "opens a GPUI window outside every screen; needs LOOF_BAR_LIQUID_OUT, one per process"]
fn a_bar_of_liquid_capsules() {
    a_bar_of_liquid(false);
}

#[test]
#[ignore = "opens a GPUI window outside every screen; needs LOOF_BAR_LIQUID_OUT, one per process"]
fn a_bar_of_liquid_islands() {
    a_bar_of_liquid(true);
}
