//! The standby of a Module and Place: a Module that stays declared but is not shown, a
//! click on a zone that puts a Module there, and the words for both.

use loof_settings_model::carve::Object;
use loof_settings_model::carve_pick::{
    DropRefusal, PlaceAction, PlaceRequest, place_plan, place_plan_with,
};
use loof_settings_model::catalog::ModuleLibrary;
use loof_settings_model::config_schema::ConfigSchema;
use loof_settings_model::cost::Entry;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::options::{AddPlan, add_modules_plan};
use loof_settings_model::registry::Registry;
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: ObjectKind = ObjectKind::Dock;
const BAR: ObjectKind = ObjectKind::StatusBar;

fn config() -> Value {
    json!({ "surface": [
        { "type": "bar", "name": "top",
          "start": ["cpu", { "type": "bat", "design": "icon" }, "datetime"],
          "center": ["active_window"], "end": [] },
        { "type": "bar", "name": "side", "start": [], "center": [], "end": ["cpu"] },
        { "type": "dock", "name": "main-dock",
          "start": [], "center": ["applications", "separator"], "end": [] },
        { "type": "dock", "name": "second", "start": [], "center": [], "end": [] }
    ]})
}

fn types(config: &Value, kind: ObjectKind, name: &str, zone: Zone) -> Vec<String> {
    objects::occurrences(config, kind, name, zone)
        .into_iter()
        .map(|occurrence| occurrence.module_type)
        .collect()
}

fn model_with(config: Value) -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config,
            registry: loof_registry::Registry.to_json(),
            appearance: json!({ "available": false }),
            effects: json!({}),
        })
        .expect("the snapshot");
    model
}

fn schema() -> ConfigSchema {
    let registry = Registry::from_value(&loof_registry::Registry.to_json()).expect("the registry");
    ConfigSchema::from_registry(&registry)
}

// -- Standby ----------------------------------------------------------------------------------------

#[test]
fn standby_then_back_gives_the_same_declaration() {
    for at in [(Zone::Start, 0), (Zone::Start, 1), (Zone::Center, 0)] {
        let mut config = config();
        let before = config.clone();
        assert!(objects::set_module_standby(
            &mut config,
            BAR,
            "top",
            at.0,
            at.1,
            true
        ));
        assert_ne!(config, before, "{at:?}");
        let held = objects::occurrence_at(&config, BAR, "top", at.0, at.1).expect("the module");
        assert!(held.standby());
        assert!(objects::set_module_standby(
            &mut config,
            BAR,
            "top",
            at.0,
            at.1,
            false
        ));
        assert_eq!(config, before, "{at:?}");
    }
}

#[test]
fn standby_keeps_the_options_and_the_rank() {
    let mut config = config();
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        1,
        true
    ));
    assert_eq!(
        config["surface"][0]["start"],
        json!(["cpu", { "type": "bat", "design": "icon", "enabled": false }, "datetime"])
    );
    assert_eq!(
        types(&config, BAR, "top", Zone::Start),
        ["cpu", "bat", "datetime"],
        "every rank is where it was"
    );
}

#[test]
fn a_standby_with_nothing_to_hold_writes_nothing() {
    let mut config = config();
    let before = config.clone();
    // Nothing at that place, or no such object.
    assert!(!objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        9,
        true
    ));
    assert!(!objects::set_module_standby(
        &mut config,
        BAR,
        "nowhere",
        Zone::Start,
        0,
        true
    ));
    assert_eq!(config, before);
}

/// The applications of a Dock are a Module like another: the Dock runs without them.
#[test]
fn the_applications_of_a_dock_can_be_put_in_standby() {
    let mut config = config();
    assert!(objects::set_module_standby(
        &mut config,
        DOCK,
        "main-dock",
        Zone::Center,
        0,
        true
    ));
    let here = objects::occurrence_at(&config, DOCK, "main-dock", Zone::Center, 0).unwrap();
    assert_eq!(here.module_type, "applications");
    assert!(here.standby());
}

