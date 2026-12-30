//! Overview: map of screens and placed objects, summaries of the composition, the Effects and
//! the pending changes.

use loof_settings_model::nav::ObjectKind;
use loof_settings_model::overview::{Edge, MonitorInfo};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

fn registry_json() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("readable fixture"))
        .expect("fixture JSON")
}

fn config() -> Value {
    json!({
        "version": 9,
        "hide_taskbar": true,
        "defaults": {
            "bar": { "thickness": 44 },
            "dock": { "thickness": 60 },
            "modules": { "clock": { "format": "HH:mm" } }
        },
        "surface": [
            { "type": "bar", "name": "top", "edge": "top", "start": ["clock"], "center": [], "end": [] },
            { "type": "dock", "name": "main-dock", "edge": "bottom", "start": [], "center": [], "end": [] }
        ]
    })
}

fn appearance() -> Value {
    json!({
        "available": true,
        "revision": "sha256:theme-active",
        "values": { "palette.primary.500": "#b853ca" },
        "library": {
            "active_theme": "gloof",
            "active_layers": ["wide-dock"],
            "themes": [
                { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "rev-gloof",
                  "values": { "palette.primary.500": "#b853ca", "shape.radius": "8px" }, "undeletable": true, "provenance": { "source": "bundled" } },
                { "id": "violet", "name": "Violet", "kind": "base", "revision": "rev-violet",
                  "values": { "palette.primary.500": "#6633cc" }, "description": "A violet Theme" },
                { "id": "wide-dock", "name": "Wide dock", "kind": "layer", "revision": "rev-layer",
                  "values": { "dock.frame.margin.top": "20px" } }
            ],
            "stack": [
                { "kind": "base", "id": "gloof", "name": "Gloof",
                  "values": { "palette.primary.500": "#b853ca", "shape.radius": "8px" } },
                { "kind": "layer", "id": "wide-dock", "name": "Wide dock",
                  "values": { "dock.frame.margin.top": "20px" } }
            ],
            "composed_values": { "palette.primary.500": "#b853ca" }
        }
    })
}

fn effects() -> Value {
    json!({
        "available": true,
        "revision": "sha256:effects-before",
        "effects": [{ "id": "glow", "name": "Glow", "version": "1.0.0" }],
        "assignments": [{ "effect": "glow", "enabled": true, "scope": { "kind": "all_docks" } }],
        "surfaces": [{ "id": "dock-main", "kind": "dock" }]
    })
}

fn snapshot() -> Snapshot {
    Snapshot {
        revision: "sha256:config-old".to_owned(),
        config: config(),
        registry: registry_json(),
        appearance: appearance(),
        effects: effects(),
    }
}

fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model.adopt_snapshot(&snapshot()).expect("valid snapshot");
    model
}

fn two_screens() -> Vec<MonitorInfo> {
    MonitorInfo::from_snapshot(&json!([
        { "target": "primary", "label": "Primary display", "primary": true },
        { "target": "edid-1", "label": "LG", "primary": true,
          "bounds": { "x": 0, "y": 0, "width": 2560, "height": 1440 } },
        { "target": "edid-2", "label": "DELL", "primary": false,
          "bounds": { "x": 2560, "y": 360, "width": 1920, "height": 1080 } }
    ]))
}

