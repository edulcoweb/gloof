//! The Bar, the Dock and a Flyout under a shipped Theme, drawn off screen and captured in-process.
//! Tests only, ignored by default: each opens a GPUI window created hidden and parked
//! outside every screen, and reads back its own swap chain, never the screen.
//!
//! The Theme is a document of `crates/loof-core/tests/fixtures/bundled-themes/` (a test of the core
//! keeps it equal to the shipped preset), resolved here the way the core resolves a surface's style:
//! registry defaults, then the Theme. No material is drawn (no Custom Blur, which would capture the
//! desktop): each surface is laid on a plain ground instead, a light one and a dark one, the dark one
//! standing for the sharp desktop a tint covers where Custom Blur is unavailable.
//!
//! GPUI runs one application per process, so each capture test runs alone:
//!
//! ```powershell
//! cargo test theme_captures_of_the_bar_and_the_dock -- --ignored --nocapture
//! $env:LOOF_THEME_CAPTURE_ONLY = 'daylight'; cargo test theme_captures_of_the_cpu_flyout -- --ignored
//! ```
//!
//! Images go to `target/captures-theme/<theme>/`; `LOOF_THEME_CAPTURE_ONLY=daylight` keeps one Theme.

use std::collections::BTreeMap;
use std::path::PathBuf;

use loof_style::{Declaration, Layer, Origin, Style, Token};

/// The shipped Themes the captures cover: id and document.
pub(crate) const THEMES: &[(&str, &str)] = &[
    (
        "gloof",
        include_str!("../../loof-core/tests/fixtures/bundled-themes/gloof.json"),
    ),
    (
        "daylight",
        include_str!("../../loof-core/tests/fixtures/bundled-themes/daylight.json"),
    ),
];

/// The grounds a surface is laid on: a light, warm wallpaper and a dark desktop.
pub(crate) const GROUNDS: &[(&str, u32)] = &[("light", 0xf1e4dc), ("dark", 0x1c1c22)];

/// The Themes of this run (`LOOF_THEME_CAPTURE_ONLY` keeps one). `LOOF_THEME_CAPTURE_VALUES`, a
/// JSON object of ids and values, is written over each of them, as a user's edit would be.
pub(crate) fn themes() -> Vec<(&'static str, BTreeMap<String, String>)> {
    let only = std::env::var("LOOF_THEME_CAPTURE_ONLY").ok();
    let edits: BTreeMap<String, String> = std::env::var("LOOF_THEME_CAPTURE_VALUES")
        .map(|json| serde_json::from_str(&json).expect("LOOF_THEME_CAPTURE_VALUES: a JSON object"))
        .unwrap_or_default();
    THEMES
        .iter()
        .filter(|(id, _)| only.as_deref().is_none_or(|only| only == *id))
        .map(|(id, document)| {
            let document: serde_json::Value =
                serde_json::from_str(document).expect("a Theme document");
            let mut values: BTreeMap<String, String> =
                serde_json::from_value(document["values"].clone()).expect("its values");
            values.extend(edits.clone());
            (*id, values)
        })
        .collect()
}

/// The style of a surface whose tokens are `tokens`, under the Theme `values`: what the core sends.
pub(crate) fn style(tokens: &[Token], values: &BTreeMap<String, String>) -> Style {
    let registry = loof_style::registry::Registry;
    let declarations = values
        .iter()
        .map(|(id, value)| Declaration {
            name: registry
                .param(id)
                .and_then(|param| param.aliases.first())
                .map(|alias| alias.rsplit(':').next().unwrap_or(alias).to_owned())
                .unwrap_or_else(|| id.clone()),
            raw: loof_style::derive::substitute_value_refs(value),
        })
        .collect();
    let layers = [
        loof_style::derive::registry_layer(tokens),
        Layer {
            origin: Origin::Theme,
            declarations,
        },
    ];
    let style = loof_style::resolve(tokens, &layers);
    assert!(style.issues.is_empty(), "{:#?}", style.issues);
    style
}

/// The icon pack a Flyout capture draws with, `LOOF_CAPTURE_ICON_PACK=<pack>`: every
/// module on that pack, and the suffix of its files (`-lucide`); gloof's own, unsuffixed, without it.
pub(crate) fn capture_icons() -> (crate::bar_theme::IconPacks, String) {
    let Some(pack) = std::env::var("LOOF_CAPTURE_ICON_PACK")
        .ok()
        .and_then(|key| loof_style::IconPack::parse(&key))
    else {
        return (Default::default(), String::new());
    };
    let icons = crate::bar_theme::IconPacks {
        free: Default::default(),
        // The System menu on that pack too: its button and its actions.
        buttons: crate::bar_theme::ButtonIcons {
            system_menu_pack: pack,
            ..Default::default()
        },
        cpu: pack,
        ram: pack,
        disk: pack,
        net: pack,
        vol: pack,
        notifications: pack,
        media: pack,
        weather: pack,
    };
    (icons, format!("-{}", pack.key()))
}

/// Where the captures of `theme` go.
pub(crate) fn out_dir(theme: &str) -> PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/captures-theme")
        .join(theme);
    std::fs::create_dir_all(&dir).expect("output folder");
    dir
}

/// A folder of icons the way the core's cache holds them (`https://loof.icons/<name>`): a white
/// glyph (a tray icon of an application drawn for a dark taskbar), a black one, and a coloured one.
///
/// The files are written once per process, in a folder of the process's own: the tests run in
/// parallel and each asks for the folder, and a file rewritten (truncated, then filled) while
/// another test reads it made the icon of that test fail to decode now and then.
pub(crate) fn icons() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(write_icons).clone()
}

fn write_icons() -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("loof-theme-captures-icons-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("icons folder");
    let side = 64u32;
    let glyph = |color: [u8; 3]| {
        let mut pixels = vec![0u8; (side * side * 4) as usize];
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
                let ring = (dx * dx + dy * dy).sqrt();
                if (18. ..26.).contains(&ring) || (dx.abs() < 4. && dy.abs() < 14.) {
                    let at = ((y * side + x) * 4) as usize;
                    pixels[at..at + 3].copy_from_slice(&color);
                    pixels[at + 3] = 255;
                }
            }
        }
        pixels
    };
    let tile = |top: [u8; 3], bottom: [u8; 3]| {
        let mut pixels = vec![0u8; (side * side * 4) as usize];
        for y in 6..58 {
            for x in 6..58 {
                let at = ((y * side + x) * 4) as usize;
                let color = if y < 32 { top } else { bottom };
                pixels[at..at + 3].copy_from_slice(&color);
                pixels[at + 3] = 255;
            }
        }
        pixels
    };
    for (name, pixels) in [
        ("white.png", glyph([255, 255, 255])),
        ("black.png", glyph([0, 0, 0])),
        ("blue.png", tile([0x2d, 0x7d, 0xd2], [0x1b, 0x4f, 0x8a])),
        ("orange.png", tile([0xf2, 0x8c, 0x28], [0xc2, 0x4e, 0x12])),
        ("green.png", tile([0x3c, 0xb3, 0x71], [0x1e, 0x6b, 0x44])),
    ] {
        let png = crate::dock::encode_rgba(&pixels, side, side).expect("a png");
        std::fs::write(dir.join(name), png).expect("an icon");
    }
    // `LOOF_THEME_CAPTURE_REAL_ICONS=<a.png;b.png;c.png>`: real application icons in place of the
    // three coloured tiles, to look at what the shell draws of them.
    if let Ok(real) = std::env::var("LOOF_THEME_CAPTURE_REAL_ICONS") {
        for (path, name) in real.split(';').zip(["blue.png", "orange.png", "green.png"]) {
            std::fs::copy(path, dir.join(name)).expect("a real icon");
        }
    }
    dir
}

