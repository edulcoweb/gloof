//! `On desktop` on the page of a module type: where the module is placed and
//! what each place keeps of its own, on the real registry, with no window.

use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::inherit_mark::{MarkAct, MarkKind};
use loof_settings_model::module_desktop::{DesktopPlace, PlaceOf};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::object_page::Section;
use loof_settings_model::objects::Zone;
use loof_settings_model::options::Target;
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: ObjectKind = ObjectKind::Dock;
const BAR: ObjectKind = ObjectKind::StatusBar;

fn model_with(config: Value) -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config,
            registry: loof_registry::Registry.to_json(),
            appearance: json!({ "available": false }),
            effects: json!({ "available": false }),
        })
        .expect("the snapshot");
    model
}

/// Applications in two Docks (one keeps its own indicator) and one Bar.
fn model() -> SettingsModel {
    let mut model = model_with(json!({
        "surface": [
            { "type": "dock", "name": "main_dock", "edge": "bottom", "start": [],
              "center": [{ "type": "applications", "show_open_indicator": true }], "end": [] },
            { "type": "dock", "name": "side_dock", "edge": "left", "start": [],
              "center": ["applications"], "end": [] },
            { "type": "bar", "name": "top", "edge": "top", "start": [], "center": [],
              "end": ["applications"] }
        ]
    }));
    // All the Docks give the module their own `windows`.
    model.write_option(
        &Target::KindModuleDefaults {
            kind: DOCK,
            module_type: "applications".into(),
        },
        "windows",
        Some(json!("this_monitor")),
    );
    model
}

fn names(places: &[DesktopPlace]) -> Vec<String> {
    places
        .iter()
        .map(|place| match &place.of {
            PlaceOf::All(kind) => format!("all:{}", kind.type_key()),
            PlaceOf::Placed { kind, name, .. } => format!("{}:{name}", kind.type_key()),
        })
        .collect()
}

fn keys(place: &DesktopPlace) -> Vec<&str> {
    place
        .deviations
        .iter()
        .map(|deviation| deviation.key.as_str())
        .collect()
}

#[test]
fn the_places_come_docks_first_each_kind_before_its_objects_and_a_place_without_deviation_is_listed()
 {
    let model = model();
    let places = model.module_desktop("applications");
    assert_eq!(
        names(&places),
        [
            "all:dock",
            "dock:main_dock",
            "dock:side_dock",
            "all:bar",
            "bar:top"
        ]
    );
    // All the Docks keep their own `windows`; the others follow.
    assert_eq!(keys(&places[0]), ["windows"]);
    assert_eq!(keys(&places[1]), ["show_open_indicator"]);
    assert!(places[2].deviations.is_empty());
    assert!(places[3].deviations.is_empty());
    assert!(places[4].deviations.is_empty());
    assert_eq!(places[0].title, "All docks");
    assert_eq!(places[0].same_as, "Same as defaults");
    assert_eq!(places[2].same_as, "Same as all docks");
    assert_eq!(places[3].title, "All bars");
    assert_eq!(places[4].same_as, "Same as all bars");
}

#[test]
fn a_deviation_says_its_value_and_wears_the_dot_with_its_actions() {
    let model = model();
    let places = model.module_desktop("applications");
    let kind_level = &places[0].deviations[0];
    assert_eq!(kind_level.value, "This monitor only");
    assert_eq!(
        kind_level.target,
        Target::KindModuleDefaults {
            kind: DOCK,
            module_type: "applications".into()
        }
    );
    assert_eq!(kind_level.mark.kind, MarkKind::Own);
    let note = &kind_level.mark.notes[0];
    assert!(
        note.lead
            .ends_with("in all docks has its own value for this setting."),
        "{note:?}"
    );
    assert!(
        note.rest.starts_with("Value of gloof's default:"),
        "{note:?}"
    );
    let actions: Vec<(&str, &MarkAct)> = note
        .actions
        .iter()
        .map(|action| (action.label.as_str(), &action.act))
        .collect();
    assert_eq!(
        actions,
        [
            ("Use the value of gloof's default", &MarkAct::UseParent),
            ("Open in all docks", &MarkAct::OpenInAll(DOCK)),
        ]
    );

    let placed = &places[1].deviations[0];
    assert_eq!(placed.label, "Open window");
    assert_eq!(placed.value, "On");
    assert_eq!(
        placed.target,
        Target::Occurrence {
            kind: DOCK,
            name: "main_dock".into(),
            zone: Zone::Center,
            index: 0
        }
    );
    let note = &placed.mark.notes[0];
    assert!(note.rest.starts_with("Value of all docks:"), "{note:?}");
    assert_eq!(note.actions[0].label, "Use the value of all docks");
    assert_eq!(note.actions[0].act, MarkAct::UseParent);
    assert!(note.actions[1].label.starts_with("Open in "));
    assert!(matches!(note.actions[1].act, MarkAct::OpenIn(_)));
}

