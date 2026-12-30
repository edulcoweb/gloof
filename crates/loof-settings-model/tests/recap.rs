//! The recap of the single Save: every pending change as a sentence with its scope, each one
//! uncheckable, and the partial save of the checked ones.

use loof_settings_model::cost::Cost;
use loof_settings_model::drafts::EffectImport;
use loof_settings_model::recap::DESKTOP;
use loof_settings_model::save::{SaveBlocker, SaveOutcome, SaveScope};
use loof_settings_model::{Kept, RecapId, SaveView, SettingsModel, Snapshot};
use serde_json::{Value, json};

fn registry_json() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("readable fixture"))
        .expect("JSON fixture")
}

fn config() -> Value {
    json!({
        "version": 9,
        "hide_taskbar": true,
        "defaults": {
            "bar": { "thickness": 44 },
            "dock": { "thickness": 60 },
            "modules": { "cpu": { "value_display": "graph" } },
        },
        "launcher": { "width": 560 },
        "surface": [
            { "type": "bar", "name": "top", "edge": "top",
              "start": ["cpu"], "center": ["ram"], "end": [] },
            { "type": "dock", "name": "main-dock", "edge": "bottom", "thickness": 110,
              "start": [], "center": ["applications"], "end": [] }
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
                  "values": { "palette.primary.500": "#b853ca", "shape.radius": "8px",
                              "dock.frame.margin.top": "4px", "dock.frame.margin.left": "4px" },
                  "undeletable": true, "provenance": { "source": "bundled" } },
                { "id": "violet", "name": "Violet", "kind": "base", "revision": "rev-violet",
                  "values": { "palette.primary.500": "#6633cc" } },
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
        "effects": [
            { "id": "glow", "name": "Glow", "version": "1.0.0" },
            { "id": "blur", "name": "Blur", "version": "1.0.0" }
        ],
        "assignments": [{ "effect": "glow", "enabled": true, "scope": { "kind": "all_docks" } }],
        "surfaces": [{ "id": "main-dock", "kind": "dock" }]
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

fn edit_config(model: &mut SettingsModel, edit: impl FnOnce(&mut Value)) {
    model.config_mut().edit(edit);
}

fn set_theme_value(model: &mut SettingsModel, id: &str, value: &str) {
    let mut values = model.theme().values().clone();
    values.insert(id.to_owned(), value.to_owned());
    model.theme_mut().set_values(values);
}

fn new_dock(model: &mut SettingsModel) {
    edit_config(model, |draft| {
        draft["surface"].as_array_mut().unwrap().push(
            json!({ "type": "dock", "name": "dock-2", "edge": "bottom", "monitor": "primary" }),
        );
    });
}

/// Config, Theme, composition and Effects all changed.
fn busy_model() -> SettingsModel {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][1]["thickness"] = json!(96);
        draft["surface"][0]["center"] = json!(["ram", "net"]);
        draft["defaults"]["dock"]["thickness"] = json!(72);
        draft["launcher"]["width"] = json!(700);
        draft["hide_taskbar"] = json!(false);
    });
    set_theme_value(&mut model, "palette.primary.500", "#112233");
    model.composition_mut().set_base("violet");
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    model
}

fn sentences(model: &SettingsModel) -> Vec<(String, String, String)> {
    model
        .recap()
        .items
        .into_iter()
        .map(|item| (item.group, item.sentence, item.scope))
        .collect()
}

fn find<'a>(
    recap: &'a loof_settings_model::Recap,
    sentence: &str,
) -> &'a loof_settings_model::RecapItem {
    recap
        .items
        .iter()
        .find(|item| item.sentence == sentence)
        .unwrap_or_else(|| {
            panic!(
                "no item says {sentence:?}: {:?}",
                recap.items.iter().map(|i| &i.sentence).collect::<Vec<_>>()
            )
        })
}

/// The cluster of `group` that reads `sentence`.
fn cluster<'a>(
    recap: &'a loof_settings_model::Recap,
    group: &str,
    sentence: &str,
) -> loof_settings_model::Cluster<'a> {
    recap
        .rows(group)
        .into_iter()
        .find_map(|row| match row {
            loof_settings_model::Row::Cluster(cluster) if cluster.sentence() == sentence => {
                Some(cluster)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no cluster says {sentence:?} under {group:?}"))
}

fn saved() -> Value {
    json!({
        "status": "saved",
        "revision": "sha256:config-new",
        "appearance_revision": "rev-new",
        "restart_required": true,
    })
}

// ---------------------------------------------------------------------------------------------
// Sentences, groups, scopes
// ---------------------------------------------------------------------------------------------
/// The Look of several values tells each one, before and after, with its swatch when it is a
/// colour; and the heading of an instance named after its type does not say the type twice.
#[test]
fn several_look_values_tell_each_one_under_a_heading_that_does_not_repeat_the_type() {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: json!({
                "version": 9,
                "surface": [
                    { "type": "bar", "name": "bar", "edge": "top", "thickness": 32,
                      "start": [], "center": [], "end": [] },
                    { "type": "dock", "name": "dock", "edge": "bottom", "thickness": 60,
                      "start": [], "center": [], "end": [] }
                ]
            }),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({
                "available": true,
                "revision": "t",
                "values": { "palette.primary.500": "#b853ca", "shape.radius": "8px" },
                "library": {
                    "active_theme": "gloof",
                    "active_layers": [],
                    "themes": [{ "id": "gloof", "name": "Gloof", "kind": "base", "revision": "g",
                                 "values": { "palette.primary.500": "#b853ca", "shape.radius": "8px" } }],
                    "stack": [{ "kind": "base", "id": "gloof", "name": "Gloof",
                                "values": { "palette.primary.500": "#b853ca", "shape.radius": "8px" } }],
                    "composed_values": { "palette.primary.500": "#b853ca", "shape.radius": "8px" }
                }
            }),
            effects: json!({}),
        })
        .expect("valid snapshot");
    set_theme_value(&mut model, "palette.primary.500", "#e8584f");
    set_theme_value(&mut model, "icons.pack", "phosphor");
    set_theme_value(&mut model, "shape.radius", "12px");
    edit_config(&mut model, |draft| {
        draft["surface"][0]["thickness"] = json!(40);
        draft["surface"][1]["thickness"] = json!(72);
    });
    let recap = model.recap();

    let look = cluster(&recap, DESKTOP, "Appearance: 3 values changed");
    let lines: Vec<String> = look.values().map(|line| line.sentence()).collect();
    for expected in [
        "Palette › Primary: #b853ca → #e8584f",
        "Icons › Icon pack: gloof → Phosphor",
        "Shape › Default radius: 8 px → 12 px",
    ] {
        assert!(
            lines.iter().any(|line| line == expected),
            "{expected:?} not in {lines:?}"
        );
    }
    let accent = look
        .values()
        .find(|line| line.after == "#e8584f")
        .expect("the accent line");
    assert_eq!(
        (
            accent.before_swatch.as_deref(),
            accent.after_swatch.as_deref()
        ),
        (Some("#b853ca"), Some("#e8584f")),
        "a colour shows by its swatch"
    );
    let icons = look
        .values()
        .find(|line| line.after == "Phosphor")
        .expect("the icons line");
    assert_eq!(
        (icons.before_swatch.as_ref(), icons.after_swatch.as_ref()),
        (None, None)
    );

    let groups: Vec<&str> = recap.groups().into_iter().map(|(group, _)| group).collect();
    assert!(groups.contains(&"Bar"), "{groups:?}");
    assert!(groups.contains(&"Dock"), "{groups:?}");
    assert!(
        groups
            .iter()
            .all(|group| !group.contains("bar bar") && !group.contains("Dock dock")),
        "{groups:?}"
    );
}