/// The URL of one of [`icons`].
pub(crate) fn icon(name: &str) -> String {
    format!("https://loof.icons/{name}.png")
}

/// A surface laid on a plain ground, as the desktop would show behind it.
struct Ground {
    color: u32,
    child: gpui::AnyView,
}

impl gpui::Render for Ground {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        gpui::div()
            .size_full()
            .bg(gpui::rgb(self.color))
            .child(self.child.clone())
    }
}

/// The Bar of the captures: the brand, a label, the clock, resources, volume, the tray (a white, a
/// black and a coloured icon pinned, one more behind the chevron) and the notifications.
fn bar_surface() -> serde_json::Value {
    bar_surface_of(false)
}

/// The same Bar, whose brand opens the Settings (`opens_settings`) or only winks.
fn bar_surface_of(opens_settings: bool) -> serde_json::Value {
    serde_json::json!({
        "edge": "top",
        "start": [
            { "type": "brand", "options": { "left_click": if opens_settings { "settings" } else { "none" } } },
            { "type": "separator" },
            { "type": "label", "options": { "text": "Field notes, Editor" } }
        ],
        "center": [{ "type": "datetime", "options": {} }],
        "end": [
            { "type": "cpu" }, { "type": "ram" }, { "type": "net" }, { "type": "vol" },
            { "type": "separator" }, { "type": "systray" }, { "type": "notifications" }
        ]
    })
}

fn tray_snapshot() -> serde_json::Value {
    let icons: Vec<serde_json::Value> = ["white", "black", "blue", "orange"]
        .iter()
        .map(|name| {
            serde_json::json!({ "id": format!("{name}:1"), "app": format!("{name}.exe"),
                "order_key": format!("{name}.exe:1"), "tooltip": name, "icon": icon(name) })
        })
        .collect();
    serde_json::json!({ "kind": "snapshot", "icons": icons,
        "pinned": ["white.exe", "black.exe", "blue.exe"] })
}

/// Five pinned applications (one focused, one with three windows, one closed), then one that is not
/// pinned.
fn dock_entries() -> Vec<crate::dock::Entry> {
    let names = ["blue", "orange", "green", "white", "black", "blue"];
    names
        .iter()
        .enumerate()
        .map(|(n, name)| crate::dock::Entry {
            contrast: Default::default(),
            key: format!("app-{n}"),
            label: format!("app-{n}"),
            icon: Some(icon(name)),
            windows: match n {
                2 => vec![3, 4, 5],
                4 => Vec::new(),
                _ => vec![n as i64 + 1],
            },
            focused: (n == 0).then_some(1),
            minimized: Vec::new(),
            pinned: n < 5,
            items: Vec::new(),
            kind: crate::dock::EntryKind::Application,
        })
        .collect()
}

/// The Dock of the captures: Start, the applications, a separator and the system menu. The module
/// buttons wear the items' tile like the applications beside them.
fn dock_surface() -> serde_json::Value {
    serde_json::json!({
        "center": [
            { "type": "start", "options": {} },
            { "type": "applications", "options": {} },
            { "type": "separator", "options": {} },
            { "type": "system_menu", "options": {} }
        ]
    })
}

/// One capture to take: where, the window's size, the ground, and the surface's style.
struct Shot {
    path: PathBuf,
    size: (f32, f32),
    ground: u32,
    bar: Option<Style>,
    dock: Option<Style>,
}

