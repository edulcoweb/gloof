//! The Look face's funnel inspector on the real registry and the Daylight v2 Theme:
//! parts, states, the short lists, the phrase, the layer band, the Effects footer.
//!
//! The sentences are those of the design:
//! steps 1.3, 2.6, 2.8, 2.9, 4.2, 4.3 and
//! 5.2, and 6.2 for the chip of a module that is not on the desktop.

use loof_settings_model::carve::{Level, Object, Reach, Selection};
use loof_settings_model::drafts::EffectsContent;
use loof_settings_model::effects::{Assignment, Catalog};
use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::layer_mode::Host;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::Zone;
use loof_settings_model::theme_editor::look::{
    BrokenLink, Chips, Funnel, FunnelView, IN_A_STATUS_BAR, MAX_ROWS, STATUS_BAR_ONLY,
    effects_footer, level_key, why_of,
};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: ObjectKind = ObjectKind::Dock;
const BAR: ObjectKind = ObjectKind::StatusBar;
/// `Hover color` on `Items`, which Daylight does not set: the registry's `Body text at 8%`.
const HOVER_READING: &str = "Body text at 8 %";

fn daylight() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        // Daylight as shipped at first: these scenarios were written against its values.
        "/tests/fixtures/daylight-2026-11-17.json"
    );
    let text = std::fs::read_to_string(path).expect("the Daylight fixture");
    serde_json::from_str::<Value>(&text).expect("Daylight JSON")["values"].clone()
}

/// `Frosted dock`, spec 4.1: its own glass and border on top of the copy.
fn frosted_dock() -> Value {
    json!({
        "dock.background.color": "color-mix(in srgb, {palette.plane.surface} 35%, transparent)",
        "dock.frame.border.color": "color-mix(in srgb, {palette.primary.500} 45%, transparent)",
        "dock.background.grain.opacity": "0.14"
    })
}

fn effects() -> Value {
    json!({
        "effects": [
            { "id": "gloof-dock-app-response", "name": "Dock app response", "version": "1",
              "targets": ["dock"] },
            { "id": "gloof-surface-motion", "name": "Popup motion", "version": "1",
              "targets": ["surfaces"] }
        ],
        "assignments": [
            { "effect": "gloof-dock-app-response", "enabled": true,
              "scope": { "kind": "all_docks" } },
            { "effect": "gloof-surface-motion", "enabled": true,
              "scope": { "kind": "presentations", "kinds": ["flyout", "panel", "overlay"] } }
        ],
        "surfaces": [{ "id": "main", "kind": "dock" }]
    })
}

/// Daylight (protected), `Daylight copy` (a silent copy, active) and `Frosted dock` (a layer).
fn model(layer_active: bool, edited: &str) -> SettingsModel {
    model_in(json!({}), layer_active, edited)
}

/// [`model`] on a desktop described by `config`.
fn model_in(config: Value, layer_active: bool, edited: &str) -> SettingsModel {
    model_over(config, layer_active, edited, &json!({}))
}

/// [`model_in`] with the Theme values of `over` written on top of Daylight.
fn model_over(config: Value, layer_active: bool, edited: &str, over: &Value) -> SettingsModel {
    let mut values = daylight();
    for (key, value) in over.as_object().expect("an object") {
        values[key] = value.clone();
    }
    let layers: Vec<&str> = if layer_active {
        vec!["frosted-dock"]
    } else {
        vec![]
    };
    let appearance = json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "daylight-copy",
            "active_layers": layers,
            "themes": [
                { "id": "daylight", "name": "Daylight", "kind": "base", "undeletable": true, "provenance": { "source": "bundled" },
                  "provenance": { "source": "bundled" }, "values": values },
                { "id": "daylight-copy", "name": "Daylight copy", "kind": "base",
                  "provenance": { "source": "duplicate", "item": "daylight" }, "values": values },
                { "id": "frosted-dock", "name": "Frosted dock", "kind": "layer",
                  "values": frosted_dock() }
            ],
            "stack": [],
            "composed_values": {}
        }
    });
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config,
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects: effects(),
        })
        .expect("the snapshot");
    model.open_document(edited).expect("the document");
    model
}

fn dock() -> Selection {
    Selection::new(Object::instance(DOCK, "main"))
}

fn dock_part(part: &str) -> Selection {
    let mut selection = dock();
    assert!(selection.descend_part(part), "{part}");
    selection
}

fn labels(view: &FunnelView) -> Vec<&str> {
    view.crumbs
        .iter()
        .map(|crumb| crumb.label.as_str())
        .collect()
}

/// `(label, reading, meta line)` of each row.
fn lines(view: &FunnelView) -> Vec<(&str, &str, String)> {
    view.rows
        .iter()
        .map(|row| {
            (
                row.label.as_str(),
                row.reading.text.as_str(),
                row.meta.text(),
            )
        })
        .collect()
}

fn line<'a>(label: &'a str, reading: &'a str, meta: &str) -> (&'a str, &'a str, String) {
    (label, reading, meta.to_owned())
}

fn parts(view: &FunnelView) -> Vec<&str> {
    match &view.chips {
        Chips::Parts { parts, .. } => parts.iter().map(|part| part.label.as_str()).collect(),
        other => panic!("not Parts: {other:?}"),
    }
}

