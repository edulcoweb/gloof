//! `Your changes`: what differs from what gloof ships, by object, on the real registry and with
//! no window — the mark of a row, `Reset` on a line and `Reset`.

use loof_settings_model::carve::Selection;
use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::options::Target;
use loof_settings_model::theme_editor::look::{
    AS_IT_SHIPS, RESET_TO_THE_THEME, RowMark, WhyAction, apply_why_action, build_row,
};
use loof_settings_model::your_changes::{Group, Place, YourChanges};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: ObjectKind = ObjectKind::Dock;
const ACCENT: &str = "palette.primary.500";
const ICON_SIZE: &str = "dock.items.icon-size";
const BODY_TEXT: &str = "palette.text.default";
const OPACITY: &str = "dock.background.grain.opacity";

/// One Dock `main` the user made thicker than all the Docks, all the Docks thicker than gloof ships,
/// and the Launcher turned on.
fn config() -> Value {
    json!({
        "version": 9,
        "defaults": { "dock": { "thickness": 96 } },
        "launcher": { "enabled": true, "shortcut": "Alt+Space" },
        "surface": [
            { "type": "dock", "name": "main", "edge": "bottom", "thickness": 120,
              "start": [], "center": ["applications"], "end": [] },
            { "type": "dock", "name": "side", "edge": "left",
              "start": [], "center": [], "end": [] }
        ]
    })
}

/// Nord as gloof ships it, with two changes of the user's (the accent, the Dock's icon size) and a
/// body text of the user's; Daylight, a light Theme, untouched; Gloof; a layer of `main` that holds
/// one value.
fn appearance() -> Value {
    json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "nord",
            "active_layers": ["main-look"],
            "layer_targets": { "main-look": ["main"] },
            "themes": [
                { "id": "nord", "name": "Nord", "kind": "base",
                  "provenance": { "source": "bundled" },
                  "original": { "name": "Nord", "values": {
                      ACCENT: "#88c0d0", BODY_TEXT: "#d8dee9", "palette.plane.surface": "#2e3440" } },
                  "values": {
                      ACCENT: "#ca90d3", BODY_TEXT: "#eeeeee", "palette.plane.surface": "#2e3440",
                      ICON_SIZE: "48px" } },
                { "id": "daylight", "name": "Daylight", "kind": "base",
                  "provenance": { "source": "bundled" },
                  "original": { "name": "Daylight", "values": { "palette.plane.surface": "#ffffff" } },
                  "values": { "palette.plane.surface": "#ffffff" } },
                { "id": "gloof", "name": "Gloof", "kind": "base",
                  "provenance": { "source": "bundled" },
                  "original": { "name": "Gloof", "values": {} },
                  "values": {} },
                { "id": "main-look", "name": "main", "kind": "layer", "revision": "rev-l",
                  "values": { OPACITY: "0.5" } }
            ],
            "stack": [],
            "composed_values": {}
        }
    })
}

fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: config(),
            registry: loof_registry::Registry.to_json(),
            appearance: appearance(),
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document("nord").expect("the document");
    model
}

fn settings_of(changes: &YourChanges, group: &Group) -> Vec<String> {
    changes
        .changes
        .iter()
        .filter(|change| change.group == *group)
        .map(|change| change.id.clone())
        .collect()
}

fn main_dock() -> Group {
    Group::Instance {
        kind: DOCK,
        name: "main".into(),
    }
}

#[test]
fn a_theme_setting_is_changed_when_it_is_not_what_gloof_ships_for_the_active_theme() {
    let model = model();
    let changes = model.your_changes();
    assert_eq!(changes.theme_name, "Nord");
    assert!(changes.theme_shipped);
    // The accent and the body text of the whole Theme; the surface is the shipped one.
    let theme = settings_of(&changes, &Group::Theme);
    assert!(theme.contains(&ACCENT.to_owned()), "{theme:?}");
    assert!(theme.contains(&BODY_TEXT.to_owned()));
    assert!(!theme.contains(&"palette.plane.surface".to_owned()));
    // A key of the Docks in the Theme is the Docks'; a value of the layer of `main` is `main`'s.
    assert_eq!(settings_of(&changes, &Group::Kind(DOCK))[0], ICON_SIZE);
    assert!(settings_of(&changes, &main_dock()).contains(&OPACITY.to_owned()));
    let accent = changes
        .changes
        .iter()
        .find(|change| change.id == ACCENT)
        .unwrap();
    assert_eq!(accent.value.swatch.as_deref(), Some("#ca90d3"));
    assert_eq!(accent.shipped.swatch.as_deref(), Some("#88c0d0"));
    assert!(!accent.unsaved, "saved");
    assert_eq!(
        accent.place,
        Place::Theme {
            doc: DocKey::Theme,
            key: ACCENT.into()
        }
    );
}

