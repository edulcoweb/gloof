//! Setups in the model: the sketch of a layout, the plan of a Try on (the live part
//! apart from the layout offer), what it writes, and what `Go back` restores.

use loof_ipc::setup::{PackageKind, ScreenRole, SetupAnalysis};
use loof_settings_model::cost::Cost;
use loof_settings_model::drafts::Composition;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::Zone;
use loof_settings_model::overview::Edge;
use loof_settings_model::recap::DESKTOP;
use loof_settings_model::save::{SaveOutcome, SaveScope};
use loof_settings_model::setup::{
    GoBack, LayoutSketch, OptionPlace, TryOnError, TryOnPlan, dropped_sentence, plan_try_on,
};
use loof_settings_model::setup_contents::SetupContents;
use loof_settings_model::{GroupState, Kept, SaveView, SettingsModel, Snapshot};
use serde_json::{Value, json};

fn registry_json() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("readable fixture"))
        .expect("fixture JSON")
}

/// A bar with a clock and a CPU gauge, and one Dock.
fn config() -> Value {
    json!({
        "defaults": {
            "bar": { "thickness": 44 },
            "dock": { "thickness": 60 },
            "modules": { "cpu": { "value_display": "percentage" } }
        },
        "surface": [
            { "type": "bar", "name": "top",
              "start": ["datetime", { "type": "cpu", "value_display": "percentage" }],
              "center": [], "end": ["tray"] },
            { "type": "dock", "name": "main-dock", "start": [], "center": ["applications"], "end": [] }
        ]
    })
}

fn appearance() -> Value {
    json!({
        "available": true,
        "revision": "sha256:theme-active",
        "values": {},
        "library": {
            "active_theme": "my-gloof",
            "active_layers": ["frame", "sep"],
            "themes": [
                { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "r-gloof",
                  "version": "1.0.0", "author": "gloof", "undeletable": true, "provenance": { "source": "bundled" }, "deletable": false,
                  "provenance": { "source": "bundled" },
                  "values": { "palette.primary.500": "#b853ca" } },
                { "id": "my-gloof", "name": "My Gloof", "kind": "base", "revision": "r-my",
                  "provenance": { "source": "duplicate", "item": "harbor-night" },
                  "deletable": false, "values": { "palette.primary.500": "#336699" } },
                { "id": "harbor-night", "name": "Harbor night", "kind": "base", "revision": "r-hn",
                  "provenance": { "source": "setup", "item": "harbor" },
                  "deletable": true, "values": { "palette.primary.500": "#224466" } },
                { "id": "nord", "name": "Nord", "kind": "base", "revision": "r-nord",
                  "author": "gloof", "deletable": true, "provenance": { "source": "bundled" },
                  "values": { "palette.primary.500": "#5e81ac" } },
                { "id": "frame", "name": "Dock primary frame", "kind": "layer", "revision": "r-frame",
                  "author": "gloof", "deletable": false, "values": { "dock.frame.margin.top": "20px" } },
                { "id": "sep", "name": "Separator appearance", "kind": "layer", "revision": "r-sep",
                  "author": "gloof", "deletable": false, "values": { "dock.separator.width": "2px" } }
            ],
            "stack": [],
            "composed_values": {}
        }
    })
}

fn effects() -> Value {
    json!({
        "available": true,
        "revision": "sha256:effects-1",
        "effects": [
            { "id": "magnify", "name": "Dock magnification", "version": "1.0.0", "author": "gloof",
              "targets": ["dock"], "zones": ["items"], "protected": true, "deletable": false,
              "parameters": { "scale": {} } },
            { "id": "glow", "name": "Glow", "version": "0.3.0", "author": "Mira K.",
              "targets": ["bar", "dock"], "zones": ["frame"], "protected": false, "deletable": true }
        ],
        "assignments": [
            { "effect": "magnify", "enabled": true, "scope": { "kind": "all_docks" } },
            { "effect": "glow", "enabled": false,
              "scope": { "kind": "surfaces", "ids": ["main-dock"] } }
        ],
        "surfaces": [
            { "id": "top", "kind": "bar" },
            { "id": "main-dock", "kind": "dock" }
        ]
    })
}

fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: config(),
            registry: registry_json(),
            appearance: appearance(),
            effects: effects(),
        })
        .expect("valid snapshot");
    model.adopt_setups(&json!([
        { "id": "harbor", "name": "Harbor", "author": "Joe", "version": "2.0.0", "has_desktop": true }
    ]));
    model
}

fn analysis(manifest: Value) -> SetupAnalysis {
    serde_json::from_value(json!({
        "manifest": manifest,
        "screens": [
            { "screen": "main", "role": "primary", "monitor": "primary" },
            { "screen": "side", "role": "ordinal", "index": 1, "monitor": "edid:SIDE" }
        ],
        "compatibility": { "config_version": 12, "current_config_version": 12, "gloof_ok": true }
    }))
    .expect("an analysis")
}