fn states(view: &FunnelView) -> Vec<(&str, bool)> {
    match &view.chips {
        Chips::States(states) => states
            .iter()
            .map(|state| (state.label.as_str(), state.selected))
            .collect(),
        other => panic!("not States: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// The tasks of the design
// ---------------------------------------------------------------------------------------------

#[test]
fn step_1_3_the_dock_one_level_only() {
    let model = model(false, "daylight");
    let view = model.funnel(&dock());
    assert_eq!(labels(&view), ["Theme", "Dock"]);
    assert_eq!(view.title, "Dock");
    // The exception before the rule: the tint Daylight writes breaks its link, and the
    // phrase no longer says that the material follows.
    assert_eq!(view.phrase, "");
    // The modules are the module's own page: neither `Applications` nor `Tray` is a part.
    // The treatment of every app icon of the Dock is.
    assert_eq!(
        parts(&view),
        [
            "Background",
            "Frame",
            "Items",
            "Icon treatment",
            "Adaptive icon contrast"
        ]
    );
    assert!(matches!(
        view.chips,
        Chips::Parts {
            add_module: true,
            ..
        }
    ));
    assert_eq!(
        lines(&view),
        [
            // The radius of the Dock is a block of four corners, named as a block listed on
            // another node's page is.
            line("Frame radius", "Large", "Daylight"),
            line("Material", "Thin", "⛓ Shared background"),
            line("Veil", "Default · 35 % · 25 %", "⛓ Shared background"),
            line("Tint color", "Background at 59 %", "Daylight"),
            line("Border color", "Raised at 23 %", "Daylight"),
            line("Icon size", "35 px", "Daylight"),
            line("Extent", "Fit content", ""),
            line("Edge margin", "4 px", "Daylight"),
        ]
    );
    assert!(view.band.is_none());
    assert_eq!(
        view.effects.iter().map(|e| e.line()).collect::<Vec<_>>(),
        ["Dock app response · On here"]
    );
    assert_eq!(view.effects[0].effect_id, "gloof-dock-app-response");
    assert_eq!(view.node.as_deref(), Some("dock"));
    let scope = view
        .every_scope
        .expect("Every value is bounded to the Dock");
    assert_eq!(
        (scope.node.as_str(), scope.label.as_str()),
        ("dock", "Dock")
    );
}

#[test]
fn step_2_1_the_dock_of_the_copy_reads_like_the_dock_of_daylight() {
    let daylight = model(false, "daylight").funnel(&dock());
    let copy = model(false, "daylight-copy").funnel(&dock());
    assert_eq!(copy.phrase, daylight.phrase);
    assert_eq!(lines(&copy), lines(&daylight));
}

/// The Tray, as a module: what a Dock keeps for it is a part of its page.
fn tray_part(part: &str) -> Selection {
    let mut selection = Selection::new(Object::module_type("systray"));
    assert!(selection.descend_part(part), "{part}");
    selection
}

#[test]
fn step_2_6_the_tray_at_the_registrys_defaults() {
    let model = model(false, "daylight-copy");
    let view = model.funnel(&tray_part("dock.modules.tray"));
    assert_eq!(labels(&view), ["Theme", "Modules", "Tray", "Size"]);
    assert_eq!(view.phrase, "In a Dock");
    assert_eq!(
        lines(&view),
        [
            line("Tray tile size", "32 px", ""),
            line("Tray icon size", "22 px", ""),
            line("Tray spacing", "7 px", ""),
        ]
    );
    // Its page lists the parts of the module, the Dock's `Size` among them.
    let Chips::Parts { parts, .. } = &view.chips else {
        panic!("the Tray has parts")
    };
    let words: Vec<(&str, Option<&str>)> = parts
        .iter()
        .map(|part| (part.label.as_str(), part.word))
        .collect();
    assert_eq!(
        words,
        [
            // The icon treatment belongs to the object a module is placed in, not to its type: the
            // page of the type has none.
            ("Size", Some("In a Dock")),
            ("Size", Some("In a Bar")),
            ("Chip", Some("Bar only")),
        ]
    );
    // One step up is the module, then the list of the modules.
    let mut up = tray_part("dock.modules.tray");
    assert!(up.up());
    assert_eq!(up, Selection::new(Object::module_type("systray")));
    assert_eq!(view.crumbs[2].target, up);
}

#[test]
fn step_2_8_the_items_and_their_states() {
    let model = model(false, "daylight-copy");
    let view = model.funnel(&dock_part("dock.items"));
    assert_eq!(labels(&view), ["Theme", "Dock", "Items"]);
    // Raised is set in Foundations: the background color that leaves it is named again.
    assert_eq!(view.phrase, "");
    assert_eq!(states(&view), [("Rest", true), ("Attention", false)]);
    assert_eq!(
        lines(&view),
        [
            line("Radius", "Default", "⛓ Default radius"),
            line("Hover color", HOVER_READING, "⛓ All modules"),
            line("Icon size", "35 px", "Daylight"),
            line("Between items", "6 px", "Daylight"),
            line("Inner padding", "4 px", "Daylight"),
            line("Background color", "#ede0d3de", "Daylight · Custom"),
            line("Border width", "0 px", ""),
        ],
        "the border color is a dead lever (the border has no width); Hover color is the tile's, \
         and the cap of the short list is eight"
    );
    assert_eq!(view.effects.len(), 1, "the Effects footer stays on a part");
    assert_eq!(view.every_scope.as_ref().unwrap().node, "dock.items");
}

#[test]
fn the_state_chips_lead_to_the_state_and_back_to_rest() {
    let model = model(false, "daylight-copy");
    let view = model.funnel(&dock_part("dock.items"));
    let Chips::States(chips) = &view.chips else {
        panic!("States")
    };
    let attention = &chips[1].target;
    assert_eq!(attention.state(), Some("attention"));
    assert_eq!(attention.part(), Some("dock.items"));
    let in_state = model.funnel(attention);
    assert_eq!(states(&in_state), [("Rest", false), ("Attention", true)]);
    let Chips::States(chips) = &in_state.chips else {
        panic!("States")
    };
    assert_eq!(chips[0].target, dock_part("dock.items"));
    assert_eq!(chips[0].target.level(), Level::Part);
}

#[test]
fn step_2_9_the_attention_state() {
    let model = model(false, "daylight-copy");
    let mut selection = dock_part("dock.items");
    assert!(selection.descend_state("attention"));
    let view = model.funnel(&selection);
    assert_eq!(labels(&view), ["Theme", "Dock", "Items", "Attention"]);
    assert_eq!(view.title, "Attention");
    assert_eq!(
        view.phrase,
        "In Attention, the icon calls in the Attention color, unless the Dock app response Effect sets its own"
    );
    assert_eq!(lines(&view), [line("Attention", "#f8ceca", "Daylight")]);
    assert_eq!(states(&view), [("Rest", false), ("Attention", true)]);
    assert_eq!(view.effects.len(), 1);
    // The crumbs lead back up the funnel.
    assert_eq!(view.crumbs[2].target, dock_part("dock.items"));
    assert_eq!(view.crumbs[1].target, dock());
    assert_eq!(view.crumbs[0].target, Selection::root());
    // « Rest » named by hand is the part.
    let mut rest = dock_part("dock.items");
    rest.descend_state("rest");
    assert_eq!(
        model.funnel(&rest).phrase,
        model.funnel(&dock_part("dock.items")).phrase
    );
}

#[test]
fn step_4_2_a_layer_on_top_writes_part_of_the_dock() {
    let model = model(true, "daylight-copy");
    let view = model.funnel(&dock());
    let band = view
        .band
        .as_ref()
        .expect("the layer writes keys of the Dock");
    assert_eq!(band.layer_id, "frosted-dock");
    assert_eq!(band.text, "Frosted dock writes part of this");
    assert_eq!(band.action, "Open");
    assert_eq!(view.phrase, "");
    let rows = lines(&view);
    assert_eq!(
        rows[3],
        line("Tint color", "Surface at 35 %", "▤ Frosted dock")
    );
    assert_eq!(
        rows[4],
        line("Border color", "Primary at 45 %", "▤ Frosted dock")
    );
    // The other parts the layer does not touch have no band.
    assert!(model.funnel(&dock_part("dock.items")).band.is_none());
    assert!(model.funnel(&tray_part("dock.modules.tray")).band.is_none());
}

#[test]
fn step_4_3_the_docks_background_says_which_choice_is_missing() {
    let model = model(true, "daylight-copy");
    let view = model.funnel(&dock_part("dock.background"));
    assert_eq!(labels(&view), ["Theme", "Dock", "Background"]);
    assert_eq!(
        view.band.as_ref().map(|band| band.text.as_str()),
        Some("Frosted dock writes part of this")
    );
    assert_eq!(view.phrase, "Blur radius needs Blur or Glass");
    assert_eq!(
        lines(&view),
        [
            line("Material", "Thin", "⛓ Shared background"),
            // Thin has a veil: one line for its color, its strength and its depth.
            line("Veil", "Default · 35 % · 25 %", "⛓ Shared background"),
            line("Tint color", "Surface at 35 %", "▤ Frosted dock"),
            line("Glass grain", "14 %", "▤ Frosted dock"),
            line("Grain scale", "88 px", "⛓ Shared background"),
        ]
    );
}

#[test]
fn a_layer_that_is_edited_has_no_band_over_itself() {
    let model = model(true, "frosted-dock");
    assert!(model.funnel(&dock()).band.is_none());
}

#[test]
fn step_5_2_the_flyout_goes_down_twice() {
    let model = model(false, "daylight-copy");
    let mut selection = Selection::new(Object::Popups);
    assert!(selection.descend_part("surfaces.flyout"));
    let view = model.funnel(&selection);
    assert_eq!(labels(&view), ["Theme", "Popups", "Flyout"]);
    // The page is the Flyouts' own: the parts of `All popups` at that level, then what only the
    // Flyouts have. The Popups pages carry no line of who wrote what: the row window says it.
    assert_eq!(view.phrase, "");
    assert_eq!(parts(&view), ["Background", "Frame", "Items", "Geometry"]);
    assert!(matches!(
        view.chips,
        Chips::Parts {
            add_module: false,
            ..
        }
    ));
    let rows = lines(&view);
    // The lines of the Flyouts, which follow `All popups` where Daylight writes them.
    assert_eq!(rows[0], line("Material", "Thin", "⛓ All popups"));
    // The veil follows the material (owner's review).
    assert_eq!(rows[1].0, "Veil");
    assert_eq!(
        rows[2],
        line("Background color", "Background at 25 %", "⛓ All popups")
    );
    assert_eq!(
        rows[rows.len() - 1],
        line("Radius", "Default", "⛓ All popups")
    );
    // What only the Flyouts have is in their `Geometry`.
    let mut part = selection.clone();
    assert!(part.descend_part("surfaces.flyout.geometry"));
    let geometry_view = model.funnel(&part);
    let geometry = lines(&geometry_view);
    assert!(
        geometry.contains(&line("Maximum width", "420 px", "")),
        "{geometry:?}"
    );
    assert!(
        geometry.contains(&line("Anchor gap", "8 px", "")),
        "{geometry:?}"
    );
    assert_eq!(
        view.effects.iter().map(|e| e.line()).collect::<Vec<_>>(),
        ["Popup motion · On here"]
    );

    // The second level: Flyout › Background.
    let Chips::Parts { parts, .. } = &view.chips else {
        unreachable!()
    };
    // A part shared by every popup, at the level of the Flyouts.
    let background = &parts[0];
    assert_eq!(background.node, "surfaces.common.background");
    assert_eq!(background.target.reach(), &Reach::narrow("flyout"));
    let second = model.funnel(&background.target);
    assert_eq!(labels(&second), ["Theme", "Popups", "Flyout", "Background"]);
    assert_eq!(second.node.as_deref(), Some("surfaces.common.background"));
    assert_eq!(second.chips, Chips::None);
    assert_eq!(
        second.crumbs[2].target, selection,
        "up one level is the Flyout"
    );
    assert_eq!(second.effects.len(), 1, "the Flyout's Effects follow");
    assert!(!second.rows.is_empty());
}

#[test]
fn the_popups_as_a_whole_have_a_list_and_the_effects_that_reach_them() {
    let model = model(false, "daylight-copy");
    let view = model.funnel(&Selection::new(Object::Popups));
    assert_eq!(labels(&view), ["Theme", "Popups"]);
    // What the rows reach is its own tool; the parts are those of `All popups`.
    let levels: Vec<&str> = view
        .levels
        .segments
        .iter()
        .map(|s| s.label.as_str())
        .collect();
    assert_eq!(levels, ["All popups", "Flyout", "Overlay", "Panel"]);
    assert!(view.levels.segments[0].selected, "the page is All popups");
    assert_eq!(parts(&view), ["Background", "Frame", "Items"]);
    assert!(!view.rows.is_empty());
    // The page lists the Effects of the popups as the pages of a Dock and a Bar list theirs.
    assert_eq!(view.effects.len(), 1, "the Effects of the popups");
    let common = {
        let mut selection = Selection::new(Object::Popups);
        selection.descend_part("surfaces.common");
        model.funnel(&selection)
    };
    assert_eq!(labels(&common), ["Theme", "Popups", "All popups"]);
    assert_eq!(common.effects.len(), 1);
}

#[test]
fn the_page_of_a_kind_of_popup_holds_what_only_that_kind_has() {
    let model = model(false, "daylight-copy");
    let flyout = Selection::new(Object::Popups).with_reach(Reach::narrow("flyout"));
    let view = model.funnel(&flyout);
    assert_eq!(labels(&view), ["Theme", "Popups", "Flyout"]);
    // The parts of `All popups`, at the level of the Flyouts, then what only the Flyouts have: one
    // page per kind, as for a Dock.
    assert_eq!(parts(&view), ["Background", "Frame", "Items", "Geometry"]);
    let Chips::Parts { parts: chips, .. } = &view.chips else {
        panic!("the page has parts");
    };
    let geometry = chips.last().unwrap();
    assert_eq!(geometry.node, "surfaces.flyout.geometry");
    assert_eq!(geometry.target.reach(), &Reach::narrow("flyout"));
    assert_eq!(geometry.target.part(), Some("surfaces.flyout.geometry"));
    // All popups has none of it, and the node of the kind is no page of its own.
    let all = model.funnel(&Selection::new(Object::Popups));
    assert!(!parts(&all).contains(&"Geometry"));
    let mut old = Selection::new(Object::Popups);
    assert!(old.descend_part("surfaces.flyout"));
    assert_eq!(old, flyout);
}

#[test]
fn the_level_stays_at_any_depth_and_all_popups_has_no_step_of_its_own() {
    let model = model(false, "daylight-copy");
    let mut deep = Selection::new(Object::Popups);
    deep.descend_part("surfaces.flyout.background");
    // The Flyout is designated, the parent is the level: it holds at any depth.
    let current = |view: &FunnelView| -> Vec<String> {
        view.levels
            .segments
            .iter()
            .filter(|segment| segment.selected)
            .map(|segment| segment.label.clone())
            .collect()
    };
    let view = model.funnel(&deep);
    assert_eq!(view.title, "Background");
    assert_eq!(current(&view), ["All popups"]);
    // Entering a level changes the level, never the object, and the parts keep it.
    let flyout = deep.clone().with_reach(Reach::narrow("flyout"));
    let view = model.funnel(&flyout);
    assert_eq!(current(&view), ["Flyout"]);
    assert_eq!(flyout.object(), deep.object());
    assert_eq!(flyout.part(), deep.part());
    // From a part of `All popups`, one step up is the Popups, which are its page.
    let mut part = Selection::new(Object::Popups);
    part.descend_part("surfaces.common.frame");
    assert!(part.up());
    assert_eq!(part, Selection::new(Object::Popups));
    // Elsewhere, there is no such tool.
    let dock = model.funnel(&Selection::new(Object::Type {
        kind: loof_settings_model::nav::ObjectKind::Dock,
    }));
    assert!(dock.levels.segments.is_empty());
}

#[test]
fn a_line_of_all_popups_says_which_surfaces_keep_their_own_value() {
    let mut model = model(false, "daylight-copy");
    let radius = "surfaces.common.frame.radius";
    let row = |model: &SettingsModel| {
        model
            .funnel(&Selection::new(Object::Popups))
            .rows
            .iter()
            .find(|line| line.id == radius)
            .expect("the radius is on the list")
            .row
            .clone()
    };
    let before = row(&model);
    model
        .set_param_value("surfaces.panel.frame.radius", "4px")
        .expect("a length");
    let after = row(&model);
    assert!(after.overridden_by().contains(&"Panel".to_owned()));
    assert!(!before.overridden_by().contains(&"Panel".to_owned()));
    assert!(
        after
            .overridden_text()
            .is_some_and(|text| text.contains("Panel"))
    );
}

#[test]
fn step_6_2_the_chip_of_a_module_that_is_not_on_the_desktop() {
    // The fixtures hold no config at all: there is no Battery on this desktop.
    let model = model(false, "daylight-copy");
    let by_type = model.funnel(&Selection::new(Object::module_type("bat")));
    assert_eq!(labels(&by_type), ["Theme", "Modules", "Battery chip"]);
    assert_eq!(by_type.title, "Battery chip");
    assert_eq!(by_type.node.as_deref(), Some("modules.bat.chip"));
    assert_eq!(
        lines(&by_type),
        [
            // The type's text size leads its page.
            line("Text size", "13 px", "⛓ All modules"),
            line("Enable chip", "Off", "⛓ All modules"),
            line("Fill color", "Raised at 82 %", "⛓ All modules"),
            line("Border color", "Subtle border", "⛓ All modules"),
            // The chips follow the Bar's text color, which this copy of Daylight writes.
            line("Text color", "#ffffff", "⛓ All modules"),
            line("Chip radius", "Default", "⛓ All modules"),
        ]
    );
    assert_eq!(by_type.phrase, "Bar only");
    assert_eq!(by_type.chips, Chips::None);
    // The `Modules` crumb leads to the list of the modules.
    assert_eq!(by_type.crumbs[1].target, Selection::new(Object::Modules));
    assert_eq!(by_type.every_scope.as_ref().unwrap().label, "Battery chip");

    // Naming the chip as the part is the same place.
    let mut named = Selection::new(Object::module_type("bat"));
    assert!(named.descend_part("modules.bat.chip"));
    let by_part = model.funnel(&named);
    assert_eq!(labels(&by_part), ["Theme", "Modules", "Battery chip"]);
    assert_eq!(lines(&by_part), lines(&by_type));
    assert_eq!(by_part.crumbs[2].target, named);

    // A module placed on a Status bar is styled by its type, and the instance is no step.
    let placed = Object::module(
        BAR,
        "top",
        loof_settings_model::objects::Zone::End,
        0,
        "bat",
    );
    let view = model.funnel(&Selection::new(placed));
    assert_eq!(labels(&view), ["Theme", "Modules", "Battery chip"]);
}

#[test]
fn a_module_type_with_several_parts_is_a_level_with_chips() {
    let model = model(false, "daylight-copy");
    let view = model.funnel(&Selection::new(Object::module_type("applications")));
    assert_eq!(labels(&view), ["Theme", "Modules", "Applications"]);
    assert_eq!(view.node.as_deref(), Some("modules.applications"));
    let Chips::Parts { parts, add_module } = &view.chips else {
        panic!("the Applications module has more than a chip")
    };
    assert!(!add_module);
    let nodes: Vec<&str> = parts.iter().map(|part| part.node.as_str()).collect();
    assert!(nodes.contains(&"modules.applications.chip"), "{nodes:?}");
    assert!(nodes.len() > 1);
    // Its chip is then a part like the others, and reads « Applications chip ».
    let chip = parts
        .iter()
        .find(|part| part.node == "modules.applications.chip")
        .unwrap();
    let in_chip = model.funnel(&chip.target);
    assert_eq!(labels(&in_chip), ["Theme", "Modules", "Applications chip"]);
    assert!(
        matches!(&in_chip.chips, Chips::Parts { parts, .. } if parts.iter().any(|p| p.selected))
    );
}

#[test]
fn all_the_modules_share_their_shape_and_a_chip() {
    let model = model(false, "daylight-copy");
    let view = model.funnel(&Selection::new(Object::AllModules));
    assert_eq!(labels(&view), ["Theme", "Modules", "Shared by all modules"]);
    assert_eq!(view.title, "All modules");
    // The shape and the hover are on the page, flat; the chip is the one part.
    assert_eq!(parts(&view), ["Chip"]);
    let rows: Vec<&str> = view.rows.iter().map(|row| row.label.as_str()).collect();
    // `Icon color` and `Text size` lead the shared lines.
    assert_eq!(
        rows,
        [
            "Icon color",
            "Text size",
            "Radius",
            "Padding",
            "Hover color"
        ]
    );
    let mut chip = Selection::new(Object::AllModules);
    chip.descend_part("modules.common.chip");
    assert_eq!(
        labels(&model.funnel(&chip)),
        ["Theme", "Modules", "Shared by all modules", "Chip"]
    );
}

/// `Text color` is on the Bar's own page, the rest of `bar.composed` is not, and the chips
/// follow it.
#[test]
fn the_page_of_a_bar_lists_its_text_color_and_the_chips_follow_it() {
    let mut model = model_in(with_main_bar(), false, "daylight-copy");
    let view = model.funnel(&bar_main());
    let ids: Vec<&str> = view.rows.iter().map(|row| row.id.as_str()).collect();
    assert!(ids.contains(&"bar.composed.text"), "{ids:?}");
    assert!(
        !ids.iter()
            .any(|id| id.starts_with("bar.composed.") && *id != "bar.composed.text"),
        "{ids:?}"
    );
    let text = view
        .rows
        .iter()
        .find(|row| row.id == "bar.composed.text")
        .unwrap();
    assert_eq!(text.label, "Text color");
    model
        .set_param_value("bar.composed.text", "#ff0000")
        .expect("a color");
    let chip_text = |model: &SettingsModel| {
        model
            .funnel(&Selection::new(Object::module_type("bat")))
            .rows
            .iter()
            .find(|row| row.id == "modules.bat.chip.text.color")
            .expect("the chip's text color")
            .reading
            .text
            .clone()
    };
    assert_eq!(chip_text(&model), "#ff0000", "the chip follows the Bar");
}

/// The registry's `Text color` of the Bar is `var({palette.semantic.text}, #f7f8f8)`: its row is the
/// colour that reference gives, which the picker edits, never the raw expression in a text field.
#[test]
fn the_text_color_of_a_bar_on_its_registry_default_is_a_colour_not_an_expression() {
    let mut model = model_in(with_main_bar(), false, "daylight-copy");
    let mut values = model.theme().values().clone();
    values.remove("bar.composed.text");
    model.theme_mut().set_values(values);
    let view = model.funnel(&bar_main());
    let text = view
        .rows
        .iter()
        .find(|row| row.id == "bar.composed.text")
        .expect("the Bar's text color");
    assert!(text.raw.starts_with("var("), "{}", text.raw);
    let expected = model
        .param_value("palette.text.default")
        .expect("the Theme's text colour");
    assert_eq!(text.value, expected);
    assert!(text.value.starts_with('#'), "{}", text.value);
    assert!(!text.reading.text.contains('('), "{}", text.reading.text);
}

/// The page of the Date & time module leads with its own `Text size`, which only the clock
/// reads; All modules writes the common one.
#[test]
fn the_page_of_a_clock_sets_the_text_size_of_the_clock_alone() {
    let model = model(false, "daylight-copy");
    let placed = Object::module(
        BAR,
        "top",
        loof_settings_model::objects::Zone::Center,
        0,
        "datetime",
    );
    for selection in [
        Selection::new(placed),
        Selection::new(Object::module_type("datetime")),
    ] {
        let view = model.funnel(&selection);
        let size = view
            .rows
            .iter()
            .find(|row| row.label == "Text size")
            .unwrap_or_else(|| panic!("no Text size on {:?}", view.title));
        assert_eq!(size.id, "modules.datetime.text-size");
        assert_eq!(size.reading.text, "13 px");
    }
    let shared = model.funnel(&Selection::new(Object::AllModules));
    assert!(
        shared
            .rows
            .iter()
            .any(|row| row.id == "modules.common.text-size")
    );
    // A module that draws no text has no such line, nor one placed in a Dock, which never reads it.
    let tray = model.funnel(&Selection::new(Object::module_type("tray")));
    assert!(tray.rows.iter().all(|row| row.label != "Text size"));
    let in_dock = Object::module(
        DOCK,
        "main",
        loof_settings_model::objects::Zone::End,
        0,
        "datetime",
    );
    let view = model.funnel(&Selection::new(in_dock));
    assert!(view.rows.iter().all(|row| row.label != "Text size"));
}

#[test]
fn a_chip_says_that_only_the_status_bar_draws_it() {
    let model = model(false, "daylight-copy");
    // All modules: the Chip part says that a Status bar has it, and the page, whose
    // lines are shared by Docks, says nothing of the kind.
    let view = model.funnel(&Selection::new(Object::AllModules));
    let Chips::Parts { parts, .. } = &view.chips else {
        panic!("All modules has a part")
    };
    let flags: Vec<(&str, Option<&str>)> = parts
        .iter()
        .map(|part| (part.label.as_str(), part.word))
        .collect();
    assert_eq!(flags, [("Chip", Some(IN_A_STATUS_BAR))]);
    assert!(!view.phrase.contains("Bar"), "{}", view.phrase);
    // The page of the shared chip begins its phrase with its word, that of a type with the former one.
    let mut common = Selection::new(Object::AllModules);
    common.descend_part("modules.common.chip");
    assert!(model.funnel(&common).phrase.starts_with(IN_A_STATUS_BAR));
    for module in ["bat", "cpu"] {
        let by_type = model.funnel(&Selection::new(Object::module_type(module)));
        assert!(
            by_type.phrase.starts_with("Bar only"),
            "{module}: {}",
            by_type.phrase
        );
    }
    // A Dock's own parts say nothing of the kind.
    let dock = model.funnel(&dock());
    assert!(!dock.phrase.contains("Bar only"), "{}", dock.phrase);
    if let Chips::Parts { parts, .. } = &dock.chips {
        assert!(parts.iter().all(|part| part.word != Some(STATUS_BAR_ONLY)));
    }
}

#[test]
fn the_status_bar_has_its_own_parts_and_a_compose_falls_back_to_one_row() {
    let mut model = model(false, "daylight-copy");
    // Daylight's Bar has no border; since format 23 a Theme says so on each side.
    let mut values = model.theme().values().clone();
    for side in ["top", "right", "bottom", "left"] {
        values.insert(format!("bar.frame.border.width.{side}"), "0px".to_owned());
    }
    model.theme_mut().set_values(values);
    let top = Selection::new(Object::instance(BAR, "top"));
    let view = model.funnel(&top);
    assert_eq!(labels(&view), ["Theme", "Bar"]);
    // `Module slots` is last: what all the modules share, set from the Status bar.
    assert_eq!(
        parts(&view),
        [
            "Background",
            "Frame",
            "Layout",
            "Icon treatment",
            "Adaptive icon contrast",
            "Module slots"
        ]
    );
    assert!(matches!(
        view.chips,
        Chips::Parts {
            add_module: true,
            ..
        }
    ));
    assert!(
        view.effects.is_empty(),
        "no Effect targets the Status bar here"
    );

    // `bar.frame` declares no `summary`: its settings, a block of sides or corners being one row.
    let mut frame = top.clone();
    frame.descend_part("bar.frame");
    let view = model.funnel(&frame);
    assert_eq!(labels(&view), ["Theme", "Bar", "Frame"]);
    let rows: Vec<(&str, bool)> = view
        .rows
        .iter()
        .map(|row| (row.label.as_str(), row.block.is_some()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Extent", false),
            ("Border width", true),
            ("Margin", true),
            ("Padding", true),
            ("Radius", true)
        ],
        "the border color is dead while the border has no width"
    );
    let padding = view.rows.iter().find(|row| row.label == "Padding").unwrap();
    let block = padding.block.as_ref().unwrap();
    assert_eq!(block.node, "bar.frame.padding");
    assert_eq!(block.members.len(), 4);
    assert_eq!(padding.reading.text, "0 · 14 · 0 · 14 px");
    assert_eq!(view.phrase, "");
}

#[test]
fn the_root_has_no_inspector() {
    let model = model(false, "daylight-copy");
    let view = model.funnel(&Selection::root());
    assert_eq!(labels(&view), ["Theme"]);
    assert!(view.rows.is_empty() && view.phrase.is_empty() && view.node.is_none());
    assert_eq!(view.chips, Chips::None);
    assert!(view.every_scope.is_none() && view.band.is_none());
}

/// The Launcher is an object of its own: parts, no level to choose, and a frame that says whom it
/// follows (the Flyout card it borrows) until a Theme sets it.
#[test]
fn the_launcher_has_a_look_that_follows_the_popup_it_borrows() {
    let model = model(false, "daylight-copy");
    let launcher = Selection::new(Object::Launcher);
    let view = model.funnel(&launcher);
    assert_eq!(labels(&view), ["Theme", "Launcher"]);
    assert_eq!(view.node.as_deref(), Some("launcher"));
    assert_eq!(view.phrase, "");
    assert_eq!(
        parts(&view),
        [
            "Background",
            "Frame",
            "Search field",
            "Divider",
            "Section titles",
            "Items",
            "Tiles"
        ]
    );
    // One launcher, no gesture of level: no `Applies to`.
    assert!(view.levels.segments.is_empty());
    let rows = lines(&view);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].0, "Background color");
    assert_eq!(rows[0].2, "⛓ Flyout");
    assert_eq!(rows[1].0, "Frame radius");
    assert_eq!(rows[1].2, "⛓ Flyout");
    // The corners of the items follow the roundness of the Theme, like the other popups' items.
    assert_eq!(rows[2].2, "⛓ Default radius");

    let mut frame = launcher.clone();
    assert!(frame.descend_part("launcher.frame"));
    let view = model.funnel(&frame);
    assert_eq!(labels(&view), ["Theme", "Launcher", "Frame"]);
    let metas: Vec<(&str, String)> = lines(&view)
        .into_iter()
        .map(|(label, _, meta)| (label, meta))
        .collect();
    assert_eq!(
        metas,
        [
            ("Radius", "⛓ Flyout".to_owned()),
            ("Padding", String::new()),
            ("Border color", "⛓ Flyout".to_owned()),
            ("Border width", "⛓ Flyout".to_owned()),
        ]
    );
}

#[test]
fn the_items_of_the_launcher_have_their_states_and_the_tiles_their_own_measures() {
    let model = model(false, "daylight-copy");
    let mut items = Selection::new(Object::Launcher);
    assert!(items.descend_part("launcher.items"));
    let view = model.funnel(&items);
    assert_eq!(
        states(&view),
        [("Rest", true), ("Hover", false), ("Selected", false)]
    );
    assert_eq!(view.rows.len(), MAX_ROWS);
    assert!(items.descend_state("selected"));
    let view = model.funnel(&items);
    assert_eq!(view.title, "Selected");
    let labels: Vec<&str> = view.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Selected background",
            "Selected border",
            "Selected title color"
        ]
    );
    let mut tiles = Selection::new(Object::Launcher);
    assert!(tiles.descend_part("launcher.tiles"));
    let view = model.funnel(&tiles);
    assert!(view.rows.iter().any(|row| row.label == "Icon size"));
    assert_eq!(view.rows.len(), 6);
}

