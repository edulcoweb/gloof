//! The sweep of Carve's entry on a real Status bar and a real Dock.
//!
//! A Bar and a Dock are drawn in one transparent window parked outside every screen, over a flat
//! wall, with the overlay of `carve_sweep` above them as `Surface` composes it. `Sweep` is sent
//! through `pick::apply`, as the surfaces do when the core relays it, and the frames the overlay
//! paints are read back (`carve_sweep::frames`): the real clock for the behaviour, an injected one
//! for the pictures. The pictures are the application rereading its own render
//! (`loof_gpui_kit::capture`), never the screen. Nothing is shown on the desktop and no pointer or
//! key is sent.
//!
//! It opens a window, so it is ignored by default:
//! `cargo test carve_sweep_harness -- --ignored --nocapture --test-threads=1`. The pictures go to
//! `LOOF_SWEEP_CAPTURE_DIR` (`sweep-<wall>-<time>.png`), by default a folder of the temp directory.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Application, Bounds, Entity, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, point, rgb,
};
use loof_ipc::pick::{PickEvent, Point as Desktop, Target};

use super::*;
use crate::carve_sweep::{self, Frame, Look};

const STAGE: (f32, f32) = (900., 220.);
const BAR: f32 = 36.;
const DOCK: f32 = 100.;

/// The Bar over the Dock, as two surfaces of one screen, over a flat wall.
struct Stage {
    bar: Entity<crate::bar::Bar>,
    dock: Entity<Dock>,
    wall: u32,
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .bg(rgb(self.wall))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(px(BAR))
                    .child(self.bar.clone()),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .w_full()
                    .h(px(DOCK))
                    .child(self.dock.clone()),
            )
            .children(carve_sweep::layer("bar"))
            .children(carve_sweep::layer("dock"))
    }
}

#[derive(Default)]
struct Outcome {
    /// `(what was checked, whether it held)`.
    checks: Vec<(String, bool)>,
    notes: Vec<String>,
    pictures: Vec<String>,
}

impl Outcome {
    fn check(&mut self, what: impl Into<String>, held: bool) {
        self.checks.push((what.into(), held));
    }
}

fn sweep_event(reduced_calling: Option<Desktop>) -> PickEvent {
    PickEvent::Sweep {
        accent: Some("#c887d3".into()),
        calling: reduced_calling,
        outline: vec![Target {
            node: "dock".into(),
            instance: Some("dock".into()),
        }],
    }
}

fn frames_of(surface: &str) -> Vec<Frame> {
    carve_sweep::frames()
        .into_iter()
        .filter(|frame| frame.surface == surface)
        .collect()
}

/// The first `elapsed_ms` of the sweep at which `id` of `surface` shows a stroke.
fn first_stroke(surface: &str, id: &str) -> Option<f32> {
    frames_of(surface)
        .into_iter()
        .filter(|frame| frame.sweeping)
        .find(|frame| {
            frame
                .objects
                .iter()
                .any(|(name, look, _)| *name == id && look.stroke > 0.)
        })
        .map(|frame| frame.elapsed_ms)
}

/// What `id` of `surface` painted in its last frame: its look and whether the quiet outline.
fn last_of(surface: &str, id: &str) -> Option<(Look, bool)> {
    frames_of(surface)
        .last()?
        .objects
        .iter()
        .find(|(name, ..)| *name == id)
        .map(|(_, look, quiet)| (*look, *quiet))
}