#[test]
fn an_option_is_changed_when_it_differs_from_what_it_inherits_and_its_place_is_not_a_change() {
    let model = model();
    let changes = model.your_changes();
    // All the Docks against the product, `main` against all the Docks; `side`'s edge is its place.
    let all = settings_of(&changes, &Group::Kind(DOCK));
    assert!(
        all.contains(&"dock.defaults.thickness".to_owned()),
        "{all:?}"
    );
    assert!(settings_of(&changes, &main_dock()).contains(&"dock.thickness".to_owned()));
    assert!(
        settings_of(
            &changes,
            &Group::Instance {
                kind: DOCK,
                name: "side".into()
            }
        )
        .is_empty()
    );
    // The Launcher, turned on with a shortcut.
    assert_eq!(
        settings_of(&changes, &Group::Launcher),
        ["launcher.enabled", "launcher.shortcut"]
    );
    // The groups come in the order of the page: all the Docks, each Dock, …, the Launcher, the Theme.
    let titles: Vec<&str> = changes
        .titles
        .iter()
        .map(|(_, title)| title.as_str())
        .collect();
    assert_eq!(titles.first(), Some(&"All docks"));
    assert_eq!(titles.last(), Some(&"Theme"));
    assert!(titles.contains(&"Launcher"));
}

#[test]
fn a_change_is_unsaved_until_it_is_saved_and_the_row_says_it_with_its_dot() {
    let mut model = model();
    // The dot of the rows: the accent is the user's (info), the surface is the shipped one.
    {
        let input = model.look_input();
        assert_eq!(build_row(&input, ACCENT).unwrap().mark, RowMark::Changed);
        assert_eq!(
            build_row(&input, "palette.plane.surface").unwrap().mark,
            RowMark::None
        );
    }
    model
        .write_look(&DocKey::Theme, "palette.primary.300", "#123456")
        .unwrap();
    let changes = model.your_changes();
    let written = changes
        .changes
        .iter()
        .find(|change| change.id == "palette.primary.300")
        .expect("the new change");
    assert!(written.unsaved);
    let input = model.look_input();
    assert_eq!(
        build_row(&input, "palette.primary.300").unwrap().mark,
        RowMark::Unsaved
    );
}

#[test]
fn reset_on_a_line_brings_back_what_gloof_ships_as_an_unsaved_change() {
    let mut model = model();
    let place = |changes: &YourChanges, id: &str, group: &Group| {
        changes
            .changes
            .iter()
            .find(|change| change.id == id && change.group == *group)
            .unwrap()
            .place
            .clone()
    };
    let changes = model.your_changes();
    model
        .reset_change(&place(&changes, ACCENT, &Group::Theme))
        .unwrap();
    assert_eq!(
        model.theme().values().get(ACCENT).map(String::as_str),
        Some("#88c0d0")
    );
    assert!(model.theme().is_dirty(), "unsaved, Discard undoes it");
    model
        .reset_change(&place(&changes, ICON_SIZE, &Group::Kind(DOCK)))
        .unwrap();
    assert!(!model.theme().values().contains_key(ICON_SIZE));
    model
        .reset_change(&place(&changes, OPACITY, &main_dock()))
        .unwrap();
    assert!(model.layer_values("main-look").is_empty());
    // `main` inherits its thickness from all the Docks again.
    let thickness = place(&changes, "dock.thickness", &main_dock());
    assert_eq!(
        thickness,
        Place::Config {
            target: Target::Instance(DOCK, "main".into()),
            key: "thickness".into()
        }
    );
    model.reset_change(&thickness).unwrap();
    assert!(
        model.config().draft()["surface"][0]
            .get("thickness")
            .is_none()
    );
    model
        .reset_change(&place(&changes, "launcher.shortcut", &Group::Launcher))
        .unwrap();
    assert!(model.config().draft()["launcher"].get("shortcut").is_none());
    let after = model.your_changes();
    for id in [ACCENT, ICON_SIZE, OPACITY, "launcher.shortcut"] {
        assert!(after.changes.iter().all(|change| change.id != id), "{id}");
    }
    // What stays: the defaults of the Docks, the body text, the Launcher turned on.
    assert!(
        settings_of(&after, &Group::Kind(DOCK)).contains(&"dock.defaults.thickness".to_owned())
    );
    // Discard brings everything back.
    model.discard_all();
    assert_eq!(model.your_changes(), changes);
}

