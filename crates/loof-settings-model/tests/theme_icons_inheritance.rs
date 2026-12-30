//! The icon treatment of an object, then of its modules: every path by which the Theme sets
//! the treatment of app icons, and the key that each one writes.
//!
//! - `Bar › Icon treatment` writes `bar.app-icons.*` (and `Dock ›` writes `dock.app-icons.*`): the
//!   Applications and the Tray of that object inherit it;
//! - a module that has its own writes its variation (`bar.modules.tray.icons.*`), an override of
//!   the object's row for that module alone.
//!
//! No gesture makes what was set on one object land on the other's key.

use loof_settings_model::engine::{self, InheritState, Layer, TreeLevel, Values};
use loof_settings_model::theme_editor::advanced::{
    AdvInput, AdvItem, AdvQuery, AdvUi, build_advanced,
};
use loof_settings_model::theme_editor::tree::owned_tree;
use loof_settings_model::{Registry, SettingsModel, Snapshot};
use serde_json::{Map, Value, json};

const COMMON: &str = "modules.applications.icons";
const OBJECTS: [&str; 2] = ["bar", "dock"];
const MODULES: [&str; 2] = ["applications", "tray"];
const FIELDS: [&str; 7] = [
    "enabled",
    "tint-color",
    "tint",
    "saturation",
    "brightness",
    "contrast",
    "grayscale",
];

fn pairs(values: &[(&str, &str)]) -> Values {
    values
        .iter()
        .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
        .collect()
}

fn registry_json() -> Value {
    loof_registry::Registry.to_json()
}

fn json_values(values: &[(&str, &str)]) -> Map<String, Value> {
    values
        .iter()
        .map(|(key, value)| ((*key).to_owned(), json!(value)))
        .collect()
}

/// A Settings whose active Theme ("mine", editable) carries `values`.
fn model(values: &[(&str, &str)]) -> SettingsModel {
    let themes = vec![json!({
        "id": "mine", "name": "Mine", "kind": "base", "revision": "r-mine", "version": "1.0.0",
        "provenance": { "source": "duplicate", "item": "gloof" }, "deletable": true,
        "values": json_values(values)
    })];
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: json!({}),
            registry: registry_json(),
            appearance: json!({
                "available": true,
                "revision": "sha256:theme-active",
                "values": {},
                "library": {
                    "active_theme": "mine",
                    "active_layers": [],
                    "themes": themes,
                    "stack": [],
                    "composed_values": {}
                }
            }),
            effects: json!({
                "available": true, "revision": "e", "effects": [], "assignments": [], "surfaces": []
            }),
        })
        .expect("a valid snapshot");
    model
}

fn values_of(model: &SettingsModel) -> Values {
    model.theme().values().clone()
}

fn effective(model: &SettingsModel, id: &str) -> (InheritState, String) {
    let resolved = engine::resolve(model.registry(), model.theme().values(), id).unwrap();
    (resolved.state, resolved.value)
}

// ---------------------------------------------------------------------------------------------
// The object
// ---------------------------------------------------------------------------------------------

#[test]
fn editing_every_row_of_an_object_writes_its_key_and_its_modules_inherit_it() {
    let samples = [
        ("enabled", "1"),
        ("tint-color", "#ff0000"),
        ("tint", "73"),
        ("saturation", "41"),
        ("brightness", "133"),
        ("contrast", "77"),
        ("grayscale", "35"),
    ];
    for object in OBJECTS {
        for (field, value) in samples {
            let mut model = model(&[]);
            let id = format!("{object}.app-icons.{field}");
            model.set_param_value(&id, value).unwrap();
            assert_eq!(
                values_of(&model),
                pairs(&[(id.as_str(), value)]),
                "an edit of {id} writes {id} and no module key"
            );
            for module in MODULES {
                let heir = format!("{object}.modules.{module}.icons.{field}");
                let resolved =
                    engine::resolve(model.registry(), model.theme().values(), &heir).unwrap();
                assert_eq!(
                    (
                        resolved.state,
                        resolved.value.as_str(),
                        resolved.source.as_deref()
                    ),
                    (InheritState::Inherited, value, Some(id.as_str())),
                    "{heir} must inherit {id}"
                );
            }
        }
    }
}