/// Night Harbor: a Theme and a layer (one missing), two Effects (one missing), live options of
/// Modules that exist, and a layout with a Status bar and two Docks.
fn night_harbor() -> SetupAnalysis {
    analysis(json!({
        "format": 1, "id": "night-harbor", "name": "Night Harbor", "author": "Mira",
        "version": "1.2.0",
        "requires": { "config": 12 },
        "theme": { "base": { "id": "nord" }, "layers": [{ "id": "frame" }, { "id": "gone" }] },
        "effects": [
            { "id": "magnify", "enabled": true, "scope": { "kind": "all_docks" },
              "params": { "scale": 2.0 } },
            { "id": "glow", "enabled": true,
              "scope": { "kind": "surfaces", "ids": ["main-dock", "left-dock"] } },
            { "id": "ghost", "enabled": true, "scope": { "kind": "all_docks" } }
        ],
        "desktop": {
            "surfaces": [
                { "type": "bar", "name": "top", "screen": "main", "edge": "top",
                  "start": [{ "type": "datetime", "week_numbers": true },
                            { "type": "cpu", "value_display": "graph" }],
                  "center": [], "end": ["tray"] },
                { "type": "dock", "name": "main-dock", "screen": "main", "edge": "bottom",
                  "center": ["applications"] },
                { "type": "dock", "name": "left-dock", "screen": "side", "edge": "left",
                  "start": ["clock"] }
            ],
            "defaults": { "modules": { "cpu": { "value_display": "graph" } } }
        },
        "screens": [
            { "id": "main", "role": "primary" },
            { "id": "side", "role": "ordinal", "index": 1 }
        ],
        "wallpaper": { "title": "Harbor at dusk", "credit": "Sam", "embedded_file": "wallpaper.jpg" }
    }))
}

/// Two Docks and nothing else.
fn two_docks() -> SetupAnalysis {
    analysis(json!({
        "format": 1, "id": "two-docks", "name": "Two Docks", "version": "1.0.0",
        "requires": { "config": 12 },
        "desktop": { "surfaces": [
            { "type": "dock", "name": "dock-a", "screen": "main", "edge": "left" },
            { "type": "dock", "name": "dock-b", "screen": "main", "edge": "right" }
        ] },
        "screens": [{ "id": "main", "role": "primary" }]
    }))
}

/// A look only: a Theme and a layer, no layout.
fn look_only() -> SetupAnalysis {
    analysis(json!({
        "format": 1, "id": "look", "name": "Look", "version": "1.0.0",
        "theme": { "base": { "id": "nord" }, "layers": [{ "id": "frame" }] }
    }))
}

fn effect<'a>(model: &'a SettingsModel, id: &str) -> Option<&'a Value> {
    model
        .effects()
        .draft()
        .assignments
        .iter()
        .find(|assignment| assignment["effect"] == id)
}

// ---------------------------------------------------------------------------------------------
// The sketch
// ---------------------------------------------------------------------------------------------

#[test]
fn a_two_dock_setup_is_sketched_with_its_edges_and_nothing_else() {
    let model = model();
    let setup = two_docks();
    let desktop = setup.manifest.desktop.as_ref().unwrap();
    let sketch = LayoutSketch::of_desktop(model.registry(), desktop, &setup.manifest.screens);
    assert_eq!(sketch.summary(), "2 Docks");
    assert_eq!(sketch.count(ObjectKind::Dock), 2);
    assert_eq!(sketch.count(ObjectKind::StatusBar), 0);
    assert_eq!(sketch.screens.len(), 1);
    let screen = &sketch.screens[0];
    assert_eq!((screen.role, screen.index), (ScreenRole::Primary, None));
    assert_eq!(screen.label(), "Primary screen");
    assert_eq!(screen.on_edge(Edge::Left).count(), 1);
    assert_eq!(screen.on_edge(Edge::Right).count(), 1);
    assert_eq!(screen.on_edge(Edge::Bottom).count(), 0);
    assert_eq!(sketch.module_total(), 0);
}

#[test]
fn a_one_bar_setup_is_sketched_with_its_modules_per_zone() {
    let model = model();
    let setup = analysis(json!({
        "format": 1, "id": "bar", "name": "Bar", "version": "1.0.0",
        "requires": { "config": 12 },
        "desktop": { "surfaces": [
            { "type": "bar", "name": "top", "start": ["datetime", "cpu"], "center": ["clock"],
              "end": ["tray", "vol", "battery"] }
        ] }
    }));
    let desktop = setup.manifest.desktop.as_ref().unwrap();
    let sketch = LayoutSketch::of_desktop(model.registry(), desktop, &setup.manifest.screens);
    assert_eq!(sketch.summary(), "1 Bar");
    let bar = &sketch.screens[0].objects[0];
    assert_eq!(
        (bar.kind, bar.name.as_str()),
        (ObjectKind::StatusBar, "top")
    );
    // No edge and no screen said: the Defaults and the primary screen.
    assert_eq!(bar.edge, Edge::Top);
    assert_eq!(sketch.screens[0].role, ScreenRole::Primary);
    assert_eq!(
        (
            bar.modules_in(Zone::Start),
            bar.modules_in(Zone::Center),
            bar.modules_in(Zone::End)
        ),
        (2, 1, 3)
    );
    assert_eq!(bar.module_total(), 6);
    assert_eq!(sketch.module_total(), 6);
    assert!(!sketch.is_empty());
}

