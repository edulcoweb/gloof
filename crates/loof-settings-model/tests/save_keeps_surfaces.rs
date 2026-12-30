//! A save never makes a surface disappear unless the recap says it removes it, and a Module that
//! comes, goes, moves or goes in standby on an object that exists costs a plain Save.
//!
//! The configuration is the one of the owner's report of November 3: a Status bar and a Dock that mix
//! short and detailed declarations, without an edge or a monitor, and three other Docks.

use loof_settings_model::carve_pick::{DropRequest, Fate, PlaceRequest};
use loof_settings_model::cost::{Cost, SaveLabel};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::save::{SaveBlocker, SaveScope};
use loof_settings_model::{Kept, RecapId, SaveView, SettingsModel, Snapshot};
use serde_json::{Value, json};

const ALL: [&str; 5] = ["main", "dock-main", "dock-right", "dock", "dock-2"];

fn config() -> Value {
    json!({
        "version": 12,
        "hide_taskbar": true,
        "defaults": { "bar": { "thickness": 36.0 }, "dock": { "edge": "bottom" } },
        "surface": [
            { "type": "bar", "name": "main", "thickness": 38.0,
              "start": [{ "type": "weather", "location_name": "Home" }],
              "center": [{ "type": "brand", "expressions": ["wink"] }, "cpu"],
              "end": ["disk", { "type": "notifications", "gap": 24, "width": 480 }] },
            { "type": "dock", "name": "dock-main", "thickness": 1.0, "auto_hide": false,
              "start": [{ "type": "start", "click": "launcher" }],
              "center": [{ "type": "applications", "separator": true }, "separator"] },
            { "type": "dock", "name": "dock-right", "edge": "bottom",
              "monitor": "edid:LEN:68C7:UTP03B7C",
              "center": [{ "type": "applications", "group_pinned": "ungrouped" }] },
            { "type": "dock", "name": "dock", "edge": "left", "monitor": "primary",
              "center": [{ "type": "datetime", "week_numbers": true }] },
            { "type": "dock", "name": "dock-2", "edge": "top",
              "monitor": "edid:LEN:68C7:UTP03B7C" },
        ],
    })
}

fn snapshot(config: Value) -> Snapshot {
    Snapshot {
        revision: "sha256:before".to_owned(),
        config,
        registry: loof_registry::Registry.to_json(),
        appearance: json!({ "available": false }),
        effects: json!({ "available": false }),
    }
}

fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model.adopt_snapshot(&snapshot(config())).unwrap();
    model
}

fn names(config: &Value) -> Vec<String> {
    config["surface"]
        .as_array()
        .unwrap()
        .iter()
        .map(|surface| surface["name"].as_str().unwrap().to_owned())
        .collect()
}

fn drop_on(surface: &str, module: &str, from: (Zone, usize), fate: Fate) -> DropRequest {
    DropRequest {
        surface: surface.to_owned(),
        module_type: module.to_owned(),
        from,
        to: None,
        to_surface: None,
        fate,
    }
}

fn standby_cpu(model: &mut SettingsModel) {
    model
        .apply_drop(&drop_on("main", "cpu", (Zone::Center, 1), Fate::Standby))
        .unwrap();
}

fn remove_start(model: &mut SettingsModel) {
    model
        .apply_drop(&drop_on(
            "dock-main",
            "start",
            (Zone::Start, 0),
            Fate::Remove,
        ))
        .unwrap();
}

/// What each way of checking the recap sends.
fn every_save(model: &SettingsModel) -> Vec<Option<Value>> {
    let recap = model.recap();
    (0..1u32 << recap.items.len())
        .filter_map(|mask| {
            let mut kept = Kept::none();
            for (at, item) in recap.items.iter().enumerate() {
                if mask & (1 << at) != 0 {
                    kept.set(&recap, &item.id, true);
                }
            }
            let request = model
                .build_save_with(SaveScope::All, &SaveView::kept(&kept))
                .ok()?;
            Some(request.params().config.clone())
        })
        .collect()
}