#[test]
fn the_map_places_every_instance_on_its_screen_and_edge() {
    let mut model = model();
    model.config_mut().edit(|draft| {
        draft["surface"].as_array_mut().unwrap().push(json!(
            { "type": "dock", "name": "side", "edge": "left", "monitor": "edid-2" }
        ));
    });
    let map = model.screen_map(&two_screens());
    assert_eq!(map.monitors.len(), 2);
    assert_eq!(map.monitors[0].number, 1);
    assert!(map.monitors[0].primary);
    // 4480 x 1440 virtual desktop.
    assert!((map.aspect - 4480. / 1440.).abs() < 1e-4, "{}", map.aspect);
    let top = map.objects.iter().find(|o| o.name == "top").unwrap();
    assert_eq!(
        (top.kind, top.monitor, top.edge),
        (ObjectKind::StatusBar, 0, Edge::Top)
    );
    let main = map.objects.iter().find(|o| o.name == "main-dock").unwrap();
    assert_eq!((main.monitor, main.edge), (0, Edge::Bottom));
    let side = map.objects.iter().find(|o| o.name == "side").unwrap();
    assert_eq!((side.monitor, side.edge), (1, Edge::Left));
    // An object stays within its screen's rectangle, and the Dock does not cover its bar.
    for object in &map.objects {
        let screen = map.monitors[object.monitor].rect;
        assert!(object.rect.x >= screen.x - 1e-4, "{}", object.name);
        assert!(object.rect.y >= screen.y - 1e-4, "{}", object.name);
        assert!(object.rect.x + object.rect.width <= screen.x + screen.width + 1e-4);
        assert!(object.rect.y + object.rect.height <= screen.y + screen.height + 1e-4);
    }
    assert!(
        side.rect.height > side.rect.width,
        "a Dock on the left is vertical"
    );
}

#[test]
fn a_new_instance_is_a_draft_on_the_map_and_an_unplugged_screen_sets_it_apart() {
    let mut model = model();
    assert!(
        model
            .screen_map(&two_screens())
            .objects
            .iter()
            .all(|o| !o.draft)
    );
    let before = model
        .screen_map(&two_screens())
        .objects
        .iter()
        .find(|o| o.name == "main-dock")
        .unwrap()
        .rect;
    model.config_mut().edit(|draft| {
        draft["surface"].as_array_mut().unwrap().push(json!(
            { "type": "dock", "name": "ghost", "monitor": "unplugged" }
        ));
    });
    let map = model.screen_map(&two_screens());
    // Not on the primary screen: set apart, still named and a draft.
    assert!(map.objects.iter().all(|o| o.name != "ghost"));
    assert_eq!(map.objects.len(), 2);
    let [ghost] = map.offscreen.as_slice() else {
        panic!("one object is off screen: {:?}", map.offscreen);
    };
    assert_eq!(
        (ghost.name.as_str(), ghost.kind),
        ("ghost", ObjectKind::Dock)
    );
    assert!(ghost.draft);
    // It does not take a place on the primary screen's stack.
    let main = map.objects.iter().find(|o| o.name == "main-dock").unwrap();
    assert_eq!(main.rect, before);
    // Without a known screen, the map keeps a 16:9 primary screen.
    let map = model.screen_map(&[]);
    assert_eq!(map.monitors.len(), 1);
    assert!((map.aspect - 16. / 9.).abs() < 1e-4);
}

