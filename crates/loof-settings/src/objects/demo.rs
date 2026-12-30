//! The demonstration data of the Objects, for the captures and the self-tests without a core
//! (`LOOF_SETTINGS_GPUI_OFFLINE=1`): a snapshot richer than that of `offline` (Modules in the
//! areas, Effects and their assignments, an active Theme layer, screens), and the
//! "Manage applications" dialog with eight pinned items. Carve's scenarios start from it
//! (`carve/options/demo.rs`). Never active without
//! the variable.

use std::sync::Arc;

use gpui::{Context, Image, ImageFormat};
use loof_gpui_kit::app_picker::AppEntry;
use serde_json::{Value, json};

use super::manage::{ManageDemo, Pin, PinKind};
use super::manage_plan::Place;
use crate::app::Shell;
use crate::client::{Notice, Snapshot};

fn demo_config() -> Value {
    json!({
        "hide_taskbar": false,
        "fullscreen_saving": "economy",
        "defaults": {
            "bar": { "reserved": 44 },
            "dock": { "edge": "bottom", "thickness": 110, "auto_hide": true },
            "modules": { "applications": { "windows": "this_monitor" } }
        },
        "surface": [
            { "type": "bar", "name": "top", "edge": "top",
              "start": ["start", { "type": "active_window" }],
              "center": [],
              "end": ["cpu", "ram", { "type": "datetime" }] },
            { "type": "dock", "name": "main-dock", "thickness": 96,
              "start": ["start"],
              "center": ["applications", "separator", "systray"],
              "end": [{ "type": "system_menu", "design": "power" }] },
            { "type": "dock", "name": "side-dock", "edge": "top" }
        ]
    })
}

fn demo_effects() -> Value {
    json!({
        "available": true,
        "revision": "offline-demo",
        "effects": [
            { "id": "dock-organic-motion", "name": "Dock organic motion",
              "description": "Enlarges icons near the pointer and gives them a soft, physical feel while you drag them.",
              "targets": ["dock"] },
            { "id": "dock-app-response", "name": "Dock app response",
              "description": "Answers an app that starts, closes, needs you or takes the focus.", "targets": ["dock"] },
            { "id": "bar-clock-fade", "name": "Clock fade",
              "description": "Fades the clock on change.", "targets": ["bar"] }
        ],
        "assignments": [
            { "effect": "dock-organic-motion", "enabled": true, "scope": { "kind": "all_docks" },
              "parameters": {}, "overrides": {} },
            { "effect": "dock-app-response", "enabled": true, "scope": { "kind": "all_docks" },
              "parameters": {}, "overrides": {} }
        ],
        "surfaces": [
            { "id": "top", "kind": "bar" },
            { "id": "main-dock", "kind": "dock" },
            { "id": "side-dock", "kind": "dock" }
        ]
    })
}

fn demo_monitors() -> Value {
    json!([
        { "target": "primary", "label": "Primary display", "primary": true, "connected": true },
        { "target": "mon-2", "label": "DELL U2720Q · \\\\.\\DISPLAY2", "connected": true }
    ])
}

/// Applications of the "Manage applications" scenarios: invented names, enough of them to scroll.
/// The captures' profile has no icon cache: `demo_icon` stands in for the icons.
const DEMO_APPLICATIONS: [&str; 18] = [
    "Atlas Notes",
    "Brightline Mail",
    "Cinder Terminal",
    "Delta Paint",
    "Ember Player",
    "Fathom Browser",
    "Garnet Calculator",
    "Harbor Files",
    "Inkwell Editor",
    "Juniper Calendar",
    "Kestrel Camera",
    "Lumen Photos",
    "Meridian Maps",
    "Nimbus Sync",
    "Orchard Music",
    "Pebble Clock",
    "Quarry Archive",
    "Rookery Chat",
];

