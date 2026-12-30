//! What the Advanced page asks of the model: the state of a configuration row
//! (product default, modified here), restoring the default without materializing it, the
//! root keys section, the path of validation problems and the page's ↻ marker.

use loof_settings_model::config_diff::diff;
use loof_settings_model::route::{Element, LibraryTab, ObjectTarget};
use loof_settings_model::{
    Cost, Entry, ParamError, SaveLabel, SettingsModel, Snapshot, config_schema::ConfigScope,
};
use serde_json::{Value, json};

fn registry_json() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("readable fixture"))
        .expect("fixture JSON")
}

/// A configuration without `fullscreen_saving` (the product default applies) and with
/// `hide_taskbar = true` (an explicit override, contrary to the `false` default).
fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: json!({
                "version": 9,
                "hide_taskbar": true,
                "defaults": { "dock": { "thickness": 60 } },
                "surface": [
                    { "type": "bar", "name": "top" },
                    { "type": "dock", "name": "main-dock" }
                ]
            }),
            registry: registry_json(),
            appearance: json!({ "available": false, "reason": "test" }),
            effects: json!({ "available": false, "reason": "test" }),
        })
        .expect("valid snapshot");
    model
}

const TASKBAR: &str = "behavior.hide-taskbar";
const SAVING: &str = "behavior.fullscreen-saving";

#[test]
fn a_row_tells_its_value_its_product_default_and_whether_it_is_set_or_modified() {
    let mut model = model();
    let taskbar = model.config_param_state(TASKBAR).unwrap();
    assert_eq!(taskbar.value, "true");
    assert_eq!(taskbar.default, "false");
    assert!(taskbar.explicit && !taskbar.is_default && !taskbar.modified);

    // An absent key: the effective value is the product default.
    let saving = model.config_param_state(SAVING).unwrap();
    assert_eq!(saving.value, saving.default);
    assert!(saving.is_default && !saving.explicit && !saving.modified);

    model.set_param_value(SAVING, "standby").unwrap();
    let saving = model.config_param_state(SAVING).unwrap();
    assert_eq!(saving.value, "standby");
    assert!(!saving.is_default && saving.explicit && saving.modified);

    // The Theme model has no fixed place in the configuration document.
    assert_eq!(
        model.config_param_state("palette.primary.500"),
        Err(ParamError::Unsupported("palette.primary.500".into()))
    );
    assert!(matches!(
        model.config_param_state("no.such"),
        Err(ParamError::Unknown(_))
    ));
}

#[test]
fn an_explicit_value_equal_to_the_default_is_still_a_value_of_the_document() {
    let mut model = model();
    // The baseline has `hide_taskbar = true`: putting the default `false` there writes the value.
    model.set_param_value(TASKBAR, "false").unwrap();
    assert_eq!(model.config().draft()["hide_taskbar"], false);
    let state = model.config_param_state(TASKBAR).unwrap();
    assert!(state.is_default && state.explicit && state.modified);
}

#[test]
fn going_back_to_the_default_of_a_key_the_document_never_had_writes_nothing() {
    let mut model = model();
    model.set_param_value(SAVING, "standby").unwrap();
    assert!(model.config().draft().get("fullscreen_saving").is_some());
    let default = model.config_param_state(SAVING).unwrap().default;
    model.set_param_value(SAVING, &default).unwrap();
    assert!(
        model.config().draft().get("fullscreen_saving").is_none(),
        "the default is not materialized"
    );
    assert!(!model.config().is_dirty());
    assert!(model.pending_changes().is_empty());

    // Also under a parent that the baseline did not have: no empty table remains.
    model
        .set_param_value("bar.defaults.reserved", "52")
        .unwrap();
    assert_eq!(model.config().draft()["defaults"]["bar"]["reserved"], 52);
    let default = model
        .config_param_state("bar.defaults.reserved")
        .unwrap()
        .default;
    model
        .set_param_value("bar.defaults.reserved", &default)
        .unwrap();
    assert!(!model.config().is_dirty(), "{}", model.config().draft());
}