#[test]
fn screens_are_roles_and_the_current_desktop_is_sketched_the_same_way() {
    let model = model();
    let setup = night_harbor();
    let desktop = setup.manifest.desktop.as_ref().unwrap();
    let sketch = LayoutSketch::of_desktop(model.registry(), desktop, &setup.manifest.screens);
    assert_eq!(sketch.summary(), "1 Bar and 2 Docks on 2 screens");
    assert_eq!(
        sketch
            .screens
            .iter()
            .map(|screen| (screen.label(), screen.objects.len()))
            .collect::<Vec<_>>(),
        [("Primary screen".to_owned(), 2), ("Screen 2".to_owned(), 1)]
    );
    // The configuration of this machine: the Dock inherits the bottom edge of its Defaults.
    let current = LayoutSketch::of_config(model.registry(), model.config().draft());
    assert_eq!(current.summary(), "1 Bar and 1 Dock");
    let dock = current
        .objects()
        .find(|object| object.kind == ObjectKind::Dock)
        .unwrap();
    assert_eq!((dock.edge, dock.modules), (Edge::Bottom, [0, 1, 0]));
    // A screen that names an unknown id reads as the primary one.
    let mut config = model.config().draft().clone();
    config["surface"][1]["monitor"] = json!("edid:ABC");
    config["surface"][0]["monitor"] = json!("primary");
    let other = LayoutSketch::of_config(model.registry(), &config);
    assert_eq!(other.screens.len(), 2);
    assert_eq!(other.screens[1].label(), "Screen 2");
    assert_eq!(LayoutSketch::default().summary(), "no Bar or Dock");
}

// ---------------------------------------------------------------------------------------------
// The plan
// ---------------------------------------------------------------------------------------------