/// A stand-in for the icon of the application `seed`: a rounded square of a colour of its own,
/// with a lighter disc.
fn demo_icon(seed: usize) -> Arc<Image> {
    const COLORS: [[u8; 3]; 8] = [
        [86, 128, 214],
        [214, 112, 86],
        [96, 176, 124],
        [176, 110, 200],
        [220, 170, 70],
        [70, 170, 190],
        [200, 90, 130],
        [120, 130, 150],
    ];
    const SIDE: usize = 48;
    let [r, g, b] = COLORS[seed % COLORS.len()];
    let radius = SIDE as f32 * 0.22;
    let centre = (SIDE as f32 - 1.) / 2.;
    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (dx, dy) = (x as f32 - centre, y as f32 - centre);
            // Distance to the rounded square: corners are circles of `radius`.
            let (qx, qy) = (
                (dx.abs() - (centre - radius)).max(0.),
                (dy.abs() - (centre - radius)).max(0.),
            );
            let inside = (qx * qx + qy * qy).sqrt() <= radius;
            let disc = (dx * dx + dy * dy).sqrt() <= SIDE as f32 * 0.2;
            let pixel = match (inside, disc) {
                (false, _) => [0, 0, 0, 0],
                (true, true) => [
                    r.saturating_add(70),
                    g.saturating_add(70),
                    b.saturating_add(70),
                    255,
                ],
                (true, false) => [r, g, b, 255],
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    let png = loof_gpui_kit::png::encode_rgba(SIDE as u32, SIDE as u32, &rgba);
    Arc::new(Image::from_bytes(ImageFormat::Png, png))
}

/// The "Manage applications" dialog of a Dock with eight pinned items, two of them groups, one open,
/// a folder and a document, and the installed applications below. With `dragging`, an item is held over the middle of an
/// application.
pub(crate) fn manage_demo(dragging: bool) -> ManageDemo {
    let app = |index: usize| {
        Pin::app(
            &format!("pin-{index}"),
            DEMO_APPLICATIONS[index],
            Some(demo_icon(index)),
        )
    };
    let tree = vec![
        app(5),
        app(2),
        Pin::group("work", "Work", vec![app(0), app(1), app(9)]),
        app(8),
        Pin::group(
            "media",
            "Media",
            vec![app(4), app(14), app(11), app(15), app(7)],
        ),
        app(3),
        // A folder and a document pinned from a path: no icon yet, so their glyph shows.
        Pin::path("pin-folder", "Projects", PinKind::Folder, None),
        Pin::path("pin-file", "Budget.xlsx", PinKind::File, None),
    ];
    let applications: Vec<AppEntry> = DEMO_APPLICATIONS
        .iter()
        .enumerate()
        .map(|(index, label)| AppEntry {
            id: format!("demo-{index}").into(),
            label: (*label).into(),
        })
        .collect();
    ManageDemo {
        surface: "main-dock".to_owned(),
        tree,
        unfolded: Some("work".to_owned()),
        held: [5, 2, 0, 1, 9, 8, 4, 14, 11, 15, 7, 3]
            .iter()
            .map(|index| format!("demo-{index}"))
            .collect(),
        icons: (0..12)
            .map(|index| (format!("demo-{index}").into(), Some(demo_icon(index))))
            .collect(),
        applications,
        hint: dragging.then(|| ("pin-8".to_owned(), Place::Onto)),
    }
}

/// Loads the demonstration snapshot of the Objects (Modules in the areas, Effects and their
/// assignments, an active Theme layer, two screens), the one Carve's scenarios start from. No page
/// opens: the pages are gone, the caller selects what to show.
pub(crate) fn load_snapshot(shell: &mut Shell, cx: &mut Context<Shell>) {
    let mut snapshot: Snapshot = crate::offline::demo_snapshot();
    snapshot.config = demo_config();
    snapshot.effects = demo_effects();
    snapshot.monitors = demo_monitors();
    snapshot.appearance["library"]["active_layers"] = json!(["wide-dock"]);
    shell.apply_notice(Notice::Snapshot(Box::new(snapshot)), cx);
}
