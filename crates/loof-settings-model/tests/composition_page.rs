//! The `Composition` page of Carve: every layer of the draft in one list and one
//! order, the ones started here included; what a Save keeps of it; what Discard gives back; what the
//! recap says. On the real registry, with no window.

use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::layer_mode::Host;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::save::{SaveOutcome, SaveScope};
use loof_settings_model::{RecapId, SettingsModel, Snapshot};
use serde_json::{Value, json};

const OPACITY: &str = "dock.background.grain.opacity";

fn config() -> Value {
    json!({
        "surface": [
            { "type": "dock", "name": "dock-right", "edge": "right", "start": [],
              "center": [{ "type": "applications" }], "end": [] },
            { "type": "dock", "name": "dock-bottom", "edge": "bottom", "start": [],
              "center": ["applications"], "end": [] },
            { "type": "bar", "name": "top", "edge": "top", "start": [], "center": [],
              "end": ["cpu"] }
        ]
    })
}

/// Active, in order: `wide` (shipped, everywhere), `frosted` (aimed at `dock-right`) and `calm`
/// (everywhere). `idle` is off but keeps its target `top`.
fn library() -> Value {
    json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "daylight",
            "active_layers": ["wide", "frosted", "calm"],
            "layer_targets": { "frosted": ["dock-right"], "idle": ["top"] },
            "themes": [
                { "id": "daylight", "name": "Daylight", "kind": "base", "values": {} },
                { "id": "night", "name": "Night", "kind": "base", "values": {} },
                { "id": "wide", "name": "Wide", "kind": "layer", "revision": "rev-w",
                  "provenance": { "source": "bundled" },
                  "original": { "name": "Wide",
                                "values": { "dock.items.icon-size": "48px", "dock.items.gap": "10px" } },
                  "values": { "dock.items.icon-size": "48px", "dock.items.gap": "10px" } },
                { "id": "frosted", "name": "Frosted", "kind": "layer", "revision": "rev-f",
                  "values": { OPACITY: "0.5" } },
                { "id": "calm", "name": "Calm", "kind": "layer", "revision": "rev-c",
                  "values": { "dock.items.gap": "4px" } },
                { "id": "idle", "name": "Idle", "kind": "layer", "revision": "rev-i",
                  "values": { "bar.background.grain.opacity": "0.3" } },
                { "id": "spare", "name": "Spare", "kind": "layer", "revision": "rev-s",
                  "values": { "dock.items.gap": "2px" } }
            ],
            "stack": [],
            "composed_values": {}
        }
    })
}

fn model() -> SettingsModel {
    model_on(config())
}

fn model_on(config: Value) -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config,
            registry: loof_registry::Registry.to_json(),
            appearance: library(),
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document("daylight").expect("the document");
    model
}

/// The ids of the rows, in order.
fn rows(model: &SettingsModel) -> Vec<String> {
    model
        .composition_view()
        .layers
        .into_iter()
        .map(|row| row.card.id)
        .collect()
}

/// Gives the layer a setting, as a page of Carve does.
fn write(model: &mut SettingsModel, id: &str, value: &str) {
    model
        .write_look(&DocKey::Layer(id.to_owned()), OPACITY, value)
        .expect("written");
}

fn saved(model: &mut SettingsModel, response: Value) {
    let request = model.build_save(SaveScope::All).expect("a request");
    let outcome = model
        .apply_save_response(&request, &response)
        .expect("a response");
    assert!(matches!(outcome, SaveOutcome::Saved(_)), "{outcome:?}");
}

// ---------------------------------------------------------------------------------------------
// One list, one order
// ---------------------------------------------------------------------------------------------

#[test]
fn the_page_lists_the_active_layers_in_order_then_the_one_that_is_off_with_its_targets() {
    let model = model();
    assert_eq!(rows(&model), ["wide", "frosted", "calm", "idle"]);
    let view = model.composition_view();
    let reach: Vec<(&str, &str, bool)> = view
        .layers
        .iter()
        .map(|row| (row.card.id.as_str(), row.reach.as_str(), row.enabled))
        .collect();
    assert_eq!(
        reach,
        [
            ("wide", "Everywhere", true),
            ("frosted", "dock-right", true),
            ("calm", "Everywhere", true),
            ("idle", "top", false),
        ]
    );
    assert!(view.layers[0].shipped && !view.layers[1].shipped);
    assert_eq!(view.layers[1].settings, 1);
    assert_eq!(
        view.addable_layers
            .iter()
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>(),
        ["spare"]
    );
    assert!(!view.dirty);
}

