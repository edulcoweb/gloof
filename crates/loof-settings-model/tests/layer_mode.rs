//! The mode belongs to the object: where a page of Carve writes, the layer of the
//! object, the generic, and everything that follows a layer to the one Save, the preview, Undo and the
//! recap. On the real registry, with no window.

use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::layer_mode::{Host, ObjectLayer};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::Zone;
use loof_settings_model::save::{SaveBlocker, SaveOutcome, SaveScope};
use loof_settings_model::theme_editor::look::{
    Chips, GestureLog, PartChip, Place, SAME_EVERYWHERE, feeds,
};
use loof_settings_model::{RecapId, SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: ObjectKind = ObjectKind::Dock;
const BAR: ObjectKind = ObjectKind::StatusBar;

const INDICATORS: &str = "dock.modules.applications.indicators";
const OPEN_WINDOW: &str = "dock.modules.applications.indicators.open-window";
const OPEN_COLOR: &str = "dock.modules.applications.indicators.open-window.color";
const OPACITY: &str = "dock.background.grain.opacity";
const TRAY_SIZE: &str = "dock.modules.tray.size";

fn config() -> Value {
    json!({
        "surface": [
            { "type": "dock", "name": "dock-right", "edge": "right", "start": [],
              "center": [{ "type": "applications" }, { "type": "systray" }], "end": [] },
            { "type": "dock", "name": "dock-bottom", "edge": "bottom", "start": [],
              "center": ["applications", "systray"], "end": [] },
            { "type": "bar", "name": "top", "edge": "top", "start": [], "center": [],
              "end": [{ "type": "applications" }, "cpu"] }
        ]
    })
}

/// A library with the base `Daylight`, a layer `Frosted` aimed at `dock-right` and one aimed at every
/// Dock (`Wide`), active or not.
fn library(frosted_active: bool, wide_active: bool) -> Value {
    let mut layers = Vec::new();
    let mut targets = serde_json::Map::new();
    if wide_active {
        layers.push("wide");
        targets.insert("wide".into(), json!(["type:dock"]));
    }
    if frosted_active {
        layers.push("frosted");
        targets.insert("frosted".into(), json!(["dock-right"]));
    }
    json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "daylight",
            "active_layers": layers,
            "layer_targets": targets,
            "themes": [
                { "id": "daylight", "name": "Daylight", "kind": "base", "values": {} },
                { "id": "frosted", "name": "Frosted", "kind": "layer", "revision": "rev-f",
                  "values": { OPACITY: "0.5" } },
                { "id": "wide", "name": "Wide", "kind": "layer", "revision": "rev-w",
                  "provenance": { "source": "bundled" },
                  "values": { "dock.items.icon-size": "48px", "dock.items.gap": "10px" } }
            ],
            "stack": [],
            "composed_values": {}
        }
    })
}

fn model_with(appearance: Value) -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: config(),
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document("daylight").expect("the document");
    model
}

fn model() -> SettingsModel {
    model_with(library(false, false))
}

fn dock_right() -> Host {
    Host::new(DOCK, "dock-right")
}

/// The page of a Dock, for this Dock only: what a designation on the desktop opens.
fn dock(name: &str) -> Selection {
    Selection::new(Object::instance(DOCK, name)).designated()
}

fn applications_in(instance: &str) -> Selection {
    Selection::new(Object::module(
        DOCK,
        instance,
        Zone::Center,
        0,
        "applications",
    ))
    .designated()
}

fn mode_of(model: &SettingsModel, selection: &Selection) -> Option<String> {
    model.layer_mode(selection).map(|mode| mode.id)
}

// ---------------------------------------------------------------------------------------------
// The mode follows the object
// ---------------------------------------------------------------------------------------------

#[test]
fn the_journey_from_the_dock_to_a_part_and_back_never_changes_the_mode() {
    let mut model = model();
    let id = model.start_layer(&dock_right());
    let mut at = dock("dock-right");
    assert_eq!(mode_of(&model, &at), Some(id.clone()));
    // Dock › Applications › Indicators › Open window, then up, step by step.
    at.select_object(applications_in("dock-right").object().clone());
    assert_eq!(mode_of(&model, &at), Some(id.clone()), "the module");
    assert!(at.descend_part(INDICATORS));
    assert_eq!(mode_of(&model, &at), Some(id.clone()), "a part");
    assert!(at.descend_part(OPEN_WINDOW));
    assert_eq!(mode_of(&model, &at), Some(id.clone()), "a sub-part");
    while at.up() {
        if !matches!(at.object(), Object::Root | Object::Modules) {
            assert_eq!(mode_of(&model, &at), Some(id.clone()), "{at:?}");
        }
    }
    // The generic is what the objects that name no instance are, whatever the layers.
    for generic in [
        Selection::new(Object::Type { kind: DOCK }),
        Selection::new(Object::module_type("applications")),
        Selection::new(Object::AllModules),
        Selection::new(Object::Popups),
        Selection::root(),
    ] {
        assert_eq!(mode_of(&model, &generic), None, "{generic:?}");
    }
    // For all the Docks, the page writes no layer: the scope is the page's, not the face's.
    let all = Selection::new(Object::instance(DOCK, "dock-right"));
    assert_eq!(mode_of(&model, &all), None);
    // The other Dock has none.
    assert_eq!(mode_of(&model, &dock("dock-bottom")), None);
}