#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_the_bar_and_the_dock() {
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use std::time::{Duration, Instant};

    const BAR: (f32, f32) = (1_200., 36.);
    const DOCK: (f32, f32) = (900., 110.);
    let icons_dir = icons();
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        let bar = style(
            &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
            &values,
        );
        let dock = style(
            &[
                loof_style::dock::tokens(),
                loof_style::systray::drag(),
                loof_style::dock::app_response(),
                loof_style::dock::organic_motion(),
            ]
            .concat(),
            &values,
        );
        for (name, ground) in GROUNDS {
            let out = out_dir(theme);
            shots.push(Shot {
                path: out.join(format!("bar-{name}.png")),
                size: BAR,
                ground: *ground,
                bar: Some(bar.clone()),
                dock: None,
            });
            shots.push(Shot {
                path: out.join(format!("dock-{name}.png")),
                size: DOCK,
                ground: *ground,
                bar: None,
                dock: Some(dock.clone()),
            });
        }
    }
    let expected = shots.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        for shot in shots {
            let (commands, core) = std::sync::mpsc::channel();
            std::mem::forget(core);
            let icons_dir = icons_dir.clone();
            let Shot {
                path,
                size,
                ground,
                bar,
                dock,
            } = shot;
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let child: gpui::AnyView = if let Some(style) = bar {
                            cx.new(|cx| {
                                let mut bar = crate::bar::Bar::new(
                                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                    icons_dir,
                                    commands,
                                    false,
                                );
                                bar.set_style(&style, true);
                                bar.without_material();
                                bar.configure(&bar_surface(), true, cx);
                                let now = Instant::now();
                                let feed = [
                                    ("cpu", serde_json::json!({ "pct": 12 })),
                                    ("ram", serde_json::json!({ "pct": 48 })),
                                    (
                                        "net",
                                        serde_json::json!({ "down": 42_000, "up": 3_000, "online": true }),
                                    ),
                                    ("vol", serde_json::json!({ "pct": 64 })),
                                ];
                                for (topic, payload) in feed {
                                    bar.feed_at(topic, payload, now);
                                }
                                bar.event(loof_ipc::systray::TOPIC_SYSTRAY, tray_snapshot());
                                bar
                            })
                            .into()
                        } else {
                            let style = dock.expect("a Dock style");
                            cx.new(|cx| {
                                let mut dock = crate::dock::Dock::new(
                                    loof_ipc::SurfaceId::new_public("dock").expect("surface id"),
                                    icons_dir,
                                    commands,
                                    false,
                                    crate::dock::Options::default(),
                                );
                                dock.set_style(&style, true, cx);
                                dock.without_material();
                                dock.configure(&dock_surface(), true);
                                dock.sync(dock_entries());
                                dock
                            })
                            .into()
                        };
                        cx.new(|_| Ground {
                            color: ground,
                            child,
                        })
                    },
                )
                .expect("window");
            windows.push((handle, size, path));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, size, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, *size)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            for (handle, _, path) in &windows {
                match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                    Ok(()) => done.borrow_mut().push(path.clone()),
                    Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// The same two icons, a white one and a black one, each three times: `Auto`, `Inverted` and
/// `Original`.
fn contrast_entries() -> Vec<crate::dock::Entry> {
    use loof_ipc::dock::IconContrast::{Auto, Inverted, Original};
    ["white", "black"]
        .iter()
        .flat_map(|name| [Auto, Inverted, Original].map(|contrast| (*name, contrast)))
        .enumerate()
        .map(|(n, (name, contrast))| crate::dock::Entry {
            contrast,
            key: format!("app-{n}"),
            label: format!("{name} {contrast:?}"),
            icon: Some(icon(name)),
            windows: vec![n as i64 + 1],
            focused: None,
            minimized: Vec::new(),
            pinned: true,
            items: Vec::new(),
            kind: crate::dock::EntryKind::Application,
        })
        .collect()
}

/// A Dock whose six icons are one white and one black glyph, in `Auto`, `Inverted` and `Original`,
/// on a light ground and on a dark one, with the Theme's adaptive contrast on
/// (`contrast-on-<ground>.png`) and off (`contrast-off-<ground>.png`).
///
/// ```powershell
/// $env:LOOF_PROFILE = 'theme-captures'
/// $env:LOOF_THEME_CAPTURE_ONLY = 'daylight'; cargo test theme_captures_of_the_contrast_of_an_icon -- --ignored
/// ```
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_the_contrast_of_an_icon() {
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use std::time::Duration;

    const DOCK: (f32, f32) = (900., 110.);
    let icons_dir = icons();
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        for (switch, enabled) in [("on", "1"), ("off", "0")] {
            let mut values = values.clone();
            values.insert(
                "modules.applications.adaptive-icon-contrast.enabled".into(),
                enabled.into(),
            );
            let dock = style(
                &[
                    loof_style::dock::tokens(),
                    loof_style::systray::drag(),
                    loof_style::dock::app_response(),
                    loof_style::dock::organic_motion(),
                ]
                .concat(),
                &values,
            );
            for (name, ground) in GROUNDS {
                shots.push(Shot {
                    path: out_dir(theme).join(format!("contrast-{switch}-{name}.png")),
                    size: DOCK,
                    ground: *ground,
                    bar: None,
                    dock: Some(dock.clone()),
                });
            }
        }
    }
    let expected = shots.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        for shot in shots {
            let (commands, core) = std::sync::mpsc::channel();
            std::mem::forget(core);
            let icons_dir = icons_dir.clone();
            let Shot {
                path,
                size,
                ground,
                dock,
                ..
            } = shot;
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let style = dock.expect("a Dock style");
                        let child: gpui::AnyView = cx
                            .new(|cx| {
                                let mut dock = crate::dock::Dock::new(
                                    loof_ipc::SurfaceId::new_public("dock").expect("surface id"),
                                    icons_dir,
                                    commands,
                                    false,
                                    crate::dock::Options::default(),
                                );
                                dock.set_style(&style, true, cx);
                                dock.without_material();
                                dock.configure(&dock_surface(), true);
                                dock.sync(contrast_entries());
                                dock
                            })
                            .into();
                        cx.new(|_| Ground {
                            color: ground,
                            child,
                        })
                    },
                )
                .expect("window");
            windows.push((handle, size, path));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, size, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, *size)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            for (handle, _, path) in &windows {
                match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                    Ok(()) => done.borrow_mut().push(path.clone()),
                    Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// The menu of an icon of a Dock with its `Icon ›` submenu open: the three tiles with their
/// real previews, the choice marked (`icon-menu-pointer-<ground>.png`), and the same entered by a
/// key, its focus shown on the tile chosen (`icon-menu-keys-<ground>.png`). One Theme per run.
///
/// ```powershell
/// $env:LOOF_PROFILE = 'theme-captures'
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_icon_menu -- --ignored
/// ```
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_the_icon_menu() {
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use std::time::Duration;

    const WINDOW: (f32, f32) = (900., 440.);
    const DOCK_HEIGHT: f32 = 110.;
    let icons_dir = icons();
    let themes = themes();
    assert_eq!(
        themes.len(),
        1,
        "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
    );
    let (theme, values) = themes.into_iter().next().expect("a Theme");
    crate::popup_theme::set_style(&style(loof_style::popup::tokens(), &values));
    let dock_style = style(
        &[
            loof_style::dock::tokens(),
            loof_style::systray::drag(),
            loof_style::dock::app_response(),
            loof_style::dock::organic_motion(),
        ]
        .concat(),
        &values,
    );
    let mut shots = Vec::new();
    for (ground, color) in GROUNDS {
        for keys in [false, true] {
            let name = if keys { "keys" } else { "pointer" };
            shots.push((
                out_dir(theme).join(format!("icon-menu-{name}-{ground}.png")),
                *color,
                keys,
            ));
        }
    }
    let expected = shots.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
        let mut windows = Vec::new();
        for (path, ground, keys) in shots {
            let (icons_dir, dock_style) = (icons_dir.clone(), dock_style.clone());
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let (commands, core) = std::sync::mpsc::channel();
                        std::mem::forget(core);
                        // The white glyph is the application whose menu is open, drawn inverted.
                        let mut applications = contrast_entries();
                        applications.truncate(2);
                        applications[0].contrast = loof_ipc::dock::IconContrast::Inverted;
                        applications[0].label = "white".into();
                        let item = applications[0].clone();
                        let dock = cx.new(|cx| {
                            let mut dock = crate::dock::Dock::new(
                                loof_ipc::SurfaceId::new_public("dock").expect("surface id"),
                                icons_dir.clone(),
                                commands,
                                false,
                                crate::dock::Options::default(),
                            );
                            dock.set_style(&dock_style, true, cx);
                            dock.without_material();
                            dock.configure(&dock_surface(), true);
                            dock.sync(applications);
                            dock
                        });
                        let context = crate::dock::MenuContext {
                            allow_pin: true,
                            manage: Some("objects/docks/dock/modules".into()),
                            icon: Some(crate::dock::IconMenu {
                                icons: icons_dir,
                                ground: dock.read(cx).preview_ground(),
                            }),
                            ..Default::default()
                        };
                        let jumplist = serde_json::json!({ "tasks": [
                            { "label": "New window", "action_id": "window" }
                        ] });
                        let entries = crate::dock::menu_entries(&item, Some(&jumplist), &context);
                        cx.new(|cx| {
                            crate::popup::scene(
                                cx,
                                dock.into(),
                                DOCK_HEIGHT,
                                entries,
                                330.,
                                WINDOW,
                                keys,
                                ground,
                            )
                        })
                    },
                )
                .expect("window");
            windows.push((handle, path));
        }
        cx.spawn(async move |cx| {
            for _ in 0..3 {
                for (handle, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, WINDOW)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
            }
            for (handle, path) in &windows {
                match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                    Ok(()) => done.borrow_mut().push(path.clone()),
                    Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// Five pinned applications, the same icons twice: the first three are open, the last two have no
/// window.
fn idle_entries() -> Vec<crate::dock::Entry> {
    ["blue", "orange", "green", "orange", "green"]
        .iter()
        .enumerate()
        .map(|(n, name)| crate::dock::Entry {
            contrast: Default::default(),
            key: format!("app-{n}"),
            label: format!("app-{n}"),
            icon: Some(icon(name)),
            windows: if n < 3 {
                vec![n as i64 + 1]
            } else {
                Vec::new()
            },
            focused: (n == 0).then_some(1),
            minimized: Vec::new(),
            pinned: true,
            items: Vec::new(),
            kind: crate::dock::EntryKind::Application,
        })
        .collect()
}

/// The windows snapshot a Bar receives for [`idle_entries`]: the same five pins, three windows.
fn idle_windows() -> serde_json::Value {
    let entries = idle_entries();
    let windows: Vec<serde_json::Value> = entries
        .iter()
        .filter(|entry| !entry.windows.is_empty())
        .map(|entry| {
            serde_json::json!({ "id": entry.windows[0], "app_key": entry.key, "title": entry.label,
                "icon": entry.icon, "minimized": false, "maximized": false,
                "focused": entry.focused.is_some() })
        })
        .collect();
    let pinned: Vec<serde_json::Value> = entries
        .iter()
        .map(|entry| {
            serde_json::json!({ "app_key": entry.key, "label": entry.label, "icon": entry.icon })
        })
        .collect();
    serde_json::json!({ "kind": "snapshot", "windows": windows, "pinned": pinned })
}

/// A Bar and a Dock whose pinned applications without a window are faded to 0.4: the last
/// two icons of each are the same as the two before them, shut. `idle-bar-<ground>.png` and
/// `idle-dock-<ground>.png`; `idle-bar-lit-` and `idle-dock-lit-` have the last icon clicked to
/// launch (lit); the same Dock at the default opacity is `idle-dock-default-<ground>.png`.
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_idle_pinned_icons() {
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use std::time::Duration;

    const BAR: (f32, f32) = (700., 36.);
    const DOCK: (f32, f32) = (900., 110.);
    let icons_dir = icons();
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        let faded = |opacity: &str| {
            let mut values = values.clone();
            values.insert(
                "modules.applications.icons.idle-opacity".into(),
                opacity.into(),
            );
            values
        };
        let bar = style(
            &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
            &faded("0.4"),
        );
        let dock = |values: &BTreeMap<String, String>| {
            style(
                &[
                    loof_style::dock::tokens(),
                    loof_style::systray::drag(),
                    loof_style::dock::app_response(),
                    loof_style::dock::organic_motion(),
                ]
                .concat(),
                values,
            )
        };
        for (name, ground) in GROUNDS {
            let out = out_dir(theme);
            shots.push(Shot {
                path: out.join(format!("idle-bar-{name}.png")),
                size: BAR,
                ground: *ground,
                bar: Some(bar.clone()),
                dock: None,
            });
            shots.push(Shot {
                path: out.join(format!("idle-dock-{name}.png")),
                size: DOCK,
                ground: *ground,
                bar: None,
                dock: Some(dock(&faded("0.4"))),
            });
            // The fifth application was clicked to launch and has no window yet: it is lit.
            shots.push(Shot {
                path: out.join(format!("idle-bar-lit-{name}.png")),
                size: BAR,
                ground: *ground,
                bar: Some(bar.clone()),
                dock: None,
            });
            // The pointer over the fourth pin, which is faded: it keeps its fade and gets the chip.
            shots.push(Shot {
                path: out.join(format!("idle-bar-hover-{name}.png")),
                size: BAR,
                ground: *ground,
                bar: Some(bar.clone()),
                dock: None,
            });
            shots.push(Shot {
                path: out.join(format!("idle-dock-lit-{name}.png")),
                size: DOCK,
                ground: *ground,
                bar: None,
                dock: Some(dock(&faded("0.4"))),
            });
            shots.push(Shot {
                path: out.join(format!("idle-dock-default-{name}.png")),
                size: DOCK,
                ground: *ground,
                bar: None,
                dock: Some(dock(&values)),
            });
        }
    }
    let expected = shots.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        for shot in shots {
            let (commands, core) = std::sync::mpsc::channel();
            std::mem::forget(core);
            let icons_dir = icons_dir.clone();
            let Shot {
                path,
                size,
                ground,
                bar,
                dock,
            } = shot;
            let lit = path.to_string_lossy().contains("-lit-");
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let child: gpui::AnyView = if let Some(style) = bar {
                            cx.new(|cx| {
                                let mut bar = crate::bar::Bar::new(
                                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                    icons_dir,
                                    commands,
                                    false,
                                );
                                bar.set_style(&style, true);
                                bar.without_material();
                                bar.configure(
                                    &serde_json::json!({
                                        "edge": "top",
                                        "start": [
                                            { "type": "applications",
                                              "options": { "show": "pinned", "preview": false } }
                                        ],
                                    }),
                                    true,
                                    cx,
                                );
                                bar.event(loof_ipc::dock::TOPIC_WINDOWS, idle_windows());
                                if lit {
                                    bar.light("app-4", cx);
                                }
                                bar
                            })
                            .into()
                        } else {
                            let style = dock.expect("a Dock style");
                            cx.new(|cx| {
                                let mut dock = crate::dock::Dock::new(
                                    loof_ipc::SurfaceId::new_public("dock").expect("surface id"),
                                    icons_dir,
                                    commands,
                                    false,
                                    crate::dock::Options::default(),
                                );
                                dock.set_style(&style, true, cx);
                                dock.without_material();
                                dock.configure(&dock_surface(), true);
                                dock.sync(idle_entries());
                                if lit {
                                    dock.lit.light("app-4", std::time::Instant::now());
                                }
                                dock
                            })
                            .into()
                        };
                        cx.new(|_| Ground {
                            color: ground,
                            child,
                        })
                    },
                )
                .expect("window");
            windows.push((handle, size, path));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, size, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, *size)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            // The pointer is a `MouseMove` handed to the hidden window, never the real one.
            for (handle, _, path) in &windows {
                if !path.to_string_lossy().contains("-hover-") {
                    continue;
                }
                if let Ok(Some(pointer)) = handle.update(cx, |_, window, _| pointer_of(window)) {
                    point_at(pointer, 125., BAR.1 / 2.);
                }
                let _ = handle.update(cx, |_, window, _| window.refresh());
            }
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            for (handle, _, path) in &windows {
                match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                    Ok(()) => done.borrow_mut().push(path.clone()),
                    Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// The handle of a hidden window and its scale, to tell it where the pointer is with [`point_at`].
fn pointer_of(window: &gpui::Window) -> Option<(isize, f32)> {
    Some((crate::native::hwnd_of(window)?, window.scale_factor()))
}

/// Tells a hidden window its pointer is at (`x`, `y`) in logical pixels: the message the system
/// sends it, to its own handle, so no real pointer and no screen is involved. Outside the update of
/// the window, whose handler needs to lease it.
fn point_at((hwnd, scale): (isize, f32), x: f32, y: f32) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_MOUSEMOVE};
    let (x, y) = ((x * scale).round() as i32, (y * scale).round() as i32);
    // SAFETY: the window of this process, on its own thread; the position is a client coordinate.
    unsafe {
        SendMessageW(
            HWND(hwnd as *mut _),
            WM_MOUSEMOVE,
            Some(WPARAM(0)),
            Some(LPARAM(((y as isize) << 16) | (x as isize & 0xffff))),
        );
    }
}