#[test]
fn the_options_can_be_cleared_without_waking_a_module_in_standby() {
    let mut config = config();
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        1,
        true
    ));
    assert!(objects::clear_occurrence_options(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        1
    ));
    assert_eq!(
        config["surface"][0]["start"][1],
        json!({ "type": "bat", "enabled": false })
    );
    // A Module that is shown goes back to its short form, as before.
    assert!(objects::clear_occurrence_options(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        0
    ));
    assert_eq!(config["surface"][0]["start"][0], json!("cpu"));
}

#[test]
fn the_modules_in_standby_are_listed_zone_by_zone() {
    let mut config = config();
    assert!(objects::standby_modules(&config, BAR, "top").is_empty());
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Center,
        0,
        true
    ));
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        2,
        true
    ));
    let held: Vec<_> = objects::standby_modules(&config, BAR, "top")
        .into_iter()
        .map(|(zone, occurrence)| (zone, occurrence.index, occurrence.module_type))
        .collect();
    assert_eq!(
        held,
        [
            (Zone::Start, 2, "datetime".to_owned()),
            (Zone::Center, 0, "active_window".to_owned()),
        ]
    );
    // An explicit `enabled = true` is shown.
    let shown = json!({ "surface": [{ "type": "bar", "name": "x", "start": [{ "type": "cpu", "enabled": true }] }] });
    assert!(objects::standby_modules(&shown, BAR, "x").is_empty());
}

#[test]
fn a_module_in_standby_still_counts_as_placed_once() {
    let schema = schema();
    let installed = ModuleLibrary::default();
    let mut config = config();
    let offered = |config: &Value, kind, name| -> Vec<String> {
        objects::addable_modules(&schema, &installed, config, kind, name)
            .into_iter()
            .map(|module| module.type_name.clone())
            .collect()
    };
    assert!(!offered(&config, BAR, "top").contains(&"active_window".to_owned()));
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Center,
        0,
        true
    ));
    assert!(
        !offered(&config, BAR, "top").contains(&"active_window".to_owned()),
        "its only way back is Back on the bar"
    );
    // Another Status bar has none.
    assert!(offered(&config, BAR, "side").contains(&"active_window".to_owned()));
    // Several of a repeatable Module stay offered.
    assert!(offered(&config, BAR, "top").contains(&"cpu".to_owned()));
}

#[test]
fn the_objects_that_accept_a_module_type_are_the_ones_that_offer_it() {
    let schema = schema();
    let installed = ModuleLibrary::default();
    let mut config = config();
    let accepting = |config: &Value, module_type: &str| {
        objects::accepting_objects(config, &schema, &installed, module_type)
    };
    let name = |kind, name: &str| (kind, name.to_owned());
    // A Module that exists once: not on the bar that has it, not on the bars of the other kind.
    assert_eq!(accepting(&config, "active_window"), [name(BAR, "side")]);
    // Even in standby.
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Center,
        0,
        true
    ));
    assert_eq!(accepting(&config, "active_window"), [name(BAR, "side")]);
    // The applications of a Dock are once per Dock; a Status bar takes them without limit.
    assert_eq!(
        accepting(&config, "applications"),
        [name(BAR, "top"), name(BAR, "side"), name(DOCK, "second")]
    );
    // A Module that everybody takes lists the Status bars first, then the Docks.
    assert_eq!(
        accepting(&config, "separator"),
        [
            name(BAR, "top"),
            name(BAR, "side"),
            name(DOCK, "main-dock"),
            name(DOCK, "second"),
        ]
    );
    // A Module that does not exist is taken by nobody; one that every host has gives an empty list.
    assert!(accepting(&config, "nothing").is_empty());
    let mut full = config.clone();
    objects::add_module(&mut full, BAR, "side", Zone::End, "active_window");
    assert!(accepting(&full, "active_window").is_empty());
}