#[test]
fn a_clean_model_has_an_empty_recap() {
    let recap = model().recap();
    assert!(recap.is_empty());
    assert!(!recap.restart);
}

#[test]
fn a_configuration_property_reads_with_its_unit_under_its_instance() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][1]["thickness"] = json!(96)
    });
    let recap = model.recap();
    let item = find(&recap, "Minimum thickness 110 → 96 px");
    assert_eq!(item.group, "main-dock");
    assert_eq!(item.scope, "This dock only");
    assert_eq!(
        item.cost,
        Cost::Live,
        "the geometry applies without a restart"
    );
    assert_eq!(
        item.id,
        RecapId::Config("surface[main-dock].thickness".into())
    );
}

/// The standby of an object reads as the gesture of `⋯`, under its instance. It restarts
/// nothing: the Save relaunches the host alone without it.
#[test]
fn the_standby_of_an_object_reads_as_its_gesture() {
    let mut model = model();
    assert!(model.set_instance_standby(
        loof_settings_model::nav::ObjectKind::Dock,
        "main-dock",
        true,
        &[]
    ));
    let recap = model.recap();
    let item = find(&recap, "Turned off");
    assert_eq!(item.group, "main-dock");
    assert_eq!(item.cost, Cost::Live);
    assert!(!recap.restart);
    assert_eq!(
        item.id,
        RecapId::Config("surface[main-dock].enabled".into())
    );
}

#[test]
fn a_bar_property_scopes_to_its_status_bar() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][0]["thickness"] = json!(40)
    });
    let items = sentences(&model);
    assert_eq!(
        items,
        [(
            "Bar top".to_owned(),
            "Bar thickness default → 40 px".to_owned(),
            "This bar only".to_owned()
        )]
    );
}

#[test]
fn type_defaults_scope_to_every_object_of_the_type() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["defaults"]["dock"]["thickness"] = json!(72);
        draft["defaults"]["bar"]["thickness"] = json!(50);
    });
    let items = sentences(&model);
    assert!(
        items.contains(&(
            "Docks".into(),
            "Default minimum thickness 60 → 72 px".into(),
            "All docks".into()
        )),
        "{items:?}"
    );
    assert!(
        items.contains(&(
            "Bars".into(),
            "Default bar thickness 44 → 50 px".into(),
            "All bars".into()
        )),
        "{items:?}"
    );
}

#[test]
fn module_defaults_scope_to_every_module_of_the_type() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["defaults"]["modules"]["cpu"]["leading"] = json!("label");
    });
    let recap = model.recap();
    let item = &recap.items[0];
    assert_eq!(
        (item.group.as_str(), item.scope.as_str()),
        ("CPU", "All CPU modules")
    );
    assert_eq!(item.sentence, "Leading: default → CPU label");
    // The shell applies a Module option without a restart.
    assert_eq!(item.cost, Cost::Live);
}

#[test]
fn a_new_table_of_defaults_tells_each_of_its_keys_under_its_object() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["defaults"]["modules"]["ram"] = json!({ "leading": "label" });
        draft["defaults"]["bar"] = json!({ "thickness": 44, "edge": "bottom" });
    });
    let items = sentences(&model);
    assert!(
        items
            .iter()
            .any(|(group, sentence, scope)| group == "Memory"
                && sentence.starts_with("Leading")
                && scope == "All Memory modules"),
        "{items:?}"
    );
    assert!(
        items.contains(&(
            "Bars".into(),
            "Default anchor edge: default → Bottom".into(),
            "All bars".into()
        )),
        "{items:?}"
    );
}

#[test]
fn the_launcher_and_the_root_settings_have_their_own_headings() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["launcher"]["width"] = json!(700);
        draft["hide_taskbar"] = json!(false);
    });
    let recap = model.recap();
    let launcher = find(&recap, "Width 560 → 700 px");
    assert_eq!(
        (launcher.group.as_str(), launcher.scope.as_str()),
        ("Launcher", "Launcher")
    );
    assert_eq!(launcher.cost, Cost::Live, "every Launcher setting is live");
    let root = recap
        .items
        .iter()
        .find(|item| item.sentence.ends_with("on → off"))
        .expect("the root setting");
    assert_eq!(
        (root.group.as_str(), root.scope.as_str()),
        (DESKTOP, DESKTOP)
    );
    assert_eq!(root.cost, Cost::Live, "`hide_taskbar` is applied at Save");
}