/// The Bar at rest, then under the pointer on its brand (Gloofy) and on its clock: a module
/// that answers a click lights up with the same hover of the Theme, in the shape of its chip. The
/// pointer is a `MouseMove` handed to the hidden window, never the real one.
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_a_hovered_bar_module() {
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use std::time::{Duration, Instant};

    const BAR: (f32, f32) = (1_200., 36.);
    // On the brand, then on the clock in the middle of the band.
    const OVER: [(&str, f32); 2] = [("brand", 26.), ("clock", 600.)];
    let icons_dir = icons();
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        let bar = style(
            &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
            &values,
        );
        for (name, ground) in GROUNDS {
            shots.push((out_dir(theme), *name, *ground, bar.clone()));
        }
    }
    let expected = shots.len() * (1 + OVER.len());
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        for (out, name, ground, style) in shots {
            let (commands, core) = std::sync::mpsc::channel();
            std::mem::forget(core);
            let icons_dir = icons_dir.clone();
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let child: gpui::AnyView = cx
                            .new(|cx| {
                                let mut bar = crate::bar::Bar::new(
                                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                    icons_dir,
                                    commands,
                                    false,
                                );
                                bar.set_style(&style, true);
                                bar.without_material();
                                bar.configure(&bar_surface_of(true), true, cx);
                                bar.feed_at(
                                    "cpu",
                                    serde_json::json!({ "pct": 12 }),
                                    Instant::now(),
                                );
                                bar
                            })
                            .into();
                        cx.new(|_| Ground {
                            color: ground,
                            child,
                        })
                    },
                )
                .expect("window");
            windows.push((handle, out, name));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, _, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, BAR)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            let take = async |cx: &mut gpui::AsyncApp, file: String| {
                for (handle, out, name) in &windows {
                    let path = out.join(format!("bar-{name}-{file}.png"));
                    match loof_gpui_kit::capture::capture_to(*handle, cx, &path).await {
                        Ok(()) => done.borrow_mut().push(path),
                        Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                    }
                }
            };
            take(cx, "rest".into()).await;
            for (module, x) in OVER {
                for (handle, _, _) in &windows {
                    if let Ok(Some(pointer)) = handle.update(cx, |_, window, _| pointer_of(window))
                    {
                        point_at(pointer, x, BAR.1 / 2.);
                    }
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                take(cx, format!("hover-{module}")).await;
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// The Dock under the wave of the magnification, its pointer handed to the hidden window at
/// several places along the row: what an item with a background draws while it is magnified.
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_a_magnified_dock() {
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use std::time::Duration;

    const DOCK: (f32, f32) = (760., 170.);
    // Along the content of the row, from its left: over an icon, between two, and in fractions.
    const ALONG: [f32; 6] = [30., 47.3, 64.6, 81.9, 99.2, 116.5];
    let icons_dir = icons();
    let mut shots = Vec::new();
    for (theme, mut values) in themes() {
        // What the magnification Effect sets: the registry's scale is 1, no wave.
        values.insert("dock.motion.wave.scale".into(), "1.8".into());
        let dock = style(
            &[
                loof_style::dock::tokens(),
                loof_style::systray::drag(),
                loof_style::dock::app_response(),
                loof_style::dock::organic_motion(),
            ]
            .concat(),
            &values,
        );
        shots.push((out_dir(theme), GROUNDS[0].1, dock));
    }
    let expected = shots.len() * ALONG.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        let docks = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        for (out, ground, style) in shots {
            let (commands, core) = std::sync::mpsc::channel();
            std::mem::forget(core);
            let icons_dir = icons_dir.clone();
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let dock = cx.new(|cx| {
                            let mut dock = crate::dock::Dock::new(
                                loof_ipc::SurfaceId::new_public("dock").expect("surface id"),
                                icons_dir,
                                commands,
                                false,
                                crate::dock::Options::default(),
                            );
                            dock.set_style(&style, true, cx);
                            dock.without_material();
                            dock.sync(dock_entries());
                            dock
                        });
                        docks.borrow_mut().push(dock.clone());
                        cx.new(|_| Ground {
                            color: ground,
                            child: dock.into(),
                        })
                    },
                )
                .expect("window");
            windows.push((handle, out));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, DOCK)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            for x in ALONG {
                for ((handle, _), dock) in windows.iter().zip(docks.borrow().iter()) {
                    let _ = handle.update(cx, |_, window, cx| {
                        dock.update(cx, |dock, cx| dock.hover_row_at(x, cx));
                        window.refresh();
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                for (handle, out) in &windows {
                    let path = out.join(format!("dock-wave-{x}.png"));
                    match loof_gpui_kit::capture::capture_to(*handle, cx, &path).await {
                        Ok(()) => done.borrow_mut().push(path),
                        Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                    }
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// The Modules a Dock shares with the Bar, at the bottom and on a side edge, in the states
/// their tiles can take, on both grounds. `dock-modules-<case>-<ground>.png`.
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_the_shared_modules_on_a_dock() {
    use crate::args::Edge;
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use serde_json::{Value, json};
    use std::time::Duration;

    const ALONG: (f32, f32) = (980., 170.);
    const ACROSS: (f32, f32) = (170., 820.);
    let lyon = |display: &str| {
        json!({ "type": "weather",
            "options": { "latitude": "45.764", "longitude": "4.8357", "display": display } })
    };
    let volume = |leading: &str, display: &str| json!({ "type": "vol", "options": { "leading": leading, "value_display": display } });
    let surface = |modules: Vec<Value>| {
        let mut center = vec![json!({ "type": "applications", "options": {} })];
        center.extend(modules);
        json!({ "center": center })
    };
    let forecast = json!({
        "latitude": 45.764, "longitude": 4.8357, "state": "ready", "offline": false,
        "updated": "14:20",
        "now": { "temperature": 14.0, "feels_like": 12.0, "humidity": 72.0, "wind_speed": 3.9,
            "wind_from": 225.0, "icon": "partly", "condition": "Partly cloudy",
            "high": 16.0, "low": 7.0 }
    });
    let track = |playback: &str, cover: Option<String>| {
        json!({ "present": true, "rev": 1, "session": "spotify", "app": "Spotify",
            "title": "Song", "artist": "Band", "playback": playback, "cover": cover,
            "app_icon": icon("blue"), "can_play_pause": true, "can_previous": true,
            "can_next": true, "sessions": 1 })
    };
    let all = || {
        vec![
            json!({ "type": "brand", "options": {} }),
            volume("icon", "vertical_gauge"),
            json!({ "type": "media", "options": {} }),
            lyon("icon_temperature"),
            json!({ "type": "system_menu", "options": {} }),
        ]
    };
    let playing = track("playing", Some(icon("orange")));
    let cases: Vec<(&str, Edge, Value, Value, Value)> = vec![
        (
            "bottom",
            Edge::Bottom,
            surface(all()),
            json!({ "pct": 62, "muted": false }),
            playing.clone(),
        ),
        (
            "left",
            Edge::Left,
            surface(all()),
            json!({ "pct": 62, "muted": false }),
            playing.clone(),
        ),
        (
            "values",
            Edge::Bottom,
            surface(vec![
                volume("icon", "radial_gauge"),
                volume("icon", "percentage"),
                volume("label", "vertical_gauge"),
                lyon("temperature"),
                lyon("icon"),
            ]),
            json!({ "pct": 38, "muted": false }),
            playing,
        ),
        (
            "quiet",
            Edge::Bottom,
            surface(vec![
                json!({ "type": "brand", "options": { "motion": "still" } }),
                volume("icon", "vertical_gauge"),
                volume("icon", "radial_gauge"),
                json!({ "type": "media", "options": {} }),
                json!({ "type": "weather", "options": {} }),
            ]),
            json!({ "pct": 62, "muted": true }),
            track("paused", None),
        ),
    ];
    let icons_dir = icons();
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        let dock = style(
            &[
                loof_style::dock::tokens(),
                loof_style::systray::drag(),
                loof_style::dock::app_response(),
                loof_style::dock::organic_motion(),
            ]
            .concat(),
            &values,
        );
        for case in &cases {
            for ground in GROUNDS {
                shots.push((out_dir(theme), *ground, dock.clone(), case.clone()));
            }
        }
    }
    let expected = shots.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        for (out, (ground, color), style, (name, edge, surface, volume, media)) in shots {
            let (commands, core) = std::sync::mpsc::channel();
            std::mem::forget(core);
            let icons_dir = icons_dir.clone();
            let forecast = forecast.clone();
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let dock = cx.new(|cx| {
                            let mut dock = crate::dock::Dock::new(
                                loof_ipc::SurfaceId::new_public("dock").expect("surface id"),
                                icons_dir,
                                commands,
                                false,
                                crate::dock::Options {
                                    edge,
                                    ..Default::default()
                                },
                            );
                            dock.set_style(&style, true, cx);
                            dock.without_material();
                            dock.configure(&surface, true);
                            dock.sync(dock_entries()[..4].to_vec());
                            dock.module_event("vol", volume, cx);
                            dock.module_event("media", media, cx);
                            dock.module_event("weather", forecast, cx);
                            dock
                        });
                        cx.new(|_| Ground {
                            color,
                            child: dock.into(),
                        })
                    },
                )
                .expect("window");
            let size = if edge.lateral() { ACROSS } else { ALONG };
            windows.push((
                handle,
                size,
                out.join(format!("dock-modules-{name}-{ground}.png")),
            ));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, size, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, *size)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            for (handle, _, path) in &windows {
                match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                    Ok(()) => done.borrow_mut().push(path.clone()),
                    Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// Volume, Media, Weather and Date & time on a Bar and on a Dock, once per icon pack and once with
/// free icons: `icons-modules-<case>-<ground>.png`, the Bar above the Dock. `gloof`
/// has no icon before the clock; each pack puts its own clock there; `free` draws a free Phosphor
/// speaker on Lucide and a calendar-clock before the time.
///
/// ```powershell
/// $env:LOOF_PROFILE = 'captures-580'
/// cargo test theme_captures_of_the_packs_on_a_bar_and_a_dock -- --ignored
/// ```
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_the_packs_on_a_bar_and_a_dock() {
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, div, prelude::*, px,
    };
    use serde_json::json;
    use std::time::{Duration, Instant};

    const SIZE: (f32, f32) = (900., 36. + 150.);

    /// The Bar over the Dock, on a plain ground.
    struct Pair {
        color: u32,
        bar: gpui::AnyView,
        dock: gpui::AnyView,
    }

    impl gpui::Render for Pair {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
                .size_full()
                .bg(gpui::rgb(self.color))
                .flex()
                .flex_col()
                .child(div().h(px(36.)).child(self.bar.clone()))
                .child(div().flex_1().child(self.dock.clone()))
        }
    }

    let weather = json!({ "type": "weather",
        "options": { "latitude": "45.764", "longitude": "4.8357", "display": "icon_temperature" } });
    let forecast = json!({
        "latitude": 45.764, "longitude": 4.8357, "state": "ready", "offline": false,
        "updated": "14:20",
        "now": { "temperature": 14.0, "feels_like": 12.0, "humidity": 72.0, "wind_speed": 3.9,
            "wind_from": 225.0, "icon": "rain", "condition": "Rain", "high": 16.0, "low": 7.0 }
    });
    let track = json!({ "present": true, "rev": 1, "session": "spotify", "app": "Spotify",
        "title": "Song", "artist": "Band", "playback": "paused", "cover": null,
        "app_icon": icon("blue"), "can_play_pause": true, "can_previous": true,
        "can_next": true, "sessions": 1 });
    let modules = vec![
        json!({ "type": "vol", "options": {} }),
        json!({ "type": "media", "options": { "controls": "always" } }),
        weather.clone(),
        json!({ "type": "datetime", "options": {} }),
    ];
    let bar_surface = json!({ "edge": "top", "start": [], "center": [], "end": modules.clone() });
    let mut center = vec![json!({ "type": "applications", "options": {} })];
    center.extend(modules);
    let dock_surface = json!({ "center": center });
    let cases: [(&str, &[(&str, &str)]); 5] = [
        ("gloof", &[]),
        (
            "lucide",
            &[
                ("icons.pack", "lucide"),
                ("modules.datetime.icon", "lucide:clock"),
            ],
        ),
        (
            "fluent",
            &[
                ("icons.pack", "fluent"),
                ("modules.datetime.icon", "fluent:clock"),
            ],
        ),
        (
            "phosphor",
            &[
                ("icons.pack", "phosphor"),
                ("modules.datetime.icon", "phosphor:clock"),
            ],
        ),
        (
            "free",
            &[
                ("icons.pack", "lucide"),
                ("modules.vol.icon", "phosphor:speaker-simple-high"),
                ("modules.datetime.icon", "lucide:calendar-clock"),
            ],
        ),
    ];
    let icons_dir = icons();
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        for (case, declared) in cases {
            let mut values = values.clone();
            for (id, value) in declared {
                values.insert((*id).to_owned(), (*value).to_owned());
            }
            let bar = style(loof_style::bar::tokens(), &values);
            let dock = style(
                &[
                    loof_style::dock::tokens(),
                    loof_style::systray::drag(),
                    loof_style::dock::app_response(),
                    loof_style::dock::organic_motion(),
                ]
                .concat(),
                &values,
            );
            for (name, ground) in GROUNDS {
                shots.push((
                    out_dir(theme).join(format!("icons-modules-{case}-{name}.png")),
                    *ground,
                    bar.clone(),
                    dock.clone(),
                ));
            }
        }
    }
    let expected = shots.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        for (path, ground, bar_style, dock_style) in shots {
            let icons_dir = icons_dir.clone();
            let (bar_surface, dock_surface) = (bar_surface.clone(), dock_surface.clone());
            let (forecast, track) = (forecast.clone(), track.clone());
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let (commands, core) = std::sync::mpsc::channel();
                        std::mem::forget(core);
                        let bar_icons = icons_dir.clone();
                        let bar_commands = commands.clone();
                        let (bar_forecast, bar_track) = (forecast.clone(), track.clone());
                        let bar: gpui::AnyView = cx
                            .new(|cx| {
                                let mut bar = crate::bar::Bar::new(
                                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                    bar_icons,
                                    bar_commands,
                                    false,
                                );
                                bar.set_style(&bar_style, true);
                                bar.without_material();
                                bar.configure(&bar_surface, true, cx);
                                let now = Instant::now();
                                bar.feed_at("vol", json!({ "pct": 64 }), now);
                                bar.feed_at("media", bar_track, now);
                                bar.feed_at("weather", bar_forecast, now);
                                bar
                            })
                            .into();
                        let dock: gpui::AnyView = cx
                            .new(|cx| {
                                let mut dock = crate::dock::Dock::new(
                                    loof_ipc::SurfaceId::new_public("dock").expect("surface id"),
                                    icons_dir,
                                    commands,
                                    false,
                                    crate::dock::Options::default(),
                                );
                                dock.set_style(&dock_style, true, cx);
                                dock.without_material();
                                dock.configure(&dock_surface, true);
                                dock.sync(dock_entries()[..3].to_vec());
                                dock.module_event("vol", json!({ "pct": 64, "muted": false }), cx);
                                dock.module_event("media", track, cx);
                                dock.module_event("weather", forecast, cx);
                                dock
                            })
                            .into();
                        cx.new(|_| Pair {
                            color: ground,
                            bar,
                            dock,
                        })
                    },
                )
                .expect("window");
            windows.push((handle, path));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, SIZE)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            for (handle, path) in &windows {
                match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                    Ok(()) => done.borrow_mut().push(path.clone()),
                    Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// The Bar with the Network drawing one free Phosphor icon in every state (`modules.net.icon`)
/// next to the other modules on Foundations' Lucide: `icons-free-<ground>.png`.
///
/// ```powershell
/// $env:LOOF_PROFILE = 'theme-captures'
/// cargo test theme_captures_of_a_free_icon -- --ignored
/// ```
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_a_free_icon() {
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        let mut values = values.clone();
        values.insert("icons.pack".to_owned(), "lucide".to_owned());
        values.insert(
            "modules.net.icon".to_owned(),
            "phosphor:wifi-high".to_owned(),
        );
        let bar = style(loof_style::bar::tokens(), &values);
        for (name, ground) in GROUNDS {
            shots.push((
                out_dir(theme).join(format!("icons-free-{name}.png")),
                *ground,
                bar.clone(),
            ));
        }
    }
    capture_bars(shots);
}

/// The Bar's modules that draw a glyph (CPU, RAM, disk, network, volume, notifications with one
/// unread), once per icon pack: `icons-<pack>-<ground>.png`, the pack being set through the
/// foundation `icons.pack`, which these six modules inherit (Media and Weather: see the Bar and Dock capture).
///
/// ```powershell
/// $env:LOOF_PROFILE = 'theme-captures'
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_icon_packs -- --ignored
/// ```
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_the_icon_packs() {
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        for pack in loof_style::IconPack::ALL {
            let mut values = values.clone();
            values.insert("icons.pack".to_owned(), pack.key().to_owned());
            let bar = style(loof_style::bar::tokens(), &values);
            for (name, ground) in GROUNDS {
                shots.push((
                    out_dir(theme).join(format!("icons-{}-{name}.png", pack.key())),
                    *ground,
                    bar.clone(),
                ));
            }
        }
    }
    capture_bars(shots);
}

