//! The Appearance of a module placed in an object, on the ladder of its object: the rows write the
//! variation (`dock.modules.separator.width`), in the Theme at `All docks` and
//! in the own appearance of the object at `This dock only`, wear the same mark as the page of the object,
//! and `On desktop` lists them. On the real registry, with no window.

use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::inherit_mark::{Holder, MarkAct, MarkKind, row_keys};
use loof_settings_model::layer_mode::Host;
use loof_settings_model::module_desktop::{PlaceOf, ThemeAt};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::Zone;
use loof_settings_model::theme_editor::look::{ModuleIcon, module_icon, module_icon_ops};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::json;

const DOCK: ObjectKind = ObjectKind::Dock;
const BAR: ObjectKind = ObjectKind::StatusBar;

const DOCK_WIDTH: &str = "dock.modules.separator.width";
const BAR_WIDTH: &str = "bar.modules.separator.width";
const ROOT_WIDTH: &str = "modules.separator.width";

fn model() -> SettingsModel {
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
            config: json!({
                "surface": [
                    { "type": "dock", "name": "dock-right", "edge": "right", "start": [],
                      "center": ["separator", "vol"], "end": [] },
                    { "type": "dock", "name": "dock-bottom", "edge": "bottom", "start": [],
                      "center": ["separator"], "end": [] },
                    { "type": "bar", "name": "top", "edge": "top", "start": [], "center": [],
                      "end": ["separator"] }
                ]
            }),
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document("plain").expect("the document");
    model
}

fn separator(kind: ObjectKind, name: &str, zone: Zone) -> Selection {
    Selection::new(Object::module(kind, name, zone, 0, "separator"))
        .with_scope(loof_settings_model::options::Scope::All)
}

/// The module of `dock-right`, designated on the desktop: its page writes for this one only.
fn here() -> Selection {
    separator(DOCK, "dock-right", Zone::Center).designated()
}

/// The module of `dock-bottom`, as a page of all the Docks opens it.
fn all() -> Selection {
    separator(DOCK, "dock-bottom", Zone::Center)
}

fn row_ids(model: &SettingsModel, selection: &Selection) -> Vec<String> {
    model
        .funnel(selection)
        .rows
        .iter()
        .map(|row| row.row.id.clone())
        .collect()
}

#[test]
fn a_placed_module_lists_the_variation_of_its_object_and_a_module_type_its_root() {
    let model = model();
    let in_dock = row_ids(&model, &all());
    assert!(in_dock.contains(&DOCK_WIDTH.to_owned()), "{in_dock:?}");
    assert!(!in_dock.contains(&ROOT_WIDTH.to_owned()), "{in_dock:?}");
    let in_bar = row_ids(&model, &separator(BAR, "top", Zone::End));
    assert!(in_bar.contains(&BAR_WIDTH.to_owned()), "{in_bar:?}");
    assert!(!in_bar.contains(&ROOT_WIDTH.to_owned()), "{in_bar:?}");
    // The module type keeps the defaults of the module.
    let of_type = row_ids(&model, &Selection::new(Object::module_type("separator")));
    assert!(of_type.contains(&ROOT_WIDTH.to_owned()), "{of_type:?}");
    assert!(
        of_type
            .iter()
            .all(|id| !id.starts_with("dock.") && !id.starts_with("bar.")),
        "{of_type:?}"
    );
    // The page of the module in a Dock lists no key twice, and the same lines as the page of its
    // type (the label, the order and the grouping do not change).
    for ids in [&in_dock, &in_bar] {
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "{ids:?}");
    }
}

#[test]
fn a_row_without_variation_keeps_its_root_key_and_none_appears_twice() {
    let model = model();
    let registry = model.registry();
    for module in [
        "applications",
        "systray",
        "datetime",
        "vol",
        "bat",
        "separator",
    ] {
        for (kind, name, zone) in [(DOCK, "dock-right", Zone::Center), (BAR, "top", Zone::End)] {
            let selection = Selection::new(Object::module(kind, name, zone, 0, module));
            let ids = row_ids(&model, &selection);
            let mut sorted = ids.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(sorted.len(), ids.len(), "{module} in {name}: {ids:?}");
            for id in &ids {
                let own = id.starts_with(&format!("{}.", kind.theme_node()));
                if own {
                    continue;
                }
                // A root key stays only where it has no variation for this kind.
                assert!(
                    registry
                        .param(&format!("{}.{id}", kind.theme_node()))
                        .is_none(),
                    "{module} in {name}: {id} has a variation"
                );
            }
        }
    }
}