/// What a Theme sets for the Launcher is the Theme's, with the Launcher's own words.
#[test]
fn a_launcher_setting_the_theme_writes_is_not_a_follower_any_more() {
    let mut model = model(false, "daylight-copy");
    let mut values = model.theme().values().clone();
    values.insert("launcher.frame.radius".into(), "4px".into());
    model.theme_mut().set_values(values);
    let mut frame = Selection::new(Object::Launcher);
    assert!(frame.descend_part("launcher.frame"));
    let view = model.funnel(&frame);
    let radius = view.rows.iter().find(|row| row.label == "Radius").unwrap();
    assert_eq!(radius.reading.text, "4 px");
    assert_ne!(radius.meta.text(), "⛓ Flyout");
    // The Flyout itself is untouched.
    let flyout = model.funnel(&Selection::new(Object::Popups));
    assert!(flyout.rows.iter().all(|row| row.reading.text != "4 px"));
}

// ---------------------------------------------------------------------------------------------
// The phrase follows the document
// ---------------------------------------------------------------------------------------------

#[test]
fn a_value_the_user_wrote_does_not_change_who_set_most_of_the_dock() {
    let mut model = model(false, "daylight-copy");
    let mut values = model.theme().values().clone();
    values.insert("dock.items.icon-size".into(), "41px".into());
    model.theme_mut().set_values(values);
    let view = model.funnel(&dock());
    assert_eq!(view.phrase, "");
    let size = view
        .rows
        .iter()
        .find(|row| row.label == "Icon size")
        .unwrap();
    assert_eq!(size.reading.text, "41 px");
}

