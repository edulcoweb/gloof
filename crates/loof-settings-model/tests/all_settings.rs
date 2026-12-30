//! `All settings`: the places and their tree, the rows of a place, `Why this value` of a value
//! written at several sources, the `Layers` view, `Your changes` by layer and where `Search settings`
//! lands, on the real registry and with no window.

use loof_settings_model::all_settings::{
    AllRow, DEFAULT_WORDS, LAYERS_SENTENCE, LayerKind, Place, Source, WHERE_DEPTH,
    all_settings_tree, back_words, count_rows, help_of,
};
use loof_settings_model::carve::{config_module_type, placed_module};
use loof_settings_model::goto::{GotoGroup, GotoTarget, entries};
use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::nav::{NoSource, ObjectKind};
use loof_settings_model::theme_editor::look::{
    EveryChips, IN_A_DOCK, IN_A_STATUS_BAR, every_rows_in,
};
use loof_settings_model::your_changes::Place as ChangePlace;
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: ObjectKind = ObjectKind::Dock;
const ACCENT: &str = "palette.primary.500";
const ICON_SIZE: &str = "dock.items.icon-size";

/// Two Docks, `main` and `side`, a Bar with a clock.
fn config() -> Value {
    json!({
        "version": 9,
        "defaults": { "dock": { "thickness": 96 } },
        "surface": [
            { "type": "bar", "name": "top", "edge": "top",
              "start": [], "center": ["datetime"], "end": [] },
            { "type": "dock", "name": "main", "edge": "bottom", "thickness": 120,
              "start": [], "center": ["applications"], "end": [] },
            { "type": "dock", "name": "side", "edge": "left",
              "start": [], "center": [], "end": [] }
        ]
    })
}

