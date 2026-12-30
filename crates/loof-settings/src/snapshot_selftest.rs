//! End-to-end test of the undoable adoption of a core state against a **real core**
//! (`LOOF_SETTINGS_GPUI_SNAPSHOT_SELFTEST=<report.json>`), never active without the variable.
//!
//! Real scenario, in the real window: drafts exist (a configuration value and a Theme one); the
//! configuration file changes outside Settings (the core's `settings.save`, without going through
//! the model, like an edit of `gloof.toml`); the core restarts, Settings reconnects and adopts the
//! new state, which sets the drafts aside. The toast offers "Keep my changes": the replay puts the
//! drafts back onto the new state (the value changed outside Settings is there), a Save goes
//! through without conflict. Then an edit after the adoption ends the undo, and the delay ends it
//! too.
//!
//! `LOOF_SETTINGS_GPUI_SNAPSHOT_SELFTEST_CAPTURE=<image.png>` photographs the window **in the
//! process** (swap chain, never the screen) at the moment the toast is displayed.
//!
//! To be run in a dedicated profile, with a candidate core of that same profile
//! and never against the installed shell.

use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, AsyncApp, Context, Window, WindowHandle};
use loof_settings_model::cost::{Cost, Entry};
use loof_settings_model::save::SaveScope;
use serde_json::{Value, json};

use crate::app::{After, Shell};
use crate::model::{Link, Restart};

const HEIGHT: &str = "dock.defaults.thickness";
const THEME_COLOR: &str = "palette.primary.500";
const SETTLE: Duration = Duration::from_millis(250);

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var("LOOF_SETTINGS_GPUI_SNAPSHOT_SELFTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        let mut run = Run {
            handle,
            cx,
            path: report_path,
            steps: Vec::new(),
            facts: json!({}),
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
    facts: Value,
}