#[test]
fn a_layer_that_is_off_with_its_targets_comes_back_as_it_was() {
    let mut model = model();
    assert!(!model.active_layers().contains(&"idle".to_owned()));
    assert!(model.composition_mut().set_layer_enabled("idle", true));
    assert_eq!(
        model.active_layers().last().map(String::as_str),
        Some("idle")
    );
    assert_eq!(model.layer_targets("idle"), Some(vec!["top".to_owned()]));
    // The switch back off restores the saved composition: nothing changed.
    assert!(model.composition_mut().set_layer_enabled("idle", false));
    assert!(!model.composition().is_dirty());
    // On, the Save sends the layer in the order and the targets are untouched.
    assert!(model.composition_mut().set_layer_enabled("idle", true));
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": ["wide", "frosted", "calm", "idle"] })
    );
}

// ---------------------------------------------------------------------------------------------
// A layer started here
// ---------------------------------------------------------------------------------------------

#[test]
fn new_layer_applies_everywhere_is_active_and_last_and_named_in_turn() {
    let mut model = model();
    let first = model.start_new_layer();
    let second = model.start_new_layer();
    assert_eq!(model.layer_name(&first), "Layer");
    assert_eq!(model.layer_name(&second), "Layer 2");
    assert_eq!(model.layer_targets(&first), None, "it applies everywhere");
    assert_eq!(
        model.active_layers()[3..],
        [first.clone(), second.clone()],
        "active, last, in the order they were started"
    );
    let view = model.composition_view();
    let row = view.layers.iter().find(|row| row.card.id == first).unwrap();
    assert!(row.started && row.enabled);
    assert_eq!(row.reach, "Everywhere");
    assert_eq!(row.settings, 0);
    // Empty, it is nothing to the draft.
    assert!(!view.dirty && !model.has_pending_changes());
}

#[test]
fn a_started_layer_moves_like_the_others_and_keeps_its_place_after_the_save() {
    let mut model = model();
    let id = model.start_new_layer();
    let at = rows(&model).iter().position(|own| *own == id).unwrap();
    model.composition_mut().move_slot(at, 1);
    assert_eq!(rows(&model)[..3], ["wide", id.as_str(), "frosted"]);
    assert_eq!(
        model.active_layers()[1],
        id,
        "the order of the model is the truth"
    );
    write(&mut model, &id, "0.4");
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": ["wide", id.clone(), "frosted", "calm"] })
    );
    let sent = &request.params().layers[&id];
    assert_eq!(sent.name.as_deref(), Some("Layer"));
    assert!(sent.targets.is_empty(), "everywhere");
    assert_eq!(sent.active, None);
    saved(
        &mut model,
        json!({
            "status": "saved", "restart_required": false, "issues": [],
            "layers": { id.clone(): { "revision": "r1", "name": "Layer",
                                      "values": { OPACITY: "0.4" } } },
            "composition": { "base": "daylight", "layers": ["wide", id.clone(), "frosted", "calm"],
                             "targets": { "frosted": ["dock-right"], "idle": ["top"] },
                             "changed": true }
        }),
    );
    assert_eq!(model.active_layers()[1], id);
    assert_eq!(
        model.library().unwrap().active_layers,
        ["wide", id.as_str(), "frosted", "calm"]
    );
    assert_eq!(
        rows(&model),
        ["wide", id.as_str(), "frosted", "calm", "idle"]
    );
    assert!(!model.has_pending_changes());
    assert!(!model.composition_view().layers[1].started);
    // The next write is a rewrite of a layer the library has.
    write(&mut model, &id, "0.7");
    let again = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        again.params().layers[&id].expected_revision.as_deref(),
        Some("r1")
    );
    assert!(
        again
            .params_value()
            .get("composition")
            .is_none_or(Value::is_null)
    );
}

#[test]
fn a_started_layer_left_empty_leaves_no_trace_in_the_layers_or_the_targets() {
    let mut model = model();
    let id = model.start_new_layer();
    model.set_layer_targets(&id, vec!["dock-bottom".to_owned()]);
    // It is a layer of the page (its objects read it), and not a change of the draft.
    assert!(model.active_layers().contains(&id));
    assert_eq!(model.layer_targets_table()[&id], ["dock-bottom"]);
    assert!(!model.composition().draft().layers.contains(&id));
    assert!(!model.composition().draft().targets.contains_key(&id));
    assert!(!model.composition().is_dirty() && model.composition().change().is_empty());
    assert!(model.theme_preview_params().is_none());
    assert!(model.build_save(SaveScope::All).is_err(), "nothing to save");
    // A setting makes it a layer of the draft, aimed at the Dock; taking it away makes it nothing again.
    write(&mut model, &id, "0.4");
    assert!(model.composition().draft().layers.contains(&id));
    assert_eq!(model.composition().draft().targets[&id], ["dock-bottom"]);
    model.edit_layer_values(&id, |values| values.clear());
    assert!(!model.composition().draft().layers.contains(&id));
    assert!(model.composition().change().is_empty());
    assert!(model.build_save(SaveScope::All).is_err());
    // Another change goes out without it.
    assert!(model.composition_mut().set_layer_enabled("calm", false));
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": ["wide", "frosted"] })
    );
    assert!(request.params().layers.is_empty());
}