/// The Bar with Start, three modules and the System menu, under the styles: gloof by
/// default, Lucide, the buttons' own icons (`gloof:gloofy`, `lucide:power`), and Icon color on All
/// modules and on the System menu: `buttons-<case>-<ground>.png`.
///
/// ```powershell
/// $env:LOOF_PROFILE = 'm579-captures'
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_buttons -- --ignored
/// ```
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_the_buttons() {
    let cases: [(&str, &[(&str, &str)]); 5] = [
        ("default", &[]),
        ("lucide", &[("icons.pack", "lucide")]),
        (
            "own",
            &[
                ("icons.pack", "lucide"),
                ("modules.start.icon", "gloof:gloofy"),
                ("modules.system-menu.icon", "phosphor:power"),
            ],
        ),
        (
            "color",
            &[
                ("icons.pack", "phosphor"),
                ("modules.common.icon-color", "{palette.feedback.info}"),
            ],
        ),
        (
            "color-own",
            &[
                ("modules.common.icon-color", "{palette.text.strong}"),
                ("modules.system-menu.icon", "lucide:power"),
                ("modules.system-menu.icon-color", "{palette.feedback.ok}"),
                ("modules.start.icon", "gloof:windows"),
            ],
        ),
    ];
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        for (case, keys) in cases {
            let mut values = values.clone();
            for (key, value) in keys {
                values.insert((*key).to_owned(), (*value).to_owned());
            }
            let bar = style(loof_style::bar::tokens(), &values);
            for (name, ground) in GROUNDS {
                shots.push((
                    out_dir(theme).join(format!("buttons-{case}-{name}.png")),
                    *ground,
                    bar.clone(),
                ));
            }
        }
    }
    capture_bars_of(
        shots,
        serde_json::json!({
            "edge": "top",
            "start": [{ "type": "start" }],
            "center": [],
            "end": [
                { "type": "cpu" }, { "type": "net" }, { "type": "vol" },
                { "type": "system_menu" }
            ]
        }),
    );
}

