//! Settings state: drafts, cost, `settings.save` requests, responses, route. The cases
//! take up those of `settings.test.js` of the old Settings (since removed: save, discard,
//! conflict, live only, restart; the line references are given before each test).

use loof_settings_model::carve::{Face, Object, Selection};
use loof_settings_model::config_schema::ConfigScope;
use loof_settings_model::drafts::EffectImport;
use loof_settings_model::nav::{self, ObjectKind};
use loof_settings_model::route::legacy::Landing;
use loof_settings_model::route::{
    Element, InstanceTab, LibraryTab, ObjectTarget, Root, Route, Router,
};
use loof_settings_model::save::{SaveBlocker, SaveOutcome, SaveScope, SaveTarget};
use loof_settings_model::state::{DocumentActivity, OpenDocumentError};
use loof_settings_model::{Cost, Entry, ParamError, SaveLabel, SettingsModel, Snapshot};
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

fn set_config(model: &mut SettingsModel, pointer: &str, value: Value) {
    model.config_mut().edit(|draft| {
        *draft.pointer_mut(pointer).expect("existing path") = value;
    });
}

/// What still restarts the shell: an option of an installed Module, which the registry does not
/// declare live. No built-in setting needs a restart any more.
fn add_an_installed_module_with_an_option(model: &mut SettingsModel) {
    set_config(
        model,
        "/surface/1/center",
        json!([{ "type": "installed-gauge", "face": "round" }]),
    );
}

fn entries(model: &SettingsModel) -> Vec<(Entry, Cost, usize)> {
    model
        .pending_changes()
        .into_iter()
        .map(|change| (change.entry, change.cost, change.count))
        .collect()
}

// -------------------------------------------------------------------------------------------
// settings.test.js:189 — configSchemaFromRegistry
// -------------------------------------------------------------------------------------------

#[test]
fn config_schema_reconstructs_the_pre_registry_shape_from_the_real_registry() {
    let model = model();
    let schema = model.config_schema();
    // + the 9 Bar Modules.
    assert_eq!(schema.modules.len(), 26);
    // + 5 module `click` options, + 5 `launcher.*` and `modules.start.click`,
    // + 3 systray Flyout layout options and 3 calendar options of the Date & time
    // Module, the overflow of the Flyout list, and the thumbnails of the window
    // previews, the 4 options of the Microphone Module, the 6 of the Media Module, the 3 of the
    // Windows Update Module, the 3 of the Privacy Module, the 3 of the Keyboard
    // language Module, the 6 options of the GPU Module, the 3 of the Bluetooth Module, the 3 of the
    // Brightness Module, the 6 of the Weather Module and the 6 of
    // the timer of the Date & time Module, and the 16 popup alignments. Minus
    // `bar.look` and `dock.look`, which left the registry (the style of an instance is
    // a layer that targets it now).
    // + 2 for Gloofy: what a left and a right click open.
    // + 2 for the standby of a Status bar and a Dock, `enabled` per surface.
    // + 2 for a Dock above or under the windows, `on_top` as a default and per surface.
    // + 8 for the auto-hide of a Status bar, 4 as defaults and 4 per surface.
    // - 11 for the Module options nothing read any more, which left the registry.
    assert_eq!(schema.params.len(), 186);
    assert_eq!(schema.module_catalog(Some("bar")).len(), 26);
    assert_eq!(schema.module_catalog(Some("dock")).len(), 11);
    // `modules.tray`'s real type is carried on the node's `key`, not its id.
    assert!(
        schema
            .module_catalog(Some("bar"))
            .iter()
            .any(|module| module.type_name == "systray")
    );
    assert_eq!(schema.module_definition("systray").unwrap().label, "Tray");
    // A shared key is two registry rows, each with its own applies_to and default.
    let surface_edges = schema.params_in(ConfigScope::Surface, |param| {
        param.key.as_deref() == Some("edge")
    });
    assert_eq!(surface_edges.len(), 2);
    assert_eq!(
        schema.surface_parameter("bar", "edge").unwrap().default,
        "top"
    );
    assert_eq!(
        schema.surface_parameter("dock", "edge").unwrap().default,
        "bottom"
    );
    // `key = "type"` has no registry param at all.
    assert!(
        schema
            .params_in(ConfigScope::Surface, |param| param.key.as_deref()
                == Some("type"))
            .is_empty()
    );
    // `editor = "visual"` (pre-registry) <- `widget = "visual"` (registry).
    assert!(
        schema
            .module_parameter("systray", "overflow_mode")
            .unwrap()
            .visual_editor
    );
    // The former size of a popup is no option any more.
    assert!(schema.module_parameter("notifications", "width").is_none());
}

// -------------------------------------------------------------------------------------------
// Snapshot adoption
// -------------------------------------------------------------------------------------------

#[test]
fn a_snapshot_loads_three_clean_drafts_and_the_active_composition() {
    let model = model();
    assert!(!model.has_pending_changes());
    assert!(model.pending_changes().is_empty());
    assert_eq!(model.save_label(), None);
    assert_eq!(model.config().revision(), Some("sha256:config-old"));
    assert_eq!(model.theme().document_id(), Some("gloof"));
    assert_eq!(model.theme().revision(), Some("rev-gloof"));
    assert_eq!(model.theme().name(), "Gloof");
    assert_eq!(model.effects().revision(), Some("sha256:effects-before"));
    assert!(model.effects().is_available());
    assert_eq!(model.composition().active().base.as_deref(), Some("gloof"));
    assert_eq!(model.composition().active().layers, ["wide-dock"]);
    assert!(!model.composition().is_dirty());
}

#[test]
fn a_new_snapshot_keeps_the_edited_document_when_it_still_exists() {
    let mut model = model();
    model.open_document("violet").unwrap();
    model.adopt_snapshot(&snapshot()).unwrap();
    assert_eq!(model.theme().document_id(), Some("violet"));

    // A vanished document falls back to the active base Theme.
    model.open_document("violet").unwrap();
    let mut without_violet = snapshot();
    without_violet.appearance["library"]["themes"]
        .as_array_mut()
        .unwrap()
        .retain(|theme| theme["id"] != "violet");
    model.adopt_snapshot(&without_violet).unwrap();
    assert_eq!(model.theme().document_id(), Some("gloof"));
}

// -------------------------------------------------------------------------------------------
// Cost per section
// -------------------------------------------------------------------------------------------

#[test]
fn the_cost_of_each_section_follows_adr_306() {
    for entry in [
        Entry::StatusBars,
        Entry::Docks,
        Entry::Launcher,
        Entry::ModuleDefaults,
        Entry::Advanced,
    ] {
        assert_eq!(entry.cost(), Cost::Restart, "{entry:?}");
    }
    for entry in [Entry::Theme, Entry::Effects] {
        assert_eq!(entry.cost(), Cost::Live, "{entry:?}");
    }
    assert_eq!(
        Element::Library {
            tab: LibraryTab::Themes,
            item: None
        }
        .page_cost(),
        Some(Cost::Immediate)
    );
    assert_eq!(Element::Advanced.page_cost(), Some(Cost::Restart));
    assert_eq!(Element::Overview.page_cost(), None);
    assert_eq!(Element::Updates.page_cost(), None);
    assert_eq!(Cost::Restart.marker(), "↻");
    assert_eq!(Cost::Live.marker(), "◐");
    assert_eq!(Cost::Immediate.marker(), "⚡");
}

#[test]
fn config_changes_are_attributed_to_the_entry_that_owns_the_path() {
    let mut model = model();
    set_config(&mut model, "/surface/0/edge", json!("bottom"));
    set_config(&mut model, "/defaults/dock/thickness", json!(72));
    set_config(
        &mut model,
        "/defaults/modules/clock/format",
        json!("HH:mm:ss"),
    );
    set_config(&mut model, "/hide_taskbar", json!(false));
    assert_eq!(
        entries(&model),
        [
            (Entry::StatusBars, Cost::Restart, 1),
            (Entry::Docks, Cost::Restart, 1),
            (Entry::ModuleDefaults, Cost::Restart, 1),
            (Entry::Advanced, Cost::Restart, 1),
        ]
    );
    let paths: Vec<String> = model.config_changes().into_iter().map(|c| c.path).collect();
    assert_eq!(
        paths,
        [
            "defaults.dock.thickness",
            "defaults.modules.clock.format",
            "hide_taskbar",
            "surface[top].edge",
        ]
    );
}

#[test]
fn surfaces_compare_by_name_so_a_removal_does_not_shift_every_following_instance() {
    let mut model = model();
    model.config_mut().edit(|draft| {
        let surfaces = draft["surface"].as_array_mut().unwrap();
        surfaces.insert(
            0,
            json!({ "type": "bar", "name": "extra", "edge": "top", "start": [], "center": [], "end": [] }),
        );
    });
    // An instance added at the front: a single change, not a shift of all the following ones. It
    // restarts nothing: the Save relaunches the host alone.
    assert_eq!(entries(&model), [(Entry::StatusBars, Cost::Live, 1)]);

    model.config_mut().edit(|draft| {
        draft["surface"]
            .as_array_mut()
            .unwrap()
            .retain(|s| s["name"] != "main-dock");
    });
    assert_eq!(
        entries(&model),
        [
            (Entry::StatusBars, Cost::Live, 1),
            (Entry::Docks, Cost::Live, 1)
        ]
    );
}

#[test]
fn a_zone_that_differs_counts_as_one_change_however_many_modules_moved() {
    let mut model = model();
    model.config_mut().edit(|draft| {
        draft["surface"][0]["start"] = json!(["clock", "cpu", "ram"]);
    });
    assert_eq!(model.config_changes().len(), 1);
    assert_eq!(model.config_changes()[0].path, "surface[top].start");
}

#[test]
fn theme_composition_and_effects_are_live_and_save_stays_a_plain_save() {
    let mut model = model();
    let changed = model
        .theme()
        .values()
        .clone()
        .into_iter()
        .chain([("shape.radius".to_owned(), "12px".to_owned())])
        .collect();
    model.theme_mut().set_values(changed);
    model.composition_mut().toggle_layer("wide-dock");
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    assert_eq!(
        entries(&model),
        [
            // one modified value + one composition (the layers)
            (Entry::Theme, Cost::Live, 2),
            (Entry::Effects, Cost::Live, 1),
        ]
    );
    assert_eq!(model.pending_cost(), Some(Cost::Live));
    assert_eq!(model.save_label(), Some(SaveLabel::Save));
    assert_eq!(SaveLabel::Save.text(), "Save");
}

#[test]
fn the_save_button_announces_the_restart_as_soon_as_the_configuration_changes() {
    let mut model = model();
    // Renaming an object needs no restart: the host alone is relaunched.
    set_config(&mut model, "/surface/1/name", json!("side-dock"));
    assert_eq!(model.save_label(), Some(SaveLabel::Save));
    add_an_installed_module_with_an_option(&mut model);
    assert_eq!(model.save_label(), Some(SaveLabel::SaveAndRestart));
    assert_eq!(SaveLabel::SaveAndRestart.text(), "Save and restart");
    assert_eq!(model.pending_cost(), Some(Cost::Restart));

    model.composition_mut().set_base("violet");
    assert_eq!(model.save_label(), Some(SaveLabel::SaveAndRestart));
}