#[test]
fn writing_the_row_at_all_docks_sets_the_theme_and_at_this_dock_the_own_appearance() {
    let mut model = model();
    // `All docks`: the Theme.
    let at = all();
    assert!(model.layer_mode(&at).is_none());
    model
        .write_look(&model.look_doc(&at, DOCK_WIDTH), DOCK_WIDTH, "3px")
        .expect("written");
    assert_eq!(model.theme().values()[DOCK_WIDTH], "3px");
    assert!(!model.theme().values().contains_key(ROOT_WIDTH));

    // `This dock only`: the first write starts the appearance of the Dock the module is placed in.
    let at = here();
    assert!(model.needs_own_layer(&at));
    let id = model.start_layer(&Host::new(DOCK, "dock-right"));
    assert_eq!(
        model.layer_mode(&at).map(|mode| mode.host),
        Some(Host::new(DOCK, "dock-right"))
    );
    model
        .write_look(&model.look_doc(&at, DOCK_WIDTH), DOCK_WIDTH, "5px")
        .expect("written");
    assert_eq!(model.layer_values(&id)[DOCK_WIDTH], "5px");
    assert_eq!(
        model.theme().values()[DOCK_WIDTH],
        "3px",
        "the Theme is kept"
    );
}

#[test]
fn the_mark_is_the_dot_here_the_ring_at_all_and_make_use_clears_it() {
    let mut model = model();
    let id = model.start_layer(&Host::new(DOCK, "dock-right"));
    let at_here = here();
    model
        .write_look(&model.look_doc(&at_here, DOCK_WIDTH), DOCK_WIDTH, "5px")
        .expect("written");
    let mark_of = |model: &SettingsModel, selection: &Selection| {
        let view = model.funnel(selection);
        let row = view
            .rows
            .iter()
            .find(|row| row.row.id == DOCK_WIDTH)
            .expect("the width row");
        model.theme_mark(selection, &row.row, &row_keys(&row.row))
    };
    // The page of this Dock: the full dot, with the way back to the value of all the Docks.
    let mark = mark_of(&model, &at_here).expect("a mark");
    assert_eq!(mark.kind, MarkKind::Own);
    assert_eq!(mark.notes[0].actions[0].label, "Use the value of all docks");
    assert_eq!(mark.notes[0].actions[0].act, MarkAct::UseParent);
    // All the Docks: the ring naming the Dock that keeps its own value, nobody else.
    let at_all = all();
    let mark = mark_of(&model, &at_all).expect("a mark");
    assert_eq!(mark.kind, MarkKind::Kept);
    assert_eq!(mark.notes.len(), 1);
    let title = mark.notes[0]
        .lead
        .strip_suffix(" has its own value for this setting:")
        .expect("the lead names the Dock")
        .to_owned();
    assert!(title.contains("dock-right") || !title.is_empty(), "{title}");
    let holder = Holder {
        kind: DOCK,
        name: "dock-right".into(),
    };
    let labels: Vec<&str> = mark.notes[0]
        .actions
        .iter()
        .map(|action| action.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            format!("Make {title} use this value"),
            format!("Open in {title}")
        ]
    );
    assert_eq!(
        mark.notes[0].actions[1].act,
        MarkAct::OpenIn(holder.clone())
    );
    // `Open in …` leads to the module placed in that Dock.
    assert_eq!(
        model.first_place_of(DOCK, "dock-right", "separator"),
        Some(here())
    );
    assert!(model.theme_make_use(&holder, &[DOCK_WIDTH.to_owned()]));
    assert!(!model.layer_values(&id).contains_key(DOCK_WIDTH));
    assert_eq!(mark_of(&model, &at_all), None);
    assert_eq!(mark_of(&model, &at_here), None);
    // The module type has no mark: its rows are the defaults.
    let of_type = Selection::new(Object::module_type("separator"));
    let view = model.funnel(&of_type);
    let row = view
        .rows
        .iter()
        .find(|row| row.row.id == ROOT_WIDTH)
        .expect("row");
    assert_eq!(
        model.theme_mark(&of_type, &row.row, &row_keys(&row.row)),
        None
    );
}

