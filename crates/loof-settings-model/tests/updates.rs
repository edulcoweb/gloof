//! The updates to what gloof ships, answered in the page `Updates`:
//! the readable sections, every answer (`Update`, `Keep mine`, `Update all`, `Use gloof's`, `Go back`)
//! with its `Undo`, what the one Save sends of them and what it does with the answer, `Discard`, and
//! what the Library does for the removed. On the real registry, with no window.

use loof_settings_model::catalog::actions::PackageAction;
use loof_settings_model::save::{SaveOutcome, SaveScope};
use loof_settings_model::updates::{AnswerError, UpdateAnswer, UpdateGroup};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

/// `daylight` is the base, changed by the user, with an update and a conflict on the icon size;
/// `nord` is not in use and has an update; `wide` is a layer that is on and has an update; `calm` is a
/// layer that is off; `gloof` is not in use, was updated already and can go back.
fn library() -> Value {
    json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "daylight",
            "active_layers": ["wide"],
            "themes": [
                { "id": "daylight", "name": "Daylight", "kind": "base", "revision": "rev-d",
                  "version": "1.0.0", "provenance": { "source": "bundled" },
                  "values": { "dock.items.icon-size": "44px", "dock.items.gap": "6px",
                              "dock.frame.radius": "12px" },
                  "update": {
                    "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.11",
                    "changes": [ { "key": "dock.items.gap", "before": "6px", "after": "8px" } ],
                    "kept": [ { "key": "dock.items.icon-size", "yours": "44px", "proposed": "38px" } ],
                    "mine": [ { "key": "dock.frame.radius", "value": "12px" } ]
                  } },
                { "id": "nord", "name": "Nord", "kind": "base", "revision": "rev-n",
                  "version": "1.0.0", "provenance": { "source": "bundled" },
                  "values": { "dock.items.gap": "4px" },
                  "update": {
                    "from": "1.0.0", "to": "1.0.0",
                    "changes": [ { "key": "dock.items.gap", "before": "4px", "after": "5px" } ],
                    "kept": []
                  } },
                { "id": "wide", "name": "Wide", "kind": "layer", "revision": "rev-w",
                  "version": "1.0.0", "provenance": { "source": "bundled" },
                  "values": { "dock.items.icon-size": "48px", "dock.items.gap": "10px" },
                  "update": {
                    "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.11",
                    "changes": [
                        { "key": "dock.items.gap", "before": "10px", "after": "12px" },
                        { "key": "dock.items.icon-size", "before": "48px", "after": null }
                    ],
                    "kept": []
                  } },
                { "id": "calm", "name": "Calm", "kind": "layer", "revision": "rev-c",
                  "values": { "dock.items.gap": "4px" } },
                { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "rev-g",
                  "version": "1.0.0", "shipped_in": "0.1.0-beta.10", "provenance": { "source": "bundled" },
                  "values": { "dock.items.gap": "9px" },
                  "before": { "date": "2026-11-10", "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.10",
                              "values": { "dock.items.gap": "7px" } } }
            ],
            "shipped_removed": {
                "themes": [ { "id": "everforest", "name": "Everforest" } ],
                "layers": []
            },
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
            config: json!({ "surface": [] }),
            registry: loof_registry::Registry.to_json(),
            appearance: library(),
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document("daylight").expect("the document");
    model
}

fn sent(model: &SettingsModel) -> Value {
    model
        .build_save(SaveScope::All)
        .expect("a save")
        .params_value()
}

#[test]
fn the_page_lists_the_desktop_first_then_what_is_not_in_use() {
    let model = model();
    let sections = model.theme_update_sections();
    let order: Vec<(&str, UpdateGroup)> = sections
        .iter()
        .map(|section| (section.id.as_str(), section.group))
        .collect();
    assert_eq!(
        order,
        [
            ("daylight", UpdateGroup::OnYourDesktop),
            ("wide", UpdateGroup::OnYourDesktop),
            ("nord", UpdateGroup::NotInUse),
        ]
    );
    assert_eq!(model.theme_updates_waiting(), 3, "the sidebar's counter");
    let tags: Vec<&str> = sections.iter().map(|section| section.tag()).collect();
    assert_eq!(tags, ["Theme", "Theme layer", "As shipped"]);
    // The release that ships the update, never the versions of the documents.
    assert_eq!(
        sections[0].origin().as_deref(),
        Some("from gloof 0.1.0-beta.11")
    );
    // Without its release (not packaged yet), the header says the number of changes alone.
    assert_eq!(sections[2].origin(), None);
    assert_eq!(sections[2].summary(), "1 change");
}