// ---------------------------------------------------------------------------------------------
// Where a layer applies
// ---------------------------------------------------------------------------------------------

#[test]
fn everywhere_takes_the_targets_away_and_the_layer_stays_active() {
    let mut model = model();
    model.set_layer_everywhere("frosted");
    assert_eq!(model.layer_targets("frosted"), None);
    assert!(model.active_layers().contains(&"frosted".to_owned()));
    assert_eq!(model.layer_reach("frosted"), "Everywhere");
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value()["composition"],
        json!({ "targets": { "idle": ["top"] } }),
        "the table the Save sends no longer has the layer"
    );
    saved(
        &mut model,
        json!({
            "status": "saved", "restart_required": false, "issues": [],
            "composition": { "base": "daylight", "layers": ["wide", "frosted", "calm"],
                             "targets": { "idle": ["top"] }, "changed": true }
        }),
    );
    assert!(!model.composition().is_dirty());
    assert!(
        !model
            .library()
            .unwrap()
            .layer_targets
            .contains_key("frosted")
    );
    // A box unchecked leaves everywhere: every other instance stays (see the tests below).
    model.toggle_layer_target("frosted", "dock-bottom");
    assert_eq!(
        model.layer_targets("frosted"),
        Some(vec!["dock-right".to_owned(), "type:bar".to_owned()])
    );
}

// ---------------------------------------------------------------------------------------------
// The shortcuts of `APPLIES TO`: Everywhere, All Docks, All Status bars, then the instances
// ---------------------------------------------------------------------------------------------