fn model_with_dock_center(center: Value) -> SettingsModel {
    let mut model = SettingsModel::new();
    let mut snapshot = snapshot();
    snapshot.config["surface"][1]["center"] = center;
    model.adopt_snapshot(&snapshot).expect("valid snapshot");
    model
}

/// A Module option the registry declares live is saved without a restart; anything beside
/// it brings the restart back.
#[test]
fn a_live_module_option_is_saved_without_a_restart() {
    let mut model = model();
    set_config(
        &mut model,
        "/surface/1/center",
        json!([{ "type": "applications", "preview_layout": "grid" }]),
    );
    // The zone held nothing: the Module itself is new, and comes without a restart too.
    assert!(model.config_applies_live());
    assert_eq!(model.save_label(), Some(SaveLabel::Save));

    let mut model = model_with_dock_center(json!([{ "type": "applications" }]));
    set_config(
        &mut model,
        "/surface/1/center",
        json!([{ "type": "applications", "preview_layout": "grid" }]),
    );
    assert!(model.config_applies_live());
    assert_eq!(model.pending_cost(), Some(Cost::Live));
    assert_eq!(model.save_label(), Some(SaveLabel::Save));
    assert_eq!(model.pending_changes()[0].cost, Cost::Live);

    // Renaming an object beside it needs no restart either; an option of an
    // installed Module does.
    set_config(&mut model, "/surface/1/name", json!("side-dock"));
    assert!(model.config_applies_live());
    set_config(
        &mut model,
        "/surface/0/center",
        json!([{ "type": "installed-gauge", "face": "round" }]),
    );
    assert!(!model.config_applies_live());
    assert_eq!(model.save_label(), Some(SaveLabel::SaveAndRestart));
}

/// A page that shows live options says so in its marker, the others keep the single ↻.
#[test]
fn a_page_holds_live_options_when_it_shows_a_module_that_has_some() {
    let dock = |name: &str| {
        Element::Docks(Some(ObjectTarget::Instance {
            name: name.to_owned(),
            tab: InstanceTab::Modules,
        }))
    };
    let model = model_with_dock_center(json!([{ "type": "applications" }]));
    assert!(model.page_holds_live_options(&dock("main-dock")));
    assert!(
        model.page_holds_live_options(&Element::ModuleDefaults(Some("applications".to_owned())))
    );
    // The Bar holds a clock only, but its Modules come and go without a restart; the
    // Module defaults of the clock have no live option, and the type Defaults show no Module.
    let bar = Element::StatusBars(Some(ObjectTarget::Instance {
        name: "top".to_owned(),
        tab: InstanceTab::Modules,
    }));
    assert!(model.page_holds_live_options(&bar));
    assert!(!model.page_holds_live_options(&Element::ModuleDefaults(Some("clock".to_owned()))));
    assert!(!model.page_holds_live_options(&Element::Docks(Some(ObjectTarget::All))));
    assert!(!model.page_holds_live_options(&dock("missing")));
}

// -------------------------------------------------------------------------------------------
// Discard (settings.test.js:2096, 2460, per-section discard)
// -------------------------------------------------------------------------------------------

#[test]
fn discard_all_returns_every_draft_to_its_baseline() {
    let mut model = model();
    set_config(&mut model, "/hide_taskbar", json!(false));
    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), "20px".to_owned())].into());
    model.theme_mut().set_name("Renamed");
    model.composition_mut().set_base("violet");
    model.effects_mut().stage_import(EffectImport {
        effect_id: "outline".into(),
        filename: "outline.gloof-effect".into(),
        archive_base64: "UEsDBA==".into(),
    });
    model
        .effects_mut()
        .edit(|content| content.assignments.clear());
    assert!(model.has_pending_changes());

    model.discard_all();
    assert!(!model.has_pending_changes());
    assert_eq!(model.config().draft(), &config());
    assert_eq!(model.theme().name(), "Gloof");
    assert_eq!(model.composition().draft().base.as_deref(), Some("gloof"));
    assert!(model.effects().imports().is_empty());
    assert_eq!(model.effects().draft().assignments.len(), 1);
}

#[test]
fn discard_by_entry_restores_only_that_subtree() {
    let mut model = model();
    set_config(&mut model, "/surface/0/edge", json!("bottom"));
    set_config(&mut model, "/defaults/dock/thickness", json!(72));
    set_config(
        &mut model,
        "/defaults/modules/clock/format",
        json!("HH:mm:ss"),
    );
    set_config(&mut model, "/hide_taskbar", json!(false));
    model.config_mut().edit(|draft| {
        draft["surface"].as_array_mut().unwrap().push(json!({
            "type": "dock", "name": "second-dock", "start": [], "center": [], "end": []
        }));
    });

    model.discard_entry(Entry::Docks);
    let kinds: Vec<Entry> = model.pending_changes().iter().map(|c| c.entry).collect();
    assert_eq!(
        kinds,
        [Entry::StatusBars, Entry::ModuleDefaults, Entry::Advanced]
    );
    assert_eq!(model.config().draft()["defaults"]["dock"]["thickness"], 60);
    assert_eq!(
        model.config().draft()["surface"].as_array().unwrap().len(),
        2
    );

    model.discard_entry(Entry::ModuleDefaults);
    model.discard_entry(Entry::Advanced);
    model.discard_entry(Entry::StatusBars);
    assert!(!model.config().is_dirty());
    assert_eq!(model.config().draft(), &config());
}

#[test]
fn discarding_a_removed_instance_brings_it_back_in_place() {
    let mut model = model();
    model.config_mut().edit(|draft| {
        draft["surface"]
            .as_array_mut()
            .unwrap()
            .retain(|s| s["name"] != "top");
    });
    assert_eq!(entries(&model), [(Entry::StatusBars, Cost::Live, 1)]);
    model.discard_entry(Entry::StatusBars);
    assert_eq!(model.config().draft(), &config());
}

#[test]
fn discarding_the_theme_entry_restores_the_document_and_the_composition_but_not_the_effects() {
    let mut model = model();
    model.theme_mut().set_description("A new description");
    model.composition_mut().toggle_layer("wide-dock");
    model
        .effects_mut()
        .edit(|content| content.assignments.clear());
    model.discard_entry(Entry::Theme);
    assert!(!model.theme().is_dirty());
    assert!(!model.composition().is_dirty());
    assert!(model.effects().is_dirty());
    assert_eq!(entries(&model), [(Entry::Effects, Cost::Live, 1)]);
}

// -------------------------------------------------------------------------------------------
// settings.save requests
// -------------------------------------------------------------------------------------------

#[test]
fn the_full_request_carries_every_modified_draft_in_the_core_format() {
    let mut model = model();
    set_config(&mut model, "/hide_taskbar", json!(false));
    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), "9px".to_owned())].into());
    model.theme_mut().set_description("Updated");
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    model.effects_mut().stage_import(EffectImport {
        effect_id: "outline".into(),
        filename: "outline.gloof-effect".into(),
        archive_base64: "UEsDBA==".into(),
    });
    model.effects_mut().stage_deletion("old");
    model.composition_mut().set_base("violet");

    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(request.method(), "settings.save");
    let mut expected_config = config();
    expected_config["hide_taskbar"] = json!(false);
    assert_eq!(
        request.params_value(),
        json!({
            "config_changed": true,
            "expected_revision": "sha256:config-old",
            "config": expected_config,
            "appearance": {
                "theme_id": "gloof",
                "expected_revision": "rev-gloof",
                "values": { "shape.radius": "9px" },
                "name": "Gloof",
                "description": "Updated"
            },
            "effects": {
                "expected_revision": "sha256:effects-before",
                "assignments": [{ "effect": "glow", "enabled": false, "scope": { "kind": "all_docks" } }],
                "imports": [{ "filename": "outline.gloof-effect", "archive_base64": "UEsDBA==" }],
                "deletions": ["old"]
            },
            "composition": { "base": "violet" }
        })
    );
    assert!(request.sends_config());
}

#[test]
fn a_live_only_request_sends_no_config_and_asks_for_no_restart() {
    let mut model = model();
    // A configuration that needs a restart (no built-in setting does any more).
    add_an_installed_module_with_an_option(&mut model);
    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), "9px".to_owned())].into());

    let request = model.build_save(SaveScope::LiveOnly).unwrap();
    let params = request.params_value();
    assert_eq!(params["config_changed"], false);
    assert!(params.get("config").is_none());
    assert!(params.get("expected_revision").is_none());
    assert!(params.get("appearance").is_some());
    assert!(!request.sends_config());

    let response = json!({
        "status": "saved", "saved": true, "revision": "sha256:config-old",
        "appearance_revision": "rev-gloof-2",
        "appearance_values": { "shape.radius": "9px" },
        "restart_required": false, "issues": []
    });
    let outcome = model.apply_save_response(&request, &response).unwrap();
    let SaveOutcome::Saved(report) = outcome else {
        panic!("expected Saved");
    };
    assert!(!report.restart_required);
    assert!(report.theme_saved && !report.config_saved);
    // The configuration stays a draft, with its original baseline and revision.
    assert!(model.config().is_dirty());
    assert_eq!(model.config().revision(), Some("sha256:config-old"));
    assert_eq!(model.config().baseline(), &config());
    assert!(!model.theme().is_dirty());
    assert_eq!(model.theme().revision(), Some("rev-gloof-2"));
    assert_eq!(model.save_label(), Some(SaveLabel::SaveAndRestart));
}

#[test]
fn a_request_with_nothing_in_scope_is_refused_before_any_rpc() {
    let mut model = model();
    assert_eq!(
        model.build_save(SaveScope::All).unwrap_err().blockers,
        [SaveBlocker::NothingToSave]
    );
    set_config(&mut model, "/hide_taskbar", json!(false));
    assert_eq!(
        model.build_save(SaveScope::LiveOnly).unwrap_err().blockers,
        [SaveBlocker::NothingToSave]
    );
}

// settings.test.js:3984 — an Appearance-only Save patches tokens without requesting a restart.
#[test]
fn an_appearance_only_save_sends_the_exact_params_and_requests_no_restart() {
    let mut model = model();
    model.open_document("violet").unwrap();
    model.theme_mut().set_values(
        [
            ("palette.primary.500".to_owned(), "#123456".to_owned()),
            ("shape.radius".to_owned(), "9px".to_owned()),
        ]
        .into(),
    );
    model.theme_mut().set_description("Updated live Theme.");

    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value(),
        json!({
            "config_changed": false,
            "appearance": {
                "theme_id": "violet",
                "expected_revision": "rev-violet",
                "values": { "palette.primary.500": "#123456", "shape.radius": "9px" },
                "name": "Violet",
                "description": "Updated live Theme."
            }
        })
    );
    let outcome = model
        .apply_save_response(
            &request,
            &json!({
                "status": "saved", "revision": "sha256:config", "appearance_revision": "sha256:theme-new",
                "appearance_description": "Updated live Theme.",
                "appearance_values": { "palette.primary.500": "#123456", "shape.radius": "9px" },
                "restart_required": false, "issues": []
            }),
        )
        .unwrap();
    assert!(matches!(&outcome, SaveOutcome::Saved(report) if !report.restart_required));
    assert_eq!(model.theme().revision(), Some("sha256:theme-new"));
    assert!(!model.theme().is_dirty());
    // The library follows: the revision and the values of the saved Theme.
    let entry = model.library().unwrap().theme("violet").unwrap();
    assert_eq!(entry.revision.as_deref(), Some("sha256:theme-new"));
    assert_eq!(entry.values["shape.radius"], "9px");
    assert_eq!(entry.description.as_deref(), Some("Updated live Theme."));
}