#[test]
fn restoring_the_default_removes_the_key_and_is_a_change_against_an_explicit_baseline() {
    let mut model = model();
    model.reset_param_value(TASKBAR).unwrap();
    assert!(model.config().draft().get("hide_taskbar").is_none());
    let state = model.config_param_state(TASKBAR).unwrap();
    assert!(state.is_default && !state.explicit && state.modified);
    let pending: Vec<(Entry, Cost, usize)> = model
        .pending_changes()
        .into_iter()
        .map(|change| (change.entry, change.cost, change.count))
        .collect();
    assert_eq!(pending, [(Entry::Advanced, Cost::Live, 1)]);
    assert_eq!(model.save_label(), Some(SaveLabel::Save));

    // Restoring what is already at the default does not touch the draft.
    let version = model.config().version();
    model.reset_param_value(SAVING).unwrap();
    assert_eq!(model.config().version(), version);
    assert!(matches!(
        model.reset_param_value("palette.primary.500"),
        Err(ParamError::Unsupported(_))
    ));
}

#[test]
fn every_root_key_of_the_document_belongs_to_advanced() {
    let model = model();
    let root: Vec<&str> = model
        .config_schema()
        .params_in(ConfigScope::Root, |_| true)
        .iter()
        .filter_map(|param| param.key.as_deref())
        .collect();
    assert_eq!(
        root,
        [
            "version",
            "hide_taskbar",
            "fullscreen_saving",
            "customize_modifier"
        ]
    );
    for key in root {
        let changes = diff(&json!({}), &json!({ key: 1 }));
        assert_eq!(changes.len(), 1, "{key}");
        assert_eq!(changes[0].entry, Entry::Advanced, "{key}");
        assert_eq!(changes[0].path, key);
    }
}

#[test]
fn validation_issues_are_addressed_by_the_storage_path_of_the_parameter() {
    let model = model();
    assert_eq!(
        model.config_issue_path(TASKBAR).as_deref(),
        Some("hide_taskbar")
    );
    assert_eq!(
        model.config_issue_path(SAVING).as_deref(),
        Some("fullscreen_saving")
    );
    assert_eq!(
        model
            .config_issue_path("dock.defaults.thickness")
            .as_deref(),
        Some("defaults.dock.thickness")
    );
    assert_eq!(model.config_issue_path("palette.primary.500"), None);
    assert_eq!(model.config_issue_path("no.such"), None);
}

#[test]
fn only_the_pages_of_the_configuration_carry_the_restart_marker() {
    let marked = |element: Element| element.restart_marker();
    assert!(marked(Element::Advanced));
    assert!(marked(Element::StatusBars(None)));
    assert!(marked(Element::Docks(Some(ObjectTarget::All))));
    assert!(marked(Element::ModuleDefaults(None)));
    // Every Launcher setting applies without a restart.
    assert!(!marked(Element::Launcher));
    assert!(!marked(Element::Overview));
    assert!(!marked(Element::Updates));
    assert!(!marked(Element::Theme { document: None }));
    assert!(!marked(Element::Effects { effect: None }));
    assert!(!marked(Element::Library {
        tab: LibraryTab::Themes,
        item: None
    }));
    // No setting, no marker: the "Coming soon" pages.
    assert!(!marked(Element::Switcher));
    assert!(!marked(Element::Island));
}

#[test]
fn every_page_marks_its_cost() {
    use loof_settings_model::cost::Cost;
    let cost = |element: Element| element.page_cost();
    assert_eq!(cost(Element::Advanced), Some(Cost::Restart));
    assert_eq!(cost(Element::Updates), None);
    assert_eq!(cost(Element::StatusBars(None)), Some(Cost::Restart));
    assert_eq!(cost(Element::ModuleDefaults(None)), Some(Cost::Restart));
    assert_eq!(cost(Element::Launcher), Some(Cost::Live));
    // The Theme and the Effects have no page: their items only parse.
    assert_eq!(cost(Element::Theme { document: None }), None);
    assert_eq!(cost(Element::Effects { effect: None }), None);
    assert_eq!(
        cost(Element::Library {
            tab: LibraryTab::Setups,
            item: None
        }),
        Some(Cost::Immediate)
    );
    // Nothing to mark: Overview carries no setting, Switcher and Island have no page.
    assert_eq!(cost(Element::Overview), None);
    assert_eq!(cost(Element::Switcher), None);
    assert_eq!(cost(Element::Island), None);
}