#[test]
fn a_copy_that_rewrote_most_of_the_dock_is_set_by_itself() {
    let mut model = model(false, "daylight-copy");
    let mut values = model.theme().values().clone();
    for (id, value) in [
        ("dock.frame.radius.top-left", "10px"),
        ("dock.frame.radius.top-right", "10px"),
        ("dock.frame.radius.bottom-right", "10px"),
        ("dock.frame.radius.bottom-left", "10px"),
        ("dock.background.grain.opacity", "0.5"),
        ("dock.background.color", "#112233"),
        ("dock.frame.border.color", "#445566"),
        ("dock.items.icon-size", "40px"),
    ] {
        values.insert(id.into(), value.into());
    }
    model.theme_mut().set_values(values);
    let view = model.funnel(&dock());
    assert_eq!(view.phrase, "");
}

// ---------------------------------------------------------------------------------------------
// The Effects footer
// ---------------------------------------------------------------------------------------------

fn catalog_of(effects: Value) -> (Catalog, Vec<Assignment>) {
    let content = EffectsContent::from_value(&effects);
    let catalog = Catalog::parse(&content, None);
    let assignments = content
        .assignments
        .iter()
        .filter_map(Assignment::parse)
        .collect();
    (catalog, assignments)
}

fn footer(selection: &Selection, effects: Value) -> Vec<String> {
    let (catalog, assignments) = catalog_of(effects);
    effects_footer(selection, &catalog, &assignments)
        .iter()
        .map(|line| line.line())
        .collect()
}

#[test]
fn the_footer_says_off_when_the_effect_is_not_on() {
    let mut off = effects();
    off["assignments"][0]["enabled"] = json!(false);
    assert_eq!(footer(&dock(), off), ["Dock app response · Off"]);
    // No assignment at all.
    let mut none = effects();
    none["assignments"] = json!([]);
    assert_eq!(footer(&dock(), none), ["Dock app response · Off"]);
}

#[test]
fn the_footer_names_what_a_popup_is_and_is_not_covered_by() {
    let flyout = {
        let mut selection = Selection::new(Object::Popups);
        selection.descend_part("surfaces.flyout");
        selection
    };
    let panel = {
        let mut selection = Selection::new(Object::Popups);
        selection.descend_part("surfaces.panel.frame");
        selection
    };
    let mut only_panels = effects();
    only_panels["assignments"][1]["scope"]["kinds"] = json!(["panel"]);
    assert_eq!(
        footer(&flyout, only_panels.clone()),
        ["Popup motion · Not applied to Flyouts"]
    );
    assert_eq!(footer(&panel, only_panels), ["Popup motion · On here"]);
    let mut two = effects();
    two["assignments"][1]["scope"]["kinds"] = json!(["flyout", "overlay"]);
    assert_eq!(footer(&flyout, two), ["Popup motion · On here"]);
}

