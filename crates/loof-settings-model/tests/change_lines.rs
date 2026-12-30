//! Line-by-line detail of pending changes (changes panel, mockup 1).

use loof_settings_model::{Entry, SettingsModel, Snapshot};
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

fn lines(model: &SettingsModel, entry: Entry) -> Vec<(String, String, String)> {
    model
        .change_lines(entry)
        .into_iter()
        .map(|line| (line.label, line.before, line.after))
        .collect()
}

#[test]
fn a_clean_model_has_no_lines() {
    let model = model();
    for entry in Entry::ALL {
        assert!(model.change_lines(entry).is_empty(), "{entry:?}");
    }
}

#[test]
fn configuration_lines_name_the_instance_and_the_parameter_with_before_and_after() {
    let mut model = model();
    set_config(&mut model, "/defaults/dock/thickness", json!(72));
    set_config(&mut model, "/hide_taskbar", json!(false));
    let dock = lines(&model, Entry::Docks);
    assert_eq!(dock.len(), 1, "{dock:?}");
    assert!(dock[0].0.starts_with("Defaults · "), "{dock:?}");
    assert_eq!((dock[0].1.as_str(), dock[0].2.as_str()), ("60", "72"));
    let advanced = lines(&model, Entry::Advanced);
    assert_eq!(advanced.len(), 1, "{advanced:?}");
    assert_eq!(
        (advanced[0].1.as_str(), advanced[0].2.as_str()),
        ("on", "off")
    );
    // The lines follow the panel's counts.
    for change in model.pending_changes() {
        assert_eq!(model.change_lines(change.entry).len(), change.count);
    }
}

#[test]
fn a_new_instance_is_one_line_under_its_name() {
    let mut model = model();
    model.config_mut().edit(|draft| {
        draft["surface"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "dock", "name": "second", "monitor": "primary" }));
    });
    let dock = lines(&model, Entry::Docks);
    assert_eq!(dock.len(), 1);
    assert_eq!(dock[0].0, "second");
    assert_eq!((dock[0].1.as_str(), dock[0].2.as_str()), ("none", "added"));
}

#[test]
fn theme_lines_cover_values_and_the_composition() {
    let mut model = model();
    let mut values = model.theme().values().clone();
    values.insert("palette.primary.500".into(), "#112233".into());
    model.theme_mut().set_values(values);
    model.composition_mut().set_base("violet");
    let theme = lines(&model, Entry::Theme);
    assert!(
        theme.contains(&("Theme".into(), "Gloof".into(), "Violet".into())),
        "{theme:?}"
    );
    assert!(
        theme
            .iter()
            .any(|(_, before, after)| before == "#b853ca" && after == "#112233"),
        "{theme:?}"
    );
    assert_eq!(
        theme.len(),
        model
            .pending_changes()
            .iter()
            .find(|change| change.entry == Entry::Theme)
            .unwrap()
            .count
    );
}

#[test]
fn an_effect_switch_reads_off_to_on_by_name() {
    let mut model = model();
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    let effects = lines(&model, Entry::Effects);
    assert_eq!(
        effects,
        [("Glow".to_owned(), "on".to_owned(), "off".to_owned())]
    );
}
