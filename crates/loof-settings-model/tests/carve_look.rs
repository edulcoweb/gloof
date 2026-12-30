//! The Look face's reading of the Theme document on the real registry and the Daylight v2 Theme:
//! who wrote a line, the value in words, tiers, dead levers, the row.
//!
//! The numbers are those of the design:
//! steps 1.3, 2.8, 3.3 and 4.2, and the
//! twelve states of the Row anatomy board.

use loof_settings_model::engine::Values;
use loof_settings_model::theme_editor::look::{
    Author, DeadReason, RowMark, RowModel, Tier, build_row, build_rows, dead_lever, provenance,
    read_value,
};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: [&str; 7] = [
    "dock.frame.radius.top-left",
    "dock.background.material",
    "dock.background.color",
    "dock.frame.border.color",
    "dock.items.icon-size",
    "dock.frame.extent",
    "dock.frame.margin.bottom",
];

const ITEMS: [&str; 8] = [
    "dock.items.radius",
    "dock.items.icon-size",
    "dock.items.gap",
    "dock.items.padding",
    "dock.items.background.color",
    "dock.items.border.color",
    "dock.items.border.width",
    "dock.items.shadow.color",
];

fn daylight() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        // Daylight as shipped at first: these scenarios were written against its values.
        "/tests/fixtures/daylight-2026-11-17.json"
    );
    let text = std::fs::read_to_string(path).expect("the Daylight fixture");
    serde_json::from_str::<Value>(&text).expect("Daylight JSON")["values"].clone()
}

/// `Frosted dock`, spec 4.1: its own glass and border on top of the copy.
fn frosted_dock() -> Value {
    json!({
        "dock.background.color": "color-mix(in srgb, {palette.plane.surface} 35%, transparent)",
        "dock.frame.border.color": "color-mix(in srgb, {palette.primary.500} 45%, transparent)",
        "dock.background.grain.opacity": "0.14"
    })
}

