//! In-process test of `Updates › Themes`: `LOOF_SETTINGS_GPUI_UPDATES_THEMES_SELFTEST=<report.json>`
//! with `LOOF_SETTINGS_GPUI_OFFLINE=1`, `LOOF_SETTINGS_GPUI_OFFSCREEN=1` and a profile of its own
//! (`LOOF_PROFILE`), never active without them. It plays the gestures of the page on the shell of the
//! demonstration ([`crate::updates_themes_demo`], no core, the window is off any screen) and reads the
//! model back. Nothing is saved, nothing leaves the process.
//!
//! 1. the page lists the four Themes by where they are, the first that waits is unfolded, the history
//!    holds one line;
//! 2. `Use gloof's` and `Keep 44 px` on the conflict of Daylight change what `Update` takes, not the draft;
//! 3. `Update` puts the changes in the draft (the user's own setting stays), the next section opens,
//!    the Save is on; `Undo` gives the draft back and the section opens again;
//! 4. `Keep mine` answers without touching a setting; a second answer to the same Theme is refused;
//! 5. `Update all` answers every Theme that waits; `Discard` takes every answer back;
//! 6. `Go back` on the history line, then its `Undo`;
//! 7. the mark of Composition: it is painted for the base whose update waits, shows its bubble on
//!    focus, and a click leads to Updates with that section unfolded.
//!
//! The report is rewritten after each step.

use std::time::Duration;

use gpui::{App, AsyncApp, Context, Window, WindowHandle};
use loof_settings_model::route::Element;
use loof_settings_model::updates::{UpdateAnswer, UpdateGroup};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::updates_themes::ThemeGesture;
use crate::updates_themes_demo::{DAYLIGHT_CONFLICT, GLOOF_CONFLICT};

const SETTLE: Duration = Duration::from_millis(250);

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_UPDATES_THEMES_SELFTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        let mut run = Run {
            handle,
            cx,
            path,
            steps: Vec::new(),
        };
        run.execute().await;
    })
    .detach();
}

struct Run<'a> {
    handle: WindowHandle<Shell>,
    cx: &'a mut AsyncApp,
    path: String,
    steps: Vec<Value>,
}

/// The value of a setting in the draft of the Theme (`None`: no key).
fn written(shell: &Shell, key: &str) -> Option<String> {
    shell.settings.theme().values().get(key).cloned()
}