#[test]
fn removing_a_deviation_writes_the_expected_configuration() {
    let mut model = model();
    let places = model.module_desktop("applications");
    // The placed module goes back to its parent: its declaration is the short form again.
    let placed = places[1].deviations[0].clone();
    model.write_option(&placed.target, &placed.key, None);
    assert_eq!(
        model.config().draft().pointer("/surface/0/center/0"),
        Some(&json!("applications"))
    );
    // The level of all the Docks: the key leaves `defaults` and nothing is left of its tables.
    let kind_level = places[0].deviations[0].clone();
    model.write_option(&kind_level.target, &kind_level.key, None);
    assert_eq!(model.config().draft().pointer("/defaults/dock"), None);
    let places = model.module_desktop("applications");
    assert!(places.iter().all(|place| place.deviations.is_empty()));
    assert_eq!(places.len(), 5, "a place without deviation stays listed");
}

#[test]
fn the_name_of_a_place_leads_to_the_module_there() {
    let model = model();
    let places = model.module_desktop("applications");
    let module = |kind, name: &str, zone, index| {
        Selection::new(Object::module(kind, name, zone, index, "applications"))
    };
    // All the Docks: a placed module of that kind, on the scope `All`.
    assert_eq!(
        places[0].open,
        Some(
            module(DOCK, "main_dock", Zone::Center, 0)
                .with_scope(loof_settings_model::options::Scope::All)
        )
    );
    // A placed module: that one only, with or without a deviation.
    assert_eq!(
        places[1].open,
        Some(module(DOCK, "main_dock", Zone::Center, 0).designated())
    );
    assert_eq!(
        places[2].open,
        Some(module(DOCK, "side_dock", Zone::Center, 0).designated())
    );
    assert_eq!(
        places[4].open,
        Some(module(BAR, "top", Zone::End, 0).designated())
    );
}

#[test]
fn a_module_placed_twice_in_an_object_is_two_places_named_by_their_place_in_it() {
    let model = model_with(json!({
        "surface": [
            { "type": "dock", "name": "main_dock", "edge": "bottom",
              "start": [{ "type": "applications", "windows": "this_monitor" }],
              "center": ["applications"], "end": [] }
        ]
    }));
    let places = model.module_desktop("applications");
    // The Docks, one Dock with two placed modules; the Bars hold none.
    assert_eq!(
        names(&places),
        ["all:dock", "dock:main_dock", "dock:main_dock", "all:bar"]
    );
    assert_ne!(places[1].title, places[2].title, "{places:?}");
    assert!(places[1].title.contains("Start"), "{}", places[1].title);
    assert_eq!(keys(&places[1]), ["windows"]);
    assert!(places[2].deviations.is_empty());
}

#[test]
fn only_the_kinds_that_can_hold_the_module_are_listed() {
    let model = model();
    let applications = model.module_desktop("applications");
    assert!(names(&applications).contains(&"all:bar".to_owned()));
    let tray = model.module_desktop("systray");
    let applies_to = &model
        .config_schema()
        .module_definition("systray")
        .expect("the tray")
        .applies_to;
    assert_eq!(
        names(&tray).contains(&"all:dock".to_owned()),
        applies_to.split(',').any(|kind| kind == "dock"),
        "{applies_to}"
    );
    assert!(names(&tray).contains(&"all:bar".to_owned()));
}

#[test]
fn the_page_of_a_module_type_has_two_sections_of_the_first_level() {
    let model = model();
    let page = model
        .object_page(&Selection::new(Object::module_type("applications")))
        .expect("the page");
    let titles: Vec<&str> = page
        .sections
        .iter()
        .map(|own| own.section.title())
        .collect();
    assert_eq!(titles.first(), Some(&"Defaults"));
    assert_eq!(titles.last(), Some(&"On desktop"));
    // The groups and the appearance are the sub-sections of `Defaults`; the rows write the defaults
    // of the module, as they did.
    let parts = page.defaults_parts();
    assert!(parts.len() >= 3, "{titles:?}");
    assert_eq!(
        parts[parts.len() - 2..]
            .iter()
            .map(|own| &own.section)
            .collect::<Vec<_>>(),
        [&Section::Appearance, &Section::Animations]
    );
    assert_eq!(parts.len() + 2, titles.len());
    for part in parts {
        for row in &part.rows {
            assert_eq!(row.target, Target::ModuleDefaults("applications".into()));
        }
    }
    // No scope to choose on this page.
    assert!(page.scope.choices.is_empty());
    // A placed module has no such sections.
    let placed = model
        .object_page(&Selection::new(Object::module(
            DOCK,
            "main_dock",
            Zone::Center,
            0,
            "applications",
        )))
        .expect("the page");
    assert!(placed.defaults_parts().is_empty());
    assert!(placed.section(&Section::OnDesktop).is_none());
}

