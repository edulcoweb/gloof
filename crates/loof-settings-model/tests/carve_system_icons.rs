//! The icons of the System menu and of Start: the lines of their Look pages, the keys their
//! modals write, Why and `Show icons`. On the real registry, with no window.

use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::engine::Values;
use loof_settings_model::options::Target;
use loof_settings_model::theme_editor::look::system_icons::{
    ACTIONS, ActionIcon, START_DEFAULT_KEY, SYSTEM_MENU, StartIcon, action_icon,
    action_icon_writes, action_key, action_lines, action_role, button_line,
    follow_system_menu_again, pack_row_icons, role_icon, start_icon, start_icon_key,
    start_icon_writes, start_line, system_menu_pack,
};
use loof_settings_model::theme_editor::look::{
    ModuleIcon, RowMark, follow_foundations_again, module_icon, module_icon_writes,
};
use loof_settings_model::{SettingsModel, Snapshot};
use loof_style::{IconKey, IconPack};
use serde_json::{Value, json};

fn model_in(config: Value) -> SettingsModel {
    let appearance = json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "plain",
            "active_layers": [],
            "themes": [{ "id": "plain", "name": "Plain", "kind": "base", "values": {} }],
            "stack": [],
            "composed_values": {}
        }
    });
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config,
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document("plain").expect("the document");
    model
}

fn values(pairs: &[(&str, &str)]) -> Values {
    pairs
        .iter()
        .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
        .collect()
}

fn page(model: &SettingsModel, kind: &str) -> Vec<String> {
    model
        .funnel(&Selection::new(Object::module_type(kind)))
        .rows
        .iter()
        .map(|row| row.row.id.clone())
        .collect()
}

// ── The roles and the keys ───────────────────────────────────────────────────────────────────────

#[test]
fn every_role_of_the_menu_is_an_icon_every_pack_draws_and_a_key_the_theme_accepts() {
    for pack in IconPack::ALL {
        for role in [
            "power",
            "system.lock",
            "system.sleep",
            "system.sign-out",
            "system.restart",
            "system.shutdown",
        ] {
            let key = role_icon(pack, role).unwrap_or_else(|| panic!("{pack:?} {role}"));
            assert!(IconKey::parse(key).is_some(), "{key} is in no catalogue");
        }
    }
    assert_eq!(
        role_icon(IconPack::Gloof, "system.lock"),
        Some("gloof:lock")
    );
    assert_eq!(
        role_icon(IconPack::Lucide, "system.sleep"),
        Some("lucide:moon")
    );
    assert_eq!(
        role_icon(IconPack::Fluent, "system.lock"),
        Some("fluent:lock-closed")
    );
    assert_eq!(role_icon(IconPack::Lucide, "cpu"), None);
    assert_eq!(action_role("sign-out"), "system.sign-out");
    // What the pack rows draw: six roles, power and shutdown being one icon in a catalogue pack.
    let drawn = pack_row_icons();
    assert!(drawn.contains(&"lucide:power") && drawn.contains(&"lucide:log-out"));
    assert!(drawn.contains(&"phosphor:sign-out") && drawn.contains(&"gloof:gloof-power"));
}

#[test]
fn the_registry_declares_the_keys_and_the_words_of_the_modals() {
    let model = model_in(json!({}));
    let registry = model.registry();
    for action in ACTIONS {
        let param = registry.param(&action_key(action.id)).expect(action.id);
        assert!(!param.keywords.is_empty(), "{}", action.id);
        assert_eq!(param.label, action.name, "the line is named as the menu is");
    }
    for key in ["modules.system-menu.icon", "modules.start.icon"] {
        assert!(
            !registry.param(key).expect(key).keywords.is_empty(),
            "{key}"
        );
    }
}

// ── The lines ────────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_pages_list_icon_color_and_none_of_the_icon_keys() {
    let model = model_in(json!({}));
    for (kind, color) in [
        ("system_menu", "modules.system-menu.icon-color"),
        ("start", "modules.start.icon-color"),
    ] {
        let ids = page(&model, kind);
        assert_eq!(ids[0], color, "{kind}: {ids:?}");
        assert!(
            !ids.iter().any(|id| id.contains(".icon.pack")
                || id.contains("action-icon")
                || id.ends_with(".icon")),
            "{kind}: {ids:?}"
        );
    }
}