#[test]
fn a_module_put_in_standby_and_another_removed_lose_no_surface_however_the_recap_is_checked() {
    let mut model = model();
    standby_cpu(&mut model);
    remove_start(&mut model);
    let saves = every_save(&model);
    assert_eq!(saves.len(), 3, "each item alone, then both");
    for config in saves.into_iter().flatten() {
        assert_eq!(names(&config), ALL);
    }
}

#[test]
fn the_standby_left_out_keeps_the_module_shown_and_the_removal_goes_out() {
    let mut model = model();
    standby_cpu(&mut model);
    remove_start(&mut model);
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(
        &recap,
        &RecapId::Config("surface[main].center".to_owned()),
        false,
    );
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    let sent = request.params().config.clone().unwrap();
    assert_eq!(names(&sent), ALL);
    assert_eq!(sent["surface"][0], config()["surface"][0]);
    assert_eq!(sent["surface"][1]["start"], json!([]));
}

#[test]
fn undoing_or_bringing_back_a_standby_before_removing_loses_no_surface() {
    // `Undo`: the draft goes back to what it was.
    let mut undone = model();
    let before = undone.config().draft().clone();
    standby_cpu(&mut undone);
    undone.config_mut().set_draft(before);
    remove_start(&mut undone);
    // `Back on the bar`.
    let mut back = model();
    standby_cpu(&mut back);
    back.apply_place(&PlaceRequest::back_on_the_bar(
        "main",
        "cpu",
        (Zone::Center, 1),
    ))
    .unwrap();
    remove_start(&mut back);
    for model in [undone, back] {
        let recap = model.recap();
        assert_eq!(recap.items.len(), 1, "{:?}", recap.items);
        for config in every_save(&model).into_iter().flatten() {
            assert_eq!(names(&config), ALL);
        }
    }
}

#[test]
fn what_is_left_out_survives_the_restart_without_losing_a_surface() {
    let mut model = model();
    standby_cpu(&mut model);
    remove_start(&mut model);
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(
        &recap,
        &RecapId::Config("surface[main].center".to_owned()),
        false,
    );
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    let mut saved = request.params().config.clone().unwrap();
    model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "saved": true, "revision": "sha256:after",
                     "restart_required": false, "issues": [] }),
        )
        .unwrap();
    // The core writes no empty zone: the new core reads the Dock without its `start`.
    saved["surface"][1].as_object_mut().unwrap().remove("start");
    model.adopt_snapshot(&snapshot(saved)).unwrap();
    model.restore_dropped_drafts().unwrap();
    assert_eq!(names(model.config().draft()), ALL);
    let request = model.build_save(SaveScope::All).unwrap();
    let sent = request.params().config.clone().unwrap();
    assert_eq!(names(&sent), ALL);
    assert_eq!(
        sent["surface"][0]["center"][1],
        json!({ "type": "cpu", "enabled": false })
    );
}

/// The one gesture that takes a surface out of the draft: the recap says it, so it can be seen and
/// left out. A Module's `Remove` selects its object, whose own `Remove` is this gesture.
#[test]
fn removing_an_object_is_told_and_can_be_left_out() {
    let mut model = model();
    // Something else goes out, or leaving the removal out would leave nothing to save.
    standby_cpu(&mut model);
    let plan = model
        .apply_drop(&drop_on(
            "dock-main",
            "start",
            (Zone::Start, 0),
            Fate::Remove,
        ))
        .unwrap();
    assert_eq!(
        plan.selection().object(),
        &loof_settings_model::carve::Object::instance(ObjectKind::Dock, "dock-main")
    );
    assert!(model.delete_instance(ObjectKind::Dock, "dock-main", &[]));
    let recap = model.recap();
    let id = RecapId::Config("surface[dock-main]".to_owned());
    let item = recap.item(&id).expect("the recap tells the removal");
    assert_eq!(item.sentence, "Removes Dock dock-main and its 3 modules");
    assert!(item.removes);
    // The Save relaunches the host alone without it.
    assert_eq!(item.cost, Cost::Live);
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &id, false);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .unwrap();
    assert_eq!(names(request.params().config.as_ref().unwrap()), ALL);
}

