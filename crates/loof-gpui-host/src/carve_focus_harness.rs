//! The object Carve has selected, brought out on a real Dock and a real Status bar.
//!
//! A Status bar and a Dock are drawn in one transparent window parked outside every screen, over a flat
//! wall, with the overlays of the shell above them as `Surface` composes them (Pick's, the sweep's, the
//! focus's). `Focus` is sent through `pick::apply`, as the surfaces do when the core relays it, and the
//! pictures are the application rereading its own render (`loof_gpui_kit::capture`), never the screen.
//! Nothing is shown on the desktop and no pointer or key is sent.
//!
//! It opens a window, so it is ignored by default:
//! `cargo test carve_focus_harness -- --ignored --nocapture --test-threads=1`. The pictures go to
//! `LOOF_FOCUS_CAPTURE_DIR` (`focus-<what>.png`), by default a folder of the temp directory.
//!
//! What it shows, with reduced motion (the outline is then in its final state at once):
//! a Dock that auto-hides, retracted, then held out as the selected object; a Dock with no module,
//! which shows its footprint; a Status bar; Pick on the same Dock, which keeps its own outline.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Application, Bounds, Entity, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, point, rgb,
};
use loof_ipc::pick::{PickEvent, Target};

use super::*;
use crate::{carve_focus, carve_sweep};

const STAGE: (f32, f32) = (900., 260.);
const BAR: f32 = 36.;
const DOCK: f32 = 120.;
const SURFACE: &str = "dock-2";