fn targets(model: &SettingsModel, id: &str) -> Vec<String> {
    model.layer_targets(id).unwrap_or_default()
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

/// The names of the boxes that show checked, in the order of the sheet.
fn checked(model: &SettingsModel, id: &str) -> Vec<String> {
    model
        .layer_target_choices(id)
        .instances
        .into_iter()
        .filter(|instance| instance.checked)
        .map(|instance| instance.name)
        .collect()
}

/// The shortcuts that show chosen, `Everywhere` included.
fn chosen(model: &SettingsModel, id: &str) -> Vec<String> {
    let choices = model.layer_target_choices(id);
    let mut chosen: Vec<String> = choices
        .everywhere
        .then(|| "Everywhere".to_owned())
        .into_iter()
        .collect();
    chosen.extend(
        choices
            .shortcuts
            .into_iter()
            .filter(|shortcut| shortcut.chosen)
            .map(|shortcut| shortcut.label),
    );
    chosen
}

#[test]
fn the_sheet_offers_the_shortcuts_then_the_instances_and_hides_a_shortcut_with_no_object() {
    let model = model();
    let choices = model.layer_target_choices("frosted");
    assert_eq!(
        choices
            .shortcuts
            .iter()
            .map(|shortcut| shortcut.label.as_str())
            .collect::<Vec<_>>(),
        ["All docks", "All bars"]
    );
    assert_eq!(
        choices
            .instances
            .iter()
            .map(|instance| (instance.name.as_str(), instance.kind.type_key()))
            .collect::<Vec<_>>(),
        [
            ("dock-right", "dock"),
            ("dock-bottom", "dock"),
            ("top", "bar")
        ]
    );
    // No Status bar on this desktop: `All Status bars` is not offered.
    let docks_only = model_on(json!({
        "surface": [
            { "type": "dock", "name": "dock-right", "edge": "right", "start": [],
              "center": [], "end": [] }
        ]
    }));
    let labels: Vec<String> = docks_only
        .layer_target_choices("frosted")
        .shortcuts
        .into_iter()
        .map(|shortcut| shortcut.label)
        .collect();
    assert_eq!(labels, ["All docks"]);
    // No object at all: nothing but `Everywhere`.
    let nothing = model_on(json!({ "surface": [] }));
    let choices = nothing.layer_target_choices("frosted");
    assert!(choices.shortcuts.is_empty() && choices.instances.is_empty());
}

#[test]
fn everywhere_shows_every_box_checked_and_only_its_own_shortcut_chosen() {
    let mut model = model();
    assert_eq!(chosen(&model, "calm"), ["Everywhere"]);
    assert_eq!(
        checked(&model, "calm"),
        ["dock-right", "dock-bottom", "top"]
    );
    // A layer aimed at one Dock is not Everywhere: only its box is checked.
    assert_eq!(chosen(&model, "frosted"), Vec::<String>::new());
    assert_eq!(checked(&model, "frosted"), ["dock-right"]);
    // The shortcut takes the targets away and comes back to Everywhere.
    model.toggle_layer_everywhere("frosted");
    assert_eq!(model.layer_targets("frosted"), None);
    assert_eq!(chosen(&model, "frosted"), ["Everywhere"]);
}

#[test]
fn all_docks_adds_the_type_drops_the_names_it_covers_and_keeps_the_other_targets() {
    let mut model = model();
    model.set_layer_targets("frosted", names(&["dock-right", "top"]));
    model.toggle_layer_type("frosted", ObjectKind::Dock);
    assert_eq!(targets(&model, "frosted"), ["top", "type:dock"]);
    assert_eq!(model.layer_reach("frosted"), "All docks, top");
    assert_eq!(chosen(&model, "frosted"), ["All docks"]);
    assert_eq!(
        checked(&model, "frosted"),
        ["dock-right", "dock-bottom", "top"]
    );
    // A Dock created later follows; the Status bar named by its name does not extend.
    let later = Host::new(ObjectKind::Dock, "dock-tomorrow");
    assert_eq!(model.layers_reaching(&later), ["frosted"]);
    let bar_later = Host::new(ObjectKind::StatusBar, "bar-tomorrow");
    assert!(
        model
            .layers_reaching(&bar_later)
            .iter()
            .all(|id| id != "frosted")
    );
    // `All Status bars` is the same gesture on the other type.
    model.toggle_layer_type("frosted", ObjectKind::StatusBar);
    assert_eq!(targets(&model, "frosted"), ["type:bar", "type:dock"]);
    assert_eq!(model.layer_reach("frosted"), "All docks, All bars");
    assert_eq!(chosen(&model, "frosted"), ["All docks", "All bars"]);
}

#[test]
fn all_docks_from_everywhere_narrows_the_layer_to_the_docks() {
    let mut model = model();
    model.toggle_layer_type("calm", ObjectKind::Dock);
    assert_eq!(targets(&model, "calm"), ["type:dock"]);
    assert!(model.active_layers().contains(&"calm".to_owned()));
    assert_eq!(model.layer_reach("calm"), "All docks");
}

#[test]
fn ticking_every_instance_one_by_one_never_writes_a_type() {
    let mut model = model();
    // Nowhere first: the layer is off with no target.
    model.toggle_layer_everywhere("calm");
    assert_eq!(model.layer_reach("calm"), "Nowhere");
    for name in ["dock-right", "dock-bottom", "top"] {
        model.toggle_layer_target("calm", name);
    }
    assert_eq!(
        targets(&model, "calm"),
        ["dock-bottom", "dock-right", "top"]
    );
    assert!(
        targets(&model, "calm")
            .iter()
            .all(|own| !own.starts_with("type:"))
    );
    assert!(model.active_layers().contains(&"calm".to_owned()));
    assert_eq!(
        checked(&model, "calm"),
        ["dock-right", "dock-bottom", "top"]
    );
    assert_eq!(chosen(&model, "calm"), Vec::<String>::new());
    // The Dock created tomorrow is not reached.
    let later = Host::new(ObjectKind::Dock, "dock-tomorrow");
    assert!(model.layers_reaching(&later).iter().all(|id| id != "calm"));
}

#[test]
fn a_shortcut_chosen_already_takes_its_target_away_and_the_last_one_leaves_nowhere() {
    let mut model = model();
    model.set_layer_targets("frosted", names(&["top", "type:dock"]));
    // `All Docks` again: the type goes, `top` stays.
    model.toggle_layer_type("frosted", ObjectKind::Dock);
    assert_eq!(targets(&model, "frosted"), ["top"]);
    assert!(model.active_layers().contains(&"frosted".to_owned()));
    // The last target by the shortcut: the layer goes off and says `Nowhere`.
    model.set_layer_targets("frosted", names(&["type:dock"]));
    model.toggle_layer_type("frosted", ObjectKind::Dock);
    assert!(!model.active_layers().contains(&"frosted".to_owned()));
    assert_eq!(model.layer_reach("frosted"), "Nowhere");
    assert_eq!(
        rows(&model),
        ["wide", "frosted", "calm", "idle"],
        "still listed"
    );
    // `Everywhere` chosen: the same click turns the layer off.
    assert_eq!(chosen(&model, "calm"), ["Everywhere"]);
    model.toggle_layer_everywhere("calm");
    assert!(!model.active_layers().contains(&"calm".to_owned()));
    assert_eq!(model.layer_reach("calm"), "Nowhere");
    assert_eq!(chosen(&model, "calm"), Vec::<String>::new());
    // And clicked again, it comes back everywhere.
    model.toggle_layer_everywhere("calm");
    assert_eq!(model.layer_reach("calm"), "Everywhere");
}

#[test]
fn unchecking_an_instance_under_everywhere_names_every_other_one() {
    let mut model = model();
    // `dock-right` out: the other Docks are named, the Status bars stay whole.
    model.toggle_layer_target("calm", "dock-right");
    assert_eq!(targets(&model, "calm"), ["dock-bottom", "type:bar"]);
    assert_eq!(model.layer_reach("calm"), "All bars, dock-bottom");
    assert_eq!(checked(&model, "calm"), ["dock-bottom", "top"]);
    assert!(model.active_layers().contains(&"calm".to_owned()));
    // A Status bar out of Everywhere: the Docks stay whole.
    let mut model = self::model();
    model.toggle_layer_target("calm", "top");
    assert_eq!(targets(&model, "calm"), ["type:dock"]);
}

#[test]
fn unchecking_a_dock_under_all_docks_drops_the_type_and_names_the_others() {
    let mut model = model();
    model.set_layer_targets("frosted", names(&["top", "type:dock"]));
    model.toggle_layer_target("frosted", "dock-right");
    assert_eq!(targets(&model, "frosted"), ["dock-bottom", "top"]);
    assert_eq!(chosen(&model, "frosted"), Vec::<String>::new());
    assert_eq!(checked(&model, "frosted"), ["dock-bottom", "top"]);
    // The last ones by their boxes: nowhere.
    model.toggle_layer_target("frosted", "dock-bottom");
    model.toggle_layer_target("frosted", "top");
    assert_eq!(model.layer_reach("frosted"), "Nowhere");
}

#[test]
fn unchecking_the_last_target_turns_the_layer_off_and_keeps_it_listed() {
    let mut model = model();
    model.toggle_layer_target("frosted", "dock-right");
    assert!(!model.active_layers().contains(&"frosted".to_owned()));
    assert_eq!(
        rows(&model),
        ["wide", "frosted", "calm", "idle"],
        "still listed"
    );
    let view = model.composition_view();
    assert!(!view.layers[1].enabled);
    // Off with no target left, it applies nowhere: neither the sheet nor the row says `Everywhere`.
    assert!(!model.layer_is_everywhere("frosted"));
    assert_eq!(model.layer_reach("frosted"), "Nowhere");
    // Switched back on, it applies everywhere, and the sheet says so.
    model.set_layer_everywhere("frosted");
    assert!(model.layer_is_everywhere("frosted"));
    assert!(model.active_layers().contains(&"frosted".to_owned()));
    assert_eq!(model.layer_reach("frosted"), "Everywhere");
}

#[test]
fn a_layer_that_is_off_and_listed_survives_the_save_and_the_reload() {
    let mut model = model();
    assert!(model.composition_mut().set_layer_enabled("frosted", false));
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": ["wide", "calm"] })
    );
    saved(
        &mut model,
        json!({
            "status": "saved", "restart_required": false, "issues": [],
            "composition": { "base": "daylight", "layers": ["wide", "calm"],
                             "targets": { "frosted": ["dock-right"], "idle": ["top"] },
                             "changed": true }
        }),
    );
    // Still in the list after the save, off, where it was.
    assert_eq!(rows(&model), ["wide", "frosted", "calm", "idle"]);
    assert!(!model.composition_view().layers[1].enabled);
    // A reload (a snapshot of the saved state) lists it the same way, after the active ones.
    let mut reloaded = SettingsModel::new();
    let mut appearance = library();
    appearance["library"]["active_layers"] = json!(["wide", "calm"]);
    reloaded
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: config(),
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects: json!({}),
        })
        .unwrap();
    assert_eq!(rows(&reloaded), ["wide", "calm", "frosted", "idle"]);
    // Switched on, it is the layer it was: same targets.
    assert!(
        reloaded
            .composition_mut()
            .set_layer_enabled("frosted", true)
    );
    assert_eq!(
        reloaded.layer_targets("frosted"),
        Some(vec!["dock-right".to_owned()])
    );
    assert_eq!(reloaded.active_layers(), ["wide", "calm", "frosted"]);
}