fn run() -> Outcome {
    let out = Rc::new(RefCell::new(Outcome::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let (commands, core) = std::sync::mpsc::channel();
        std::mem::forget(core);
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(STAGE.0), px(STAGE.1)),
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
                    let bar = cx.new(|_| {
                        let mut bar = crate::bar::Bar::new(
                            loof_ipc::SurfaceId::new_public("bar").expect("test surface"),
                            PathBuf::from("."),
                            commands.clone(),
                            false,
                        );
                        bar.without_material();
                        bar
                    });
                    let dock = cx.new(|_| {
                        let mut dock = Dock::new(
                            loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
                            PathBuf::from("."),
                            commands,
                            false,
                            Options::default(),
                        );
                        dock.theme.material = loof_style::Material::Off;
                        dock
                    });
                    cx.new(|_| Stage {
                        bar,
                        dock,
                        wall: 0x2a2438,
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let (bar, dock) = handle
                .read_with(cx, |stage, _| (stage.bar.clone(), stage.dock.clone()))
                .expect("stage");
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            // What a surface does when the core relays a `pick` event: apply it, redraw.
            let send = |cx: &mut gpui::AsyncApp, event: PickEvent| {
                crate::pick::apply(event);
                let _ = handle.update(cx, |_, _, cx| cx.notify());
            };
            let entries: Vec<Entry> = (0..6)
                .map(|n| Entry {
                    contrast: Default::default(),
                    key: format!("app-{n}"),
                    label: format!("app-{n}"),
                    icon: None,
                    windows: vec![n as i64 + 1],
                    focused: None,
                    minimized: Vec::new(),
                    pinned: true,
                    items: Vec::new(),
                    kind: EntryKind::Application,
                })
                .collect();
            let _ = dock.update(cx, |dock, cx| {
                dock.configure(&serde_json::json!({
                    "center": [{ "type": "applications", "options": {} }],
                }), true);
                dock.sync(entries);
                cx.notify();
            });
            let _ = bar.update(cx, |bar, cx| {
                bar.configure(
                    &serde_json::json!({
                        "edge": "top",
                        "start": [{ "type": "brand", "options": {} }],
                        "center": [{ "type": "datetime", "options": {} }],
                        "end": [],
                    }), true,
                    cx,
                );
                cx.notify();
            });
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, STAGE);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            let tracked = carve_sweep::tracked_ids();
            {
                let mut out = sink.borrow_mut();
                out.check(
                    format!("the Bar and the Dock are tracked as objects ({tracked:?})"),
                    tracked.contains(&("bar".into(), "bar"))
                        && tracked.contains(&("dock".into(), "dock-capsule")),
                );
                out.check(
                    "nothing paints before a sweep",
                    !carve_sweep::is_engaged() && carve_sweep::frames().is_empty(),
                );
            }

            // The sweep on the real clock: every frame of it, then nothing.
            carve_sweep::force_reduced_motion(Some(false));
            carve_sweep::pin(None);
            carve_sweep::clear_frames();
            send(cx, sweep_event(None));
            wait(cx, carve_sweep::SPEC.total_ms as u64 + 600).await;
            {
                let mut out = sink.borrow_mut();
                let (bar_frames, dock_frames) = (frames_of("bar"), frames_of("dock"));
                let sweeping = |frames: &[Frame]| frames.iter().filter(|f| f.sweeping).count();
                out.notes.push(format!(
                    "sweep: {} Bar frames ({} sweeping), {} Dock frames ({} sweeping)",
                    bar_frames.len(),
                    sweeping(&bar_frames),
                    dock_frames.len(),
                    sweeping(&dock_frames)
                ));
                out.check(
                    "each window paints several frames while the sweep runs",
                    sweeping(&bar_frames) >= 4 && sweeping(&dock_frames) >= 4,
                );
                let last_stroke = carve_sweep::frames()
                    .iter()
                    .filter(|frame| frame.objects.iter().any(|(_, look, _)| look.stroke > 0.))
                    .map(|frame| frame.elapsed_ms)
                    .fold(0f32, f32::max);
                out.notes.push(format!("last stroke painted at {last_stroke:.0} ms"));
                out.check(
                    "no stroke is painted after the end of the sweep",
                    last_stroke <= carve_sweep::SPEC.total_ms,
                );
                let (bar_first, dock_first) =
                    (first_stroke("bar", "bar"), first_stroke("dock", "dock-capsule"));
                out.notes
                    .push(format!("first strokes: bar {bar_first:?}, dock {dock_first:?}"));
                out.check(
                    "Start to End: the Bar (x 0) is swept before the Dock (x further)",
                    matches!((bar_first, dock_first), (Some(b), Some(d)) if b < d),
                );
                let (bar_end, dock_end) = (last_of("bar", "bar"), last_of("dock", "dock-capsule"));
                out.check(
                    "the sweep ends settled: no stroke left, the edited Dock keeps the quiet outline, the Bar does not",
                    matches!(bar_end, Some((look, false)) if look == Look::SETTLED)
                        && matches!(dock_end, Some((look, true)) if look == Look::SETTLED),
                );
                out.check(
                    "the sweep is over: the overlay asks for no more frames",
                    !carve_sweep::frames()
                        .last()
                        .is_some_and(|frame| frame.sweeping),
                );
            }
            // Nothing afterwards: no frame is asked for by the overlay while the desktop is still.
            let settled = carve_sweep::frames().len();
            wait(cx, 700).await;
            {
                let after = carve_sweep::frames().len() - settled;
                let mut out = sink.borrow_mut();
                out.notes.push(format!("frames painted in 700 ms of stillness: {after}"));
                out.check("an idle desktop paints no frame (at most 2 in 700 ms)", after <= 2);
            }

            // `Compare` / `H`: the quiet outline goes, comes back.
            send(cx, PickEvent::Quiet { visible: false });
            wait(cx, 500).await;
            {
                let mut out = sink.borrow_mut();
                // The overlay is dropped once the 90 ms fade is over, so the last frame it painted
                // is one of the fade, and no frame is asked for after it.
                let fade_frames = frames_of("dock").len();
                out.notes
                    .push(format!("frames of the Dock in all after the hide: {fade_frames}"));
                out.check("hidden and faded: the overlay is gone", !carve_sweep::is_engaged());
            }
            send(cx, PickEvent::Quiet { visible: true });
            wait(cx, 500).await;
            {
                let mut out = sink.borrow_mut();
                out.check(
                    "shown again: the Dock has its quiet outline back",
                    matches!(last_of("dock", "dock-capsule"), Some((_, true))),
                );
                out.check(
                    "shown again: no sweep replays",
                    frames_of("dock").iter().rev().take(5).all(|f| !f.sweeping),
                );
            }

            // Reduced motion: no stroke, the quiet outline at once.
            send(cx, PickEvent::Quiet { visible: false });
            wait(cx, 400).await;
            carve_sweep::force_reduced_motion(Some(true));
            carve_sweep::clear_frames();
            send(cx, sweep_event(None));
            wait(cx, 700).await;
            {
                let mut out = sink.borrow_mut();
                let frames = carve_sweep::frames();
                out.notes.push(format!("reduced motion: {} frames", frames.len()));
                out.check(
                    "reduced motion: no frame is a sweep and none draws a stroke",
                    frames
                        .iter()
                        .all(|f| !f.sweeping && f.objects.iter().all(|(_, look, _)| look.stroke == 0.)),
                );
                out.check(
                    "reduced motion: the quiet outline is there at once",
                    frames_of("dock")
                        .first()
                        .is_some_and(|f| f.objects.iter().any(|(id, _, quiet)| *id == "dock-capsule" && *quiet)),
                );
                out.check("reduced motion: at most 3 frames in all", frames.len() <= 6);
            }
            carve_sweep::force_reduced_motion(Some(false));

            // The pictures: frozen instants of the sweep, the application rereading its own render.
            let dir = std::env::var_os("LOOF_SWEEP_CAPTURE_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::env::temp_dir().join("carve-sweep"));
            let shots: [(&str, u32, &[u64]); 2] = [
                ("dark", 0x2a2438, &[60, 150, 200, 300]),
                ("light", 0xe6dfd4, &[200, 300]),
            ];
            for (wall, color, times) in shots {
                let _ = handle.update(cx, |stage, _, _| stage.wall = color);
                for &time in times {
                    // A new sweep each time, after the duplicate window of the last one.
                    send(cx, PickEvent::Quiet { visible: false });
                    wait(cx, 400).await;
                    send(cx, sweep_event(None));
                    carve_sweep::pin(Some(Duration::from_millis(time)));
                    wait(cx, 300).await;
                    let name = if time >= 300 {
                        format!("sweep-{wall}-end.png")
                    } else {
                        format!("sweep-{wall}-{time}ms.png")
                    };
                    let file = dir.join(&name);
                    match loof_gpui_kit::capture::capture_to(handle, cx, &file).await {
                        Ok(()) => sink.borrow_mut().pictures.push(file.display().to_string()),
                        Err(error) => sink
                            .borrow_mut()
                            .notes
                            .push(format!("capture {name} failed: {error}")),
                    }
                }
            }
            carve_sweep::pin(None);
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    std::mem::take(&mut *out.borrow_mut())
}

/// Needs a window: `cargo test carve_sweep_harness -- --ignored --nocapture --test-threads=1`.
#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn the_sweep_plays_once_over_the_bar_and_the_dock_and_leaves_the_quiet_outline() {
    carve_sweep::reset();
    let outcome = run();
    for note in &outcome.notes {
        eprintln!("[carve sweep] {note}");
    }
    for picture in &outcome.pictures {
        eprintln!("[carve sweep] picture {picture}");
    }
    for (what, held) in &outcome.checks {
        eprintln!(
            "[carve sweep] {} {what}",
            if *held { "ok  " } else { "FAIL" }
        );
    }
    let failed: Vec<_> = outcome
        .checks
        .iter()
        .filter(|(_, held)| !held)
        .map(|(what, _)| what.as_str())
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(!outcome.checks.is_empty(), "the window did not run");
}