impl Run<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R) -> R {
        self.handle
            .update(self.cx, f)
            .expect("the Settings window is open")
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        eprintln!(
            "[updates-themes-selftest] {} {name}: {detail}",
            if ok { "ok  " } else { "FAIL" }
        );
        self.steps
            .push(json!({ "step": name, "ok": ok, "detail": detail }));
        self.write(None);
    }

    fn write(&self, done: Option<bool>) {
        let ok = self.steps.iter().all(|step| step["ok"] == json!(true));
        let report =
            json!({ "done": done.is_some(), "ok": ok && done != Some(false), "steps": self.steps });
        let _ = std::fs::write(
            &self.path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    }

    async fn settle(&mut self) {
        self.cx.background_executor().timer(SETTLE).await;
    }

    fn finish(&mut self) -> ! {
        let ok = self.steps.iter().all(|step| step["ok"] == json!(true));
        self.write(Some(ok));
        let _ = self.cx.update(|cx| cx.quit());
        std::process::exit(i32::from(!ok));
    }

    /// A gesture of the page, as its button plays it. Whether it was taken.
    fn gesture(&mut self, gesture: ThemeGesture) -> bool {
        self.with(|shell, _, cx| shell.theme_gesture(gesture, cx))
    }

    async fn execute(&mut self) {
        // The offline snapshot and the window need a moment.
        self.cx
            .background_executor()
            .timer(Duration::from_millis(2_500))
            .await;
        if std::env::var_os("LOOF_SETTINGS_GPUI_OFFSCREEN").is_none() {
            self.check(
                "off-screen",
                false,
                "run with LOOF_SETTINGS_GPUI_OFFSCREEN=1: the test opens a window",
            );
            self.finish();
        }
        self.with(|shell, _, cx| {
            crate::updates_themes_demo::apply(shell, "updates-themes", cx);
        });
        self.settle().await;
        self.listing();
        self.conflicts();
        self.settle().await;
        self.update_and_undo();
        self.settle().await;
        self.keep_mine();
        self.settle().await;
        self.update_all_and_discard();
        self.settle().await;
        self.go_back();
        self.settle().await;
        self.composition_mark().await;
        self.finish();
    }

    /// 1. The page lists the Themes by where they are.
    fn listing(&mut self) {
        let (ids, groups, open, waiting, history, shown) = self.with(|shell, _, _| {
            let sections = shell.settings.theme_update_sections();
            (
                sections
                    .iter()
                    .map(|section| section.id.clone())
                    .collect::<Vec<_>>(),
                sections
                    .iter()
                    .map(|section| section.group)
                    .collect::<Vec<_>>(),
                shell.theme_open_id(&sections),
                shell.settings.theme_updates_waiting(),
                shell.settings.update_history().len(),
                shell.theme_updates_shown(),
            )
        });
        self.check(
            "the four Themes in the order of the page",
            ids == ["daylight", "frosted-dock", "gloof", "nord"]
                && groups
                    == [
                        UpdateGroup::OnYourDesktop,
                        UpdateGroup::OnYourDesktop,
                        UpdateGroup::NotInUse,
                        UpdateGroup::NotInUse,
                    ],
            format!("{ids:?}"),
        );
        self.check(
            "every section is folded, four wait, one line of History",
            open.is_none() && waiting == 4 && history == 1 && shown,
            format!("open {open:?}, waiting {waiting}, history {history}"),
        );
    }

    /// 2. `Use gloof's` and `Keep 44 px`: what `Update` takes, not the draft.
    fn conflicts(&mut self) {
        let on = self.gesture(ThemeGesture::UseGloofs {
            id: "daylight".to_owned(),
            key: DAYLIGHT_CONFLICT.to_owned(),
            on: true,
        });
        let (taken_on, chosen, pending_on) = self.with(|shell, _, _| {
            let section = shell.settings.theme_update_section("daylight");
            (
                section.as_ref().map(|section| section.taken()),
                section
                    .as_ref()
                    .is_some_and(|section| section.conflicts[0].use_gloofs),
                shell.settings.has_pending_changes(),
            )
        });
        self.check(
            "Use gloof's takes the conflict into the update and writes nothing",
            on && taken_on == Some(4) && chosen && !pending_on,
            format!("taken {taken_on:?}, chosen {chosen}, pending {pending_on}"),
        );
        let off = self.gesture(ThemeGesture::UseGloofs {
            id: "daylight".to_owned(),
            key: DAYLIGHT_CONFLICT.to_owned(),
            on: false,
        });
        let taken_off = self.with(|shell, _, _| {
            shell
                .settings
                .theme_update_section("daylight")
                .map(|section| section.taken())
        });
        self.check(
            "Keep 44 px gives it back",
            off && taken_off == Some(3),
            format!("taken {taken_off:?}"),
        );
        let _ = self.gesture(ThemeGesture::UseGloofs {
            id: "daylight".to_owned(),
            key: DAYLIGHT_CONFLICT.to_owned(),
            on: true,
        });
    }

    /// 3. `Update` then `Undo`.
    fn update_and_undo(&mut self) {
        let taken = self.gesture(ThemeGesture::Update("daylight".to_owned()));
        let (answer, waiting, open, icon, gap, radius, pending) = self.with(|shell, _, _| {
            let sections = shell.settings.theme_update_sections();
            (
                shell.settings.update_answer("daylight"),
                shell.settings.theme_updates_waiting(),
                shell.theme_open_id(&sections),
                written(shell, DAYLIGHT_CONFLICT),
                written(shell, "dock.items.gap"),
                written(shell, "dock.frame.radius.top-left"),
                shell.settings.has_pending_changes(),
            )
        });
        self.check(
            "Update puts gloof's changes and the conflict given to gloof in the draft",
            taken
                && answer == Some(UpdateAnswer::Update)
                && waiting == 3
                && icon.as_deref() == Some("38px")
                && gap.as_deref() == Some("8px")
                && pending,
            format!("icon {icon:?}, gap {gap:?}, waiting {waiting}, pending {pending}"),
        );
        self.check(
            "what is the user's alone stays, and no section unfolds",
            radius.as_deref() == Some("12px") && open.is_none(),
            format!("radius {radius:?}, open {open:?}"),
        );
        let undone = self.gesture(ThemeGesture::Undo("daylight".to_owned()));
        let (answer, waiting, open, icon, gap, pending) = self.with(|shell, _, _| {
            let sections = shell.settings.theme_update_sections();
            (
                shell.settings.update_answer("daylight"),
                shell.settings.theme_updates_waiting(),
                shell.theme_open_id(&sections),
                written(shell, DAYLIGHT_CONFLICT),
                written(shell, "dock.items.gap"),
                shell.settings.has_pending_changes(),
            )
        });
        self.check(
            "Undo gives the draft back and the section comes back folded",
            undone
                && answer.is_none()
                && waiting == 4
                && open.is_none()
                && icon.as_deref() == Some("44px")
                && gap.as_deref() == Some("6px")
                && !pending,
            format!("icon {icon:?}, gap {gap:?}, open {open:?}, pending {pending}"),
        );
    }

    /// 4. `Keep mine`, and a second answer refused.
    fn keep_mine(&mut self) {
        let bar_gap_before = self.with(|shell, _, _| written(shell, GLOOF_CONFLICT));
        let taken = self.gesture(ThemeGesture::Keep("gloof".to_owned()));
        let (answer, pending, bar_gap) = self.with(|shell, _, _| {
            (
                shell.settings.update_answer("gloof"),
                shell.settings.has_pending_changes(),
                written(shell, GLOOF_CONFLICT),
            )
        });
        self.check(
            "Keep mine answers and changes no setting",
            taken && answer == Some(UpdateAnswer::Keep) && pending && bar_gap == bar_gap_before,
            format!("answer {answer:?}, pending {pending}, draft unchanged {bar_gap:?}"),
        );
        let again = self.gesture(ThemeGesture::Update("gloof".to_owned()));
        self.check(
            "a second answer to the same Theme is refused",
            !again,
            format!("taken {again}"),
        );
        let undone = self.gesture(ThemeGesture::Undo("gloof".to_owned()));
        let waiting = self.with(|shell, _, _| shell.settings.theme_updates_waiting());
        self.check(
            "Undo of Keep mine",
            undone && waiting == 4,
            format!("waiting {waiting}"),
        );
    }

    /// 5. `Update all`, then `Discard`.
    fn update_all_and_discard(&mut self) {
        let taken = self.gesture(ThemeGesture::UpdateAll);
        let (waiting, answered, icon, bar, shown) = self.with(|shell, _, _| {
            let sections = shell.settings.theme_update_sections();
            (
                shell.settings.theme_updates_waiting(),
                sections
                    .iter()
                    .filter(|section| section.answer == Some(UpdateAnswer::Update))
                    .count(),
                written(shell, DAYLIGHT_CONFLICT),
                written(shell, "bar.layout.gap"),
                shell.theme_updates_shown(),
            )
        });
        self.check(
            "Update all answers every Theme and settles no conflict",
            taken
                && waiting == 0
                && answered == 4
                && icon.as_deref() == Some("38px")
                && bar.as_deref() == Some("8px")
                && shown,
            format!(
                "answered {answer}, icon {icon:?}, bar {bar:?}",
                answer = answered
            ),
        );
        self.with(|shell, _, cx| shell.discard_all(cx));
        let (waiting, pending, icon, bar) = self.with(|shell, _, _| {
            (
                shell.settings.theme_updates_waiting(),
                shell.settings.has_pending_changes(),
                written(shell, DAYLIGHT_CONFLICT),
                written(shell, "bar.layout.gap"),
            )
        });
        self.check(
            "Discard takes every answer back",
            waiting == 4
                && !pending
                && icon.as_deref() == Some("44px")
                && bar.as_deref() == Some("6px"),
            format!("waiting {waiting}, pending {pending}, icon {icon:?}, bar {bar:?}"),
        );
    }

    /// 6. `Go back` on a line of History, then its `Undo`.
    fn go_back(&mut self) {
        let taken = self.gesture(ThemeGesture::GoBack("night".to_owned()));
        let (going, text) = self.with(|shell, _, _| {
            let line = shell.settings.update_history().into_iter().next();
            (
                line.as_ref().is_some_and(|line| line.going_back),
                line.map(|line| line.going_back_text()),
            )
        });
        self.check(
            "Go back puts the line in its second state",
            taken
                && going
                && text.as_deref()
                    == Some(
                        "Night as it was before the update is back in your unsaved changes. Save keeps it.",
                    ),
            format!("{text:?}"),
        );
        let undone = self.gesture(ThemeGesture::Undo("night".to_owned()));
        let going = self.with(|shell, _, _| {
            shell
                .settings
                .update_history()
                .first()
                .is_some_and(|line| line.going_back)
        });
        self.check(
            "Undo of Go back",
            undone && !going,
            format!("going back {going}"),
        );
    }

    /// 7. The mark of Composition: painted, its bubble on focus, the click leads to Updates.
    async fn composition_mark(&mut self) {
        self.with(|shell, window, cx| {
            crate::carve::demo::apply(shell, "carve-composition-update", window, cx);
            // The bubble shows by hover and focus, not by the capture's pin.
            shell.carve.composition.unpin_update_tip();
            cx.notify();
        });
        self.settle().await;
        self.settle().await;
        let painted = self.with(|shell, _, _| shell.carve.composition.update_mark("gloof"));
        let Some(mark) = painted else {
            self.check(
                "the base whose update waits has its mark",
                false,
                "no mark was painted for gloof",
            );
            return;
        };
        self.check("the base whose update waits has its mark", true, "painted");
        let quiet = self.with(|_, window, cx| mark.read(cx).tip_shown(window));
        self.check(
            "the bubble is not there at rest",
            !quiet,
            format!("shown {quiet}"),
        );
        self.with(|_, window, cx| mark.update(cx, |mark, _| mark.focus(window)));
        self.settle().await;
        self.settle().await;
        let (shown, headline) = self.with(|_, window, cx| {
            let mark = mark.read(cx);
            (mark.tip_shown(window), mark.headline())
        });
        self.check(
            "the bubble shows on focus, with the release",
            shown && headline == "An update of Gloof from gloof 0.1.0-beta.11 is available.",
            format!("shown {shown}, {headline}"),
        );
        // What the click of the mark does (its closure updates the shell, which is leased here).
        self.with(|shell, _, cx| shell.review_theme_update("gloof", cx));
        self.settle().await;
        let (on_updates, open) = self.with(|shell, _, _| {
            let sections = shell.settings.theme_update_sections();
            (
                matches!(
                    shell.settings.router().current().element(),
                    Element::Updates
                ),
                shell.theme_open_id(&sections),
            )
        });
        self.check(
            "a click leads to Updates with that section unfolded",
            on_updates && open.as_deref() == Some("gloof"),
            format!("on Updates {on_updates}, open {open:?}"),
        );
    }
}
