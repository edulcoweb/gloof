//! The demonstration of `Updates › Themes`, without a core: the snapshot of the demonstration
//! with a library that holds the four Themes of the reviewed mockup, each with an update, and one
//! that was updated and can go back. Three updates come from gloof `0.1.0-beta.11`; `Nord` waits for
//! its release, so its header says the number of changes alone. The versions of the
//! documents are all `1.0.0`, as gloof ships them: nothing shows them. It serves the captures and the self-test
//! ([`crate::updates_themes_selftest`]).
//!
//! | `LOOF_SETTINGS_GPUI_SHELL_DEMO=` | What the page shows |
//! | --- | --- |
//! | `updates-themes` | four Themes wait, the first unfolded; `Go back` on one line of History |
//! | `updates-themes-folded` | the same, every section folded |
//! | `updates-themes-answered` | `Daylight` updated with `Use gloof's` on its conflict, `Frosted dock` kept, the next one unfolded |
//! | `updates-themes-all` | `Update all` answered: `Every Theme update is answered.` |
//! | `updates-themes-back` | `Go back` asked on the History line (the `warn` dot and its `Undo`) |
//!
//! The four Themes: `Daylight`, the base Theme, changed by the user, with a conflict on the icon size;
//! `Frosted dock`, a layer on the desktop, as shipped; `Gloof`, not in use, changed by the user, with a
//! conflict on the spacing of the Status bar; `Nord`, not in use, never changed. `Night` was updated
//! today.

use gpui::Context;
use serde_json::json;

use crate::app::Shell;
use crate::updates_themes::{ThemeGesture, today};

/// The scenarios, in the order of the table above.
pub(crate) const SCENARIOS: [&str; 5] = [
    "updates-themes",
    "updates-themes-folded",
    "updates-themes-answered",
    "updates-themes-all",
    "updates-themes-back",
];

/// The key of the conflict of `Daylight` (the icon size) and of `Gloof` (the spacing of the bar).
pub(crate) const DAYLIGHT_CONFLICT: &str = "dock.items.icon-size";
pub(crate) const GLOOF_CONFLICT: &str = "bar.layout.gap";

/// Whether `name` is one of the scenarios.
pub(crate) fn is_scenario(name: &str) -> bool {
    SCENARIOS.contains(&name)
}

/// The appearance of the demonstration with the library of the scenarios: four updates wait.
pub(crate) fn appearance() -> serde_json::Value {
    let mut appearance = crate::offline::demo_snapshot().appearance;
    appearance["library"]["themes"] = json!([
        { "id": "daylight", "name": "Daylight", "kind": "base", "revision": "demo",
          "version": "1.0.0", "provenance": { "source": "bundled" },
          "values": {
            "dock.items.icon-size": "44px", "dock.frame.radius.top-left": "12px",
            "dock.background.blur-radius": "18px", "dock.items.gap": "6px", "bar.layout.gap": "6px"
          },
          "update": {
            "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.11",
            "changes": [
              { "key": "dock.background.blur-radius", "before": "18px", "after": "24px" },
              { "key": "dock.items.gap", "before": "6px", "after": "8px" },
              { "key": "bar.layout.gap", "before": "6px", "after": "8px" }
            ],
            "kept": [
              { "key": "dock.items.icon-size", "yours": "44px", "proposed": "38px" }
            ],
            "mine": [
              { "key": "dock.frame.radius.top-left", "value": "12px" }
            ]
          } },
        { "id": "frosted-dock", "name": "Frosted dock", "kind": "layer", "revision": "demo",
          "version": "1.0.0", "provenance": { "source": "bundled" },
          "values": { "dock.background.blur-radius": "40px" },
          "update": {
            "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.11",
            "changes": [
              { "key": "dock.background.blur-radius", "before": "40px", "after": "48px" }
            ],
            "kept": [], "mine": []
          } },
        { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "demo",
          "version": "1.0.0", "undeletable": true, "provenance": { "source": "bundled" },
          "values": { "bar.layout.gap": "12px", "dock.items.icon-size": "36px" },
          "update": {
            "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.11",
            "changes": [
              { "key": "dock.items.icon-size", "before": "36px", "after": "38px" }
            ],
            "kept": [
              { "key": "bar.layout.gap", "yours": "12px", "proposed": "16px" }
            ],
            "mine": []
          } },
        { "id": "nord", "name": "Nord", "kind": "base", "revision": "demo",
          "version": "1.0.0", "provenance": { "source": "bundled" },
          "values": { "dock.frame.radius.top-left": "16px", "bar.layout.gap": "8px" },
          "update": {
            "from": "1.0.0", "to": "1.0.0",
            "changes": [
              { "key": "dock.frame.radius.top-left", "before": "16px", "after": "14px" },
              { "key": "bar.layout.gap", "before": "8px", "after": "10px" }
            ],
            "kept": [], "mine": []
          } },
        { "id": "night", "name": "Night", "kind": "base", "revision": "demo",
          "version": "1.0.0", "provenance": { "source": "bundled" },
          "values": { "dock.items.gap": "8px" },
          "before": {
            "date": today(), "from": "1.0.0", "to": "1.0.0", "shipped_in": "0.1.0-beta.10",
            "values": { "dock.items.gap": "6px" }
          } }
    ]);
    appearance["library"]["active_theme"] = json!("daylight");
    appearance["library"]["active_layers"] = json!(["frosted-dock"]);
    appearance
}

