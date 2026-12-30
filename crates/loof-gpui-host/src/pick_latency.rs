//! Pick on a real Dock: from the pointer move to the outline on screen, and the clicks
//! Pick takes or lets through.
//!
//! The real `Dock` is drawn in a transparent popup window parked outside every screen, like
//! `dock_render`, with the overlay of Pick above it. The input is posted to the window
//! (`WM_MOUSEMOVE`, `WM_LBUTTONDOWN`), through the thread's queue and GPUI's window procedure; the
//! real cursor does not move, and `Shift` is held in this thread's keyboard state only. Two runs of
//! pointer moves, each crossing from one icon to the next:
//!
//! - **paced**: 30 moves a second;
//! - **burst**: a move every 4 ms, a new icon every other move (a fast sweep).
//!
//! Each run reports the time to the paint of the outline and to the start of the next frame, after
//! the frame that carries it was presented. Then a click on an icon: Pick takes it (`pick.select`,
//! the Dock sends nothing), and a `Shift` click goes to the Dock.
//!
//! It opens a window, so it is ignored by default:
//! `cargo test pick_latency -- --ignored --nocapture`.
//!
//! The same windows, a Dock and a Status bar, carry the checks of Carve's menus and of what
//! Pick tags: the right click on the background offers `Carve this Dock` / `Carve this
//! Status bar` and an item keeps its own menu only; the zones and the modules are tagged as
//! Settings expects (`dock.start`, `zone:index`); with Pick on, the right click is Pick's. The menus
//! asked for are recorded by `carve_menu::spy`, never opened: no popup shows on the desktop.
//! `cargo test carve -- --ignored --nocapture --test-threads=1` runs them, one window at a time.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui::{
    Application, Bounds, Entity, Pixels, Point, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, point,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};

use super::*;
use crate::core_link::Command as CoreCommand;

const STAGE: (f32, f32) = (1_600., 160.);
const MOVES: usize = 120;
/// `MK_LBUTTON` of a mouse message: the left button is down.
const MK_LBUTTON: usize = 0x0001;

/// The Dock and, above it, the overlay of Pick, as `Surface` composes them.
struct Stage {
    dock: Entity<Dock>,
    pick: std::sync::mpsc::Sender<CoreCommand>,
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.dock.clone())
            .children(crate::pick::layer("dock", self.pick.clone()))
    }
}

#[derive(Debug, Default)]
struct Run {
    label: &'static str,
    paint: Vec<Duration>,
    present: Vec<Duration>,
    queue: Vec<Duration>,
}

impl Run {
    fn line(&self) -> String {
        let ms = |samples: &[Duration], rank| {
            crate::pick::percentile(samples, rank)
                .map_or("–".into(), |d| format!("{:.1}", d.as_secs_f64() * 1000.))
        };
        format!(
            "{:<10} n={:<4} paint p50 {} p95 {} ms · present p50 {} p95 {} max {} ms · queue p95 {} ms",
            self.label,
            self.present.len(),
            ms(&self.paint, 0.5),
            ms(&self.paint, 0.95),
            ms(&self.present, 0.5),
            ms(&self.present, 0.95),
            ms(&self.present, 1.0),
            ms(&self.queue, 0.95),
        )
    }
}

#[derive(Debug, Default)]
struct Outcome {
    runs: Vec<Run>,
    first_hover: Option<Vec<String>>,
    /// Whether a plain click was taken by Pick, and whether the Dock heard it.
    plain: (bool, bool),
    /// The same for a `Shift` click.
    shifted: (bool, bool),
    items: usize,
}

fn sent(receiver: &Receiver<CoreCommand>) -> Vec<(&'static str, serde_json::Value)> {
    receiver
        .try_iter()
        .map(|command| (command.method, command.params))
        .collect()
}

fn run() -> Outcome {
    let out = Rc::new(RefCell::new(Outcome::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        let sink = sink;
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let (pick_tx, pick_rx) = std::sync::mpsc::channel();
        let (dock_tx, dock_rx) = std::sync::mpsc::channel();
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
                    let dock = cx.new(|_| {
                        let mut dock = Dock::new(
                            loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
                            PathBuf::from("."),
                            dock_tx,
                            false,
                            Options::default(),
                        );
                        dock.theme.material = loof_style::Material::Off;
                        dock
                    });
                    cx.new(|_| Stage {
                        dock,
                        pick: pick_tx,
                    })
                },
            )
            .expect("window");
        crate::pick::apply(loof_ipc::pick::PickEvent::Start { accent: None });
        cx.spawn(async move |cx| {
            let dock = handle
                .read_with(cx, |stage, _| stage.dock.clone())
                .expect("stage");
            let entries: Vec<Entry> = (0..8)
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
                dock.configure(
                    &serde_json::json!({
                        "center": [{ "type": "applications", "options": {} }],
                    }),
                    true,
                );
                dock.sync(entries);
                cx.notify();
            });
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, STAGE);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            let centers: Vec<Point<Pixels>> = crate::pick::spots("dock")
                .iter()
                .filter(|spot| spot.node == "dock.items")
                .map(|spot| spot.bounds.center())
                .collect();
            sink.borrow_mut().items = centers.len();
            if centers.len() < 2 {
                let _ = cx.update(|cx| cx.quit());
                return;
            }
            let scale = handle
                .update(cx, |_, window, _| window.scale_factor())
                .unwrap_or(1.);
            let hwnd = handle
                .update(cx, |_, window, _| crate::native::hwnd_of(window))
                .ok()
                .flatten();
            // GPUI's dispatch is private to its crate: the input goes through the window's queue.
            let post = |message: u32, buttons: usize, at: Point<Pixels>| {
                let (x, y) = (
                    (f32::from(at.x) * scale).round() as i32,
                    (f32::from(at.y) * scale).round() as i32,
                );
                if let Some(hwnd) = hwnd {
                    // SAFETY: a message to this process's own window.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            message,
                            WPARAM(buttons),
                            LPARAM(((y & 0xffff) << 16 | (x & 0xffff)) as isize),
                        );
                    }
                }
            };
            let mut runs = Vec::new();
            for label in ["paced", "burst"] {
                crate::pick::apply(loof_ipc::pick::PickEvent::Start { accent: None });
                let (moves, pause) = match label {
                    "burst" => (MOVES * 4, 4),
                    _ => (MOVES, 33),
                };
                for step in 0..moves {
                    let at = match label {
                        "burst" => centers[(step / 2) % centers.len()],
                        _ => centers[step % centers.len()],
                    };
                    post(WM_MOUSEMOVE, 0, at);
                    wait(cx, pause).await;
                }
                wait(cx, 200).await;
                let (paint, present, queue) = crate::pick::samples();
                runs.push(Run {
                    label,
                    paint,
                    present,
                    queue,
                });
            }
            // What the host tells Settings for an icon.
            let first_hover = sent(&pick_rx)
                .into_iter()
                .find(|(method, _)| *method == loof_ipc::pick::method::HOVER)
                .map(|(_, params)| {
                    params["chain"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|link| {
                            let node = link["node"].as_str().unwrap_or_default();
                            match link["instance"].as_str() {
                                Some(instance) => format!("{node}[{instance}]"),
                                None => node.to_owned(),
                            }
                        })
                        .collect()
                });
            // A click, then a Shift click, on the second icon.
            let target = centers[1];
            let click = async |cx: &mut gpui::AsyncApp, shift: bool| {
                post(WM_MOUSEMOVE, 0, target);
                wait(cx, 50).await;
                let _ = sent(&pick_rx);
                let _ = sent(&dock_rx);
                // `Shift` held for this thread only: GPUI reads it with `GetKeyState`.
                let mut keys = [0u8; 256];
                // SAFETY: the keyboard state of the calling thread, a 256-byte buffer.
                unsafe {
                    let _ = GetKeyboardState(&mut keys);
                    let mut held = keys;
                    held[usize::from(VK_SHIFT.0)] = if shift { 0x80 } else { 0 };
                    let _ = SetKeyboardState(&held);
                }
                post(WM_LBUTTONDOWN, MK_LBUTTON, target);
                wait(cx, 30).await;
                post(WM_LBUTTONUP, 0, target);
                wait(cx, 200).await;
                // SAFETY: as above.
                unsafe {
                    let _ = SetKeyboardState(&keys);
                }
                let taken = sent(&pick_rx)
                    .iter()
                    .any(|(method, _)| *method == loof_ipc::pick::method::SELECT);
                let heard = !sent(&dock_rx).is_empty();
                (taken, heard)
            };
            let plain = click(cx, false).await;
            let shifted = click(cx, true).await;
            {
                let mut out = sink.borrow_mut();
                out.runs = runs;
                out.first_hover = first_hover;
                out.plain = plain;
                out.shifted = shifted;
            }
            crate::pick::apply(loof_ipc::pick::PickEvent::End);
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

#[test]
#[ignore = "opens a GPUI window outside every screen and posts pointer moves to it"]
fn pick_latency_outlines_the_part_under_the_pointer_within_50_ms_at_p95() {
    let outcome = run();
    eprintln!("items tagged: {}", outcome.items);
    eprintln!("first hover: {:?}", outcome.first_hover);
    for run in &outcome.runs {
        eprintln!("{}", run.line());
    }
    eprintln!(
        "plain click: taken {} · dock heard {} | shift click: taken {} · dock heard {}",
        outcome.plain.0, outcome.plain.1, outcome.shifted.0, outcome.shifted.1
    );
    assert!(outcome.items >= 2, "the Dock tagged its items");
    let hover = outcome.first_hover.expect("a hover was told");
    assert_eq!(hover.get(1).map(String::as_str), Some("dock.items"));
    assert!(hover.last().is_some_and(|node| node.starts_with("dock[")));
    assert_eq!(outcome.plain, (true, false), "Pick takes a plain click");
    assert!(!outcome.shifted.0, "Pick lets a Shift click through");
    for run in &outcome.runs {
        let p95 = crate::pick::percentile(&run.present, 0.95).expect("samples");
        assert!(p95 < Duration::from_millis(50), "{}", run.line());
    }
}

// ---------------------------------------------------------------------------------------------
// The menus of Carve and the zones of Pick on the real surfaces
// ---------------------------------------------------------------------------------------------

/// `MK_RBUTTON` of a mouse message: the right button is down.
const MK_RBUTTON: usize = 0x0002;

/// A surface and, above it, the overlay of Pick, as `Surface` composes them.
struct Under {
    view: gpui::AnyView,
    name: &'static str,
    pick: std::sync::mpsc::Sender<CoreCommand>,
}