#[test]
fn a_new_object_is_the_one_whose_whole_path_is_a_pending_change() {
    let mut model = model_with(config());
    assert!(!model.is_new_instance(BAR, "top"));
    let mut added = String::new();
    model
        .config_mut()
        .edit(|config| added = objects::add_instance(config, DOCK));
    assert!(model.is_new_instance(DOCK, &added));
    assert!(!model.is_new_instance(DOCK, "main-dock"));
    // A change inside an object that was saved does not make it new.
    model.config_mut().edit(|config| {
        objects::add_module(config, BAR, "top", Zone::End, "cpu");
    });
    assert!(!model.is_new_instance(BAR, "top"));
    // Gone from the draft: not an object any more.
    model.config_mut().edit(|config| {
        objects::delete_instance(config, BAR, "side", &[]);
    });
    assert!(!model.is_new_instance(BAR, "side"));
}

// -- Place ------------------------------------------------------------------------------------------

#[test]
fn a_new_module_is_put_on_a_zone_at_the_position_of_the_click() {
    let mut config = config();
    let label = |module_type: &str| (module_type == "cpu").then(|| "CPU".to_owned());
    let asked = PlaceRequest::new_module("top", "cpu", (Zone::Start, 1));
    let plan = place_plan_with(&mut config, &asked, &label, &|_, _, _, _| true).expect("a place");
    assert_eq!(plan.action, PlaceAction::Added);
    assert_eq!(plan.sentence, "CPU added to the Start zone");
    assert_eq!(plan.placed, (Zone::Start, 1));
    assert_eq!(plan.from, None);
    assert_eq!(
        types(&config, BAR, "top", Zone::Start),
        ["cpu", "cpu", "bat", "datetime"]
    );
    assert_eq!(
        plan.selection().object(),
        &Object::module(BAR, "top", Zone::Start, 1, "cpu")
    );
    // The line says the object when it is not the selected one, and the cost of the bare plan.
    assert_eq!(
        plan.line(true),
        "CPU added to the Start zone of Bar top · restarts the shell"
    );
    assert_eq!(
        plan.line(false),
        "CPU added to the Start zone · restarts the shell"
    );
}

#[test]
fn a_new_module_is_put_at_the_end_of_a_zone_with_the_length_of_the_zone() {
    let mut config = config();
    let asked = PlaceRequest::new_module("top", "separator", (Zone::End, 0));
    let plan = place_plan(&mut config, &asked).expect("a place");
    assert_eq!(plan.placed, (Zone::End, 0));
    assert_eq!(plan.sentence, "Separator added to the End zone");
    let asked = PlaceRequest::new_module("top", "separator", (Zone::Start, 3));
    assert_eq!(
        place_plan(&mut config, &asked).expect("a place").placed,
        (Zone::Start, 3)
    );
}

#[test]
fn a_place_is_refused_when_it_cannot_be_trusted_and_writes_nothing() {
    let refuse = |asked: PlaceRequest, offered: bool| {
        let mut config = config();
        let before = config.clone();
        let result = place_plan_with(&mut config, &asked, &|_| None, &|_, _, _, _| offered);
        assert_eq!(config, before, "a refusal writes nothing: {asked:?}");
        result.expect_err("a refusal")
    };
    // The object is gone, or the position is past the end of the zone.
    assert_eq!(
        refuse(
            PlaceRequest::new_module("nowhere", "cpu", (Zone::Start, 0)),
            true
        ),
        DropRefusal::UnknownObject
    );
    assert_eq!(
        refuse(
            PlaceRequest::new_module("top", "cpu", (Zone::Start, 4)),
            true
        ),
        DropRefusal::Stale
    );
    // The object does not take it.
    assert_eq!(
        refuse(
            PlaceRequest::new_module("top", "cpu", (Zone::Start, 0)),
            false
        ),
        DropRefusal::NotOffered
    );
    // A Module in standby: not there, another type there, not in standby, a zone past the end.
    assert_eq!(
        refuse(
            PlaceRequest::back_on_the_bar("top", "cpu", (Zone::Start, 9)),
            true
        ),
        DropRefusal::Stale
    );
    assert_eq!(
        refuse(
            PlaceRequest::back_on_the_bar("top", "bat", (Zone::Start, 0)),
            true
        ),
        DropRefusal::Stale
    );
    assert_eq!(
        refuse(
            PlaceRequest::back_on_the_bar("top", "cpu", (Zone::Start, 0)),
            true
        ),
        DropRefusal::NotInStandby
    );
    assert_eq!(
        refuse(
            PlaceRequest::from_standby("top", "cpu", (Zone::Start, 0), (Zone::End, 5)),
            true
        ),
        DropRefusal::Stale
    );
    assert!(!DropRefusal::NotInStandby.to_string().is_empty());
    assert!(!DropRefusal::NotOffered.to_string().is_empty());
}