/// The Bar over the Dock, as two surfaces of one screen, over a flat wall.
struct Stage {
    bar: Entity<crate::bar::Bar>,
    dock: Entity<Dock>,
    commands: std::sync::mpsc::Sender<crate::core_link::Command>,
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .bg(rgb(0x2a2438))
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
            .children(crate::pick::layer(SURFACE, self.commands.clone()))
            .children(crate::carve_focus::layer("main"))
            .children(crate::carve_focus::layer(SURFACE))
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

fn focus(node: &str, instance: &str) -> PickEvent {
    PickEvent::Focus {
        target: Some(Target {
            node: node.into(),
            instance: Some(instance.into()),
        }),
        accent: Some("#c887d3".into()),
        also: Vec::new(),
        release: false,
        strip: false,
    }
}

fn nothing() -> PickEvent {
    PickEvent::Focus {
        target: None,
        accent: None,
        also: Vec::new(),
        release: false,
        strip: false,
    }
}

fn entries(count: usize) -> Vec<Entry> {
    (0..count)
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
        .collect()
}

fn footprint_tracked() -> bool {
    carve_sweep::tracked_ids()
        .iter()
        .any(|(surface, id)| surface == SURFACE && *id == carve_focus::FOOTPRINT)
}

fn run() -> Outcome {
    let out = Rc::new(RefCell::new(Outcome::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        // The layer of the desktop opens no window on any screen.
        crate::pick_layer::keep_off_the_screens_for_test();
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
                    let stage_commands = commands.clone();
                    let bar = cx.new(|_| {
                        let mut bar = crate::bar::Bar::new(
                            loof_ipc::SurfaceId::new_public("main").expect("test surface"),
                            PathBuf::from("."),
                            commands.clone(),
                            false,
                        );
                        bar.without_material();
                        bar
                    });
                    let dock = cx.new(|_| {
                        let mut dock = Dock::new(
                            loof_ipc::SurfaceId::new_public(SURFACE).expect("test surface"),
                            PathBuf::from("."),
                            commands,
                            false,
                            Options {
                                auto_hide: Some(AutoHide {
                                    delay_ms: 100,
                                    wake_px: 4,
                                    wake_delay_ms: 50,
                                }),
                                ..Options::default()
                            },
                        );
                        dock.theme.material = loof_style::Material::Off;
                        dock
                    });
                    cx.new(|_| Stage {
                        bar,
                        dock,
                        commands: stage_commands,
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
                let _ = dock.update(cx, |_, cx| cx.notify());
                let _ = bar.update(cx, |_, cx| cx.notify());
            };
            let dir = std::env::var_os("LOOF_FOCUS_CAPTURE_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::env::temp_dir().join("carve-focus"));
            let shoot = async |cx: &mut gpui::AsyncApp, name: &str| {
                let file = dir.join(format!("focus-{name}.png"));
                match loof_gpui_kit::capture::capture_to(handle, cx, &file).await {
                    Ok(()) => sink.borrow_mut().pictures.push(file.display().to_string()),
                    Err(error) => sink
                        .borrow_mut()
                        .notes
                        .push(format!("capture {name} failed: {error}")),
                }
            };
            let _ = dock.update(cx, |dock, cx| {
                dock.configure(
                    &serde_json::json!({
                        "center": [{ "type": "applications", "options": {} }],
                    }),
                    true,
                );
                dock.sync(entries(5));
                cx.notify();
            });
            let _ = bar.update(cx, |bar, cx| {
                bar.configure(
                    &serde_json::json!({
                        "edge": "top",
                        "start": [{ "type": "brand", "options": {} }],
                        "center": [{ "type": "datetime", "options": {} }],
                        "end": [],
                    }),
                    true,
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
            carve_focus::force_reduced_motion_for_test(Some(true));
            carve_focus::lose_link();
            carve_focus::force_reduced_motion_for_test(Some(true));

            // 1. A Dock that auto-hides, retracted: nothing of it on the desktop.
            let _ = dock.update(cx, |dock, cx| {
                dock.hide.hidden = true;
                dock.apply_hide(Instant::now(), cx);
            });
            wait(cx, 900).await;
            shoot(cx, "1-retracted").await;
            {
                let mut out = sink.borrow_mut();
                out.check(
                    "no object is selected: the Dock holds nothing out",
                    !carve_focus::holds_open(SURFACE),
                );
                out.check(
                    "retracted, it paints no focus layer",
                    carve_focus::layer(SURFACE).is_none(),
                );
            }

            // 2. Selected in Carve: it comes out, outlined, with its name.
            send(cx, focus("dock", SURFACE));
            let _ = dock.update(cx, |dock, cx| {
                let held = dock.hold_for_carve(Instant::now(), cx);
                assert!(held, "the selected Dock is held");
            });
            wait(cx, 900).await;
            shoot(cx, "2-held-out").await;
            {
                let hidden = dock
                    .read_with(cx, |dock, _| dock.hide.hidden)
                    .unwrap_or(true);
                let mut out = sink.borrow_mut();
                out.check("selected, the retracted Dock is out again", !hidden);
                out.check(
                    "the focus layer has something to paint on the Dock",
                    carve_focus::layer(SURFACE).is_some(),
                );
                out.check(
                    "the Status bar is not the object brought out",
                    carve_focus::layer("main").is_none(),
                );
            }
            // Held: the countdown never runs, however long.
            let _ = dock.update(cx, |dock, cx| {
                for _ in 0..3 {
                    dock.hold_for_carve(Instant::now(), cx);
                }
            });
            wait(cx, 400).await;
            {
                let hidden = dock
                    .read_with(cx, |dock, _| dock.hide.hidden)
                    .unwrap_or(true);
                sink.borrow_mut()
                    .check("held, it does not retract", !hidden);
            }

            // 3. `Compare` held: the layer goes, the Dock is let go.
            send(cx, PickEvent::Quiet { visible: false });
            wait(cx, 300).await;
            {
                let mut out = sink.borrow_mut();
                out.check(
                    "Compare held: the Dock is no longer held out",
                    !carve_focus::holds_open(SURFACE),
                );
                out.check(
                    "Compare held: nothing is painted",
                    carve_focus::layer(SURFACE).is_none(),
                );
            }
            send(cx, PickEvent::Quiet { visible: true });
            wait(cx, 300).await;
            sink.borrow_mut().check(
                "released: the Dock is held out again",
                carve_focus::holds_open(SURFACE),
            );

            // 4. Pick on, with this Dock as its selection: Pick draws the outline, the layer the name.
            send(
                cx,
                PickEvent::Start {
                    accent: Some("#9d4fb3".into()),
                },
            );
            send(
                cx,
                PickEvent::Show {
                    selection: Some(Target {
                        node: "dock".into(),
                        instance: Some(SURFACE.into()),
                    }),
                    scope: Vec::new(),
                    targets: Vec::new(),
                    hot: None,
                    carry: None,
                    info: None,
                    fresh: None,
                    accepts: Vec::new(),
                },
            );
            wait(cx, 700).await;
            shoot(cx, "4-with-pick").await;
            sink.borrow_mut().check(
                "Pick outlines the same Dock: the focus leaves the outline to it",
                crate::pick::outlines_object("dock", SURFACE),
            );
            send(cx, PickEvent::End);

            // 5. A Dock with no module: it draws nothing, so its footprint is shown.
            let _ = dock.update(cx, |dock, cx| {
                dock.options.auto_hide = None;
                dock.hide = HideState::default();
                dock.configure(
                    &serde_json::json!({ "start": [], "center": [], "end": [] }),
                    true,
                );
                dock.sync(Vec::new());
                cx.notify();
            });
            wait(cx, 600).await;
            sink.borrow_mut().check(
                "selected and holding nothing, the Dock tracks its footprint",
                footprint_tracked(),
            );
            shoot(cx, "5-empty-dock").await;
            send(cx, nothing());
            wait(cx, 400).await;
            {
                let mut out = sink.borrow_mut();
                out.check(
                    "nothing selected: the footprint is gone",
                    !footprint_tracked(),
                );
                out.check(
                    "nothing selected: the Dock holds nothing out and paints nothing",
                    !carve_focus::holds_open(SURFACE) && carve_focus::layer(SURFACE).is_none(),
                );
            }
            shoot(cx, "5b-empty-dock-let-go").await;

            // 6. A Status bar.
            send(cx, focus("bar", "main"));
            wait(cx, 500).await;
            shoot(cx, "6-bar").await;
            {
                let mut out = sink.borrow_mut();
                out.check(
                    "a Status bar is outlined and never held out",
                    carve_focus::layer("main").is_some() && !carve_focus::holds_open("main"),
                );
            }

            // 7. The link is lost: everything goes.
            carve_focus::lose_link();
            carve_focus::force_reduced_motion_for_test(Some(true));
            let _ = handle.update(cx, |_, _, cx| cx.notify());
            wait(cx, 200).await;
            sink.borrow_mut().check(
                "a lost link lets go of the Status bar",
                carve_focus::layer("main").is_none(),
            );
            carve_focus::force_reduced_motion_for_test(None);
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    std::mem::take(&mut *out.borrow_mut())
}

/// Needs a window: `cargo test carve_focus_harness -- --ignored --nocapture --test-threads=1`.
#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn the_selected_object_comes_out_and_is_outlined_on_a_real_dock_and_bar() {
    carve_sweep::reset();
    carve_focus::lose_link();
    let outcome = run();
    for note in &outcome.notes {
        eprintln!("[carve focus] {note}");
    }
    for picture in &outcome.pictures {
        eprintln!("[carve focus] picture {picture}");
    }
    for (what, held) in &outcome.checks {
        eprintln!(
            "[carve focus] {} {what}",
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