/// The guard lets through a removal the recap tells (its refusal is tested with `lost_surfaces`).
#[test]
fn a_full_save_of_a_draft_the_recap_tells_is_not_blocked() {
    let mut model = model();
    assert!(model.delete_instance(ObjectKind::Dock, "dock-main", &[]));
    assert!(
        !model
            .save_blockers(SaveScope::All)
            .iter()
            .any(|blocker| matches!(blocker, SaveBlocker::SurfacesLost(_)))
    );
}

// ---------------------------------------------------------------------------------------------
// The cost
// ---------------------------------------------------------------------------------------------

fn assert_plain_save(model: &SettingsModel, gesture: &str) {
    assert!(model.config_applies_live(), "{gesture}");
    assert_eq!(model.save_label(), Some(SaveLabel::Save), "{gesture}");
    let recap = model.recap();
    assert!(!recap.restart, "{gesture}: {:?}", recap.items);
}

#[test]
fn every_gesture_on_a_module_of_an_object_that_exists_is_a_plain_save() {
    let draft = config();
    for (kind, name) in [
        (ObjectKind::StatusBar, "main"),
        (ObjectKind::Dock, "dock-main"),
        (ObjectKind::Dock, "dock"),
    ] {
        for zone in Zone::ALL {
            for occurrence in objects::occurrences(&draft, kind, name, zone) {
                let from = (zone, occurrence.index);
                let module = occurrence.module_type.as_str();
                for fate in [Fate::Standby, Fate::Remove] {
                    let mut model = model();
                    let plan = model
                        .apply_drop(&drop_on(name, module, from, fate))
                        .unwrap();
                    assert_eq!(plan.cost, Cost::Live, "{name} {module} {fate:?}");
                    assert_plain_save(&model, &format!("{name} {module} {fate:?}"));
                }
            }
        }
    }
}

#[test]
fn adding_a_module_is_a_plain_save_on_each_object() {
    for name in ALL {
        let mut model = model();
        let plan = model
            .apply_place(&PlaceRequest::new_module(name, "datetime", (Zone::End, 0)))
            .unwrap();
        assert_eq!(plan.cost, Cost::Live, "{name}");
        assert_plain_save(&model, name);
    }
}

#[test]
fn moving_a_module_with_its_options_to_another_object_is_a_plain_save() {
    let mut model = model();
    let mut request = drop_on("dock", "datetime", (Zone::Center, 0), Fate::Zone);
    request.to = Some((Zone::End, 0));
    request.to_surface = Some("main".to_owned());
    model.apply_drop(&request).unwrap();
    let moved = objects::occurrence_at(
        model.config().draft(),
        ObjectKind::StatusBar,
        "main",
        Zone::End,
        0,
    )
    .unwrap();
    assert_eq!(moved.module_type, "datetime");
    assert_eq!(moved.options["week_numbers"], json!(true));
    assert_plain_save(&model, "moved");
}

/// A new object restarts nothing any more, the Save relaunches the host alone with it.
#[test]
fn a_new_object_is_a_plain_save() {
    let mut model = model();
    model.config_mut().edit(|config| {
        objects::add_instance(config, ObjectKind::Dock);
    });
    assert_plain_save(&model, "a new Dock");
}

/// What still restarts the shell: an option of an installed Module, which the registry does not
/// declare live. No built-in setting does any more.
#[test]
fn an_option_of_an_installed_module_keeps_its_restart() {
    let mut model = model();
    model.config_mut().edit(|config| {
        config["surface"][0]["end"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "installed-gauge", "face": "round" }));
    });
    assert!(!model.config_applies_live());
    assert_eq!(model.save_label(), Some(SaveLabel::SaveAndRestart));
}