#[test]
fn an_object_that_has_its_layer_opens_in_it() {
    let model = model_with(library(true, false));
    // By the Dock, by its module, by a part: what Pick and `Go to…` select.
    let mut part = applications_in("dock-right");
    part.descend_part(OPEN_WINDOW);
    for selection in [dock("dock-right"), applications_in("dock-right"), part] {
        assert_eq!(mode_of(&model, &selection).as_deref(), Some("frosted"));
        assert_eq!(
            model.look_page_doc(&selection),
            DocKey::Layer("frosted".into())
        );
    }
    // The band names it, with the Theme under it and the targets.
    let Some(ObjectLayer::Writing {
        layer,
        theme,
        parent,
    }) = model.object_layer_view(&dock("dock-right"))
    else {
        panic!("the object writes its layer")
    };
    assert_eq!(
        (layer.name.as_str(), theme.as_str()),
        ("Frosted", "Daylight")
    );
    assert_eq!(
        (layer.targets.as_str(), parent.as_str()),
        ("dock-right", "All docks")
    );
    // `Every Applications`, from the list of the modules, is the generic.
    assert_eq!(
        mode_of(&model, &Selection::new(Object::module_type("applications"))),
        None
    );
    // The other Dock is free: `Only dock-bottom…` is offered.
    assert!(matches!(
        model.object_layer_view(&dock("dock-bottom")),
        Some(ObjectLayer::Free { .. })
    ));
}

#[test]
fn an_add_on_aimed_at_a_type_is_never_what_the_page_of_an_object_writes() {
    let model = model_with(library(false, true));
    for name in ["dock-right", "dock-bottom"] {
        assert_eq!(mode_of(&model, &dock(name)), None, "{name}");
        assert_eq!(mode_of(&model, &applications_in(name)), None, "{name}");
        // The first value written for the Dock alone starts its own appearance.
        assert!(model.needs_own_layer(&dock(name)), "{name}");
    }
    assert_eq!(
        mode_of(&model, &Selection::new(Object::instance(BAR, "top"))),
        None
    );
}
#[test]
fn all_the_docks_write_the_theme_and_the_object_keeps_its_layer_for_this_one_only() {
    let mut model = model_with(library(true, false));
    // The page opened from the column writes for all the Docks (« parent first »): the Theme,
    // for the object, its modules and their parts.
    let all = |selection: Selection| selection.with_scope(loof_settings_model::options::Scope::All);
    let mut part = all(applications_in("dock-right"));
    part.descend_part(INDICATORS);
    for selection in [
        all(dock("dock-right")),
        all(applications_in("dock-right")),
        part.clone(),
    ] {
        assert_eq!(mode_of(&model, &selection), None, "{selection:?}");
        assert_eq!(model.look_page_doc(&selection), DocKey::Theme);
        assert!(!model.needs_own_layer(&selection));
    }
    // The layer is kept, and the page knows it.
    let Some(ObjectLayer::Keeps {
        layer,
        instance,
        parent,
    }) = model.object_layer_view(&all(dock("dock-right")))
    else {
        panic!("the object keeps its layer")
    };
    assert_eq!(
        (layer.name.as_str(), instance.as_str(), parent.as_str()),
        ("Frosted", "dock-right", "All docks")
    );
    // A write goes to the Theme, not to the layer.
    let at = all(dock("dock-right"));
    model
        .write_look(&model.look_doc(&at, OPACITY), OPACITY, "0.9")
        .expect("written");
    assert!(model.theme().is_dirty());
    assert_eq!(model.layer_values("frosted")[OPACITY], "0.5");
    // `This dock only` writes the layer again, the module and its parts with it.
    let mut part = applications_in("dock-right");
    part.descend_part(INDICATORS);
    assert_eq!(mode_of(&model, &part).as_deref(), Some("frosted"));
    assert_eq!(
        model.look_page_doc(&dock("dock-right")),
        DocKey::Layer("frosted".into())
    );
}

