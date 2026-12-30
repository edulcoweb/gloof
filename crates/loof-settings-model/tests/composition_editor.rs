//! The composition header and the document selector of Appearance › Theme (part 2): the composition
//! is a live draft that is previewed, sent
//! through `composition` and abandoned; the modified document is another state.

use loof_settings_model::save::SaveScope;
use loof_settings_model::state::{DocumentActivity, OpenDocumentError};
use loof_settings_model::{Cost, Entry, SettingsModel, Snapshot};
use serde_json::{Value, json};

fn registry_json() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("readable fixture"))
        .expect("fixture JSON")
}

fn appearance_with(active: &str, layers: &[&str]) -> Value {
    json!({
        "available": true,
        "revision": "sha256:theme-active",
        "values": {},
        "library": {
            "active_theme": active,
            "active_layers": layers,
            "themes": [
                { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "r-gloof", "version": "1.0.0", "shipped_in": "0.1.0-beta.11",
                  "author": "gloof", "undeletable": true, "provenance": { "source": "bundled" }, "deletable": false,
                  "values": { "palette.primary.500": "#b853ca" } },
                { "id": "my-gloof", "name": "My Gloof", "kind": "base", "revision": "r-my", "version": "1.0.0",
                  "provenance": { "source": "duplicate", "item": "gloof" },
                  "values": { "palette.primary.500": "#336699" } },
                { "id": "nord", "name": "Nord", "kind": "base", "revision": "r-nord", "version": "1.2.0",
                  "author": "gloof",
                  "values": { "palette.primary.500": "#5e81ac" } },
                { "id": "frame", "name": "Dock primary frame", "kind": "layer", "revision": "r-frame",
                  "version": "2.0.0", "author": "gloof",
                  "values": { "dock.frame.margin.top": "20px", "dock.frame.radius": "12px" } },
                { "id": "sep", "name": "Separator appearance", "kind": "layer", "revision": "r-sep",
                  "version": "2.0.0", "values": { "dock.separator.width": "2px" } },
                { "id": "shadows", "name": "Calm motion", "kind": "layer", "revision": "r-shadows",
                  "version": "1.0.0", "values": { "shape.shadow": "soft" } }
            ],
            "stack": [],
            "composed_values": {}
        }
    })
}

fn model_with(active: &str, layers: &[&str]) -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: json!({ "surface": [] }),
            registry: registry_json(),
            appearance: appearance_with(active, layers),
            effects: json!({ "available": false }),
        })
        .expect("valid snapshot");
    model
}

fn model() -> SettingsModel {
    model_with("my-gloof", &["frame", "sep"])
}

fn radius(model: &mut SettingsModel, value: &str) {
    model
        .theme_mut()
        .set_values([("shape.radius".to_owned(), value.to_owned())].into());
}

// ---------------------------------------------------------------------------------------------
// The composition is a live draft
// ---------------------------------------------------------------------------------------------

#[test]
fn the_header_lists_the_base_the_layers_in_order_and_what_can_still_be_added() {
    let model = model();
    let view = model.composition_view();
    assert_eq!(view.base.as_ref().unwrap().name, "My Gloof");
    assert_eq!(view.base.as_ref().unwrap().detail, "v1.0.0");
    let choices: Vec<&str> = view.base_choices.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        choices,
        ["gloof", "my-gloof", "nord"],
        "a layer is never a base"
    );
    assert_eq!(view.base_choices[0].detail, "by gloof · v0.1.0-beta.11");
    let layers: Vec<(&str, usize, bool, bool, bool)> = view
        .layers
        .iter()
        .map(|row| {
            (
                row.card.id.as_str(),
                row.number,
                row.enabled,
                row.can_move_up,
                row.can_move_down,
            )
        })
        .collect();
    assert_eq!(
        layers,
        [
            ("frame", 1, true, false, true),
            ("sep", 2, true, true, false)
        ]
    );
    assert_eq!(
        view.layers[0].card.detail,
        "Theme layer · 2 settings · v2.0.0"
    );
    let addable: Vec<&str> = view.addable_layers.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(addable, ["shadows"]);
    assert!(!view.dirty);
}