/// The Bar with Media (its controls), Date & time (its icon) and the Systray (gloof's icon and an
/// application's, which Icon color leaves as they are), under `auto` and under Icon color on
/// All modules:
/// `icon-color-<case>-<ground>.png`.
///
/// ```powershell
/// $env:LOOF_PROFILE = 'beta10-icon-color'
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_icon_color_586_592 -- --ignored
/// ```
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_icon_color_586_592() {
    let cases: [(&str, &[(&str, &str)]); 3] = [
        ("auto", &[]),
        (
            "color",
            &[("modules.common.icon-color", "{palette.feedback.info}")],
        ),
        (
            "own",
            &[
                ("modules.common.icon-color", "{palette.feedback.ok}"),
                ("modules.media.icon-color", "{palette.feedback.danger}"),
                ("modules.datetime.icon-color", "auto"),
            ],
        ),
    ];
    let mut shots = Vec::new();
    for (theme, values) in themes() {
        for (case, keys) in cases {
            let mut values = values.clone();
            values.insert(
                "modules.datetime.icon".to_owned(),
                "lucide:clock".to_owned(),
            );
            for (key, value) in keys {
                values.insert((*key).to_owned(), (*value).to_owned());
            }
            let bar = style(
                &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
                &values,
            );
            for (name, ground) in GROUNDS {
                shots.push((
                    out_dir(theme).join(format!("icon-color-{case}-{name}.png")),
                    *ground,
                    bar.clone(),
                ));
            }
        }
    }
    capture_bars_of(
        shots,
        serde_json::json!({
            "edge": "top",
            "start": [],
            "center": [],
            "end": [
                { "type": "media", "options": { "controls": "always", "label": "none",
                    "leading": "none" } },
                { "type": "datetime" },
                { "type": "systray" }
            ]
        }),
    );
}