#[test]
fn an_object_with_an_add_on_and_its_own_appearance_writes_its_own() {
    let mut model = model_with(library(true, true));
    // `wide` (every Dock) and `frosted` (dock-right alone): the page writes `frosted`, whatever the
    // order; `dock-bottom` has no appearance of its own.
    assert_eq!(
        mode_of(&model, &dock("dock-right")).as_deref(),
        Some("frosted")
    );
    assert_eq!(mode_of(&model, &dock("dock-bottom")), None);
    let from = model
        .composition()
        .layer_slots()
        .iter()
        .position(|slot| slot.id == "wide")
        .unwrap();
    model.composition_mut().move_slot(from, 1);
    assert_eq!(
        mode_of(&model, &dock("dock-right")).as_deref(),
        Some("frosted")
    );
}
// ---------------------------------------------------------------------------------------------
// Start a layer
// ---------------------------------------------------------------------------------------------

#[test]
fn a_started_layer_is_named_after_the_object_with_a_suffix_when_the_name_is_taken() {
    let mut model = model();
    let first = model.start_layer(&dock_right());
    assert_eq!(model.layer_name(&first), "dock-right");
    // Active, last in the order, aimed at the object alone.
    assert_eq!(model.active_layers().last(), Some(&first));
    assert_eq!(
        model.layer_targets(&first),
        Some(vec!["dock-right".to_owned()])
    );
    // A second layer for the same name gets a suffix, and an identifier of its own.
    let second = model.start_layer(&dock_right());
    assert_eq!(model.layer_name(&second), "dock-right 2");
    assert_ne!(first, second);
    // A name the library has too.
    let frosted = model.start_layer(&Host::new(DOCK, "Frosted"));
    assert_eq!(model.layer_name(&frosted), "Frosted 2");
}

#[test]
fn a_started_layer_with_no_value_is_harmless_in_the_draft() {
    let mut model = model();
    let id = model.start_layer(&dock_right());
    // Nothing to save, nothing to preview, nothing in the recap, nothing to confirm on close.
    assert!(!model.has_pending_changes());
    assert!(model.pending_changes().is_empty());
    assert!(model.theme_preview_params().is_none());
    assert_eq!(
        model.save_blockers(SaveScope::All),
        vec![SaveBlocker::NothingToSave]
    );
    let recap = model.recap();
    assert!(
        recap
            .items
            .iter()
            .all(|item| !matches!(item.id, RecapId::Layer(_) | RecapId::LayerValue { .. })),
        "{recap:?}"
    );
    // The composition does not move either: the layer is not in it until it holds a setting.
    assert!(!model.composition().is_dirty());
    // The page already reads it as the layer: its rows are the Dock's, the Theme under it.
    let view = model.funnel(&dock("dock-right"));
    assert!(!view.rows.is_empty());
    assert!(
        view.rows.iter().all(|row| row.inherited
            || row.mark == loof_settings_model::theme_editor::look::RowMark::None)
    );
    // A write makes it a change, and the request creates it under its identifier.
    model
        .write_look(&DocKey::Layer(id.clone()), OPACITY, "0.4")
        .expect("written");
    assert!(model.has_pending_changes());
    let request = model.build_save(SaveScope::All).expect("a request");
    let sent = &request.params().layers[&id];
    assert_eq!(sent.name.as_deref(), Some("dock-right"));
    assert_eq!(sent.targets, ["dock-right"]);
    assert_eq!(sent.expected_revision, None);
    assert_eq!(sent.values[OPACITY], "0.4");
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": [id.clone()], "targets": { id.clone(): ["dock-right"] } }),
        "the composition gives it its place, and the targets"
    );
    // The recap names it.
    let recap = model.recap();
    let item = recap
        .items
        .iter()
        .find(|item| item.id == RecapId::Layer(id.clone()))
        .expect("the layer is in the recap");
    assert_eq!(item.group, "dock-right's own look");
    // Discard takes it away with its value.
    model.discard_all();
    assert!(model.layers().values(&id).is_none());
    assert!(model.active_layers().iter().all(|own| own != &id));
    assert_eq!(mode_of(&model, &dock("dock-right")), None);
}