// settings.test.js:3961 — a saved draft automatically requests restart when the core requires it.
#[test]
fn a_saved_configuration_reports_the_restart_the_core_asks_for() {
    let mut model = model();
    set_config(&mut model, "/surface/1/edge", json!("top"));
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params().expected_revision.as_deref(),
        Some("sha256:config-old")
    );

    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "revision": "sha256:new", "restart_required": true, "issues": [] }),
        )
        .unwrap();
    let SaveOutcome::Saved(report) = outcome else {
        panic!("expected Saved");
    };
    assert!(
        report.restart_required,
        "to be announced by the button, never silently"
    );
    assert!(report.config_saved);
    assert_eq!(model.config().revision(), Some("sha256:new"));
    assert!(!model.config().is_dirty());
    assert_eq!(model.config().baseline()["surface"][1]["edge"], "top");
}

// settings.test.js:2158 — an Effects-only Save submits the archive and adopts the revision.
#[test]
fn an_effects_only_save_submits_the_archive_and_adopts_the_committed_revision() {
    let mut model = model();
    model.effects_mut().edit(|content| {
        content
            .effects
            .push(json!({ "id": "outline", "name": "Outline" }));
        content.assignments.push(
            json!({ "effect": "outline", "enabled": true, "scope": { "kind": "all_docks" } }),
        );
    });
    model.effects_mut().stage_import(EffectImport {
        effect_id: "outline".into(),
        filename: "outline.gloof-effect".into(),
        archive_base64: "UEsDBA==".into(),
    });
    let request = model.build_save(SaveScope::All).unwrap();
    let params = request.params_value();
    assert_eq!(params["config_changed"], false);
    assert_eq!(
        params["effects"]["expected_revision"],
        "sha256:effects-before"
    );
    assert_eq!(
        params["effects"]["imports"],
        json!([{ "filename": "outline.gloof-effect", "archive_base64": "UEsDBA==" }])
    );

    let committed = json!({
        "revision": "sha256:effects-after",
        "effects": [{ "id": "glow" }, { "id": "outline" }],
        "assignments": params["effects"]["assignments"],
        "surfaces": [{ "id": "dock-main", "kind": "dock" }],
        "import_warnings": ["a free selector was dropped"]
    });
    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "revision": "sha256:config", "restart_required": false,
                     "effects": committed, "issues": [] }),
        )
        .unwrap();
    let SaveOutcome::Saved(report) = outcome else {
        panic!("expected Saved");
    };
    assert_eq!(report.import_warnings, ["a free selector was dropped"]);
    assert_eq!(model.effects().revision(), Some("sha256:effects-after"));
    assert!(!model.effects().is_dirty());
    assert!(model.effects().imports().is_empty());
    assert_eq!(model.effects().baseline().effects.len(), 2);
}

// settings.test.js:2044 — Effects blocks Save before RPC while its parameters are invalid.
#[test]
fn local_effect_issues_block_the_save_before_any_request_exists() {
    let mut model = model();
    // The model computes the block itself: the Effect declares its bounds, the value exceeds
    // them.
    model.effects_mut().edit(|content| {
        content.effects[0]["parameters"] = json!({
            "inertia": { "kind": "number", "default": 0.4, "min": 0.1, "max": 0.78, "step": 0.01 }
        });
        content.assignments[0]["parameters"] = json!({ "inertia": 2 });
    });
    let error = model.build_save(SaveScope::All).unwrap_err();
    assert_eq!(
        error.blockers,
        [SaveBlocker::EffectsInvalid(vec![
            "Glow: inertia must be between 0.1 and 0.78.".to_owned()
        ])]
    );
    model.effects_mut().edit(|content| {
        content.assignments[0]["parameters"] = json!({ "inertia": 0.5 });
    });
    assert!(model.build_save(SaveScope::All).is_ok());
}

#[test]
fn an_invalid_theme_name_blocks_the_save_and_a_clean_draft_never_does() {
    let mut model = model();
    assert!(model.theme().issues().is_empty());
    model.theme_mut().set_name("   ");
    assert!(matches!(
        model
            .build_save(SaveScope::All)
            .unwrap_err()
            .blockers
            .as_slice(),
        [SaveBlocker::ThemeInvalid(_)]
    ));
    model.theme_mut().set_name("x".repeat(81));
    assert!(!model.theme().issues().is_empty());
    model.theme_mut().set_name("x".repeat(80));
    assert!(model.theme().issues().is_empty());
}

#[test]
fn a_missing_revision_blocks_the_save_instead_of_sending_a_request_the_core_refuses() {
    let mut model = SettingsModel::new();
    model
        .config_mut()
        .set_draft(json!({ "hide_taskbar": true }));
    assert_eq!(
        model.build_save(SaveScope::All).unwrap_err().blockers,
        [SaveBlocker::MissingRevision(SaveTarget::Config)]
    );
}

// -------------------------------------------------------------------------------------------
// Conflict and refusal
// -------------------------------------------------------------------------------------------

#[test]
fn a_conflict_marks_only_the_stale_draft_and_lasts_until_the_next_snapshot() {
    let mut model = model();
    set_config(&mut model, "/hide_taskbar", json!(false));
    model.theme_mut().set_name("Renamed");
    let request = model.build_save(SaveScope::All).unwrap();

    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "conflict", "saved": false, "conflict_target": "theme",
                     "current_appearance_revision": "rev-gloof-external", "issues": [] }),
        )
        .unwrap();
    assert_eq!(
        outcome,
        SaveOutcome::Conflict {
            target: Some(SaveTarget::Theme),
            current_revision: Some("rev-gloof-external".to_owned())
        }
    );
    assert!(
        outcome
            .failure_detail()
            .unwrap()
            .contains("Settings changed outside the app")
    );
    assert!(model.theme().conflict().is_some());
    assert!(model.config().conflict().is_none());
    // Nothing is saved: everything stays modified.
    assert!(model.config().is_dirty() && model.theme().is_dirty());

    // Retrying with the stale revision would fail again: blocked locally.
    assert_eq!(
        model.build_save(SaveScope::All).unwrap_err().blockers,
        [SaveBlocker::Conflict(SaveTarget::Theme)]
    );
    // Live only without a Theme is not blocked by this conflict.
    model.theme_mut().discard();
    assert!(
        model.build_save(SaveScope::All).is_ok(),
        "only the Theme is stale"
    );
    model.adopt_snapshot(&snapshot()).unwrap();
    assert!(model.theme().conflict().is_none());
}

#[test]
fn a_config_conflict_does_not_block_a_live_only_save() {
    let mut model = model();
    set_config(&mut model, "/hide_taskbar", json!(false));
    model.composition_mut().set_base("violet");
    let request = model.build_save(SaveScope::All).unwrap();
    model
        .apply_save_response(
            &request,
            &json!({ "status": "conflict", "conflict_target": "config",
                     "current_revision": "sha256:external", "issues": [] }),
        )
        .unwrap();
    assert!(model.config().conflict().is_some());
    assert!(model.build_save(SaveScope::All).is_err());
    assert!(model.build_save(SaveScope::LiveOnly).is_ok());
}

#[test]
fn an_invalid_response_leaves_every_draft_and_baseline_untouched() {
    let mut model = model();
    model
        .config_mut()
        .edit(|draft| draft["surface"][0]["thickness"] = json!(-5));
    let request = model.build_save(SaveScope::All).unwrap();
    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "invalid", "saved": false,
                     "issues": [{ "path": "$.surface[0].thickness", "code": "range", "message": "height must be positive" }] }),
        )
        .unwrap();
    let SaveOutcome::Invalid { issues, .. } = &outcome else {
        panic!("expected a refusal");
    };
    assert_eq!(issues[0].path, "$.surface[0].thickness");
    assert_eq!(
        outcome.failure_detail().as_deref(),
        Some("height must be positive")
    );
    assert!(model.config().is_dirty());
    assert_eq!(model.config().baseline(), &config());
    assert_eq!(model.config().revision(), Some("sha256:config-old"));
}

// -------------------------------------------------------------------------------------------
// Baseline only for what went out
// -------------------------------------------------------------------------------------------

#[test]
fn edits_made_while_the_request_was_in_flight_stay_modified_after_the_response() {
    let mut model = model();
    set_config(&mut model, "/hide_taskbar", json!(false));
    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), "9px".to_owned())].into());
    let request = model.build_save(SaveScope::All).unwrap();

    // During the call, the user modifies the configuration and the Theme again.
    set_config(&mut model, "/surface/0/edge", json!("bottom"));
    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), "10px".to_owned())].into());

    model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "revision": "sha256:c2", "appearance_revision": "rev-2",
                     "appearance_values": { "shape.radius": "9px" }, "restart_required": true, "issues": [] }),
        )
        .unwrap();
    // The baseline is what went out, not what the draft became.
    assert_eq!(model.config().baseline()["hide_taskbar"], false);
    assert_eq!(model.config().baseline()["surface"][0]["edge"], "top");
    assert!(model.config().is_dirty());
    assert_eq!(model.theme().baseline_values()["shape.radius"], "9px");
    assert_eq!(model.theme().values()["shape.radius"], "10px");
    assert!(model.theme().is_dirty());
}

#[test]
fn a_normalized_theme_echo_replaces_an_untouched_draft() {
    let mut model = model();
    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), "9px".to_owned())].into());
    let request = model.build_save(SaveScope::All).unwrap();
    model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "appearance_revision": "rev-2",
                     "appearance_values": { "shape.radius": "9px", "palette.primary.500": "#b853ca" },
                     "restart_required": false, "issues": [] }),
        )
        .unwrap();
    assert_eq!(model.theme().values().len(), 2);
    assert!(!model.theme().is_dirty());
}

// -------------------------------------------------------------------------------------------
// Modified document and active composition (R2)
// -------------------------------------------------------------------------------------------

#[test]
fn the_edited_document_and_the_active_composition_are_two_distinct_states() {
    let mut model = model();
    let document = model.edited_document().unwrap();
    assert_eq!(document.entry.id, "gloof");
    assert!(
        document.entry.undeletable,
        "the fallback Theme is the one that is never deleted"
    );
    assert_eq!(document.activity, DocumentActivity::ActiveBase);

    // Modify a layer without changing the composition.
    model.open_document("wide-dock").unwrap();
    assert_eq!(
        model.edited_document().unwrap().activity,
        DocumentActivity::ActiveLayer { order: 0 }
    );
    assert!(!model.composition().is_dirty());

    // Modify a Theme that is not active: the banner.
    model.open_document("violet").unwrap();
    assert_eq!(
        model.edited_document().unwrap().activity,
        DocumentActivity::Inactive
    );

    // Changing the base in the composition does not change the modified document.
    model.composition_mut().set_base("violet");
    assert_eq!(model.theme().document_id(), Some("violet"));
    assert_eq!(
        model.edited_document().unwrap().activity,
        DocumentActivity::ActiveBase
    );
    assert_eq!(model.composition().active().base.as_deref(), Some("gloof"));
}