#[test]
fn reset_appearance_takes_the_theme_back_and_keeps_the_configuration() {
    let mut model = model();
    model.reset_appearance().unwrap();
    let changes = model.your_changes();
    assert!(
        changes
            .changes
            .iter()
            .all(|change| matches!(change.place, Place::Config { .. } | Place::Launcher { .. })),
        "{changes:?}"
    );
    assert!(!model.active_layers().contains(&"main-look".to_owned()));
    assert!(
        settings_of(&changes, &Group::Kind(DOCK)).contains(&"dock.defaults.thickness".to_owned())
    );
    assert_eq!(settings_of(&changes, &Group::Launcher).len(), 2);
}

#[test]
fn reset_everything_takes_the_configuration_gloof_ships_and_the_gloof_theme() {
    let mut model = model();
    let shipped = json!({
        "version": 1,
        "hide_taskbar": true,
        "surface": [
            { "type": "bar", "name": "bar", "edge": "top", "start": [], "center": [], "end": [] },
            { "type": "dock", "name": "dock", "edge": "bottom", "start": [],
              "center": ["applications"], "end": [] }
        ]
    });
    model.reset_everything(&shipped).unwrap();
    let draft = model.config().draft();
    assert_eq!(draft["version"], 9, "the version of the file stays");
    assert_eq!(draft["surface"], shipped["surface"]);
    assert!(draft.get("launcher").is_none());
    assert_eq!(model.active_theme_id(), Some("gloof"));
    assert!(model.active_layers().is_empty());
    assert!(
        model.your_changes().is_empty(),
        "{:?}",
        model.your_changes()
    );
    // Nothing is saved: Discard brings it all back.
    model.discard_all();
    assert_eq!(model.active_theme_id(), Some("nord"));
    assert_eq!(model.config().draft(), &config());
}

// -- `Reset to the Theme` ------------------------------------------------------------------

fn theme_reset(model: &SettingsModel, id: &str) -> Option<WhyAction> {
    model
        .why_at(&Selection::root(), id)
        .expect("a why")
        .actions
        .into_iter()
        .find(|action| matches!(action, WhyAction::ResetToTheme { .. }))
}

#[test]
fn why_this_value_resets_a_setting_to_what_the_theme_ships_in_one_step() {
    let mut model = model();
    let action = theme_reset(&model, BODY_TEXT).expect("the body text differs from Nord");
    assert_eq!(
        action,
        WhyAction::ResetToTheme {
            value: Some("#d8dee9".to_owned())
        }
    );
    assert_eq!(action.label(), RESET_TO_THE_THEME);
    // The chain says what it gives, second, once.
    let why = model.why_at(&Selection::root(), BODY_TEXT).unwrap();
    assert_eq!(why.chain[1].label, AS_IT_SHIPS, "{why:?}");
    assert!(why.chain[1].value.contains("d8dee9"), "{why:?}");
    assert!(why.chain.len() <= 4);
    let next = apply_why_action(&model.look_input_at(&Selection::root()), BODY_TEXT, &action)
        .expect("a write");
    model.set_look_draft(&DocKey::Theme, next);
    assert_eq!(
        model.theme().values().get(BODY_TEXT).map(String::as_str),
        Some("#d8dee9")
    );
    // The value is the Theme's again: the action is gone, and the line is no change any more.
    assert_eq!(theme_reset(&model, BODY_TEXT), None);
    assert!(!settings_of(&model.your_changes(), &Group::Theme).contains(&BODY_TEXT.to_owned()));
    // The surface is what Nord ships: nothing to offer.
    assert_eq!(theme_reset(&model, "palette.plane.surface"), None);
}