#[test]
fn a_module_in_standby_comes_back_where_it_never_left() {
    let mut config = config();
    let before = config.clone();
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        1,
        true
    ));
    let asked = PlaceRequest::back_on_the_bar("top", "bat", (Zone::Start, 1));
    let label = |_: &str| Some("Battery".to_owned());
    let plan = place_plan_with(&mut config, &asked, &label, &|_, _, _, _| false).expect("back");
    assert_eq!(plan.action, PlaceAction::BackOnTheBar);
    assert_eq!(plan.sentence, "Battery turned on");
    assert_eq!(plan.placed, (Zone::Start, 1));
    assert_eq!(plan.from, Some((Zone::Start, 1)));
    assert_eq!(config, before, "the declaration is the one it was");
}

#[test]
fn a_module_in_standby_put_on_a_zone_moves_there_and_is_shown() {
    let mut config = config();
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        1,
        true
    ));
    let label = |_: &str| Some("Battery".to_owned());

    let across = PlaceRequest::from_standby("top", "bat", (Zone::Start, 1), (Zone::End, 0));
    let mut moved = config.clone();
    let plan = place_plan_with(&mut moved, &across, &label, &|_, _, _, _| false).expect("a move");
    assert_eq!(plan.action, PlaceAction::Moved);
    assert_eq!(plan.sentence, "Battery moved to the End zone");
    assert_eq!(plan.placed, (Zone::End, 0));
    assert_eq!(types(&moved, BAR, "top", Zone::Start), ["cpu", "datetime"]);
    assert_eq!(
        moved["surface"][0]["end"],
        json!([{ "type": "bat", "design": "icon" }])
    );
    assert!(objects::standby_modules(&moved, BAR, "top").is_empty());

    // Within its zone the position is read before the move, like a drop.
    let within = PlaceRequest::from_standby("top", "bat", (Zone::Start, 1), (Zone::Start, 3));
    let mut reordered = config.clone();
    let plan =
        place_plan_with(&mut reordered, &within, &label, &|_, _, _, _| false).expect("a move");
    assert_eq!(plan.action, PlaceAction::Reordered);
    assert_eq!(plan.sentence, "Battery moved within the Start zone");
    assert_eq!(plan.placed, (Zone::Start, 2));
    assert_eq!(
        types(&reordered, BAR, "top", Zone::Start),
        ["cpu", "datetime", "bat"]
    );
    assert!(objects::standby_modules(&reordered, BAR, "top").is_empty());
}

#[test]
fn a_module_in_standby_keeps_its_rank_among_the_modules_that_are_shown() {
    // The host paints the others as if it were not there, and a drop before a painted chip inserts at
    // its rank in the configuration: the indices count the module in standby.
    let mut config = config();
    assert!(objects::set_module_standby(
        &mut config,
        BAR,
        "top",
        Zone::Start,
        1,
        true
    ));
    let asked = PlaceRequest::new_module("top", "separator", (Zone::Start, 2));
    let plan = place_plan(&mut config, &asked).expect("a place");
    assert_eq!(plan.placed, (Zone::Start, 2));
    assert_eq!(
        types(&config, BAR, "top", Zone::Start),
        ["cpu", "bat", "separator", "datetime"]
    );
    assert!(
        objects::occurrence_at(&config, BAR, "top", Zone::Start, 1)
            .expect("the module")
            .standby()
    );
}