#[test]
fn opening_another_document_while_the_draft_is_modified_is_refused() {
    let mut model = model();
    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), "20px".to_owned())].into());
    assert_eq!(
        model.open_document("violet"),
        Err(OpenDocumentError::UnsavedDraft)
    );
    assert_eq!(model.theme().document_id(), Some("gloof"));
    assert!(model.theme().is_dirty());
    // Reopening the current document loses nothing.
    assert_eq!(model.open_document("gloof"), Ok(()));
    assert!(model.theme().is_dirty());
    assert_eq!(
        model.open_document("ghost"),
        Err(OpenDocumentError::UnknownDocument("ghost".into()))
    );
    // Discarding the draft is what lets another document open.
    model.discard_entry(Entry::Theme);
    assert_eq!(model.open_document("violet"), Ok(()));
    assert_eq!(model.theme().document_id(), Some("violet"));
    assert!(!model.has_pending_changes());
}

#[test]
fn the_draft_survives_navigation_and_stays_visible_in_the_pending_changes() {
    let mut model = model();
    let mut values = model.theme().values().clone();
    values.insert("shape.radius".to_owned(), "20px".to_owned());
    model.theme_mut().set_values(values);
    model.router_mut().navigate(Route::new(Element::Advanced));
    model.router_mut().navigate(Route::new(Element::Overview));
    assert!(model.theme().is_dirty());
    assert_eq!(entries(&model), [(Entry::Theme, Cost::Live, 1)]);
}

#[test]
fn composition_edits_send_only_the_members_that_changed() {
    let mut model = model();
    assert!(model.composition_mut().toggle_layer("extra"));
    assert_eq!(model.composition().draft().layers, ["wide-dock", "extra"]);
    model.composition_mut().move_layer(1, 0);
    assert_eq!(model.composition().draft().layers, ["extra", "wide-dock"]);
    assert!(!model.composition_mut().toggle_layer("extra"));
    assert!(!model.composition().is_dirty());

    model.composition_mut().set_base("violet");
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value(),
        json!({ "config_changed": false, "composition": { "base": "violet" } })
    );

    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "restart_required": false, "issues": [],
                     "composition": { "base": "violet", "layers": ["wide-dock"], "changed": true,
                                      "composed_values": { "palette.primary.500": "#6633cc" } } }),
        )
        .unwrap();
    assert!(matches!(&outcome, SaveOutcome::Saved(report) if report.composition_saved));
    assert_eq!(model.composition().active().base.as_deref(), Some("violet"));
    assert!(!model.composition().is_dirty());
    let library = model.library().unwrap();
    assert_eq!(library.active_theme.as_deref(), Some("violet"));
    assert_eq!(
        library.composed_values.as_ref().unwrap()["palette.primary.500"],
        "#6633cc"
    );
}

#[test]
fn the_composition_request_type_serializes_without_absent_members() {
    use loof_settings_model::save::CompositionParams;
    let only_layers = CompositionParams {
        base: None,
        layers: Some(vec!["a".into()]),
        targets: None,
    };
    assert_eq!(
        serde_json::to_value(only_layers).unwrap(),
        json!({ "layers": ["a"] })
    );
    let only_targets = CompositionParams {
        targets: Some([("a".to_owned(), vec!["dock".to_owned()])].into()),
        ..CompositionParams::default()
    };
    assert_eq!(
        serde_json::to_value(only_targets).unwrap(),
        json!({ "targets": { "a": ["dock"] } })
    );
    assert_eq!(
        serde_json::to_value(CompositionParams::default()).unwrap(),
        json!({})
    );
}

fn model_with_targets() -> SettingsModel {
    let mut snapshot = snapshot();
    snapshot.appearance["library"]["layer_targets"] = json!({ "wide-dock": ["main-dock"] });
    let mut model = SettingsModel::new();
    model.adopt_snapshot(&snapshot).expect("valid snapshot");
    model
}

#[test]
fn deleting_the_only_target_of_a_layer_switches_the_layer_off_until_a_discard() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_targets();
    assert!(model.composition().layer_enabled("wide-dock"));
    assert!(model.delete_instance(ObjectKind::Dock, "main-dock", &[]));
    // No layer names the deleted Dock any more, and the one that targeted it alone does not
    // spread everywhere: it is off.
    assert_eq!(model.composition().targets_of("wide-dock"), None);
    assert!(
        !model
            .composition()
            .draft()
            .targets
            .contains_key("wide-dock")
    );
    assert!(!model.composition().layer_enabled("wide-dock"));
    assert!(
        !model
            .composition()
            .draft()
            .layers
            .iter()
            .any(|id| id == "wide-dock")
    );
    // A Dock made again under the same name inherits nothing.
    model.config_mut().edit(|config| {
        config["surface"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "dock", "name": "main-dock", "edge": "bottom" }));
    });
    assert_eq!(model.composition().targets_of("wide-dock"), None);
    // Discard of the Docks puts the layer back, on and aimed at the Dock.
    model.discard_entry(Entry::Docks);
    assert_eq!(
        model.composition().targets_of("wide-dock"),
        Some(&["main-dock".to_owned()][..])
    );
    assert!(model.composition().layer_enabled("wide-dock"));
    assert!(!model.composition().is_dirty());
}

#[test]
fn deleting_one_of_the_targets_of_a_layer_keeps_the_others() {
    use loof_settings_model::nav::ObjectKind;
    let mut snapshot = snapshot();
    snapshot.appearance["library"]["layer_targets"] = json!({ "wide-dock": ["main-dock", "top"] });
    let mut model = SettingsModel::new();
    model.adopt_snapshot(&snapshot).expect("valid snapshot");
    assert!(model.delete_instance(ObjectKind::Dock, "main-dock", &[]));
    assert_eq!(
        model.composition().targets_of("wide-dock"),
        Some(&["top".to_owned()][..])
    );
    assert!(model.composition().layer_enabled("wide-dock"));
    model.discard_all();
    assert_eq!(
        model.composition().targets_of("wide-dock"),
        Some(&["main-dock".to_owned(), "top".to_owned()][..])
    );
    assert!(!model.composition().is_dirty());
}

#[test]
fn the_targets_of_the_layers_travel_with_the_composition_and_follow_a_rename() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_targets();
    assert_eq!(
        model.composition().active().targets["wide-dock"],
        ["main-dock"]
    );
    assert!(!model.composition().is_dirty());

    // A rename moves the target in the draft, with the instance, so the Save moves both.
    let renamed = model
        .rename_instance(ObjectKind::Dock, "main-dock", "side-dock")
        .unwrap();
    assert_eq!(renamed, "side-dock");
    assert!(model.composition().is_dirty());
    assert_eq!(
        model.composition().targets_of("wide-dock"),
        Some(&["side-dock".to_owned()][..])
    );
    // The preview shows the surfaces with it; the Save sends the complete table.
    let preview = model.theme_preview_params().expect("a preview");
    assert_eq!(
        serde_json::to_value(preview.composition).unwrap(),
        json!({ "targets": { "wide-dock": ["side-dock"] } })
    );
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value()["composition"],
        json!({ "targets": { "wide-dock": ["side-dock"] } })
    );
    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "restart_required": true, "issues": [],
                     "revision": "sha256:config-new",
                     "composition": { "base": "gloof", "layers": ["wide-dock"], "changed": true,
                                      "targets": { "wide-dock": ["side-dock"] } } }),
        )
        .unwrap();
    assert!(matches!(&outcome, SaveOutcome::Saved(report) if report.composition_saved));
    assert!(!model.composition().is_dirty());
    assert_eq!(
        model.library().unwrap().layer_targets["wide-dock"],
        ["side-dock"]
    );

    // Going back takes the target back with the name.
    let mut model = model_with_targets();
    model
        .rename_instance(ObjectKind::Dock, "main-dock", "side-dock")
        .unwrap();
    model.discard_all();
    assert!(!model.composition().is_dirty());
    assert_eq!(
        model.composition().draft().targets["wide-dock"],
        ["main-dock"]
    );
    // A rename that is undone with the section does the same.
    model
        .rename_instance(ObjectKind::Dock, "main-dock", "side-dock")
        .unwrap();
    assert!(
        model
            .rename_instance(ObjectKind::Dock, "side-dock", "main-dock")
            .is_ok()
    );
    assert!(!model.composition().is_dirty());
}

#[test]
fn a_layer_saved_alone_adds_itself_to_the_composition_the_model_holds() {
    let mut model = model_with_targets();
    let id = model.start_layer(&loof_settings_model::layer_mode::Host::new(
        ObjectKind::StatusBar,
        "top",
    ));
    assert_eq!(id, "top");
    assert!(
        !model.layers_dirty() && model.build_save(SaveScope::All).is_err(),
        "a layer with no setting is nothing to save"
    );
    model.edit_layer_values(&id, |values| {
        values.insert("bar.background.grain.opacity".to_owned(), "0.4".to_owned());
    });
    let request = model.build_save(SaveScope::All).unwrap();
    // The composition names the new layer at the place it has, with where it applies.
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": ["wide-dock", "top"],
                "targets": { "wide-dock": ["main-dock"], "top": ["top"] } })
    );
    let sent = &request.params().layers["top"];
    assert_eq!(sent.name.as_deref(), Some("top"));
    assert_eq!(sent.targets, ["top"]);
    assert_eq!(sent.expected_revision, None);
    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "restart_required": false, "issues": [],
                     "layers": { "top": { "revision": "r1", "name": "top",
                                          "values": { "bar.background.grain.opacity": "0.4" } } },
                     "composition": { "base": "gloof", "layers": ["wide-dock", "top"],
                                      "targets": { "wide-dock": ["main-dock"], "top": ["top"] },
                                      "changed": true } }),
        )
        .unwrap();
    assert!(matches!(&outcome, SaveOutcome::Saved(_)));
    // The composition the core made is the one the model holds, with nothing left to save.
    assert_eq!(model.composition().active().layers, ["wide-dock", "top"]);
    assert_eq!(model.composition().active().targets["top"], ["top"]);
    assert!(!model.composition().is_dirty());
    let library = model.library().unwrap();
    assert_eq!(library.active_layers, ["wide-dock", "top"]);
    assert_eq!(library.layer_targets["top"], ["top"]);
}

#[test]
fn the_theme_preview_follows_the_draft_and_the_candidate_composition() {
    let mut model = model();
    assert!(model.theme_preview_params().is_none());

    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), "20px".to_owned())].into());
    let preview = serde_json::to_value(model.theme_preview_params().unwrap()).unwrap();
    assert_eq!(
        preview,
        json!({ "theme_id": "gloof", "values": { "shape.radius": "20px" } })
    );

    model.composition_mut().set_base("violet");
    let preview = serde_json::to_value(model.theme_preview_params().unwrap()).unwrap();
    assert_eq!(preview["composition"], json!({ "base": "violet" }));

    model.theme_mut().discard();
    let preview = serde_json::to_value(model.theme_preview_params().unwrap()).unwrap();
    assert_eq!(
        preview,
        json!({ "composition": { "base": "violet" } }),
        "the composition alone is enough"
    );
}

// -------------------------------------------------------------------------------------------
// Route, history, breadcrumb
// -------------------------------------------------------------------------------------------