#[test]
fn the_page_of_the_docks_lists_the_modules_placed_in_at_least_one_by_name() {
    let model = model_with(json!({
        "surface": [
            { "type": "dock", "name": "main_dock", "edge": "bottom", "start": ["start"],
              "center": ["applications"], "end": ["tray"] },
            { "type": "dock", "name": "side_dock", "edge": "left", "start": [],
              "center": ["applications"], "end": ["datetime"] },
            { "type": "bar", "name": "top", "edge": "top", "start": [], "center": [],
              "end": ["cpu"] }
        ]
    }));
    let docks = model.kind_modules(DOCK);
    let types: Vec<&str> = docks.iter().map(|m| m.module_type.as_str()).collect();
    // By name (`Applications`, `Date & time`…), each type once; nothing of the Bars, and no type
    // that is placed in no Dock.
    assert_eq!(types.len(), 4);
    assert_eq!(types[0], "applications");
    assert!(types.contains(&"datetime") && types.contains(&"start") && types.contains(&"tray"));
    assert!(!types.contains(&"cpu"));
    let labels: Vec<String> = docks.iter().map(|m| m.label.to_lowercase()).collect();
    let mut sorted = labels.clone();
    sorted.sort();
    assert_eq!(labels, sorted);
    // The line says where the module is placed.
    assert_eq!(docks[0].places.len(), 2);
    // It opens the module in all the Docks: one step up is the page of the Docks.
    let open = &docks[0].open;
    assert_eq!(open.in_all_of(), Some(DOCK));
    let mut up = open.clone();
    assert!(up.up());
    assert_eq!(up.object(), &Object::Type { kind: DOCK });
    // The same module opened from its Dock goes back to its Dock.
    let mut placed = open.clone().designated();
    assert_eq!(placed.in_all_of(), None);
    assert!(placed.up());
    assert_eq!(placed.object(), &Object::instance(DOCK, "main_dock"));
    assert_eq!(model.kind_modules(BAR).len(), 1);
}

#[test]
fn a_placed_module_writes_for_its_dock_or_for_all_by_the_way_it_was_opened() {
    let applications = Selection::new(Object::module(
        DOCK,
        "main_dock",
        Zone::Center,
        0,
        "applications",
    ));
    let model = model();
    // Two Docks: no selector, and the way says the scope.
    let all = model
        .page_scope(
            &applications
                .clone()
                .with_scope(loof_settings_model::options::Scope::All),
        )
        .unwrap();
    assert_eq!(all.scope, loof_settings_model::options::Scope::All);
    let here = model.page_scope(&applications).unwrap();
    assert_eq!(here.scope, loof_settings_model::options::Scope::Here);
    // A single Dock: its page writes for all the Docks, and so do its modules.
    let single = model_with(json!({
        "surface": [
            { "type": "dock", "name": "main_dock", "edge": "bottom", "start": [],
              "center": ["applications"], "end": [] }
        ]
    }));
    let only = single.page_scope(&applications).unwrap();
    assert_eq!(only.scope, loof_settings_model::options::Scope::All);
}