#[test]
fn a_module_added_to_a_zone_is_its_own_item() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][0]["center"] = json!(["ram", "net"])
    });
    let recap = model.recap();
    assert_eq!(recap.items.len(), 1);
    let item = &recap.items[0];
    assert_eq!(item.sentence, "Added Network to the Center zone");
    assert_eq!(
        (item.group.as_str(), item.scope.as_str()),
        ("Bar top", "This bar only")
    );
    // Modules come and go without a restart.
    assert_eq!(item.cost, Cost::Live);
    assert_eq!(
        item.id,
        RecapId::Module {
            surface: "top".into(),
            zone: "center".into(),
            decl: "\"net\"".into(),
            nth: 0,
        }
    );
    assert!(!recap.restart);
}

#[test]
fn modules_added_together_or_removed_are_split_one_item_each() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][0]["center"] = json!(["net", "ram", "net", "vol"]);
        draft["surface"][0]["start"] = json!([]);
    });
    let items: Vec<String> = model
        .recap()
        .items
        .into_iter()
        .map(|i| i.sentence)
        .collect();
    assert_eq!(items.len(), 4, "{items:?}");
    for expected in [
        "Added Network to the Center zone",
        "Added Volume to the Center zone",
        "Removed CPU from the Start zone",
    ] {
        assert!(
            items.iter().any(|item| item == expected),
            "{expected}: {items:?}"
        );
    }
    assert_eq!(
        items
            .iter()
            .filter(|item| *item == "Added Network to the Center zone")
            .count(),
        2,
        "equal modules are two items"
    );
}

#[test]
fn a_module_moved_to_another_zone_of_its_object_is_one_item() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][0]["center"] = json!([]);
        draft["surface"][0]["start"] = json!(["cpu", "ram"]);
    });
    let recap = model.recap();
    assert_eq!(recap.items.len(), 1, "{:?}", sentences(&model));
    let item = &recap.items[0];
    assert_eq!(item.sentence, "Memory moved to the Start zone");
    assert_eq!(
        (item.group.as_str(), item.scope.as_str()),
        ("Bar top", "This bar only")
    );
    assert_eq!(item.cost, Cost::Live);
    assert_eq!(
        item.id,
        RecapId::Move {
            surface: "top".into(),
            decl: "\"ram\"".into(),
            from: "center".into(),
            to: "start".into(),
        }
    );

    // Checked: both zones are saved. Unchecked: the module stays in the zone it was.
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&Kept::all(&recap)))
        .unwrap();
    let sent = request.params().config.as_ref().unwrap();
    assert_eq!(sent["surface"][0]["start"], json!(["cpu", "ram"]));
    assert_eq!(sent["surface"][0]["center"], json!([]));
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &item.id, false);
    assert_eq!(recap.left_out(&kept), 1);
    let left = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .expect_err("a move left out leaves nothing to save");
    assert_eq!(left.blockers, [SaveBlocker::NothingToSave]);
    assert_eq!(
        model.config().draft()["surface"][0]["center"],
        json!([]),
        "the draft still previews the move"
    );
}

#[test]
fn a_move_keeps_the_other_changes_of_its_zones_apart() {
    // Another module comes into the zone the module goes to: not a pure move any more.
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][0]["center"] = json!([]);
        draft["surface"][0]["start"] = json!(["cpu", "ram", "net"]);
    });
    let sentences: Vec<String> = model
        .recap()
        .items
        .into_iter()
        .map(|item| item.sentence)
        .collect();
    assert_eq!(sentences.len(), 3, "{sentences:?}");
    assert!(sentences.contains(&"Added Memory to the Start zone".to_owned()));
    assert!(sentences.contains(&"Removed Memory from the Center zone".to_owned()));

    // Two zones gain a module while one loses it: ambiguous, so nothing is joined.
    let mut model = self::model();
    edit_config(&mut model, |draft| {
        draft["surface"][0]["start"] = json!(["cpu", "net"]);
        draft["surface"][0]["center"] = json!([]);
        draft["surface"][0]["end"] = json!(["ram"]);
    });
    let sentences: Vec<String> = model
        .recap()
        .items
        .into_iter()
        .map(|item| item.sentence)
        .collect();
    assert_eq!(sentences.len(), 3, "{sentences:?}");
    assert!(
        sentences
            .iter()
            .all(|sentence| !sentence.contains(" moved "))
    );

    // Two different objects: nothing to join.
    let mut model = self::model();
    edit_config(&mut model, |draft| {
        draft["surface"][0]["center"] = json!([]);
        draft["surface"][1]["start"] = json!(["ram"]);
    });
    let sentences: Vec<String> = model
        .recap()
        .items
        .into_iter()
        .map(|item| item.sentence)
        .collect();
    assert_eq!(sentences.len(), 2, "{sentences:?}");
    assert!(
        sentences
            .iter()
            .all(|sentence| !sentence.contains(" moved "))
    );
}

#[test]
fn a_zone_that_is_not_only_added_to_is_one_item() {
    let mut model = model();
    // Replacing one module by another is neither an addition nor a removal.
    edit_config(&mut model, |draft| {
        draft["surface"][0]["center"] = json!(["net"])
    });
    let recap = model.recap();
    assert_eq!(recap.items.len(), 1);
    assert_eq!(
        recap.items[0].sentence,
        "Changed the Center zone: Memory → Network"
    );
    assert_eq!(
        recap.items[0].id,
        RecapId::Config("surface[top].center".into())
    );
}