/// The Bar of the six modules that draw a glyph, one window per `(path, ground, style)`, captured
/// in process (the body of the icon captures below).
fn capture_bars(shots: Vec<(std::path::PathBuf, u32, loof_style::Style)>) {
    capture_bars_of(
        shots,
        serde_json::json!({
            "edge": "top",
            "start": [],
            "center": [],
            "end": [
                { "type": "cpu" }, { "type": "ram" },
                { "type": "disk" }, { "type": "net" },
                { "type": "vol" }, { "type": "notifications" }
            ]
        }),
    );
}

/// [`capture_bars`] with the Bar's own `layout`.
fn capture_bars_of(
    shots: Vec<(std::path::PathBuf, u32, loof_style::Style)>,
    layout: serde_json::Value,
) {
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use std::time::{Duration, Instant};

    const BAR: (f32, f32) = (480., 36.);
    let icons_dir = icons();
    let expected = shots.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        for (path, ground, style) in shots {
            let (commands, core) = std::sync::mpsc::channel();
            std::mem::forget(core);
            let icons_dir = icons_dir.clone();
            let layout = layout.clone();
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, cx| {
                        let child: gpui::AnyView = cx
                            .new(|cx| {
                                let mut bar = crate::bar::Bar::new(
                                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                    icons_dir,
                                    commands,
                                    false,
                                );
                                bar.set_style(&style, true);
                                bar.without_material();
                                bar.configure(&layout, true, cx);
                                let now = Instant::now();
                                for (topic, payload) in [
                                    ("cpu", serde_json::json!({ "pct": 12 })),
                                    ("ram", serde_json::json!({ "pct": 48 })),
                                    ("disk", serde_json::json!({ "pct": 71 })),
                                    (
                                        "net",
                                        serde_json::json!({ "down": 42_000, "up": 3_000, "online": true }),
                                    ),
                                    ("vol", serde_json::json!({ "pct": 64 })),
                                ] {
                                    bar.feed_at(topic, payload, now);
                                }
                                bar.feed_at(
                                    "media",
                                    serde_json::json!({
                                        "present": true, "rev": 1, "session": "spotify",
                                        "app": "Spotify", "title": "Slow Tide",
                                        "artist": "Harbour Lights", "playback": "playing",
                                        "cover": null, "app_icon": null,
                                        "can_play_pause": true, "can_previous": true,
                                        "can_next": false, "sessions": 1
                                    }),
                                    now,
                                );
                                // The notification area: gloof's own icon and an application's.
                                let tray = |id: &str, app: &str, system: bool, icon: &str| {
                                    serde_json::json!({
                                        "id": id, "app": app, "order_key": format!("{app}:1"),
                                        "system": system, "tooltip": app, "icon": icon
                                    })
                                };
                                bar.event(
                                    loof_ipc::systray::TOPIC_SYSTRAY,
                                    serde_json::json!({ "kind": "snapshot",
                                        "icons": [
                                            tray("1:1", "loof-core", true, &icon("orange")),
                                            tray("2:1", "other", false, &icon("blue")),
                                        ],
                                        "pinned": ["loof-core", "other"] }),
                                );
                                bar.event(
                                    loof_ipc::notifications::TOPIC_NOTIFICATIONS,
                                    serde_json::json!({ "kind": "snapshot", "access": "granted",
                                        "items": [{ "id": 3, "app": "teams", "launchable": true,
                                            "app_name": "Teams", "title": "Hello" }] }),
                                );
                                bar
                            })
                            .into();
                        cx.new(|_| Ground {
                            color: ground,
                            child,
                        })
                    },
                )
                .expect("window");
            windows.push((handle, path));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, BAR)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            for (handle, path) in &windows {
                match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                    Ok(()) => done.borrow_mut().push(path.clone()),
                    Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}