/// The page of the Popups lists the Effects that target the popup surfaces, whichever way
/// they name them: Popup motion by its `presentations` scope, Liquid (Docks and popups) by the
/// `presentations` beside its scope.
#[test]
fn the_page_of_the_popups_lists_the_effects_that_reach_them_by_either_scope() {
    let mut both = effects();
    both["effects"].as_array_mut().unwrap().push(json!({
        "id": "gloof-liquid", "name": "Liquid", "version": "1", "targets": ["dock", "surfaces"]
    }));
    both["assignments"].as_array_mut().unwrap().push(json!({
        "effect": "gloof-liquid", "enabled": true,
        "scope": { "kind": "all_docks" }, "presentations": ["flyout", "overlay"]
    }));
    // The page itself: the Effects of the popups, not the Docks' own, each saying which popups.
    let popups = Selection::new(Object::Popups);
    assert_eq!(
        footer(&popups, both.clone()),
        [
            "Popup motion · On in Flyouts, Panels and Overlays",
            "Liquid · On in Flyouts and Overlays"
        ]
    );
    // A popup of its own: its state there alone, its switch acts on it only.
    let mut flyout = Selection::new(Object::Popups);
    flyout.descend_part("surfaces.flyout.frame");
    assert_eq!(
        footer(&flyout, both.clone()),
        ["Popup motion · On here", "Liquid · On here"]
    );
    let mut panel = Selection::new(Object::Popups);
    panel.descend_part("surfaces.panel");
    assert_eq!(
        footer(&panel, both.clone()),
        ["Popup motion · On here", "Liquid · Not applied to Panels"]
    );
    // Liquid is on for the Docks and the Flyouts and Overlays: not counted as active on a Panel.
    let (catalog, assignments) = catalog_of(both.clone());
    let active = |selection: &Selection| {
        effects_footer(selection, &catalog, &assignments)
            .iter()
            .filter(|line| line.state.is_applied())
            .count()
    };
    assert_eq!(
        (active(&popups), active(&flyout), active(&panel)),
        (2, 2, 1)
    );
    // The level of a popup, entered on the page, is that popup's.
    let level = Selection::new(Object::Popups).with_reach(Reach::narrow("panel"));
    assert_eq!(footer(&level, both.clone()), footer(&panel, both.clone()));
    // Off, and on without a popup to apply to.
    let mut off = both.clone();
    off["assignments"][2]["enabled"] = json!(false);
    off["assignments"][1]["scope"]["kinds"] = json!([]);
    assert_eq!(
        footer(&popups, off),
        [
            "Popup motion · On, but it applies to no popup",
            "Liquid · Off"
        ]
    );
}

#[test]
fn an_effect_scoped_to_the_bars_is_not_here_on_a_dock() {
    let mut bars = effects();
    bars["effects"][0]["targets"] = json!(["bar", "dock"]);
    bars["assignments"][0]["scope"] = json!({ "kind": "all_bars" });
    bars["surfaces"] = json!([{ "id": "top", "kind": "bar" }, { "id": "main", "kind": "dock" }]);
    assert_eq!(
        footer(&dock(), bars.clone()),
        ["Dock app response · Not applied to the Dock"]
    );
    assert_eq!(
        footer(&Selection::new(Object::instance(BAR, "top")), bars),
        ["Dock app response · On here"]
    );
    // Enabled, but nothing to apply it to.
    let mut nowhere = effects();
    nowhere["surfaces"] = json!([]);
    assert_eq!(
        footer(&dock(), nowhere),
        ["Dock app response · On, but it applies to no Dock"]
    );
}

#[test]
fn an_effect_scoped_to_another_dock_is_not_here_on_this_one() {
    let mut scoped = effects();
    scoped["assignments"][0]["scope"] = json!({ "kind": "surfaces", "ids": ["second"] });
    scoped["surfaces"] = json!([
        { "id": "main", "kind": "dock" },
        { "id": "second", "kind": "dock" }
    ]);
    assert_eq!(
        footer(&dock(), scoped.clone()),
        ["Dock app response · Not applied to this Dock"]
    );
    assert_eq!(
        footer(&Selection::new(Object::instance(DOCK, "second")), scoped),
        ["Dock app response · On here"]
    );
}