#[test]
fn every_page_is_addressable_and_round_trips_through_its_path() {
    let routes = [
        Route::new(Element::Overview),
        Route::new(Element::StatusBars(None)),
        Route::new(Element::StatusBars(Some(ObjectTarget::All))),
        Route::new(Element::Docks(Some(ObjectTarget::Instance {
            name: "main-dock".into(),
            tab: InstanceTab::Properties,
        }))),
        Route::new(Element::Docks(Some(ObjectTarget::Instance {
            name: "main-dock".into(),
            tab: InstanceTab::Appearance,
        }))),
        Route::new(Element::Launcher),
        Route::new(Element::Switcher),
        Route::new(Element::Island),
        Route::new(Element::ModuleDefaults(Some("clock".into()))),
        Route::new(Element::Theme {
            document: Some("violet".into()),
        })
        .with_node("dock.frame"),
        Route::new(Element::Effects { effect: None }),
        Route::new(Element::Library {
            tab: LibraryTab::Setups,
            item: Some("x".into()),
        }),
        Route::new(Element::Updates),
        Route::new(Element::Advanced),
        Route::new(Element::Carve),
    ];
    for route in routes {
        let path = route.to_path();
        assert_eq!(Route::from_path(&path).as_ref(), Ok(&route), "{path}");
    }
    assert_eq!(
        Route::new(Element::Theme {
            document: Some("violet".into())
        })
        .with_node("dock")
        .to_path(),
        "appearance/theme/violet#dock"
    );
    for invalid in [
        "",
        "nowhere",
        "objects",
        "objects/status-bars/a/b/c",
        "library/stuff",
        "overview//x",
    ] {
        assert!(Route::from_path(invalid).is_err(), "{invalid}");
    }
}

/// Settings has four roots: Home and System are the Overview and Advanced sections under
/// their new names and paths. The old paths stay accepted forever.
#[test]
fn home_and_system_have_new_paths_and_the_old_ones_still_read() {
    assert_eq!(Route::new(Element::Overview).to_path(), "home");
    assert_eq!(Route::new(Element::Advanced).to_path(), "system");
    for (path, element) in [
        ("home", Element::Overview),
        ("overview", Element::Overview),
        ("system", Element::Advanced),
        ("advanced", Element::Advanced),
    ] {
        assert_eq!(Route::from_path(path), Ok(Route::new(element)), "{path}");
    }
    assert!(Route::from_path("home/x").is_err());
    assert_eq!(Root::Home.label(), "Home");
    assert_eq!(Root::System.label(), "System");
    assert_eq!(Entry::Advanced.label(), "System");
}

#[test]
fn the_pages_of_settings_are_four_roots_without_groups() {
    // The editor's pages are entries of the column (`column`), not roots.
    let roots = nav::roots();
    let listed: Vec<(&str, &str, String)> = roots
        .iter()
        .map(|root| (root.id, root.label, root.route().to_path()))
        .collect();
    assert_eq!(
        listed,
        [
            ("overview", "Home", "home".to_owned()),
            ("library", "Library", "library/themes".to_owned()),
            ("updates", "Updates", "updates".to_owned()),
            ("advanced", "System", "system".to_owned()),
        ]
    );
    assert_eq!(
        Root::ALL.map(Root::label),
        ["Home", "Library", "Updates", "System"]
    );
    // Only System carries a draft.
    let entries: Vec<_> = roots.iter().map(|root| root.entry).collect();
    assert_eq!(entries, [None, None, None, Some(Entry::Advanced)]);

    // The current root follows the page, whatever item is open in it.
    let current = |route: Route| nav::current_root(&route).map(|root| root.root);
    assert_eq!(current(Route::new(Element::Overview)), Some(Root::Home));
    assert_eq!(
        current(Route::new(Element::Library {
            tab: LibraryTab::Effects,
            item: Some("e".into()),
        })),
        Some(Root::Library)
    );
    assert_eq!(current(Route::new(Element::Advanced)), Some(Root::System));
    // The pages Carve took over belong to no page of Settings, and neither do the editor's old
    // routes: the column lights the Theme for them (`column::lit`).
    assert_eq!(current(Route::new(Element::Docks(None))), None);
    assert_eq!(current(Route::new(Element::Composition)), None);
    assert_eq!(current(Route::new(Element::Carve)), None);
    assert_eq!(Element::Carve.root(), Some(Root::Carve));
    assert_eq!(Element::Docks(None).root(), None);
    assert_eq!(Element::Advanced.root(), Some(Root::System));
}

#[test]
fn the_system_root_carries_the_pending_changes_of_the_rest_of_the_configuration() {
    let mut model = model();
    set_config(&mut model, "/hide_taskbar", json!(false));
    let changes = model.pending_changes();
    let system = &nav::roots()[3];
    let change = system.pending(&changes).expect("a badge on System");
    assert_eq!(change.label, "System");
    assert!(nav::roots()[0].pending(&changes).is_none());
}

#[test]
fn an_old_route_lands_where_the_same_thing_lives_now() {
    let model = model();
    // The active Theme of the fixture is the base of the composition.
    assert_eq!(model.active_theme_id(), Some("gloof"));
    let carve = |object, face| Landing::Carve(Selection::new(object).with_face(face));
    assert_eq!(
        model.resolve_route(&Route::from_path("objects/docks/main-dock/modules").unwrap()),
        carve(
            Object::instance(ObjectKind::Dock, "main-dock"),
            Face::Options
        )
    );
    assert_eq!(
        model.resolve_route(&Route::from_path("appearance/theme/gloof").unwrap()),
        Landing::Carve(Selection::root())
    );
    let sheet = Landing::Page(Route::new(Element::Library {
        tab: LibraryTab::Themes,
        item: Some("violet".into()),
    }));
    assert_eq!(
        model.resolve_route(&Route::from_path("appearance/theme/violet").unwrap()),
        sheet
    );
    assert_eq!(
        model.resolve_route(&Route::from_path("appearance/theme/violet").unwrap()),
        sheet
    );
    // Using violet as the base makes it the active Theme: the same path now opens Carve.
    let mut model = model;
    model.composition_mut().set_base("violet");
    assert_eq!(
        model.resolve_route(&Route::from_path("appearance/theme/violet").unwrap()),
        Landing::Carve(Selection::root())
    );
    assert_eq!(
        model.resolve_route(&Route::from_path("appearance/theme/gloof").unwrap()),
        Landing::Page(Route::new(Element::Library {
            tab: LibraryTab::Themes,
            item: Some("gloof".into()),
        }))
    );
}

/// Dock unpin was merged into Dock app response, and Dock attention glow after it: a route
/// saved or typed before lands on the page of Dock app response, which now holds its Unpin, its Ungroup
/// and its Attention, not on an Effect that is not installed.
#[test]
fn a_route_to_the_merged_dock_unpin_effect_lands_on_app_response() {
    let app_response = Route::new(Element::Effects {
        effect: Some("gloof-dock-app-response".into()),
    });
    for old in [
        "appearance/effects/gloof-dock-unpin",
        "appearance/effects/gloof-dock-poof",
        "appearance/effects/gloof-dock-attention",
    ] {
        assert_eq!(Route::from_path(old).as_ref(), Ok(&app_response), "{old}");
    }
    assert_eq!(
        Route::from_path("appearance/effects/gloof-dock-unpin#parameters")
            .unwrap()
            .to_path(),
        "appearance/effects/gloof-dock-app-response#parameters"
    );
    assert_eq!(
        Route::from_path("appearance/effects/gloof-dock-attention#parameters")
            .unwrap()
            .to_path(),
        "appearance/effects/gloof-dock-app-response#parameters"
    );
    for old in [
        "library/effects/gloof-dock-unpin",
        "library/effects/gloof-dock-attention",
    ] {
        assert_eq!(
            Route::from_path(old).unwrap(),
            Route::new(Element::Library {
                tab: LibraryTab::Effects,
                item: Some("gloof-dock-app-response".into()),
            }),
            "{old}"
        );
    }
    // Every other Effect, and the items of the other tabs, are left alone.
    assert_eq!(
        Route::from_path("appearance/effects/gloof-dock-magnification").unwrap(),
        Route::new(Element::Effects {
            effect: Some("gloof-dock-magnification".into())
        })
    );
    assert_eq!(
        Route::from_path("library/themes/gloof-dock-unpin").unwrap(),
        Route::new(Element::Library {
            tab: LibraryTab::Themes,
            item: Some("gloof-dock-unpin".into()),
        })
    );
}

#[test]
fn a_root_is_deduced_from_the_element_of_a_route() {
    assert_eq!(Route::new(Element::Switcher).element().root(), None);
    assert_eq!(Route::new(Element::Launcher).element().root(), None);
    assert_eq!(Route::new(Element::Launcher).to_path(), "objects/launcher");
    assert_eq!(
        Route::new(Element::Effects { effect: None })
            .element()
            .root(),
        None
    );
    for root in Root::ALL {
        assert_eq!(Root::of(&root.landing()), Some(root));
    }
}

#[test]
fn a_route_identical_to_the_current_one_is_no_navigation() {
    let mut router = Router::default();
    let theme = Route::new(Element::Theme { document: None });
    assert!(router.navigate(theme.clone()));
    assert!(!router.navigate(theme.clone()), "same route: nothing");
    assert_eq!(router.current(), &theme);
}

#[test]
fn replacing_the_route_follows_the_visible_node() {
    let mut router = Router::new(Route::new(Element::Theme { document: None }));
    router.replace(Route::new(Element::Theme { document: None }).with_node("bar"));
    router.replace(Route::new(Element::Theme { document: None }).with_node("dock"));
    assert_eq!(router.current().node(), Some("dock"));
}

// -------------------------------------------------------------------------------------------
// Effects preview and composition format
// -------------------------------------------------------------------------------------------

#[test]
fn the_effects_preview_is_the_save_draft_without_the_revision() {
    let mut model = model();
    assert!(
        model.effects_preview_params().is_none(),
        "clean: nothing to preview"
    );

    model.effects_mut().edit(|content| {
        content.assignments[0] = json!({ "effect": "glow", "enabled": false,
                                         "scope": { "kind": "all_docks" } });
    });
    let preview = serde_json::to_value(model.effects_preview_params().unwrap()).unwrap();
    assert_eq!(
        preview,
        json!({ "assignments": [{ "effect": "glow", "enabled": false,
                                  "scope": { "kind": "all_docks" } }] }),
        "neither expected_revision nor empty lists: the core rejects unknown fields"
    );

    model.effects_mut().stage_import(EffectImport {
        effect_id: "outline".into(),
        filename: "outline.gloof-effect".into(),
        archive_base64: "UEsDBA==".into(),
    });
    model.effects_mut().stage_deletion("glow");
    let preview = serde_json::to_value(model.effects_preview_params().unwrap()).unwrap();
    assert_eq!(
        preview["imports"],
        json!([{ "filename": "outline.gloof-effect", "archive_base64": "UEsDBA==" }])
    );
    assert_eq!(preview["deletions"], json!(["glow"]));
    assert!(preview["assignments"].is_array());
}

#[test]
fn an_empty_assignment_set_is_still_sent_so_that_no_effect_is_cut_by_omission() {
    let mut model = model();
    model
        .effects_mut()
        .edit(|content| content.assignments.clear());
    let preview = serde_json::to_value(model.effects_preview_params().unwrap()).unwrap();
    assert_eq!(preview, json!({ "assignments": [] }));
}