// ---------------------------------------------------------------------------------------------
// Shipped layers, removal
// ---------------------------------------------------------------------------------------------

#[test]
fn a_shipped_layer_is_removed_like_any_other_and_the_library_remembers_it() {
    let mut model = model();
    assert!(model.library().unwrap().shipped_removed.layers.is_empty());
    // The removal at the Save is there for a layer gloof ships.
    assert!(model.remove_layer("wide"));
    assert!(!model.layer_exists("wide"));
    let request = model.build_save(SaveScope::All).unwrap();
    let sent = &request.params().layers["wide"];
    assert!(sent.values.is_empty());
    assert_eq!(sent.expected_revision.as_deref(), Some("rev-w"));
    let outcome = model
        .apply_save_response(
            &request,
            &json!({
                "status": "saved", "restart_required": false, "issues": [],
                "layers": { "wide": { "removed": true } },
                "composition": { "base": "daylight", "layers": ["frosted", "calm"],
                                 "targets": { "frosted": ["dock-right"], "idle": ["top"] },
                                 "changed": true }
            }),
        )
        .unwrap();
    assert!(matches!(outcome, SaveOutcome::Saved(_)));
    assert!(model.library().unwrap().theme("wide").is_none());
    assert!(!model.has_pending_changes());
    // The line at the bottom of the Layers tab: what is removed and still shipped.
    let gone: Vec<&str> = model
        .library()
        .unwrap()
        .shipped_removed
        .layers
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(gone, ["wide"]);
    // A layer that was never shipped leaves nothing to bring back.
    assert!(model.remove_layer("calm"));
    let request = model.build_save(SaveScope::All).unwrap();
    model
        .apply_save_response(
            &request,
            &json!({
                "status": "saved", "restart_required": false, "issues": [],
                "layers": { "calm": { "removed": true } },
                "composition": { "base": "daylight", "layers": ["frosted"],
                                 "targets": { "frosted": ["dock-right"], "idle": ["top"] },
                                 "changed": true }
            }),
        )
        .unwrap();
    assert_eq!(model.library().unwrap().shipped_removed.layers.len(), 1);
}