#[test]
fn changing_the_base_is_a_live_draft_with_a_preview_and_a_save_member() {
    let mut model = model();
    assert!(model.composition_set_base("nord"));
    assert!(model.composition().is_dirty());
    assert_eq!(model.composition_view().base.unwrap().id, "nord");
    // ◐: live, one change.
    let pending = model.pending_changes();
    assert_eq!(
        (pending[0].entry, pending[0].cost, pending[0].count),
        (Entry::Theme, Cost::Live, 1)
    );
    // The preview: the candidate composition alone.
    let preview = serde_json::to_value(model.theme_preview_params().unwrap()).unwrap();
    assert_eq!(preview, json!({ "composition": { "base": "nord" } }));
    // Save: the `composition` member, nothing else.
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value(),
        json!({ "config_changed": false, "composition": { "base": "nord" } })
    );
    // Discard returns to the active composition and ends the preview.
    model.discard_entry(Entry::Theme);
    assert!(!model.composition().is_dirty());
    assert!(model.theme_preview_params().is_none());
    assert_eq!(model.composition_view().base.unwrap().id, "my-gloof");
}

#[test]
fn a_layer_cannot_be_the_base_and_an_unknown_theme_is_refused() {
    let mut model = model();
    assert!(!model.composition_set_base("frame"));
    assert!(!model.composition_set_base("ghost"));
    assert!(!model.composition_add_layer("nord"));
    assert!(!model.composition_add_layer("ghost"));
    assert!(!model.composition().is_dirty());
}

#[test]
fn a_disabled_layer_stays_in_the_list_and_leaves_the_active_order() {
    let mut model = model();
    assert!(model.composition_mut().set_layer_enabled("frame", false));
    assert_eq!(model.composition().draft().layers, ["sep"]);
    let view = model.composition_view();
    let rows: Vec<(&str, bool)> = view
        .layers
        .iter()
        .map(|row| (row.card.id.as_str(), row.enabled))
        .collect();
    assert_eq!(rows, [("frame", false), ("sep", true)]);
    assert!(
        view.addable_layers.iter().all(|c| c.id != "frame"),
        "a disabled layer is not to be added: it is already listed"
    );
    // Save sends the active layers only.
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value(),
        json!({ "config_changed": false, "composition": { "layers": ["sep"] } })
    );
    // Turning it back on puts it back in its place, with no net change.
    assert!(model.composition_mut().set_layer_enabled("frame", true));
    assert_eq!(model.composition().draft().layers, ["frame", "sep"]);
    assert!(!model.composition().is_dirty());
}

#[test]
fn layers_are_reordered_added_and_removed_in_the_draft() {
    let mut model = model();
    model.composition_mut().move_slot(0, 1);
    assert_eq!(model.composition().draft().layers, ["sep", "frame"]);
    assert!(model.composition_add_layer("shadows"));
    assert_eq!(
        model.composition().draft().layers,
        ["sep", "frame", "shadows"]
    );
    assert!(model.composition_mut().remove_layer("sep"));
    assert_eq!(model.composition().draft().layers, ["frame", "shadows"]);
    assert!(
        model
            .composition_view()
            .addable_layers
            .iter()
            .any(|c| c.id == "sep"),
        "a removed layer can be added again"
    );
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params_value()["composition"],
        json!({ "layers": ["frame", "shadows"] })
    );
    // The bounds have no effect.
    model.composition_mut().move_slot(0, 9);
    assert_eq!(model.composition().draft().layers, ["frame", "shadows"]);
    // Discard: the active composition, toggles included.
    model.composition_mut().set_layer_enabled("frame", false);
    model.discard_entry(Entry::Theme);
    assert_eq!(model.composition().layer_slots().len(), 2);
    assert!(model.composition().layer_slots().iter().all(|s| s.enabled));
    assert_eq!(model.composition().draft().layers, ["frame", "sep"]);
}

#[test]
fn a_saved_composition_keeps_the_disabled_layers_listed() {
    let mut model = model();
    model.composition_mut().set_layer_enabled("frame", false);
    let request = model.build_save(SaveScope::All).unwrap();
    model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "restart_required": false, "issues": [],
                     "composition": { "base": "my-gloof", "layers": ["sep"], "changed": true } }),
        )
        .unwrap();
    assert!(!model.composition().is_dirty());
    assert_eq!(model.composition().active().layers, ["sep"]);
    // The disabled layer stays in the list, so it can be turned back on without searching for it.
    let rows: Vec<(&str, bool)> = model
        .composition()
        .layer_slots()
        .iter()
        .map(|s| (s.id.as_str(), s.enabled))
        .collect();
    assert_eq!(rows, [("frame", false), ("sep", true)]);
}