#[test]
fn only_the_objects_with_effects_have_a_footer() {
    let model = model(false, "daylight-copy");
    assert!(
        model
            .funnel(&Selection::new(Object::AllModules))
            .effects
            .is_empty()
    );
    assert!(
        model
            .funnel(&Selection::new(Object::module_type("bat")))
            .effects
            .is_empty()
    );
    assert!(footer(&Selection::root(), effects()).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Every selection of the registry
// ---------------------------------------------------------------------------------------------

/// Every place the funnel can be in on the real registry: objects, their parts, the second level of
/// the popups, the states.
fn every_selection(model: &SettingsModel) -> Vec<Selection> {
    let mut all = vec![
        Selection::root(),
        Selection::new(Object::Launcher),
        Selection::new(Object::Popups),
        Selection::new(Object::AllModules),
        dock(),
        Selection::new(Object::instance(BAR, "top")),
        Selection::new(Object::Type { kind: DOCK }),
        Selection::new(Object::module_type("bat")),
        Selection::new(Object::module_type("cpu")),
        Selection::new(Object::module_type("applications")),
    ];
    let mut deeper = Vec::new();
    for selection in &all {
        let view = model.funnel(selection);
        if let Chips::Parts { parts, .. } = &view.chips {
            for part in parts {
                deeper.push(part.target.clone());
            }
        }
    }
    all.extend(deeper.clone());
    for selection in &deeper {
        let view = model.funnel(selection);
        match &view.chips {
            Chips::Parts { parts, .. } => all.extend(parts.iter().map(|p| p.target.clone())),
            Chips::States(states) => all.extend(states.iter().map(|s| s.target.clone())),
            Chips::None => {}
        }
    }
    all
}

#[test]
fn every_view_has_at_most_eight_unique_live_rows() {
    for layers in [false, true] {
        let model = model(layers, "daylight-copy");
        let selections = every_selection(&model);
        assert!(selections.len() > 40, "{}", selections.len());
        for selection in selections {
            let view = model.funnel(&selection);
            let what = format!(
                "{:?} {:?} {:?}",
                selection.object(),
                selection.part(),
                selection.state()
            );
            // A part of a part is the last level: it lists all it holds.
            let last_level = selection
                .part()
                .is_some_and(|part| part.contains(".indicators."));
            assert!(
                last_level || view.rows.len() <= MAX_ROWS,
                "{what}: {}",
                view.rows.len()
            );
            let mut seen = Vec::new();
            for row in &view.rows {
                assert!(row.dead.is_none(), "{what}: {} is dead", row.id);
                assert!(
                    !seen.contains(&row.label),
                    "{what}: two rows say {}",
                    row.label
                );
                seen.push(row.label.clone());
            }
            assert_eq!(view.crumbs[0].label, "Theme", "{what}");
            assert!(view.crumbs.last().unwrap().current, "{what}");
            assert_eq!(
                view.crumbs.iter().filter(|crumb| crumb.current).count(),
                1,
                "{what}"
            );
        }
    }
}

#[test]
fn every_part_of_the_real_registry_has_something_to_show() {
    let model = model(false, "daylight-copy");
    for selection in every_selection(&model) {
        if selection.part().is_none() || selection.state().is_some() {
            continue;
        }
        let view = model.funnel(&selection);
        // A container of sub-parts (the popup surfaces) and a part with states still list rows.
        assert!(
            !view.rows.is_empty(),
            "{:?} {:?} has no row",
            selection.object(),
            selection.part()
        );
        let node = view.node.as_deref().unwrap();
        assert!(model.registry().node(node).is_some(), "{node}");
        for excluded in ["composed", "motion"] {
            assert!(!node.split('.').any(|s| s == excluded), "{node}");
        }
    }
}

#[test]
fn a_chip_leads_to_the_place_it_names() {
    let model = model(false, "daylight-copy");
    for selection in every_selection(&model) {
        let view = model.funnel(&selection);
        match &view.chips {
            Chips::Parts { parts, .. } => {
                for part in parts {
                    let target = model.funnel(&part.target);
                    assert_eq!(
                        target.node.as_deref(),
                        Some(part.node.as_str()),
                        "{:?}",
                        part.target
                    );
                    assert_eq!(target.crumbs.last().unwrap().target, part.target);
                }
            }
            Chips::States(states) => {
                for state in states {
                    let target = model.funnel(&state.target);
                    assert_eq!(
                        states_selected(&target).as_deref(),
                        Some(state.key.as_str())
                    );
                }
            }
            Chips::None => {}
        }
    }
}

fn states_selected(view: &FunnelView) -> Option<String> {
    match &view.chips {
        Chips::States(states) => states
            .iter()
            .find(|state| state.selected)
            .map(|state| state.key.clone()),
        _ => None,
    }
}

#[test]
fn a_crumb_leads_up_the_funnel() {
    let model = model(false, "daylight-copy");
    for selection in every_selection(&model) {
        let view = model.funnel(&selection);
        for (position, crumb) in view.crumbs.iter().enumerate() {
            // The list of the modules is a page of its own: the Theme has nothing to say there.
            if *crumb.target.object() == Object::Modules {
                continue;
            }
            let up = model.funnel(&crumb.target);
            // Following a crumb shows a prefix of the crumbs, down to that very crumb.
            assert_eq!(
                up.crumbs.iter().map(|c| &c.label).collect::<Vec<_>>(),
                view.crumbs[..=position]
                    .iter()
                    .map(|c| &c.label)
                    .collect::<Vec<_>>(),
                "{:?} -> {}",
                selection.part(),
                crumb.label
            );
        }
    }
}

#[test]
fn the_view_is_the_same_each_time_it_is_built() {
    // One build per version of the draft: it must be a function of the draft and the selection.
    let model = model(true, "daylight-copy");
    let input = model.look_input();
    for selection in [
        dock(),
        dock_part("dock.items"),
        dock_part("dock.background"),
    ] {
        assert_eq!(
            Funnel::build(&input, &selection),
            Funnel::build(&input, &selection)
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The level a page writes
// ---------------------------------------------------------------------------------------------

fn segment_labels(view: &FunnelView) -> Vec<&str> {
    view.levels
        .segments
        .iter()
        .map(|segment| segment.label.as_str())
        .collect()
}

fn row_ids(view: &FunnelView) -> Vec<&str> {
    view.rows.iter().map(|row| row.id.as_str()).collect()
}

fn flyout() -> Selection {
    let mut selection = Selection::new(Object::Popups);
    assert!(selection.descend_part("surfaces.flyout"));
    selection
}

fn separator_in(kind: ObjectKind) -> Selection {
    Selection::new(Object::module(kind, "main", Zone::End, 0, "separator"))
}

#[test]
fn a_popup_page_writes_all_popups_and_each_popup_is_a_level_under_it() {
    let model = model(false, "daylight-copy");
    // Designated by Pick: the page of the Flyouts, at their level (no page of its own beside it).
    let view = model.funnel(&flyout());
    assert_eq!(view.title, "Flyout");
    assert_eq!(
        segment_labels(&view),
        ["All popups", "Flyout", "Overlay", "Panel"]
    );
    assert!(view.levels.segments[1].selected);
    let ids = row_ids(&view);
    assert!(ids.contains(&"surfaces.flyout.frame.radius"), "{ids:?}");
    assert!(
        !ids.contains(&"surfaces.common.frame.radius"),
        "All popups is the wider level: {ids:?}"
    );
    // A setting that exists on one popup only is in the part of that popup.
    assert!(parts(&view).contains(&"Geometry"));

    // Entering the Flyout writes nothing and changes neither the object nor the title. What the
    // popups share only as a derived value (`composed`) has no level.
    let entered = flyout().with_reach(Reach::narrow("flyout"));
    assert_eq!(entered, flyout());
    let view = model.funnel(&entered);
    assert_eq!(view.title, "Flyout");
    assert!(
        row_ids(&view)
            .iter()
            .all(|id| id.starts_with("surfaces.flyout.") || id.contains(".composed.")),
        "{:?}",
        row_ids(&view)
    );
    assert_eq!(model.theme().values(), model.theme().baseline_values());

    // The Popups opened by the root designate none of them.
    let root = model.funnel(&Selection::new(Object::Popups));
    assert!(
        row_ids(&root)
            .iter()
            .all(|id| id.starts_with("surfaces.common.")),
        "{:?}",
        row_ids(&root)
    );
}

#[test]
fn a_page_where_nothing_is_narrower_says_so_instead_of_offering_a_choice() {
    let model = model(false, "daylight-copy");
    let mut geometry = flyout();
    assert!(geometry.descend_part("surfaces.flyout.geometry"));
    let view = model.funnel(&geometry);
    assert!(view.levels.segments.is_empty());
    assert_eq!(view.levels.says, "Geometry is set on each popup");
    // The level survives the trip: back on a part that has one, the Flyout is still entered.
    let entered = flyout().with_reach(Reach::narrow("flyout"));
    let mut away = entered.clone();
    assert!(away.descend_part("surfaces.flyout.geometry"));
    assert!(away.up());
    assert_eq!(away, entered);
    // The Overlay's frame keeps a literal radius, which is an exception on its row, not a page
    // with nothing narrower: the segment is there.
    let mut frame = Selection::new(Object::Popups);
    assert!(frame.descend_part("surfaces.overlay.frame"));
    assert!(!model.funnel(&frame).levels.segments.is_empty());
}

#[test]
fn a_module_has_no_level_to_choose_and_lists_the_keys_its_object_reads() {
    // Two Docks with a Separator each: `This Separator only` is offered.
    let mut model = model_in(
        json!({ "surface": [
            { "type": "dock", "name": "main", "start": [], "center": [], "end": ["separator"] },
            { "type": "dock", "name": "side", "start": [], "center": [], "end": ["separator"] }
        ] }),
        false,
        "daylight-copy",
    );
    let by_type = model.funnel(&Selection::new(Object::module_type("separator")));
    assert!(segment_labels(&by_type).is_empty());
    let roots = |view: &FunnelView| {
        row_ids(view)
            .iter()
            .all(|id| id.starts_with("modules.separator."))
    };
    assert!(roots(&by_type), "{:?}", row_ids(&by_type));
    // Placed in a Dock, without a layer: the page edits the Theme, at the keys the Dock reads (the
    // module follows the object where it is placed, `All docks` writes the Theme).
    let in_dock = model.funnel(&separator_in(DOCK));
    assert!(segment_labels(&in_dock).is_empty());
    assert!(
        row_ids(&in_dock)
            .iter()
            .all(|id| id.starts_with("dock.modules.separator.")),
        "{:?}",
        row_ids(&in_dock)
    );
    // In the layer of the Dock: the keys the Dock reads, and no segment.
    model.start_layer(&Host::new(DOCK, "main"));
    let in_layer = model.funnel(&separator_in(DOCK).designated());
    assert!(segment_labels(&in_layer).is_empty());
    assert!(
        row_ids(&in_layer)
            .iter()
            .all(|id| id.starts_with("dock.modules.separator.")),
        "{:?}",
        row_ids(&in_layer)
    );
    // The same module in a Status bar reads the keys of the Status bar; `All modules` has no levels.
    let in_bar = Selection::new(Object::module(BAR, "top", Zone::End, 0, "separator"));
    assert!(
        row_ids(&model.funnel(&in_bar))
            .iter()
            .all(|id| id.starts_with("bar.modules.separator."))
    );
    let all = model.funnel(&Selection::new(Object::AllModules));
    assert!(segment_labels(&all).is_empty());
}

#[test]
fn a_battery_an_instance_and_the_root_have_no_choice_of_level() {
    let model = model(false, "daylight-copy");
    for selection in [
        Selection::new(Object::module_type("bat")),
        Selection::new(Object::module(BAR, "top", Zone::End, 1, "bat")),
        Selection::new(Object::Type { kind: DOCK }),
    ] {
        let view = model.funnel(&selection);
        assert!(view.levels.segments.is_empty(), "{selection:?}");
        assert!(view.levels.says.is_empty(), "{selection:?}");
    }
    // An instance has none either: the band of its layer, or `Only main`, says what it writes.
    for selection in [
        Selection::new(Object::instance(DOCK, "main")),
        Selection::new(Object::instance(BAR, "top")),
    ] {
        let view = model.funnel(&selection);
        assert!(view.levels.segments.is_empty(), "{selection:?}");
        assert!(view.levels.says.is_empty(), "{selection:?}");
    }
}

#[test]
fn a_page_without_levels_lists_its_own_keys_and_never_a_shared_one() {
    let model = model(false, "daylight-copy");
    for (selection, prefix) in [
        (Selection::new(Object::instance(DOCK, "main")), "dock."),
        (Selection::new(Object::instance(BAR, "top")), "bar."),
        (Selection::new(Object::Type { kind: DOCK }), "dock."),
        (Selection::new(Object::Type { kind: BAR }), "bar."),
    ] {
        let view = model.funnel(&selection);
        assert!(!view.rows.is_empty(), "{selection:?}");
        for id in row_ids(&view) {
            assert!(id.starts_with(prefix), "{selection:?} writes {id}");
        }
    }
}

#[test]
fn every_key_of_the_registry_that_has_a_narrower_level_round_trips() {
    let model = model(false, "daylight-copy");
    let registry = model.registry();
    // The roots of a variation: `modules.common.*`, the icons of Applications, the Separator.
    let roots: Vec<_> = registry
        .params()
        .iter()
        .filter(|param| param.objects.len() >= 2)
        .collect();
    assert!(roots.len() >= 19, "{} roots", roots.len());
    for root in roots {
        for object in &root.objects {
            let variation = format!("{object}.{}", root.id);
            assert!(registry.param(&variation).is_some(), "{variation}");
            assert_eq!(level_key(registry, &Reach::Parent, &variation), root.id);
            assert_eq!(level_key(registry, &Reach::Parent, &root.id), root.id);
            assert_eq!(
                level_key(registry, &Reach::narrow(object.as_str()), &root.id),
                variation
            );
            assert_eq!(
                level_key(registry, &Reach::narrow(object.as_str()), &variation),
                variation
            );
        }
    }
    // `surfaces.common.*` and each popup that has the counterpart.
    let mut counterparts = 0;
    for param in registry.params() {
        let Some(rest) = param.id.strip_prefix("surfaces.common.") else {
            continue;
        };
        if rest.starts_with("composed") {
            continue;
        }
        assert_eq!(level_key(registry, &Reach::Parent, &param.id), param.id);
        for kind in ["flyout", "overlay", "panel"] {
            let own = format!("surfaces.{kind}.{rest}");
            if registry.param(&own).is_none() {
                continue;
            }
            counterparts += 1;
            assert_eq!(
                level_key(registry, &Reach::narrow(kind), &param.id),
                own,
                "{own}"
            );
            assert_eq!(level_key(registry, &Reach::Parent, &own), param.id, "{own}");
        }
    }
    assert!(counterparts >= 30, "{counterparts} counterparts");
}

#[test]
fn a_value_the_level_writes_is_never_hidden_past_the_cap() {
    let mut model = model(false, "daylight-copy");
    let own = "surfaces.flyout.frame.border.color";
    let entered = Selection::new(Object::Popups).with_reach(Reach::narrow("flyout"));
    // Not on the short list of the Popups, so not listed while nobody wrote it.
    assert!(!row_ids(&model.funnel(&entered)).contains(&own));
    model.set_param_value(own, "#336699").expect("a color");
    let view = model.funnel(&entered);
    assert!(row_ids(&view).contains(&own), "{:?}", row_ids(&view));
    // At the parent, it is the Flyout's business: the line it would be is not on the list.
    let parent = model.funnel(&Selection::new(Object::Popups));
    assert!(!row_ids(&parent).contains(&own));
    assert!(view.levels.segments[1].owned, "the disc on the Flyout");
    // The Overlay has defaults of its own, so it is its own from the start: the Panel is not.
    assert!(view.levels.segments[2].owned);
    assert!(!view.levels.segments[3].owned);
}

#[test]
fn a_line_of_the_parent_says_which_levels_keep_their_own() {
    let mut model = model(false, "daylight-copy");
    let radius = "surfaces.common.frame.radius";
    let page = Selection::new(Object::Popups);
    let row = |model: &SettingsModel| {
        model
            .funnel(&page)
            .rows
            .iter()
            .find(|line| line.id == radius)
            .expect("the radius is on the list")
            .row
            .clone()
    };
    // The Overlay's radius is a literal: it keeps its own, and has nothing to open.
    let before = row(&model);
    assert!(before.overridden_by().contains(&"Overlay".to_owned()));
    assert!(before.open_keeper().is_none());
    // The Panel's is written: its own, and `Open` leads to it.
    model
        .set_param_value("surfaces.panel.frame.radius", "4px")
        .expect("a length");
    let after = row(&model);
    let open = after.open_keeper().expect("a written value to open");
    assert_eq!(
        (open.label.as_str(), open.reach.key()),
        ("Panel", Some("panel"))
    );
    assert_eq!(
        after.overridden_text().as_deref(),
        Some("Overlay and Panel keep their own")
    );
}

#[test]
fn a_dock_and_a_status_bar_list_no_module_and_a_module_keeps_its_variations_as_levels() {
    // `dock.modules.separator.*` is the Dock's own variation of the Separator: it is not a part of the
    // Dock (the Separator's page has it, as `In Docks`), so a gesture on a Dock never writes it.
    let model = model(false, "daylight-copy");
    for (object, part) in [
        (Object::instance(DOCK, "main"), "dock.modules.separator"),
        (Object::instance(BAR, "top"), "bar.modules.separator"),
        (Object::Type { kind: DOCK }, "dock.modules.tray"),
    ] {
        let mut selection = Selection::new(object);
        assert!(!selection.descend_part(part), "{part}");
        let view = model.funnel(&selection);
        assert!(
            parts(&view).iter().all(|label| *label != "Modules"),
            "{selection:?}"
        );
    }
    // The Separator is the module's page, and the variation a level of it, not a part.
    let mut separator = Selection::new(Object::module_type("separator"));
    assert!(!separator.descend_part("dock.modules.separator"));
    let Chips::Parts { parts, .. } = model.funnel(&separator).chips else {
        panic!("the Separator has parts")
    };
    assert!(
        parts
            .iter()
            .all(|part| part.node.starts_with("modules.separator.")),
        "{parts:?}"
    );
}

#[test]
fn all_lists_and_writes_the_keys_of_the_level() {
    use loof_settings_model::theme_editor::look::{EveryChips, every_rows_at, every_tree};
    let model = model(false, "daylight-copy");
    let input = model.look_input();
    let tree = every_tree(&input);
    let ids = |node: &str, reach: Option<&Reach>| -> Vec<String> {
        let view = every_rows_at(&input, &tree, Some(node), "", EveryChips::default(), reach);
        view.rows().map(|row| row.row.id.clone()).collect()
    };
    let no_duplicate = |ids: &[String]| {
        let mut sorted = ids.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "a key listed twice");
    };
    // The page of the Flyout lists what it says it writes: All popups at the parent...
    let parent = ids("surfaces.flyout", Some(&Reach::Parent));
    no_duplicate(&parent);
    assert!(parent.contains(&"surfaces.common.frame.radius".to_owned()));
    assert!(!parent.contains(&"surfaces.flyout.frame.radius".to_owned()));
    // ... a setting of one popup stays where it is ...
    assert!(parent.contains(&"surfaces.flyout.geometry.max-width".to_owned()));
    // ... and the Flyout's own keys once it is entered.
    let flyout = ids("surfaces.flyout", Some(&Reach::narrow("flyout")));
    no_duplicate(&flyout);
    assert!(flyout.contains(&"surfaces.flyout.frame.radius".to_owned()));
    assert!(flyout.iter().all(|id| id.starts_with("surfaces.flyout.")));
    // A variation: the root at the parent, the Dock's key once entered.
    let separator = ids("modules.separator", Some(&Reach::Parent));
    assert!(
        separator
            .iter()
            .all(|id| id.starts_with("modules.separator."))
    );
    let docks = ids("modules.separator", Some(&Reach::narrow("dock")));
    assert!(!docks.is_empty());
    assert!(
        docks
            .iter()
            .all(|id| id.starts_with("dock.modules.separator."))
    );
    // A page with no levels lists the keys of its node as they are.
    let dock = ids("dock", None);
    assert!(dock.iter().all(|id| id.starts_with("dock.")));
    assert!(dock.iter().any(|id| id.starts_with("dock.modules.")));
}

// ---------------------------------------------------------------------------------------------
// The hint of a broken link
// ---------------------------------------------------------------------------------------------

/// A desktop with one Status bar, `main`.
fn with_main_bar() -> Value {
    json!({
        "surface": [
            { "type": "bar", "name": "main", "edge": "top", "start": [], "center": [], "end": [] }
        ]
    })
}

fn bar_main() -> Selection {
    Selection::new(Object::instance(BAR, "main"))
}

/// The link the row `label` of `view` breaks.
fn broken<'a>(view: &'a FunnelView, label: &str) -> Option<&'a BrokenLink> {
    view.rows
        .iter()
        .find(|row| row.label == label)
        .unwrap_or_else(|| panic!("no row {label}"))
        .broken
        .as_ref()
}

fn link(source: &str, gives: &str, level: Option<&str>) -> BrokenLink {
    BrokenLink {
        source: source.to_owned(),
        gives: gives.to_owned(),
        level: level.map(str::to_owned),
    }
}

#[test]
fn daylight_on_the_bar_breaks_the_shared_background_for_its_glass() {
    let model = model_in(with_main_bar(), false, "daylight");
    let view = model.funnel(&bar_main());
    // Daylight writes both lines of the glass: the phrase names the word, never `follows`.
    assert_eq!(view.phrase, "");
    let material = broken(&view, "Material").expect("the material breaks its link");
    assert_eq!(*material, link("Shared background", "Thin", None));
    assert_eq!(
        material.tooltip(),
        "Doesn't follow Shared background, which gives Thin · Why this value"
    );
    let color = broken(&view, "Background color").expect("the color breaks its link");
    // What following it again gives is the shared background's tint, not Daylight's accent.
    assert_eq!(*color, link("Shared background", "Shared tint", None));
    // A copy that has not touched them reads the same.
    let copy = model_in(with_main_bar(), false, "daylight-copy").funnel(&bar_main());
    assert_eq!(copy.phrase, view.phrase);
    assert_eq!(broken(&copy, "Material"), Some(material));
}

#[test]
fn a_literal_default_daylight_writes_has_nothing_to_follow() {
    let model = model_in(with_main_bar(), false, "daylight");
    let view = model.funnel(&bar_main());
    // `Module spacing`: Daylight writes 18 px over the registry's 14 px, a literal.
    assert_eq!(broken(&view, "Module spacing"), None);
    let mut layout = bar_main();
    assert!(layout.descend_part("bar.layout"));
    assert_eq!(model.funnel(&layout).phrase, "");
}

#[test]
fn a_line_that_follows_again_says_follows_and_names_the_exception() {
    let mut model = model_in(with_main_bar(), false, "daylight-copy");
    let mut values = model.theme().values().clone();
    // The material follows the shared background again, and the spacing and the text color are the
    // registry's.
    values.remove("bar.background.material");
    values.remove("bar.layout.gap");
    values.remove("bar.composed.text");
    model.theme_mut().set_values(values);
    let view = model.funnel(&bar_main());
    assert_eq!(view.phrase, "");
    // An inherited line (the registry's default, which follows) has no hint.
    assert_eq!(broken(&view, "Material"), None);
    assert!(broken(&view, "Background color").is_some());
    // With the spacing still written, Daylight sets most of what is written: the exception is
    // named, and the material that follows is not the subject any more (the phrase of the owner's
    // review).
    let mut model = model_in(with_main_bar(), false, "daylight-copy");
    let mut values = model.theme().values().clone();
    values.remove("bar.background.material");
    model.theme_mut().set_values(values);
    assert_eq!(model.funnel(&bar_main()).phrase, "");
}

#[test]
fn a_value_a_layer_above_sets_has_no_hint() {
    let model = model(true, "daylight-copy");
    let view = model.funnel(&dock());
    // `▤ Frosted dock` already names it, and the layer comes first in the phrase.
    assert_eq!(broken(&view, "Tint color"), None);
    assert_eq!(broken(&view, "Border color"), None);
    assert_eq!(view.phrase, "");
}

#[test]
fn a_member_a_layer_writes_shows_as_its_block_never_as_a_line_of_its_own() {
    // The row of a block writes its four members: none of them becomes a line of the page, which
    // would insert four rows above the part that holds the block.
    let mut config = with_main_bar();
    config["surface"].as_array_mut().unwrap().push(
        json!({ "type": "bar", "name": "side", "edge": "bottom", "start": [], "center": [], "end": [] }),
    );
    let mut model = model_in(config, false, "daylight");
    let id = model.start_layer(&Host::new(BAR, "main"));
    let corners = ["top-left", "top-right", "bottom-right", "bottom-left"];
    for corner in corners {
        model
            .write_look(
                &DocKey::Layer(id.clone()),
                &format!("bar.frame.radius.{corner}"),
                "6px",
            )
            .expect("written in the layer");
    }
    let view = model.funnel(&bar_main().designated());
    let loose: Vec<&str> = view
        .rows
        .iter()
        .filter(|row| row.block.is_none() && row.id.starts_with("bar.frame.radius."))
        .map(|row| row.id.as_str())
        .collect();
    assert!(loose.is_empty(), "{loose:?}");
    let block = view
        .rows
        .iter()
        .find(|row| {
            row.members()
                .any(|member| member == "bar.frame.radius.top-left")
        })
        .expect("the radius, as one line");
    assert_eq!(block.members().count(), 4);
    assert_eq!(
        block.id, "bar.frame.radius.top-left",
        "headed as in its part"
    );
}

#[test]
fn a_value_of_its_own_in_the_layer_of_main_breaks_the_link_to_all_status_bars() {
    // A second Bar: the page of main writes its layer for this bar only.
    let mut config = with_main_bar();
    config["surface"].as_array_mut().unwrap().push(
        json!({ "type": "bar", "name": "side", "edge": "bottom", "start": [], "center": [], "end": [] }),
    );
    let mut model = model_in(config, false, "daylight");
    let id = model.start_layer(&Host::new(BAR, "main"));
    model
        .write_look(
            &DocKey::Layer(id),
            "bar.background.color",
            "color-mix(in srgb, {palette.primary.500} 12%, transparent)",
        )
        .expect("written in the layer");
    let view = model.funnel(&bar_main().designated());
    // The phrase no longer says what the object keeps: the mark of the row does.
    assert_eq!(view.phrase, "");
    assert_eq!(
        broken(&view, "Background color"),
        Some(&link("All Bars", "Primary at 3 %", Some("main")))
    );
    // The row wears the full dot on the page of main, and the ring on the page of all the bars,
    // from either Bar.
    use loof_settings_model::inherit_mark::{MarkKind, row_keys};
    let mark_on = |selection: &Selection| {
        let view = model.funnel(selection);
        let row = view
            .rows
            .iter()
            .find(|row| row.label == "Background color")
            .expect("the row")
            .clone();
        model.theme_mark(selection, &row, &row_keys(&row))
    };
    let own = mark_on(&bar_main().designated()).expect("the dot");
    assert_eq!(own.kind, MarkKind::Own);
    assert_eq!(own.notes[0].actions[0].label, "Use the value of all bars");
    assert_eq!(own.notes[0].rest, "Value of all bars: Primary at 3 %.");
    for page in [
        bar_main(),
        Selection::new(Object::instance(BAR, "side")),
        Selection::new(Object::Type { kind: BAR }),
    ] {
        // The page writes all the bars, whose Theme holds a value other than the row it follows:
        // the dot for that value, then the ring for the one `main` keeps.
        let both = mark_on(&page).expect("the dot and the ring");
        assert_eq!(both.kind, MarkKind::Own, "{page:?}");
        assert_eq!(both.notes.len(), 2, "{page:?}");
        assert!(both.notes[0].lead.starts_with("All bars has its own value"));
        assert!(
            !both.notes[1].lead.starts_with("All bars"),
            "{:?}",
            both.notes[1]
        );
        assert!(
            both.notes[1]
                .lead
                .ends_with("has its own value for this setting:")
        );
    }
    // The way back left the row: Why says it and carries it, read against the Theme
    // under the layer.
    let why = why_of(
        &model.look_input_at(&bar_main().designated()),
        "bar.background.color",
    )
    .expect("a why");
    assert_eq!(
        why.answer,
        "main has its own background, so it doesn't follow All Bars."
    );
    assert!(
        why.chain
            .iter()
            .any(|line| line.label == "All Bars" && line.value == "Primary at 3 %"),
        "{:?}",
        why.chain
    );
    let actions: Vec<String> = why.actions.iter().map(|action| action.label()).collect();
    assert_eq!(actions, ["Use the value of All Bars", "Move to All Bars"]);
    // The material comes from Daylight under the layer: inherited, no hint.
    assert_eq!(broken(&view, "Material"), None);
    assert!(
        view.rows
            .iter()
            .find(|row| row.label == "Material")
            .is_some_and(|row| row.inherited)
    );
}

/// The block rows of the Bar's `Frame` with `over` written on top of Daylight.
fn frame_blocks(over: &Value) -> Vec<loof_settings_model::theme_editor::look::FunnelRow> {
    let model = model_over(json!({}), false, "daylight-copy", over);
    let mut frame = Selection::new(Object::instance(BAR, "top"));
    frame.descend_part("bar.frame");
    model.funnel(&frame).rows
}

fn block_named<'a>(
    rows: &'a [loof_settings_model::theme_editor::look::FunnelRow],
    label: &str,
) -> &'a loof_settings_model::theme_editor::look::FunnelRow {
    rows.iter().find(|row| row.label == label).expect(label)
}

