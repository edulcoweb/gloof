//! Icon treatment on the single ladder of an object and its modules: a part of
//! `Appearance` like any other, on the page of a Dock, of a Bar and of a module placed in one, with
//! the ordinary mark. On the real registry, with no window.

use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::inherit_mark::{InheritMark, MarkAct, MarkKind, Spot, row_keys};
use loof_settings_model::layer_mode::Host;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::Zone;
use loof_settings_model::theme_editor::look::{Chips, icon_treatment};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const BAR: ObjectKind = ObjectKind::StatusBar;
const DOCK: ObjectKind = ObjectKind::Dock;

const BAR_TINT: &str = "bar.app-icons.tint";
const TRAY_TINT: &str = "bar.modules.tray.icons.tint";

/// Applications in the Bar and the Dock, the Tray and Active window in the Bar.
fn config() -> Value {
    json!({
        "surface": [
            { "type": "bar", "name": "top", "edge": "top",
              "start": ["applications"], "center": ["active_window"], "end": ["systray"] },
            { "type": "bar", "name": "second", "edge": "bottom",
              "start": [], "center": [], "end": ["systray"] },
            { "type": "dock", "name": "main", "edge": "bottom", "start": [],
              "center": ["applications"], "end": [] },
            { "type": "dock", "name": "side", "edge": "left", "start": [],
              "center": ["applications"], "end": [] }
        ]
    })
}

fn model() -> SettingsModel {
    let appearance = json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "plain",
            "active_layers": [],
            "themes": [{ "id": "plain", "name": "Plain", "kind": "base", "values": {} }],
            "stack": [],
            "composed_values": {}
        }
    });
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
    model.open_document("plain").expect("the document");
    model
}

fn tray(designated: bool) -> Selection {
    let selection = Selection::new(Object::module(BAR, "top", Zone::End, 0, "systray"));
    if designated {
        selection.designated()
    } else {
        selection.with_scope(loof_settings_model::options::Scope::All)
    }
}

fn bar(designated: bool) -> Selection {
    let selection = Selection::new(Object::instance(BAR, "top"));
    if designated {
        selection.designated()
    } else {
        selection
    }
}

/// The selection of the part `node` of the page `selection`.
fn part_of(model: &SettingsModel, selection: &Selection, node: &str) -> Option<Selection> {
    match model.funnel(selection).chips {
        Chips::Parts { parts, .. } => parts
            .into_iter()
            .find(|part| part.node == node)
            .map(|part| part.target),
        _ => None,
    }
}

fn part_nodes(model: &SettingsModel, selection: &Selection) -> Vec<String> {
    match model.funnel(selection).chips {
        Chips::Parts { parts, .. } => parts.into_iter().map(|part| part.node).collect(),
        _ => Vec::new(),
    }
}

fn row_ids(model: &SettingsModel, selection: &Selection) -> Vec<String> {
    model
        .funnel(selection)
        .rows
        .iter()
        .map(|row| row.row.id.clone())
        .collect()
}

fn mark_of(model: &SettingsModel, selection: &Selection, id: &str) -> Option<InheritMark> {
    let view = model.funnel(selection);
    let row = view
        .rows
        .iter()
        .find(|row| row.row.id == id)
        .unwrap_or_else(|| panic!("the row {id}"));
    model.theme_mark(selection, &row.row, &row_keys(&row.row))
}

fn write(model: &mut SettingsModel, selection: &Selection, id: &str, raw: &str) {
    let doc = model.look_doc(selection, id);
    model.write_look(&doc, id, raw).expect("written");
}

#[test]
fn the_page_of_an_object_has_the_part_with_the_rows_of_its_treatment() {
    let model = model();
    for (kind, name, prefix) in [(BAR, "top", "bar"), (DOCK, "main", "dock")] {
        let page = Selection::new(Object::instance(kind, name));
        let node = format!("{prefix}.app-icons");
        assert!(part_nodes(&model, &page).contains(&node), "{node}");
        let part = part_of(&model, &page, &node).expect("the part");
        let ids = row_ids(&model, &part);
        for field in ["enabled", "tint-color", "tint", "saturation", "brightness"] {
            assert!(ids.contains(&format!("{node}.{field}")), "{field}: {ids:?}");
        }
    }
}