#[test]
fn the_model_applies_a_place_with_the_registry_and_what_the_object_offers() {
    let mut model = model_with(config());
    let before = model.config().draft().clone();
    // Active window is on `top` already.
    let twice = PlaceRequest::new_module("top", "active_window", (Zone::End, 0));
    assert_eq!(model.apply_place(&twice), Err(DropRefusal::NotOffered));
    assert_eq!(
        model.config().draft(),
        &before,
        "a refusal leaves the draft alone"
    );

    let asked = PlaceRequest::new_module("side", "active_window", (Zone::Start, 0));
    let plan = model.apply_place(&asked).expect("a place");
    let label = plan
        .sentence
        .strip_suffix(" added to the Start zone")
        .expect("the sentence");
    assert!(
        !label.is_empty() && label != "Active_window",
        "the registry label, got {label:?}"
    );
    assert_eq!(
        types(model.config().draft(), BAR, "side", Zone::Start),
        ["active_window"]
    );
    // It was applied to the draft, not to the disk: the baseline is as it was.
    assert_eq!(model.config().baseline(), &before);

    // Putting it in standby and asking for it again is refused, and Back on the bar is not.
    model.config_mut().edit(|config| {
        assert!(objects::set_module_standby(
            config,
            BAR,
            "side",
            Zone::Start,
            0,
            true
        ));
    });
    assert_eq!(
        model.apply_place(&PlaceRequest::new_module(
            "side",
            "active_window",
            (Zone::End, 0)
        )),
        Err(DropRefusal::NotOffered)
    );
    let back = model
        .apply_place(&PlaceRequest::back_on_the_bar(
            "side",
            "active_window",
            (Zone::Start, 0),
        ))
        .expect("back");
    assert_eq!(back.action, PlaceAction::BackOnTheBar);
}

#[test]
fn add_at_puts_an_offered_module_at_the_position_and_refuses_the_others() {
    let schema = schema();
    let installed = ModuleLibrary::default();
    let mut config = config();
    let plan = add_modules_plan(&schema, &installed, &config, BAR, "top", None);
    let object = plan
        .add_at(&mut config, "separator", Zone::Start, 1)
        .expect("added");
    assert_eq!(
        object,
        Object::module(BAR, "top", Zone::Start, 1, "separator")
    );
    assert_eq!(
        types(&config, BAR, "top", Zone::Start),
        ["cpu", "separator", "bat", "datetime"]
    );
    // Past the end: at the end. Once-only and unknown types are not offered.
    let object = plan
        .add_at(&mut config, "separator", Zone::End, 9)
        .expect("added");
    assert_eq!(
        object,
        Object::module(BAR, "top", Zone::End, 0, "separator")
    );
    let before = config.clone();
    assert_eq!(
        plan.add_at(&mut config, "active_window", Zone::End, 0),
        None
    );
    assert_eq!(plan.add_at(&mut config, "nothing", Zone::End, 0), None);
    assert_eq!(config, before);
}

// -- The words of the recap -------------------------------------------------------------------------

fn recap_sentences(model: &SettingsModel) -> Vec<String> {
    model
        .recap()
        .items
        .into_iter()
        .map(|item| item.sentence)
        .collect()
}

#[test]
fn the_recap_tells_one_sentence_per_standby_gesture() {
    let mut model = model_with(config());
    assert!(recap_sentences(&model).is_empty());
    model.config_mut().edit(|config| {
        assert!(objects::set_module_standby(
            config,
            BAR,
            "top",
            Zone::Start,
            1,
            true
        ));
    });
    let battery = model
        .config_schema()
        .module_definition("bat")
        .map(|module| module.label.clone())
        .expect("a label");
    let put = format!("{battery} turned off");
    assert_eq!(recap_sentences(&model), [put]);
    let lines: Vec<_> = model
        .change_lines(Entry::StatusBars)
        .into_iter()
        .map(|line| (line.label, line.before, line.after))
        .collect();
    assert_eq!(
        lines,
        [(
            format!("{battery} (Bar top)"),
            "on the bar".to_owned(),
            "off".to_owned()
        )]
    );

    // Saved as the baseline, then brought back: the other direction.
    let saved = model.config().draft().clone();
    let mut model = model_with(saved);
    model.config_mut().edit(|config| {
        assert!(objects::set_module_standby(
            config,
            BAR,
            "top",
            Zone::Start,
            1,
            false
        ));
    });
    assert_eq!(recap_sentences(&model), [format!("{battery} turned on")]);
}