#[test]
fn a_module_row_never_inherits_from_the_other_object_nor_from_the_module_root() {
    let model = model(&[
        ("bar.app-icons.tint", "73"),
        ("modules.tray.icons.tint", "12"),
    ]);
    for object in OBJECTS {
        for module in MODULES {
            for field in FIELDS {
                let id = format!("{object}.modules.{module}.icons.{field}");
                let resolved =
                    engine::resolve(model.registry(), model.theme().values(), &id).unwrap();
                assert_eq!(resolved.state, InheritState::Inherited, "{id}");
                assert_eq!(
                    resolved.source.as_deref(),
                    Some(format!("{object}.app-icons.{field}").as_str()),
                    "{id}"
                );
            }
        }
    }
    assert_eq!(effective(&model, "bar.modules.tray.icons.tint").1, "73");
    assert_eq!(effective(&model, "dock.modules.tray.icons.tint").1, "0");
}

// ---------------------------------------------------------------------------------------------
// A module with its own
// ---------------------------------------------------------------------------------------------

#[test]
fn a_module_with_its_own_keeps_it_and_the_others_follow_the_object() {
    // A Theme of that time: the root holds the value, the variation points at it.
    let model = model(&[
        ("bar.app-icons.tint", "40"),
        ("modules.tray.icons.tint", "73"),
        ("bar.modules.tray.icons.tint", "{modules.tray.icons.tint}"),
    ]);
    assert_eq!(effective(&model, "bar.modules.tray.icons.tint").1, "73");
    assert_eq!(
        effective(&model, "bar.modules.applications.icons.tint").1,
        "40"
    );
    assert_eq!(effective(&model, "dock.modules.tray.icons.tint").1, "0");
}

// ---------------------------------------------------------------------------------------------
// Every value and links
// ---------------------------------------------------------------------------------------------

fn advanced_ids(model: &SettingsModel, node: &str) -> Vec<String> {
    let registry = model.registry();
    let tree = owned_tree(registry, TreeLevel::Advanced);
    let layers = vec![Layer::new("Theme", model.theme().values().clone())];
    let query = AdvQuery {
        selected: Some(node.to_owned()),
        modified_only: Some(false),
        ..AdvQuery::default()
    };
    build_advanced(&AdvInput {
        registry,
        tree: &tree,
        values: model.theme().values(),
        layers: &layers,
        is_layer: false,
        query: &query,
        ui: &AdvUi::default(),
    })
    .into_iter()
    .filter_map(|item| match item {
        AdvItem::Row(row) => Some(row.id),
        AdvItem::Group { .. } => None,
    })
    .collect()
}

#[test]
fn every_value_lists_each_nodes_own_ids_and_a_module_row_leads_to_its_object() {
    let mut model = model(&[]);
    for object in OBJECTS {
        let node = format!("{object}.modules.applications.icons");
        let ids = advanced_ids(&model, &node);
        for field in FIELDS {
            assert!(ids.contains(&format!("{node}.{field}")), "{node}: {ids:?}");
        }
        assert!(
            ids.iter().all(|id| id.starts_with(&format!("{node}."))),
            "{node}: {ids:?}"
        );
        // A module row only moves up to its object.
        assert_eq!(
            engine::push_targets(model.registry(), &format!("{node}.tint")),
            [format!("{object}.app-icons.tint")],
            "{node}"
        );
    }
    model.set_param_value("dock.app-icons.tint", "73").unwrap();
    let resolved = engine::resolve(
        model.registry(),
        model.theme().values(),
        "dock.modules.applications.icons.tint",
    )
    .unwrap();
    assert_eq!(resolved.source.as_deref(), Some("dock.app-icons.tint"));
}

#[test]
fn the_registry_declares_the_same_link_on_the_bar_and_the_dock() {
    let registry = Registry::from_value(&registry_json()).unwrap();
    for object in OBJECTS {
        let surface = format!("{object}.modules.applications.icons");
        let node = registry
            .node(&surface)
            .unwrap_or_else(|| panic!("{surface}"));
        assert_eq!(node.link.as_deref(), Some(COMMON), "{surface}");
    }
}