#[test]
fn the_page_of_a_placed_module_has_the_same_part_on_the_variation_of_its_object() {
    let mut model = model();
    write(&mut model, &bar(false), BAR_TINT, "45");
    let page = tray(false);
    assert!(part_nodes(&model, &page).contains(&"modules.tray.icons".to_owned()));
    let part = part_of(&model, &page, "modules.tray.icons").expect("the part");
    let view = model.funnel(&part);
    let row = view
        .rows
        .iter()
        .find(|row| row.row.id == TRAY_TINT)
        .expect("the row of the Tray on the variation of the Bar");
    // The module shows what the Bar gives it, and holds nothing.
    assert_eq!(row.row.value.trim(), "45");
    assert!(row.row.inherited);
    assert!(!model.theme().values().contains_key(TRAY_TINT));
    // Active window has no variation: its root is the key the Bar reads.
    let window = Selection::new(Object::module(BAR, "top", Zone::Center, 0, "active_window"));
    let part = part_of(&model, &window, "modules.active-window.icons").expect("the part");
    assert!(row_ids(&model, &part).contains(&"modules.active-window.icons.tint".to_owned()));
}

#[test]
fn the_page_of_a_module_type_has_no_icon_treatment() {
    let model = model();
    for module_type in ["applications", "systray", "active_window"] {
        let page = Selection::new(Object::module_type(module_type));
        let nodes = part_nodes(&model, &page);
        assert!(
            nodes
                .iter()
                .all(|node| !icon_treatment::is_treatment_part(node)),
            "{module_type}: {nodes:?}"
        );
    }
}

#[test]
fn a_row_of_the_tray_set_for_this_bar_goes_to_its_own_appearance_and_the_bar_wears_the_ring() {
    let mut model = model();
    let layer = model.start_layer(&Host::new(BAR, "top"));
    let here = tray(true);
    let part = part_of(&model, &here, "modules.tray.icons").expect("the part");
    write(&mut model, &part, TRAY_TINT, "80");
    assert_eq!(model.layer_values(&layer)[TRAY_TINT], "80");
    assert!(!model.theme().values().contains_key(TRAY_TINT));
    // The Tray's row wears the dot: it holds a value.
    let mark = mark_of(&model, &part, TRAY_TINT).expect("a mark");
    assert_eq!(mark.kind, MarkKind::Own);
    assert_eq!(mark.notes[0].actions[0].act, MarkAct::UseParent);
    // The page of this Bar, and of all the Bars: the row of the Bar's treatment wears the ring that
    // names the Tray.
    // At all the Bars the Tray's value in one Bar's own appearance is not surfaced: only the Theme's is.
    {
        let selection = bar(true);
        let part = part_of(&model, &selection, "bar.app-icons").expect("the part");
        let mark = mark_of(&model, &part, BAR_TINT).expect("a mark");
        assert_eq!(mark.kind, MarkKind::Kept, "{selection:?}");
        let note = &mark.notes[0];
        assert!(
            note.lead
                .starts_with("Tray has its own value for this setting"),
            "{note:?}"
        );
        assert!(note.text().contains("80"), "{note:?}");
        let labels: Vec<&str> = note.actions.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Make Tray use this value", "Open in Tray"]);
        assert!(matches!(
            &note.actions[1].act,
            MarkAct::OpenInModule(holder) if holder.at == Spot::Layer
        ));
    }
    // `Make Tray use this value` removes the Tray's value in that Bar, and the ring goes.
    let part = part_of(&model, &bar(true), "bar.app-icons").unwrap();
    let mark = mark_of(&model, &part, BAR_TINT).unwrap();
    let MarkAct::MakeUseModule(holder) = mark.notes[0].actions[0].act.clone() else {
        panic!("the module's holder");
    };
    assert!(model.theme_make_use_module(&holder));
    assert!(!model.layer_values(&layer).contains_key(TRAY_TINT));
    assert_eq!(mark_of(&model, &part, BAR_TINT), None);
}

#[test]
fn a_value_the_tray_keeps_for_all_the_bars_is_in_the_theme_and_the_bar_wears_the_ring() {
    let mut model = model();
    let at_all = tray(false);
    let part = part_of(&model, &at_all, "modules.tray.icons").expect("the part");
    write(&mut model, &part, TRAY_TINT, "60");
    assert_eq!(model.theme().values()[TRAY_TINT], "60");
    // The Tray: the dot, whose way back names the object.
    let mark = mark_of(&model, &part, TRAY_TINT).expect("a mark");
    assert_eq!(mark.kind, MarkKind::Own);
    assert_eq!(mark.notes[0].actions[0].label, "Use the value of the bar");
    // The Bar, at all the Bars and at this Bar: the ring naming the Tray.
    let part = part_of(&model, &bar(false), "bar.app-icons").unwrap();
    let mark = mark_of(&model, &part, BAR_TINT).expect("a mark");
    assert_eq!(mark.kind, MarkKind::Kept);
    let MarkAct::MakeUseModule(holder) = mark.notes[0].actions[0].act.clone() else {
        panic!("the module's holder");
    };
    assert_eq!(holder.at, Spot::Theme);
    assert_eq!(
        model
            .module_place_of(&holder)
            .map(|place| place.object().clone()),
        Some(tray(false).object().clone())
    );
    assert!(model.theme_make_use_module(&holder));
    assert!(!model.theme().values().contains_key(TRAY_TINT));
    assert_eq!(mark_of(&model, &part, BAR_TINT), None);
}