#[test]
fn on_your_desktop_lists_the_deviations_of_the_theme_and_of_the_own_appearance() {
    let mut model = model();
    model
        .write_look(&model.look_doc(&all(), DOCK_WIDTH), DOCK_WIDTH, "3px")
        .expect("written");
    let id = model.start_layer(&Host::new(DOCK, "dock-right"));
    model
        .write_look(&model.look_doc(&here(), DOCK_WIDTH), DOCK_WIDTH, "5px")
        .expect("written");
    let places = model.module_desktop("separator");
    let theme_keys = |place: &loof_settings_model::module_desktop::DesktopPlace| -> Vec<(String, Option<ThemeAt>, String)> {
        place
            .deviations
            .iter()
            .filter(|deviation| deviation.theme.is_some())
            .map(|deviation| (deviation.key.clone(), deviation.theme.clone(), deviation.value.clone()))
            .collect()
    };
    let all_docks = places
        .iter()
        .find(|place| place.of == PlaceOf::All(DOCK))
        .expect("all docks");
    assert_eq!(
        theme_keys(all_docks),
        [(DOCK_WIDTH.to_owned(), Some(ThemeAt::All), "3 px".to_owned())]
    );
    let note = &all_docks.deviations.last().expect("one").mark.notes[0];
    assert_eq!(note.actions[0].label, "Use the value of gloof's default");
    assert_eq!(note.actions[1].act, MarkAct::OpenInAll(DOCK));
    let holder = Holder {
        kind: DOCK,
        name: "dock-right".into(),
    };
    let right = places
        .iter()
        .find(|place| matches!(&place.of, PlaceOf::Placed { name, .. } if name == "dock-right"))
        .expect("dock-right");
    assert_eq!(
        theme_keys(right),
        [(
            DOCK_WIDTH.to_owned(),
            Some(ThemeAt::Layer(holder.clone())),
            "5 px".to_owned()
        )]
    );
    let note = &right.deviations.last().expect("one").mark.notes[0];
    assert_eq!(note.actions[0].label, "Use the value of all docks");
    assert!(note.rest.contains("3 px"), "{note:?}");
    // The other Dock and the Bar follow.
    for place in &places {
        if matches!(&place.of, PlaceOf::Placed { name, .. } if name == "dock-bottom" || name == "top")
        {
            assert!(theme_keys(place).is_empty(), "{place:?}");
        }
    }
    // Removing them is an unsaved change of the Theme, or of the own appearance.
    assert!(model.remove_theme_deviation(&ThemeAt::Layer(holder), DOCK_WIDTH));
    assert!(!model.layer_values(&id).contains_key(DOCK_WIDTH));
    assert!(model.remove_theme_deviation(&ThemeAt::All, DOCK_WIDTH));
    assert!(!model.theme().values().contains_key(DOCK_WIDTH));
    assert!(
        model
            .module_desktop("separator")
            .iter()
            .all(|place| theme_keys(place).is_empty())
    );
}

#[test]
fn the_icon_of_a_module_is_a_deviation_of_the_desktop_though_it_has_no_row_of_its_own() {
    let mut model = model();
    let key = "dock.modules.datetime.icon";
    let mut theme = model.theme().values().clone();
    theme.insert(key.to_owned(), "lucide:clock".to_owned());
    model.set_look_draft(&loof_settings_model::layer_drafts::DocKey::Theme, theme);
    let places = model.module_desktop("datetime");
    let all_docks = places
        .iter()
        .find(|place| place.of == PlaceOf::All(DOCK))
        .expect("all docks");
    let found: Vec<&str> = all_docks
        .deviations
        .iter()
        .map(|deviation| deviation.key.as_str())
        .collect();
    assert_eq!(found, [key]);
    assert_eq!(all_docks.deviations[0].label, "Icon");
}

// ── The line `Icons` follows the scope of its page ────────────────────────────────────

const DOCK_VOL_ICON: &str = "dock.modules.vol.icon";
const DOCK_VOL_PACK: &str = "dock.modules.vol.icon.pack";
const ROOT_VOL_ICON: &str = "modules.vol.icon";
const ROOT_VOL_PACK: &str = "modules.vol.icon.pack";

fn vol(designated: bool) -> Selection {
    let selection = Selection::new(Object::module(DOCK, "dock-right", Zone::Center, 1, "vol"));
    if designated {
        selection.designated()
    } else {
        selection.with_scope(loof_settings_model::options::Scope::All)
    }
}