#[test]
fn the_save_of_a_started_layer_puts_it_in_the_library_and_the_composition() {
    let mut model = model();
    let id = model.start_layer(&dock_right());
    model
        .write_look(&DocKey::Layer(id.clone()), OPACITY, "0.4")
        .expect("written");
    let request = model.build_save(SaveScope::All).unwrap();
    let outcome = model
        .apply_save_response(
            &request,
            &json!({
                "status": "saved", "restart_required": false, "issues": [],
                "layers": { id.clone(): { "revision": "r1", "name": "dock-right",
                                          "values": { OPACITY: "0.4" } } },
                "composition": { "base": "daylight", "layers": [id.clone()],
                                 "targets": { id.clone(): ["dock-right"] }, "changed": true }
            }),
        )
        .unwrap();
    assert!(matches!(outcome, SaveOutcome::Saved(_)));
    assert!(
        !model.has_pending_changes(),
        "{:?}",
        model.pending_changes()
    );
    // The library holds the layer, and the mode is the same layer as before the Save.
    let library = model.library().unwrap();
    assert_eq!(library.theme(&id).unwrap().values[OPACITY], "0.4");
    assert_eq!(library.active_layers, std::slice::from_ref(&id));
    assert_eq!(mode_of(&model, &dock("dock-right")), Some(id.clone()));
    // The next write sends the revision the answer gave.
    model
        .write_look(&DocKey::Layer(id.clone()), OPACITY, "0.7")
        .unwrap();
    let again = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        again.params().layers[&id].expected_revision.as_deref(),
        Some("r1")
    );
    assert_eq!(again.params().layers[&id].name, None, "not renamed");
}

#[test]
fn a_write_in_a_layer_undoes_to_the_layer_and_never_touches_the_theme() {
    let mut model = model_with(library(true, false));
    let layer = DocKey::Layer("frosted".into());
    let place = Place {
        object: dock("dock-right").object().clone(),
        reach: Default::default(),
    };
    let mut log = GestureLog::new();
    let before = model.layer_values("frosted").get(OPACITY).cloned();
    log.begin_in(&layer, &place, OPACITY, before.as_deref());
    model.write_look(&layer, OPACITY, "0.9").unwrap();
    log.finish();
    assert_eq!(model.layer_values("frosted")[OPACITY], "0.9");
    let undo = log.undo().expect("a step");
    assert_eq!(undo.docs(), vec![layer.clone()]);
    let back = undo.applied_to(&layer, model.look_draft(&layer));
    model.set_look_draft(&layer, back);
    assert_eq!(model.layer_values("frosted")[OPACITY], "0.5");
    assert!(!model.has_pending_changes(), "back to the saved layer");
    assert!(!model.theme().is_dirty());
}

#[test]
fn a_layer_can_be_renamed_retargeted_and_removed_and_a_shipped_one_keeps_its_name_but_goes() {
    let mut model = model_with(library(true, true));
    // Rename: another layer's name is refused, the layer's own is not.
    assert!(model.rename_layer("frosted", "Wide").is_err());
    assert!(model.rename_layer("frosted", "frosted").is_ok());
    assert!(model.rename_layer("frosted", "Icy").is_ok());
    assert_eq!(model.layer_name("frosted"), "Icy");
    assert!(model.layers().is_id_dirty("frosted"));
    let sent = model.build_save(SaveScope::All).unwrap();
    assert_eq!(sent.params().layers["frosted"].name.as_deref(), Some("Icy"));
    // Shipped: no rename.
    assert!(model.rename_layer("wide", "Mine").is_err());
    // Applies to: checking a Dock adds it; unchecking the last target turns the layer off and the
    // object leaves the mode.
    model.toggle_layer_target("frosted", "dock-bottom");
    assert_eq!(
        model.layer_targets("frosted"),
        Some(vec!["dock-bottom".to_owned(), "dock-right".to_owned()])
    );
    model.toggle_layer_target("frosted", "dock-bottom");
    model.toggle_layer_target("frosted", "dock-right");
    assert!(!model.active_layers().iter().any(|id| id == "frosted"));
    // `Wide`, the layer of every Dock, is never what the page writes.
    assert_eq!(mode_of(&model, &dock("dock-right")), None);
    // The choices the sheet offers: the shortcuts, then the instances, the Docks first.
    let choices = model.layer_target_choices("frosted");
    assert!(!choices.everywhere);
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
            .map(|instance| instance.name.as_str())
            .collect::<Vec<_>>(),
        ["dock-right", "dock-bottom", "top"]
    );
    // Remove: the layer goes away at the next Save, with its place in the composition.
    assert!(model.remove_layer("frosted"));
    assert!(!model.layer_exists("frosted"));
    let request = model.build_save(SaveScope::All).unwrap();
    assert!(request.params().layers["frosted"].values.is_empty());
    assert_eq!(
        request.params().layers["frosted"]
            .expected_revision
            .as_deref(),
        Some("rev-f")
    );
    // A started layer just disappears.
    let id = model.start_layer(&Host::new(BAR, "top"));
    assert!(model.remove_layer(&id));
    assert!(model.layers().values(&id).is_none());
}