impl Run<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R) -> R {
        self.handle
            .update(self.cx, f)
            .expect("the Settings window is open")
    }

    async fn sleep(&mut self, duration: Duration) {
        self.cx.background_executor().timer(duration).await;
    }

    async fn wait(&mut self, timeout: Duration, condition: impl Fn(&Shell) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.with(|shell, _, _| condition(shell)) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            self.sleep(Duration::from_millis(100)).await;
        }
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        eprintln!(
            "[snapshot-selftest] {} {name}: {detail}",
            if ok { "ok  " } else { "FAIL" }
        );
        self.steps
            .push(json!({ "name": name, "ok": ok, "detail": detail }));
        self.flush("running");
    }

    fn flush(&self, state: &str) {
        let failed = self
            .steps
            .iter()
            .filter(|step| !step["ok"].as_bool().unwrap_or(false))
            .count();
        let report = json!({
            "state": state,
            "failed": failed,
            "steps": self.steps,
            "facts": self.facts,
        });
        let _ = std::fs::write(
            &self.path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    }

    fn pending(shell: &Shell) -> Vec<(Entry, Cost, usize)> {
        shell
            .settings
            .pending_changes()
            .into_iter()
            .map(|change| (change.entry, change.cost, change.count))
            .collect()
    }

    fn toasts(&mut self) -> Vec<String> {
        self.with(|shell, _, cx| shell.toasts.read(cx).messages())
    }

    fn bar_height(shell: &Shell) -> Option<f64> {
        shell.settings.config().baseline()["defaults"]["bar"]["reserved"].as_f64()
    }

    /// The edited document is a Theme that can be changed: every Theme can, `gloof` included, so
    /// there is nothing to duplicate first.
    async fn prepare_editable_theme(&mut self) -> (bool, String) {
        let id = self.with(|shell, _, _| {
            shell
                .settings
                .edited_document()
                .map(|document| document.entry.id.clone())
        });
        (
            id.is_some(),
            format!("the edited Theme is {id:?}: nothing to prepare"),
        )
    }

    /// The configuration file changes outside Settings: direct `settings.save` to the core with the
    /// baseline revision, without going through the model (which does not know it). Returns the new
    /// reserved band of the Status bar, which the user's draft does not touch.
    async fn change_config_behind_settings(&mut self) -> Result<f64, String> {
        let (client, revision, mut config) = self.with(|shell, _, _| {
            (
                shell.client.clone(),
                shell.settings.config().revision().map(str::to_owned),
                shell.settings.config().baseline().clone(),
            )
        });
        let revision = revision.ok_or("no config revision")?;
        let current = config["defaults"]["bar"]["reserved"]
            .as_f64()
            .unwrap_or(44.);
        let next = current + 1.;
        config["defaults"]["bar"]["reserved"] = json!(next);
        let reply = client
            .call(
                "settings.save",
                json!({ "config_changed": true, "expected_revision": revision, "config": config }),
            )
            .await
            .map_err(|error| error.to_string())?;
        if reply["status"] == "saved" {
            Ok(next)
        } else {
            Err(format!("settings.save answered {reply}"))
        }
    }

    /// Restarts the core from Settings ("Restart gloof") and waits for the reconnection and the
    /// adoption of the new state.
    async fn restart_and_wait(&mut self, pid_before: Option<u32>) -> bool {
        // Without the recap sheet `Restart gloof` now opens: the drafts set aside by the
        // reload are what this test checks.
        self.with(|shell, _, cx| shell.restart_gloof_now(cx));
        self.wait(Duration::from_secs(120), |shell| {
            shell.conn.link == Link::Connected
                && shell.conn.restart == Restart::Idle
                && shell.conn.core_pid.is_some()
                && shell.conn.core_pid != pid_before
                && !shell.settings.registry().params().is_empty()
        })
        .await
    }

    async fn execute(&mut self) {
        // 1. The core is joined and the snapshot adopted.
        let ready = self
            .wait(Duration::from_secs(45), |shell| {
                shell.conn.link == Link::Connected
                    && !shell.settings.registry().params().is_empty()
                    && shell.settings.config().revision().is_some()
            })
            .await;
        let pid0 = self.with(|shell, _, _| shell.conn.core_pid);
        self.check(
            "connected, snapshot adopted",
            ready,
            format!("core pid {pid0:?}"),
        );
        if !ready {
            return self.finish().await;
        }
        let (prepared, detail) = self.prepare_editable_theme().await;
        self.check("an editable Theme is the edited document", prepared, detail);

        // 2. Drafts: a configuration value (Docks, restart) and a Theme one.
        let height0 =
            self.with(|shell, _, _| shell.settings.param_value(HEIGHT).unwrap_or_default());
        let height = height0.parse::<f64>().map_or(61., |value| value + 1.);
        let color = self.with(|shell, _, _| {
            if shell
                .settings
                .param_value(THEME_COLOR)
                .unwrap_or_default()
                .eq_ignore_ascii_case("#336699")
            {
                "#993366"
            } else {
                "#336699"
            }
        });
        self.with(|shell, _, cx| {
            shell.edit_param(HEIGHT, &height.to_string(), cx);
            shell.edit_param(THEME_COLOR, color, cx);
        });
        let drafted = self.with(|shell, _, _| Self::pending(shell));
        self.check(
            "two drafts: Docks (restart) and Theme (live)",
            drafted
                == [
                    (Entry::Docks, Cost::Restart, 1),
                    (Entry::Theme, Cost::Live, 1),
                ],
            format!("{drafted:?}"),
        );

        // 3. The file changes outside Settings, then the core restarts: the received snapshot sets
        //    the drafts aside.
        let defaults_before =
            self.with(|shell, _, _| shell.settings.config().baseline()["defaults"].clone());
        self.facts["defaults_before"] = defaults_before;
        let external = match self.change_config_behind_settings().await {
            Ok(next) => next,
            Err(error) => {
                self.check("config changed behind Settings", false, error);
                return self.finish().await;
            }
        };
        self.facts["external_bar_height"] = json!(external);
        self.check(
            "config changed behind Settings (core settings.save)",
            true,
            format!("defaults.bar.reserved = {external}"),
        );
        let restarted = self.restart_and_wait(pid0).await;
        let offered = self
            .wait(Duration::from_secs(20), |shell| {
                shell.dropped_toast.is_some()
            })
            .await;
        self.sleep(Duration::from_secs(1)).await;
        let (pid1, pending, baseline_bar, summary, action, revision1) =
            self.with(|shell, _, cx| {
                (
                    shell.conn.core_pid,
                    Self::pending(shell),
                    Self::bar_height(shell),
                    shell.settings.dropped_drafts(),
                    shell.dropped_toast.and_then(|(id, _)| {
                        shell.toasts.read(cx).action_label(id).map(str::to_owned)
                    }),
                    shell.settings.config().revision().map(str::to_owned),
                )
            });
        let defaults_after =
            self.with(|shell, _, _| shell.settings.config().baseline()["defaults"].clone());
        self.facts["defaults_after_restart"] = defaults_after;
        let messages = self.toasts();
        self.check(
            "core restarted: the new state replaced the drafts, the toast offers Keep my changes",
            restarted
                && offered
                && pid1 != pid0
                && pending.is_empty()
                && baseline_bar == Some(external)
                && action.as_deref() == Some("Keep my changes")
                && summary
                    .as_ref()
                    .is_some_and(|summary| summary.entries.len() == 2)
                && messages
                    .iter()
                    .any(|message| message.contains("Set aside") && message.contains("Docks")),
            format!(
                "pid {pid0:?} -> {pid1:?}, pending {pending:?}, baseline bar height {baseline_bar:?}, action {action:?}, toasts {messages:?}"
            ),
        );
        if !(restarted && offered) {
            return self.finish().await;
        }
        if let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_SNAPSHOT_SELFTEST_CAPTURE") {
            self.sleep(SETTLE).await;
            let outcome =
                crate::capture::capture_to(self.handle, self.cx, std::path::Path::new(&path)).await;
            self.check(
                "in-process capture of the toast",
                outcome.is_ok(),
                outcome.err().unwrap_or(path),
            );
        }

        // 4. "Keep my changes": the toast click, through the real path (the button's handler).
        let triggered = self.click_toast_action().await;
        self.sleep(SETTLE).await;
        let (
            pending,
            height_now,
            color_now,
            bar_baseline,
            bar_draft,
            revision2,
            conflict,
            blockers,
        ) = self.with(|shell, _, _| {
            (
                Self::pending(shell),
                shell.settings.param_value(HEIGHT).unwrap_or_default(),
                shell.settings.param_value(THEME_COLOR).unwrap_or_default(),
                Self::bar_height(shell),
                shell.settings.config().draft()["defaults"]["bar"]["reserved"].as_f64(),
                shell.settings.config().revision().map(str::to_owned),
                shell.settings.config().conflict().is_some(),
                shell.settings.save_blockers(SaveScope::All),
            )
        });
        let messages = self.toasts();
        self.check(
            "Keep my changes: the drafts are back on the new state, no conflict",
            triggered
                && pending == drafted
                && height_now == height.to_string()
                && color_now.eq_ignore_ascii_case(color)
                && bar_baseline == Some(external)
                && bar_draft == Some(external)
                && revision2 == revision1
                && !conflict
                && blockers.is_empty()
                && messages
                    .iter()
                    .any(|message| message.contains("Changes restored")),
            format!(
                "pending {pending:?}, height {height_now}, color {color_now}, bar baseline/draft {bar_baseline:?}/{bar_draft:?} (external {external}), conflict {conflict}, blockers {blockers:?}, toasts {messages:?}"
            ),
        );
        let gone = self.with(|shell, _, cx| {
            shell.dropped_toast.is_none()
                && shell.settings.dropped_drafts().is_none()
                && shell
                    .toasts
                    .read(cx)
                    .queue()
                    .items()
                    .iter()
                    .all(|item| !item.message.contains("Set aside"))
        });
        self.check("the offer is consumed and its toast closed", gone, "");

        // 5. The replayed drafts save without conflict: the saved configuration contains
        //    the user's value AND the one changed outside Settings.
        let pid1 = self.with(|shell, _, _| shell.conn.core_pid);
        self.with(|shell, _, cx| shell.save(SaveScope::All, After::Nothing, cx));
        let saved = self.restart_and_wait_after_save(pid1).await;
        self.sleep(Duration::from_secs(2)).await;
        let (pending, height_saved, bar_saved) = self.with(|shell, _, _| {
            (
                Self::pending(shell),
                shell.settings.param_value(HEIGHT).unwrap_or_default(),
                Self::bar_height(shell),
            )
        });
        self.check(
            "Save after the replay: both values persisted, drafts clean",
            saved
                && pending.is_empty()
                && height_saved == height.to_string()
                && bar_saved == Some(external),
            format!("pending {pending:?}, height {height_saved}, bar {bar_saved:?}"),
        );

        // 6. An edit after the adoption ends the undo.
        let pid2 = self.with(|shell, _, _| shell.conn.core_pid);
        let height2 = height + 1.;
        self.with(|shell, _, cx| shell.edit_param(HEIGHT, &height2.to_string(), cx));
        let restarted = self.restart_and_wait(pid2).await;
        let offered = self
            .wait(Duration::from_secs(20), |shell| {
                shell.dropped_toast.is_some()
            })
            .await;
        let token = self.with(|shell, _, _| shell.dropped_toast.map(|(_, token)| token));
        self.with(|shell, _, cx| shell.edit_param(HEIGHT, &(height2 + 1.).to_string(), cx));
        let (toast_gone, forgotten, drafts) = self.with(|shell, _, _| {
            (
                shell.dropped_toast.is_none(),
                shell.settings.dropped_drafts().is_none(),
                shell.settings.param_value(HEIGHT).unwrap_or_default(),
            )
        });
        self.with(|shell, _, cx| {
            if let Some(token) = token {
                shell.keep_dropped_changes(token, cx);
            }
        });
        let still = self.with(|shell, _, _| shell.settings.param_value(HEIGHT).unwrap_or_default());
        let messages = self.toasts();
        self.check(
            "an edit after the adoption ends the undo: the toast goes, the new edit is not overwritten",
            restarted
                && offered
                && toast_gone
                && forgotten
                && drafts == (height2 + 1.).to_string()
                && still == drafts
                && messages
                    .iter()
                    .any(|message| message.contains("can no longer be restored")),
            format!("draft {drafts} then {still}, toasts {messages:?}"),
        );
        self.with(|shell, _, cx| shell.discard_all(cx));

        // 7. The delay also ends the undo (shortcut for the test).
        let pid3 = self.with(|shell, _, _| shell.conn.core_pid);
        let height3 = height2 + 2.;
        self.with(|shell, _, cx| {
            shell.undo_window = Duration::from_millis(1500);
            shell.edit_param(HEIGHT, &height3.to_string(), cx);
        });
        let restarted = self.restart_and_wait(pid3).await;
        let offered = self
            .wait(Duration::from_secs(20), |shell| {
                shell.dropped_toast.is_some()
            })
            .await;
        let token = self.with(|shell, _, _| shell.dropped_toast.map(|(_, token)| token));
        self.sleep(Duration::from_millis(2600)).await;
        let (forgotten, showing) = self.with(|shell, _, cx| {
            (
                shell.settings.dropped_drafts().is_none(),
                shell
                    .dropped_toast
                    .is_some_and(|(id, _)| shell.toasts.read(cx).is_showing(id)),
            )
        });
        self.with(|shell, _, cx| {
            if let Some(token) = token {
                shell.keep_dropped_changes(token, cx);
            }
        });
        let nothing_back = self.with(|shell, _, _| !shell.settings.has_pending_changes());
        self.check(
            "the delay ends the undo: nothing is kept, nothing comes back",
            restarted && offered && forgotten && !showing && nothing_back,
            format!("forgotten {forgotten}, toast still showing {showing}"),
        );
        self.finish().await;
    }

    /// The click of the toast action: the handler the button calls, outside the borrow of
    /// the root view (like a keystroke of the window).
    async fn click_toast_action(&mut self) -> bool {
        let Some((id, toasts)) = self.with(|shell, _, _| {
            shell
                .dropped_toast
                .map(|(id, _)| (id, shell.toasts.clone()))
        }) else {
            return false;
        };
        self.cx
            .update_window(self.handle.into(), move |_, window, cx| {
                loof_gpui_kit::toast::ToastCenter::trigger_action(&toasts, id, window, cx)
            })
            .unwrap_or(false)
    }

    /// After a configuration Save, Settings itself restarts the core: we wait for the
    /// replacement and the end of the save.
    async fn restart_and_wait_after_save(&mut self, pid_before: Option<u32>) -> bool {
        self.wait(Duration::from_secs(120), |shell| {
            shell.conn.link == Link::Connected
                && shell.conn.restart == Restart::Idle
                && !shell.saving
                && shell.conn.core_pid.is_some()
                && shell.conn.core_pid != pid_before
                && !shell.settings.registry().params().is_empty()
        })
        .await
    }

    async fn finish(&mut self) {
        let failed = self
            .steps
            .iter()
            .filter(|step| !step["ok"].as_bool().unwrap_or(false))
            .count();
        self.flush(if failed == 0 { "passed" } else { "failed" });
        let _ = self.cx.update(|cx| cx.quit());
        std::process::exit(i32::from(failed != 0));
    }
}
