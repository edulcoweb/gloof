//! The veil of Acrylic and Thin in Carve's Look face, on the real registry and the
//! Daylight Theme (Thin): one line `Veil` for the three settings of `<object>.background.veil`, which
//! only shows with Acrylic or Thin, reads its three values once, writes the three keys and keeps the
//! parent first on an object.

use loof_settings_model::carve::{Object, Reach, Selection};
use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::theme_editor::look::{
    FunnelView, RowMark, build_veil_row, glass_rows, level_key,
};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK_COLOR: &str = "dock.background.veil.color";
const DOCK_STRENGTH: &str = "dock.background.veil.strength";
const DOCK_DEPTH: &str = "dock.background.veil.depth";
const COMMON_COLOR: &str = "surfaces.common.background.veil.color";

fn daylight() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        // Daylight as shipped at first: these scenarios were written against its values.
        "/tests/fixtures/daylight-2026-11-17.json"
    );
    let text = std::fs::read_to_string(path).expect("the Daylight fixture");
    serde_json::from_str::<Value>(&text).expect("Daylight JSON")["values"].clone()
}

/// `Daylight copy`, active and edited: Daylight is Thin.
fn model() -> SettingsModel {
    let values = daylight();
    let appearance = json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "daylight-copy",
            "active_layers": [],
            "themes": [
                { "id": "daylight", "name": "Daylight", "kind": "base", "undeletable": true,
                  "provenance": { "source": "bundled" }, "values": values },
                { "id": "daylight-copy", "name": "Daylight copy", "kind": "base",
                  "provenance": { "source": "duplicate", "item": "daylight" }, "values": values }
            ],
            "stack": [],
            "composed_values": {}
        }
    });
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: json!({}),
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects: json!({ "effects": [], "assignments": [], "surfaces": [] }),
        })
        .expect("the snapshot");
    model.open_document("daylight-copy").expect("the document");
    model
}

fn write(model: &mut SettingsModel, entries: &[(&str, &str)]) {
    for (id, raw) in entries {
        model.write_look(&DocKey::Theme, id, raw).expect(id);
    }
}

/// The Background of the Dock `main`, which edits All Docks.
fn dock_background() -> Selection {
    let mut selection = Selection::new(Object::instance(ObjectKind::Dock, "main"));
    assert!(selection.descend_part("dock.background"));
    selection
}

fn flyout_background() -> Selection {
    let mut selection = Selection::new(Object::Popups);
    assert!(selection.descend_part("surfaces.flyout.background"));
    selection
}

fn labels(view: &FunnelView) -> Vec<&str> {
    view.rows.iter().map(|row| row.label.as_str()).collect()
}

fn veil_line(view: &FunnelView) -> Option<&loof_settings_model::theme_editor::look::FunnelRow> {
    view.rows.iter().find(|row| row.veil.is_some())
}

#[test]
fn the_background_has_one_veil_line_after_the_material_with_thin() {
    let model = model();
    let view = model.funnel(&dock_background());
    let labels = labels(&view);
    assert_eq!(&labels[..2], ["Material", "Veil"], "{labels:?}");
    for member in ["Veil color", "Veil strength", "Veil depth"] {
        assert!(!labels.contains(&member), "{member} has no line of its own");
    }
    let veil = veil_line(&view).expect("the veil");
    assert_eq!(veil.id, DOCK_COLOR);
    assert_eq!(veil.reading.text, "Default · 35 % · 25 %");
    assert_eq!(veil.meta.text(), "⛓ Shared background");
    assert!(veil.inherited);
    assert_eq!(
        veil.members().collect::<Vec<_>>(),
        [DOCK_COLOR, DOCK_STRENGTH, DOCK_DEPTH]
    );
}

#[test]
fn the_veil_line_only_shows_with_acrylic_or_thin() {
    let mut model = model();
    for (material, shown) in [
        ("acrylic", true),
        ("thin", true),
        ("wallpaper", false),
        ("blur", false),
        ("mica", false),
        ("off", false),
    ] {
        write(&mut model, &[("dock.background.material", material)]);
        let view = model.funnel(&dock_background());
        assert_eq!(veil_line(&view).is_some(), shown, "{material}");
        assert!(
            !labels(&view).iter().any(|label| label.starts_with("Veil ")),
            "{material}: no setting of the veil on its own"
        );
    }
}