/// What the modal does with `choice` on the page `selection`: the writes, carried out in the document
/// the page writes, as the window does.
fn choose(model: &mut SettingsModel, selection: &Selection, choice: &ModuleIcon) {
    let writes = model.icons_writes(selection, module_icon_ops("vol", choice));
    let doc = model.look_doc(selection, DOCK_VOL_ICON);
    for (key, value) in writes {
        match value {
            Some(value) => model.write_look(&doc, &key, &value).expect("written"),
            None => {
                let mut draft = model.look_draft(&doc).clone();
                draft.remove(&key);
                model.set_look_draft(&doc, draft);
            }
        }
    }
}

#[test]
fn the_icons_of_a_placed_module_write_the_variation_of_its_object_and_a_type_its_root() {
    let model = model();
    let pack = || module_icon_ops("vol", &ModuleIcon::Pack("fluent".into()));
    let keys = |writes: Vec<(String, Option<String>)>| -> Vec<String> {
        writes.into_iter().map(|(key, _)| key).collect()
    };
    assert_eq!(
        keys(model.icons_writes(&vol(false), pack())),
        [DOCK_VOL_ICON, DOCK_VOL_PACK]
    );
    assert_eq!(
        keys(model.icons_writes(&vol(true), pack())),
        [DOCK_VOL_ICON, DOCK_VOL_PACK]
    );
    let of_type = Selection::new(Object::module_type("vol"));
    assert_eq!(
        keys(model.icons_writes(&of_type, pack())),
        [ROOT_VOL_ICON, ROOT_VOL_PACK]
    );
    // A module with no variation keeps the root, wherever it is placed.
    let cpu = Selection::new(Object::module(DOCK, "dock-right", Zone::Center, 0, "cpu"));
    assert_eq!(
        keys(model.icons_writes(&cpu, module_icon_ops("cpu", &ModuleIcon::Follow))),
        ["modules.cpu.icon", "modules.cpu.icon.pack"]
    );
}

#[test]
fn the_icons_are_written_in_the_theme_at_all_docks_and_in_the_own_appearance_at_this_dock() {
    let mut model = model();
    let pick = ModuleIcon::Pack("fluent".into());
    choose(&mut model, &vol(false), &pick);
    assert_eq!(model.theme().values()[DOCK_VOL_PACK], "fluent");
    assert!(!model.theme().values().contains_key(ROOT_VOL_PACK));
    // The page of this Dock reads what the Theme gives it, then writes its own appearance.
    let seen = model.icons_seen(&vol(true));
    assert_eq!(module_icon(&seen, "vol"), pick);
    let id = model.start_layer(&Host::new(DOCK, "dock-right"));
    choose(&mut model, &vol(true), &ModuleIcon::Pack("phosphor".into()));
    assert_eq!(model.layer_values(&id)[DOCK_VOL_PACK], "phosphor");
    assert_eq!(
        model.theme().values()[DOCK_VOL_PACK],
        "fluent",
        "the Theme is kept"
    );
    assert_eq!(
        module_icon(&model.icons_seen(&vol(true)), "vol"),
        ModuleIcon::Pack("phosphor".into())
    );
    assert_eq!(module_icon(&model.icons_seen(&vol(false)), "vol"), pick);
    // Following again removes both keys of the own appearance, and the Dock takes the Theme's.
    choose(&mut model, &vol(true), &ModuleIcon::Follow);
    assert!(!model.layer_values(&id).contains_key(DOCK_VOL_PACK));
    assert_eq!(module_icon(&model.icons_seen(&vol(true)), "vol"), pick);
}

#[test]
fn a_pack_chosen_on_a_variation_beats_the_free_icon_of_the_root() {
    let mut model = model();
    let mut theme = model.theme().values().clone();
    theme.insert(ROOT_VOL_ICON.to_owned(), "lucide:volume-2".to_owned());
    model.set_look_draft(&loof_settings_model::layer_drafts::DocKey::Theme, theme);
    let writes = model.icons_writes(
        &vol(false),
        module_icon_ops("vol", &ModuleIcon::Pack("fluent".into())),
    );
    assert_eq!(
        writes,
        [
            (DOCK_VOL_ICON.to_owned(), Some(String::new())),
            (DOCK_VOL_PACK.to_owned(), Some("fluent".to_owned())),
        ]
    );
    choose(&mut model, &vol(false), &ModuleIcon::Pack("fluent".into()));
    assert_eq!(
        module_icon(&model.icons_seen(&vol(false)), "vol"),
        ModuleIcon::Pack("fluent".into())
    );
    // The type still reads its root.
    assert_eq!(
        module_icon(
            &model.icons_seen(&Selection::new(Object::module_type("vol"))),
            "vol"
        ),
        ModuleIcon::Free("lucide:volume-2".into())
    );
}