#[test]
fn a_key_the_theme_ships_and_the_user_took_out_comes_back() {
    let mut model = model();
    let mut values = model.theme().values().clone();
    values.remove("palette.plane.surface");
    model.set_look_draft(&DocKey::Theme, values);
    assert_eq!(
        theme_reset(&model, "palette.plane.surface"),
        Some(WhyAction::ResetToTheme {
            value: Some("#2e3440".to_owned())
        })
    );
}

#[test]
fn a_value_the_theme_does_not_ship_is_taken_back_by_the_action_that_already_removes_it() {
    let model = model();
    // Nord writes no icon size as it ships: the first action of Why removes the key, which is the
    // same gesture; it is not offered twice.
    let why = model.why_at(&Selection::root(), ICON_SIZE).expect("a why");
    assert!(!why.actions.is_empty(), "{why:?}");
    assert!(
        why.actions
            .iter()
            .all(|action| !matches!(action, WhyAction::ResetToTheme { .. })),
        "{why:?}"
    );
}

#[test]
fn a_copy_resets_to_the_theme_it_copies_and_a_theme_of_the_user_has_no_reset() {
    let mut appearance = appearance();
    let themes = appearance["library"]["themes"].as_array_mut().unwrap();
    themes.push(json!({ "id": "mine", "name": "My Nord", "kind": "base",
        "provenance": { "source": "duplicate", "item": "nord" },
        "values": { BODY_TEXT: "#ffffff" } }));
    themes.push(json!({ "id": "own", "name": "Mine", "kind": "base",
        "values": { BODY_TEXT: "#ffffff" } }));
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
    model.open_document("mine").expect("the copy");
    assert_eq!(
        theme_reset(&model, BODY_TEXT),
        Some(WhyAction::ResetToTheme {
            value: Some("#d8dee9".to_owned())
        }),
        "a copy compares with the Theme it copies"
    );
    model.open_document("own").expect("the user's Theme");
    assert_eq!(theme_reset(&model, BODY_TEXT), None, "no Theme as it ships");
}

#[test]
fn an_object_or_a_part_resets_to_the_theme_in_one_draft_with_its_count() {
    let mut model = model();
    // The palette: the accent and the body text of the user's.
    let (next, count) = model
        .theme_reset_under(&DocKey::Theme, "palette")
        .expect("two values differ from Nord");
    assert_eq!(count, 2);
    assert_eq!(next.get(ACCENT).map(String::as_str), Some("#88c0d0"));
    assert_eq!(next.get(BODY_TEXT).map(String::as_str), Some("#d8dee9"));
    assert_eq!(
        next.get(ICON_SIZE).map(String::as_str),
        Some("48px"),
        "not under the palette"
    );
    // All the Docks: the icon size Nord does not write leaves the Theme.
    let (next, count) = model
        .theme_reset_under(&DocKey::Theme, "dock")
        .expect("the icon size");
    assert_eq!(count, 1);
    assert!(!next.contains_key(ICON_SIZE));
    model.set_look_draft(&DocKey::Theme, next);
    assert_eq!(model.theme_reset_under(&DocKey::Theme, "dock"), None);
    // The own look of an object is no Theme: nothing to reset there.
    assert_eq!(
        model.theme_reset_under(&DocKey::Layer("main-look".into()), "dock"),
        None
    );
}

#[test]
fn the_reset_sheet_never_promises_a_theme_of_the_user_as_it_ships() {
    use loof_settings_model::your_changes::ResetChoice;
    assert!(
        ResetChoice::Appearance
            .sentence("Nord", true)
            .contains("as it ships")
    );
    let mine = ResetChoice::Appearance.sentence("Mine", false);
    assert!(!mine.contains("as it ships"), "{mine}");
    assert!(mine.contains("Mine"));
}