#[test]
fn the_button_and_the_actions_are_inherited_until_they_have_an_icon_of_their_own() {
    let saved = values(&[]);
    let button = button_line(&saved, &saved);
    assert_eq!(
        (button.label, button.own, button.parent),
        ("Icons", false, None)
    );
    assert_eq!(button.mark, RowMark::None);
    let actions = action_lines(&saved, &saved);
    let labels: Vec<&str> = actions.iter().map(|line| line.label).collect();
    assert_eq!(
        labels,
        ["Lock", "Sleep", "Sign out", "Restart", "Shut down"]
    );
    assert!(
        actions
            .iter()
            .all(|line| !line.own && line.parent.is_none())
    );
    // An own icon: solid, with the unlink mark and the parent it no longer follows.
    let draft = values(&[
        ("modules.system-menu.icon.pack", "fluent"),
        ("modules.system-menu.action-icon.sleep", "lucide:bed"),
    ]);
    let button = button_line(&draft, &saved);
    assert_eq!(
        (button.own, button.parent, button.mark),
        (true, Some("Theme"), RowMark::Unsaved)
    );
    let actions = action_lines(&draft, &saved);
    assert_eq!(
        (actions[1].own, actions[1].parent, actions[1].mark),
        (true, Some("System menu"), RowMark::Unsaved)
    );
    assert!(!actions[0].own && actions[0].mark == RowMark::None);
    // Saved, the mark is the disc.
    let after = action_lines(&draft, &draft);
    assert_eq!(after[1].mark, RowMark::Changed);
    assert_eq!(button_line(&draft, &draft).mark, RowMark::Changed);
    // Going back to what was saved leaves no mark: following again is no change.
    assert_eq!(action_lines(&saved, &draft)[1].mark, RowMark::Unsaved);
}

#[test]
fn start_is_never_inherited() {
    let saved = values(&[]);
    let line = start_line(&saved, &saved);
    assert_eq!(
        (line.label, line.own, line.parent, line.mark),
        ("Icons", true, None, RowMark::None)
    );
    let draft = values(&[("modules.start.icon", "gloof:gloofy")]);
    assert_eq!(start_line(&draft, &saved).mark, RowMark::Unsaved);
    assert_eq!(start_line(&draft, &draft).mark, RowMark::Changed);
    assert!(start_line(&draft, &draft).own);
}

// ── The writes ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn an_action_writes_its_own_key_and_following_the_menu_again_removes_it_in_one_step() {
    let model = model_in(json!({}));
    let registry = model.registry();
    let start = values(&[("icons.pack", "lucide")]);
    let key = action_key("sign-out");
    assert_eq!(key, "modules.system-menu.action-icon.sign-out");
    let own = action_icon_writes(
        registry,
        &start,
        "sign-out",
        &ActionIcon::Free("lucide:door-open".into()),
    )
    .unwrap();
    assert_eq!(own.get(&key).map(String::as_str), Some("lucide:door-open"));
    assert_eq!(
        action_icon(&own, "sign-out"),
        ActionIcon::Free("lucide:door-open".into())
    );
    assert_eq!(action_icon(&own, "lock"), ActionIcon::Follow);
    // A free icon of gloof's is an icon of an action too.
    let gloof = action_icon_writes(
        registry,
        &start,
        "lock",
        &ActionIcon::Free("gloof:lock".into()),
    )
    .unwrap();
    assert_eq!(
        action_icon(&gloof, "lock"),
        ActionIcon::Free("gloof:lock".into())
    );
    // An icon that names nothing is ignored, as the Bar ignores it.
    let nothing = values(&[(key.as_str(), "lucide:no-such-icon-at-all")]);
    assert_eq!(action_icon(&nothing, "sign-out"), ActionIcon::Follow);
    // Why: Follow System menu again, one key, the other settings untouched.
    let both = values(&[
        ("icons.pack", "lucide"),
        (key.as_str(), "lucide:door-open"),
        ("modules.system-menu.action-icon.lock", "gloof:lock"),
    ]);
    assert_eq!(
        follow_system_menu_again(registry, &both, "sign-out"),
        values(&[
            ("icons.pack", "lucide"),
            ("modules.system-menu.action-icon.lock", "gloof:lock")
        ])
    );
}