/// A new instance is a change of the whole desktop. It restarts nothing: the Save relaunches the host
/// alone with it.
#[test]
fn a_new_instance_is_a_whole_desktop_change_without_a_restart() {
    let mut model = model();
    new_dock(&mut model);
    let recap = model.recap();
    assert_eq!(recap.items.len(), 1);
    let item = &recap.items[0];
    assert_eq!(item.sentence, "Added Dock \"dock-2\" on the bottom edge");
    assert_eq!(
        (item.group.as_str(), item.scope.as_str()),
        (DESKTOP, DESKTOP)
    );
    assert_eq!(item.cost, Cost::Live);
    assert!(!recap.restart);
    // And it comes out again.
    edit_config(&mut model, |draft| {
        draft["surface"].as_array_mut().unwrap().remove(2);
        draft["surface"].as_array_mut().unwrap().remove(1);
    });
    let recap = model.recap();
    // An object taken off the desktop says what it takes with it, reads in `danger` and comes first.
    let removal = &recap.items[0];
    assert!(
        removal.sentence.starts_with("Removes Dock main-dock"),
        "{}",
        removal.sentence
    );
    assert!(removal.removes);
    assert!(recap.items.iter().skip(1).all(|item| !item.removes));
}

#[test]
fn theme_changes_read_by_object() {
    let mut model = model();
    set_theme_value(&mut model, "palette.primary.500", "#112233");
    set_theme_value(&mut model, "dock.frame.margin.top", "9px");
    set_theme_value(&mut model, "dock.frame.margin.left", "9px");
    model.composition_mut().set_base("violet");
    model.composition_mut().set_layers(vec![]);
    model.theme_mut().set_name("Gloof 2");
    let recap = model.recap();
    let find = |sentence: &str| find(&recap, sentence);
    let base = find("Theme: Gloof → Violet");
    assert_eq!(
        (base.group.as_str(), base.scope.as_str()),
        (DESKTOP, DESKTOP)
    );
    assert_eq!(base.cost, Cost::Live);
    find("Layers: Wide dock → none");
    find("Theme name: Gloof → Gloof 2");
    let color = recap
        .items
        .iter()
        .find(|item| item.id == RecapId::ThemeValue("palette.primary.500".into()))
        .expect("the accent");
    assert!(
        color.sentence.ends_with(": #b853ca → #112233"),
        "{}",
        color.sentence
    );
    let dock = cluster(&recap, "Docks", "Appearance: 2 values changed");
    assert_eq!(dock.scope(), "All docks");
    assert_eq!(
        dock.ids(),
        [
            RecapId::ThemeValue("dock.frame.margin.left".into()),
            RecapId::ThemeValue("dock.frame.margin.top".into())
        ]
    );
    assert_eq!(dock.values().count(), 2);
}

#[test]
fn effects_read_under_the_effect() {
    let mut model = model();
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
        content
            .assignments
            .push(json!({ "effect": "blur", "enabled": true, "scope": { "kind": "all_bars" } }));
    });
    model.effects_mut().stage_import(EffectImport {
        effect_id: "snow".into(),
        filename: "snow.zip".into(),
        archive_base64: "AA==".into(),
    });
    model.effects_mut().stage_deletion("blur");
    let items = sentences(&model);
    for expected in [
        (
            "Effects",
            "Glow \u{203a} Enabled: on \u{2192} off",
            "All Docks",
        ),
        ("Effects", "Blur: Assigned to All Bars", "All Bars"),
        ("Effects", "snow: Imported", DESKTOP),
        ("Effects", "Blur: Deleted from the library", DESKTOP),
    ] {
        let expected = (
            expected.0.to_owned(),
            expected.1.to_owned(),
            expected.2.to_owned(),
        );
        assert!(items.contains(&expected), "{expected:?} in {items:?}");
    }
}

#[test]
fn objects_come_first_and_the_whole_desktop_last() {
    let model = busy_model();
    let recap = model.recap();
    let groups: Vec<&str> = recap.groups().into_iter().map(|(group, _)| group).collect();
    assert_eq!(groups.last().copied(), Some(DESKTOP), "{groups:?}");
    assert_eq!(
        groups.iter().filter(|group| **group == DESKTOP).count(),
        1,
        "one heading for the desktop: {groups:?}"
    );
    assert!(groups.contains(&"main-dock"), "{groups:?}");
    // The headings are objects, never documents; `Effects` is the one section the owner asked for
    // (review of 26 Nov), which holds each Effect by its name.
    for group in groups {
        assert!(
            !["Theme", "Configuration", "Config"].contains(&group),
            "{group}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Every change exactly once
// ---------------------------------------------------------------------------------------------

#[test]
fn a_busy_draft_lists_every_change_exactly_once() {
    let mut model = busy_model();
    new_dock(&mut model);
    let recap = model.recap();
    let ids: Vec<&RecapId> = recap.items.iter().map(|item| &item.id).collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "no id twice: {ids:?}");
    // Configuration: the paths the diff reports, the module split being one path (the zone).
    let config_items = recap
        .items
        .iter()
        .filter(|item| matches!(item.id, RecapId::Config(_) | RecapId::Module { .. }))
        .count();
    assert_eq!(config_items, model.config_changes().len(), "{recap:#?}");
    // The Theme: the value, the base. The Effects: the switch.
    let theme = recap
        .items
        .iter()
        .filter(|item| {
            matches!(
                item.id,
                RecapId::ThemeValue(_) | RecapId::Base | RecapId::Layers
            )
        })
        .count();
    assert_eq!(theme, 2);
    assert_eq!(
        recap
            .items
            .iter()
            .filter(|item| matches!(item.id, RecapId::Effect(_)))
            .count(),
        1
    );
    // Applying every item one by one lands on the draft: each item is a distinct, real change.
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&Kept::all(&recap)))
        .unwrap();
    assert_eq!(
        request.params().config.as_ref(),
        Some(model.config().draft())
    );
    for item in &recap.items {
        let mut kept = Kept::all(&recap);
        kept.set(&recap, &item.id, false);
        let partial = model
            .build_save_with(SaveScope::All, &SaveView::kept(&kept))
            .unwrap();
        assert_ne!(
            partial.params_value(),
            request.params_value(),
            "unchecking {:?} changes the save",
            item.id
        );
    }
}

