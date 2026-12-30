//! A `Go to…` entry for a Theme setting no object holds opens `Every value` at the root of Carve,
//! filtered on the label of the setting: the table has to hold the line, or the jump lands on
//! "Nothing matches.".

use loof_settings_model::carve::Selection;
use loof_settings_model::engine::{TreeLevel, Values};
use loof_settings_model::goto::{GotoGroup, GotoTarget, entries};
use loof_settings_model::nav::NoSource;
use loof_settings_model::theme_editor::look::{EveryChips, LookInput, every_rows_at, level_of};
use loof_settings_model::theme_editor::tree::owned_tree;
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

fn model() -> SettingsModel {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    let registry: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("the registry fixture"))
            .expect("registry JSON");
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: json!({ "version": 9, "surface": [] }),
            registry,
            appearance: json!({
                "available": true,
                "revision": "sha256:theme",
                "values": {},
                "library": {
                    "active_theme": "gloof",
                    "active_layers": [],
                    "themes": [{ "id": "gloof", "name": "Gloof", "kind": "base",
                                 "revision": "rev", "values": {} }],
                    "stack": [],
                    "composed_values": {}
                }
            }),
            effects: json!({ "available": false }),
        })
        .expect("a valid snapshot");
    model
}

#[test]
fn the_table_of_the_whole_theme_holds_the_line_of_every_loose_entry() {
    let model = model();
    let registry = model.registry();
    let (draft, saved) = (Values::new(), Values::new());
    let input = LookInput::new(registry, &draft, &saved);
    let tree = owned_tree(registry, TreeLevel::Advanced);
    let root = Selection::root();
    let mut checked = 0;
    for entry in entries(&model, &NoSource)
        .iter()
        .filter(|entry| entry.group == GotoGroup::Theme)
        .filter(|entry| matches!(entry.target, GotoTarget::EveryValue { .. }))
    {
        let key = entry.key.as_deref().expect("a Theme setting has its key");
        let view = every_rows_at(
            &input,
            &tree,
            None,
            &entry.title,
            EveryChips::default(),
            level_of(&root, None).as_ref(),
        );
        assert!(
            view.rows().any(|line| line.row.id == key),
            "{} ({key}): the table filtered on its label does not hold it",
            entry.title
        );
        checked += 1;
    }
    assert!(checked > 50, "{checked} settings no object holds");
}