#[test]
fn an_add_on_put_on_an_object_from_layers_is_its_own_appearance_only_when_it_is_its_alone() {
    let mut model = model();
    // `Frosted`, the user's, put on `dock-right` alone from `All settings › Layers`: the page of the
    // Dock writes it.
    model.attach_layer("frosted", &dock_right());
    assert_eq!(
        mode_of(&model, &dock("dock-right")).as_deref(),
        Some("frosted")
    );
    assert!(
        model.composition().is_dirty(),
        "a change of composition, in the same Save"
    );
    // `Wide`, a layer gloof ships, put on `dock-bottom`: never written from the page of the Dock,
    // which starts an appearance of its own at its first write instead.
    model.attach_layer("wide", &Host::new(DOCK, "dock-bottom"));
    assert_eq!(mode_of(&model, &dock("dock-bottom")), None);
    assert!(model.needs_own_layer(&dock("dock-bottom")));
}
// ---------------------------------------------------------------------------------------------
// What an object can read
// ---------------------------------------------------------------------------------------------

fn parts(model: &SettingsModel, selection: &Selection) -> Vec<PartChip> {
    match model.funnel(selection).chips {
        Chips::Parts { parts, .. } => parts,
        Chips::None => Vec::new(),
        other => panic!("not Parts: {other:?}"),
    }
}

fn part_nodes(model: &SettingsModel, selection: &Selection) -> Vec<String> {
    parts(model, selection)
        .into_iter()
        .map(|part| part.node)
        .collect()
}

fn placed(kind: ObjectKind, name: &str, index: usize, module_type: &str) -> Selection {
    Selection::new(Object::module(kind, name, Zone::Center, index, module_type)).designated()
}

/// The page of a placed module lists what its object reads, and nothing else: the same parts before
/// and after the object has an appearance of its own, so that a first change never closes a part.
#[test]
fn a_placed_module_lists_the_parts_its_object_reads_with_a_layer_or_without() {
    let mut model = model();
    let registry = model.registry().clone();
    let dock_feeds = feeds(&registry, DOCK);
    let bar_feeds = feeds(&registry, BAR);
    assert!(dock_feeds.contains("dock.background.grain.opacity"));
    assert!(!dock_feeds.contains("bar.background.grain.opacity"));
    assert!(bar_feeds.contains("bar.background.grain.opacity"));

    let pages = [
        applications_in("dock-right"),
        placed(DOCK, "dock-right", 1, "systray"),
        placed(DOCK, "dock-right", 1, "datetime"),
        placed(DOCK, "dock-right", 1, "cpu"),
    ];
    let before: Vec<Vec<String>> = pages.iter().map(|page| part_nodes(&model, page)).collect();
    // The marks of the Dock and its window list open; the size in a Bar and the chip are a Bar's.
    for node in [INDICATORS, "modules.applications.previews"] {
        assert!(before[0].iter().any(|own| own == node), "{:?}", before[0]);
    }
    assert!(before[1].iter().any(|own| own == "dock.modules.tray"));
    assert_eq!(before[2], ["modules.datetime.flyout"]);
    assert!(before[3].is_empty(), "{:?}", before[3]);
    for node in before.iter().flatten() {
        assert!(
            !node.ends_with(".chip") && !node.starts_with("bar."),
            "{node}"
        );
    }
    // A module whose only part is its chip has no chip to be the page of in a Dock.
    let chip_row = |model: &SettingsModel, page: &Selection| {
        let rows = model.funnel(page).rows;
        rows.iter().any(|row| row.row.id.contains(".chip."))
    };
    assert!(pages.iter().all(|page| !chip_row(&model, page)));

    let layer = model.start_layer(&dock_right());
    let after: Vec<Vec<String>> = pages.iter().map(|page| part_nodes(&model, page)).collect();
    assert_eq!(before, after);
    // Nor when the layer holds a value the Dock never reads, written before the page left it out.
    let chip = "modules.datetime.chip.enabled";
    model
        .write_look(&DocKey::Layer(layer), chip, "true")
        .expect("written");
    assert_eq!(part_nodes(&model, &pages[2]), before[2]);
    assert!(!chip_row(&model, &pages[2]));

    // In a Bar, the chip is there and the Dock's parts are not.
    let in_bar = part_nodes(&model, &placed(BAR, "top", 0, "applications"));
    assert!(in_bar.iter().any(|own| own == "modules.applications.chip"));
    assert!(!in_bar.iter().any(|own| own.starts_with("dock.")));
    assert!(chip_row(&model, &placed(BAR, "top", 1, "cpu")));

    // The Tray writes its size in the layer, at the key the Dock reads.
    assert_eq!(
        model.look_page_doc(&pages[1]),
        DocKey::Layer(model.object_layer(&dock_right()).unwrap())
    );
    let _ = (OPEN_COLOR, TRAY_SIZE);
}