/// Daylight (protected), `Daylight copy` (a silent copy, active) and `Frosted dock` (a layer).
fn model(layer_active: bool, edited: &str) -> SettingsModel {
    let values = daylight();
    let layers: Vec<&str> = if layer_active {
        vec!["frosted-dock"]
    } else {
        vec![]
    };
    let appearance = json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "daylight-copy",
            "active_layers": layers,
            "themes": [
                { "id": "daylight", "name": "Daylight", "kind": "base", "undeletable": true, "provenance": { "source": "bundled" },
                  "provenance": { "source": "bundled" }, "values": values },
                { "id": "daylight-copy", "name": "Daylight copy", "kind": "base",
                  "provenance": { "source": "duplicate", "item": "daylight" }, "values": values },
                { "id": "frosted-dock", "name": "Frosted dock", "kind": "layer",
                  "values": frosted_dock() }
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
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document(edited).expect("the document");
    model
}

fn write(model: &mut SettingsModel, entries: &[(&str, &str)]) {
    let mut values = model.theme().values().clone();
    for (id, value) in entries {
        values.insert((*id).to_owned(), (*value).to_owned());
    }
    model.theme_mut().set_values(values);
}

/// `(label, reading, meta line)` of each row.
fn lines(model: &SettingsModel, ids: &[&str]) -> Vec<(String, String, String)> {
    let input = model.look_input();
    build_rows(&input, ids)
        .into_iter()
        .map(|row| (row.label, row.reading.text, row.meta.text()))
        .collect()
}

fn line(label: &str, reading: &str, meta: &str) -> (String, String, String) {
    (label.to_owned(), reading.to_owned(), meta.to_owned())
}

fn row(model: &SettingsModel, id: &str) -> RowModel {
    build_row(&model.look_input(), id).expect("a row")
}

// ---------------------------------------------------------------------------------------------
// The tasks of the design
// ---------------------------------------------------------------------------------------------

#[test]
fn step_1_3_the_dock_of_daylight_reads_line_by_line() {
    // Daylight itself, protected: Pick has just opened the Dock.
    let model = model(false, "daylight");
    assert_eq!(
        lines(&model, &DOCK),
        [
            line("Top left", "Large", "Daylight"),
            line("Material", "Thin", "⛓ Shared background"),
            line("Tint color", "Background at 59 %", "Daylight"),
            line("Border color", "Raised at 23 %", "Daylight"),
            line("Icon size", "35 px", "Daylight"),
            line("Extent", "Fit content", ""),
            line("Edge margin", "4 px", "Daylight"),
        ]
    );
    // The radius offers its four cards, and Large is the one chosen.
    let radius = row(&model, "dock.frame.radius.top-left");
    let tiers = radius.tiers.expect("the radius has tiers");
    let labels: Vec<&str> = tiers.options.iter().map(|card| card.tier.label()).collect();
    assert_eq!(labels, ["Small", "Default", "Large", "Pill"]);
    assert_eq!(tiers.current, Some(Tier::Large));
}

#[test]
fn step_1_4_the_first_change_is_the_copys_and_marks_a_diamond() {
    // The copy is a silent duplicate: every key still reads as Daylight's.
    let mut model = model(false, "daylight-copy");
    assert_eq!(
        lines(&model, &DOCK)[0],
        line("Top left", "Large", "Daylight")
    );
    write(
        &mut model,
        &[("dock.frame.radius.top-left", "{shape.radius-pill}")],
    );
    let radius = row(&model, "dock.frame.radius.top-left");
    assert_eq!(radius.reading.text, "Pill");
    assert_eq!(radius.provenance.author, Author::Copy);
    assert_eq!(radius.provenance.author_name, "Daylight copy");
    assert_eq!(radius.mark, RowMark::Unsaved);
    assert!(
        radius.meta.is_empty(),
        "the card says Pill, the sentence after says the rest"
    );
    assert_eq!(radius.tiers.unwrap().current, Some(Tier::Pill));
    // The line that did not change keeps Daylight's name.
    assert_eq!(
        row(&model, "dock.frame.margin.bottom").meta.text(),
        "Daylight"
    );
}

#[test]
fn step_2_8_the_items_of_the_dock() {
    let model = model(false, "daylight-copy");
    // `Border color` is a dead lever (the border has no width): the short list leaves it out.
    assert_eq!(
        lines(&model, &ITEMS),
        [
            line("Radius", "Default", "⛓ Default radius"),
            line("Icon size", "35 px", "Daylight"),
            line("Between items", "6 px", "Daylight"),
            line("Inner padding", "4 px", "Daylight"),
            line("Background color", "#ede0d3de", "Daylight · Custom"),
            line("Border width", "0 px", ""),
            line("Shadow color", "Border at 54 %", "Daylight"),
        ]
    );
}

#[test]
fn step_2_9_the_attention_color_is_daylights_and_not_custom() {
    let model = model(false, "daylight-copy");
    let attention = row(&model, "palette.primary.200");
    assert_eq!(attention.label, "Attention");
    assert_eq!(attention.reading.text, "#f8ceca");
    assert_eq!(attention.meta.text(), "Daylight");
}

#[test]
fn step_2_10_a_typed_primary_step_is_custom_and_belongs_to_the_copy() {
    let mut model = model(false, "daylight-copy");
    write(&mut model, &[("palette.primary.200", "#ffd27a")]);
    let attention = row(&model, "palette.primary.200");
    assert_eq!(attention.reading.text, "#ffd27a");
    assert_eq!(attention.meta.text(), "Custom");
    assert_eq!(attention.provenance.author, Author::Copy);
}

#[test]
fn step_3_3_why_this_value_has_what_it_needs() {
    let model = model(false, "daylight-copy");
    let border = row(&model, "dock.frame.border.color");
    assert_eq!(border.provenance.author_name, "Daylight");
    assert!(matches!(border.provenance.author, Author::Base { ref doc, .. } if doc == "daylight"));
    assert_eq!(
        border.reading.detail.as_deref(),
        Some("Raised #ffffff26 at Border opacity (23 %)")
    );
    // The registry's own formula, read on the same document: the accent at the border opacity.
    let default = &model
        .registry()
        .param("dock.frame.border.color")
        .unwrap()
        .default;
    let input = model.look_input();
    let formula = read_value(
        model.registry(),
        input.stacked(),
        "dock.frame.border.color",
        default,
    );
    assert_eq!(formula.text, "Primary at 23 %");
    assert_eq!(
        formula.detail.as_deref(),
        Some("Primary #e78b84 at Border opacity (23 %)")
    );
}

#[test]
fn step_3_4_following_the_accent_again_reads_accent_at_the_border_opacity() {
    // In a copy, "follow" removes the key: the line is the registry's again.
    let mut model = model(false, "daylight-copy");
    let mut values = model.theme().values().clone();
    values.remove("dock.frame.border.color");
    model.theme_mut().set_values(values);
    let border = row(&model, "dock.frame.border.color");
    assert_eq!(border.reading.text, "Primary at 23 %");
    assert_eq!(border.provenance.author, Author::Registry);
    assert_eq!(border.mark, RowMark::Unsaved, "removed since the last save");
    assert!(border.inherited);
}

#[test]
fn step_4_2_a_layer_on_top_signs_what_it_writes() {
    let model = model(true, "daylight-copy");
    let input = model.look_input();
    assert_eq!(input.layers_on_top(), [("frosted-dock", "Frosted dock")]);
    assert_eq!(
        lines(&model, &DOCK)[2..4],
        [
            line("Tint color", "Surface at 35 %", "▤ Frosted dock"),
            line("Border color", "Primary at 45 %", "▤ Frosted dock"),
        ]
    );
    // Step 4.3: the Background part of the Dock.
    let background = [
        "dock.background.material",
        "dock.background.blur-radius",
        "dock.background.color",
        "dock.background.grain.opacity",
        "dock.background.grain.size",
    ];
    assert_eq!(
        lines(&model, &background),
        [
            line("Material", "Thin", "⛓ Shared background"),
            line("Tint color", "Surface at 35 %", "▤ Frosted dock"),
            line("Glass grain", "14 %", "▤ Frosted dock"),
            line("Grain scale", "88 px", "⛓ Shared background"),
        ],
        "Blur radius needs Blur or Glass: it is a dead lever, left out"
    );
    // The control of a masked line is not dashed: the value on screen is the layer's.
    assert!(!row(&model, "dock.background.color").inherited);
}

#[test]
fn step_4_5_the_layer_edited_signs_its_own_keys_and_its_base() {
    let mut model = model(true, "frosted-dock");
    let input = model.look_input();
    assert!(
        input.layers_on_top().is_empty(),
        "a layer is not above itself"
    );
    let grain = row(&model, "dock.background.grain.opacity");
    assert_eq!(grain.provenance.author, Author::Copy);
    assert_eq!(grain.provenance.author_name, "Frosted dock");
    assert_eq!(grain.reading.text, "14 %");
    write(&mut model, &[("dock.background.grain.opacity", "0.28")]);
    let grain = row(&model, "dock.background.grain.opacity");
    assert_eq!(
        (grain.reading.text.as_str(), grain.mark),
        ("28 %", RowMark::Unsaved)
    );
}

// ---------------------------------------------------------------------------------------------
// Values in words
// ---------------------------------------------------------------------------------------------

#[test]
fn a_999px_radius_reads_pill_and_stays_custom_while_the_tier_is_not_custom() {
    let mut model = model(false, "daylight-copy");
    write(&mut model, &[("dock.frame.radius.top-left", "999px")]);
    let literal = row(&model, "dock.frame.radius.top-left");
    assert_eq!(literal.reading.text, "Pill");
    assert_eq!(literal.reading.tier, None);
    assert_eq!(literal.meta.text(), "Custom");
    write(
        &mut model,
        &[("dock.frame.radius.top-left", "{shape.radius-pill}")],
    );
    let tier = row(&model, "dock.frame.radius.top-left");
    assert_eq!(tier.reading.text, "Pill");
    assert_eq!(tier.reading.tier, Some(Tier::Pill));
    assert!(tier.meta.is_empty());
}

#[test]
fn no_row_of_daylight_reads_as_raw_css() {
    let model = model(true, "daylight-copy");
    let input = model.look_input();
    let mut rows = 0;
    for param in model.registry().params() {
        if param.document != "theme" {
            continue;
        }
        let Some(row) = build_row(&input, &param.id) else {
            continue;
        };
        rows += 1;
        let text = &row.reading.text;
        if matches!(
            param.kind.as_str(),
            "color" | "length" | "number" | "duration" | "bool" | "enum" | "material"
        ) {
            assert!(
                !text.contains("color-mix") && !text.contains('{') && !text.contains("calc("),
                "{}: {text}",
                param.id
            );
        }
    }
    assert!(rows > 400, "the whole Theme has rows: {rows}");
}

#[test]
fn homonyms_in_one_list_take_the_name_of_their_node() {
    let model = model(false, "daylight-copy");
    let ids = [
        "dock.modules.applications.indicators.focus.color",
        "dock.modules.applications.indicators.open-window.color",
        "dock.modules.applications.indicators.focus.width",
    ];
    let labels: Vec<String> = lines(&model, &ids).into_iter().map(|line| line.0).collect();
    assert_eq!(labels, ["Focus color", "Open window color", "Width"]);
}

// ---------------------------------------------------------------------------------------------
// Dead levers
// ---------------------------------------------------------------------------------------------

#[test]
fn dead_levers_say_why_in_the_registry_words() {
    let mut model = model(false, "daylight-copy");
    let words = |model: &SettingsModel, id: &str| {
        dead_lever(&model.look_input(), id).map(|reason| reason.words())
    };
    // Thin popups, Windows Blur dock: no blur radius to set.
    assert_eq!(
        words(&model, "surfaces.flyout.background.blur-radius").as_deref(),
        Some("Needs Blur or Glass")
    );
    assert_eq!(
        words(&model, "dock.background.blur-radius").as_deref(),
        Some("Needs Blur or Glass")
    );
    // A border that is not drawn has no color.
    assert_eq!(
        words(&model, "dock.items.border.color").as_deref(),
        Some("Border width is 0")
    );
    assert_eq!(words(&model, "dock.frame.border.color"), None);
    let reason = dead_lever(&model.look_input(), "dock.background.blur-radius").unwrap();
    assert_eq!(
        reason.applies_only_when().as_deref(),
        Some("Applies only when Material is Blur or Glass")
    );
    // Choosing Custom Blur for the shared background wakes the Dock's lever.
    write(&mut model, &[("shell.background.material", "blur")]);
    assert_eq!(words(&model, "dock.background.blur-radius"), None);
    // The density selector is an orphan that serves as a decision.
    assert_eq!(words(&model, "density.preset"), None);
}

#[test]
fn an_orphan_is_unused_and_a_short_list_does_not_show_it() {
    let model = model(false, "daylight-copy");
    let orphan = model
        .registry()
        .params()
        .iter()
        .find(|param| {
            param.document == "theme" && param.status == "orphan" && param.id != "density.preset"
        })
        .expect("an orphan parameter");
    assert_eq!(
        dead_lever(&model.look_input(), &orphan.id),
        Some(DeadReason::Unused)
    );
    let input = model.look_input();
    assert!(build_rows(&input, &[orphan.id.as_str()]).is_empty());
}

// ---------------------------------------------------------------------------------------------
// The twelve states of the Row anatomy board
// ---------------------------------------------------------------------------------------------

#[test]
fn the_row_anatomy_board_has_twelve_states_and_eight_of_them_are_data() {
    // 1. Rest: inherited, dashed, the source once.
    let mut model = model(false, "daylight-copy");
    let rest = row(&model, "dock.background.grain.opacity");
    assert!(rest.inherited);
    assert_eq!(rest.meta.text(), "⛓ Shared background");
    assert_eq!(rest.mark, RowMark::None);
    assert_eq!(rest.reading.text, "0 %");
    // 2-5. Hover, Focus, During the gesture, Just after the gesture: the view's, the row is Rest's.
    for state in [
        "Hover",
        "Focus",
        "During the gesture",
        "Just after the gesture",
    ] {
        assert_eq!(
            row(&model, "dock.background.grain.opacity"),
            rest,
            "{state}"
        );
    }
    // 6. Written here, unsaved: the diamond; Custom once the sentence after the gesture is gone.
    write(&mut model, &[("dock.background.grain.opacity", "0.82")]);
    let unsaved = row(&model, "dock.background.grain.opacity");
    assert_eq!(unsaved.mark, RowMark::Unsaved);
    assert_eq!(unsaved.reading.text, "82 %");
    assert_eq!(unsaved.meta.text(), "Custom");
    assert!(!unsaved.inherited);
    // 7. Written here, saved: the disc; Custom stays.
    let saved_values = model.theme().values().clone();
    let saved = {
        let input = loof_settings_model::theme_editor::look::LookInput::new(
            model.registry(),
            &saved_values,
            &saved_values,
        );
        build_row(&input, "dock.background.grain.opacity").unwrap()
    };
    assert_eq!(saved.mark, RowMark::Changed);
    assert_eq!(saved.meta.text(), "Custom");
    // 8. Linked to a step: the card is chosen, the value reads Pill, no Custom.
    write(
        &mut model,
        &[("dock.frame.radius.top-left", "{shape.radius-pill}")],
    );
    let step = row(&model, "dock.frame.radius.top-left");
    assert_eq!(step.reading.text, "Pill");
    assert_eq!(step.provenance.step, Some(Tier::Pill));
    assert_eq!(
        step.tiers.as_ref().and_then(|set| set.current),
        Some(Tier::Pill)
    );
    assert!(step.meta.is_empty());
    // 9. Detached: Custom, once, on the source line.
    write(
        &mut model,
        &[("modules.bat.chip.background.color", "#cc3355")],
    );
    let detached = row(&model, "modules.bat.chip.background.color");
    assert_eq!(detached.reading.text, "#cc3355");
    assert!(detached.provenance.detached);
    assert_eq!(detached.meta.text(), "Custom");
    // 10. Written by the base: its name, once.
    let base = row(&model, "dock.background.color");
    assert_eq!(base.meta.text(), "Daylight");
    assert_eq!(base.mark, RowMark::None);
    // 11. Written by a layer: ▤ and its name, once.
    let layered = self::model(true, "daylight-copy");
    assert_eq!(
        row(&layered, "dock.background.color").meta.text(),
        "▤ Frosted dock"
    );
    // 12. Dead lever: a row with its reason, which Every value shows in From.
    let dead = row(&model, "dock.background.blur-radius");
    assert_eq!(
        dead.dead.map(|reason| reason.words()).as_deref(),
        Some("Needs Blur or Glass")
    );
}

// ---------------------------------------------------------------------------------------------
// The input
// ---------------------------------------------------------------------------------------------

#[test]
fn the_input_is_the_edited_document_in_its_composition() {
    let model = model(true, "daylight-copy");
    let input = model.look_input();
    assert_eq!(input.document_name(), "Daylight copy");
    assert_eq!(
        input.source().map(|source| source.id.as_str()),
        Some("daylight")
    );
    assert!(!input.is_built_in() && !input.is_layer());
    // What the shell draws: the layer over the copy.
    assert_eq!(
        input.effective("dock.frame.border.color").as_deref(),
        Some("color-mix(in srgb, {palette.primary.500} 45%, transparent)")
    );
    let shipped = self::model(true, "daylight");
    assert!(shipped.look_input().is_built_in());
    // Without a library the input still works: a bare document.
    let values = Values::new();
    let bare =
        loof_settings_model::theme_editor::look::LookInput::new(model.registry(), &values, &values);
    assert_eq!(
        provenance(&bare, "dock.items.icon-size").author,
        Author::Registry
    );
}