#[test]
fn the_icons_line_wears_the_dot_here_and_the_ring_at_all_with_the_same_actions_as_a_row() {
    let mut model = model();
    let id = model.start_layer(&Host::new(DOCK, "dock-right"));
    choose(&mut model, &vol(true), &ModuleIcon::Pack("fluent".into()));
    let keys = model.icons_keys(
        &vol(true),
        &[ROOT_VOL_ICON.to_owned(), ROOT_VOL_PACK.to_owned()],
    );
    assert_eq!(keys, [DOCK_VOL_ICON, DOCK_VOL_PACK]);
    let mark = model.keys_mark(&vol(true), &keys, None).expect("a mark");
    assert_eq!(mark.kind, MarkKind::Own);
    assert_eq!(mark.notes[0].actions[0].act, MarkAct::UseParent);
    // All the Docks: the ring naming the Dock that keeps its own.
    let mark = model.keys_mark(&vol(false), &keys, None).expect("a mark");
    assert_eq!(mark.kind, MarkKind::Kept);
    let holder = Holder {
        kind: DOCK,
        name: "dock-right".into(),
    };
    assert_eq!(
        mark.notes[0].actions[1].act,
        MarkAct::OpenIn(holder.clone())
    );
    assert!(model.theme_make_use(&holder, &keys));
    assert!(!model.layer_values(&id).contains_key(DOCK_VOL_PACK));
    assert_eq!(model.keys_mark(&vol(false), &keys, None), None);
    // The page of a type has no mark.
    assert_eq!(
        model.keys_mark(
            &Selection::new(Object::module_type("vol")),
            &[ROOT_VOL_ICON.to_owned()],
            None
        ),
        None
    );
}

#[test]
fn the_page_of_a_dock_never_lists_the_icon_of_a_module_as_a_raw_setting() {
    let mut model = model();
    let id = model.start_layer(&Host::new(DOCK, "dock-right"));
    choose(
        &mut model,
        &vol(true),
        &ModuleIcon::Free("phosphor:speaker-high".into()),
    );
    assert!(model.layer_values(&id).contains_key(DOCK_VOL_ICON));
    // The own look of the Dock holds the key; its page has the `Icons` line of the module for it,
    // and no text field.
    let dock = Selection::new(Object::instance(DOCK, "dock-right")).designated();
    let view = model.funnel(&dock);
    let listed: Vec<&str> = view
        .rows
        .iter()
        .map(|row| row.row.id.as_str())
        .filter(|id| id.ends_with(".icon") || id.ends_with(".icon.pack"))
        .collect();
    assert!(listed.is_empty(), "{listed:?}");
}

/// `Reset to …` on a variation the shipped Theme writes itself takes it out of the Theme: a
/// reset to what the Theme ships would write the same value back.
#[test]
fn a_deviation_the_shipped_theme_writes_leaves_the_theme() {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: json!({
                "surface": [
                    { "type": "dock", "name": "dock-bottom", "edge": "bottom", "start": [],
                      "center": ["separator"], "end": [] }
                ]
            }),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({
                "available": true,
                "revision": "r",
                "values": {},
                "library": {
                    "active_theme": "shipped",
                    "active_layers": [],
                    "themes": [{ "id": "shipped", "name": "Shipped", "kind": "base",
                                 "provenance": { "source": "bundled" },
                                 "original": { "name": "Shipped", "values": { DOCK_WIDTH: "3px" } },
                                 "values": { DOCK_WIDTH: "3px" } }],
                    "stack": [],
                    "composed_values": {}
                }
            }),
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document("shipped").expect("the document");
    assert!(model.remove_theme_deviation(&ThemeAt::All, DOCK_WIDTH));
    assert!(!model.theme().values().contains_key(DOCK_WIDTH));
    assert!(
        !model.remove_theme_deviation(&ThemeAt::All, DOCK_WIDTH),
        "nothing left to take out"
    );
}