#[test]
fn removing_a_layer_of_one_s_own_takes_it_out_of_everywhere_at_the_save() {
    let mut model = model();
    assert!(model.remove_layer("frosted"));
    assert_eq!(rows(&model), ["wide", "calm", "idle"]);
    assert!(
        model
            .composition_view()
            .addable_layers
            .iter()
            .all(|card| card.id != "frosted")
    );
    assert_eq!(model.layer_targets("frosted"), None);
    let request = model.build_save(SaveScope::All).unwrap();
    assert!(request.params().layers["frosted"].values.is_empty());
    assert_eq!(
        request.params().layers["frosted"]
            .expected_revision
            .as_deref(),
        Some("rev-f")
    );
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": ["wide", "calm"], "targets": { "idle": ["top"] } })
    );
    saved(
        &mut model,
        json!({
            "status": "saved", "restart_required": false, "issues": [],
            "layers": { "frosted": { "removed": true } },
            "composition": { "base": "daylight", "layers": ["wide", "calm"],
                             "targets": { "idle": ["top"] }, "changed": true }
        }),
    );
    assert!(model.library().unwrap().theme("frosted").is_none());
    assert!(
        !model
            .library()
            .unwrap()
            .layer_targets
            .contains_key("frosted")
    );
    assert_eq!(rows(&model), ["wide", "calm", "idle"]);
    assert!(!model.has_pending_changes());
    // A layer started here and removed just goes.
    let id = model.start_new_layer();
    assert!(model.remove_layer(&id));
    assert_eq!(rows(&model), ["wide", "calm", "idle"]);
    assert!(model.layers().values(&id).is_none());
}

// ---------------------------------------------------------------------------------------------
// One draft, one Save
// ---------------------------------------------------------------------------------------------