// ---------------------------------------------------------------------------------------------
// The document selector
// ---------------------------------------------------------------------------------------------

#[test]
fn changing_document_with_a_modified_draft_asks_save_or_discard() {
    let mut model = model();
    model.open_document("my-gloof").unwrap();
    radius(&mut model, "20px");
    assert_eq!(
        model.open_document("nord"),
        Err(OpenDocumentError::UnsavedDraft)
    );
    // "Save": the document alone goes out, the modified composition stays a draft.
    model.composition_set_base("nord");
    let request = model.build_save(SaveScope::ThemeDocument).unwrap();
    let params = request.params_value();
    assert_eq!(params["appearance"]["theme_id"], "my-gloof");
    assert!(params.get("composition").is_none());
    assert!(params.get("effects").is_none());
    model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "appearance_revision": "r-my-2",
                     "appearance_values": { "shape.radius": "20px" },
                     "restart_required": false, "issues": [] }),
        )
        .unwrap();
    assert!(!model.theme().is_dirty());
    assert!(
        model.composition().is_dirty(),
        "the composition stays a draft"
    );
    assert_eq!(model.open_document("nord"), Ok(()));
    assert_eq!(model.theme().document_id(), Some("nord"));
}

// ---------------------------------------------------------------------------------------------
// Inactive Theme
// ---------------------------------------------------------------------------------------------

#[test]
fn a_theme_that_is_not_in_the_composition_is_never_previewed() {
    let mut model = model();
    model.open_document("nord").unwrap();
    radius(&mut model, "20px");
    assert!(model.theme().is_dirty());
    assert!(
        model.theme_preview_params().is_none(),
        "decision 7: no live preview of a Theme that is not active"
    );
    // The draft stays counted and savable.
    assert_eq!(model.pending_changes().len(), 1);
    assert!(model.build_save(SaveScope::All).is_ok());
    // A composition change is previewed, without this Theme's draft.
    model.composition_add_layer("shadows");
    let preview = serde_json::to_value(model.theme_preview_params().unwrap()).unwrap();
    assert_eq!(
        preview,
        json!({ "composition": { "layers": ["frame", "sep", "shadows"] } })
    );
}

#[test]
fn use_as_base_brings_the_edited_theme_into_the_composition_and_starts_its_preview() {
    let mut model = model();
    model.open_document("nord").unwrap();
    assert_eq!(
        model.edited_document().unwrap().activity,
        DocumentActivity::Inactive
    );
    radius(&mut model, "20px");
    assert!(model.composition_set_base("nord"));
    assert_eq!(model.composition().draft().base.as_deref(), Some("nord"));
    assert_eq!(
        model.edited_document().unwrap().activity,
        DocumentActivity::ActiveBase
    );
    let preview = serde_json::to_value(model.theme_preview_params().unwrap()).unwrap();
    assert_eq!(
        preview,
        json!({ "theme_id": "nord", "values": { "shape.radius": "20px" },
                "composition": { "base": "nord" } })
    );
    // Save sends the document and the composition together.
    let params = model.build_save(SaveScope::All).unwrap().params_value();
    assert_eq!(params["appearance"]["theme_id"], "nord");
    assert_eq!(params["composition"], json!({ "base": "nord" }));
}

#[test]
fn an_inactive_layer_is_added_or_turned_on_with_the_same_gesture() {
    let mut model = model();
    model.open_document("shadows").unwrap();
    assert_eq!(
        model.edited_document().unwrap().activity,
        DocumentActivity::Inactive
    );
    assert!(model.composition_add_layer("shadows"));
    assert_eq!(
        model.composition().draft().layers,
        ["frame", "sep", "shadows"]
    );
    assert_ne!(
        model.edited_document().unwrap().activity,
        DocumentActivity::Inactive
    );

    model.composition_mut().set_layer_enabled("shadows", false);
    assert_eq!(
        model.edited_document().unwrap().activity,
        DocumentActivity::Inactive
    );
    assert!(model.composition_add_layer("shadows"));
    assert_ne!(
        model.edited_document().unwrap().activity,
        DocumentActivity::Inactive
    );
}