#[test]
fn the_effects_preview_waits_for_valid_local_parameters_and_ends_with_the_draft() {
    let mut model = model();
    model
        .effects_mut()
        .edit(|content| content.assignments.clear());
    model
        .effects_mut()
        .set_local_issues(vec!["out of bounds".into()]);
    assert!(model.effects_preview_params().is_none());

    model.effects_mut().set_local_issues(Vec::new());
    assert!(model.effects_preview_params().is_some());
    model.discard_entry(Entry::Effects);
    assert!(model.effects_preview_params().is_none());
}

#[test]
fn the_composition_member_matches_the_core_contract_in_save_and_preview() {
    let mut model = model();
    model.composition_mut().set_base("violet");
    model.composition_mut().toggle_layer("extra");

    // Save: complete base and layers; never `composition.effects` (exclusive with `effects`).
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value()["composition"],
        json!({ "base": "violet", "layers": ["wide-dock", "extra"] })
    );
    // Theme preview: the same candidate composition, without theme_id as long as the document is
    // clean.
    let preview = serde_json::to_value(model.theme_preview_params().unwrap()).unwrap();
    assert_eq!(
        preview,
        json!({ "composition": { "base": "violet", "layers": ["wide-dock", "extra"] } })
    );
}

// -------------------------------------------------------------------------------------------
// Parameter values in their draft (kind-based widget engine)
// -------------------------------------------------------------------------------------------

#[test]
fn a_config_parameter_reads_its_draft_value_or_the_registry_default() {
    let mut model = model();
    // Present in the document.
    assert_eq!(model.param_value("dock.defaults.thickness").unwrap(), "60");
    assert_eq!(model.param_value("behavior.hide-taskbar").unwrap(), "true");
    // Absent from the document: the registry default.
    let default = model
        .registry()
        .param("behavior.fullscreen-saving")
        .unwrap()
        .default
        .clone();
    assert_eq!(
        model.param_value("behavior.fullscreen-saving").unwrap(),
        default
    );
    // Read on the draft, not on the baseline.
    model
        .set_param_value("dock.defaults.thickness", "72")
        .unwrap();
    assert_eq!(model.param_value("dock.defaults.thickness").unwrap(), "72");
}

#[test]
fn the_saved_value_of_a_config_parameter_ignores_the_draft() {
    let mut model = model();
    assert_eq!(
        model.saved_param_value("behavior.hide-taskbar").unwrap(),
        "true"
    );
    model
        .set_param_value("behavior.hide-taskbar", "false")
        .unwrap();
    assert_eq!(model.param_value("behavior.hide-taskbar").unwrap(), "false");
    assert_eq!(
        model.saved_param_value("behavior.hide-taskbar").unwrap(),
        "true"
    );
    // A key the file does not carry reads as the registry default.
    let default = model
        .registry()
        .param("behavior.fullscreen-saving")
        .unwrap()
        .default
        .clone();
    assert_eq!(
        model
            .saved_param_value("behavior.fullscreen-saving")
            .unwrap(),
        default
    );
    assert!(model.saved_param_value("no.such.param").is_err());
}

#[test]
fn writing_a_config_parameter_marks_the_owning_entry_and_its_cost() {
    let mut model = model();
    model
        .set_param_value("dock.defaults.thickness", "72")
        .unwrap();
    // The thickness of the Docks applies without a restart.
    assert_eq!(entries(&model), [(Entry::Docks, Cost::Live, 1)]);
    assert_eq!(model.save_label(), Some(SaveLabel::Save));
    assert_eq!(model.config().draft()["defaults"]["dock"]["thickness"], 72);

    model
        .set_param_value("behavior.hide-taskbar", "false")
        .unwrap();
    assert_eq!(model.config().draft()["hide_taskbar"], false);
    assert_eq!(
        entries(&model),
        [
            (Entry::Docks, Cost::Live, 1),
            (Entry::Advanced, Cost::Live, 1)
        ]
    );
}

#[test]
fn writing_the_value_a_parameter_already_has_leaves_the_draft_clean() {
    let mut model = model();
    model
        .set_param_value("dock.defaults.thickness", "60")
        .unwrap();
    assert!(!model.config().is_dirty());
    assert!(model.pending_changes().is_empty());
    // Even after a round trip.
    model
        .set_param_value("dock.defaults.thickness", "61")
        .unwrap();
    model
        .set_param_value("dock.defaults.thickness", "60")
        .unwrap();
    assert!(!model.config().is_dirty());
}

#[test]
fn a_value_that_does_not_fit_the_kind_is_refused_and_changes_nothing() {
    let mut model = model();
    let error = model
        .set_param_value("behavior.hide-taskbar", "maybe")
        .unwrap_err();
    assert!(matches!(error, ParamError::InvalidValue { .. }), "{error}");
    let error = model
        .set_param_value("dock.defaults.thickness", "tall")
        .unwrap_err();
    assert!(error.to_string().contains("not a number"), "{error}");
    assert!(!model.config().is_dirty());
}

#[test]
fn a_theme_parameter_reads_the_effective_value_and_writes_through_the_engine() {
    let mut model = model();
    assert_eq!(model.param_value("palette.primary.500").unwrap(), "#b853ca");
    model
        .set_param_value("palette.primary.500", "#112233")
        .unwrap();
    assert_eq!(model.param_value("palette.primary.500").unwrap(), "#112233");
    assert_eq!(entries(&model), [(Entry::Theme, Cost::Live, 1)]);
    assert_eq!(model.save_label(), Some(SaveLabel::Save));
    assert!(model.theme_preview_params().is_some());

    // Discard of the Theme entry restores the saved value. (Rewriting the registry default
    // removes the override, which may differ from a baseline that carried it explicitly.)
    model.discard_entry(Entry::Theme);
    assert_eq!(model.param_value("palette.primary.500").unwrap(), "#b853ca");
    assert!(model.pending_changes().is_empty());
}

#[test]
fn instance_and_unknown_parameters_are_refused_with_a_reason() {
    let mut model = model();
    assert!(matches!(
        model.param_value("dock.name"),
        Err(ParamError::Unsupported(_))
    ));
    assert!(matches!(
        model.set_param_value("no.such.param", "1"),
        Err(ParamError::Unknown(_))
    ));
}

// -------------------------------------------------------------------------------------------
// Renaming an instance migrates its references in the Effects draft
// -------------------------------------------------------------------------------------------

/// A glow limited to two Docks, with `main-dock` overridden; another Effect on all Docks.
fn effects_referencing_docks() -> Value {
    json!({
        "available": true,
        "revision": "sha256:effects-before",
        "effects": [{ "id": "glow", "name": "Glow", "version": "1.0.0" }],
        "assignments": [
            {
                "effect": "glow", "enabled": true,
                "scope": { "kind": "surfaces", "ids": ["main-dock", "side-dock"] },
                "overrides": { "main-dock": { "enabled": false }, "side-dock": { "enabled": true } }
            },
            { "effect": "outline", "enabled": true, "scope": { "kind": "all_docks" } }
        ],
        "surfaces": [
            { "id": "main-dock", "kind": "dock" },
            { "id": "side-dock", "kind": "dock" },
            { "id": "top", "kind": "bar" }
        ]
    })
}

fn model_with_dock_references() -> SettingsModel {
    let mut model = SettingsModel::new();
    let mut snapshot = snapshot();
    snapshot.effects = effects_referencing_docks();
    snapshot.config["surface"] = json!([
        { "type": "bar", "name": "top", "edge": "top" },
        { "type": "dock", "name": "main-dock", "edge": "bottom" },
        { "type": "dock", "name": "side-dock", "edge": "left" }
    ]);
    model.adopt_snapshot(&snapshot).expect("valid snapshot");
    model
}

#[test]
fn renaming_an_instance_migrates_its_scope_and_overrides_in_the_effects_draft() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_dock_references();
    let renamed = model
        .rename_instance(ObjectKind::Dock, "main-dock", "Harbor-Dock")
        .unwrap();
    assert_eq!(renamed, "harbor-dock", "the canonical name is returned");
    assert_eq!(model.config().draft()["surface"][1]["name"], "harbor-dock");
    let draft = model.effects().draft();
    // The scope ids stay sorted, like the core's `BTreeSet`.
    assert_eq!(
        draft.assignments[0]["scope"]["ids"],
        json!(["harbor-dock", "side-dock"])
    );
    let overrides = draft.assignments[0]["overrides"].as_object().unwrap();
    assert_eq!(
        overrides.get("harbor-dock"),
        Some(&json!({ "enabled": false }))
    );
    assert!(!overrides.contains_key("main-dock"));
    assert!(overrides.contains_key("side-dock"));
    // An assignment with no reference to the instance does not move.
    assert_eq!(
        draft.assignments[1],
        model.effects().baseline().assignments[1]
    );
    // The list of targetable instances follows, without touching the others.
    assert_eq!(draft.surfaces[0]["id"], "harbor-dock");
    assert_eq!(draft.surfaces[1]["id"], "side-dock");
    assert_eq!(draft.surfaces[2]["id"], "top");
    assert!(model.effects().is_dirty());
    let pending = entries(&model);
    assert!(
        pending
            .iter()
            .any(|(entry, cost, _)| *entry == Entry::Effects && *cost == Cost::Live),
        "{pending:?}"
    );
}

// -------------------------------------------------------------------------------------------
// Deleting an instance removes its references from the Effects draft
// -------------------------------------------------------------------------------------------

/// `model_with_dock_references` plus a `solo` Effect limited to `side-dock` alone.
fn model_with_a_solo_dock_reference() -> SettingsModel {
    let mut model = SettingsModel::new();
    let mut snapshot = snapshot();
    let mut effects = effects_referencing_docks();
    effects["assignments"].as_array_mut().unwrap().push(json!({
        "effect": "solo", "enabled": true,
        "scope": { "kind": "surfaces", "ids": ["side-dock"] },
        "overrides": { "side-dock": { "enabled": true } }
    }));
    snapshot.effects = effects;
    snapshot.config["surface"] = json!([
        { "type": "bar", "name": "top", "edge": "top" },
        { "type": "dock", "name": "main-dock", "edge": "bottom" },
        { "type": "dock", "name": "side-dock", "edge": "left" }
    ]);
    model.adopt_snapshot(&snapshot).expect("valid snapshot");
    model
}

#[test]
fn deleting_an_instance_purges_its_scope_and_overrides_from_the_effects_draft() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_a_solo_dock_reference();
    assert!(model.delete_instance(ObjectKind::Dock, "side-dock", &[]));
    assert_eq!(
        model.config().draft()["surface"].as_array().unwrap().len(),
        2
    );
    let draft = model.effects().draft();
    // `glow` keeps `main-dock`; the `side-dock` override is removed.
    assert_eq!(draft.assignments[0]["scope"]["ids"], json!(["main-dock"]));
    let overrides = draft.assignments[0]["overrides"].as_object().unwrap();
    assert!(overrides.contains_key("main-dock"));
    assert!(!overrides.contains_key("side-dock"));
    // `solo` no longer targets anything: its assignment (scope `ids = []`, invalid) is removed.
    assert_eq!(draft.assignments.len(), 2);
    assert!(
        draft
            .assignments
            .iter()
            .all(|assignment| assignment["effect"] != "solo")
    );
    // An assignment with no reference to the instance does not move.
    assert_eq!(
        draft.assignments[1],
        model.effects().baseline().assignments[1]
    );
    // The list of targetable instances no longer offers the deleted instance.
    let ids: Vec<_> = draft.surfaces.iter().map(|s| s["id"].clone()).collect();
    assert_eq!(ids, [json!("main-dock"), json!("top")]);
    assert!(model.effects().is_dirty());
    let pending = entries(&model);
    assert!(
        pending
            .iter()
            .any(|(entry, cost, _)| *entry == Entry::Effects && *cost == Cost::Live),
        "{pending:?}"
    );
}