/// The version a Theme shows: the gloof release for what gloof ships, the author's for any
/// other, never an empty one.
#[test]
fn a_shipped_theme_shows_its_release_and_any_other_its_own_version() {
    let mut appearance = library();
    appearance["library"]["themes"][3]["version"] = json!("2.3.0");
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: json!({ "surface": [] }),
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects: json!({}),
        })
        .expect("the snapshot");
    let library = model.library().expect("a library");
    let shown = |id: &str| library.theme(id).and_then(|theme| theme.shown_version());
    assert_eq!(shown("gloof"), Some("0.1.0-beta.10"));
    assert_eq!(shown("daylight"), None, "shipped, its `1.0.0` is not shown");
    assert_eq!(
        shown("calm"),
        Some("2.3.0"),
        "a third party's version, as is"
    );
}

#[test]
fn a_section_reads_with_objects_settings_and_readable_values() {
    let model = model();
    let daylight = model.theme_update_section("daylight").expect("a section");
    let change = &daylight.changes[0];
    assert_eq!(change.object, "Dock");
    assert!(
        !change.setting.contains('.'),
        "never a raw key: {}",
        change.setting
    );
    assert_eq!(
        (change.before.text.as_str(), change.after.text.as_str()),
        ("6 px", "8 px")
    );
    let conflict = &daylight.conflicts[0];
    assert_eq!(
        (
            conflict.yours.text.as_str(),
            conflict.proposed.text.as_str()
        ),
        ("44 px", "38 px")
    );
    assert!(!conflict.use_gloofs);
    assert_eq!(daylight.summary(), "1 change · 1 stays yours");
    assert!(daylight.is_modified());
    assert_eq!(
        daylight.consequence(),
        "Update adds 1 change: your desktop previews it, Save keeps it."
    );
    // The page lists only what the update changes: what it leaves alone is not told.
    // A Theme that is not in use says so.
    let nord = model.theme_update_section("nord").unwrap();
    assert!(
        nord.consequence()
            .ends_with("Nord is not in use, so nothing moves on your desktop.")
    );
    // A key gloof retires reads as its default, never as an empty word.
    let wide = model.theme_update_section("wide").unwrap();
    assert!(!wide.changes[1].after.text.is_empty());
    assert!(model.theme_update_section("calm").is_none());
    assert!(model.theme_update_section("ghost").is_none());
}

#[test]
fn update_on_the_desktop_previews_in_the_draft_and_the_save_sends_it() {
    let mut model = model();
    model.answer_update("daylight").expect("answered");
    let values = model.theme().values();
    assert_eq!(values["dock.items.gap"], "8px", "the change");
    assert_eq!(
        values["dock.items.icon-size"], "44px",
        "the conflict stays yours"
    );
    assert!(model.theme().is_dirty(), "the preview sees it");
    assert_eq!(model.update_answer("daylight"), Some(UpdateAnswer::Update));
    assert!(model.update_waiting("daylight").is_none());
    assert_eq!(model.theme_updates_waiting(), 2);
    let section = model.theme_update_section("daylight").unwrap();
    assert_eq!(
        section.answered_line().as_deref(),
        Some("Daylight takes the update in your unsaved changes. Save keeps it.")
    );
    let params = sent(&model);
    assert_eq!(
        params["theme_updates"],
        json!({ "daylight": { "answer": "update" } })
    );
    assert_eq!(params["appearance"]["theme_id"], "daylight");
    // It is counted by the value it changes, not twice.
    let theme = model
        .pending_changes()
        .into_iter()
        .find(|change| change.label == "Theme")
        .expect("the Theme entry");
    assert_eq!(theme.count, 1);
}