#[test]
fn a_zone_that_changed_otherwise_is_not_a_standby_gesture() {
    let mut model = model_with(config());
    // A standby and a reordering at once, or a standby and another option: not one gesture.
    model.config_mut().edit(|config| {
        objects::set_module_standby(config, BAR, "top", Zone::Start, 0, true);
        objects::set_occurrence_option(
            config,
            BAR,
            "top",
            Zone::Start,
            1,
            "design",
            Some(json!("text")),
        );
    });
    assert!(
        recap_sentences(&model)
            .iter()
            .all(|sentence| !sentence.contains("standby")),
        "{:?}",
        recap_sentences(&model)
    );
    let mut reordered = model_with(config());
    reordered.config_mut().edit(|config| {
        objects::set_module_standby(config, BAR, "top", Zone::Start, 2, true);
        objects::move_module(config, BAR, "top", (Zone::Start, 0), (Zone::Start, 3));
    });
    assert!(
        recap_sentences(&reordered)
            .iter()
            .all(|sentence| !sentence.contains("standby"))
    );
}

#[test]
fn add_plan_still_offers_the_modules_of_an_object_with_a_module_in_standby() {
    let mut model = model_with(config());
    model.config_mut().edit(|config| {
        assert!(objects::set_module_standby(
            config,
            BAR,
            "top",
            Zone::Center,
            0,
            true
        ));
    });
    let selection = loof_settings_model::carve::Selection::new(Object::instance(BAR, "top"));
    let AddPlan::Modules(plan) = model.add_plan(&selection, &[]) else {
        panic!("modules");
    };
    assert!(plan.entry("cpu").is_some());
    assert!(plan.entry("active_window").is_none());
}

// -- The word for the bar is the Dock's on a Dock ---------------------------------------------------

fn dock_with_battery() -> Value {
    json!({ "surface": [
        { "type": "dock", "name": "main-dock",
          "start": ["cpu"], "center": ["applications"], "end": ["bat"] }
    ]})
}

#[test]
fn a_module_comes_back_on_the_dock_not_on_the_bar() {
    let mut config = dock_with_battery();
    assert!(objects::set_module_standby(
        &mut config,
        DOCK,
        "main-dock",
        Zone::End,
        0,
        true
    ));
    let asked = PlaceRequest::back_on_the_bar("main-dock", "bat", (Zone::End, 0));
    let label = |_: &str| Some("Battery".to_owned());
    let plan = place_plan_with(&mut config, &asked, &label, &|_, _, _, _| false).expect("back");
    assert_eq!(plan.action, PlaceAction::BackOnTheBar);
    assert_eq!(plan.sentence, "Battery turned on");
}

#[test]
fn the_recap_of_a_dock_says_the_dock() {
    let mut model = model_with(dock_with_battery());
    model.config_mut().edit(|config| {
        objects::set_module_standby(config, DOCK, "main-dock", Zone::End, 0, true);
    });
    let battery = model
        .config_schema()
        .module_definition("bat")
        .map(|module| module.label.clone())
        .expect("a label");
    let lines: Vec<_> = model
        .change_lines(Entry::Docks)
        .into_iter()
        .map(|line| (line.before, line.after))
        .collect();
    assert_eq!(lines, [("on the Dock".to_owned(), "off".to_owned())]);

    let saved = model.config().draft().clone();
    let mut model = model_with(saved);
    model.config_mut().edit(|config| {
        objects::set_module_standby(config, DOCK, "main-dock", Zone::End, 0, false);
    });
    assert_eq!(recap_sentences(&model), [format!("{battery} turned on")]);
}