#[test]
fn the_configuration_without_a_non_configuration_item_is_still_the_whole_draft() {
    // Not every item is checked, so the partial path really runs: the configuration it builds
    // from the paths is the draft.
    let model = busy_model();
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &RecapId::Base, false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    assert_eq!(
        request.params().config.as_ref(),
        Some(model.config().draft())
    );
    assert!(request.params().composition.is_none());
    assert!(request.params().effects.is_some());
}

// ---------------------------------------------------------------------------------------------
// Partial saves
// ---------------------------------------------------------------------------------------------

#[test]
fn everything_checked_is_exactly_the_full_save() {
    let model = busy_model();
    let recap = model.recap();
    let full = model.build_save(SaveScope::All).unwrap();
    let kept = model
        .build_save_with(SaveScope::All, &SaveView::kept(&Kept::all(&recap)))
        .unwrap();
    assert_eq!(kept.params_value(), full.params_value());
    let view = model
        .build_save_with(SaveScope::All, &SaveView::full())
        .unwrap();
    assert_eq!(view, full);
}

#[test]
fn nothing_checked_is_nothing_to_save() {
    let model = busy_model();
    let error = model
        .build_save_with(SaveScope::All, &SaveView::kept(&Kept::none()))
        .unwrap_err();
    assert_eq!(error.blockers, [SaveBlocker::NothingToSave]);
    assert_eq!(
        model.save_blockers_with(SaveScope::All, &SaveView::kept(&Kept::none())),
        [SaveBlocker::NothingToSave]
    );
}

#[test]
fn unchecking_re_checking_gives_the_full_save_again() {
    let model = busy_model();
    let recap = model.recap();
    let full = model.build_save(SaveScope::All).unwrap();
    let mut kept = Kept::all(&recap);
    for item in &recap.items {
        kept.set(&recap, &item.id, false);
        assert!(!kept.contains(&item.id));
        kept.set(&recap, &item.id, true);
        assert_eq!(kept, Kept::all(&recap));
        assert_eq!(
            model
                .build_save_with(SaveScope::All, &SaveView::kept(&kept))
                .unwrap()
                .params_value(),
            full.params_value()
        );
    }
}

#[test]
fn an_unchecked_change_stays_a_draft_after_the_save() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][1]["thickness"] = json!(96);
        draft["defaults"]["dock"]["thickness"] = json!(72);
    });
    set_theme_value(&mut model, "palette.primary.500", "#112233");
    let recap = model.recap();
    let left_out = RecapId::Config("defaults.dock.thickness".into());
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &left_out, false);
    assert_eq!(recap.left_out(&kept), 1);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    // The request carries the checked change and not the other one.
    let sent = request.params().config.as_ref().unwrap();
    assert_eq!(sent["surface"][1]["thickness"], json!(96));
    assert_eq!(sent["defaults"]["dock"]["thickness"], json!(60));
    assert!(request.params().appearance.is_some());
    let outcome = model.apply_save_response(&request, &saved()).unwrap();
    assert!(matches!(outcome, SaveOutcome::Saved(_)));
    // The draft keeps both values, the baseline holds only what was sent.
    assert_eq!(
        model.config().draft()["defaults"]["dock"]["thickness"],
        json!(72)
    );
    assert_eq!(
        model.config().baseline()["defaults"]["dock"]["thickness"],
        json!(60)
    );
    assert_eq!(
        model.config().baseline()["surface"][1]["thickness"],
        json!(96)
    );
    assert!(model.config().is_dirty());
    assert!(!model.theme().is_dirty());
    // The recap now only holds what was left out.
    let after = model.recap();
    assert_eq!(after.items.len(), 1);
    assert_eq!(after.items[0].id, left_out);
    // And a second save sends it.
    let request = model.build_save(SaveScope::All).unwrap();
    assert_eq!(
        request.params().config.as_ref().unwrap()["defaults"]["dock"]["thickness"],
        json!(72)
    );
}

#[test]
fn a_zone_keeps_the_modules_that_are_left_out() {
    let mut model = model();
    edit_config(&mut model, |draft| {
        draft["surface"][0]["center"] = json!(["ram", "net", "vol"]);
    });
    let recap = model.recap();
    assert_eq!(recap.items.len(), 2);
    let network = recap
        .items
        .iter()
        .find(|item| item.sentence.contains("Network"))
        .unwrap()
        .id
        .clone();
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &network, false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    assert_eq!(
        request.params().config.as_ref().unwrap()["surface"][0]["center"],
        json!(["ram", "vol"])
    );
    model.apply_save_response(&request, &saved()).unwrap();
    let after = model.recap();
    assert_eq!(after.items.len(), 1);
    assert_eq!(after.items[0].sentence, "Added Network to the Center zone");
    assert_eq!(
        model.config().draft()["surface"][0]["center"],
        json!(["ram", "net", "vol"])
    );
}