#[test]
fn use_gloofs_takes_the_conflict_and_undo_puts_everything_back() {
    let mut model = model();
    model
        .set_use_gloofs("daylight", "dock.items.icon-size", true)
        .unwrap();
    let section = model.theme_update_section("daylight").unwrap();
    assert!(section.conflicts[0].use_gloofs);
    assert_eq!(section.taken(), 2);
    assert!(
        model
            .set_use_gloofs("daylight", "dock.items.gap", true)
            .is_err(),
        "only a conflict can be given to gloof"
    );
    model.answer_update("daylight").unwrap();
    assert_eq!(model.theme().values()["dock.items.icon-size"], "38px");
    assert_eq!(
        sent(&model)["theme_updates"],
        json!({ "daylight": { "answer": "update", "use_shipped": ["dock.items.icon-size"] } })
    );
    model.undo_update_answer("daylight").unwrap();
    assert_eq!(model.theme().values()["dock.items.gap"], "6px");
    assert_eq!(model.theme().values()["dock.items.icon-size"], "44px");
    assert!(!model.theme().is_dirty(), "the draft is as it was");
    assert!(
        model.update_waiting("daylight").is_some(),
        "the section opens again"
    );
    assert!(model.build_save(SaveScope::All).is_err(), "nothing to save");
}

#[test]
fn update_on_a_layer_of_the_desktop_goes_through_the_layer_draft() {
    let mut model = model();
    model.answer_update("wide").unwrap();
    let values = model.layer_values("wide");
    assert_eq!(values["dock.items.gap"], "12px");
    assert!(
        !values.contains_key("dock.items.icon-size"),
        "gloof retired it"
    );
    let params = sent(&model);
    assert_eq!(params["theme_updates"]["wide"]["answer"], "update");
    assert_eq!(
        params["layers"]["wide"]["values"],
        json!({ "dock.items.gap": "12px" })
    );
    model.undo_update_answer("wide").unwrap();
    assert_eq!(model.layer_values("wide")["dock.items.icon-size"], "48px");
    assert!(!model.layers_dirty());
}

#[test]
fn a_theme_not_in_use_goes_through_the_draft_and_the_one_save_too() {
    let mut model = model();
    model.answer_update("nord").unwrap();
    assert!(!model.theme().is_dirty(), "nothing moves on the desktop");
    assert!(model.has_pending_changes(), "the footer counts it");
    let params = sent(&model);
    assert_eq!(
        params["theme_updates"],
        json!({ "nord": { "answer": "update" } })
    );
    assert!(
        params.get("appearance").is_none(),
        "no document goes out for it"
    );
    // The core settles it and answers with the library as it now is.
    let request = model.build_save(SaveScope::All).unwrap();
    let mut answered = library();
    answered["library"]["themes"][1]["update"] = Value::Null;
    answered["library"]["themes"][1]["values"] = json!({ "dock.items.gap": "5px" });
    answered["library"]["themes"][1]["before"] = json!({ "date": "2026-11-10", "from": "1.0.0", "to": "1.0.0", "values": { "dock.items.gap": "4px" } });
    let outcome = model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "restart_required": false, "issues": [],
                     "appearance": answered }),
        )
        .unwrap();
    assert!(matches!(outcome, SaveOutcome::Saved(_)));
    assert!(model.update_answer("nord").is_none());
    assert!(model.theme_update_section("nord").is_none());
    let history: Vec<(String, String)> = model
        .update_history()
        .into_iter()
        .map(|line| (line.id.clone(), line.text("2026-11-10")))
        .collect();
    assert!(history.contains(&(
        "nord".to_owned(),
        // Updated before its release was packaged: no version to say, never `1.0.0 → 1.0.0`.
        "Today · Nord · updated".to_owned()
    )));
    assert!(
        model.build_save(SaveScope::All).is_err(),
        "nothing is sent twice"
    );
}

fn snapshot_of(appearance: Value) -> Snapshot {
    Snapshot {
        revision: "r".into(),
        config: json!({ "surface": [] }),
        registry: loof_registry::Registry.to_json(),
        appearance,
        effects: json!({}),
    }
}

/// A new core state (a restart, a reconnection) while answers are in the draft: they are set aside
/// with the rest, so that the toast offers them back, and `Keep my changes` brings back the answers
/// and what they wrote.
#[test]
fn an_adoption_sets_the_answers_aside_with_the_rest_and_brings_them_back() {
    let mut model = model();
    model.answer_keep("nord").unwrap();
    model.answer_update("daylight").unwrap();
    model.adopt_snapshot(&snapshot_of(library())).unwrap();
    assert!(!model.has_pending_changes(), "the core is the truth");
    assert!(model.update_answer("nord").is_none());
    assert!(
        model.dropped_drafts().is_some(),
        "the drafts can be brought back"
    );
    let restored = model.restore_dropped_drafts().expect("replayable");
    assert!(restored.lost.is_empty(), "{:?}", restored.lost);
    assert_eq!(model.update_answer("nord"), Some(UpdateAnswer::Keep));
    assert_eq!(model.update_answer("daylight"), Some(UpdateAnswer::Update));
    assert_eq!(model.theme().values()["dock.items.gap"], "8px");
    assert_eq!(
        sent(&model)["theme_updates"],
        json!({ "daylight": { "answer": "update" }, "nord": { "answer": "keep" } })
    );
}