#[test]
fn deleting_an_instance_nobody_references_leaves_the_effects_draft_clean() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_dock_references();
    assert!(model.delete_instance(ObjectKind::StatusBar, "top", &[]));
    assert!(model.config().is_dirty());
    assert!(!model.effects().is_dirty());
    assert_eq!(model.effects().draft(), model.effects().baseline());
}

#[test]
fn a_refused_or_unknown_deletion_changes_nothing() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_a_solo_dock_reference();
    assert!(!model.delete_instance(ObjectKind::Dock, "ghost", &[]));
    assert!(!model.config().is_dirty());
    assert!(!model.effects().is_dirty());
    // The last surface cannot be deleted: its references stay.
    let mut single = SettingsModel::new();
    let mut snapshot = snapshot();
    snapshot.effects = effects_referencing_docks();
    snapshot.config["surface"] = json!([{ "type": "dock", "name": "main-dock" }]);
    single.adopt_snapshot(&snapshot).expect("valid snapshot");
    assert!(!single.delete_instance(ObjectKind::Dock, "main-dock", &[]));
    assert!(!single.effects().is_dirty());
}

#[test]
fn discarding_the_docks_restores_the_purged_references() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_a_solo_dock_reference();
    assert!(model.delete_instance(ObjectKind::Dock, "side-dock", &[]));
    assert!(model.delete_instance(ObjectKind::Dock, "main-dock", &[]));
    assert_eq!(
        model.effects().draft().assignments.len(),
        1,
        "only `outline` is left"
    );
    model.discard_entry(Entry::Docks);
    assert_eq!(model.config().draft(), model.config().baseline());
    assert_eq!(model.effects().draft(), model.effects().baseline());
    assert!(!model.effects().is_dirty());
}

#[test]
fn discarding_everything_undoes_a_rename_then_a_deletion_in_reverse_order() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_a_solo_dock_reference();
    model
        .rename_instance(ObjectKind::Dock, "side-dock", "harbor")
        .unwrap();
    assert!(model.delete_instance(ObjectKind::Dock, "harbor", &[]));
    assert_eq!(model.effects().draft().assignments.len(), 2);
    model.discard_all();
    assert_eq!(model.effects().draft(), model.effects().baseline());
    assert_eq!(model.config().draft(), model.config().baseline());
}

#[test]
fn restoring_after_the_effects_were_discarded_first_does_not_duplicate_anything() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_a_solo_dock_reference();
    assert!(model.delete_instance(ObjectKind::Dock, "side-dock", &[]));
    model.discard_entry(Entry::Effects);
    model.discard_entry(Entry::Docks);
    assert_eq!(model.effects().draft(), model.effects().baseline());
    assert_eq!(model.effects().draft().assignments.len(), 3);
}

#[test]
fn renaming_an_instance_nobody_references_leaves_the_effects_draft_clean() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_dock_references();
    model
        .rename_instance(ObjectKind::StatusBar, "top", "primary-bar")
        .unwrap();
    assert!(!model.effects().is_dirty());
    assert_eq!(model.effects().draft(), model.effects().baseline());
    let pending = entries(&model);
    assert_eq!(pending.len(), 1, "{pending:?}");
    // The Save relaunches the host alone with the new name.
    assert_eq!(
        (pending[0].0, pending[0].1),
        (Entry::StatusBars, Cost::Live)
    );
}

#[test]
fn a_refused_rename_changes_nothing_and_the_same_name_is_not_a_rename() {
    use loof_settings_model::nav::ObjectKind;
    use loof_settings_model::objects::NameError;
    let mut model = model_with_dock_references();
    assert_eq!(
        model.rename_instance(ObjectKind::Dock, "main-dock", "side-dock"),
        Err(NameError::Taken)
    );
    assert_eq!(
        model.rename_instance(ObjectKind::Dock, "main-dock", "Bad Name!"),
        Err(NameError::BadCharacters)
    );
    assert_eq!(
        model
            .rename_instance(ObjectKind::Dock, "main-dock", "main-dock")
            .unwrap(),
        "main-dock"
    );
    assert!(!model.config().is_dirty());
    assert!(!model.effects().is_dirty());
}

#[test]
fn discarding_the_rubric_or_everything_gives_the_references_their_old_name_back() {
    use loof_settings_model::nav::ObjectKind;
    // Discard of the Docks section: the configuration and the references come back.
    let mut model = model_with_dock_references();
    model
        .rename_instance(ObjectKind::Dock, "main-dock", "harbor")
        .unwrap();
    model
        .rename_instance(ObjectKind::Dock, "harbor", "pier")
        .unwrap();
    assert_eq!(
        model.effects().draft().assignments[0]["scope"]["ids"],
        json!(["pier", "side-dock"])
    );
    model.discard_entry(Entry::Docks);
    assert_eq!(model.config().draft()["surface"][1]["name"], "main-dock");
    assert_eq!(model.effects().draft(), model.effects().baseline());
    assert!(!model.effects().is_dirty());

    // Discard of another configuration section: the Dock rename stays.
    model
        .rename_instance(ObjectKind::Dock, "main-dock", "harbor")
        .unwrap();
    model.discard_entry(Entry::StatusBars);
    assert_eq!(model.config().draft()["surface"][1]["name"], "harbor");
    assert!(model.effects().is_dirty());

    // General Discard.
    model.discard_all();
    assert_eq!(model.effects().draft(), model.effects().baseline());
    assert!(model.pending_changes().is_empty());
}

#[test]
fn a_saved_configuration_makes_the_renames_definitive() {
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_dock_references();
    model
        .rename_instance(ObjectKind::Dock, "main-dock", "harbor")
        .unwrap();
    let request = model.build_save(SaveScope::All).unwrap();
    // The content sent to the Effects already carries the new name.
    assert_eq!(
        request.params_value()["effects"]["assignments"][0]["scope"]["ids"],
        json!(["harbor", "side-dock"])
    );
    model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "revision": "sha256:new", "restart_required": true, "issues": [] }),
        )
        .unwrap();
    // Nothing left to undo: the core has the new configuration.
    model.discard_all();
    assert_eq!(model.config().draft()["surface"][1]["name"], "harbor");
    assert_eq!(
        model.effects().draft().assignments[0]["scope"]["ids"],
        json!(["harbor", "side-dock"])
    );
}

/// The banner on the values the core set aside lasts until a configuration save replaces
/// the file; a fallback is never cleared by Settings, which may not save over it.
#[test]
fn a_saved_configuration_clears_the_values_set_aside() {
    use loof_ipc::settings::ConfigLoad;
    use loof_settings_model::config_load::ConfigLoadSeverity;
    use loof_settings_model::nav::ObjectKind;
    let mut model = model_with_dock_references();
    assert_eq!(model.config_load_notice(), None);
    model.adopt_config_load(ConfigLoad {
        set_aside: vec!["surface[0].monitor (surface \"main\"): invalid type".to_owned()],
        ..ConfigLoad::default()
    });
    let notice = model.config_load_notice().expect("a banner");
    assert_eq!(notice.severity, ConfigLoadSeverity::SetAside);

    model
        .rename_instance(ObjectKind::Dock, "main-dock", "harbor")
        .unwrap();
    let request = model.build_save(SaveScope::All).unwrap();
    model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "revision": "sha256:new", "restart_required": true, "issues": [] }),
        )
        .unwrap();
    assert_eq!(model.config_load_notice(), None);

    model.adopt_config_load(ConfigLoad {
        fallback: Some("invalid configuration".to_owned()),
        ..ConfigLoad::default()
    });
    assert_eq!(
        model.config_load_notice().map(|notice| notice.severity),
        Some(ConfigLoadSeverity::Fallback)
    );
}

// -------------------------------------------------------------------------------------------
// Adopting a core state without permanently losing one's drafts
// -------------------------------------------------------------------------------------------

/// A new core state: the configuration changed elsewhere (`hide_taskbar`), at another
/// revision, and a Theme moved.
fn core_moved() -> Snapshot {
    let mut next = snapshot();
    next.revision = "sha256:config-new".to_owned();
    next.config["hide_taskbar"] = json!(false);
    next.config["defaults"]["bar"]["thickness"] = json!(50);
    next.appearance["library"]["themes"][1]["revision"] = json!("rev-violet-2");
    next.appearance["library"]["themes"][1]["values"] =
        json!({ "palette.primary.500": "#6633cc", "shape.radius": "3px" });
    next.effects["revision"] = json!("sha256:effects-after");
    next
}

#[test]
fn an_adoption_with_drafts_keeps_them_aside_and_clean_state_keeps_nothing() {
    let mut model = model();
    // Nothing pending: nothing to keep.
    model.adopt_snapshot(&core_moved()).unwrap();
    assert!(model.dropped_drafts().is_none());

    set_config(&mut model, "/defaults/dock/thickness", json!(80));
    let before = entries(&model);
    model.adopt_snapshot(&snapshot()).unwrap();
    assert!(
        !model.has_pending_changes(),
        "the core is the source of truth"
    );
    let summary = model.dropped_drafts().expect("dropped drafts");
    assert_eq!(
        summary
            .entries
            .iter()
            .map(|change| (change.entry, change.cost, change.count))
            .collect::<Vec<_>>(),
        before
    );

    // One more snapshot, without an edit in between, keeps the same undo.
    model.adopt_snapshot(&core_moved()).unwrap();
    assert_eq!(model.dropped_drafts(), Some(summary));
}

#[test]
fn restoring_replays_the_drafts_on_the_new_baselines() {
    let mut model = model();
    set_config(&mut model, "/defaults/dock/thickness", json!(80));
    model.open_document("violet").unwrap();
    model
        .set_param_value("palette.primary.500", "#112233")
        .unwrap();
    model.composition_mut().toggle_layer("wide-dock");
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    assert_eq!(model.pending_changes().len(), 3);

    model.adopt_snapshot(&core_moved()).unwrap();
    assert!(!model.has_pending_changes());
    let restored = model.restore_dropped_drafts().expect("rejouable");
    assert!(restored.lost.is_empty(), "{:?}", restored.lost);
    assert!(restored.already_applied.is_empty());
    assert_eq!(
        restored
            .restored
            .iter()
            .map(|change| change.entry)
            .collect::<Vec<_>>(),
        [Entry::Docks, Entry::Theme, Entry::Effects]
    );

    // Configuration: the user's change, on top of what the core changed elsewhere.
    assert_eq!(model.config().draft()["defaults"]["dock"]["thickness"], 80);
    assert_eq!(model.config().draft()["hide_taskbar"], false);
    assert_eq!(model.config().draft()["defaults"]["bar"]["thickness"], 50);
    assert_eq!(
        model.config().baseline()["defaults"]["dock"]["thickness"],
        60
    );
    // The revision is that of the new state: Save goes out under the current core's guard.
    assert_eq!(model.config().revision(), Some("sha256:config-new"));
    assert!(model.config().conflict().is_none());

    // Theme: the modified document on the new baseline, the core's value kept elsewhere.
    assert_eq!(model.theme().document_id(), Some("violet"));
    assert_eq!(model.theme().revision(), Some("rev-violet-2"));
    assert_eq!(
        model
            .theme()
            .values()
            .get("palette.primary.500")
            .map(String::as_str),
        Some("#112233")
    );
    assert_eq!(
        model
            .theme()
            .values()
            .get("shape.radius")
            .map(String::as_str),
        Some("3px")
    );
    assert_eq!(
        model.theme().baseline_values()["palette.primary.500"],
        "#6633cc"
    );
    // Composition: the layer removed by the user is still removed.
    assert!(model.composition().draft().layers.is_empty());
    assert_eq!(model.composition().active().layers, ["wide-dock"]);
    // Effects: the disabled assignment, revision of the new state.
    assert_eq!(model.effects().draft().assignments[0]["enabled"], false);
    assert_eq!(model.effects().baseline().assignments[0]["enabled"], true);
    assert_eq!(model.effects().revision(), Some("sha256:effects-after"));
    assert!(model.save_blockers(SaveScope::All).is_empty());

    // The undo is consumed.
    assert!(model.dropped_drafts().is_none());
    assert_eq!(
        model.restore_dropped_drafts().unwrap_err(),
        loof_settings_model::state::RestoreError::Nothing
    );
}