/// A Flyout is a popup, which no layer of a Dock reaches: from the page of a Dock that writes for
/// itself, its part still opens, says that it is the same everywhere, and writes the Theme.
#[test]
fn the_flyout_of_a_placed_module_stays_open_and_writes_the_theme() {
    const RADIUS: &str = "modules.datetime.flyout.tab.radius";
    let mut model = model();
    let page = placed(DOCK, "dock-right", 1, "datetime");
    let layer = model.start_layer(&dock_right());
    let flyout = parts(&model, &page).remove(0);
    assert_eq!(flyout.writes, Some(SAME_EVERYWHERE));
    let value = |model: &SettingsModel| {
        let rows = model.funnel(&flyout.target).rows;
        let row = rows.into_iter().find(|row| row.row.id == RADIUS);
        row.expect("the radius of a tab").row.value
    };
    let doc = model.look_doc(&page, RADIUS);
    assert_eq!(doc, DocKey::Theme);
    assert!(!model.look_input_at(&page).writes_layer(RADIUS));
    model.write_look(&doc, RADIUS, "7px").expect("written");
    assert_eq!(value(&model), "7px");
    assert!(model.layer_values(&layer).is_empty());
    // On the page of the type it is an ordinary part.
    let of_type = parts(&model, &Selection::new(Object::module_type("datetime")));
    assert!(of_type.iter().all(|part| part.writes.is_none()));
}

// ---------------------------------------------------------------------------------------------
// The generic and what the Docks wrote of their own
// ---------------------------------------------------------------------------------------------

#[test]
fn a_generic_line_that_a_dock_key_covers_says_so_and_follow_removes_that_key() {
    let mut model = model();
    let (root, variation) = ("modules.separator.width", "dock.modules.separator.width");
    let every = Selection::new(Object::module_type("separator"));
    let row = |model: &SettingsModel| {
        model
            .funnel(&every)
            .rows
            .iter()
            .find(|row| row.id == root)
            .map(|row| row.row.clone())
            .expect("the width is on the Separator's list")
    };
    assert_eq!(row(&model).overridden_text(), None, "nothing is covered");
    // The Docks wrote their own value in the Theme: the line says it, and offers Follow.
    model.write_look(&DocKey::Theme, variation, "9px").unwrap();
    let covered = row(&model);
    assert_eq!(
        covered.overridden_text().as_deref(),
        Some("Docks keep their own value")
    );
    assert_eq!(covered.follow_keys(), [variation.to_owned()]);
    // Following removes the key, and nothing else.
    let mut theme = model.look_draft(&DocKey::Theme).clone();
    for key in covered.follow_keys() {
        theme.remove(&key);
    }
    model.set_look_draft(&DocKey::Theme, theme);
    assert_eq!(row(&model).overridden_text(), None);
    assert!(!model.theme().is_dirty());
}

// ---------------------------------------------------------------------------------------------
// The recap of an object's own appearance
// ---------------------------------------------------------------------------------------------

/// Unchecks each value of the own appearance in turn: the others stay checked, and checking it
/// again brings back exactly what was there.
fn assert_each_value_of_the_recap_toggles_alone(model: &SettingsModel, layer: &str, keys: &[&str]) {
    use loof_settings_model::recap::Kept;
    let recap = model.recap();
    let value = |key: &str| RecapId::LayerValue {
        layer: layer.to_owned(),
        key: key.to_owned(),
    };
    for key in keys {
        assert!(recap.item(&value(key)).is_some(), "{key}: {recap:#?}");
    }
    for key in keys {
        let mut kept = Kept::all(&recap);
        kept.set(&recap, &value(key), false);
        assert!(!kept.contains(&value(key)), "{key} is unchecked");
        for other in keys.iter().filter(|other| *other != key) {
            assert!(
                kept.contains(&value(other)),
                "unchecking {key} left {other} checked: {:?}",
                kept.iter().collect::<Vec<_>>()
            );
        }
        assert_eq!(recap.left_out(&kept), 1, "{key}");
        kept.set(&recap, &value(key), true);
        assert_eq!(kept, Kept::all(&recap), "{key} checked again");
        // The click on the line of a value goes through `toggle` too.
        assert!(!kept.toggle(&recap, &value(key)));
        assert_eq!(recap.left_out(&kept), 1, "{key} toggled");
        assert!(kept.toggle(&recap, &value(key)));
        assert_eq!(kept, Kept::all(&recap), "{key} toggled back");
    }
}