/// Puts the library of the demonstration in the shell: the draft is clean, four updates wait.
pub(crate) fn load(shell: &mut Shell, cx: &mut Context<Shell>) {
    let _ = shell.settings.adopt_appearance(&appearance(), None);
    shell.changed(cx);
}

/// Plays a scenario: the library, then the gestures it shows the result of.
pub(crate) fn apply(shell: &mut Shell, name: &str, cx: &mut Context<Shell>) -> bool {
    if !is_scenario(name) {
        return false;
    }
    load(shell, cx);
    let play = |shell: &mut Shell, gesture: ThemeGesture, cx: &mut Context<Shell>| {
        shell.theme_gesture(gesture, cx);
    };
    match name {
        "updates-themes-folded" => shell.updates.theme_open = Some(None),
        "updates-themes-answered" => {
            play(
                shell,
                ThemeGesture::UseGloofs {
                    id: "daylight".to_owned(),
                    key: DAYLIGHT_CONFLICT.to_owned(),
                    on: true,
                },
                cx,
            );
            play(shell, ThemeGesture::Update("daylight".to_owned()), cx);
            play(shell, ThemeGesture::Keep("frosted-dock".to_owned()), cx);
        }
        "updates-themes-all" | "updates-themes-back" => {
            play(shell, ThemeGesture::UpdateAll, cx);
            if name == "updates-themes-back" {
                play(shell, ThemeGesture::GoBack("night".to_owned()), cx);
            }
        }
        _ => {}
    }
    // The captures show the state, not the motion that led to it.
    shell.updates.theme_entered = None;
    true
}

#[cfg(test)]
mod tests {
    use loof_settings_model::SettingsModel;
    use loof_settings_model::updates::{UpdateAnswer, UpdateGroup};

    use super::*;