#[test]
fn the_button_leaves_foundations_with_a_pack_or_a_free_icon_and_the_menu_follows_the_pack() {
    let model = model_in(json!({}));
    let registry = model.registry();
    let start = values(&[("icons.pack", "lucide")]);
    // The button goes by the segment of the System menu.
    let pack = module_icon_writes(
        registry,
        &start,
        SYSTEM_MENU,
        &ModuleIcon::Pack("fluent".into()),
    )
    .unwrap();
    assert_eq!(
        pack.get("modules.system-menu.icon.pack")
            .map(String::as_str),
        Some("fluent")
    );
    assert_eq!(
        module_icon(&pack, SYSTEM_MENU),
        ModuleIcon::Pack("fluent".into())
    );
    assert_eq!(system_menu_pack(&pack, IconPack::Lucide), IconPack::Fluent);
    // A free icon of gloof's, in place of the pack: the actions follow Foundations again.
    let free = module_icon_writes(
        registry,
        &pack,
        SYSTEM_MENU,
        &ModuleIcon::Free("gloof:gloofy".into()),
    )
    .unwrap();
    assert_eq!(
        free.get("modules.system-menu.icon").map(String::as_str),
        Some("gloof:gloofy")
    );
    assert!(!free.contains_key("modules.system-menu.icon.pack"));
    assert_eq!(system_menu_pack(&free, IconPack::Lucide), IconPack::Lucide);
    assert_eq!(system_menu_pack(&start, IconPack::Lucide), IconPack::Lucide);
    // Follow Foundations again removes both.
    assert_eq!(
        follow_foundations_again(registry, &free, SYSTEM_MENU),
        start
    );
}

#[test]
fn start_writes_one_free_icon_and_its_default_removes_the_key() {
    let model = model_in(json!({}));
    let registry = model.registry();
    let empty = values(&[]);
    assert_eq!(start_icon(&empty), StartIcon::Default);
    assert_eq!(start_icon_key(&empty), START_DEFAULT_KEY);
    let own = start_icon_writes(
        registry,
        &empty,
        &StartIcon::Free("lucide:layout-grid".into()),
    )
    .unwrap();
    assert_eq!(
        own.get("modules.start.icon").map(String::as_str),
        Some("lucide:layout-grid")
    );
    assert_eq!(start_icon_key(&own), "lucide:layout-grid");
    // The quotes of a written value are not part of it.
    assert_eq!(
        start_icon(&values(&[("modules.start.icon", "\"gloof:windows\"")])),
        StartIcon::Free("gloof:windows".into())
    );
    assert_eq!(
        start_icon_writes(registry, &own, &StartIcon::Default).unwrap(),
        empty
    );
}

#[test]
fn the_window_of_a_row_names_the_page_of_a_module_type_by_its_title() {
    let model = model_in(json!({}));
    // Never the id of the type (`system_menu`, `net`).
    assert_eq!(
        model.look_level_name(&Selection::new(Object::module_type("system_menu"))),
        "Every System menu"
    );
    assert_eq!(
        model.config_level_name(&Target::ModuleDefaults("net".to_owned())),
        "Every Network"
    );
}

// ── Show icons ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_page_says_so_when_show_icons_is_off() {
    let mut model = model_in(json!({}));
    let menu = Selection::new(Object::module_type("system_menu"));
    assert!(!model.system_menu_icons_hidden(&menu), "on by default");
    model.write_option(
        &Target::ModuleDefaults("system_menu".to_owned()),
        "icons",
        Some(json!(false)),
    );
    assert!(model.system_menu_icons_hidden(&menu));
    // Only the System menu's page says it.
    assert!(!model.system_menu_icons_hidden(&Selection::new(Object::module_type("start"))));
    assert!(!model.system_menu_icons_hidden(&Selection::new(Object::module_type("cpu"))));
    model.write_option(
        &Target::ModuleDefaults("system_menu".to_owned()),
        "icons",
        Some(json!(true)),
    );
    assert!(!model.system_menu_icons_hidden(&menu));
}