#[test]
fn nothing_is_written_before_save_and_discard_gives_everything_back() {
    let mut model = model();
    let before = rows(&model);
    let view_before = model.composition_view();
    assert!(model.composition_set_base("night"));
    let id = model.start_new_layer();
    write(&mut model, &id, "0.4");
    model.set_layer_targets(&id, vec!["top".to_owned()]);
    let at = rows(&model).iter().position(|own| *own == id).unwrap();
    model.composition_mut().move_slot(at, 0);
    model.toggle_layer_target("frosted", "dock-bottom");
    assert!(model.remove_layer("calm"));
    assert!(model.rename_layer("frosted", "Icy").is_ok());
    assert!(model.has_pending_changes());
    assert!(model.composition_view().dirty);
    // The saved state is what it was: the library has no new layer.
    assert!(model.library().unwrap().theme(&id).is_none());
    assert_eq!(
        model.library().unwrap().active_layers,
        ["wide", "frosted", "calm"]
    );
    model.discard_all();
    assert_eq!(rows(&model), before);
    assert_eq!(model.composition_view(), view_before);
    assert!(!model.has_pending_changes());
    assert!(model.layers().values(&id).is_none());
    assert_eq!(model.layer_name("frosted"), "Frosted");
}

#[test]
fn the_recap_tells_created_removed_renamed_retargeted_and_reordered_layers() {
    let mut model = model();
    // Created.
    let id = model.start_new_layer();
    write(&mut model, &id, "0.4");
    // Removed.
    assert!(model.remove_layer("calm"));
    // Renamed.
    assert!(model.rename_layer("frosted", "Icy").is_ok());
    // Retargeted.
    model.toggle_layer_target("frosted", "dock-bottom");
    // Reordered: `frosted` first.
    let at = rows(&model)
        .iter()
        .position(|own| own == "frosted")
        .unwrap();
    model.composition_mut().move_slot(at, 0);
    let recap = model.recap();
    let sentence = |item: &RecapId| {
        recap
            .items
            .iter()
            .find(|candidate| candidate.id == *item)
            .unwrap_or_else(|| panic!("{item:?} is not in {recap:?}"))
    };
    assert_eq!(sentence(&RecapId::Layer(id.clone())).group, "Layer");
    assert_eq!(
        sentence(&RecapId::Layer("calm".into())).sentence,
        "Theme layer removed"
    );
    assert!(
        sentence(&RecapId::Layer("frosted".into()))
            .sentence
            .contains("Renamed from Frosted")
    );
    let layers = sentence(&RecapId::Layers);
    assert_eq!(
        layers.sentence, "Layers: Wide, Frosted, Calm → Icy, Wide, Layer",
        "created, removed and reordered, by name"
    );
    let retargeted: Vec<(&str, &str, &str)> = layers
        .details
        .iter()
        .map(|line| {
            (
                line.label.as_str(),
                line.before.as_str(),
                line.after.as_str(),
            )
        })
        .collect();
    assert_eq!(
        retargeted,
        [("Icy", "dock-right", "dock-bottom, dock-right")]
    );
    // The list of layers cannot be saved without the layer it names.
    assert!(layers.requires.contains(&RecapId::Layer(id)));
}

#[test]
fn a_retarget_alone_is_told_too() {
    let mut model = model();
    model.set_layer_everywhere("frosted");
    let recap = model.recap();
    let item = recap
        .items
        .iter()
        .find(|item| item.id == RecapId::Layers)
        .expect("the recap tells it");
    assert_eq!(item.sentence, "Frosted applies to: dock-right → Everywhere");
}

#[test]
fn a_layer_that_applies_everywhere_is_not_the_layer_of_an_object() {
    use loof_settings_model::carve::{Object, Selection};
    use loof_settings_model::layer_mode::{Host, ObjectLayer};
    use loof_settings_model::nav::ObjectKind;
    let mut model = model();
    // `calm` and `wide` apply everywhere and are active; `dock-bottom` has no layer of its own.
    let host = Host::new(ObjectKind::Dock, "dock-bottom");
    assert_eq!(model.object_layer(&host), None);
    let id = model.start_new_layer();
    write(&mut model, &id, "0.4");
    assert_eq!(
        model.object_layer(&host),
        None,
        "New layer is everywhere too"
    );
    let selection = Selection::new(Object::instance(ObjectKind::Dock, "dock-bottom"));
    assert!(matches!(
        model.object_layer_view(&selection),
        Some(ObjectLayer::Free { .. })
    ));
    // Aimed at the Dock, it becomes its layer.
    model.set_layer_targets(&id, vec!["dock-bottom".to_owned()]);
    assert_eq!(model.object_layer(&host), Some(id));
}