#[test]
fn theme_groups_are_saved_apart() {
    let mut model = model();
    set_theme_value(&mut model, "palette.primary.500", "#112233");
    set_theme_value(&mut model, "dock.frame.margin.top", "9px");
    model.theme_mut().set_name("Gloof 2");
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(
        &recap,
        &RecapId::ThemeValue("dock.frame.margin.top".into()),
        false,
    );
    kept.set(&recap, &RecapId::ThemeName, false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    let appearance = request.params().appearance.as_ref().unwrap();
    assert_eq!(appearance.values["palette.primary.500"], "#112233");
    assert_eq!(appearance.values["dock.frame.margin.top"], "4px");
    assert_eq!(appearance.name.as_deref(), Some("Gloof"));
    let mut response = saved();
    response["appearance_name"] = json!("Gloof");
    model.apply_save_response(&request, &response).unwrap();
    assert!(model.theme().is_dirty());
    assert_eq!(model.theme().values()["dock.frame.margin.top"], "9px");
    assert_eq!(model.theme().name(), "Gloof 2");
    assert_eq!(
        model.theme().baseline_values()["palette.primary.500"],
        "#112233"
    );
    let ids: Vec<RecapId> = model
        .recap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect();
    assert_eq!(
        ids,
        [
            RecapId::ThemeValue("dock.frame.margin.top".into()),
            RecapId::ThemeName
        ]
    );
}

#[test]
fn theme_groups_name_their_level_and_the_popups_are_not_the_desktop() {
    let mut model = model();
    set_theme_value(&mut model, "modules.common.padding.left", "9px");
    set_theme_value(&mut model, "surfaces.common.frame.radius", "4px");
    set_theme_value(&mut model, "surfaces.flyout.frame.radius", "6px");
    let groups: Vec<(String, String)> = sentences(&model)
        .into_iter()
        .map(|(group, _, scope)| (group, scope))
        .collect();
    for expected in [
        ("Modules", "All modules"),
        ("Popups", "All popups"),
        ("Flyout", "Only the Flyout"),
    ] {
        assert!(
            groups.contains(&(expected.0.to_owned(), expected.1.to_owned())),
            "{expected:?} in {groups:?}"
        );
    }
    assert!(
        groups.iter().all(|(group, _)| group != DESKTOP),
        "no popup falls into the desktop: {groups:?}"
    );
}

#[test]
fn the_composition_is_saved_by_member() {
    let mut model = model();
    model.composition_mut().set_base("violet");
    model.composition_mut().set_layers(vec![]);
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &RecapId::Layers, false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    let composition = request.params().composition.as_ref().unwrap();
    assert_eq!(composition.base.as_deref(), Some("violet"));
    assert_eq!(composition.layers, None);
    model.apply_save_response(&request, &saved()).unwrap();
    assert!(model.composition().is_dirty());
    assert_eq!(model.composition().active().base.as_deref(), Some("violet"));
    assert_eq!(model.composition().active().layers, ["wide-dock"]);
    assert_eq!(model.recap().items.len(), 1);
}

#[test]
fn effects_imports_and_deletions_are_saved_by_item() {
    let mut model = model();
    model.effects_mut().stage_import(EffectImport {
        effect_id: "snow".into(),
        filename: "snow.zip".into(),
        archive_base64: "AA==".into(),
    });
    model.effects_mut().stage_deletion("blur");
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &RecapId::EffectDelete("blur".into()), false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    let effects = request.params().effects.as_ref().unwrap();
    assert_eq!(effects.imports.len(), 1);
    assert!(effects.deletions.is_empty());
    model.apply_save_response(&request, &saved()).unwrap();
    assert!(model.effects().imports().is_empty());
    assert_eq!(model.effects().deletions(), ["blur"]);
}

// ---------------------------------------------------------------------------------------------
// Dependencies
// ---------------------------------------------------------------------------------------------

fn effect_on_new_dock() -> SettingsModel {
    let mut model = model();
    new_dock(&mut model);
    model.effects_mut().edit(|content| {
        content.assignments.push(json!({
            "effect": "blur", "enabled": true,
            "scope": { "kind": "surfaces", "ids": ["dock-2"] }
        }));
    });
    model
}

#[test]
fn an_effect_on_a_new_dock_requires_the_dock() {
    let model = effect_on_new_dock();
    let recap = model.recap();
    let dock = RecapId::Config("surface[dock-2]".into());
    let effect = recap.item(&RecapId::Effect("blur".into())).unwrap();
    assert_eq!(effect.requires, std::slice::from_ref(&dock));
    assert!(recap.item(&dock).unwrap().requires.is_empty());
}

#[test]
fn unchecking_the_dock_unchecks_the_effect_and_checking_it_again_brings_it_back() {
    let model = effect_on_new_dock();
    let recap = model.recap();
    let dock = RecapId::Config("surface[dock-2]".into());
    let effect = RecapId::Effect("blur".into());
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &dock, false);
    assert!(!kept.contains(&effect), "the effect follows the dock");
    // Nothing is left to save: the dock and the effect were the only changes.
    assert!(
        model
            .build_save_with(SaveScope::All, &SaveView::kept(&kept))
            .is_err()
    );
    // Checking the effect alone brings the dock back.
    let mut kept = Kept::none();
    kept.set(&recap, &effect, true);
    assert!(kept.contains(&dock));
    // Re-checking the dock restores the effect it had taken out.
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &dock, false);
    kept.set(&recap, &dock, true);
    assert_eq!(kept, Kept::all(&recap));
    // An effect unchecked by hand stays unchecked when the dock comes back.
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &effect, false);
    kept.set(&recap, &dock, false);
    kept.set(&recap, &dock, true);
    assert!(kept.contains(&dock) && !kept.contains(&effect));
}

#[test]
fn a_save_without_the_dock_never_names_it() {
    let mut model = effect_on_new_dock();
    // A property of an existing dock goes along, so that the save is not empty.
    edit_config(&mut model, |draft| {
        draft["surface"][1]["thickness"] = json!(96)
    });
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &RecapId::Config("surface[dock-2]".into()), false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    let config = request.params().config.as_ref().unwrap();
    assert_eq!(config["surface"].as_array().unwrap().len(), 2);
    assert!(request.params().effects.is_none(), "{:?}", request.params());
}

#[test]
fn removing_an_instance_needs_the_effects_that_stop_naming_it() {
    let mut model = model();
    model.effects_mut().edit(|content| {
        content.assignments[0] = json!({
            "effect": "glow", "enabled": true,
            "scope": { "kind": "surfaces", "ids": ["main-dock", "top"] }
        });
    });
    // The baseline now names the dock; commit it as the saved state.
    let request = model.build_save(SaveScope::All).unwrap();
    model.apply_save_response(&request, &saved()).unwrap();
    assert!(model.recap().is_empty());
    assert!(model.delete_instance(loof_settings_model::nav::ObjectKind::Dock, "main-dock", &[]));
    let recap = model.recap();
    let removal = recap
        .item(&RecapId::Config("surface[main-dock]".into()))
        .unwrap();
    assert_eq!(removal.requires, [RecapId::Effect("glow".into())]);
    // Keeping the removal keeps the effect that stops naming the dock.
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &RecapId::Effect("glow".into()), false);
    assert!(!kept.contains(&removal.id));
}