/// Nord as gloof ships it, with the user's icon size and accent; a layer `wide` on all the Docks
/// that writes the icon size too; the own look of `main` that writes it once more.
fn appearance() -> Value {
    json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "nord",
            "active_layers": ["wide", "main-look"],
            "layer_targets": { "wide": ["type:dock"], "main-look": ["main"] },
            "themes": [
                { "id": "nord", "name": "Nord", "kind": "base",
                  "provenance": { "source": "bundled" },
                  "original": { "name": "Nord", "values": { ACCENT: "#88c0d0", ICON_SIZE: "38px" } },
                  "values": { ACCENT: "#ca90d3", ICON_SIZE: "48px" } },
                { "id": "gloof", "name": "Gloof", "kind": "base",
                  "provenance": { "source": "bundled" },
                  "original": { "name": "Gloof", "values": {} },
                  "values": {} },
                { "id": "wide", "name": "Wide dock", "kind": "layer", "revision": "rev-w",
                  "values": { ICON_SIZE: "44px" } },
                { "id": "main-look", "name": "main", "kind": "layer", "revision": "rev-l",
                  "values": { ICON_SIZE: "52px", "dock.background.grain.opacity": "0.5" } }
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

fn main_dock() -> Place {
    Place::Instance {
        kind: DOCK,
        name: "main".into(),
    }
}

#[test]
fn the_tree_on_the_left_never_goes_deeper_than_three_levels() {
    let model = model();
    let tree = model.all_settings_where(&Place::Everywhere);
    assert!(tree.iter().all(|item| item.depth < WHERE_DEPTH));
    let labels: Vec<&str> = tree.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(
        labels[..3],
        ["Your changes", "Layers", "Everywhere"],
        "the views and the whole Theme first"
    );
    for title in ["Bars", "Docks", "Modules", "More"] {
        let item = tree.iter().find(|item| item.label == title).expect(title);
        assert!(item.place.is_none(), "{title} is a title, not a place");
    }
    let places: Vec<&Place> = tree.iter().filter_map(|item| item.place.as_ref()).collect();
    assert!(places.contains(&&Place::All(DOCK)));
    assert!(places.contains(&&main_dock()));
    assert!(
        places.contains(&&Place::ModuleType("datetime".into())),
        "a placed module type"
    );
    assert!(places.contains(&&Place::Launcher) && places.contains(&&Place::Popups));
    // `Your changes` comes first; the tree counts nothing (owner's review of the redesign).
    assert_eq!(tree[0].place, Some(Place::Changes));
    // A module type no object holds stays in the tree while it is the place shown.
    let battery = Place::ModuleType("battery".into());
    assert!(
        model
            .all_settings_where(&battery)
            .iter()
            .any(|item| item.place.as_ref() == Some(&battery))
    );
}

#[test]
fn a_place_lists_its_configuration_then_its_theme_keys_by_part() {
    let model = model();
    let tree = all_settings_tree(model.registry());
    let rows = model.place_rows(&Place::All(DOCK), &tree, "");
    let ids: Vec<&str> = rows.iter().filter_map(AllRow::id).collect();
    assert!(ids.contains(&ICON_SIZE), "a Theme key of the Docks");
    assert!(
        ids.iter().any(|id| id.ends_with("thickness")),
        "a configuration row of the Docks"
    );
    let first_theme = rows
        .iter()
        .position(|row| matches!(row, AllRow::Theme(_)))
        .unwrap();
    let last_config = rows
        .iter()
        .rposition(|row| matches!(row, AllRow::Config(_)))
        .unwrap();
    assert!(last_config < first_theme, "the configuration first");
    assert!(matches!(rows[0], AllRow::Group(_)), "under a title");
    // A setting with no effect here stays, with its reason.
    assert!(
        rows.iter()
            .any(|row| matches!(row, AllRow::Theme(line) if line.row.dead.is_some())),
        "a greyed row with its reason"
    );
    // The whole Theme: the palette, no Dock key.
    let everywhere = model.place_rows(&Place::Everywhere, &tree, "");
    let ids: Vec<&str> = everywhere.iter().filter_map(AllRow::id).collect();
    assert!(ids.contains(&ACCENT));
    assert!(!ids.contains(&ICON_SIZE));
    // The filter narrows the list; the views have none.
    let filtered = model.place_rows(&Place::All(DOCK), &tree, "icon size");
    assert!(
        filtered
            .iter()
            .filter_map(AllRow::id)
            .any(|id| id == ICON_SIZE)
    );
    assert!(filtered.len() < rows.len());
    assert!(model.place_rows(&Place::Layers, &tree, "").is_empty());
}

#[test]
fn the_help_of_a_row_is_its_description_in_plain_words() {
    let model = model();
    let registry = model.registry();
    let help = help_of(registry, ICON_SIZE).expect("a simple setting has its help");
    assert!(!help.is_empty());
    for param in registry.params() {
        if let Some(help) = help_of(registry, &param.id) {
            assert!(
                loof_settings_model::all_settings::plain_words(help),
                "{}: {help}",
                param.id
            );
        }
    }
}

#[test]
fn why_this_value_stacks_the_sources_from_the_winner_to_gloofs_default() {
    let mut model = model();
    // The layer is switched off: it would write the value, it does not.
    assert!(model.switch_layer("wide", false));
    let stack = model.why_stack(&main_dock(), ICON_SIZE).expect("the stack");
    let lines: Vec<(&str, Option<&str>, bool, bool)> = stack
        .lines
        .iter()
        .map(|line| {
            (
                line.label.as_str(),
                line.value.as_ref().map(|value| value.text.as_str()),
                line.used,
                line.off,
            )
        })
        .collect();
    assert_eq!(lines[0].0, "This dock only");
    assert!(lines[0].2, "the own look of the Dock wins");
    assert_eq!(lines[1].0, "Layer Wide dock");
    assert!(lines[1].3 && !lines[1].2, "off, not used");
    assert_eq!(lines[2].0, "All docks", "the user's change of the Theme");
    assert_eq!(lines[3].0, "Theme Nord");
    assert_eq!(lines.last().unwrap().0, DEFAULT_WORDS);
    assert_eq!(stack.lines.iter().filter(|line| line.used).count(), 1);
    // `Reset to…` on every lower line that has a value and is on; never on the winner or one off.
    assert!(stack.lines[0].reset.is_none());
    assert!(stack.lines[1].reset.is_none());
    assert!(
        stack.lines[2]
            .reset
            .as_deref()
            .is_some_and(|words| words.starts_with("Reset to "))
    );
    assert!(stack.lines[3].reset.is_some());
    // `Reset to` on the user's change: the own look of the Dock no longer writes it.
    model
        .reset_to(&main_dock(), ICON_SIZE, &Source::Change)
        .unwrap();
    assert!(!model.layer_values("main-look").contains_key(ICON_SIZE));
    let stack = model.why_stack(&main_dock(), ICON_SIZE).unwrap();
    assert_eq!(stack.used().unwrap().source, Source::Change);
    // `Reset to` the Theme: the Theme takes back what gloof ships.
    model
        .reset_to(&main_dock(), ICON_SIZE, &Source::Theme)
        .unwrap();
    assert_eq!(
        model.theme().values().get(ICON_SIZE).map(String::as_str),
        Some("38px")
    );
    let stack = model.why_stack(&main_dock(), ICON_SIZE).unwrap();
    assert_eq!(stack.used().unwrap().source, Source::Theme);
    assert!(stack.lines.iter().all(|line| line.source != Source::Change));
    // `Reset to` gloof's default: the Theme no longer holds the key.
    model
        .reset_to(&main_dock(), ICON_SIZE, &Source::Default)
        .unwrap();
    assert!(!model.theme().values().contains_key(ICON_SIZE));
    // Nord ships the key and the Theme no longer holds it: the change is the value, it
    // reads gloof's default, and `Reset to…` on the Theme brings back what Nord ships. gloof's
    // default has nothing to bring back.
    let stack = model.why_stack(&main_dock(), ICON_SIZE).unwrap();
    let change = stack.used().expect("a line is used");
    assert_eq!(change.source, Source::Change);
    assert!(change.value.is_some(), "the default the change reads");
    let theme = stack
        .lines
        .iter()
        .find(|line| line.source == Source::Theme)
        .unwrap();
    assert!(theme.reset.is_some(), "{stack:?}");
    let default = stack.lines.last().unwrap();
    assert_eq!(default.source, Source::Default);
    assert!(default.reset.is_none(), "{stack:?}");
    model
        .reset_to(&main_dock(), ICON_SIZE, &Source::Theme)
        .unwrap();
    assert_eq!(
        model.theme().values().get(ICON_SIZE).map(String::as_str),
        Some("38px")
    );
    // On all the Docks the own look of `main` is no source.
    let stack = model
        .why_stack(&Place::All(DOCK), "dock.background.grain.opacity")
        .unwrap();
    assert!(
        stack
            .lines
            .iter()
            .all(|line| line.label != "This dock only")
    );
}

#[test]
fn a_configuration_row_stacks_the_object_all_of_its_kind_and_gloofs_default() {
    let mut model = model();
    let tree = all_settings_tree(model.registry());
    let rows = model.place_rows(&main_dock(), &tree, "");
    let thickness = rows
        .iter()
        .find_map(|row| match row {
            AllRow::Config(row) if row.row.field.key == "thickness" => Some((**row).clone()),
            _ => None,
        })
        .expect("the thickness of the Dock");
    let stack = model.config_why(&main_dock(), &thickness).unwrap();
    let labels: Vec<&str> = stack.lines.iter().map(|line| line.label.as_str()).collect();
    assert_eq!(labels, ["This dock only", "All docks", DEFAULT_WORDS]);
    assert!(stack.lines[0].used);
    assert!(stack.lines[1].reset.is_some());
    model.reset_config_to(
        &thickness,
        &Source::Config(loof_settings_model::options::Target::TypeDefaults(DOCK)),
    );
    let rows = model.place_rows(&main_dock(), &tree, "");
    let thickness = rows
        .iter()
        .find_map(|row| match row {
            AllRow::Config(row) if row.row.field.key == "thickness" => Some((**row).clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        thickness.row.field.explicit.is_none(),
        "the Dock follows all docks again"
    );
    let stack = model.config_why(&main_dock(), &thickness).unwrap();
    assert_eq!(stack.used().unwrap().label, "All docks");
}

#[test]
fn the_why_of_a_configuration_row_carries_its_hint_after_the_description() {
    let model = model();
    let tree = all_settings_tree(model.registry());
    let rows = model.place_rows(&main_dock(), &tree, "");
    let thickness = rows
        .iter()
        .find_map(|row| match row {
            AllRow::Config(row) if row.row.field.key == "thickness" => Some((**row).clone()),
            _ => None,
        })
        .expect("the thickness of the Dock");
    let hint = thickness
        .row
        .field
        .hint
        .clone()
        .expect("a hint on the thickness");
    let help = model
        .config_why(&main_dock(), &thickness)
        .unwrap()
        .help
        .expect("a help");
    assert!(help.ends_with(&hint), "{help}");
    assert!(
        help.len() > hint.len(),
        "the description comes first: {help}"
    );
}

#[test]
fn layers_lists_the_stack_in_order_with_its_switches_moves_and_removals() {
    let mut model = model();
    let main = model.place_title(&main_dock());
    let lines = model.layers_view();
    let names: Vec<&str> = lines.iter().map(|line| line.name.as_str()).collect();
    assert_eq!(names, ["Nord", "Wide dock", main.as_str()]);
    assert_eq!(lines[0].kind, LayerKind::Theme);
    assert_eq!(lines[0].enabled, None, "the Theme has no switch");
    assert_eq!(lines[0].values, 2);
    assert_eq!(lines[1].kind, LayerKind::AddOn);
    assert_eq!(lines[2].kind, LayerKind::Object(DOCK));
    assert_eq!(lines[2].values, 2);
    assert!(
        lines[2].delete_asks,
        "the own look of a Dock is lost when deleted"
    );
    assert!(!lines[1].can_move_up && lines[1].can_move_down);
    // Move: the own look of the Dock before the layer.
    assert!(model.move_layer("main-look", true));
    let names: Vec<String> = model
        .layers_view()
        .into_iter()
        .map(|line| line.name)
        .collect();
    assert_eq!(names, ["Nord", main.as_str(), "Wide dock"]);
    assert!(!model.move_layer("main-look", true), "already first");
    // Drag and drop: to a position among the layers listed.
    assert!(model.move_layer_to("main-look", 1));
    let names: Vec<String> = model
        .layers_view()
        .into_iter()
        .map(|line| line.name)
        .collect();
    assert_eq!(names, ["Nord", "Wide dock", main.as_str()]);
    assert!(!model.move_layer_to("main-look", 1), "already there");
    assert!(!model.move_layer_to("main-look", 2), "past the end");
    assert!(!model.move_layer_to("nothing", 0), "not listed");
    assert!(model.move_layer_to("main-look", 0));
    assert_eq!(model.layers_view()[1].name, main);
    // The switch.
    assert!(model.switch_layer("wide", false));
    assert_eq!(model.layers_view()[2].enabled, Some(false));
    // The content of a source, line by line, and its `Reset`.
    let content = model.layer_content(Some("main-look"));
    assert!(content.iter().any(|line| line.key == ICON_SIZE));
    model
        .reset_layer_value(Some("main-look"), ICON_SIZE)
        .unwrap();
    assert!(!model.layer_values("main-look").contains_key(ICON_SIZE));
    assert_eq!(model.layer_content(None).len(), 2, "the Theme's own values");
    // Delete: a layer of the Library leaves the desktop and stays on the page, off;
    // the own look of an object goes.
    assert!(model.delete_layer("wide"));
    assert!(model.delete_layer("main-look"));
    let lines: Vec<(String, Option<bool>, bool)> = model
        .layers_view()
        .into_iter()
        .map(|line| (line.name, line.enabled, line.listed))
        .collect();
    assert_eq!(
        lines,
        [
            ("Nord".to_owned(), None, true),
            ("Wide dock".to_owned(), Some(false), false)
        ]
    );
    assert!(
        LAYERS_SENTENCE.contains("layer"),
        "the only place the word is said"
    );
}

#[test]
fn discarding_everything_brings_a_deleted_layer_back() {
    let mut model = model();
    let before = model.layers_view();
    assert!(model.delete_layer("wide"));
    assert!(model.delete_layer("main-look"));
    assert!(model.has_pending_changes());
    model.discard_all();
    assert_eq!(model.layers_view(), before);
    assert!(!model.has_pending_changes());
}

#[test]
fn your_changes_group_by_the_source_that_writes_them() {
    let model = model();
    let changes = model.your_changes();
    let groups = model.changes_by_layer(&changes);
    let titles: Vec<&str> = groups.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles[0], "Theme Nord");
    let main = model.place_title(&main_dock());
    assert!(titles.contains(&main.as_str()), "{titles:?}");
    assert!(titles.contains(&"Layer Wide dock"), "{titles:?}");
    assert!(titles.contains(&"Behavior and layout"), "{titles:?}");
    let theme = &groups[0].1;
    assert!(theme.iter().any(|change| change.id == ACCENT));
    assert!(theme.iter().all(|change| matches!(
        change.place,
        ChangePlace::Theme {
            doc: DocKey::Theme,
            ..
        }
    )));
    let lines: usize = groups.iter().map(|(_, lines)| lines.len()).sum();
    assert_eq!(lines, changes.len(), "the same lines, grouped otherwise");
}

#[test]
fn a_search_result_with_no_row_on_a_page_lands_on_its_place_in_all_settings() {
    let model = model();
    let tree = all_settings_tree(model.registry());
    let mut checked = 0;
    let mut lists: std::collections::HashMap<Place, Vec<String>> = Default::default();
    for entry in entries(&model, &NoSource)
        .iter()
        .filter(|entry| entry.group == GotoGroup::Theme)
    {
        let GotoTarget::EveryValue { key } = &entry.target else {
            continue;
        };
        let place = Place::of_key(key);
        let ids = lists.entry(place.clone()).or_insert_with(|| {
            model
                .place_rows(&place, &tree, "")
                .iter()
                .filter_map(AllRow::id)
                .map(str::to_owned)
                .collect()
        });
        assert!(ids.contains(key), "{key} is not listed on {place:?}");
        checked += 1;
    }
    assert!(checked > 10, "the loose settings of the Theme");
}

#[test]
fn nothing_the_screen_and_the_pages_say_uses_the_old_words() {
    let model = model();
    let mut said: Vec<String> = Vec::new();
    for item in model.all_settings_where(&Place::Everywhere) {
        said.push(item.label);
    }
    for line in model.layers_view() {
        said.push(line.name);
        said.push(line.kind.words());
    }
    let changes = model.your_changes();
    for (title, _) in model.changes_by_layer(&changes) {
        said.push(title);
    }
    for place in [main_dock(), Place::All(DOCK), Place::Everywhere] {
        if let Some(stack) = model.why_stack(&place, ICON_SIZE) {
            said.extend(stack.lines.into_iter().map(|line| line.label));
        }
    }
    said.push(back_words("Bottom dock"));
    for words in &said {
        for old in [
            "Composition",
            "Base Theme",
            "Foundations",
            "Essential settings",
            "Every value",
            "Look",
            "Options",
            "Carve",
        ] {
            assert!(!words.contains(old), "{words:?} says {old}");
        }
    }
    // The cards of the Library say `Theme layer` where they said `Add-on`, and the
    // word `Add-on` is gone.
    let card = model.layer_card("main-look");
    assert!(card.meta().starts_with("Theme layer"), "{}", card.meta());
    assert!(!card.meta().contains("Add-on"), "{}", card.meta());
}

/// The ids a place lists, with the title of the group each one is under.
fn listed(model: &SettingsModel, place: &Place, filter: &str) -> Vec<(String, String)> {
    let tree = all_settings_tree(model.registry());
    let mut group = String::new();
    let mut out = Vec::new();
    for row in model.place_rows(place, &tree, filter) {
        match &row {
            AllRow::Group(title) => group = title.clone(),
            _ => out.push((group.clone(), row.id().unwrap_or_default().to_owned())),
        }
    }
    out
}

/// Every module type of the registry, by its type in the configuration.
fn module_types(model: &SettingsModel) -> Vec<String> {
    model
        .registry()
        .nodes()
        .iter()
        .filter_map(|node| node.id.strip_prefix("modules."))
        .filter(|segment| !segment.contains('.') && *segment != "common")
        .map(|segment| config_module_type(segment).to_owned())
        .collect()
}

#[test]
fn what_a_bar_or_a_dock_keeps_for_a_module_is_listed_by_the_module_only() {
    // The keys stay, the screen lists them under the module.
    let model = model();
    let bars = listed(&model, &Place::All(ObjectKind::StatusBar), "");
    let docks = listed(&model, &Place::All(DOCK), "");
    for (_, id) in bars.iter().chain(&docks) {
        assert!(placed_module(id).is_none(), "{id} is a module's");
    }
    assert!(
        bars.iter().any(|(_, id)| id == "bar.modules.common.radius"),
        "what the modules share in a Bar stays the Bar's"
    );
    assert!(
        docks.iter().any(|(_, id)| id == "dock.modules.text.size"),
        "the text of the Dock stays the Dock's"
    );
    let under = |rows: &[(String, String)], id: &str| -> String {
        rows.iter()
            .find(|(_, own)| own == id)
            .map(|(group, _)| group.clone())
            .unwrap_or_else(|| panic!("{id} is not listed"))
    };
    let tray = listed(&model, &Place::ModuleType("systray".into()), "");
    assert!(under(&tray, "bar.modules.tray.icon-size").starts_with(IN_A_STATUS_BAR));
    assert!(under(&tray, "dock.modules.tray.icon-size").starts_with(IN_A_DOCK));
    assert!(
        tray.iter().any(|(_, id)| id.starts_with("modules.tray.")),
        "the module's own keys stay"
    );
    let applications = listed(&model, &Place::ModuleType("applications".into()), "");
    assert!(
        under(&applications, "bar.modules.applications.icon-size").starts_with(IN_A_STATUS_BAR)
    );
    assert!(
        under(
            &applications,
            "dock.modules.applications.indicators.open-window.color"
        )
        .starts_with(IN_A_DOCK)
    );
    // The filter and the count follow the list.
    let found = listed(&model, &Place::ModuleType("systray".into()), "icon size");
    assert!(
        found
            .iter()
            .any(|(_, id)| id == "bar.modules.tray.icon-size")
    );
    assert!(
        found
            .iter()
            .any(|(_, id)| id == "dock.modules.tray.icon-size")
    );
    assert!(
        !listed(&model, &Place::All(ObjectKind::StatusBar), "tray")
            .iter()
            .any(|(_, id)| id.starts_with("bar.modules.tray"))
    );
    let tree = all_settings_tree(model.registry());
    let rows = model.place_rows(&Place::ModuleType("systray".into()), &tree, "");
    assert_eq!(count_rows(&rows), tray.len());
    // `Search settings` and a line of `Your changes` land there; `Why` reads it as the Docks do.
    assert_eq!(
        Place::of_key("dock.modules.tray.icon-size"),
        Place::ModuleType("systray".into())
    );
    let why = model
        .why_stack(
            &Place::ModuleType("systray".into()),
            "dock.modules.tray.icon-size",
        )
        .expect("the stack");
    assert_eq!(why.place, "All docks");
}

#[test]
fn every_key_of_a_bar_or_a_dock_is_listed_once_by_the_object_or_by_its_module() {
    // The places that read the Theme. One Bar or one Dock lists a key of a module only where its
    // own appearance writes it (see the test below): a second place, at another level.
    let model = model();
    let tree = all_settings_tree(model.registry());
    let mut places = vec![
        Place::Everywhere,
        Place::All(ObjectKind::StatusBar),
        Place::All(DOCK),
        Place::AllModules,
        Place::Popups,
        Place::Launcher,
    ];
    places.extend(module_types(&model).into_iter().map(Place::ModuleType));
    let lists: Vec<(Place, Vec<String>)> = places
        .into_iter()
        .map(|place| {
            let ids = listed(&model, &place, "")
                .into_iter()
                .map(|(_, id)| id)
                .collect();
            (place, ids)
        })
        .collect();
    let mut checked = 0;
    for kind in [ObjectKind::StatusBar, DOCK] {
        // What `All bars` / `All docks` listed before: every key under the object's node.
        let input = model.look_input_at(&Place::All(kind).selection().unwrap());
        let before = every_rows_in(
            &input,
            &tree,
            Some(kind.theme_node()),
            "",
            EveryChips::default(),
        );
        for row in before.rows() {
            let id = &row.row.id;
            let at: Vec<&Place> = lists
                .iter()
                .filter(|(_, ids)| ids.contains(id))
                .map(|(place, _)| place)
                .collect();
            assert_eq!(at.len(), 1, "{id} is listed by {at:?}");
            let expected = match placed_module(id) {
                Some((_, segment)) => Place::ModuleType(config_module_type(segment).to_owned()),
                None => Place::All(kind),
            };
            assert_eq!(at[0], &expected, "{id}");
            checked += 1;
        }
    }
    assert!(checked > 100, "the keys of the Bars and the Docks");
}

/// Two Bars with a Tray, `top` with an appearance of its own that writes nothing yet.
fn two_bars() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: json!({
                "version": 9,
                "surface": [
                    { "type": "bar", "name": "top", "edge": "top",
                      "start": [], "center": [], "end": ["systray"] },
                    { "type": "bar", "name": "bottom", "edge": "bottom",
                      "start": [], "center": [], "end": ["systray"] }
                ]
            }),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({
                "available": true,
                "revision": "r",
                "values": {},
                "library": {
                    "active_theme": "nord",
                    "active_layers": ["top-look"],
                    "layer_targets": { "top-look": ["top"] },
                    "themes": [
                        { "id": "nord", "name": "Nord", "kind": "base",
                          "provenance": { "source": "bundled" },
                          "original": { "name": "Nord", "values": {} }, "values": {} },
                        { "id": "top-look", "name": "top", "kind": "layer", "revision": "rev-t",
                          "values": { "bar.background.color": "#112233" } }
                    ],
                    "stack": [],
                    "composed_values": {}
                }
            }),
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document("nord").expect("the document");
    model
}

#[test]
fn one_bar_lists_what_it_keeps_for_a_module_only_where_its_own_appearance_writes_it() {
    // Owner's decision: the module's place shows the Theme; one object shows its own value.
    let mut model = two_bars();
    let tree = all_settings_tree(model.registry());
    let bar = |name: &str| Place::Instance {
        kind: ObjectKind::StatusBar,
        name: name.into(),
    };
    let tray = |rows: &[(String, String)]| -> Vec<(String, String)> {
        rows.iter()
            .filter(|(_, id)| id.starts_with("bar.modules.tray"))
            .cloned()
            .collect()
    };
    let top_before = listed(&model, &bar("top"), "");
    assert!(
        tray(&top_before).is_empty(),
        "nothing written for top alone"
    );
    assert!(
        top_before
            .iter()
            .any(|(_, id)| id == "bar.background.color")
    );
    let all_before = listed(&model, &Place::All(ObjectKind::StatusBar), "");
    let module_before = listed(&model, &Place::ModuleType("systray".into()), "");
    const KEY: &str = "bar.modules.tray.icon-size";
    model.edit_layer_values("top-look", |values| {
        values.insert(KEY.to_owned(), "20px".to_owned());
    });
    // Unsaved, it is listed at once, under its part, and counted.
    let top = listed(&model, &bar("top"), "");
    let written = tray(&top);
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(written[0].1, KEY);
    assert!(written[0].0.ends_with("Tray"), "{}", written[0].0);
    assert_eq!(top.len(), top_before.len() + 1);
    assert_eq!(
        count_rows(&model.place_rows(&bar("top"), &tree, "")),
        top.len()
    );
    assert_eq!(tray(&listed(&model, &bar("top"), "icon size")).len(), 1);
    assert!(tray(&listed(&model, &bar("bottom"), "")).is_empty());
    assert_eq!(
        listed(&model, &Place::All(ObjectKind::StatusBar), ""),
        all_before
    );
    assert_eq!(
        listed(&model, &Place::ModuleType("systray".into()), ""),
        module_before
    );
    // Its line in `Your changes` opens a place that lists it.
    let changes = model.your_changes();
    let change = changes
        .changes
        .iter()
        .find(|change| matches!(&change.place, ChangePlace::Theme { key, .. } if key == KEY))
        .expect("the change of top");
    let place = Place::of_change(change);
    assert_eq!(place, bar("top"));
    assert!(listed(&model, &place, "").iter().any(|(_, id)| id == KEY));
}