/// Owner's review: the page of the Bar itself (not its Background) lists the material, and the
/// veil follows it there; with a material that has no veil, the hidden lines say what it needs.
#[test]
fn the_page_of_the_bar_offers_the_veil_after_its_material() {
    let mut model = model();
    let bar = Selection::new(Object::instance(ObjectKind::StatusBar, "bar"));
    write(&mut model, &[("bar.background.material", "thin")]);
    let view = model.funnel(&bar);
    let labels = labels(&view);
    let material = labels.iter().position(|label| *label == "Material");
    let veil = labels.iter().position(|label| *label == "Veil");
    assert!(
        material.is_some() && veil == material.map(|at| at + 1),
        "{labels:?}"
    );
    assert_eq!(
        veil_line(&view).map(|line| line.id.as_str()),
        Some("bar.background.veil.color")
    );
    write(&mut model, &[("bar.background.material", "off")]);
    let view = model.funnel(&bar);
    assert!(veil_line(&view).is_none());
}

#[test]
fn the_glass_of_the_shared_background_unfolds_one_veil_line() {
    let mut model = model();
    let rows = glass_rows(&model.look_input());
    let veils: Vec<_> = rows.iter().filter(|row| row.veil.is_some()).collect();
    assert_eq!(veils.len(), 1);
    assert_eq!(veils[0].label, "Veil");
    assert_eq!(veils[0].id, "shell.background.veil.color");
    assert_eq!(veils[0].reading.text, "Default · 35 % · 25 %");
    assert!(
        veils[0].meta.text().is_empty(),
        "the Shared background has nothing to say"
    );
    assert!(!rows.iter().any(|row| row.label.starts_with("Veil ")));
    write(&mut model, &[("shell.background.material", "wallpaper")]);
    assert!(
        glass_rows(&model.look_input())
            .iter()
            .all(|row| row.veil.is_none())
    );
}

#[test]
fn a_choice_writes_the_three_keys_and_the_line_reads_them() {
    let mut model = model();
    let veil = build_veil_row(&model.look_input(), DOCK_COLOR)
        .and_then(|row| row.veil)
        .expect("the veil of the Dock");
    for (key, raw) in veil.writes("#123456", 0.5, 0.1) {
        model
            .write_look(&DocKey::Theme, &key, &raw)
            .expect("written");
    }
    let values = model.theme().values();
    assert_eq!(values[DOCK_COLOR], "#123456");
    assert_eq!(values[DOCK_STRENGTH], "0.5");
    assert_eq!(values[DOCK_DEPTH], "0.1");
    let view = model.funnel(&dock_background());
    let line = veil_line(&view).expect("the veil");
    assert_eq!(line.reading.text, "#123456 · 50 % · 10 %");
    assert_eq!(line.mark, RowMark::Unsaved);
    assert!(!line.inherited);
    // A Theme color is written as its reference and read by its name.
    let veil = line.veil.clone().expect("the veil");
    for (key, raw) in veil.writes("{palette.plane.raised}", 0.5, 0.1) {
        model
            .write_look(&DocKey::Theme, &key, &raw)
            .expect("written");
    }
    let view = model.funnel(&dock_background());
    let line = veil_line(&view).expect("the veil");
    assert_eq!(line.reading.text, "Raised · 50 % · 10 %");
}

#[test]
fn on_a_popup_the_veil_edits_all_popups_and_the_flyout_takes_it_on_request() {
    let mut model = model();
    let page = flyout_background();
    let view = model.funnel(&page);
    let line = veil_line(&view).expect("the veil of All popups");
    assert_eq!(line.id, COMMON_COLOR, "the parent first");
    let narrow = Reach::narrow("flyout");
    // Each of the three keys has its counterpart at the Flyout.
    for member in line.members() {
        let key = level_key(model.registry(), &narrow, member);
        assert!(key.starts_with("surfaces.flyout.background.veil."), "{key}");
    }
    // The Flyout keeps its own strength: All popups says so, the Flyout reads it.
    write(
        &mut model,
        &[("surfaces.flyout.background.veil.strength", "0.6")],
    );
    let view = model.funnel(&page);
    let line = veil_line(&view).expect("the veil of All popups");
    assert_eq!(
        line.overridden_text().as_deref(),
        Some("Flyout keeps its own")
    );
    let mut at_flyout = page.clone();
    assert!(at_flyout.set_reach(narrow));
    let view = model.funnel(&at_flyout);
    let line = veil_line(&view).expect("the veil of the Flyout");
    assert_eq!(line.id, "surfaces.flyout.background.veil.color");
    assert_eq!(line.reading.text, "Default · 60 % · 25 %");
    assert_eq!(line.mark, RowMark::Unsaved);
}