#[test]
fn a_row_set_on_the_bar_that_the_tray_also_keeps_wears_the_dot_alone_with_two_notes() {
    let mut model = model();
    let layer = model.start_layer(&Host::new(BAR, "top"));
    let here = bar(true);
    let part = part_of(&model, &here, "bar.app-icons").unwrap();
    write(&mut model, &part, BAR_TINT, "30");
    write(&mut model, &tray(true), TRAY_TINT, "80");
    assert!(model.layer_values(&layer).contains_key(TRAY_TINT));
    let mark = mark_of(&model, &part, BAR_TINT).expect("a mark");
    assert_eq!(mark.kind, MarkKind::Own);
    assert_eq!(mark.notes.len(), 2);
    assert_eq!(mark.notes[0].actions[0].act, MarkAct::UseParent);
    assert!(mark.notes[1].lead.starts_with("Tray has its own value"));
}

#[test]
fn a_tray_row_back_on_the_value_of_the_bar_names_the_bar_in_its_way_back() {
    let mut model = model();
    let layer = model.start_layer(&Host::new(BAR, "top"));
    write(&mut model, &bar(true), BAR_TINT, "30");
    let here = tray(true);
    let part = part_of(&model, &here, "modules.tray.icons").unwrap();
    write(&mut model, &part, TRAY_TINT, "80");
    let mark = mark_of(&model, &part, TRAY_TINT).expect("a mark");
    let name = mark.notes[0]
        .lead
        .strip_suffix(" has its own value for this setting.")
        .expect("the lead names the object");
    assert_eq!(
        mark.notes[0].actions[0].label,
        format!("Use the value of {name}")
    );
    assert!(mark.notes[0].rest.contains("30"), "{:?}", mark.notes[0]);
    // The way back removes the Tray's value: it follows the Bar's own again.
    model
        .reset_layer_value(Some(&layer), TRAY_TINT)
        .expect("removed");
    let view = model.funnel(&part);
    let row = view
        .rows
        .iter()
        .find(|row| row.row.id == TRAY_TINT)
        .unwrap();
    assert_eq!(row.row.value.trim(), "30");
    assert_eq!(mark_of(&model, &part, TRAY_TINT), None);
}

#[test]
fn none_of_the_removed_phrases_is_left_in_the_model() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let mut stack = vec![std::path::PathBuf::from(dir)];
    let removed = [
        "Use its own",
        "Follows Bar",
        "no longer reach",
        "Use the value of Bar",
        "To change every module at once",
        "icon treatment?",
    ];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            for phrase in removed {
                assert!(!text.contains(phrase), "{phrase} in {}", path.display());
            }
        }
    }
}

#[test]
fn make_tray_use_this_value_on_this_bar_only_leaves_the_other_bars_alone() {
    let mut model = model();
    let layer = model.start_layer(&Host::new(BAR, "top"));
    write(&mut model, &tray(false), TRAY_TINT, "60");
    // `This bar only`: the ring names the Tray, which the Theme holds for all the Bars.
    let here = bar(true);
    let part = part_of(&model, &here, "bar.app-icons").unwrap();
    let mark = mark_of(&model, &part, BAR_TINT).expect("a mark");
    let MarkAct::MakeUseModule(holder) = mark.notes[0].actions[0].act.clone() else {
        panic!("the module's holder");
    };
    assert_eq!(holder.at, Spot::ThemeHere);
    // The Tray of this Bar follows it again; the Theme keeps its value for the other Bars.
    assert!(model.theme_make_use_module(&holder));
    assert_eq!(model.theme().values()[TRAY_TINT], "60");
    assert_eq!(
        model.layer_values(&layer)[TRAY_TINT],
        format!("{{{BAR_TINT}}}")
    );
    assert_eq!(mark_of(&model, &part, BAR_TINT), None);
    // All the Bars still see the Tray keep its own value.
    let all = part_of(&model, &bar(false), "bar.app-icons").unwrap();
    assert!(mark_of(&model, &all, BAR_TINT).is_some());
}