#[test]
fn the_recap_of_a_started_own_appearance_unchecks_one_value_at_a_time() {
    let mut model = model();
    let id = model.start_layer(&dock_right());
    let keys = [OPACITY, "dock.items.gap", "dock.items.icon-size"];
    for (key, value) in keys.iter().zip(["0.4", "12px", "40px"]) {
        model
            .write_look(&DocKey::Layer(id.clone()), key, value)
            .expect("written");
    }
    assert_each_value_of_the_recap_toggles_alone(&model, &id, &keys);
    // The sheet draws one line: the start of the layer is the parent of its values,
    // which hang under it. Its box holds the layer and each value, once.
    let recap = model.recap();
    let group = recap
        .item(&RecapId::Layer(id.clone()))
        .unwrap()
        .group
        .clone();
    let rows = recap.rows(&group);
    let [loof_settings_model::Row::Cluster(cluster)] = rows.as_slice() else {
        panic!("{rows:#?}")
    };
    let layer = cluster.parent.expect("the layer is the parent");
    assert_eq!(layer.id, RecapId::Layer(id.clone()));
    assert_eq!(cluster.sentence(), layer.sentence);
    let kept = loof_settings_model::Kept::all(&recap);
    assert_eq!(cluster.count_for(&kept), "3 values");
    let ids = cluster.ids();
    assert_eq!(ids.len(), keys.len() + 1);
    assert_eq!(
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        keys.len() + 1,
        "{ids:?}"
    );
    // Unchecking the start of the layer, or the box of the cluster, unchecks every value: what
    // the sheet does when the cluster is folded and only these two lines show.
    let mut kept = loof_settings_model::Kept::all(&recap);
    kept.set(&recap, &RecapId::Layer(id.clone()), false);
    assert!(ids.iter().all(|value| !kept.contains(value)));
    let mut kept = loof_settings_model::Kept::all(&recap);
    kept.set_all(&recap, &ids, false);
    assert!(!kept.contains(&RecapId::Layer(id.clone())));
}

#[test]
fn the_recap_of_an_existing_own_appearance_unchecks_one_value_at_a_time() {
    let mut model = model_with(library(true, false));
    let keys = [OPACITY, "dock.items.gap", "dock.items.icon-size"];
    for (key, value) in keys.iter().zip(["0.9", "12px", "40px"]) {
        model
            .write_look(&DocKey::Layer("frosted".into()), key, value)
            .expect("written");
    }
    assert_each_value_of_the_recap_toggles_alone(&model, "frosted", &keys);
}

#[test]
fn unchecking_the_start_of_an_own_look_leaves_the_other_changes_of_the_sheet() {
    let mut model = model();
    model.write_option(
        &loof_settings_model::options::Target::Instance(DOCK, "dock-right".into()),
        "thickness",
        Some(json!(80)),
    );
    let id = model.start_layer(&dock_right());
    for (key, value) in [OPACITY, "dock.items.gap"].iter().zip(["0.4", "12px"]) {
        model
            .write_look(&DocKey::Layer(id.clone()), key, value)
            .expect("written");
    }
    let recap = model.recap();
    // The list of the layers only records the own look started here: the sheet does not show it,
    // nor count it. It still goes with the layer it requires.
    let layers = recap
        .item(&RecapId::Layers)
        .expect("the list of the layers");
    assert!(layers.hidden);
    assert!(
        recap
            .groups()
            .iter()
            .all(|(_, items)| items.iter().all(|item| item.id != RecapId::Layers))
    );
    let mut kept = loof_settings_model::Kept::all(&recap);
    assert_eq!(recap.kept_count(&kept), recap.items.len() - 1);
    kept.set(&recap, &RecapId::Layer(id.clone()), false);
    assert_eq!(recap.left_out(&kept), 3, "the layer and its two values");
    let left: Vec<String> = recap
        .items
        .iter()
        .filter(|item| kept.contains(&item.id))
        .map(|item| item.sentence.clone())
        .collect();
    let gone: Vec<String> = recap
        .items
        .iter()
        .filter(|item| !kept.contains(&item.id))
        .map(|item| format!("{} [{}]", item.sentence, item.group))
        .collect();
    // The layer, its values, and the list of the layers that names it; the Dock's own row stays.
    assert_eq!(left.len(), 1, "left {left:?}, gone {gone:?}");
    assert!(
        left[0].contains("thickness") || left[0].contains("Thickness"),
        "{left:?}"
    );
    assert_eq!(gone.len(), 4, "{gone:?}");
}