    fn model() -> SettingsModel {
        let demo = crate::offline::demo_snapshot();
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance: demo.appearance,
                effects: demo.effects,
            })
            .expect("the demonstration snapshot is valid");
        model
            .adopt_appearance(&appearance(), None)
            .expect("the demonstration library is valid");
        model
    }

    fn draft(model: &SettingsModel, key: &str) -> Option<String> {
        model.theme().values().get(key).cloned()
    }

    #[test]
    fn the_page_lists_the_four_themes_by_where_they_are() {
        let model = model();
        let sections = model.theme_update_sections();
        let listed: Vec<(&str, UpdateGroup, &str)> = sections
            .iter()
            .map(|section| (section.id.as_str(), section.group, section.tag()))
            .collect();
        assert_eq!(
            listed,
            [
                ("daylight", UpdateGroup::OnYourDesktop, "Theme"),
                ("frosted-dock", UpdateGroup::OnYourDesktop, "Theme layer"),
                ("gloof", UpdateGroup::NotInUse, "Changed by you"),
                ("nord", UpdateGroup::NotInUse, "As shipped"),
            ]
        );
        assert_eq!(model.theme_updates_waiting(), 4);
        assert_eq!(sections[0].summary(), "3 changes \u{b7} 1 stays yours");
        assert_eq!(
            sections[0].origin().as_deref(),
            Some("from gloof 0.1.0-beta.11")
        );
        // Never `1.0.0 → 1.0.0`: without its release, Nord says nothing of a version.
        assert_eq!(sections[3].origin(), None);
        assert_eq!(model.update_history().len(), 1);
        assert_eq!(model.update_history()[0].id, "night");
    }

    #[test]
    fn update_takes_the_changes_and_the_conflicts_given_to_gloof_and_undo_gives_them_back() {
        let mut model = model();
        assert!(!model.has_pending_changes());
        model
            .set_use_gloofs("daylight", DAYLIGHT_CONFLICT, true)
            .expect("a conflict of a waiting update");
        let section = model.theme_update_section("daylight").expect("a section");
        assert_eq!(section.taken(), 4);
        assert!(section.conflicts[0].use_gloofs);

        model.answer_update("daylight").expect("on the desktop");
        assert_eq!(model.update_answer("daylight"), Some(UpdateAnswer::Update));
        assert_eq!(model.theme_updates_waiting(), 3);
        assert_eq!(draft(&model, DAYLIGHT_CONFLICT).as_deref(), Some("38px"));
        assert_eq!(draft(&model, "dock.items.gap").as_deref(), Some("8px"));
        // What is the user's alone stays.
        assert_eq!(
            draft(&model, "dock.frame.radius.top-left").as_deref(),
            Some("12px")
        );
        assert!(model.has_pending_changes());
        assert_eq!(
            model
                .theme_update_section("daylight")
                .and_then(|section| section.answered_line()),
            Some("Daylight takes the update in your unsaved changes. Save keeps it.".to_owned())
        );

        model.undo_update_answer("daylight").expect("an answer");
        assert_eq!(model.update_answer("daylight"), None);
        assert_eq!(model.theme_updates_waiting(), 4);
        assert_eq!(draft(&model, DAYLIGHT_CONFLICT).as_deref(), Some("44px"));
        assert_eq!(draft(&model, "dock.items.gap").as_deref(), Some("6px"));
    }

    #[test]
    fn keep_mine_changes_no_setting_and_update_all_answers_every_theme() {
        let mut model = model();
        model.answer_keep("gloof").expect("a waiting update");
        assert_eq!(model.update_answer("gloof"), Some(UpdateAnswer::Keep));
        assert_eq!(
            model
                .theme_update_section("gloof")
                .and_then(|section| section.answered_line()),
            Some("Gloof stays as it is. This update will not be offered again.".to_owned())
        );
        assert_eq!(model.answer_update_all(), Ok(3));
        assert_eq!(model.theme_updates_waiting(), 0);
        // The conflict of Daylight was not given to gloof: the icon size stays the user's.
        assert_eq!(draft(&model, DAYLIGHT_CONFLICT).as_deref(), Some("44px"));
        assert_eq!(draft(&model, "bar.layout.gap").as_deref(), Some("8px"));

        model.discard_all();
        assert!(!model.has_pending_changes());
        assert_eq!(model.theme_updates_waiting(), 4);
        assert_eq!(draft(&model, "bar.layout.gap").as_deref(), Some("6px"));
    }

    #[test]
    fn go_back_brings_the_document_of_before_and_undo_takes_it_back() {
        let mut model = model();
        model.answer_go_back("night").expect("a saved update");
        assert!(model.update_history()[0].going_back);
        model.undo_update_answer("night").expect("an answer");
        assert!(!model.update_history()[0].going_back);
        assert_eq!(
            model.answer_update("night"),
            Err(loof_settings_model::updates::AnswerError::NoUpdate)
        );
    }
}
