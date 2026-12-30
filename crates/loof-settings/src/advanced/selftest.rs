//! End-to-end test of the System page (the former Advanced page) against a **real core**
//! (`LOOF_SETTINGS_GPUI_ADVANCED_SELFTEST=<report.json>`), never active without the variable. It
//! replays, in the real window, what a user does on the page: open it, change a Performance
//! setting, observe the ↻ badge and the "Save and restart" button, have the core
//! validate the draft (valid answer, then a problem attached to the field), restore the default,
//! save and restart, check the persisted value, then relaunch gloof with the "Restart gloof" tool.
//!
//! The setting touched is `fullscreen_saving` (surface saving under full screen), never
//! `hide_taskbar`: even in a candidate session, the user's taskbar must not depend on a test. To
//! be run in a dedicated profile with a candidate core of that same profile
//! and never against the installed shell.

use std::time::{Duration, Instant};

use gpui::{App, AsyncApp, Context, Window, WindowHandle};
use loof_settings_model::cost::{Cost, Entry, SaveLabel};
use loof_settings_model::route::{Element, Route};
use loof_settings_model::save::SaveScope;
use loof_settings_model::validation::Status;
use serde_json::{Value, json};

use crate::app::{After, Shell};
use crate::model::{Link, Restart};

const SAVING: &str = "behavior.fullscreen-saving";
const TASKBAR: &str = "behavior.hide-taskbar";

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var("LOOF_SETTINGS_GPUI_ADVANCED_SELFTEST") else {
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
            "[advanced-selftest] {} {name}: {detail}",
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

    fn ready(shell: &Shell) -> bool {
        shell.conn.link == Link::Connected
            && !shell.settings.registry().params().is_empty()
            && shell.settings.config().revision().is_some()
    }

    /// A value of `fullscreen_saving` different from `current`, among those the registry
    /// declares.
    fn other_value(shell: &Shell, current: &str) -> String {
        shell
            .settings
            .registry()
            .param(SAVING)
            .and_then(|param| param.values.clone())
            .unwrap_or_default()
            .into_iter()
            .find(|value| value != current)
            .unwrap_or_else(|| "normal".to_owned())
    }

    async fn execute(&mut self) {
        // 1. The core is joined, the snapshot adopted; the System page opens.
        let ready = self.wait(Duration::from_secs(45), Self::ready).await;
        let (params, pid0, revision0) = self.with(|shell, _, _| {
            (
                shell.settings.registry().params().len(),
                shell.conn.core_pid,
                shell.settings.config().revision().map(str::to_owned),
            )
        });
        self.check(
            "connected, snapshot adopted",
            ready,
            format!("{params} registry parameters, core pid {pid0:?}, revision {revision0:?}"),
        );
        if !ready {
            return self.finish().await;
        }
        self.facts["core_pid_before"] = json!(pid0);
        self.with(|shell, _, cx| shell.navigate(Route::new(Element::Advanced), cx));
        let (on_page, shown) = self.with(|shell, _, _| {
            (
                matches!(
                    shell.settings.router().current().element(),
                    Element::Advanced
                ),
                super::param_ids()
                    .filter(|id| shell.settings.registry().param(id).is_some())
                    .count(),
            )
        });
        self.check(
            "System page open and its parameters in the registry",
            on_page && shown == super::param_ids().count(),
            format!("on page {on_page}, {shown} parameters"),
        );

        // 1a. What System offers: five parts, the navigation mode
        //     gone, *Reset desktop layout* and *Open configuration file* among the tools, and the
        //     layout the core ships is a layout the draft can take, then give back.
        let sections: Vec<&str> = super::SECTIONS.iter().map(|section| section.id).collect();
        let tools: Vec<super::Tool> = super::SECTIONS
            .iter()
            .flat_map(|section| section.items.iter())
            .filter_map(|item| match item {
                super::Item::Tool(tool) => Some(*tool),
                _ => None,
            })
            .collect();
        self.check(
            "System: five parts, no Settings app part, its two tools",
            sections
                == [
                    "troubleshooting",
                    "windows",
                    "about",
                    "developer",
                    "reset-and-remove",
                ]
                && tools.contains(&super::Tool::ResetLayout)
                && tools.contains(&super::Tool::OpenConfigFile),
            format!("{sections:?}"),
        );
        let client = self.with(|shell, _, _| shell.client.clone());
        let answer = client
            .call(loof_ipc::settings::method::LAYOUT_DEFAULT, json!({}))
            .await;
        let shipped = answer
            .ok()
            .and_then(|answer| loof_settings_model::repair::default_layout(&answer));
        self.check(
            "the core ships a default layout (settings.layout.default)",
            shipped.as_ref().is_some_and(|layout| layout.len() >= 2),
            format!("{:?}", shipped.as_ref().map(Vec::len)),
        );
        if let Some(layout) = shipped {
            let (pending, restored) = self.with(move |shell, _, cx| {
                shell.obj_edit_config(
                    |config, _| {
                        loof_settings_model::repair::reset_layout(config, &layout);
                    },
                    cx,
                );
                let pending = Self::pending(shell);
                // Discard undoes it: the reset only ever edited the draft.
                shell.discard_all(cx);
                (pending, shell.settings.pending_changes().is_empty())
            });
            self.check(
                "Reset desktop layout edits the configuration draft only, and Discard undoes it",
                restored,
                format!("{pending:?}, restored {restored}"),
            );
        }

        // 2. Nothing pending, nothing to validate.
        let (clean, status, label) = self.with(|shell, _, _| {
            (
                shell.settings.pending_changes().is_empty() && !shell.can_save(),
                shell.validation.status().clone(),
                shell.settings.save_label(),
            )
        });
        self.check(
            "starts clean: no pending change, nothing to validate",
            clean && status == Status::Clean && label.is_none(),
            format!("{status:?} {label:?}"),
        );

        // 3. An edit of Performance (in the Windows part): ↻ badge on System (its Advanced accounting entry), "Save and restart" button.
        let (original, target) = self.with(|shell, _, _| {
            let current = shell.settings.param_value(SAVING).unwrap_or_default();
            let target = Self::other_value(shell, &current);
            (current, target)
        });
        self.facts["saving_before"] = json!(original);
        self.facts["saving_target"] = json!(target);
        let explicit_before = self.with(|shell, _, _| {
            shell
                .settings
                .config_param_state(SAVING)
                .is_ok_and(|state| state.explicit)
        });
        let taskbar_before =
            self.with(|shell, _, _| shell.settings.param_value(TASKBAR).unwrap_or_default());
        self.with(|shell, _, cx| shell.edit_param(SAVING, &target, cx));
        let (pending, label, can_save, state) = self.with(|shell, _, _| {
            (
                Self::pending(shell),
                shell.settings.save_label(),
                shell.can_save(),
                shell.settings.config_param_state(SAVING).ok(),
            )
        });
        self.check(
            "edit: System restart badge, Save and restart, row modified and not at default",
            pending == [(Entry::Advanced, Cost::Restart, 1)]
                && label == Some(SaveLabel::SaveAndRestart)
                && can_save
                && state.as_ref().is_some_and(|state| state.modified),
            format!("{pending:?} {label:?} {state:?}"),
        );

        // 4. The validation round trip: 220 ms later the core answers, the draft is valid.
        let valid = self
            .wait(Duration::from_secs(8), |shell| {
                shell.validation.status() == &Status::Valid
            })
            .await;
        let status = self.with(|shell, _, _| shell.validation.status().clone());
        self.check(
            "settings.validate answers valid for the edited draft",
            valid,
            format!("{status:?}"),
        );

        // 5. A draft the core refuses: the problem attaches to the field (`fullscreen_saving`).
        self.with(|shell, _, cx| shell.edit_param(SAVING, "turbo", cx));
        let immediately = self.with(|shell, _, _| {
            (
                shell.validation.status().clone(),
                shell.validation.issues().len(),
            )
        });
        let invalid = self
            .wait(Duration::from_secs(8), |shell| {
                shell.validation.status() == &Status::Invalid
            })
            .await;
        let (messages, outside) = self.with(|shell, _, _| {
            let path = shell.settings.config_issue_path(SAVING).unwrap_or_default();
            let messages: Vec<String> = shell
                .validation
                .issues_at(&path)
                .map(|issue| issue.message.clone())
                .collect();
            let owned: Vec<String> = super::param_ids()
                .filter_map(|id| shell.settings.config_issue_path(id))
                .collect();
            (messages, shell.validation.issues_outside(&owned).count())
        });
        self.check(
            "an invalid value is refused by the core and the issue lands on its field",
            invalid
                && immediately.0 == Status::Waiting
                && immediately.1 == 0
                && messages.len() == 1
                && outside == 0,
            format!("right after the edit {immediately:?}; field messages {messages:?}; elsewhere {outside}"),
        );

        // 6. Restore the default: the key leaves the draft, the line is no longer modified relative
        //    to the default, validation starts again.
        self.with(|shell, _, cx| shell.reset_param(SAVING, cx));
        let (state, issues_now) = self.with(|shell, _, _| {
            (
                shell.settings.config_param_state(SAVING).ok(),
                shell.validation.issues().len(),
            )
        });
        let valid_again = self
            .wait(Duration::from_secs(8), |shell| {
                matches!(shell.validation.status(), Status::Valid | Status::Clean)
            })
            .await;
        self.check(
            "Restore default: the key leaves the draft, the field's issue is gone",
            state
                .as_ref()
                .is_some_and(|state| state.is_default && !state.explicit)
                && issues_now == 0
                && valid_again,
            format!("{state:?}, issues {issues_now}, validation {valid_again}"),
        );

        // 7. The draft goes back to the target value, then Save and restart.
        self.with(|shell, _, cx| shell.edit_param(SAVING, &target, cx));
        self.with(|shell, _, cx| shell.save(SaveScope::All, After::Nothing, cx));
        let restarted = self
            .wait(Duration::from_secs(120), |shell| {
                shell.conn.link == Link::Connected
                    && shell.conn.restart == Restart::Idle
                    && !shell.saving
                    && shell.conn.core_pid.is_some()
                    && shell.conn.core_pid != pid0
                    && !shell.settings.registry().params().is_empty()
            })
            .await;
        self.sleep(Duration::from_secs(2)).await;
        let (pid1, value, pending, label, revision1, taskbar_after, status) =
            self.with(|shell, _, _| {
                (
                    shell.conn.core_pid,
                    shell.settings.param_value(SAVING).unwrap_or_default(),
                    Self::pending(shell),
                    shell.settings.save_label(),
                    shell.settings.config().revision().map(str::to_owned),
                    shell.settings.param_value(TASKBAR).unwrap_or_default(),
                    shell.validation.status().clone(),
                )
            });
        self.facts["core_pid_after_save"] = json!(pid1);
        self.facts["config_path"] = json!(
            loof_profile::Profile::current()
                .ok()
                .and_then(|profile| profile.config_file())
                .map(|path| path.display().to_string())
        );
        self.check(
            "Save and restart: core replaced, reconnected, value persisted, drafts and badge cleared",
            restarted
                && pid1 != pid0
                && value == target
                && pending.is_empty()
                && label.is_none()
                && revision1 != revision0
                && status == Status::Clean,
            format!(
                "pid {pid0:?} -> {pid1:?}, {SAVING} {value}, pending {pending:?}, validation {status:?}"
            ),
        );
        self.check(
            "the taskbar setting was never touched",
            taskbar_after == taskbar_before,
            format!("{taskbar_before} -> {taskbar_after}"),
        );
        if !restarted {
            return self.finish().await;
        }
        let on_disk = self.facts["config_path"]
            .as_str()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .is_some_and(|text| {
                text.lines().any(|line| {
                    let line = line.replace(' ', "");
                    line == format!("fullscreen_saving=\"{target}\"")
                })
            });
        self.check(
            "the TOML on disk carries the saved value",
            on_disk,
            self.facts["config_path"].to_string(),
        );

        // 8. The "Restart gloof" tool: restarts the core without saving, the page joins the
        //    replacement.
        let usable = self.with(|shell, _, _| shell.conn.can_restart() && !shell.busy());
        self.with(|shell, _, cx| shell.restart_gloof(cx));
        let restarted = self
            .wait(Duration::from_secs(120), |shell| {
                shell.conn.link == Link::Connected
                    && shell.conn.restart == Restart::Idle
                    && shell.conn.core_pid.is_some()
                    && shell.conn.core_pid != pid1
                    && !shell.settings.registry().params().is_empty()
            })
            .await;
        self.sleep(Duration::from_secs(2)).await;
        let (pid2, value) = self.with(|shell, _, _| {
            (
                shell.conn.core_pid,
                shell.settings.param_value(SAVING).unwrap_or_default(),
            )
        });
        self.facts["core_pid_after_restart"] = json!(pid2);
        self.check(
            "Restart gloof: core replaced and reconnected, saved value intact",
            usable && restarted && pid2 != pid1 && value == target,
            format!("usable {usable}, pid {pid1:?} -> {pid2:?}, {SAVING} {value}"),
        );

        // 9. Put the profile back as it was: restore the original value and save it.
        self.with(|shell, _, cx| {
            if explicit_before {
                shell.edit_param(SAVING, &original, cx);
            } else {
                shell.reset_param(SAVING, cx);
            }
        });
        self.with(|shell, _, cx| shell.save(SaveScope::All, After::Nothing, cx));
        let back = self
            .wait(Duration::from_secs(120), |shell| {
                shell.conn.link == Link::Connected
                    && shell.conn.restart == Restart::Idle
                    && !shell.saving
                    && shell.conn.core_pid.is_some()
                    && shell.conn.core_pid != pid2
                    && !shell.settings.registry().params().is_empty()
            })
            .await;
        self.sleep(Duration::from_secs(2)).await;
        let value = self.with(|shell, _, _| shell.settings.param_value(SAVING).unwrap_or_default());
        self.check(
            "the profile is back to its initial value",
            back && value == original,
            format!("{SAVING} {value}"),
        );
        self.finish().await;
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