#[test]
fn leaving_one_started_own_look_out_still_lists_the_other() {
    let mut model = model();
    let right = model.start_layer(&dock_right());
    let bottom = model.start_layer(&Host::new(DOCK, "dock-bottom"));
    for id in [&right, &bottom] {
        model
            .write_look(&DocKey::Layer(id.clone()), OPACITY, "0.4")
            .expect("written");
    }
    let recap = model.recap();
    assert!(recap.item(&RecapId::Layers).expect("the list").hidden);
    let mut kept = loof_settings_model::Kept::all(&recap);
    kept.set(&recap, &RecapId::Layer(right.clone()), false);
    assert!(kept.contains(&RecapId::Layer(bottom.clone())));
    let request = model
        .build_save_with(
            SaveScope::All,
            &loof_settings_model::recap::SaveView::kept(&kept),
        )
        .expect("the other own look is saved");
    let sent = format!("{:?}", request.params());
    // The own look kept is created and listed; the one left out is named nowhere.
    assert!(sent.matches(bottom.as_str()).count() >= 2, "{sent}");
    assert_eq!(sent.matches(right.as_str()).count(), 0, "{sent}");
}

#[test]
fn a_change_of_the_sheet_tells_its_value_apart_and_where_it_is_edited() {
    let mut model = model();
    model.write_option(
        &loof_settings_model::options::Target::Instance(DOCK, "dock-right".into()),
        "thickness",
        Some(json!(80)),
    );
    let id = model.start_layer(&dock_right());
    model
        .write_look(&DocKey::Layer(id.clone()), OPACITY, "0.4")
        .expect("written");
    let recap = model.recap();
    // A row of the configuration: its value is a value to press, as one of the appearance.
    let thickness = recap
        .items
        .iter()
        .find(|item| matches!(&item.id, RecapId::Config(path) if path.ends_with(".thickness")))
        .expect("the thickness");
    let value = thickness.value.as_ref().expect("its value apart");
    assert!(value.after.starts_with("80"), "{value:?}");
    assert_eq!(thickness.cluster, None);
    let (selection, appearance, key) = model
        .recap_destination(&thickness.id)
        .expect("the page of the Dock");
    assert_eq!(selection, dock("dock-right"));
    assert!(!appearance);
    assert_eq!(key, "thickness");
    // A value of the own look of the Dock: the `Appearance` of its page.
    let (selection, appearance, key) = model
        .recap_destination(&RecapId::LayerValue {
            layer: id.clone(),
            key: OPACITY.into(),
        })
        .expect("the page of the Dock");
    assert_eq!(selection, dock("dock-right"));
    assert!(appearance);
    assert_eq!(key, OPACITY);
    // The start of the own look is no single setting.
    assert_eq!(model.recap_destination(&RecapId::Layer(id)), None);
}

#[test]
fn the_preview_of_the_sheet_of_save_shows_the_checked_changes_alone() {
    let mut model = model();
    model.write_option(
        &loof_settings_model::options::Target::Instance(DOCK, "dock-right".into()),
        "thickness",
        Some(json!(80)),
    );
    let id = model.start_layer(&dock_right());
    model
        .write_look(&DocKey::Layer(id.clone()), OPACITY, "0.4")
        .expect("written");
    let recap = model.recap();
    // Everything checked: the previews of the drafts.
    let mut kept = loof_settings_model::Kept::all(&recap);
    let (theme, _, config) = model.preview_params_kept(&kept);
    assert_eq!(config, model.config_preview_params());
    assert!(theme.is_some_and(|theme| theme.layers.contains_key(&id)));
    // The row of the Dock left out: no preview of the configuration, the own look still shown.
    let thickness = recap
        .items
        .iter()
        .find(|item| matches!(&item.id, RecapId::Config(_)))
        .expect("the thickness")
        .id
        .clone();
    kept.set(&recap, &thickness, false);
    let (theme, _, config) = model.preview_params_kept(&kept);
    assert_eq!(config, None);
    assert!(theme.is_some_and(|theme| theme.layers.contains_key(&id)));
    // The own look left out too: nothing is previewed.
    kept.set(&recap, &RecapId::Layer(id.clone()), false);
    let (theme, effects, config) = model.preview_params_kept(&kept);
    assert!(theme.is_none(), "{theme:?}");
    assert!(effects.is_none() && config.is_none());
    // The drafts are untouched: the sheet closed, everything is previewed again.
    assert!(model.config_preview_params().is_some());
}