#[test]
fn a_block_with_equal_members_is_not_split_and_carries_a_row_per_side() {
    let rows = frame_blocks(&json!({
        "bar.frame.padding.top": "4px", "bar.frame.padding.right": "4px",
        "bar.frame.padding.bottom": "4px", "bar.frame.padding.left": "4px"
    }));
    let block = block_named(&rows, "Padding").block.as_ref().unwrap();
    assert!(!block.split);
    let sides: Vec<&str> = block.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(sides, ["Top", "Right", "Bottom", "Left"]);
    let ids: Vec<&str> = block.rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        block.members.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn a_block_whose_members_differ_is_split_and_reads_them_joined() {
    let rows = frame_blocks(&json!({
        "bar.frame.padding.top": "0px", "bar.frame.padding.right": "0px",
        "bar.frame.padding.bottom": "1px", "bar.frame.padding.left": "0px"
    }));
    let padding = block_named(&rows, "Padding");
    assert!(padding.block.as_ref().unwrap().split);
    assert_eq!(padding.reading.text, "0 · 0 · 1 · 0 px");
}

#[test]
fn equal_values_behind_different_written_texts_are_not_split() {
    let rows = frame_blocks(&json!({
        "shape.radius": "8px",
        "bar.frame.radius.top-left": "{shape.radius}", "bar.frame.radius.top-right": "8px",
        "bar.frame.radius.bottom-right": "8px", "bar.frame.radius.bottom-left": "8px"
    }));
    let block = block_named(&rows, "Radius").block.as_ref().unwrap();
    assert!(!block.split);
    let raws: Vec<&str> = block.rows.iter().map(|row| row.raw.as_str()).collect();
    assert_eq!(raws, ["{shape.radius}", "8px", "8px", "8px"]);
}

#[test]
fn the_bar_radius_block_offers_the_four_tiers() {
    use loof_settings_model::theme_editor::look::Tier;
    let corners = [
        "bar.frame.radius.top-left",
        "bar.frame.radius.top-right",
        "bar.frame.radius.bottom-right",
        "bar.frame.radius.bottom-left",
    ];
    let tiers_of = |over: Value| {
        let rows = frame_blocks(&over);
        block_named(&rows, "Radius").tiers.clone().expect("tiers")
    };
    let free = tiers_of(json!({
        corners[0]: "0px", corners[1]: "0px", corners[2]: "0px", corners[3]: "0px"
    }));
    let offered: Vec<Tier> = free.options.iter().map(|option| option.tier).collect();
    assert_eq!(offered, Tier::ALL);
    assert_eq!(free.current, None, "a free 0px is Custom");

    let large = tiers_of(json!({
        corners[0]: "{shape.radius-lg}", corners[1]: "{shape.radius-lg}",
        corners[2]: "{shape.radius-lg}", corners[3]: "{shape.radius-lg}"
    }));
    assert_eq!(large.current, Some(Tier::Large));

    let three = tiers_of(json!({
        corners[0]: "{shape.radius-lg}", corners[1]: "{shape.radius-lg}",
        corners[2]: "{shape.radius-lg}", corners[3]: "0px"
    }));
    assert_eq!(three.current, None, "only three corners follow the step");
}

#[test]
fn equal_writes_gives_every_side_the_largest_value() {
    use loof_settings_model::theme_editor::look::equal_writes;
    let rows = frame_blocks(&json!({
        "bar.frame.padding.top": "0px", "bar.frame.padding.right": "0px",
        "bar.frame.padding.bottom": "1px", "bar.frame.padding.left": "0px"
    }));
    let block = block_named(&rows, "Padding").block.as_ref().unwrap();
    let writes = equal_writes(block);
    assert_eq!(writes.len(), 4);
    assert!(writes.iter().all(|(_, text)| text == "1px"), "{writes:?}");
    let ids: Vec<&str> = writes.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        ids,
        block.members.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn equal_writes_keeps_a_followed_step_when_the_largest_all_follow_it() {
    use loof_settings_model::theme_editor::look::equal_writes;
    let rows = frame_blocks(&json!({
        "bar.frame.radius.top-left": "{shape.radius-lg}", "bar.frame.radius.top-right": "0px",
        "bar.frame.radius.bottom-right": "{shape.radius-lg}", "bar.frame.radius.bottom-left": "2px"
    }));
    let block = block_named(&rows, "Radius").block.as_ref().unwrap();
    assert!(block.split);
    assert!(
        equal_writes(block)
            .iter()
            .all(|(_, text)| text == "{shape.radius-lg}")
    );
    // The largest held by a step and by a literal: no reference to keep.
    let rows = frame_blocks(&json!({
        "shape.radius-lg": "20px",
        "bar.frame.radius.top-left": "{shape.radius-lg}", "bar.frame.radius.top-right": "20px",
        "bar.frame.radius.bottom-right": "0px", "bar.frame.radius.bottom-left": "0px"
    }));
    let block = block_named(&rows, "Radius").block.as_ref().unwrap();
    assert!(equal_writes(block).iter().all(|(_, text)| text == "20px"));
}

#[test]
fn equal_writes_gives_a_block_of_colors_the_first_sides_text() {
    use loof_settings_model::theme_editor::look::equal_writes;
    let rows = frame_blocks(&json!({
        "bar.frame.border.width.top": "1px",
        "bar.frame.border.color.top": "#112233", "bar.frame.border.color.right": "#445566",
        "bar.frame.border.color.bottom": "#778899", "bar.frame.border.color.left": "#aabbcc"
    }));
    let block = block_named(&rows, "Border color").block.as_ref().unwrap();
    assert!(block.split);
    let writes = equal_writes(block);
    assert_eq!(writes.len(), 4);
    assert!(
        writes.iter().all(|(_, text)| text == "#112233"),
        "{writes:?}"
    );
}

fn widths(top: &str, right: &str, bottom: &str, left: &str) -> Value {
    json!({
        "bar.frame.border.width.top": top, "bar.frame.border.width.right": right,
        "bar.frame.border.width.bottom": bottom, "bar.frame.border.width.left": left
    })
}

#[test]
fn a_block_of_border_colors_is_listed_while_one_side_has_a_border_and_the_dead_sides_say_why() {
    // The Bar's default: only the bottom side has a border. The head row of the block is its first
    // member, the top, which is dead: the block is not.
    let rows = frame_blocks(&widths("0px", "0px", "2px", "0px"));
    let color = block_named(&rows, "Border color");
    assert!(color.row.dead.is_none(), "the block has a side that shows");
    let block = color.block.as_ref().expect("a block");
    assert_eq!(block.rows.len(), 4);
    let dead: Vec<Option<String>> = block
        .rows
        .iter()
        .map(|row| row.dead.as_ref().map(|reason| reason.words()))
        .collect();
    let width = Some("Border width is 0".to_owned());
    assert_eq!(dead, [width.clone(), width.clone(), None, width]);
    // `Border width` stays the row it waits for.
    assert!(rows.iter().any(|row| row.label == "Border width"));
}

#[test]
fn a_block_of_border_colors_is_not_listed_when_no_side_has_a_border() {
    let rows = frame_blocks(&widths("0px", "0px", "0px", "0px"));
    assert!(rows.iter().all(|row| row.label != "Border color"));
}

#[test]
fn a_block_of_border_colors_has_no_dead_side_when_every_side_has_a_border() {
    let rows = frame_blocks(&widths("2px", "2px", "2px", "2px"));
    let block = block_named(&rows, "Border color").block.as_ref().unwrap();
    assert_eq!(block.rows.len(), 4);
    assert!(block.rows.iter().all(|row| row.dead.is_none()));
}
