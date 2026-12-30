//! The gestures of the editor reach the activity log: the draft queues what each one did to
//! the objects and the Modules, with no value and no text beyond names and types, and nothing is
//! told twice.

use loof_ipc::activity::Event;
use loof_settings_model::carve_pick::{DropRequest, Fate};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::Zone;
use loof_settings_model::save::SaveBlocker;
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

fn config() -> Value {
    json!({
        "version": 12,
        "surface": [
            { "type": "bar", "name": "main",
              "start": [{ "type": "weather", "location_name": "Home" }],
              "center": ["clock", "cpu"],
              "end": ["disk"] },
            { "type": "dock", "name": "dock-main",
              "center": [{ "type": "applications", "separator": true }] },
            { "type": "dock", "name": "dock-2" },
        ],
    })
}

fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:before".to_owned(),
            config: config(),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({ "available": false }),
            effects: json!({ "available": false }),
        })
        .unwrap();
    model
}

fn drop_on(module: &str, from: (Zone, usize), fate: Fate) -> DropRequest {
    DropRequest {
        surface: "main".to_owned(),
        module_type: module.to_owned(),
        from,
        to: None,
        to_surface: None,
        fate,
    }
}

fn kinds(events: &[Event]) -> Vec<&str> {
    events.iter().map(|event| event.event.as_str()).collect()
}

#[test]
fn a_module_put_in_standby_then_removed_is_two_events() {
    let mut model = model();
    assert!(model.take_activity().is_empty());

    model
        .apply_drop(&drop_on("cpu", (Zone::Center, 1), Fate::Standby))
        .unwrap();
    let events = model.take_activity();
    assert_eq!(kinds(&events), ["module_standby"]);
    assert_eq!(events[0].details["module"], "cpu");
    assert_eq!(events[0].details["surface"], "main");

    model
        .apply_drop(&drop_on("cpu", (Zone::Center, 1), Fate::Remove))
        .unwrap();
    let events = model.take_activity();
    assert_eq!(kinds(&events), ["module_removed"]);
    assert_eq!(events[0].details["zone"], "center");

    // Taken once: the queue is empty until the next gesture.
    assert!(model.take_activity().is_empty());
}

#[test]
fn deleting_and_renaming_an_object_are_told_once_and_as_what_they_are() {
    let mut model = model();
    assert!(model.delete_instance(ObjectKind::Dock, "dock-main", &[]));
    let events = model.take_activity();
    assert_eq!(kinds(&events), ["object_removed"]);
    assert_eq!(events[0].details["name"], "dock-main");
    assert_eq!(events[0].details["modules"], 1);

    let renamed = model
        .rename_instance(ObjectKind::Dock, "dock-2", "Kitchen")
        .unwrap();
    let events = model.take_activity();
    assert_eq!(kinds(&events), ["object_renamed"], "{events:?}");
    assert_eq!(events[0].details["from"], "dock-2");
    assert_eq!(events[0].details["to"], renamed);
    assert_eq!(events[0].details["kind"], "dock");

    let copy = model
        .duplicate_instance(ObjectKind::StatusBar, "main")
        .unwrap();
    let events = model.take_activity();
    assert_eq!(kinds(&events), ["object_added"]);
    assert_eq!(events[0].details["name"], copy);
}

#[test]
fn a_discard_is_one_event_and_its_restoring_says_nothing_else() {
    let mut model = model();
    // Nothing pending: not a gesture.
    model.discard_all();
    assert!(model.take_activity().is_empty());

    model
        .apply_drop(&drop_on("cpu", (Zone::Center, 1), Fate::Remove))
        .unwrap();
    model.take_activity();
    model.discard_all();
    let events = model.take_activity();
    assert_eq!(kinds(&events), ["discard"]);
    assert_eq!(events[0].details["scope"], "all");
}

#[test]
fn a_refused_save_and_an_undo_carry_words_never_content() {
    let mut model = model();
    model.note_save_blocked(&[SaveBlocker::SurfacesLost(vec!["dock-main".into()])]);
    model.note_undo("module");
    let events = model.take_activity();
    assert_eq!(kinds(&events), ["save_blocked", "undo"]);
    assert_eq!(events[0].details["reasons"], json!(["surfaces_lost"]));
    assert_eq!(events[0].details["surfaces"], json!(["dock-main"]));
    assert_eq!(events[1].details["what"], "module");
}

#[test]
fn a_value_changed_in_the_draft_says_nothing() {
    let mut model = model();
    model.config_mut().edit(|config| {
        config["surface"][0]["thickness"] = json!(60.0);
        config["surface"][0]["start"][0]["location_name"] = json!("Elsewhere");
    });
    assert!(model.take_activity().is_empty());
}