/// An answer to an update the core no longer offers is told lost, not replayed.
#[test]
fn an_answer_to_an_update_no_longer_offered_is_reported_lost() {
    let mut model = model();
    model.answer_keep("nord").unwrap();
    let mut appearance = library();
    appearance["library"]["themes"][1]["update"] = Value::Null;
    model.adopt_snapshot(&snapshot_of(appearance)).unwrap();
    let restored = model.restore_dropped_drafts().expect("replayable");
    assert_eq!(restored.lost.len(), 1, "{:?}", restored.lost);
    assert!(restored.lost[0].contains("Nord"), "{:?}", restored.lost);
    assert!(model.update_answer("nord").is_none());
    assert!(!model.has_pending_changes());
}

#[test]
fn keep_mine_changes_no_setting_and_is_saved_like_the_rest() {
    let mut model = model();
    model.answer_keep("daylight").unwrap();
    assert!(!model.theme().is_dirty());
    let section = model.theme_update_section("daylight").unwrap();
    assert_eq!(
        section.answered_line().as_deref(),
        Some("Daylight stays as it is. This update will not be offered again.")
    );
    assert_eq!(
        sent(&model)["theme_updates"],
        json!({ "daylight": { "answer": "keep" } })
    );
    model.undo_update_answer("daylight").unwrap();
    assert!(model.update_waiting("daylight").is_some());
    // Saved: the update is gone, and the version is not offered again.
    model.answer_keep("nord").unwrap();
    let request = model.build_save(SaveScope::All).unwrap();
    model
        .apply_save_response(
            &request,
            &json!({ "status": "saved", "restart_required": false, "issues": [] }),
        )
        .unwrap();
    assert!(model.theme_update_section("nord").is_none());
    assert_eq!(
        model
            .library()
            .unwrap()
            .theme("nord")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0"),
        "Keep mine leaves the Theme at its version"
    );
}

#[test]
fn update_all_answers_every_waiting_theme_and_settles_no_conflict() {
    let mut model = model();
    model.answer_keep("nord").unwrap();
    assert_eq!(
        model.answer_update_all(),
        Ok(2),
        "daylight and wide; nord is answered"
    );
    assert_eq!(
        model.theme().values()["dock.items.icon-size"],
        "44px",
        "yours stays"
    );
    assert_eq!(model.theme_updates_waiting(), 0);
    let params = sent(&model);
    assert_eq!(params["theme_updates"]["daylight"]["answer"], "update");
    assert_eq!(params["theme_updates"]["wide"]["answer"], "update");
    assert_eq!(params["theme_updates"]["nord"]["answer"], "keep");
    // Discard takes every answer back, and the draft with them.
    model.discard_all();
    assert_eq!(model.theme_updates_waiting(), 3);
    assert!(!model.theme().is_dirty());
    assert_eq!(model.theme().values()["dock.items.gap"], "6px");
    assert!(model.build_save(SaveScope::All).is_err());
}

#[test]
fn go_back_brings_the_document_from_before_through_the_draft() {
    let mut model = model();
    let history = model.update_history();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].go_back_label(), "Go back");
    assert_eq!(
        history[0].text("2026-11-11"),
        "Yesterday · Gloof from gloof 0.1.0-beta.10 · updated"
    );
    // Not in use: the core restores it at the Save.
    model.answer_go_back("gloof").unwrap();
    assert!(model.update_history()[0].going_back);
    assert_eq!(
        model.update_history()[0].going_back_text(),
        "Gloof as it was before the update is back in your unsaved changes. Save keeps it."
    );
    assert_eq!(
        sent(&model)["theme_updates"],
        json!({ "gloof": { "answer": "back" } })
    );
    assert_eq!(model.answer_go_back("gloof"), Err(AnswerError::NoHistory));
    model.undo_update_answer("gloof").unwrap();
    assert!(!model.update_history()[0].going_back);
    assert_eq!(model.answer_go_back("nord"), Err(AnswerError::NoHistory));
}