/// An object in standby leaves the stacks of the map for a group of its own, under the map,
/// not the one of the missing displays; the choice wins over a missing display.
#[test]
fn an_object_in_standby_is_set_apart_in_its_own_group() {
    let mut model = model();
    let before = model
        .screen_map(&two_screens())
        .objects
        .iter()
        .find(|o| o.name == "top")
        .unwrap()
        .rect;
    assert!(model.set_instance_standby(ObjectKind::Dock, "main-dock", true, &[]));
    model.config_mut().edit(|draft| {
        draft["surface"].as_array_mut().unwrap().push(json!(
            { "type": "bar", "name": "away", "monitor": "unplugged", "enabled": false }
        ));
    });
    let map = model.screen_map(&two_screens());
    let names = |objects: &[loof_settings_model::overview::MapObject]| {
        objects.iter().map(|o| o.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(names(&map.objects), ["top"]);
    assert!(map.offscreen.is_empty(), "{:?}", map.offscreen);
    assert_eq!(names(&map.standby), ["away", "main-dock"]);
    let dock = map.standby.iter().find(|o| o.name == "main-dock").unwrap();
    assert_eq!(dock.kind, ObjectKind::Dock);
    assert!(dock.draft, "the standby is a pending change");
    // The Status bar keeps its place: nothing is stacked for the object in standby.
    assert_eq!(map.objects[0].rect, before);

    assert!(model.set_instance_standby(ObjectKind::Dock, "main-dock", false, &[]));
    let map = model.screen_map(&two_screens());
    assert_eq!(names(&map.standby), ["away"]);
    assert!(map.objects.iter().any(|o| o.name == "main-dock"));
}

#[test]
fn the_summary_names_the_composition_the_effects_and_the_pending_changes() {
    let mut model = model();
    let summary = model.overview_summary();
    assert_eq!(
        summary.theme.base.as_ref().map(|b| b.name.as_str()),
        Some("Gloof")
    );
    assert!(
        summary
            .theme
            .base
            .as_ref()
            .unwrap()
            .detail
            .starts_with("Theme")
    );
    assert_eq!(summary.theme.layers, ["Wide dock"]);
    assert_eq!(summary.theme.swatch[0], "#b853ca");
    assert_eq!(summary.effects.lines.len(), 1);
    assert_eq!(summary.effects.enabled(), 1);
    assert_eq!(summary.total(), 0);
    // A configuration change and an Effect toggle.
    model
        .config_mut()
        .edit(|draft| draft["hide_taskbar"] = json!(false));
    model
        .effects_mut()
        .edit(|content| content.assignments[0]["enabled"] = json!(false));
    let summary = model.overview_summary();
    assert_eq!(summary.total(), 2);
    assert_eq!(summary.effects.unsaved, 1);
    assert!(summary.effects.lines[0].changed && !summary.effects.lines[0].enabled);
    assert_eq!(summary.theme.unsaved, 0);
}

fn overlaps(
    a: &loof_settings_model::overview::Rect,
    b: &loof_settings_model::overview::Rect,
) -> bool {
    let eps = 1e-4;
    a.x < b.x + b.width - eps
        && b.x < a.x + a.width - eps
        && a.y < b.y + b.height - eps
        && b.y < a.y + a.height - eps
}

#[test]
fn objects_sharing_an_edge_stack_without_overlapping() {
    let mut model = model();
    model.config_mut().edit(|draft| {
        let surfaces = draft["surface"].as_array_mut().unwrap();
        surfaces.clear();
        for (kind, name, edge, monitor) in [
            ("bar", "bar-a", "top", "primary"),
            ("bar", "bar-b", "top", "primary"),
            ("dock", "dock-a", "bottom", "primary"),
            ("dock", "dock-b", "bottom", "primary"),
            ("dock", "dock-c", "bottom", "primary"),
            ("dock", "left-a", "left", "primary"),
            ("dock", "left-b", "left", "primary"),
            ("dock", "right-a", "right", "primary"),
            ("bar", "bar-bottom", "bottom", "primary"),
            ("dock", "far-a", "bottom", "edid-2"),
            ("dock", "far-b", "bottom", "edid-2"),
        ] {
            surfaces.push(json!({ "type": kind, "name": name, "edge": edge, "monitor": monitor }));
        }
    });
    let map = model.screen_map(&two_screens());
    assert_eq!(map.objects.len(), 11);
    for (index, first) in map.objects.iter().enumerate() {
        for second in &map.objects[index + 1..] {
            if first.monitor != second.monitor {
                continue;
            }
            // Two Docks on perpendicular edges cross at the corners on a screen that is too small:
            // only objects on the same edge must stay separate.
            if first.edge == second.edge {
                assert!(
                    !overlaps(&first.rect, &second.rect),
                    "{} and {} overlap on {:?}: {:?} / {:?}",
                    first.name,
                    second.name,
                    first.edge,
                    first.rect,
                    second.rect
                );
            }
        }
    }
}

#[test]
fn a_tall_stack_is_compressed_to_stay_inside_its_screen_and_apart() {
    let mut model = model();
    model.config_mut().edit(|draft| {
        let surfaces = draft["surface"].as_array_mut().unwrap();
        surfaces.clear();
        for index in 0..8 {
            surfaces.push(json!({
                "type": if index % 2 == 0 { "dock" } else { "bar" },
                "name": format!("stacked-{index}"), "edge": "bottom", "monitor": "edid-2"
            }));
        }
    });
    let map = model.screen_map(&two_screens());
    let screen = map.monitors[1].rect;
    assert_eq!(map.objects.len(), 8);
    for (index, object) in map.objects.iter().enumerate() {
        assert!(object.rect.y >= screen.y - 1e-4, "{}", object.name);
        assert!(
            object.rect.y + object.rect.height <= screen.y + screen.height + 1e-4,
            "{} leaves its screen",
            object.name
        );
        for other in &map.objects[index + 1..] {
            assert!(
                !overlaps(&object.rect, &other.rect),
                "{} and {} overlap",
                object.name,
                other.name
            );
        }
    }
    // The stack takes no more than half the screen's height.
    let highest = map
        .objects
        .iter()
        .map(|object| object.rect.y)
        .fold(f32::MAX, f32::min);
    assert!(
        highest >= screen.y + screen.height * 0.5 - 1e-3,
        "{highest}"
    );
}

/// A lateral Dock stops at the bands reserved at the top and bottom of its display, and
/// centres itself in what is left.
#[test]
fn a_lateral_dock_stops_at_the_reserved_bands_of_its_display() {
    let mut model = model();
    model.config_mut().edit(|draft| {
        let surfaces = draft["surface"].as_array_mut().unwrap();
        surfaces[1]["reserves_space"] = json!(true);
        surfaces.push(json!({ "type": "dock", "name": "side", "edge": "right" }));
    });
    let map = model.screen_map(&two_screens());
    let object = |name: &str| map.objects.iter().find(|o| o.name == name).unwrap();
    let (bar, low, side) = (object("top"), object("main-dock"), object("side"));
    assert!(bar.reserves && low.reserves && !side.reserves);
    let free = (bar.rect.y + bar.rect.height, low.rect.y);
    assert!(side.rect.y > free.0 && side.rect.y + side.rect.height < free.1);
    let centre = side.rect.y + side.rect.height / 2.;
    assert!((centre - (free.0 + free.1) / 2.).abs() < 1e-4, "{side:?}");
    // Against the right edge of its display, taller than wide once drawn.
    let screen = map.monitors[0].rect;
    assert!(side.rect.x + side.rect.width <= screen.x + screen.width + 1e-4);
    assert!(
        side.rect.height * 1. > side.rect.width * map.aspect,
        "{side:?}"
    );

    // A floating Dock reserves nothing: the lateral one centres on the display below the bar.
    model.config_mut().edit(|draft| {
        draft["surface"][1]["reserves_space"] = json!(false);
    });
    let map = model.screen_map(&two_screens());
    let object = |name: &str| map.objects.iter().find(|o| o.name == name).unwrap();
    let (bar, side) = (object("top"), object("side"));
    let screen = map.monitors[0].rect;
    let free = (bar.rect.y + bar.rect.height, screen.y + screen.height);
    let centre = side.rect.y + side.rect.height / 2.;
    assert!((centre - (free.0 + free.1) / 2.).abs() < 1e-4, "{side:?}");
}

/// Home counts the Module types the Status bars and the Docks place, a type placed twice once, and
/// nothing outside a bar or a Dock.
#[test]
fn the_summary_counts_the_modules_the_bars_and_the_docks_use() {
    let mut model = model();
    // The fixture places `clock` once.
    assert_eq!(model.overview_summary().modules_used, 1);
    model.config_mut().edit(|draft| {
        draft["surface"] = json!([
            { "type": "bar", "name": "top", "start": ["clock", { "type": "battery" }],
              "center": ["clock"], "end": ["volume"] },
            { "type": "dock", "name": "main-dock", "start": ["clock"], "center": ["tray"], "end": [] },
            { "type": "launcher", "name": "other", "start": ["not-counted"] }
        ]);
    });
    assert_eq!(model.overview_summary().modules_used, 4);
    model
        .config_mut()
        .edit(|draft| draft["surface"] = json!([]));
    assert_eq!(model.overview_summary().modules_used, 0);
}