impl Render for Under {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.view.clone())
            .children(crate::pick::layer(self.name, self.pick.clone()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Which {
    Dock,
    Bar,
}

/// What a surface did with the right clicks and what it tagged.
#[derive(Debug, Default)]
struct Carved {
    /// The drop zones tagged: node and instance.
    zones: Vec<(String, Option<String>)>,
    /// The instance of every module tagged.
    modules: Vec<String>,
    /// A point of the background was found.
    background_found: bool,
    /// Menus asked for by a right click on the background: owner and labels of the entries.
    background: Vec<(String, Vec<String>)>,
    /// Menus asked for by a right click on an item: owners.
    item: Vec<String>,
    /// While Pick is on: the menus asked for, and whether Pick told the click to Settings.
    in_pick: (Vec<String>, bool),
}

fn labels(entries: &[crate::popup::MenuEntry]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            crate::popup::MenuEntry::Action { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect()
}

/// The first point of the box of `node` that the hit test answers with `background` for: what
/// shows between the items.
fn background_point(
    spots: &[crate::pick::Spot],
    node: &str,
    background: &str,
) -> Option<Point<Pixels>> {
    let bounds = spots.iter().find(|spot| spot.node == node)?.bounds;
    let origin = point(px(0.), px(0.));
    let whole = |value: Pixels| f32::from(value) as i32;
    (whole(bounds.top())..whole(bounds.bottom()))
        .step_by(2)
        .find_map(|y| {
            (whole(bounds.left())..whole(bounds.right())).find_map(|x| {
                let at = point(px(x as f32), px(y as f32));
                let chain = crate::pick::hit(spots, at, origin);
                (chain.first().map(|link| link.node.as_str()) == Some(background)).then_some(at)
            })
        })
}

fn drive(which: Which) -> Carved {
    let out = Rc::new(RefCell::new(Carved::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        let sink = sink;
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let (pick_tx, pick_rx) = std::sync::mpsc::channel();
        let (commands, core) = std::sync::mpsc::channel();
        std::mem::forget(core);
        let (stage, name) = match which {
            Which::Dock => ((1_600., 300.), "dock"),
            Which::Bar => ((1_200., 36.), "bar"),
        };
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    let id = loof_ipc::SurfaceId::new_public(name).expect("test surface");
                    let view: gpui::AnyView = match which {
                        Which::Dock => cx
                            .new(|_| {
                                let mut dock = Dock::new(
                                    id,
                                    PathBuf::from("."),
                                    commands,
                                    false,
                                    Options::default(),
                                );
                                dock.theme.material = loof_style::Material::Off;
                                dock
                            })
                            .into(),
                        Which::Bar => cx
                            .new(|_| {
                                let mut bar =
                                    crate::bar::Bar::new(id, PathBuf::from("."), commands, false);
                                bar.without_material();
                                bar
                            })
                            .into(),
                    };
                    cx.new(|_| Under {
                        view,
                        name,
                        pick: pick_tx,
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let view = handle
                .read_with(cx, |under, _| under.view.clone())
                .expect("stage");
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            match which {
                Which::Dock => {
                    let dock = view.downcast::<Dock>().expect("a Dock");
                    let entries: Vec<Entry> = (0..4)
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
                        // The wave swells the icon under the pointer over its neighbours' gaps: what
                        // is tested here is the click, not the wave.
                        dock.magnification.scale = 1.;
                        dock.configure(&serde_json::json!({
                            "start": [{ "type": "system_menu", "options": {} }],
                            "center": [{ "type": "applications", "options": {} }],
                            "end": [{ "type": "datetime", "options": {} }],
                        }), true);
                        dock.sync(entries);
                        cx.notify();
                    });
                }
                Which::Bar => {
                    let bar = view.downcast::<crate::bar::Bar>().expect("a Bar");
                    let window = loof_ipc::dock::DockWindow {
                        id: 1,
                        app_key: "app-0".into(),
                        title: "App 0".into(),
                        icon: None,
                        minimized: false,
                        maximized: false,
                        focused: true,
                        on_monitor: Some(true),
                    };
                    let snapshot = loof_ipc::dock::WindowsEvent::Snapshot {
                        icon_contrast: Default::default(),
                        windows: vec![window],
                        order: Vec::new(),
                        pinned: Vec::new(),
                        starting: Vec::new(),
                    };
                    let _ = bar.update(cx, |bar, cx| {
                        bar.configure(
                            &serde_json::json!({
                                "edge": "top",
                                "start": [{ "type": "brand", "options": {} }],
                                "center": [{ "type": "datetime", "options": {} }],
                                "end": [{ "type": "applications", "options": { "windows": "all" } }],
                            }), true,
                            cx,
                        );
                        bar.event(loof_ipc::dock::TOPIC_WINDOWS, snapshot.to_payload());
                        cx.notify();
                    });
                }
            }
            crate::pick::apply(loof_ipc::pick::PickEvent::Start { accent: None });
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, stage);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            let scale = handle
                .update(cx, |_, window, _| window.scale_factor())
                .unwrap_or(1.);
            let hwnd = handle
                .update(cx, |_, window, _| crate::native::hwnd_of(window))
                .ok()
                .flatten();
            let post = |message: u32, buttons: usize, at: Point<Pixels>| {
                let (x, y) = (
                    (f32::from(at.x) * scale).round() as i32,
                    (f32::from(at.y) * scale).round() as i32,
                );
                if let Some(hwnd) = hwnd {
                    // SAFETY: a message to this process's own window.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            message,
                            WPARAM(buttons),
                            LPARAM(((y & 0xffff) << 16 | (x & 0xffff)) as isize),
                        );
                    }
                }
            };
            // A right click: the pointer arrives, the button goes down, then up.
            let right_click = async |cx: &mut gpui::AsyncApp, at: Point<Pixels>| {
                use windows::Win32::UI::WindowsAndMessaging::{WM_RBUTTONDOWN, WM_RBUTTONUP};
                post(WM_MOUSEMOVE, 0, at);
                wait(cx, 80).await;
                post(WM_RBUTTONDOWN, MK_RBUTTON, at);
                wait(cx, 40).await;
                post(WM_RBUTTONUP, 0, at);
                wait(cx, 300).await;
            };

            // What the surface tagged, with Pick on.
            let spots = crate::pick::spots(name);
            let zones = match which {
                Which::Dock => ["dock.start", "dock.center", "dock.end"],
                Which::Bar => ["bar.start", "bar.center", "bar.end"],
            };
            let background = background_point(&spots, name, &format!("{name}.background"));
            let item = match which {
                Which::Dock => spots
                    .iter()
                    .find(|spot| spot.instance.as_deref() == Some("app-1"))
                    .map(|spot| spot.bounds.center()),
                Which::Bar => spots
                    .iter()
                    .find(|spot| spot.node.starts_with("modules.applications"))
                    .map(|spot| spot.bounds.center()),
            };
            {
                let mut out = sink.borrow_mut();
                out.zones = spots
                    .iter()
                    .filter(|spot| zones.contains(&spot.node.as_str()) && spot.target_only)
                    .map(|spot| (spot.node.clone(), spot.instance.clone()))
                    .collect();
                out.modules = spots
                    .iter()
                    .filter(|spot| spot.node.starts_with("modules.") || spot.node.contains(".modules."))
                    .filter_map(|spot| spot.instance.clone())
                    .collect();
                out.background_found = background.is_some();
            }

            // With Pick on, the click is Pick's: no menu, and Settings is told.
            if let Some(at) = background {
                crate::carve_menu::spy::start();
                let _ = sent(&pick_rx);
                right_click(cx, at).await;
                let opened = crate::carve_menu::spy::stop();
                let told = sent(&pick_rx)
                    .iter()
                    .any(|(method, _)| *method == loof_ipc::pick::method::SELECT);
                sink.borrow_mut().in_pick =
                    (opened.into_iter().map(|(owner, _)| owner).collect(), told);
            }

            // Pick is off: the surface answers its own clicks.
            crate::pick::apply(loof_ipc::pick::PickEvent::End);
            for _ in 0..2 {
                let _ = handle.update(cx, |_, window, _| window.refresh());
                wait(cx, 200).await;
            }
            if let Some(at) = background {
                crate::carve_menu::spy::start();
                right_click(cx, at).await;
                sink.borrow_mut().background = crate::carve_menu::spy::stop()
                    .into_iter()
                    .map(|(owner, entries)| (owner, labels(&entries)))
                    .collect();
            }
            if let Some(at) = item {
                crate::carve_menu::spy::start();
                right_click(cx, at).await;
                sink.borrow_mut().item = crate::carve_menu::spy::stop()
                    .into_iter()
                    .map(|(owner, _)| owner)
                    .collect();
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

#[test]
#[ignore = "opens a GPUI window outside every screen and posts pointer messages to it"]
fn a_plain_right_click_on_the_dock_opens_no_menu_and_its_items_keep_their_own() {
    let carved = drive(Which::Dock);
    eprintln!("{carved:#?}");
    // Pick tags the three zones on the capsule slots, and the modules by `zone:index`.
    let zones: Vec<_> = carved.zones.iter().map(|(node, _)| node.as_str()).collect();
    assert_eq!(zones, ["dock.start", "dock.center", "dock.end"]);
    assert!(
        carved
            .zones
            .iter()
            .all(|(_, instance)| instance.as_deref() == Some("dock"))
    );
    assert!(
        carved.modules.contains(&"0:0".to_owned()),
        "{:?}",
        carved.modules
    );
    assert!(
        carved.modules.contains(&"2:0".to_owned()),
        "{:?}",
        carved.modules
    );
    assert!(
        carved.background_found,
        "the capsule has a background to click"
    );
    // While Pick is on the right click is Pick's.
    assert_eq!(carved.in_pick, (Vec::new(), true));
    // Off, a right-click alone on the capsule opens no menu of gloof's (the key of
    // `customize_modifier` is needed, which a posted message cannot hold; `carve_menu`'s unit tests
    // cover it), and an item only its own menu.
    assert_eq!(carved.background, []);
    assert_eq!(carved.item, ["dock-item:dock:app-1"]);
}

#[test]
#[ignore = "opens a GPUI window outside every screen and posts pointer messages to it"]
fn a_plain_right_click_on_the_bar_opens_no_menu_and_its_items_keep_their_own() {
    let carved = drive(Which::Bar);
    eprintln!("{carved:#?}");
    let zones: Vec<_> = carved.zones.iter().map(|(node, _)| node.as_str()).collect();
    assert_eq!(zones, ["bar.start", "bar.center", "bar.end"]);
    assert!(
        carved.background_found,
        "the band has a background to click"
    );
    assert_eq!(carved.in_pick, (Vec::new(), true));
    // A right-click alone on the band opens no menu of gloof's.
    assert_eq!(carved.background, []);
    assert_eq!(carved.item, ["bar-application:bar:app-0"]);
}

// ---------------------------------------------------------------------------------------------
// Dragging a module across two zones
// ---------------------------------------------------------------------------------------------

type Sent = Vec<(&'static str, serde_json::Value)>;

/// What the drags did, as the commands the overlay sent to the core, one list a drag.
#[derive(Debug, Default)]
struct Dragged {
    /// The module picked up and the zone it was taken to.
    from: String,
    to_zone: String,
    /// The commands of the press and the first moves: a held module tells nothing before its
    /// release.
    pressed: Sent,
    /// A drag from the first module to the last zone.
    across: Sent,
    /// A press and a release that did not move.
    click: Sent,
    /// A drag let go beyond the object, on no zone and no tile.
    out: Sent,
    /// A drag cut short by the end of Pick, then released.
    ended: Sent,
    /// The surface underneath heard none of it.
    underneath: bool,
}

fn drag_drive(which: Which) -> Dragged {
    let out = Rc::new(RefCell::new(Dragged::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        let sink = sink;
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let (pick_tx, pick_rx) = std::sync::mpsc::channel();
        let (commands, core) = std::sync::mpsc::channel();
        let (stage, name) = match which {
            Which::Dock => ((1_600., 160.), "dock"),
            Which::Bar => ((1_200., 36.), "bar"),
        };
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    let id = loof_ipc::SurfaceId::new_public(name).expect("test surface");
                    let view: gpui::AnyView = match which {
                        Which::Dock => cx
                            .new(|_| {
                                let mut dock = Dock::new(
                                    id,
                                    PathBuf::from("."),
                                    commands,
                                    false,
                                    Options::default(),
                                );
                                dock.theme.material = loof_style::Material::Off;
                                dock
                            })
                            .into(),
                        Which::Bar => cx
                            .new(|_| {
                                let mut bar =
                                    crate::bar::Bar::new(id, PathBuf::from("."), commands, false);
                                bar.without_material();
                                bar
                            })
                            .into(),
                    };
                    cx.new(|_| Under {
                        view,
                        name,
                        pick: pick_tx,
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let view = handle
                .read_with(cx, |under, _| under.view.clone())
                .expect("stage");
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            match which {
                Which::Dock => {
                    let dock = view.downcast::<Dock>().expect("a Dock");
                    let _ = dock.update(cx, |dock, cx| {
                        dock.magnification.scale = 1.;
                        dock.configure(
                            &serde_json::json!({
                                "start": [{ "type": "system_menu", "options": {} }],
                                "center": [{ "type": "applications", "options": {} }],
                                "end": [{ "type": "datetime", "options": {} }],
                            }),
                            true,
                        );
                        cx.notify();
                    });
                }
                Which::Bar => {
                    let bar = view.downcast::<crate::bar::Bar>().expect("a Bar");
                    let _ = bar.update(cx, |bar, cx| {
                        bar.configure(
                            &serde_json::json!({
                                "edge": "top",
                                "start": [
                                    { "type": "brand", "options": {} },
                                    { "type": "datetime", "options": {} },
                                ],
                                "center": [],
                                "end": [{ "type": "datetime", "options": {} }],
                            }),
                            true,
                            cx,
                        );
                        cx.notify();
                    });
                }
            }
            crate::pick::apply(loof_ipc::pick::PickEvent::Start { accent: None });
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, stage);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            let scale = handle
                .update(cx, |_, window, _| window.scale_factor())
                .unwrap_or(1.);
            let hwnd = handle
                .update(cx, |_, window, _| crate::native::hwnd_of(window))
                .ok()
                .flatten();
            let post = |message: u32, buttons: usize, at: Point<Pixels>| {
                let (x, y) = (
                    (f32::from(at.x) * scale).round() as i32,
                    (f32::from(at.y) * scale).round() as i32,
                );
                if let Some(hwnd) = hwnd {
                    // SAFETY: a message to this process's own window.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            message,
                            WPARAM(buttons),
                            LPARAM(((y & 0xffff) << 16 | (x & 0xffff)) as isize),
                        );
                    }
                }
            };
            let spots = crate::pick::spots(name);
            let module = |instance: &str| {
                spots
                    .iter()
                    .find(|spot| spot.instance.as_deref() == Some(instance) && !spot.target_only)
                    .map(|spot| spot.bounds.center())
            };
            let zone = |node: &str| {
                spots
                    .iter()
                    .find(|spot| spot.node == node && spot.target_only)
                    .map(|spot| spot.bounds.center())
            };
            // On what the End zone holds: a zone that holds something is where its modules are, and the
            // room between them and the Start zone is the empty Center's.
            let (grabbed, end_zone) = (
                module("0:0"),
                module("2:0").or_else(|| zone(&format!("{name}.end"))),
            );
            let (Some(grabbed), Some(end_zone)) = (grabbed, end_zone) else {
                let _ = cx.update(|cx| cx.quit());
                return;
            };
            // At the height of the modules: a Dock's zone also holds its headroom.
            let end_zone = point(end_zone.x, grabbed.y);
            {
                let mut out = sink.borrow_mut();
                out.from = "0:0".into();
                out.to_zone = format!("{name}.end");
            }
            let _ = sent(&pick_rx);
            // Down on the module, a few steps toward `to`; the release is the caller's.
            let drag = async |cx: &mut gpui::AsyncApp, from: Point<Pixels>, to: Point<Pixels>| {
                post(WM_MOUSEMOVE, 0, from);
                wait(cx, 60).await;
                post(WM_LBUTTONDOWN, MK_LBUTTON, from);
                wait(cx, 60).await;
                let steps = 8;
                for step in 1..=steps {
                    let t = step as f32 / steps as f32;
                    let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
                    post(WM_MOUSEMOVE, MK_LBUTTON, at);
                    wait(cx, 30).await;
                }
            };
            drag(cx, grabbed, end_zone).await;
            // Held and dragged, nothing was told yet.
            sink.borrow_mut().pressed = sent(&pick_rx);
            post(WM_LBUTTONUP, 0, end_zone);
            wait(cx, 200).await;
            sink.borrow_mut().across = sent(&pick_rx);

            // A press and a release almost on the spot: a click, told at the release.
            post(WM_MOUSEMOVE, 0, grabbed);
            wait(cx, 60).await;
            let _ = sent(&pick_rx);
            post(WM_LBUTTONDOWN, MK_LBUTTON, grabbed);
            wait(cx, 60).await;
            post(
                WM_MOUSEMOVE,
                MK_LBUTTON,
                point(grabbed.x + px(2.), grabbed.y),
            );
            wait(cx, 40).await;
            let held = sent(&pick_rx);
            post(WM_LBUTTONUP, 0, grabbed);
            wait(cx, 200).await;
            let mut click = held;
            click.extend(sent(&pick_rx));
            sink.borrow_mut().click = click;

            // Let go beyond the object, over nothing: it is cancelled.
            let beyond = point(grabbed.x, px(stage.1 + 300.));
            drag(cx, grabbed, beyond).await;
            let _ = sent(&pick_rx);
            post(WM_LBUTTONUP, 0, beyond);
            wait(cx, 200).await;
            sink.borrow_mut().out = sent(&pick_rx);

            // Pick ends in the middle of a drag: the release tells nothing.
            drag(cx, grabbed, end_zone).await;
            let _ = sent(&pick_rx);
            crate::pick::apply(loof_ipc::pick::PickEvent::End);
            post(WM_LBUTTONUP, 0, end_zone);
            wait(cx, 200).await;
            sink.borrow_mut().ended = sent(&pick_rx);
            // Nothing reached the surface underneath: its own commands are silent.
            sink.borrow_mut().underneath = core.try_iter().next().is_none();
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

fn the_commands(list: &Sent, method: &str) -> Vec<serde_json::Value> {
    list.iter()
        .filter(|(sent, _)| *sent == method)
        .map(|(_, params)| params.clone())
        .collect()
}

fn check_drags(dragged: Dragged, name: &str) {
    use loof_ipc::pick::method;
    eprintln!("{dragged:#?}");
    assert_eq!(dragged.from, "0:0", "the first module of the Start zone");
    // Held and dragged: not a select.
    assert!(
        the_commands(&dragged.pressed, method::SELECT).is_empty(),
        "{:?}",
        dragged.pressed
    );
    // Across two zones: one drop, on the End zone of this surface, never a select.
    assert!(the_commands(&dragged.across, method::SELECT).is_empty());
    let drops = the_commands(&dragged.across, method::DROP);
    assert_eq!(drops.len(), 1, "{:?}", dragged.across);
    let drop = &drops[0];
    assert_eq!(drop["surface"], name);
    assert_eq!(drop["outside"], false);
    assert_eq!(drop["to"]["node"], dragged.to_zone.as_str());
    assert_eq!(drop["to"]["instance"], name);
    assert!(drop["to"]["index"].is_u64());
    let from = drop["from"].as_array().expect("a chain");
    assert!(
        from.iter().any(|link| link["instance"] == "0:0"),
        "the chain names the module: {from:?}"
    );
    // A click that did not move is a select, told at the release.
    assert_eq!(
        the_commands(&dragged.click, method::SELECT).len(),
        1,
        "{:?}",
        dragged.click
    );
    assert!(the_commands(&dragged.click, method::DROP).is_empty());
    // Let go beyond the object, on no zone and no tile: nothing is told.
    assert!(
        the_commands(&dragged.out, method::DROP).is_empty()
            && the_commands(&dragged.out, method::SELECT).is_empty(),
        "{:?}",
        dragged.out
    );
    // Pick ended mid-drag: nothing is told.
    assert!(
        the_commands(&dragged.ended, method::DROP).is_empty()
            && the_commands(&dragged.ended, method::SELECT).is_empty(),
        "{:?}",
        dragged.ended
    );
    assert!(dragged.underneath, "the surface underneath heard nothing");
}

#[test]
#[ignore = "opens a GPUI window outside every screen and posts pointer messages to it"]
fn a_module_of_the_bar_dragged_across_two_zones_is_told_as_a_drop() {
    check_drags(drag_drive(Which::Bar), "bar");
}

#[test]
#[ignore = "opens a GPUI window outside every screen and posts pointer messages to it"]
fn a_module_of_the_dock_dragged_across_two_zones_is_told_as_a_drop() {
    check_drags(drag_drive(Which::Dock), "dock");
}

// ---------------------------------------------------------------------------------------------
// The shelf of a drag
// ---------------------------------------------------------------------------------------------

/// A flat wall with the chrome of a Status bar or a Dock drawn from the boxes of a synthetic frame,
/// and above it the drag exactly as the overlay paints it (`pick_drag::paint`).
struct ShelfStage {
    spots: Vec<crate::pick::Spot>,
    dragging: crate::pick_drag::Dragging,
    layout: crate::pick_drag::Layout,
}

/// The chrome of a Status bar or a Dock drawn from the boxes of a synthetic frame: its capsule, and a
/// chip a module.
fn chrome(spots: &[crate::pick::Spot]) -> Vec<gpui::Div> {
    spots
        .iter()
        .filter(|spot| !spot.target_only)
        .map(|spot| {
            let capsule = matches!(spot.node.as_str(), "bar" | "dock");
            let name = spot.node.split('.').nth(1).unwrap_or_default().to_owned();
            div()
                .absolute()
                .left(spot.bounds.origin.x)
                .top(spot.bounds.origin.y)
                .w(spot.bounds.size.width)
                .h(spot.bounds.size.height)
                .rounded(px(if capsule { 12. } else { 6. }))
                .bg(gpui::rgb(if capsule { 0x1d1829 } else { 0x3a3350 }))
                .when(!capsule, |chip| {
                    chip.flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.))
                        .text_color(gpui::rgb(0xd9d4e6))
                        .child(name)
                })
        })
        .collect()
}

impl Render for ShelfStage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let accent = crate::pick::parse_accent("#c887d3").expect("an accent");
        let view = crate::pick_drag::View {
            dragging: self.dragging.clone(),
            layout: self.layout.clone(),
            window: None,
        };
        div()
            .size_full()
            .relative()
            .bg(gpui::rgb(0x2a2438))
            .children(chrome(&self.spots))
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |_, (), window, cx| {
                        crate::pick_drag::paint(&view, accent, "CPU", window, cx)
                    },
                )
                .absolute()
                .left_0()
                .top_0()
                .size_full(),
            )
    }
}

/// Where the pictures go: `LOOF_SHELF_CAPTURE_DIR`, else a folder of the temp directory.
fn shelf_dir() -> std::path::PathBuf {
    std::env::var_os("LOOF_SHELF_CAPTURE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("pick-shelf"))
}

/// Takes a module of `spots` by `grab` (node, instance, point) and drags it to each stop of
/// `shots`, one picture a stop: the application rereading its own render, never the screen.
fn shelf_pictures(
    which: Which,
    stage: (f32, f32),
    spots: Vec<crate::pick::Spot>,
    grab: (&'static str, &'static str, (f32, f32)),
    shots: Vec<(&'static str, (f32, f32))>,
) -> Vec<String> {
    use crate::pick_drag::{Layout, PickDrag, Rect};
    let out = Rc::new(RefCell::new(Vec::<String>::new()));
    let sink = out.clone();
    let dir = shelf_dir();
    Application::new().run(move |cx| {
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let window = Rect {
            left: 0.,
            top: 0.,
            right: stage.0,
            bottom: stage.1,
        };
        let held = loof_ipc::pick::Link {
            node: grab.0.into(),
            instance: Some(grab.1.into()),
            bounds: None,
        };
        let mut drag = PickDrag::default();
        assert!(drag.press(true, &vec![held], grab.2, &spots));
        drag.moved((grab.2.0 + 12., grab.2.1), &spots, window);
        let dragging = drag.dragging().expect("dragging").clone();
        let layout = Layout::of(&spots);
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    cx.new(|_| ShelfStage {
                        spots: spots.clone(),
                        dragging,
                        layout,
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, stage);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            for (name, at) in shots {
                let _ = handle.update(cx, |view, _, cx| {
                    drag.moved(at, &view.spots, window);
                    view.dragging = drag.dragging().expect("dragging").clone();
                    cx.notify();
                });
                wait(cx, 300).await;
                let file = dir.join(format!(
                    "shelf-{}-{name}.png",
                    if which == Which::Bar { "bar" } else { "dock" }
                ));
                match loof_gpui_kit::capture::capture_to(handle, cx, &file).await {
                    Ok(()) => sink.borrow_mut().push(file.display().to_string()),
                    Err(error) => eprintln!("[pick shelf] capture {name} failed: {error}"),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

fn synthetic_spot(node: &str, instance: &str, x: f32, y: f32, w: f32, h: f32) -> crate::pick::Spot {
    crate::pick::Spot {
        bounds: Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h))),
        ..crate::pick::Spot::new(node, Some(instance.to_owned()))
    }
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn the_shelf_of_a_bar_is_painted_in_its_widest_empty_stretch() {
    let zone = |node: &str, x: f32, w: f32| synthetic_spot(node, "bar", x, 4., w, 24.).target();
    let spots = vec![
        synthetic_spot("bar", "bar", 0., 0., 1_000., 32.),
        zone("bar.start", 8., 180.),
        zone("bar.center", 440., 120.),
        zone("bar.end", 800., 192.),
        synthetic_spot("modules.brand.chip", "0:0", 8., 4., 60., 24.),
        synthetic_spot("modules.cpu.chip", "0:1", 76., 4., 60., 24.),
        synthetic_spot("modules.ram.chip", "0:2", 144., 4., 44., 24.),
        synthetic_spot("modules.clock.chip", "1:0", 440., 4., 120., 24.),
        synthetic_spot("modules.battery.chip", "2:0", 800., 4., 80., 24.),
        synthetic_spot("modules.network.chip", "2:1", 888., 4., 104., 24.),
    ];
    let pictures = shelf_pictures(
        Which::Bar,
        (1_000., 32.),
        spots,
        ("modules.cpu.chip", "0:1", (106., 16.)),
        vec![
            ("rest", (600., 16.)),
            ("standby", (260., 16.)),
            ("remove", (360., 16.)),
        ],
    );
    for picture in &pictures {
        eprintln!("[pick shelf] picture {picture}");
    }
    assert_eq!(pictures.len(), 3, "{pictures:?}");
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn the_shelf_of_a_dock_is_painted_in_its_margin_against_the_capsule() {
    let zone = |node: &str, x: f32, w: f32| synthetic_spot(node, "dock", x, 220., w, 64.).target();
    let spots = vec![
        synthetic_spot("dock", "dock", 300., 220., 400., 64.),
        zone("dock.start", 0., 300.),
        zone("dock.center", 300., 400.),
        zone("dock.end", 700., 300.),
        synthetic_spot("modules.tray", "1:0", 316., 232., 40., 40.),
        synthetic_spot("modules.clock", "1:1", 640., 232., 48., 40.),
    ];
    let pictures = shelf_pictures(
        Which::Dock,
        (1_000., 284.),
        spots,
        ("modules.clock", "1:1", (664., 252.)),
        vec![
            ("rest", (500., 240.)),
            ("standby", (460., 190.)),
            ("remove", (540., 190.)),
        ],
    );
    for picture in &pictures {
        eprintln!("[pick shelf] picture {picture}");
    }
    assert_eq!(pictures.len(), 3, "{pictures:?}");
}

// ---------------------------------------------------------------------------------------------
// A module carried to a zone (Place)
// ---------------------------------------------------------------------------------------------

/// The same wall, and above it a carried module exactly as the overlay paints it
/// (`pick_drag::paint_aim`).
struct PlaceStage {
    spots: Vec<crate::pick::Spot>,
    layout: crate::pick_drag::Layout,
    carrying: crate::pick_drag::Carrying,
    keyboard: Option<usize>,
}

impl Render for PlaceStage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colour = crate::pick::parse_accent("#4cc2ff").expect("a colour");
        let aim = self.carrying.aim(self.layout.clone(), self.keyboard);
        div()
            .size_full()
            .relative()
            .bg(gpui::rgb(0x2a2438))
            .children(chrome(&self.spots))
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |_, (), window, _| crate::pick_drag::paint_aim(&aim, colour, window),
                )
                .absolute()
                .left_0()
                .top_0()
                .size_full(),
            )
    }
}

/// Carries a module over `spots` to each stop of `shots` (a point; `None` is the pointer out of the
/// window, the keyboard on zone `keyboard`), one picture a stop: the application rereading its own
/// render, never the screen.
fn place_pictures(
    which: Which,
    stage: (f32, f32),
    spots: Vec<crate::pick::Spot>,
    shots: Vec<(&'static str, Option<(f32, f32)>)>,
    keyboard: Option<usize>,
) -> Vec<String> {
    use crate::pick_drag::{Carrying, Layout};
    let out = Rc::new(RefCell::new(Vec::<String>::new()));
    let sink = out.clone();
    let dir = shelf_dir();
    Application::new().run(move |cx| {
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let layout = Layout::of(&spots);
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    cx.new(|_| PlaceStage {
                        spots,
                        layout,
                        carrying: Carrying::default(),
                        keyboard,
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, stage);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            for (name, at) in shots {
                let _ = handle.update(cx, |view, _, cx| {
                    match at {
                        Some(at) => view.carrying.moved(at),
                        None => view.carrying.left(),
                    }
                    cx.notify();
                });
                wait(cx, 300).await;
                let file = dir.join(format!(
                    "place-{}-{name}.png",
                    if which == Which::Bar { "bar" } else { "dock" }
                ));
                match loof_gpui_kit::capture::capture_to(handle, cx, &file).await {
                    Ok(()) => sink.borrow_mut().push(file.display().to_string()),
                    Err(error) => eprintln!("[pick place] capture {name} failed: {error}"),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn a_module_carried_over_a_bar_shows_its_zone_its_caret_and_its_name() {
    let zone = |node: &str, x: f32, w: f32| synthetic_spot(node, "bar", x, 4., w, 24.).target();
    let spots = vec![
        synthetic_spot("bar", "bar", 0., 0., 1_000., 32.),
        zone("bar.start", 8., 180.),
        zone("bar.center", 440., 120.),
        zone("bar.end", 800., 192.),
        synthetic_spot("modules.brand.chip", "0:0", 8., 4., 60., 24.),
        synthetic_spot("modules.cpu.chip", "0:1", 76., 4., 60., 24.),
        synthetic_spot("modules.ram.chip", "0:2", 144., 4., 44., 24.),
        synthetic_spot("modules.clock.chip", "1:0", 440., 4., 120., 24.),
        synthetic_spot("modules.battery.chip", "2:0", 800., 4., 80., 24.),
        synthetic_spot("modules.network.chip", "2:1", 888., 4., 104., 24.),
    ];
    let pictures = place_pictures(
        Which::Bar,
        (1_000., 32.),
        spots,
        vec![
            ("start", Some((140., 16.))),
            ("end", Some((884., 16.))),
            ("keyboard", None),
        ],
        Some(1),
    );
    for picture in &pictures {
        eprintln!("[pick place] picture {picture}");
    }
    assert_eq!(pictures.len(), 3, "{pictures:?}");
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn a_module_carried_over_a_dock_shows_its_zone_its_caret_and_its_name() {
    let zone = |node: &str, x: f32, w: f32| synthetic_spot(node, "dock", x, 220., w, 64.).target();
    let spots = vec![
        synthetic_spot("dock", "dock", 300., 220., 400., 64.),
        zone("dock.start", 0., 300.),
        zone("dock.center", 300., 400.),
        zone("dock.end", 700., 300.),
        synthetic_spot("modules.tray", "1:0", 316., 232., 40., 40.),
        synthetic_spot("modules.clock", "1:1", 640., 232., 48., 40.),
    ];
    let pictures = place_pictures(
        Which::Dock,
        (1_000., 284.),
        spots,
        vec![
            ("center", Some((500., 252.))),
            ("beyond", Some((500., 60.))),
            ("keyboard", None),
        ],
        Some(2),
    );
    for picture in &pictures {
        eprintln!("[pick place] picture {picture}");
    }
    assert_eq!(pictures.len(), 3, "{pictures:?}");
}

/// What a surface told while something was placed on it, one list a gesture.
#[derive(Debug, Default)]
struct Placed {
    /// The place that was clicked and the numbers it should carry: the last module drawn in the
    /// Start zone, which comes after one in standby.
    wanted: (String, usize),
    /// A click on a zone.
    zone: Sent,
    /// A click in the headroom of a Dock, within 44 px of its capsule: the margin around an object
    /// places like the object.
    headroom: Sent,
    /// A click beyond that reach, high above the capsule of a Dock.
    beyond: Sent,
    /// A click on a surface the module does not go to.
    elsewhere: Sent,
    /// A click once nothing is placed any more: an ordinary select.
    after: Sent,
    /// The surface underneath heard none of it.
    underneath: bool,
}

fn place_drive(which: Which) -> Placed {
    use loof_ipc::pick::{PickEvent, Target};
    let out = Rc::new(RefCell::new(Placed::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        let sink = sink;
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let (pick_tx, pick_rx) = std::sync::mpsc::channel();
        let (commands, core) = std::sync::mpsc::channel();
        let (stage, name) = match which {
            Which::Dock => ((1_600., 160.), "dock"),
            Which::Bar => ((1_200., 36.), "bar"),
        };
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    let id = loof_ipc::SurfaceId::new_public(name).expect("test surface");
                    let view: gpui::AnyView = match which {
                        Which::Dock => cx
                            .new(|_| {
                                let mut dock = Dock::new(
                                    id,
                                    PathBuf::from("."),
                                    commands,
                                    false,
                                    Options::default(),
                                );
                                dock.theme.material = loof_style::Material::Off;
                                dock
                            })
                            .into(),
                        Which::Bar => cx
                            .new(|_| {
                                let mut bar =
                                    crate::bar::Bar::new(id, PathBuf::from("."), commands, false);
                                bar.without_material();
                                bar
                            })
                            .into(),
                    };
                    cx.new(|_| Under {
                        view,
                        name,
                        pick: pick_tx,
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let view = handle
                .read_with(cx, |under, _| under.view.clone())
                .expect("stage");
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            // The second module of Start is in standby: it keeps rank 1 and draws nothing, so the
            // last one drawn is `0:2` and is the place a click before it must name.
            let start = serde_json::json!([
                { "type": "brand", "options": {} },
                { "type": "datetime", "options": { "enabled": false } },
                { "type": "datetime", "options": {} },
            ]);
            match which {
                Which::Dock => {
                    let dock = view.downcast::<Dock>().expect("a Dock");
                    let _ = dock.update(cx, |dock, cx| {
                        dock.magnification.scale = 1.;
                        dock.configure(
                            &serde_json::json!({
                                "start": start,
                                "center": [{ "type": "applications", "options": {} }],
                                "end": [{ "type": "datetime", "options": {} }],
                            }),
                            true,
                        );
                        cx.notify();
                    });
                }
                Which::Bar => {
                    let bar = view.downcast::<crate::bar::Bar>().expect("a Bar");
                    let _ = bar.update(cx, |bar, cx| {
                        bar.configure(
                            &serde_json::json!({
                                "edge": "top",
                                "start": start,
                                "center": [],
                                "end": [{ "type": "datetime", "options": {} }],
                            }),
                            true,
                            cx,
                        );
                        cx.notify();
                    });
                }
            }
            crate::pick::apply(PickEvent::Start { accent: None });
            let zones = |instance: &str| {
                ["start", "center", "end"]
                    .map(|zone| Target {
                        node: format!("{name}.{zone}"),
                        instance: Some(instance.to_owned()),
                    })
                    .to_vec()
            };
            let carry = |instance: &str| {
                crate::pick::apply(PickEvent::Show {
                    selection: None,
                    scope: Vec::new(),
                    targets: zones(instance),
                    hot: None,
                    carry: Some("Battery".into()),
                    info: None,
                    fresh: None,
                    accepts: Vec::new(),
                })
            };
            carry(name);
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, stage);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            let scale = handle
                .update(cx, |_, window, _| window.scale_factor())
                .unwrap_or(1.);
            let hwnd = handle
                .update(cx, |_, window, _| crate::native::hwnd_of(window))
                .ok()
                .flatten();
            let post = |message: u32, buttons: usize, at: Point<Pixels>| {
                let (x, y) = (
                    (f32::from(at.x) * scale).round() as i32,
                    (f32::from(at.y) * scale).round() as i32,
                );
                if let Some(hwnd) = hwnd {
                    // SAFETY: a message to this process's own window.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            message,
                            WPARAM(buttons),
                            LPARAM(((y & 0xffff) << 16 | (x & 0xffff)) as isize),
                        );
                    }
                }
            };
            let spots = crate::pick::spots(name);
            // The last module drawn in Start, and its number in the configuration.
            let last = spots
                .iter()
                .filter(|spot| !spot.target_only)
                .filter_map(|spot| {
                    let (zone, index) = crate::pick::slot_of(spot.instance.as_deref()?)?;
                    (zone == 0).then_some((index, spot.bounds))
                })
                .max_by_key(|(index, _)| *index);
            let Some((index, bounds)) = last else {
                let _ = cx.update(|cx| cx.quit());
                return;
            };
            sink.borrow_mut().wanted = (format!("{name}.start"), index);
            // On the left half of that module, so that the caret stands in front of it.
            let before = point(bounds.left() + px(3.), bounds.center().y);
            let _ = sent(&pick_rx);
            let click = async |cx: &mut gpui::AsyncApp, at: Point<Pixels>| {
                post(WM_MOUSEMOVE, 0, at);
                wait(cx, 80).await;
                post(WM_LBUTTONDOWN, MK_LBUTTON, at);
                wait(cx, 60).await;
                post(WM_LBUTTONUP, 0, at);
                wait(cx, 200).await;
            };
            click(cx, before).await;
            sink.borrow_mut().zone = sent(&pick_rx);

            // The headroom of a Dock, above its capsule (a Bar has none): within 44 px of the capsule a
            // click places; high above it, beyond that reach, it does not.
            if which == Which::Dock {
                let top = crate::pick::spots(name)
                    .iter()
                    .filter(|spot| !spot.target_only && spot.node == "dock")
                    .map(|spot| f32::from(spot.bounds.top()))
                    .fold(f32::MAX, f32::min);
                click(cx, point(before.x, px(top - 20.))).await;
                sink.borrow_mut().headroom = sent(&pick_rx);
                click(cx, point(before.x, px(top - 80.))).await;
                sink.borrow_mut().beyond = sent(&pick_rx);
            }
            // A surface the module does not go to: none of its zones is asked for.
            carry("somewhere-else");
            wait(cx, 100).await;
            click(cx, before).await;
            sink.borrow_mut().elsewhere = sent(&pick_rx);

            // Nothing is placed any more: the click is an ordinary select.
            crate::pick::apply(PickEvent::Show {
                selection: None,
                scope: Vec::new(),
                targets: Vec::new(),
                hot: None,
                carry: None,
                info: None,
                fresh: None,
                accepts: Vec::new(),
            });
            wait(cx, 100).await;
            click(cx, before).await;
            sink.borrow_mut().after = sent(&pick_rx);
            sink.borrow_mut().underneath = core.try_iter().next().is_none();
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

fn check_placing(placed: Placed, name: &str) {
    use loof_ipc::pick::method;
    eprintln!("{placed:#?}");
    // A click on a zone: one `placed`, in the numbers of the configuration, never a select.
    let told = the_commands(&placed.zone, method::PLACED);
    assert_eq!(told.len(), 1, "{:?}", placed.zone);
    assert_eq!(told[0]["surface"], name);
    assert_eq!(told[0]["to"]["node"], placed.wanted.0.as_str());
    assert_eq!(told[0]["to"]["instance"], name);
    assert_eq!(
        told[0]["to"]["index"], placed.wanted.1,
        "the rank counts the module in standby"
    );
    assert!(placed.wanted.1 >= 2, "the module before it is in standby");
    for sent in [
        &placed.zone,
        &placed.headroom,
        &placed.beyond,
        &placed.elsewhere,
    ] {
        assert!(
            the_commands(sent, method::SELECT).is_empty()
                && the_commands(sent, method::DROP).is_empty(),
            "{sent:?}"
        );
    }
    // The margin around a Dock, in its headroom, places in the same zone as the capsule below it.
    if name == "dock" {
        let told = the_commands(&placed.headroom, method::PLACED);
        assert_eq!(told.len(), 1, "{:?}", placed.headroom);
        assert_eq!(told[0]["surface"], name);
    }
    // Beyond the reach of the object, or on a surface the module does not go to: ignored.
    for sent in [&placed.beyond, &placed.elsewhere] {
        assert!(the_commands(sent, method::PLACED).is_empty(), "{sent:?}");
    }
    // Once nothing is placed, the click selects and places nothing.
    assert!(the_commands(&placed.after, method::PLACED).is_empty());
    assert_eq!(
        the_commands(&placed.after, method::SELECT).len(),
        1,
        "{:?}",
        placed.after
    );
    assert!(placed.underneath, "the surface underneath heard nothing");
}

#[test]
#[ignore = "opens a GPUI window outside every screen and posts pointer messages to it"]
fn a_click_on_a_zone_of_the_bar_places_at_the_rank_of_the_configuration() {
    check_placing(place_drive(Which::Bar), "bar");
}

#[test]
#[ignore = "opens a GPUI window outside every screen and posts pointer messages to it"]
fn a_click_on_a_zone_of_the_dock_places_at_the_rank_of_the_configuration() {
    check_placing(place_drive(Which::Dock), "dock");
}

/// A Dock saved with nothing in it, with Pick on and a module carried: the footprint it records, and
/// where a click on it and in the margin around it places the module. Then Pick off: it records none.
#[derive(Debug, Default)]
struct EmptyDock {
    footprint: Vec<(String, Bounds<Pixels>)>,
    clicked: Sent,
    margin: Sent,
    off: Vec<String>,
}

fn empty_dock_drive() -> EmptyDock {
    use loof_ipc::pick::{PickEvent, Target};
    let out = Rc::new(RefCell::new(EmptyDock::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        let sink = sink;
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let (pick_tx, pick_rx) = std::sync::mpsc::channel();
        let (commands, _core) = std::sync::mpsc::channel();
        let stage = (1_600., 300.);
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    let id = loof_ipc::SurfaceId::new_public("empty-dock").expect("test surface");
                    let view: gpui::AnyView = cx
                        .new(|_| {
                            let mut dock = Dock::new(
                                id,
                                PathBuf::from("."),
                                commands,
                                false,
                                Options::default(),
                            );
                            dock.theme.material = loof_style::Material::Off;
                            dock
                        })
                        .into();
                    cx.new(|_| Under {
                        view,
                        name: "empty-dock",
                        pick: pick_tx,
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let view = handle
                .read_with(cx, |under, _| under.view.clone())
                .expect("stage");
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            let dock = view.downcast::<Dock>().expect("a Dock");
            let _ = dock.update(cx, |dock, cx| {
                dock.configure(&serde_json::json!({}), true);
                cx.notify();
            });
            crate::pick::apply(PickEvent::Start { accent: None });
            crate::pick::apply(PickEvent::Show {
                selection: None,
                scope: Vec::new(),
                targets: ["start", "center", "end"]
                    .map(|zone| Target {
                        node: format!("dock.{zone}"),
                        instance: Some("empty-dock".to_owned()),
                    })
                    .to_vec(),
                hot: None,
                carry: Some("Battery".into()),
                info: None,
                fresh: None,
                accepts: Vec::new(),
            });
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, stage);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            let scale = handle
                .update(cx, |_, window, _| window.scale_factor())
                .unwrap_or(1.);
            let hwnd = handle
                .update(cx, |_, window, _| crate::native::hwnd_of(window))
                .ok()
                .flatten();
            let post = |message: u32, buttons: usize, at: Point<Pixels>| {
                let (x, y) = (
                    (f32::from(at.x) * scale).round() as i32,
                    (f32::from(at.y) * scale).round() as i32,
                );
                if let Some(hwnd) = hwnd {
                    // SAFETY: a message to this process's own window.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            message,
                            WPARAM(buttons),
                            LPARAM(((y & 0xffff) << 16 | (x & 0xffff)) as isize),
                        );
                    }
                }
            };
            let click = async |cx: &mut gpui::AsyncApp, at: Point<Pixels>| {
                post(WM_MOUSEMOVE, 0, at);
                wait(cx, 80).await;
                post(WM_LBUTTONDOWN, MK_LBUTTON, at);
                wait(cx, 60).await;
                post(WM_LBUTTONUP, 0, at);
                wait(cx, 200).await;
            };
            let spots = crate::pick::spots("empty-dock");
            sink.borrow_mut().footprint = spots
                .iter()
                .filter(|spot| spot.node == crate::pick::BARE_DOCK)
                .map(|spot| (spot.node.clone(), spot.bounds))
                .collect();
            let _ = sent(&pick_rx);
            // On the footprint, and in the margin around it, 20 px above the window: the Center.
            click(cx, point(px(300.), px(150.))).await;
            sink.borrow_mut().clicked = sent(&pick_rx);
            click(cx, point(px(900.), px(30.))).await;
            sink.borrow_mut().margin = sent(&pick_rx);
            // Pick off: a Dock with nothing in it is as invisible as it was.
            crate::pick::apply(PickEvent::End);
            for _ in 0..2 {
                let _ = handle.update(cx, |_, window, _| window.refresh());
                wait(cx, 200).await;
            }
            sink.borrow_mut().off = crate::pick::spots("empty-dock")
                .iter()
                .map(|spot| spot.node.clone())
                .collect();
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

#[test]
#[ignore = "opens a GPUI window outside every screen and posts pointer messages to it"]
fn a_dock_with_nothing_in_it_records_its_footprint_and_takes_a_module_at_its_center() {
    use loof_ipc::pick::method;
    let drive = empty_dock_drive();
    eprintln!("{drive:#?}");
    // The footprint is the whole window, and recorded once.
    assert_eq!(drive.footprint.len(), 1, "{:?}", drive.footprint);
    let bounds = drive.footprint[0].1;
    assert_eq!(
        (f32::from(bounds.size.width), f32::from(bounds.size.height)),
        (1_600., 300.)
    );
    // On it, and in the margin around it, the module goes in the Center at rank 0.
    for sent in [&drive.clicked, &drive.margin] {
        let told = the_commands(sent, method::PLACED);
        assert_eq!(told.len(), 1, "{sent:?}");
        assert_eq!(told[0]["to"]["node"], "dock.center");
        assert_eq!(told[0]["to"]["instance"], "empty-dock");
        assert_eq!(told[0]["to"]["index"], 0);
        assert!(the_commands(sent, method::SELECT).is_empty());
    }
    // With Pick off nothing is recorded: the Dock stays invisible.
    assert!(drive.off.is_empty(), "{:?}", drive.off);
}

// ---------------------------------------------------------------------------------------------
// The layer of a new object (Carve's `Add` sheet)
// ---------------------------------------------------------------------------------------------

/// A wall, and above it the view of the layer as the window of a screen has it.
struct LayerStage {
    layer: Entity<crate::pick_layer::LayerView>,
}

impl Render for LayerStage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(gpui::rgb(0x2a2438))
            .child(self.layer.clone())
    }
}

/// The layer in each of its states, one picture each: the application rereading its own render,
/// never the screen. The pictures are the files `place2-layer-<state>.png` of [`shelf_dir`].
fn layer_pictures(stage: (f32, f32)) -> Vec<String> {
    use crate::pick_layer::pictures::Picture;
    let out = Rc::new(RefCell::new(Vec::<String>::new()));
    let sink = out.clone();
    let dir = shelf_dir();
    Application::new().run(move |cx| {
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        crate::pick::apply(loof_ipc::pick::PickEvent::Start {
            accent: Some("#c887d3".into()),
        });
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    cx.new(|cx| LayerStage {
                        layer: cx.new(|_| crate::pick_layer::pictures::view()),
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            for _ in 0..3 {
                let _ = handle.update(cx, |_, window, _| {
                    super::render_tests::park(window, stage);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            for (state, picture) in [
                ("far", Picture::Far),
                ("free", Picture::Free),
                ("taken", Picture::Taken),
                ("draft", Picture::Draft),
            ] {
                crate::pick_layer::pictures::show(picture, (stage.0 as i32, stage.1 as i32));
                let _ = handle.update(cx, |stage, _, cx| {
                    stage.layer.update(cx, |_, cx| cx.notify());
                    cx.notify();
                });
                wait(cx, 300).await;
                let file = dir.join(format!("place2-layer-{state}.png"));
                match loof_gpui_kit::capture::capture_to(handle, cx, &file).await {
                    Ok(()) => sink.borrow_mut().push(file.display().to_string()),
                    Err(error) => eprintln!("[pick layer] capture {state} failed: {error}"),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn the_layer_shows_the_ghost_far_a_free_place_in_info_a_taken_one_in_danger_and_a_draft() {
    let pictures = layer_pictures((1_280., 720.));
    for picture in &pictures {
        eprintln!("[pick layer] picture {picture}");
    }
    assert_eq!(pictures.len(), 4, "{pictures:?}");
}

// ---------------------------------------------------------------------------------------------
// A module carried to a zone: the layer beneath, the surfaces above (Place)
// ---------------------------------------------------------------------------------------------

/// A wall; the layer of the desktop beneath; above it the Bar and the Dock, each tagged as the shell
/// tags it, and the overlay of Pick of each, which paints the zones and the caret.
struct CarryStage {
    layer: Entity<crate::pick_layer::LayerView>,
    spots: Vec<(&'static str, crate::pick::Spot)>,
    pick: std::sync::mpsc::Sender<CoreCommand>,
    /// The height of the window of the Bar, when its overlay must be clipped to it (a module dragged out
    /// of it leaves its window; the stage is larger than the window the Bar really has).
    bar_window: Option<f32>,
}

impl Render for CarryStage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .relative()
            .bg(gpui::rgb(0x2a2438))
            .child(self.layer.clone());
        for (surface, spot) in &self.spots {
            let capsule = matches!(spot.node.as_str(), "bar" | "dock");
            let name = spot.node.split('.').nth(1).unwrap_or_default().to_owned();
            let bounds = spot.bounds;
            let boxed = div()
                .absolute()
                .left(bounds.origin.x)
                .top(bounds.origin.y)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .when(!spot.target_only, |boxed| {
                    boxed
                        .rounded(px(if capsule { 12. } else { 6. }))
                        .bg(gpui::rgb(if capsule { 0x1d1829 } else { 0x3a3350 }))
                        .when(!capsule, |chip| {
                            chip.flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .text_color(gpui::rgb(0xd9d4e6))
                                .child(name)
                        })
                });
            let spot = spot.clone();
            root = root.child(crate::pick::marked(
                boxed.into_any_element(),
                surface,
                move || spot,
            ));
        }
        let bar = crate::pick::layer("stage-bar", self.pick.clone());
        match self.bar_window {
            Some(height) => root.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h(px(height))
                    .overflow_hidden()
                    .children(bar),
            ),
            None => root.children(bar),
        }
        .children(crate::pick::layer("stage-dock", self.pick.clone()))
    }
}

fn stage_spot(node: &str, instance: &str, (x, y, w, h): (f32, f32, f32, f32)) -> crate::pick::Spot {
    synthetic_spot(node, instance, x, y, w, h)
}

/// The Bar across the top and the Dock at the foot of a stage 1280 wide and 720 high.
fn stage_surfaces(dock: bool) -> Vec<(&'static str, crate::pick::Spot)> {
    let mut spots = vec![
        (
            "stage-bar",
            stage_spot("bar", "stage-bar", (0., 0., 1_280., 32.)),
        ),
        (
            "stage-bar",
            stage_spot("bar.start", "stage-bar", (8., 4., 140., 24.)).target(),
        ),
        (
            "stage-bar",
            stage_spot("bar.center", "stage-bar", (640., 4., 0., 24.)).target(),
        ),
        (
            "stage-bar",
            stage_spot("bar.end", "stage-bar", (1_100., 4., 172., 24.)).target(),
        ),
        (
            "stage-bar",
            stage_spot("modules.brand.chip", "0:0", (8., 4., 60., 24.)),
        ),
        (
            "stage-bar",
            stage_spot("modules.cpu.chip", "0:1", (76., 4., 60., 24.)),
        ),
        (
            "stage-bar",
            stage_spot("modules.bat.chip", "2:0", (1_100., 4., 80., 24.)),
        ),
        (
            "stage-bar",
            stage_spot("modules.net.chip", "2:1", (1_188., 4., 84., 24.)),
        ),
    ];
    if dock {
        spots.extend([
            (
                "stage-dock",
                stage_spot("dock", "stage-dock", (440., 620., 400., 64.)),
            ),
            (
                "stage-dock",
                stage_spot("dock.start", "stage-dock", (0., 620., 440., 64.)).target(),
            ),
            (
                "stage-dock",
                stage_spot("dock.center", "stage-dock", (440., 620., 400., 64.)).target(),
            ),
            (
                "stage-dock",
                stage_spot("dock.end", "stage-dock", (840., 620., 440., 64.)).target(),
            ),
            (
                "stage-dock",
                stage_spot("modules.tray", "1:0", (452., 632., 40., 40.)),
            ),
            (
                "stage-dock",
                stage_spot("modules.clock", "1:1", (500., 632., 48., 40.)),
            ),
        ]);
    } else {
        // A Dock with nothing in it draws nothing: its footprint is its one box.
        spots.push((
            "stage-dock",
            stage_spot(
                crate::pick::BARE_DOCK,
                "stage-dock",
                (0., 560., 1_280., 160.),
            )
            .target(),
        ));
    }
    spots
}

/// The pictures of a carried module: far from everything, within reach of the Dock, over a Dock with
/// nothing in it, and a module that has just appeared. The application rereading its own render,
/// never the screen: `place2-carry-<state>.png` and `place2-fresh.png` of [`shelf_dir`].
const FRESH_PICTURE_AT_MS: f32 = 196.;

fn carry_pictures(stage: (f32, f32)) -> Vec<String> {
    use loof_ipc::pick::{PickEvent, Target};
    let out = Rc::new(RefCell::new(Vec::<String>::new()));
    let sink = out.clone();
    let dir = shelf_dir();
    Application::new().run(move |cx| {
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let (pick_tx, _core) = std::sync::mpsc::channel();
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    cx.new(|cx| CarryStage {
                        layer: cx.new(|_| crate::pick_layer::pictures::view()),
                        spots: stage_surfaces(true),
                        pick: pick_tx,
                        bar_window: None,
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            let zones = |instance: &str, kind: &str| -> Vec<Target> {
                ["start", "center", "end"]
                    .map(|zone| Target {
                        node: format!("{kind}.{zone}"),
                        instance: Some(instance.to_owned()),
                    })
                    .to_vec()
            };
            let show = |carry: Option<&str>, fresh: Option<Target>| PickEvent::Show {
                selection: None,
                scope: Vec::new(),
                targets: zones("stage-bar", "bar")
                    .into_iter()
                    .chain(zones("stage-dock", "dock"))
                    .collect(),
                hot: None,
                carry: carry.map(str::to_owned),
                info: Some("#4cc2ff".into()),
                fresh,
                accepts: Vec::new(),
            };
            crate::pick::apply(PickEvent::Start {
                accent: Some("#c887d3".into()),
            });
            crate::pick::apply(show(Some("Battery"), None));
            let refresh = async |cx: &mut gpui::AsyncApp| {
                for _ in 0..3 {
                    let _ = handle.update(cx, |stage, window, cx| {
                        super::render_tests::park(window, stage_size());
                        stage.layer.update(cx, |_, cx| cx.notify());
                        window.refresh();
                    });
                    wait(cx, 300).await;
                }
            };
            fn stage_size() -> (f32, f32) {
                (1_280., 720.)
            }
            refresh(cx).await;
            // Where the stage is on the virtual desktop, and the scale it is drawn at.
            let Ok((origin, scale)) = handle.update(cx, |_, window, _| {
                let origin = crate::native::hwnd_of(window)
                    .and_then(crate::native::client_origin)
                    .unwrap_or_default();
                (origin, window.scale_factor())
            }) else {
                let _ = cx.update(|cx| cx.quit());
                return;
            };
            let carry_at = async |cx: &mut gpui::AsyncApp, name: &str, at: (f32, f32)| {
                let cursor = (
                    origin.0 + (at.0 * scale).round() as i32,
                    origin.1 + (at.1 * scale).round() as i32,
                );
                crate::pick_layer::pictures::carry(
                    origin,
                    (stage.0 as i32, stage.1 as i32),
                    scale,
                    Some(at),
                );
                crate::pick::tick_for_test(Some(cursor));
                for _ in 0..2 {
                    let _ = handle.update(cx, |stage, window, cx| {
                        stage.layer.update(cx, |_, cx| cx.notify());
                        window.refresh();
                        cx.notify();
                    });
                    wait(cx, 300).await;
                    crate::pick::tick_for_test(Some(cursor));
                }
                let file = dir.join(format!("place2-carry-{name}.png"));
                match loof_gpui_kit::capture::capture_to(handle, cx, &file).await {
                    Ok(()) => sink.borrow_mut().push(file.display().to_string()),
                    Err(error) => eprintln!("[pick carry] capture {name} failed: {error}"),
                }
            };
            carry_at(cx, "far", (640., 300.)).await;
            carry_at(cx, "near", (700., 580.)).await;
            carry_at(cx, "bar", (300., 52.)).await;
            // A Dock with nothing in it: its footprint, and the caret in the middle of it.
            let _ = handle.update(cx, |stage, _, cx| {
                stage.spots = stage_surfaces(false);
                cx.notify();
            });
            refresh(cx).await;
            carry_at(cx, "bare", (400., 520.)).await;
            // A module that has just appeared plays its outline: nothing is carried, Pick is off.
            crate::pick::apply(PickEvent::End);
            crate::pick_layer::pictures::clear();
            let _ = handle.update(cx, |stage, _, cx| {
                stage.spots = stage_surfaces(true);
                cx.notify();
            });
            crate::pick::apply(PickEvent::Show {
                selection: None,
                scope: Vec::new(),
                targets: Vec::new(),
                hot: None,
                carry: None,
                info: Some("#4cc2ff".into()),
                fresh: Some(Target {
                    node: "modules.bat.chip".into(),
                    instance: Some("2:0".into()),
                }),
                accepts: Vec::new(),
            });
            // The first frame that shows the module starts its outline; the picture shows it frozen at
            // its widest, 196 ms into its 560 (reading a picture back takes longer than the outline).
            let _ = handle.update(cx, |_, window, _| window.refresh());
            wait(cx, 30).await;
            crate::pick::freeze_fresh(Some(FRESH_PICTURE_AT_MS));
            let _ = handle.update(cx, |_, window, _| window.refresh());
            let file = dir.join("place2-fresh.png");
            match loof_gpui_kit::capture::capture_to(handle, cx, &file).await {
                Ok(()) => sink.borrow_mut().push(file.display().to_string()),
                Err(error) => eprintln!("[pick carry] capture fresh failed: {error}"),
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn a_carried_module_is_shown_far_near_and_over_an_empty_dock_and_a_new_one_plays_its_outline() {
    let pictures = carry_pictures((1_280., 720.));
    for picture in &pictures {
        eprintln!("[pick carry] picture {picture}");
    }
    assert_eq!(pictures.len(), 5, "{pictures:?}");
}

// ---------------------------------------------------------------------------------------------
// A module dragged out of its object toward another
// ---------------------------------------------------------------------------------------------

/// The height of the window of the Status bar of the pictures: the band alone.
const MOVE_BAR_WINDOW: f32 = 36.;

/// The pictures of a module dragged out of the Status bar: far from every other object, where the layer
/// of the desktop carries its name and outlines the Dock; and within reach of the Dock, whose zones
/// are open with the caret at the rank the module would take, while the Bar keeps its own zones and
/// its shelf. The application rereading its own render, never the screen: `pick-move-<state>.png` of
/// [`shelf_dir`].
fn move_pictures(stage: (f32, f32)) -> Vec<String> {
    use loof_ipc::pick::{Accepts, PickEvent, Target};
    let out = Rc::new(RefCell::new(Vec::<String>::new()));
    let sink = out.clone();
    let dir = shelf_dir();
    Application::new().run(move |cx| {
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let (pick_tx, _core) = std::sync::mpsc::channel();
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(stage.0), px(stage.1)),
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
                    cx.new(|cx| CarryStage {
                        layer: cx.new(|_| crate::pick_layer::pictures::view()),
                        spots: stage_surfaces(true),
                        pick: pick_tx,
                        bar_window: Some(MOVE_BAR_WINDOW),
                    })
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            let zones = |instance: &str, kind: &str| -> Vec<Target> {
                ["start", "center", "end"]
                    .map(|zone| Target {
                        node: format!("{kind}.{zone}"),
                        instance: Some(instance.to_owned()),
                    })
                    .to_vec()
            };
            crate::pick::apply(PickEvent::Start {
                accent: Some("#c887d3".into()),
            });
            crate::pick::apply(PickEvent::Show {
                selection: None,
                scope: Vec::new(),
                targets: Vec::new(),
                hot: None,
                carry: None,
                info: Some("#4cc2ff".into()),
                fresh: None,
                accepts: vec![Accepts {
                    module: "brand".into(),
                    targets: zones("stage-bar", "bar")
                        .into_iter()
                        .chain(zones("stage-dock", "dock"))
                        .collect(),
                }],
            });
            crate::pick::pin_extent_for_test("stage-bar", (stage.0, MOVE_BAR_WINDOW));
            let refresh = async |cx: &mut gpui::AsyncApp| {
                for _ in 0..3 {
                    let _ = handle.update(cx, |stage, window, cx| {
                        super::render_tests::park(window, (1_280., 720.));
                        stage.layer.update(cx, |_, cx| cx.notify());
                        window.refresh();
                    });
                    wait(cx, 300).await;
                }
            };
            refresh(cx).await;
            let Ok((origin, scale)) = handle.update(cx, |_, window, _| {
                let origin = crate::native::hwnd_of(window)
                    .and_then(crate::native::client_origin)
                    .unwrap_or_default();
                (origin, window.scale_factor())
            }) else {
                let _ = cx.update(|cx| cx.quit());
                return;
            };
            let chain = vec![
                loof_ipc::pick::Link {
                    node: "modules.brand.chip".into(),
                    instance: Some("0:0".into()),
                    bounds: None,
                },
                loof_ipc::pick::Link {
                    node: "bar".into(),
                    instance: Some("stage-bar".into()),
                    bounds: None,
                },
            ];
            let bar_window = crate::pick_drag::Rect {
                left: 0.,
                top: 0.,
                right: stage.0,
                bottom: MOVE_BAR_WINDOW,
            };
            let drag_to = async |cx: &mut gpui::AsyncApp, name: &str, at: (f32, f32)| {
                let cursor = (
                    origin.0 + (at.0 * scale).round() as i32,
                    origin.1 + (at.1 * scale).round() as i32,
                );
                // Pressed on the module, a few pixels, then to the pointer: a drag.
                crate::pick::drag_for_test("stage-bar", &chain, (38., 16.), (60., 16.), bar_window);
                let aimed =
                    crate::pick::drag_for_test("stage-bar", &chain, (38., 16.), at, bar_window);
                assert!(aimed, "the Dock takes the module");
                let label = crate::pick::moving_name().unwrap_or_default();
                crate::pick_layer::pictures::carry_named(
                    &label,
                    origin,
                    (stage.0 as i32, stage.1 as i32),
                    scale,
                    Some(at),
                );
                crate::pick::tick_for_test(Some(cursor));
                for _ in 0..2 {
                    let _ = handle.update(cx, |stage, window, cx| {
                        stage.layer.update(cx, |_, cx| cx.notify());
                        window.refresh();
                        cx.notify();
                    });
                    wait(cx, 300).await;
                    crate::pick::tick_for_test(Some(cursor));
                }
                let file = dir.join(format!("pick-move-{name}.png"));
                match loof_gpui_kit::capture::capture_to(handle, cx, &file).await {
                    Ok(()) => sink.borrow_mut().push(file.display().to_string()),
                    Err(error) => eprintln!("[pick move] capture {name} failed: {error}"),
                }
            };
            drag_to(cx, "far", (640., 300.)).await;
            drag_to(cx, "near", (700., 580.)).await;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads back its own frames; run it alone"]
fn a_module_dragged_out_of_its_bar_is_shown_far_and_within_reach_of_the_dock() {
    let pictures = move_pictures((1_280., 720.));
    for picture in &pictures {
        eprintln!("[pick move] picture {picture}");
    }
    assert_eq!(pictures.len(), 2, "{pictures:?}");
}

// ---------------------------------------------------------------------------------------------
// A module dragged from a real Status bar to a real Dock
// ---------------------------------------------------------------------------------------------

/// Where the real Dock of [`move_drive`] is parked relative to the real Status bar, in logical pixels
/// down: far enough that the pointer between them is out of the reach of both.
const MOVE_DOCK_DROP: f32 = 600.;

/// What the drags of [`move_drive`] told and aimed at.
#[derive(Debug, Default)]
struct Moved {
    /// A drag from the Bar to the Dock, let go on the Dock.
    onto_dock: Sent,
    /// The objects aimed at on the way, and the one whose zones were open at the end.
    aimed: Vec<String>,
    open: Option<String>,
    /// A drag let go far from every object.
    nowhere: Sent,
    /// A module the Dock does not take, let go on the Dock.
    refused: Sent,
    /// A drag let go over a zone of its own Bar, where it began.
    own: Sent,
    /// A drag cut short by the end of Pick, then released over the Dock.
    ended: Sent,
    /// Nothing is aimed at once the drags are over.
    closed: bool,
    /// The name that follows the pointer.
    name: Option<String>,
}

/// A real Status bar and a real Dock, parked outside every screen one above the other: a module is
/// picked up in the Bar with posted mouse messages, dragged out of its window to the Dock's, and let go
/// there. The pointer of the layer is the one the test says (`set_cursor_for_test`). Nothing is on any
/// screen.
fn move_drive() -> Moved {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    };
    let out = Rc::new(RefCell::new(Moved::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        let sink = sink;
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        // The layer of the desktop, which the drag asks for, opens no window on any screen.
        crate::pick_layer::keep_off_the_screens_for_test();
        let (pick_tx, pick_rx) = std::sync::mpsc::channel();
        let (bar_tx, _bar_core) = std::sync::mpsc::channel();
        let (dock_tx, _dock_core) = std::sync::mpsc::channel();
        let bar_size = (1_200., 36.);
        let dock_size = (1_600., 160.);
        let open = |cx: &mut gpui::App, size: (f32, f32), name: &'static str, which: Which| {
            let pick = pick_tx.clone();
            let (bar_tx, dock_tx) = (bar_tx.clone(), dock_tx.clone());
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(size.0), px(size.1)),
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
                move |_, cx| {
                    let id = loof_ipc::SurfaceId::new_public(name).expect("test surface");
                    let view: gpui::AnyView = match which {
                        Which::Dock => cx
                            .new(|_| {
                                let mut dock = Dock::new(
                                    id,
                                    PathBuf::from("."),
                                    dock_tx,
                                    false,
                                    Options::default(),
                                );
                                dock.theme.material = loof_style::Material::Off;
                                dock
                            })
                            .into(),
                        Which::Bar => cx
                            .new(|_| {
                                let mut bar =
                                    crate::bar::Bar::new(id, PathBuf::from("."), bar_tx, false);
                                bar.without_material();
                                bar
                            })
                            .into(),
                    };
                    cx.new(|_| Under { view, name, pick })
                },
            )
            .expect("window")
        };
        let bar = open(cx, bar_size, "move-bar", Which::Bar);
        let dock = open(cx, dock_size, "move-dock", Which::Dock);
        cx.spawn(async move |cx| {
            let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await
            };
            let bar_view = bar
                .read_with(cx, |under, _| under.view.clone())
                .expect("stage")
                .downcast::<crate::bar::Bar>()
                .expect("a Bar");
            let dock_view = dock
                .read_with(cx, |under, _| under.view.clone())
                .expect("stage")
                .downcast::<Dock>()
                .expect("a Dock");
            let _ = bar_view.update(cx, |bar, cx| {
                bar.configure(
                    &serde_json::json!({
                        "edge": "top",
                        "start": [
                            { "type": "brand", "options": {} },
                            { "type": "datetime", "options": {} },
                        ],
                        "center": [],
                        "end": [{ "type": "datetime", "options": {} }],
                    }),
                    true,
                    cx,
                );
                cx.notify();
            });
            let _ = dock_view.update(cx, |dock, cx| {
                dock.magnification.scale = 1.;
                dock.configure(
                    &serde_json::json!({
                        "start": [{ "type": "system_menu", "options": {} }],
                        "center": [{ "type": "applications", "options": {} }],
                        "end": [{ "type": "datetime", "options": {} }],
                    }),
                    true,
                );
                cx.notify();
            });
            // What the editor says: the zones of both objects take the Gloofy (`brand`), and the
            // datetime is taken by none but its own object.
            let zones = |instance: &str, kind: &str| -> Vec<loof_ipc::pick::Target> {
                ["start", "center", "end"]
                    .map(|zone| loof_ipc::pick::Target {
                        node: format!("{kind}.{zone}"),
                        instance: Some(instance.to_owned()),
                    })
                    .to_vec()
            };
            crate::pick::apply(loof_ipc::pick::PickEvent::Start { accent: None });
            crate::pick::apply(loof_ipc::pick::PickEvent::Show {
                selection: None,
                scope: Vec::new(),
                targets: Vec::new(),
                hot: None,
                carry: None,
                info: Some("#4cc2ff".into()),
                fresh: None,
                accepts: vec![loof_ipc::pick::Accepts {
                    module: "brand".into(),
                    targets: zones("move-bar", "bar")
                        .into_iter()
                        .chain(zones("move-dock", "dock"))
                        .collect(),
                }],
            });
            // The Dock is parked below the Bar.
            let shift = |window: &Window, dy: i32| {
                if let Some(hwnd) = crate::native::hwnd_of(window) {
                    let hwnd = HWND(hwnd as *mut _);
                    let mut rect = RECT::default();
                    // SAFETY: the window of this process, on its own thread: a position only.
                    unsafe {
                        let _ = GetWindowRect(hwnd, &mut rect);
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            rect.left,
                            rect.top + dy,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
            };
            for _ in 0..3 {
                let _ = bar.update(cx, |_, window, _| {
                    super::render_tests::park(window, bar_size);
                    window.refresh();
                });
                let _ = dock.update(cx, |_, window, _| {
                    super::render_tests::park(window, dock_size);
                    shift(window, (MOVE_DOCK_DROP * window.scale_factor()) as i32);
                    window.refresh();
                });
                wait(cx, 300).await;
            }
            let hwnd_of = |handle: WindowHandle<Under>, cx: &mut gpui::AsyncApp| {
                handle
                    .update(cx, |_, window, _| crate::native::hwnd_of(window))
                    .ok()
                    .flatten()
            };
            let (Some(bar_hwnd), Some(dock_hwnd)) = (hwnd_of(bar, cx), hwnd_of(dock, cx)) else {
                let _ = cx.update(|cx| cx.quit());
                return;
            };
            let scale = bar
                .update(cx, |_, window, _| window.scale_factor())
                .unwrap_or(1.);
            let (Some(bar_origin), Some(dock_origin)) = (
                crate::native::client_origin(bar_hwnd),
                crate::native::client_origin(dock_hwnd),
            ) else {
                let _ = cx.update(|cx| cx.quit());
                return;
            };
            // A point of the Dock's window, in the Bar's: the Bar holds the mouse, its messages name the
            // pointer in its own coordinates, far outside it.
            let from_dock = |at: Point<Pixels>| -> Point<Pixels> {
                let desktop = (
                    dock_origin.0 as f32 + f32::from(at.x) * scale,
                    dock_origin.1 as f32 + f32::from(at.y) * scale,
                );
                point(
                    px((desktop.0 - bar_origin.0 as f32) / scale),
                    px((desktop.1 - bar_origin.1 as f32) / scale),
                )
            };
            let desktop_of = |at: Point<Pixels>| -> (i32, i32) {
                (
                    bar_origin.0 + (f32::from(at.x) * scale).round() as i32,
                    bar_origin.1 + (f32::from(at.y) * scale).round() as i32,
                )
            };
            let post = |message: u32, buttons: usize, at: Point<Pixels>| {
                let (x, y) = (
                    (f32::from(at.x) * scale).round() as i32,
                    (f32::from(at.y) * scale).round() as i32,
                );
                // SAFETY: a message to this process's own window.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(bar_hwnd as *mut _)),
                        message,
                        WPARAM(buttons),
                        LPARAM(((y & 0xffff) << 16 | (x & 0xffff)) as isize),
                    );
                }
            };
            let bar_spots = crate::pick::spots("move-bar");
            let dock_spots = crate::pick::spots("move-dock");
            let module = |instance: &str| {
                bar_spots
                    .iter()
                    .find(|spot| spot.instance.as_deref() == Some(instance) && !spot.target_only)
                    .map(|spot| spot.bounds.center())
            };
            let (Some(brand), Some(clock), Some(capsule)) = (
                module("0:0"),
                module("0:1"),
                dock_spots
                    .iter()
                    .find(|spot| spot.node == "dock")
                    .map(|spot| spot.bounds.center()),
            ) else {
                let _ = cx.update(|cx| cx.quit());
                return;
            };
            let on_dock = from_dock(capsule);
            let far = point(px(600.), px(MOVE_DOCK_DROP / 2.));
            let own_zone = point(px(1_000.), brand.y);
            let _ = sent(&pick_rx);
            // Down on the module, then in a few steps to `to`; the pointer of the layer follows.
            let drag = async |cx: &mut gpui::AsyncApp, from: Point<Pixels>, to: Point<Pixels>| {
                crate::pick_layer::set_cursor_for_test(Some(Some(desktop_of(from))));
                post(WM_MOUSEMOVE, 0, from);
                wait(cx, 60).await;
                post(WM_LBUTTONDOWN, MK_LBUTTON, from);
                wait(cx, 60).await;
                for step in 1..=10 {
                    let t = step as f32 / 10.;
                    let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
                    crate::pick_layer::set_cursor_for_test(Some(Some(desktop_of(at))));
                    post(WM_MOUSEMOVE, MK_LBUTTON, at);
                    wait(cx, 40).await;
                }
                wait(cx, 60).await;
            };
            // 1. From the Bar to the Dock: its name follows the pointer, the Dock is outlined and its zones
            //    are open at the end, and the release tells one drop on the Dock.
            drag(cx, brand, on_dock).await;
            {
                let mut out = sink.borrow_mut();
                out.aimed = crate::pick::takes()
                    .into_iter()
                    .map(|takes| takes.surface)
                    .collect();
                out.open = crate::pick::open_for_test();
                out.name = crate::pick::moving_name();
            }
            let _ = sent(&pick_rx);
            post(WM_LBUTTONUP, 0, on_dock);
            wait(cx, 200).await;
            sink.borrow_mut().onto_dock = sent(&pick_rx);
            // 2. Let go far from both: cancelled, nothing is told.
            drag(cx, brand, far).await;
            let _ = sent(&pick_rx);
            post(WM_LBUTTONUP, 0, far);
            wait(cx, 200).await;
            sink.borrow_mut().nowhere = sent(&pick_rx);
            // 3. A module the editor did not say the Dock takes: the Dock is not aimed at, and the
            //    release over it tells nothing.
            drag(cx, clock, on_dock).await;
            let _ = sent(&pick_rx);
            post(WM_LBUTTONUP, 0, on_dock);
            wait(cx, 200).await;
            sink.borrow_mut().refused = sent(&pick_rx);
            // 4. Over a zone of its own Bar: its own drop, no other object named.
            drag(cx, brand, own_zone).await;
            let _ = sent(&pick_rx);
            post(WM_LBUTTONUP, 0, own_zone);
            wait(cx, 200).await;
            sink.borrow_mut().own = sent(&pick_rx);
            // 5. Pick ends in the middle of a drag toward the Dock: the release tells nothing.
            drag(cx, brand, on_dock).await;
            let _ = sent(&pick_rx);
            crate::pick::apply(loof_ipc::pick::PickEvent::End);
            post(WM_LBUTTONUP, 0, on_dock);
            wait(cx, 200).await;
            sink.borrow_mut().ended = sent(&pick_rx);
            sink.borrow_mut().closed =
                crate::pick::takes().is_empty() && crate::pick::moving_name().is_none();
            crate::pick_layer::set_cursor_for_test(None);
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    Rc::try_unwrap(out).expect("one owner").into_inner()
}

#[test]
#[ignore = "opens two GPUI windows outside every screen and posts pointer messages to one"]
fn a_module_dragged_out_of_a_bar_and_let_go_on_a_dock_is_told_as_a_drop_on_the_dock() {
    use loof_ipc::pick::method;
    let moved = move_drive();
    eprintln!("{moved:#?}");
    // On the way: the Dock is outlined (it takes the module), its zones open within reach, the name of
    // the module follows the pointer.
    assert!(
        moved.aimed.iter().any(|surface| surface == "move-dock"),
        "{:?}",
        moved.aimed
    );
    assert_eq!(moved.open.as_deref(), Some("move-dock"));
    assert!(
        moved.name.is_some(),
        "the module's name follows the pointer"
    );
    // Let go on the Dock: one drop, from the Bar, on a zone of the Dock, which it names; never a select.
    assert!(the_commands(&moved.onto_dock, method::SELECT).is_empty());
    let drops = the_commands(&moved.onto_dock, method::DROP);
    assert_eq!(drops.len(), 1, "{:?}", moved.onto_dock);
    let drop = &drops[0];
    assert_eq!(drop["surface"], "move-bar");
    assert_eq!(drop["to_surface"], "move-dock");
    assert_eq!(drop["outside"], false);
    assert!(drop.get("standby").is_none(), "{drop}");
    assert!(
        drop["to"]["node"]
            .as_str()
            .is_some_and(|node| node.starts_with("dock.")),
        "{drop}"
    );
    assert_eq!(drop["to"]["instance"], "move-dock");
    assert!(drop["to"]["index"].is_u64());
    let from = drop["from"].as_array().expect("a chain");
    assert!(
        from.iter().any(|link| link["instance"] == "0:0"),
        "the chain names the module: {from:?}"
    );
    // Let go far from both, on a module the Dock was not said to take, and with Pick ended: nothing.
    for (what, told) in [
        ("far from both", &moved.nowhere),
        ("a module the Dock does not take", &moved.refused),
        ("Pick ended", &moved.ended),
    ] {
        assert!(
            the_commands(told, method::DROP).is_empty()
                && the_commands(told, method::SELECT).is_empty(),
            "{what}: {told:?}"
        );
    }
    // Over its own zone: its own drop, naming no other object.
    let own = the_commands(&moved.own, method::DROP);
    assert_eq!(own.len(), 1, "{:?}", moved.own);
    assert_eq!(own[0]["surface"], "move-bar");
    assert!(own[0].get("to_surface").is_none(), "{}", own[0]);
    assert!(moved.closed, "nothing is aimed at once the drags are over");
}