// ---------------------------------------------------------------------------------------------
// The restart
// ---------------------------------------------------------------------------------------------

#[test]
fn the_restart_is_announced_only_when_a_kept_item_costs_one() {
    let mut model = model();
    // Live: a Module added to a zone, a Launcher setting, a Theme value.
    edit_config(&mut model, |draft| {
        draft["surface"][0]["center"] = json!(["ram", "net"]);
        draft["launcher"]["width"] = json!(700);
    });
    set_theme_value(&mut model, "palette.primary.500", "#112233");
    let recap = model.recap();
    assert!(!recap.restart);
    assert!(recap.items.iter().all(|item| item.cost == Cost::Live));
    // A new object restarts nothing either: the Save relaunches the host alone.
    new_dock(&mut model);
    assert!(!model.recap().restart);
    // One restarting change. No built-in setting needs a restart any more: what still does
    // is an option of an installed Module, which the registry does not declare live.
    edit_config(&mut model, |draft| {
        draft["surface"][1]
            .as_object_mut()
            .unwrap()
            .entry("end")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "installed-gauge", "face": "round" }));
    });
    let recap = model.recap();
    assert!(recap.restart);
    assert_eq!(recap.restart_count(&Kept::all(&recap)), 1);
    let gauge = recap
        .items
        .iter()
        .find(|item| item.cost == Cost::Restart)
        .expect("the installed Module's option")
        .id
        .clone();
    let mut kept = Kept::all(&recap);
    assert!(recap.restart_with(&kept));
    kept.set(&recap, &gauge, false);
    assert!(!recap.restart_with(&kept));
    assert_eq!(recap.left_out(&kept), 1);
    // The model's own check agrees on the configuration that would be sent.
    let live = model.config_schema().live_options();
    for (kept, restarts) in [(Kept::all(&recap), true), (kept, false)] {
        let request = model
            .build_save_with(SaveScope::All, &SaveView::kept(&kept))
            .unwrap();
        let sent = request.params().config.as_ref().unwrap();
        assert_eq!(
            !loof_ipc::live_config::differs_only_by_live_options(
                model.config().baseline(),
                sent,
                &live
            ),
            restarts
        );
        assert_eq!(recap.restart_with(&kept), restarts);
    }
}

#[test]
fn a_blocker_on_a_left_out_part_does_not_block_the_rest() {
    // The Theme name is empty: saving the Theme is refused, saving something else is not.
    let mut model = model();
    set_theme_value(&mut model, "palette.primary.500", "#112233");
    model.theme_mut().set_name("");
    edit_config(&mut model, |draft| draft["hide_taskbar"] = json!(false));
    let recap = model.recap();
    let all = Kept::all(&recap);
    assert!(matches!(
        model
            .save_blockers_with(SaveScope::All, &SaveView::kept(&all))
            .as_slice(),
        [SaveBlocker::ThemeInvalid(_)]
    ));
    let mut kept = all;
    kept.set(&recap, &RecapId::ThemeName, false);
    // The name stays as it was: the Theme part is valid again.
    assert!(
        model
            .save_blockers_with(SaveScope::All, &SaveView::kept(&kept))
            .is_empty()
    );
    kept.set(
        &recap,
        &RecapId::ThemeValue("palette.primary.500".into()),
        false,
    );
    assert!(
        model
            .save_blockers_with(SaveScope::All, &SaveView::kept(&kept))
            .is_empty()
    );
}

// ---------------------------------------------------------------------------------------------
// A value of the Look left out alone
// ---------------------------------------------------------------------------------------------

const ACCENT: &str = "palette.primary.500";
const ICONS: &str = "icons.pack";
const RADIUS: &str = "shape.radius";

/// The accent, the icons and the radius changed: three values of the one Look.
fn look_model() -> SettingsModel {
    let mut model = model();
    set_theme_value(&mut model, ACCENT, "#e8584f");
    set_theme_value(&mut model, ICONS, "phosphor");
    set_theme_value(&mut model, RADIUS, "12px");
    model
}

#[test]
fn each_look_value_is_an_item_and_the_count_counts_values() {
    let model = look_model();
    let recap = model.recap();
    for key in [ACCENT, ICONS, RADIUS] {
        let item = recap
            .item(&RecapId::ThemeValue(key.to_owned()))
            .unwrap_or_else(|| panic!("{key} is not an item"));
        assert_eq!(item.cluster.as_deref(), Some("Appearance"));
        assert!(item.value.is_some());
    }
    assert_eq!(recap.items.len(), 3);
    let look = cluster(&recap, DESKTOP, "Appearance: 3 values changed");
    assert_eq!(
        look.state(&Kept::all(&recap)),
        loof_settings_model::GroupState::All
    );
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &RecapId::ThemeValue(ICONS.to_owned()), false);
    assert_eq!(recap.left_out(&kept), 1, "N changes counts the values");
    assert_eq!(look.state(&kept), loof_settings_model::GroupState::Some);
    // The box of the line checks them all again, then unchecks them all.
    kept.toggle_all(&recap, &look.ids());
    assert_eq!(look.state(&kept), loof_settings_model::GroupState::All);
    kept.toggle_all(&recap, &look.ids());
    assert_eq!(look.state(&kept), loof_settings_model::GroupState::None);
    assert_eq!(recap.left_out(&kept), 3);
}

#[test]
fn a_value_alone_in_its_group_is_a_line_of_its_own() {
    let mut model = model();
    set_theme_value(&mut model, ACCENT, "#e8584f");
    let recap = model.recap();
    assert!(matches!(
        recap.rows(DESKTOP).as_slice(),
        [loof_settings_model::Row::Item(_)]
    ));
}