#[test]
fn a_row_that_depends_on_another_one_is_listed_under_it() {
    use loof_settings_model::object_page::family_order;
    // By name, a child right under its parent, its own children under it.
    let rows = vec![
        ("auto_hide_delay", Some("visibility"), "Auto-hide delay"),
        ("collapsed_hint", Some("visibility"), "Collapsed hint"),
        ("fixed", Some("width"), "Fixed handle width"),
        ("width", Some("collapsed_hint"), "Handle width"),
        ("reserves", Some("visibility"), "Reserve screen space"),
        ("reserved", Some("reserves"), "Reserved space"),
        ("visibility", None, "Visibility"),
        ("thickness", Some("absent"), "Minimum thickness"),
    ];
    let ordered: Vec<(usize, &str)> = family_order(
        rows,
        |row| row.0.to_owned(),
        |row| row.1.map(str::to_owned),
        |row| row.2.to_owned(),
    )
    .into_iter()
    .map(|(depth, row)| (depth, row.0))
    .collect();
    assert_eq!(
        ordered,
        [
            (0, "thickness"),
            (0, "visibility"),
            (1, "auto_hide_delay"),
            (1, "collapsed_hint"),
            (2, "width"),
            (3, "fixed"),
            (1, "reserves"),
            (2, "reserved"),
        ]
    );
    // On the page of a Dock, what the registry makes depend on a setting names it as its parent;
    // what a Dock's two switches decide hangs under `Visibility`.
    let model = model();
    let page = model
        .object_page(&Selection::new(Object::instance(DOCK, "main_dock")).designated())
        .expect("the page");
    let parent_of = |key: &str| {
        page.sections
            .iter()
            .flat_map(|section| section.rows.iter())
            .find(|row| row.row.field.key == key)
            .unwrap_or_else(|| panic!("no row {key}"))
            .row
            .field
            .parent
            .clone()
    };
    assert_eq!(parent_of("visibility"), None);
    assert_eq!(parent_of("auto_hide_delay").as_deref(), Some("visibility"));
    assert_eq!(parent_of("collapsed_hint").as_deref(), Some("visibility"));
    assert_eq!(parent_of("reserves_space").as_deref(), Some("visibility"));
    assert_eq!(parent_of("reserved").as_deref(), Some("reserves_space"));
    assert_eq!(
        parent_of("collapsed_hint_width").as_deref(),
        Some("collapsed_hint")
    );
    // A veil of the Theme depends on the material, the colour of a border on its width.
    let registry = model.registry();
    use loof_settings_model::theme_editor::look::parent_of as theme_parent;
    assert_eq!(
        theme_parent(registry, "dock.background.veil.color").as_deref(),
        Some("dock.background.material")
    );
    assert_eq!(
        theme_parent(registry, "dock.background.neon.intensity").as_deref(),
        Some("dock.background.material")
    );
    assert_eq!(
        theme_parent(registry, "dock.frame.border.color").as_deref(),
        Some("dock.frame.border.width.top")
    );
    assert_eq!(theme_parent(registry, "dock.background.material"), None);
}

#[test]
fn the_sheet_of_save_tells_a_module_option_by_option() {
    use loof_settings_model::recap::SaveView;
    use loof_settings_model::save::SaveScope;
    use loof_settings_model::{Kept, RecapId};
    let mut model = model();
    // An option of the Applications placed in `side_dock`, for this Dock only.
    model.write_option(
        &Target::Occurrence {
            kind: DOCK,
            name: "side_dock".into(),
            zone: Zone::Center,
            index: 0,
        },
        "show_open_indicator",
        Some(json!(false)),
    );
    let recap = model.recap();
    // No `Changed the Center zone: Applications → Applications`: the option, with its value.
    assert!(
        recap
            .items
            .iter()
            .all(|item| !item.sentence.starts_with("Changed the")),
        "{:?}",
        recap
            .items
            .iter()
            .map(|item| &item.sentence)
            .collect::<Vec<_>>()
    );
    let option = recap
        .items
        .iter()
        .find(|item| matches!(&item.id, RecapId::ModuleOption { surface, .. } if surface == "side_dock"))
        .expect("the option of the placed module");
    let value = option.value.as_ref().expect("its value apart");
    assert_eq!(value.path, "Modules \u{203a} Applications");
    assert_eq!(value.after, "off");
    let (selection, appearance, key) = model.recap_destination(&option.id).expect("its page");
    assert_eq!(
        selection.object(),
        &Object::module(DOCK, "side_dock", Zone::Center, 0, "applications")
    );
    assert!(!appearance);
    assert_eq!(key, "show_open_indicator");
    // What every Dock gives the module reads as a setting of the module too, and leads to the
    // module in all the Docks.
    let all = recap
        .items
        .iter()
        .find(|item| matches!(&item.id, RecapId::Config(path) if path.starts_with("defaults.dock.modules.")))
        .expect("the option of all the Docks");
    assert_eq!(
        all.value.as_ref().expect("its value").path,
        "Modules \u{203a} Applications"
    );
    let (selection, _, key) = model.recap_destination(&all.id).expect("its page");
    assert_eq!(selection.in_all_of(), Some(DOCK));
    assert_eq!(key, "windows");
    // Left out, the option is not saved: the Dock keeps its module as it was.
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &option.id, false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .expect("the rest is saved");
    let sent = request.params().config.as_ref().expect("a configuration");
    assert_eq!(sent["surface"][1]["center"], json!(["applications"]));
    // Kept, it is.
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&Kept::all(&recap)))
        .expect("everything is saved");
    let sent = request.params().config.as_ref().expect("a configuration");
    assert_eq!(
        sent["surface"][1]["center"][0]["show_open_indicator"],
        json!(false)
    );
}