#[test]
fn the_plan_splits_what_is_live_from_a_layout_that_waits_for_the_save() {
    let model = model();
    let plan = plan_try_on(&night_harbor(), &model);
    assert_eq!(plan.setup.headline(), "Trying on Night Harbor by Mira");

    // The Theme and the layers: the missing layer is left out, not guessed.
    let composition = plan.composition.as_ref().expect("a composition");
    assert_eq!(
        composition.from,
        Composition {
            base: Some("my-gloof".into()),
            layers: vec!["frame".into(), "sep".into()],
            ..Composition::default()
        }
    );
    assert_eq!(
        composition.to,
        Composition {
            base: Some("nord".into()),
            layers: vec!["frame".into()],
            ..Composition::default()
        }
    );
    assert_eq!(
        plan.left_out
            .iter()
            .map(|left| (left.kind, left.id.as_str()))
            .collect::<Vec<_>>(),
        [(PackageKind::Layer, "gone"), (PackageKind::Effect, "ghost")]
    );
    assert_eq!(
        plan.left_out[0].sentence(),
        "Layer gone is not installed and was left out"
    );

    // The Effects: the Dock that exists is targeted now, the one that does not waits.
    let magnify = &plan.effects[0];
    assert_eq!(
        magnify.fitted,
        Some(
            json!({ "effect": "magnify", "enabled": true, "scope": { "kind": "all_docks" },
                      "parameters": { "scale": 2.0 } })
        )
    );
    let glow = &plan.effects[1];
    assert_eq!(
        glow.fitted.as_ref().unwrap()["scope"]["ids"],
        json!(["main-dock"])
    );
    assert_eq!(
        glow.assignment["scope"]["ids"],
        json!(["main-dock", "left-dock"])
    );
    assert_eq!(plan.effects.len(), 2, "the missing Effect has no step");

    // The live options of Modules that exist on both sides, and the Module defaults.
    let steps: Vec<_> = plan
        .options
        .iter()
        .map(|step| {
            (
                step.module.as_str(),
                step.key.as_str(),
                step.before.clone(),
                step.after.clone(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        [
            ("datetime", "week_numbers", None, json!(true)),
            (
                "cpu",
                "value_display",
                Some(json!("percentage")),
                json!("graph")
            ),
            (
                "cpu",
                "value_display",
                Some(json!("percentage")),
                json!("graph")
            ),
        ]
    );
    assert_eq!(
        plan.options[0].place,
        OptionPlace::Occurrence {
            kind: ObjectKind::StatusBar,
            surface: "top".into(),
            zone: Zone::Start,
            index: 0
        }
    );
    assert_eq!(plan.options[2].place, OptionPlace::Defaults);

    // The layout is an offer, with its words.
    let layout = plan.layout.as_ref().expect("a layout");
    assert_eq!(
        layout.summary(),
        "Its layout has 1 Bar and 2 Docks on 2 screens"
    );
    // A layout with new objects restarts nothing: the Save relaunches the host alone.
    assert!(!layout.restarts);
    assert_eq!(layout.cost(), Cost::Live);
    assert_eq!(layout.from.summary(), "1 Bar and 1 Dock");
    assert!(!plan.is_empty_live());
    assert!(!plan.changes_nothing());

    // The wallpaper is named, never set.
    let wallpaper = plan.wallpaper.as_ref().expect("a wallpaper");
    assert_eq!(wallpaper.title.as_deref(), Some("Harbor at dusk"));
    assert!(wallpaper.embedded);
}

#[test]
fn a_look_only_setup_has_no_layout_and_an_identical_desktop_changes_nothing() {
    let mut model = model();
    let plan = plan_try_on(&look_only(), &model);
    assert!(plan.layout.is_none() && plan.options.is_empty() && plan.effects.is_empty());
    assert!(plan.composition.is_some());
    assert!(!plan.changes_nothing());
    // Once the desktop already is that, there is nothing to try.
    model.start_try_on(&plan);
    let again = plan_try_on(&look_only(), &model);
    assert!(again.changes_nothing(), "{again:?}");
}

#[test]
fn a_layout_that_is_the_current_one_is_no_offer() {
    let model = model();
    let same = analysis(json!({
        "format": 1, "id": "same", "name": "Same", "version": "1.0.0",
        "requires": { "config": 12 },
        "desktop": { "surfaces": [
            { "type": "bar", "name": "top", "screen": "main",
              "start": ["datetime", { "type": "cpu", "value_display": "percentage" }],
              "center": [], "end": ["tray"] },
            { "type": "dock", "name": "main-dock", "screen": "main", "start": [],
              "center": ["applications"], "end": [] }
        ] },
        "screens": [{ "id": "main", "role": "primary" }]
    }));
    // The Setup says `main` where the file says nothing: the primary screen both ways.
    assert!(plan_try_on(&same, &model).changes_nothing());
}

#[test]
fn a_layout_that_only_moves_modules_around_does_not_restart() {
    let model = model();
    let moved = analysis(json!({
        "format": 1, "id": "moved", "name": "Moved", "version": "1.0.0",
        "requires": { "config": 12 },
        "desktop": { "surfaces": [
            { "type": "bar", "name": "top", "start": ["tray"], "center": [],
              "end": ["datetime", { "type": "cpu", "value_display": "percentage" }] },
            { "type": "dock", "name": "main-dock", "center": ["applications"] }
        ] }
    }));
    let offer = plan_try_on(&moved, &model).layout.expect("a layout");
    assert!(
        !offer.restarts,
        "the host rebuilds Modules from the declaration"
    );
    assert_eq!(offer.cost(), Cost::Live);
}

#[test]
fn a_missing_base_keeps_the_theme_or_takes_the_default_as_the_setup_asked() {
    let model = model();
    let base = |fallback: &str| {
        analysis(json!({
            "format": 1, "id": "x", "name": "X", "version": "1",
            "theme": { "base": { "id": "unknown", "fallback": fallback } }
        }))
    };
    let keep = plan_try_on(&base("keep"), &model);
    let step = keep.composition.as_ref().expect("its layers still apply");
    assert_eq!(step.to.base, step.from.base, "the Theme stays");
    assert_eq!(
        keep.left_out[0].sentence(),
        "Theme unknown is not installed; your Theme stays"
    );
    let bundled = plan_try_on(&base("bundled"), &model);
    let step = bundled.composition.expect("the default Theme");
    assert_eq!(step.to.base.as_deref(), Some("gloof"));
    assert_eq!(
        bundled.left_out[0].sentence(),
        "Theme unknown is not installed; Gloof is used instead"
    );
}

#[test]
fn the_plan_reads_as_sentences_with_their_scope() {
    let model = model();
    let plan = plan_try_on(&night_harbor(), &model);
    let name = |id: &str| {
        model
            .library()
            .and_then(|library| library.theme(id))
            .map_or_else(|| id.to_owned(), |theme| theme.name.clone())
    };
    let lines: Vec<(String, String)> = plan
        .sentences(name)
        .into_iter()
        .map(|line| {
            assert_eq!(line.cost, Cost::Live);
            (line.sentence, line.scope)
        })
        .collect();
    assert_eq!(
        lines,
        [
            ("Theme: My Gloof → Nord".into(), "Whole desktop".into()),
            (
                "Layers: Dock primary frame, Separator appearance → Dock primary frame".into(),
                "Whole desktop".into()
            ),
            (
                "Sets up the Effect Dock magnification".into(),
                "All Docks".into()
            ),
            ("Turns on the Effect Glow".into(), "main-dock".into()),
            ("Week numbers: default → on".into(), "top".into()),
            ("Value display: percentage → graph".into(), "top".into()),
            (
                "Value display: percentage → graph".into(),
                "Every Cpu".into()
            ),
        ]
    );
}

#[test]
fn what_an_archive_left_out_is_said_in_a_sentence() {
    let sentences: Vec<String> = serde_json::from_value::<Vec<loof_ipc::setup::Dropped>>(json!([
        { "kind": "third_party_modules", "count": 2, "names": ["weather", "notes"] },
        { "kind": "third_party_modules", "count": 1 },
        { "kind": "pinned_items", "count": 5 },
        { "kind": "local_paths", "count": 1 },
        { "kind": "invalid_values", "count": 3 },
        { "kind": "unmatched_surfaces", "count": 1, "names": ["side-dock"] },
        { "kind": "missing_effects", "count": 2, "names": ["ripple", "glow"] }
    ]))
    .unwrap()
    .iter()
    .map(dropped_sentence)
    .collect();
    assert_eq!(
        sentences,
        [
            "2 Modules are not included (weather, notes)",
            "1 Module is not included",
            "Pinned items are not included",
            "1 path on the author's computer left out",
            "3 values were set aside",
            "1 Surface has no screen of yours (side-dock), so it goes to the primary screen",
            "2 Effects are not installed and not included (ripple, glow)",
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Try on, Use it too, Go back
// ---------------------------------------------------------------------------------------------

fn tried_on() -> (SettingsModel, TryOnPlan) {
    let mut model = model();
    let plan = plan_try_on(&night_harbor(), &model);
    model.start_try_on(&plan);
    (model, plan)
}

#[test]
fn try_on_writes_the_live_part_as_drafts_and_never_the_layout() {
    let (model, _) = tried_on();
    let trying = model.trying_on().expect("trying on");
    assert_eq!(trying.headline(), "Trying on Night Harbor by Mira");
    assert!(!trying.used_layout());
    assert!(trying.layout_offer().is_some(), "offered, not applied");
    // 1 composition, 2 Effects, 3 options.
    assert_eq!(trying.write_count(), 6);

    // The composition draft.
    assert_eq!(
        model.composition().draft(),
        &Composition {
            base: Some("nord".into()),
            layers: vec!["frame".into()],
            ..Composition::default()
        }
    );
    // The Effects draft.
    assert_eq!(
        effect(&model, "magnify").unwrap()["parameters"],
        json!({ "scale": 2.0 })
    );
    let glow = effect(&model, "glow").unwrap();
    assert_eq!(glow["enabled"], true);
    assert_eq!(glow["scope"]["ids"], json!(["main-dock"]));
    // The configuration draft: the options, and only them. The Docks are the same.
    let config = model.config().draft();
    assert_eq!(config["surface"][0]["start"][1]["value_display"], "graph");
    assert_eq!(config["surface"][0]["start"][0]["week_numbers"], true);
    assert_eq!(
        config["defaults"]["modules"]["cpu"]["value_display"],
        "graph"
    );
    assert_eq!(config["surface"].as_array().unwrap().len(), 2, "no layout");
    assert_eq!(
        config["surface"][1],
        model.config().baseline()["surface"][1]
    );

    // A live draft: no restart, one Save.
    assert!(model.config_applies_live());
    assert_eq!(model.pending_cost(), Some(Cost::Live));
    assert!(
        model
            .pending_changes()
            .iter()
            .all(|change| change.cost == Cost::Live)
    );
}

#[test]
fn use_it_too_takes_the_layout_as_a_draft_that_waits_for_the_save_and_follows_the_effects() {
    let (mut model, _) = tried_on();
    model.use_try_on_layout().expect("the layout");
    let trying = model.trying_on().expect("still trying");
    assert!(trying.used_layout() && trying.layout_offer().is_none());
    assert_eq!(model.use_try_on_layout(), Err(TryOnError::NoLayout));

    let config = model.config().draft();
    let names: Vec<&str> = config["surface"]
        .as_array()
        .unwrap()
        .iter()
        .map(|surface| surface["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["top", "main-dock", "left-dock"]);
    // The Setup's screens are this machine's: the primary one, and the proposed monitor.
    assert_eq!(config["surface"][0]["monitor"], "primary");
    assert_eq!(config["surface"][2]["monitor"], "edid:SIDE");
    assert!(
        config["surface"][2].get("screen").is_none(),
        "no logical screen leaves"
    );
    // The Effect that waited for its Dock reaches both now.
    assert_eq!(
        effect(&model, "glow").unwrap()["scope"]["ids"],
        json!(["main-dock", "left-dock"])
    );
    // The layout restarts nothing: the Save relaunches the host alone with it.
    assert_eq!(model.pending_cost(), Some(Cost::Live));
    assert!(
        model
            .pending_changes()
            .iter()
            .all(|change| change.cost == Cost::Live)
    );
}

#[test]
fn a_setup_that_styles_its_surfaces_drafts_the_styles_and_goes_back_with_the_layout() {
    let mut model = model();
    let styled = analysis(json!({
        "format": 2, "id": "styled", "name": "Styled", "version": "1.0.0",
        "requires": { "config": 12 },
        "desktop": { "surfaces": [
            { "type": "bar", "name": "top", "screen": "main", "edge": "top", "look": "look-top" },
            { "type": "dock", "name": "dock-a", "screen": "main", "edge": "left" }
        ] },
        "looks": [{ "id": "look-top", "values": { "bar.background.grain.opacity": "0.3" } }],
        "screens": [{ "id": "main", "role": "primary" }]
    }));
    let plan = plan_try_on(&styled, &model);
    model.start_try_on(&plan);
    model.use_try_on_layout().expect("the layout");
    // The reference of the archive means nothing here: the style goes to a layer started on the
    // instance, and the Save gives it an identifier of its own.
    for surface in model.config().draft()["surface"].as_array().unwrap() {
        assert!(surface.get("look").is_none(), "{surface}");
    }
    assert_eq!(
        model.instance_style("top")["bar.background.grain.opacity"],
        "0.3"
    );
    assert!(model.instance_style("dock-a").is_empty());
    assert!(model.layers_dirty());
    // Go back takes the styles off with the layout.
    model.go_back().expect("go back");
    assert!(model.instance_style("top").is_empty());
    assert!(
        !model.has_pending_changes(),
        "{:?}",
        model.pending_changes()
    );
}

#[test]
fn a_layout_without_a_style_removes_the_style_its_namesake_had() {
    let mut model = model();
    model.set_instance_style(
        "top",
        [("bar.background.grain.opacity".to_owned(), "0.7".to_owned())].into(),
    );
    let plan = plan_try_on(&night_harbor(), &model);
    model.start_try_on(&plan);
    model.use_try_on_layout().expect("the layout");
    assert!(
        model.instance_style("top").is_empty(),
        "the Setup's `top` has none"
    );
    model.go_back().expect("go back");
    assert_eq!(
        model.instance_style("top")["bar.background.grain.opacity"],
        "0.7"
    );
}

#[test]
fn a_layout_that_drops_a_dock_removes_the_references_to_it() {
    let mut model = model();
    // The Effect `glow` targets `main-dock` today; Two Docks has no such Dock.
    let plan = plan_try_on(&two_docks(), &model);
    model.start_try_on(&plan);
    assert!(
        effect(&model, "glow").is_some(),
        "the live part leaves it alone"
    );
    model.use_try_on_layout().expect("the layout");
    assert!(
        effect(&model, "glow").is_none(),
        "an Effect that targets nothing is not kept: the core would refuse it"
    );
    // The sketch of what is drafted now.
    let sketch = LayoutSketch::of_config(model.registry(), model.config().draft());
    assert_eq!(sketch.summary(), "2 Docks");
    // And Go back brings it all back.
    let back = model.go_back().expect("go back");
    assert_eq!(back.kept, 0);
    assert!(effect(&model, "glow").is_some());
    assert!(!model.has_pending_changes());
}

#[test]
fn go_back_restores_exactly_what_try_on_wrote() {
    let (mut model, _) = tried_on();
    model.use_try_on_layout().expect("the layout");
    assert!(model.has_pending_changes());
    let back = model.go_back().expect("go back");
    assert_eq!(
        back,
        GoBack {
            restored: 8,
            kept: 0
        }
    );
    assert!(model.trying_on().is_none());
    assert!(
        !model.has_pending_changes(),
        "{:?}",
        model.pending_changes()
    );
    assert_eq!(model.config().draft(), model.config().baseline());
    assert_eq!(model.effects().draft(), model.effects().baseline());
    assert_eq!(model.composition().draft(), model.composition().active());
    assert_eq!(model.go_back(), None, "nothing left to go back from");
}

#[test]
fn go_back_leaves_the_drafts_the_user_had_and_the_ones_they_made_since() {
    let mut model = model();
    // Before the Try on: a draft of the user's own, on a piece the Setup also writes.
    model.composition_mut().set_layers(vec!["sep".into()]);
    model
        .config_mut()
        .edit(|config| config["defaults"]["dock"]["thickness"] = json!(72));
    let before = model.composition().draft().clone();
    let plan = plan_try_on(&night_harbor(), &model);
    model.start_try_on(&plan);
    // After the Try on: another edit of theirs, and a change to a piece the Setup wrote.
    model
        .config_mut()
        .edit(|config| config["defaults"]["bar"]["thickness"] = json!(50));
    model.config_mut().edit(|config| {
        config["surface"][0]["start"][1]["value_display"] = json!("radial_gauge");
    });
    let back = model.go_back().expect("go back");
    assert_eq!(back.kept, 1, "the option they changed again stays theirs");
    assert_eq!(
        model.composition().draft(),
        &before,
        "their own draft, not the baseline"
    );
    let config = model.config().draft();
    assert_eq!(config["defaults"]["dock"]["thickness"], 72);
    assert_eq!(config["defaults"]["bar"]["thickness"], 50);
    assert_eq!(
        config["surface"][0]["start"][1]["value_display"],
        "radial_gauge"
    );
    assert!(
        config["surface"][0]["start"][0].is_string(),
        "the clock is a clock again"
    );
    assert_eq!(
        config["defaults"]["modules"]["cpu"]["value_display"],
        "percentage"
    );
    assert_eq!(model.effects().draft(), model.effects().baseline());
}

#[test]
fn trying_another_setup_goes_back_from_the_first_and_keep_is_the_save() {
    let (mut model, _) = tried_on();
    model.try_on_setup(&look_only());
    assert_eq!(model.trying_on().unwrap().setup().id, "look");
    // Nothing of Night Harbor is left: no Effect, no option, no layout.
    assert_eq!(model.effects().draft(), model.effects().baseline());
    assert_eq!(model.config().draft(), model.config().baseline());
    assert_eq!(model.composition().draft().base.as_deref(), Some("nord"));

    // `Keep` is the Save: once nothing is pending, the Try on is over.
    model.discard_all();
    assert!(model.trying_on().is_none());
    assert_eq!(
        model.go_back(),
        None,
        "going back after a save would undo a save"
    );
    // A new snapshot drops it too.
    let (mut model, _) = tried_on();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config-2".to_owned(),
            config: config(),
            registry: registry_json(),
            appearance: appearance(),
            effects: effects(),
        })
        .unwrap();
    assert!(model.trying_on().is_none());
    // And `keep_try_on` forgets it explicitly, drafts untouched.
    let (mut model, _) = tried_on();
    model.keep_try_on();
    assert!(model.trying_on().is_none());
    assert!(model.has_pending_changes());
}

#[test]
fn use_it_too_needs_a_try_on_and_a_layout() {
    let mut model = model();
    assert_eq!(model.use_try_on_layout(), Err(TryOnError::NotTrying));
    let plan = plan_try_on(&look_only(), &model);
    model.start_try_on(&plan);
    assert_eq!(model.use_try_on_layout(), Err(TryOnError::NoLayout));
    assert!(model.trying_on().is_some(), "still trying on");
}

// ---------------------------------------------------------------------------------------------
// A Setup is taken whole: Try on, Go back, Keep (the mockup)
// ---------------------------------------------------------------------------------------------

fn saved() -> Value {
    json!({
        "status": "saved",
        "revision": "sha256:config-new",
        "appearance_revision": "rev-new",
        "restart_required": true,
    })
}

fn surface_names_of(model: &SettingsModel) -> Vec<String> {
    model.config().draft()["surface"]
        .as_array()
        .unwrap()
        .iter()
        .map(|surface| surface["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn try_on_takes_the_setup_whole_and_go_back_gives_the_desktop_back() {
    let mut model = model();
    let composition_before = model.composition().draft().clone();
    model.try_on_whole(&night_harbor());
    let trying = model.trying_on().expect("trying on");
    assert!(trying.used_layout() && trying.layout_offer().is_none());
    assert_eq!(surface_names_of(&model), ["top", "main-dock", "left-dock"]);
    assert_eq!(model.composition().draft().base.as_deref(), Some("nord"));
    // The look is live, the layout shows at the Save only, which relaunches the host alone with it:
    // nothing restarts the shell.
    assert!(model.config_applies_live());
    assert_eq!(model.pending_cost(), Some(Cost::Live));

    let back = model.go_back().expect("go back");
    assert_eq!(back.kept, 0);
    assert_eq!(surface_names_of(&model), ["top", "main-dock"]);
    assert_eq!(model.config().draft(), model.config().baseline());
    assert_eq!(model.effects().draft(), model.effects().baseline());
    assert_eq!(model.composition().draft(), &composition_before);
    assert!(
        !model.has_pending_changes(),
        "{:?}",
        model.pending_changes()
    );
    assert!(model.trying_on().is_none());
}

#[test]
fn a_setup_without_a_layout_is_tried_on_whole_all_the_same() {
    let mut model = model();
    model.try_on_whole(&look_only());
    let trying = model.trying_on().expect("trying on");
    assert!(!trying.used_layout());
    assert_eq!(model.composition().draft().base.as_deref(), Some("nord"));
    model.go_back().expect("go back");
    assert!(!model.has_pending_changes());
}

#[test]
fn keep_groups_the_changes_by_object_with_a_box_per_group() {
    let mut model = model();
    model.try_on_whole(&night_harbor());
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    let groups: Vec<&str> = recap.groups().iter().map(|(group, _)| *group).collect();
    assert!(groups.contains(&DESKTOP), "{groups:?}");
    // One group per object, named by the object.
    assert!(
        groups.contains(&"Bar top") && groups.contains(&"main-dock"),
        "{groups:?}"
    );
    for group in &groups {
        assert_eq!(recap.group_state(&kept, group), GroupState::All);
    }
    // One change out of a group: a dash.
    let desk = recap
        .groups()
        .into_iter()
        .find(|(g, _)| *g == DESKTOP)
        .unwrap()
        .1;
    assert!(desk.len() > 1, "the whole desktop has several changes");
    kept.set(&recap, &desk[0].id, false);
    assert_eq!(recap.group_state(&kept, DESKTOP), GroupState::Some);
    // A click on a dash checks it all, a click on a checked box unchecks it all.
    kept.toggle_group(&recap, DESKTOP);
    assert_eq!(recap.group_state(&kept, DESKTOP), GroupState::All);
    kept.toggle_group(&recap, DESKTOP);
    assert_eq!(recap.group_state(&kept, DESKTOP), GroupState::None);
    assert_eq!(recap.group_count(&kept, DESKTOP).0, 0);
    assert!(recap.left_out(&kept) >= desk.len());
}

#[test]
fn keep_with_a_group_unchecked_saves_the_rest_and_the_group_comes_back_as_before() {
    let mut model = model();
    model.try_on_whole(&night_harbor());
    let recap = model.recap();
    // Leave the Status bar out: the other objects are kept.
    let group = "Bar top";
    let mut kept = Kept::all(&recap);
    kept.set_group(&recap, group, false);
    // (The Effect of the fixture declares no parameter, so the core would refuse it: left out too.)
    kept.set_group(&recap, "Effects", false);
    assert_eq!(recap.group_state(&kept, group), GroupState::None);
    assert_eq!(recap.group_state(&kept, DESKTOP), GroupState::All);
    assert!(recap.left_out(&kept) > 0);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    // The Status bar that was left out is as it was in what is sent; the new Dock is in it.
    let sent = request.params().config.as_ref().unwrap();
    assert_eq!(sent["surface"][0], model.config().baseline()["surface"][0]);
    let names: Vec<&str> = sent["surface"]
        .as_array()
        .unwrap()
        .iter()
        .map(|surface| surface["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"left-dock"), "{names:?}");
    assert!(matches!(
        model.apply_save_response(&request, &saved()).unwrap(),
        SaveOutcome::Saved(_)
    ));
    // What was left out is a draft still; Keep gives it back as it was: nothing stays pending.
    assert!(model.has_pending_changes());
    model.discard_all();
    model.keep_try_on();
    assert!(!model.has_pending_changes());
    assert!(model.trying_on().is_none());
    // The checked changes are the desktop now: the Dock and the Theme of the Setup. The Status bar
    // that was left out is as it was.
    assert!(surface_names_of(&model).contains(&"left-dock".to_owned()));
    assert_eq!(
        model.config().draft()["surface"][0],
        model.config().baseline()["surface"][0]
    );
    assert_eq!(model.composition().active().base.as_deref(), Some("nord"));
}

// ---------------------------------------------------------------------------------------------
// Remix
// ---------------------------------------------------------------------------------------------

#[test]
fn a_theme_from_a_setup_makes_the_shared_desktop_a_remix_of_it() {
    let model = model();
    // `my-gloof` is a copy of `harbor-night`, which came with the Setup `harbor`.
    let remix = model.remix_of().expect("a remix");
    assert_eq!(
        (
            remix.id.as_str(),
            remix.name.as_str(),
            remix.author.as_deref()
        ),
        ("harbor", "Harbor", Some("Joe"))
    );
    let share = model.share_draft();
    assert_eq!(share.remix_of, Some(remix));
    assert!(share.include_desktop && !share.keep && share.name.is_empty());

    // A Setup that left the library: the id stays, the name is the id.
    let mut gone = model;
    gone.adopt_setups(&json!([]));
    let remix = gone.remix_of().expect("still a remix");
    assert_eq!(
        (remix.id.as_str(), remix.name.as_str(), remix.author),
        ("harbor", "harbor", None)
    );

    // Themes that came from nowhere: no remix.
    let mut plain = serde_json::from_value::<Value>(appearance()).unwrap();
    plain["library"]["themes"][1]["provenance"] = json!({ "source": "duplicate", "item": "nord" });
    let mut model = self::model();
    model.adopt_appearance(&plain, None).unwrap();
    assert_eq!(model.remix_of(), None);
    // `setup:<id>` reads too, on a layer.
    plain["library"]["themes"][4]["provenance"] = json!({ "source": "setup:dusk" });
    model.adopt_appearance(&plain, None).unwrap();
    assert_eq!(model.remix_of().unwrap().id, "dusk");
}

#[test]
fn share_counts_the_drafts_it_leaves_out() {
    let mut model = model();
    assert_eq!(model.unsaved_for_share(), 0);
    model
        .config_mut()
        .edit(|config| config["defaults"]["bar"]["thickness"] = json!(50));
    model.composition_mut().set_layers(vec![]);
    assert_eq!(model.unsaved_for_share(), 2);
}

// ---------------------------------------------------------------------------------------------
// What a Setup contains, and what its Try on changes
// ---------------------------------------------------------------------------------------------

#[test]
fn a_setup_says_what_it_contains_by_name_and_leaves_out_what_nothing_provides() {
    let model = model();
    // The card has the analysis alone, and no package known missing: the Library's names, and the
    // identifier made readable for what the Library has no name for.
    let contents = SetupContents::of(&model, &night_harbor(), &[]);
    assert_eq!(contents.theme.as_deref(), Some("Nord"));
    assert_eq!(contents.layers, ["Dock primary frame", "Gone"]);
    assert_eq!(contents.effects, ["Dock magnification", "Glow", "Ghost"]);
    assert_eq!((contents.bars, contents.docks), (1, 2));
    assert_eq!(
        contents.sentence(),
        "Theme Nord · 2 Layers · 3 Effects · 1 Bar, 2 Docks"
    );
    assert_eq!(
        contents.names().as_deref(),
        Some("Layers: Dock primary frame, Gone · Effects: Dock magnification, Glow, Ghost")
    );

    // The plan knows what this machine lacks: `gone` and `ghost` are left out, like Try on leaves
    // them out, and the sentence does not name what is not applied.
    let plan = plan_try_on(&night_harbor(), &model);
    assert_eq!(
        plan.contents.sentence(),
        "Theme Nord · Layer Dock primary frame · 2 Effects · 1 Bar, 2 Docks"
    );

    // The core can say it too, in the analysis (the card has no plan).
    let mut analysis = night_harbor();
    analysis.packages = serde_json::from_value(json!([
        { "kind": "layer", "id": "gone", "source": "missing" },
        { "kind": "effect", "id": "ghost", "source": "missing" },
        { "kind": "layer", "id": "frame", "source": "installed" }
    ]))
    .expect("packages");
    assert_eq!(
        SetupContents::of(&model, &analysis, &[]).sentence(),
        "Theme Nord · Layer Dock primary frame · 2 Effects · 1 Bar, 2 Docks"
    );

    // A look only has no Effect and no layout part; a layout only has nothing else.
    assert_eq!(
        plan_try_on(&look_only(), &model).contents.sentence(),
        "Theme Nord · Layer Dock primary frame"
    );
    assert_eq!(
        plan_try_on(&two_docks(), &model).contents.sentence(),
        "2 Docks"
    );
    assert!(
        plan_try_on(&analysis_without_anything(), &model)
            .contents
            .is_empty()
    );
}

fn analysis_without_anything() -> SetupAnalysis {
    analysis(json!({ "format": 1, "id": "plain", "name": "Plain", "version": "1.0.0" }))
}

#[test]
fn the_band_says_what_changes_on_this_desktop_from_the_plan_alone() {
    let mut model = model();
    // The look: the Theme changes (my-gloof to nord), and the layers (two to one).
    let plan = plan_try_on(&look_only(), &model);
    assert_eq!(
        plan.changes_line(false).as_deref(),
        Some("Changes your Theme and 1 Layer. Your layout stays.")
    );
    // The desktop already is that: nothing is written, the band has another message for it.
    model.start_try_on(&plan);
    assert_eq!(plan_try_on(&look_only(), &model).changes_line(false), None);

    // A layout alone changes nothing until it is taken; once taken it is a change.
    let model = self::model();
    let plan = plan_try_on(&two_docks(), &model);
    assert!(plan.layout.is_some());
    assert_eq!(plan.changes_line(false), None);
    assert_eq!(
        plan.changes_line(true).as_deref(),
        Some("Changes your layout when you keep it.")
    );

    // The whole of Night Harbor: Theme, one layer, the Effects with a Surface to reach, the options.
    let plan = plan_try_on(&night_harbor(), &model);
    let line = plan.changes_line(false).expect("a change");
    assert!(
        line.starts_with("Changes your Theme, 1 Layer, 2 Effects and ")
            && line.contains("Module option")
            && line.ends_with(". Your layout stays."),
        "{line}"
    );
    let taken = plan.changes_line(true).expect("a change");
    assert!(
        taken.starts_with("Changes your Theme, 1 Layer, 2 Effects and ")
            && taken.ends_with(" now, and your layout when you keep it."),
        "{taken}"
    );
    assert!(!taken.contains("Your layout stays"), "{taken}");
}