#[test]
fn go_back_on_the_desktop_previews_the_document_from_before() {
    let mut model = model();
    // The base becomes `gloof` in the draft: its document from before comes back to the preview.
    model.composition_mut().set_base("gloof");
    model.open_document("gloof").unwrap();
    model.answer_go_back("gloof").unwrap();
    assert_eq!(model.theme().values()["dock.items.gap"], "7px");
    assert_eq!(sent(&model)["theme_updates"]["gloof"]["answer"], "back");
    model.undo_update_answer("gloof").unwrap();
    assert_eq!(model.theme().values()["dock.items.gap"], "9px");
}

#[test]
fn an_answer_cannot_be_given_twice_nor_to_what_has_no_update() {
    let mut model = model();
    model.answer_update("nord").unwrap();
    assert_eq!(model.answer_update("nord"), Err(AnswerError::NoUpdate));
    assert_eq!(model.answer_keep("nord"), Err(AnswerError::NoUpdate));
    assert_eq!(model.answer_update("calm"), Err(AnswerError::NoUpdate));
    assert_eq!(model.undo_update_answer("calm"), Err(AnswerError::NoUpdate));
}

#[test]
fn bring_them_back_is_an_immediate_action_with_what_the_snapshot_says_was_removed() {
    let mut model = model();
    let request = model
        .package_request(&PackageAction::BringBack { layers: false })
        .unwrap();
    assert_eq!(request.method(), "settings.theme.bring_back");
    assert_eq!(request.params(), &json!({ "kind": "theme" }));
    assert!(
        model
            .package_request(&PackageAction::BringBack { layers: true })
            .is_err(),
        "no layer was removed"
    );
    let mut answered = library();
    answered["library"]["shipped_removed"] = json!({ "themes": [], "layers": [] });
    let outcome = model
        .apply_package_response(
            &request,
            &json!({ "status": "brought_back", "theme_ids": ["everforest"], "appearance": answered }),
        )
        .unwrap();
    assert!(matches!(
        outcome,
        loof_settings_model::catalog::actions::PackageOutcome::Done(ref done)
            if done.message.contains("Brought back 1 shipped Theme")
    ));
    assert!(model.library().unwrap().shipped_removed.themes.is_empty());
}

/// An answer that writes nothing to the draft (`Keep mine`, or an `Update` whose every setting stays
/// the user's) is an item of the recap all the same: the Save button opens a sheet that has it, and
/// sends it. Before, the sheet was empty and the click did nothing.
#[test]
fn an_answer_that_writes_nothing_is_in_the_recap_and_its_save() {
    use loof_settings_model::recap::{Kept, RecapId, SaveView};
    use loof_settings_model::save::SaveBlocker;

    let mut model = model();
    assert!(model.recap().is_empty());
    model.answer_keep("daylight").expect("keep mine");
    let recap = model.recap();
    let item = recap
        .item(&RecapId::ThemeUpdate("daylight".into()))
        .expect("the answer is an item");
    assert_eq!(
        item.sentence,
        "Daylight: keep yours, this update is not offered again"
    );
    assert_eq!(recap.items.len(), 1, "nothing else changed");

    // Everything checked: the answer goes out.
    let all = Kept::all(&recap);
    let request = model
        .build_save_with(SaveScope::All, &SaveView::kept(&all))
        .expect("a save");
    assert_eq!(
        request.params_value()["theme_updates"]["daylight"]["answer"],
        "keep"
    );

    // Unchecked: nothing is left to save.
    let mut none = all.clone();
    none.set(&recap, &RecapId::ThemeUpdate("daylight".into()), false);
    let error = model
        .build_save_with(SaveScope::All, &SaveView::kept(&none))
        .expect_err("nothing to save");
    assert!(error.blockers.contains(&SaveBlocker::NothingToSave));

    // Two answers, one unchecked: only the other goes out.
    model.answer_update("nord").expect("update nord");
    let recap = model.recap();
    let mut kept = Kept::all(&recap);
    kept.set(&recap, &RecapId::ThemeUpdate("daylight".into()), false);
    let sent = model
        .build_save_with(SaveScope::All, &SaveView::kept(&kept))
        .expect("a save")
        .params_value();
    let answers = sent["theme_updates"].as_object().expect("answers");
    assert!(answers.contains_key("nord") && !answers.contains_key("daylight"));
}