#[test]
fn unchecking_the_only_object_under_everywhere_leaves_nowhere_and_not_an_empty_type() {
    let mut model = model_on(json!({ "surface": [
        { "type": "dock", "name": "dock-right", "edge": "right", "start": [],
          "center": ["applications"], "end": [] }
    ] }));
    model.set_layer_everywhere("calm");
    model.toggle_layer_instance("calm", ObjectKind::Dock, "dock-right");
    assert_eq!(
        model.layer_targets("calm"),
        None,
        "no `All Status bars` with no Status bar"
    );
    assert_eq!(model.layer_reach("calm"), "Nowhere");
}

#[test]
fn removing_from_the_composition_keeps_the_layer_in_the_library() {
    let mut model = model();
    assert!(model.remove_from_composition("frosted"));
    assert_eq!(rows(&model), ["wide", "calm", "idle"]);
    assert_eq!(model.layer_targets("frosted"), None);
    assert!(model.layer_exists("frosted"));
    // The `Layers` page lists it again, off, after the others, and a second removal
    // has nothing to do.
    let line = |model: &SettingsModel| {
        model
            .layers_view()
            .into_iter()
            .find(|line| line.id.as_deref() == Some("frosted"))
    };
    let off = line(&model).expect("the layer off");
    assert_eq!(off.enabled, Some(false));
    assert!(!off.listed && !off.can_move_up && !off.can_move_down);
    // After the layers the composition lists.
    let view = model.layers_view();
    let at = |id: &str| view.iter().position(|line| line.id.as_deref() == Some(id));
    assert!(at("frosted") > at("idle"));
    assert!(!model.remove_from_composition("frosted"));
    // The Save takes it off the desktop and deletes nothing.
    let request = model.build_save(SaveScope::All).unwrap();
    assert!(!request.params().layers.contains_key("frosted"));
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": ["wide", "calm"], "targets": { "idle": ["top"] } })
    );
    saved(
        &mut model,
        json!({
            "status": "saved", "restart_required": false, "issues": [],
            "composition": { "base": "daylight", "layers": ["wide", "calm"],
                             "targets": { "idle": ["top"] }, "changed": true }
        }),
    );
    assert!(model.library().unwrap().theme("frosted").is_some());
    assert!(model.library().unwrap().shipped_removed.layers.is_empty());
    assert!(line(&model).is_some_and(|line| !line.listed));
    assert_eq!(rows(&model), ["wide", "calm", "idle"]);
    // Its switch adds it back, and it applies everywhere: its targets left with it.
    assert!(model.switch_layer("frosted", true));
    assert_eq!(rows(&model), ["wide", "calm", "idle", "frosted"]);
    assert_eq!(model.layer_reach("frosted"), "Everywhere");
}

#[test]
fn removing_a_layer_gloof_ships_from_the_composition_deletes_nothing_either() {
    let mut model = model();
    assert!(model.remove_from_composition("wide"));
    assert!(!model.layer_lost_when_removed("wide"));
    let request = model.build_save(SaveScope::All).unwrap();
    assert!(!request.params().layers.contains_key("wide"));
    assert!(model.library().unwrap().shipped_removed.layers.is_empty());
}

#[test]
fn only_a_started_layer_that_holds_settings_is_lost_when_removed() {
    let mut model = model();
    assert!(!model.layer_lost_when_removed("frosted"));
    let id = model.start_new_layer();
    assert!(!model.layer_lost_when_removed(&id));
    write(&mut model, &id, "0.4");
    assert!(model.layer_lost_when_removed(&id));
    assert!(model.remove_from_composition(&id));
    assert!(model.layers().values(&id).is_none());
    assert!(!rows(&model).contains(&id));
}

/// A layer created here is nothing without a value. Unchecking its last value unchecks the
/// layer and the list of layers that names it; checking a value again checks them again.
#[test]
fn unchecking_the_last_value_of_a_created_layer_unchecks_the_layer() {
    use loof_settings_model::recap::Kept;
    let mut model = model();
    let id = model.start_new_layer();
    write(&mut model, &id, "0.4");
    let recap = model.recap();
    let created = RecapId::Layer(id.clone());
    let value = recap
        .items
        .iter()
        .find(|item| matches!(&item.id, RecapId::LayerValue { layer, .. } if *layer == id))
        .expect("the value of the new layer")
        .id
        .clone();
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &value, false);
    assert!(
        !kept.contains(&created),
        "the layer goes with its last value"
    );
    assert!(
        !kept.contains(&RecapId::Layers),
        "and the list that names it"
    );
    kept.set(&recap, &value, true);
    assert!(kept.contains(&created));
    assert!(kept.contains(&RecapId::Layers));
}