#[test]
fn the_launcher_table_belongs_to_the_launcher_entry_and_nothing_else_does() {
    use loof_settings_model::config_diff::restore_entry;

    // The five keys are `live = true`: a change applies at once, on the Launcher page.
    let schema_model = model();
    assert!(
        schema_model
            .config_schema()
            .params_in(ConfigScope::Launcher, |_| true)
            .iter()
            .all(|param| param.live)
    );

    let baseline = json!({ "hide_taskbar": true });
    let draft = json!({
        "hide_taskbar": false,
        "launcher": { "enabled": true, "shortcut": "Ctrl+Alt+Space" },
    });
    let changes = diff(&baseline, &draft);
    let of = |entry: Entry| -> Vec<&str> {
        changes
            .iter()
            .filter(|change| change.entry == entry)
            .map(|change| change.path.as_str())
            .collect()
    };
    assert_eq!(of(Entry::Advanced), ["hide_taskbar"]);
    assert_eq!(
        of(Entry::Launcher),
        ["launcher.enabled", "launcher.shortcut"]
    );

    // Discarding the Launcher leaves the other pages' edits; discarding Advanced leaves its table.
    let mut restored = draft.clone();
    restore_entry(&baseline, &mut restored, Entry::Launcher);
    assert_eq!(restored, json!({ "hide_taskbar": false }));
    let mut restored = draft.clone();
    restore_entry(&baseline, &mut restored, Entry::Advanced);
    assert_eq!(restored["hide_taskbar"], true);
    assert_eq!(restored["launcher"]["shortcut"], "Ctrl+Alt+Space");
}

#[test]
fn a_launcher_edit_writes_the_launcher_table_and_going_back_to_the_default_drops_it() {
    let mut model = model();
    model.set_param_value("launcher.enabled", "true").unwrap();
    model.set_param_value("launcher.width", "640").unwrap();
    assert_eq!(model.config().draft()["launcher"]["enabled"], true);
    assert_eq!(model.config().draft()["launcher"]["width"], 640);
    assert_eq!(
        model.config_issue_path("launcher.width").as_deref(),
        Some("launcher.width")
    );
    let pending: Vec<_> = model
        .pending_changes()
        .iter()
        .map(|change| (change.entry, change.cost, change.count))
        .collect();
    assert_eq!(pending, [(Entry::Launcher, Cost::Live, 2)]);

    model.set_param_value("launcher.enabled", "false").unwrap();
    model.set_param_value("launcher.width", "560").unwrap();
    assert!(model.config().draft().get("launcher").is_none());
    assert!(!model.has_pending_changes());
}

#[test]
fn the_launcher_page_and_its_options_are_found_by_the_palette() {
    use loof_settings_model::carve::{Face, Object, Selection};
    use loof_settings_model::goto::{GotoTarget, entries, search};
    use loof_settings_model::nav::NoSource;

    let model = model();
    let all = entries(&model, &NoSource);
    let opens = |query: &str| -> Vec<(String, bool)> {
        search(&all, query)
            .into_iter()
            .map(|entry| {
                (
                    entry.title.clone(),
                    matches!(
                        &entry.target,
                        GotoTarget::Carve(selection)
                            if *selection
                                == Selection::new(Object::Launcher).with_face(Face::Options)
                    ),
                )
            })
            .collect()
    };
    // The page, by name.
    assert!(
        opens("launcher")
            .iter()
            .any(|(title, page)| title == "Launcher" && *page)
    );
    // An option, by its label and by its configuration key.
    assert!(
        opens("shortcut")
            .iter()
            .any(|(title, page)| title == "Shortcut" && *page)
    );
    assert!(
        opens("launcher.width")
            .iter()
            .any(|(title, page)| title == "Width" && *page)
    );
}