/// A sample of a popup's ink: the frame of `kind`, a title in its text color, a caption in its
/// muted text, a hovered row, a separator, and a switch that is on in its accent.
struct InkSample(crate::popup_theme::Kind);

impl gpui::Render for InkSample {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled, div, px};
        crate::popup_theme::draw_on(self.0);
        let theme = crate::popup_theme::current();
        let surface = *theme.surface(self.0);
        let color = crate::dock_theme::color;
        let faded = |ink: loof_style::Rgba, alpha: f32| {
            color(loof_style::Rgba::new(ink.r, ink.g, ink.b, ink.a * alpha))
        };
        let switch = div()
            .w(px(34.))
            .h(px(18.))
            .rounded(px(9.))
            .bg(color(theme.primary))
            .flex()
            .justify_end()
            .p(px(2.))
            .child(div().size(px(14.)).rounded(px(7.)).bg(gpui::white()));
        crate::popup::frame(self.0).p(px(12.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(format!("{:?}", self.0))
                        .child(switch),
                )
                .child(
                    div()
                        .text_color(color(theme.muted))
                        .child("Muted text of the popup"),
                )
                .child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme.radius))
                        .bg(crate::popup::item_hover(surface.item))
                        .child("A hovered row"),
                )
                .child(div().h(px(1.)).bg(faded(theme.text, 0.1)))
                .child(div().text_color(color(theme.primary)).child("Accent link")),
        )
    }
}

/// The ink of the three popup surfaces under a shipped Theme, each on the dark ground:
/// `popup-ink-<surface>.png`. `LOOF_THEME_CAPTURE_VALUES` gives the popups an ink of their own.
#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
fn theme_captures_of_the_popup_ink() {
    use crate::popup_theme::Kind;
    use gpui::{
        AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, px,
    };
    use std::time::Duration;

    const SIZE: (f32, f32) = (260., 170.);
    let themes = themes();
    assert_eq!(
        themes.len(),
        1,
        "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
    );
    let (theme, values) = themes.into_iter().next().expect("a Theme");
    crate::popup_theme::set_style(&style(loof_style::popup::tokens(), &values));
    let dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
        .join("captures-theme")
        .join(theme);
    std::fs::create_dir_all(&dir).expect("output folder");
    let kinds = [Kind::Flyout, Kind::Panel, Kind::Overlay];
    let expected = kinds.len();
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = written.clone();
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let mut windows = Vec::new();
        for kind in kinds {
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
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
                        let child = cx.new(|_| InkSample(kind)).into();
                        cx.new(|_| Ground {
                            color: GROUNDS[1].1,
                            child,
                        })
                    },
                )
                .expect("window");
            let name = format!("{kind:?}").to_lowercase();
            windows.push((handle, dir.join(format!("popup-ink-{name}.png"))));
        }
        cx.spawn(async move |cx| {
            for _ in 0..2 {
                for (handle, _) in &windows {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, SIZE)
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            for (handle, path) in &windows {
                match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                    Ok(()) => done.borrow_mut().push(path.clone()),
                    Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for path in written.borrow().iter() {
        eprintln!("[capture] {}", path.display());
    }
    assert_eq!(written.borrow().len(), expected, "a capture failed");
}
