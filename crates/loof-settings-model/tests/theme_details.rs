//! The name and the description of a Theme, written from its sheet in the Library: the draft holds
//! them, the one Save's recap says them, and the fallback Theme keeps its name.

use loof_settings_model::state::{OpenDocumentError, ThemeDetails, ThemeDetailsError};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

fn registry_json() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("the registry fixture"))
        .expect("registry JSON")
}

fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: json!({ "version": 9, "surface": [] }),
            registry: registry_json(),
            appearance: json!({
                "available": true,
                "revision": "sha256:theme-active",
                "values": {},
                "library": {
                    "active_theme": "gloof",
                    "active_layers": [],
                    "themes": [
                        { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "rev-gloof",
                          "values": {}, "undeletable": true },
                        { "id": "violet", "name": "Violet", "kind": "base", "revision": "rev-violet",
                          "values": {}, "description": "A violet Theme" },
                        { "id": "nord", "name": "Nord", "kind": "base", "revision": "rev-nord",
                          "values": {} }
                    ],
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
fn the_sheet_reads_the_details_of_any_theme() {
    let model = model();
    assert_eq!(
        model.theme_details("violet"),
        Some(ThemeDetails {
            name: "Violet".into(),
            description: "A violet Theme".into(),
            name_fixed: false,
        })
    );
    assert!(model.theme_details("gloof").is_some_and(|d| d.name_fixed));
    assert_eq!(model.theme_details("nothing"), None);
}

#[test]
fn naming_a_theme_opens_it_and_writes_the_draft() {
    let mut model = model();
    assert!(!model.theme().is_dirty());
    model
        .theme_details_mut("violet")
        .expect("a Theme that opens")
        .set_name("Deep violet");
    assert_eq!(model.theme().document_id(), Some("violet"));
    assert!(model.theme().is_dirty());
    // The sheet reads the draft for that document, the library for the others.
    assert_eq!(model.theme_details("violet").unwrap().name, "Deep violet");
    assert_eq!(model.theme_details("nord").unwrap().name, "Nord");
    model
        .theme_details_mut("violet")
        .unwrap()
        .set_description("Violet, but deeper");
    assert_eq!(
        model.theme_details("violet").unwrap().description,
        "Violet, but deeper"
    );
    // The one Save says both.
    let sentences: Vec<String> = model
        .recap()
        .items
        .into_iter()
        .map(|item| item.sentence)
        .collect();
    assert!(
        sentences.contains(&"Theme name: Violet → Deep violet".to_owned()),
        "{sentences:?}"
    );
    assert!(
        sentences.contains(&"Theme description edited".to_owned()),
        "{sentences:?}"
    );
    // Discard gives them back.
    model.discard_all();
    let details = model.theme_details("violet").unwrap();
    assert_eq!(
        (details.name.as_str(), details.description.as_str()),
        ("Violet", "A violet Theme")
    );
}

#[test]
fn the_fallback_theme_has_a_description_to_write_and_a_name_that_stays() {
    let mut model = model();
    assert!(model.theme_details("gloof").unwrap().name_fixed);
    model
        .theme_details_mut("gloof")
        .expect("the fallback Theme is the user's to edit")
        .set_description("Mine");
    assert_eq!(model.theme_details("gloof").unwrap().description, "Mine");
    assert_eq!(model.theme_details("gloof").unwrap().name, "Gloof");
}

#[test]
fn another_theme_waits_for_the_unsaved_one() {
    let mut model = model();
    model.theme_details_mut("violet").unwrap().set_name("Deep");
    assert_eq!(
        model.theme_details_mut("nord").err(),
        Some(ThemeDetailsError::Open(OpenDocumentError::UnsavedDraft))
    );
    // The draft of the first is untouched, and still writable.
    assert_eq!(model.theme_details("violet").unwrap().name, "Deep");
    assert_eq!(model.theme_details("nord").unwrap().name, "Nord");
    assert!(model.theme_details_mut("violet").is_ok());
    assert_eq!(
        model.theme_details_mut("nothing").err(),
        Some(ThemeDetailsError::Open(OpenDocumentError::UnknownDocument(
            "nothing".into()
        )))
    );
}