#[test]
fn a_later_core_change_still_conflicts_at_save_after_the_replay() {
    let mut model = model();
    set_config(&mut model, "/defaults/dock/thickness", json!(80));
    model.adopt_snapshot(&core_moved()).unwrap();
    model.restore_dropped_drafts().expect("rejouable");
    let request = model.build_save(SaveScope::All).expect("ready to save");
    assert_eq!(
        request.params_value()["expected_revision"],
        "sha256:config-new"
    );
    // The core answers that the file moved again: the conflict is that of an ordinary Save.
    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "conflict", "saved": false, "conflict_target": "config",
                "current_revision": "sha256:config-newer", "issues": [] }),
        )
        .expect("readable response");
    assert!(
        matches!(outcome, SaveOutcome::Conflict { .. }),
        "{outcome:?}"
    );
    assert!(model.config().conflict().is_some());
}

#[test]
fn editing_after_the_adoption_ends_the_undo() {
    let mut model = model();
    set_config(&mut model, "/defaults/dock/thickness", json!(80));
    model.adopt_snapshot(&core_moved()).unwrap();
    assert!(model.dropped_drafts().is_some());
    set_config(&mut model, "/defaults/bar/thickness", json!(70));
    assert!(
        model.dropped_drafts().is_none(),
        "an edit invalidates the undo"
    );
    assert_eq!(
        model.restore_dropped_drafts().unwrap_err(),
        loof_settings_model::state::RestoreError::EditedSince
    );
    // The user's draft was not overwritten.
    assert_eq!(model.config().draft()["defaults"]["bar"]["thickness"], 70);
    assert_eq!(model.config().draft()["defaults"]["dock"]["thickness"], 60);
}

#[test]
fn forgetting_is_per_adoption() {
    let mut model = model();
    set_config(&mut model, "/defaults/dock/thickness", json!(80));
    model.adopt_snapshot(&core_moved()).unwrap();
    let first = model.dropped_drafts().unwrap().token;
    model.restore_dropped_drafts().unwrap();
    model.adopt_snapshot(&snapshot()).unwrap();
    // The replayed drafts are discarded in turn: a new undo, another token.
    let second = model.dropped_drafts().unwrap().token;
    assert_ne!(first, second);
    // A delay armed for the first adoption does not remove the second.
    model.forget_dropped_drafts_of(first);
    assert!(model.dropped_drafts().is_some());
    model.forget_dropped_drafts_of(second);
    assert!(model.dropped_drafts().is_none());
}

#[test]
fn what_cannot_be_replayed_is_reported_and_what_the_core_already_has_is_not_replayed() {
    let mut model = model();
    // A modified document that vanishes from the core, a configuration the core has already
    // received.
    model.open_document("violet").unwrap();
    model
        .set_param_value("palette.primary.500", "#112233")
        .unwrap();
    set_config(&mut model, "/hide_taskbar", json!(false));
    model.effects_mut().edit(|content| {
        content.assignments.push(json!({
            "effect": "ghost", "enabled": true, "scope": { "kind": "all_docks" }
        }));
    });
    let mut next = core_moved();
    next.appearance["library"]["themes"]
        .as_array_mut()
        .unwrap()
        .retain(|theme| theme["id"] != "violet");
    model.adopt_snapshot(&next).unwrap();
    let restored = model.restore_dropped_drafts().expect("rejouable");
    // The document no longer exists and the `ghost` Effect is not installed: reported, not
    // replayed.
    assert_eq!(restored.lost.len(), 2, "{:?}", restored.lost);
    assert!(restored.lost[0].contains("violet"));
    assert!(restored.lost[1].contains("ghost"));
    // `hide_taskbar` is already `false` in the core's new state: nothing to replay.
    assert!(restored.already_applied.contains(&Entry::Advanced));
    assert!(!model.config().is_dirty());
    assert!(!model.has_pending_changes());
    assert!(restored.restored.is_empty());
}

/// The layers being written are set aside with the other drafts and come back: the own look of
/// an object, started in the draft, and a value changed in a layer of the library, replayed on what the
/// library has now.
#[test]
fn restoring_brings_back_the_layers_being_written() {
    let mut model = model();
    model.set_instance_style(
        "main-dock",
        [("dock.items.gap".to_owned(), "9px".to_owned())]
            .into_iter()
            .collect(),
    );
    let own = model.layer_alone("main-dock").expect("the own look");
    model.edit_layer_values("wide-dock", |values| {
        values.insert("dock.frame.margin.top".to_owned(), "30px".to_owned());
    });
    assert!(model.layers_dirty());
    let before = entries(&model);

    let mut next = core_moved();
    next.appearance["library"]["themes"][2]["revision"] = json!("rev-layer-2");
    next.appearance["library"]["themes"][2]["values"] =
        json!({ "dock.frame.margin.top": "20px", "dock.frame.radius": "4px" });
    model.adopt_snapshot(&next).unwrap();
    assert!(!model.has_pending_changes(), "the core is the truth");
    let summary = model.dropped_drafts().expect("set aside");
    assert_eq!(
        summary
            .entries
            .iter()
            .map(|change| (change.entry, change.cost, change.count))
            .collect::<Vec<_>>(),
        before
    );

    let restored = model.restore_dropped_drafts().expect("replayable");
    assert!(restored.lost.is_empty(), "{:?}", restored.lost);
    assert_eq!(entries(&model), before, "everything is pending again");
    // The own look: started again, on the object, with its value.
    assert!(model.layers().is_started(&own));
    assert_eq!(model.instance_style("main-dock")["dock.items.gap"], "9px");
    assert!(model.composition().draft().layers.contains(&own));
    // The layer of the library: the user's value on top of what the core has now.
    let wide = model.layer_values("wide-dock");
    assert_eq!(wide["dock.frame.margin.top"], "30px");
    assert_eq!(wide["dock.frame.radius"], "4px");
    assert_eq!(model.layers().revision("wide-dock"), Some("rev-layer-2"));
    assert!(model.save_blockers(SaveScope::All).is_empty());
}

/// A layer that left the library while its draft was set aside is told, not replayed.
#[test]
fn a_layer_gone_from_the_library_is_reported_lost() {
    let mut model = model();
    model.edit_layer_values("wide-dock", |values| {
        values.insert("dock.frame.margin.top".to_owned(), "30px".to_owned());
    });
    let mut next = core_moved();
    next.appearance["library"]["themes"]
        .as_array_mut()
        .unwrap()
        .retain(|theme| theme["id"] != "wide-dock");
    next.appearance["library"]["active_layers"] = json!([]);
    model.adopt_snapshot(&next).unwrap();
    let restored = model.restore_dropped_drafts().expect("replayable");
    assert_eq!(restored.lost.len(), 1, "{:?}", restored.lost);
    assert!(
        restored.lost[0].contains("Wide dock"),
        "{:?}",
        restored.lost
    );
    assert!(!model.has_pending_changes());
}

/// A Settings that ended without being asked: its drafts, kept on disk, are set aside in the
/// next one as an adoption sets them aside, and "Keep my changes" replays them on the core's state
/// of that moment.
#[test]
fn drafts_kept_on_disk_come_back_in_the_next_settings() {
    let mut before = model();
    set_config(&mut before, "/defaults/dock/thickness", json!(80));
    before.open_document("violet").unwrap();
    before
        .set_param_value("palette.primary.500", "#112233")
        .unwrap();
    before.composition_mut().toggle_layer("wide-dock");
    before.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    before.set_instance_style(
        "main-dock",
        [("dock.items.gap".to_owned(), "9px".to_owned())]
            .into_iter()
            .collect(),
    );
    let pending = entries(&before);
    let file = before.drafts_to_keep().expect("pending drafts are kept");

    // The next Settings, on what the core holds now.
    let mut after = SettingsModel::new();
    after.adopt_snapshot(&core_moved()).unwrap();
    assert!(after.set_aside_kept_drafts(&file));
    assert!(!after.has_pending_changes(), "nothing applies by itself");
    let summary = after.dropped_drafts().expect("offered");
    assert_eq!(
        summary
            .entries
            .iter()
            .map(|change| (change.entry, change.cost, change.count))
            .collect::<Vec<_>>(),
        pending
    );

    let restored = after.restore_dropped_drafts().expect("replayable");
    assert!(restored.lost.is_empty(), "{:?}", restored.lost);
    assert_eq!(entries(&after), pending, "everything is pending again");
    assert_eq!(after.config().draft()["defaults"]["dock"]["thickness"], 80);
    // The core's own change of that moment stays.
    assert_eq!(after.config().draft()["defaults"]["bar"]["thickness"], 50);
    assert_eq!(after.config().revision(), Some("sha256:config-new"));
    assert_eq!(after.theme().document_id(), Some("violet"));
    assert_eq!(
        after
            .theme()
            .values()
            .get("palette.primary.500")
            .map(String::as_str),
        Some("#112233")
    );
    assert!(
        !after
            .composition()
            .draft()
            .layers
            .contains(&"wide-dock".to_owned())
    );
    assert_eq!(after.effects().draft().assignments[0]["enabled"], false);
    assert_eq!(after.instance_style("main-dock")["dock.items.gap"], "9px");
    assert!(after.save_blockers(SaveScope::All).is_empty());
}

/// Nothing pending, nothing kept: the file goes. A file that is not one, or that holds nothing to
/// bring back, is ignored, and drafts already pending are never replaced by a file.
#[test]
fn only_pending_drafts_are_kept_and_a_file_never_replaces_drafts() {
    let mut clean = model();
    assert!(clean.drafts_to_keep().is_none());
    assert!(!clean.set_aside_kept_drafts("not json"));
    assert!(!clean.set_aside_kept_drafts(r#"{"format": 99}"#));
    let mut other = model();
    set_config(&mut other, "/defaults/dock/thickness", json!(80));
    let file = other.drafts_to_keep().unwrap();
    // Pending drafts here: the file is not taken.
    set_config(&mut clean, "/defaults/bar/thickness", json!(70));
    assert!(!clean.set_aside_kept_drafts(&file));
    assert_eq!(clean.config().draft()["defaults"]["bar"]["thickness"], 70);
    assert!(clean.dropped_drafts().is_none());
}