#[test]
fn leaving_the_icons_out_saves_the_accent_and_the_radius_of_the_theme() {
    let mut model = look_model();
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &RecapId::ThemeValue(ICONS.to_owned()), false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    let appearance = request.params().appearance.as_ref().unwrap();
    assert_eq!(appearance.values[ACCENT], "#e8584f");
    assert_eq!(appearance.values[RADIUS], "12px");
    assert!(
        !appearance.values.contains_key(ICONS),
        "the icons stay a draft: {:?}",
        appearance.values
    );
    let mut response = saved();
    response["appearance_name"] = json!("Gloof");
    model.apply_save_response(&request, &response).unwrap();
    // The icons are still a draft, and the only change left.
    assert_eq!(model.theme().values()[ICONS], "phosphor");
    assert_eq!(model.theme().baseline_values()[ACCENT], "#e8584f");
    assert!(!model.theme().baseline_values().contains_key(ICONS));
    let ids: Vec<RecapId> = model
        .recap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect();
    assert_eq!(ids, [RecapId::ThemeValue(ICONS.to_owned())]);
}

fn layer_snapshot() -> Snapshot {
    let mut snapshot = snapshot();
    snapshot.appearance["library"]["themes"]
        .as_array_mut()
        .unwrap()
        .push(
            json!({ "id": "calm", "name": "Calm", "kind": "layer", "revision": "rev-calm",
                      "values": { ACCENT: "#112233", RADIUS: "4px" } }),
        );
    snapshot.appearance["library"]["active_layers"] = json!(["wide-dock", "calm"]);
    snapshot
}

#[test]
fn leaving_the_icons_of_a_layer_out_saves_its_accent_and_its_radius() {
    let mut model = SettingsModel::new();
    model.adopt_snapshot(&layer_snapshot()).expect("snapshot");
    let write = |model: &mut SettingsModel, key: &str, value: &str| {
        model
            .write_look(
                &loof_settings_model::layer_drafts::DocKey::Layer("calm".into()),
                key,
                value,
            )
            .expect("written");
    };
    write(&mut model, ACCENT, "#e8584f");
    write(&mut model, ICONS, "phosphor");
    write(&mut model, RADIUS, "12px");
    let recap = model.recap();
    let value = |key: &str| RecapId::LayerValue {
        layer: "calm".into(),
        key: key.to_owned(),
    };
    // A layer that exists and keeps its name has no item of its own: its values are the items.
    assert!(recap.item(&RecapId::Layer("calm".into())).is_none());
    let look = cluster(&recap, "Layer Calm", "Appearance: 3 values changed");
    assert_eq!(look.ids().len(), 3);
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &value(ICONS), false);
    assert_eq!(recap.left_out(&kept), 1);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    let sent = &request.params().layers["calm"];
    assert_eq!(sent.values[ACCENT], "#e8584f");
    assert_eq!(sent.values[RADIUS], "12px");
    assert!(!sent.values.contains_key(ICONS), "{:?}", sent.values);
}

/// The line of a cluster says what would be saved once only some values are checked.
#[test]
fn a_partly_checked_cluster_says_how_many_values_are_kept() {
    let model = look_model();
    let recap = model.recap();
    let look = cluster(&recap, DESKTOP, "Appearance: 3 values changed");
    let mut kept = Kept::all(&recap);
    assert_eq!(look.sentence_for(&kept), "Appearance: 3 values changed");
    kept.set(&recap, &RecapId::ThemeValue(ICONS.to_owned()), false);
    assert_eq!(look.sentence_for(&kept), "Appearance: 2 of 3 values");
    kept.set_all(&recap, &look.ids(), false);
    assert_eq!(look.sentence_for(&kept), "Appearance: 3 values changed");
}

#[test]
fn what_an_object_keeps_of_an_effect_reads_old_then_new() {
    // A Bar turns the first Effect off for itself, and takes its own strength: a change of that
    // Bar, listed under it.
    let mut model = model();
    model.effects_mut().edit(|content| {
        content.assignments[0]["overrides"] =
            json!({ "top": { "enabled": false, "parameters": { "strength": 5 } } });
    });
    let recap = model.recap();
    let item = recap
        .items
        .iter()
        .find(|item| matches!(item.id, RecapId::Effect(_)))
        .expect("the Effect");
    assert_eq!(item.group, "Bar top");
    let lines: Vec<(String, String, String, String)> = item
        .details
        .iter()
        .map(|detail| {
            (
                detail.path.clone(),
                detail.label.clone(),
                detail.before.clone(),
                detail.after.clone(),
            )
        })
        .collect();
    // Two lines under one sentence that names the Effect: they do not say it again.
    assert_eq!(item.sentence, "Effects \u{203a} Glow: 2 settings changed");
    assert!(lines.iter().all(|line| line.0.is_empty()), "{lines:?}");
    // Never `default → edited`: the value the Bar had was the Effect's own.
    assert!(
        lines
            .iter()
            .any(|line| line.1 == "Enabled" && line.2 == "on" && line.3 == "off"),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.1 == "Strength" && line.3 == "5"),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .all(|line| line.2 != "edited" && line.3 != "edited"),
        "{lines:?}"
    );

    // What the Effect is for every object it reaches is under `Effects`; changed both ways, the
    // assignment stays one line there, which names the Bar.
    model.effects_mut().edit(|content| {
        content.assignments[0]["parameters"] = json!({ "strength": 2 });
    });
    let recap = model.recap();
    let item = recap
        .items
        .iter()
        .find(|item| matches!(item.id, RecapId::Effect(_)))
        .expect("the Effect");
    assert_eq!(item.group, "Effects");
    let paths: Vec<&str> = item
        .details
        .iter()
        .map(|detail| detail.path.as_str())
        .collect();
    assert!(paths.contains(&""), "{paths:?}");
    assert!(paths.contains(&"Bar top"), "{paths:?}");
}
