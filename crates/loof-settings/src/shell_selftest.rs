//! End-to-end test of the shell against a **real core** (`LOOF_SETTINGS_GPUI_SHELL_SELFTEST=
//! <report.json>`), never active without the variable. It replays, in the real window, what a
//! user does: change a configuration setting and a Theme one, observe the
//! badges and the label of the adaptive button, open the recap sheet, close the window with
//! changes (the dialog must open), save with one change left out of the recap (the left-out draft
//! stays), save the rest with a restart, check the
//! reconnection to the replacement core, provoke a conflict (the save fails, the window
//! stays open), then close with "Save, restart and close".
//!
//! The gestures go through the real paths: `WM_CLOSE` posted to the window (GPUI's close
//! interception), keystrokes sent to the window (dialog focus, button activation),
//! calls to the shell actions for the header buttons (`save`, `edit_param`). The report is
//! rewritten after each step; the last step closes the window, the calling script checks the
//! process exit and the persisted state.
//!
//! To be run in a dedicated profile, with a candidate core of that same profile (`dev-run.ps1
//! -Parallel`), never against the installed shell.

use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, AsyncApp, Context, Keystroke, Window, WindowHandle};
use loof_settings_model::cost::{Cost, Entry, SaveLabel};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use crate::app::Shell;
use crate::model::{Link, Restart};

const HEIGHT: &str = "dock.defaults.thickness";
const THEME_COLOR: &str = "palette.primary.500";
const SETTLE: Duration = Duration::from_millis(250);

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var("LOOF_SETTINGS_GPUI_SHELL_SELFTEST") else {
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
        if std::env::var_os("LOOF_SETTINGS_GPUI_SHELL_SELFTEST_CAPTURE").is_some() {
            run.capture_phase().await;
        } else if std::env::var_os("LOOF_SETTINGS_GPUI_SHELL_SELFTEST_FINAL").is_some() {
            run.final_phase().await;
        } else {
            run.execute().await;
        }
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

    /// Waits for `condition` to be true, at most `timeout`.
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
            "[shell-selftest] {} {name}: {detail}",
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

    fn hwnd(&mut self) -> HWND {
        self.with(|_, window, _| {
            let RawWindowHandle::Win32(handle) =
                window.window_handle().expect("window handle").as_raw()
            else {
                panic!("not a Win32 window");
            };
            HWND(handle.hwnd.get() as *mut _)
        })
    }

    /// `WM_CLOSE`, as the window's cross does, the core on gloof's exit or Alt+F4.
    fn post_close(&mut self) {
        let hwnd = self.hwnd();
        // SAFETY: message posted to the window of this process.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    /// Types a key. The root view is not borrowed during the keystroke (`update_window`, not
    /// `WindowHandle::update`): a dialog button updates the shell.
    async fn key(&mut self, keystroke: &str) {
        let parsed = Keystroke::parse(keystroke).expect("valid keystroke");
        let _ = self
            .cx
            .update_window(self.handle.into(), move |_, window, cx| {
                window.dispatch_keystroke(parsed, cx);
            });
        self.sleep(SETTLE).await;
    }

    /// The Tab stops from the root: the focus goes from one control to the next in page order and
    /// ends up looping. Each stop is a distinct focus handle (GPUI), which we count.
    async fn tab_walk(&mut self) {
        self.with(|shell, window, _| window.focus(&shell.root_focus));
        self.sleep(SETTLE).await;
        let focused = |run: &mut Self| run.with(|_, window, cx| window.focused(cx));
        let start = focused(self);
        let mut seen = vec![start];
        let mut looped = false;
        for _ in 0..80 {
            self.key("tab").await;
            let at = focused(self);
            if seen.contains(&at) {
                looped = true;
                break;
            }
            seen.push(at);
        }
        let stops = seen.len();
        // The wordmark, the lines of the column (an entry, an object or the `+` of a section,
        // one stop each), its fold button and the Go to… field: the minimum of the chrome, before
        // the page itself (Save is a stop only with something to save, and then it is the last
        // stop, in the foot under the page).
        let roots = self.with(|shell, _, _| shell.column_lines().len());
        let chrome_stops = 1 + roots + 1 + 1;
        // Shift+Tab goes back to the previous stop.
        let before = focused(self);
        self.key("shift-tab").await;
        let after = focused(self);
        self.check(
            "Tab walks every control of the chrome and loops; Shift+Tab goes back",
            looped && stops >= chrome_stops && before != after,
            format!("{stops} distinct stops (at least {chrome_stops}), looped {looped}"),
        );
        self.with(|shell, window, _| window.focus(&shell.root_focus));
    }

    /// Home against the real core: the screen map carries the configured objects (real screens,
    /// snapshot instances), the Health card reads the live link, each page marks its cost, and a
    /// Dock added to the draft (Home has no Add, Carve adds) is a ↻ draft that Home draws dotted
    /// and Discard removes.
    async fn overview_and_markers(&mut self) {
        use loof_settings_model::nav::{ObjectKind, object_instances};
        use loof_settings_model::route::{Element, LibraryTab, Route};
        let (screens, placed, objects, instances) = self.with(|shell, _, cx| {
            shell.navigate(Route::new(Element::Overview), cx);
            let map = shell.settings.screen_map(&shell.objects.info);
            let config = shell.settings.config().draft();
            let instances: usize = [ObjectKind::StatusBar, ObjectKind::Dock]
                .into_iter()
                .map(|kind| object_instances(config, kind).len())
                .sum();
            (
                shell.objects.info.len(),
                map.monitors.len(),
                map.objects.len() + map.offscreen.len() + map.standby.len(),
                instances,
            )
        });
        self.check(
            "Home map: real displays and every configured object placed",
            screens >= 1 && placed >= 1 && objects == instances && objects >= 1,
            format!(
                "{screens} displays from the core, {placed} on the map, {objects} objects for {instances} instances"
            ),
        );
        // Health: the core is joined, so its row says so; the desktop row is the system's.
        let (core, desktop) = self.with(|shell, _, cx| {
            use loof_settings_model::overview::{HealthInput, health_rows};
            shell.navigate(Route::new(Element::Overview), cx);
            let (now, offset) = crate::updates::clock();
            let rows = health_rows(&HealthInput {
                core: shell.home_core_state(),
                desktop: crate::home::desktop_state(),
                pending: shell.settings.overview_summary().total(),
                now_unix_ms: now,
                utc_offset_secs: offset,
            });
            (rows[0].value.clone(), rows[1].value.clone())
        });
        self.check(
            "Home health: the core row says Connected, the desktop row says what the system sees",
            core.starts_with("Connected") && ["Running", "Not running"].contains(&desktop.as_str()),
            format!("core {core:?}, desktop {desktop:?}"),
        );
        // The status row: the core is joined, so `gloof` names its version and says what the
        // updates are doing, and `Windows` reads the saved taskbar setting; neither claims the
        // core is missing. `Windows` leads to its part of System, open and focused.
        let (rows, opened) = self.with(|shell, _, cx| {
            shell.navigate(Route::new(Element::Overview), cx);
            let rows = shell.home_status_rows(!shell.settings.registry().params().is_empty());
            shell.navigate(Route::new(Element::Advanced), cx);
            let found = shell.open_system_node("windows", cx);
            (rows, found && shell.advanced.parts.is_open("windows"))
        });
        self.check(
            "Home status: gloof and Windows say their state with the core joined, Windows opens its part",
            rows[0].name.starts_with("gloof ")
                && rows[0].text != "Needs the core"
                && rows[1].name == "Windows"
                && rows[1].text.contains("Taskbar")
                && opened,
            format!("{rows:?}, part opened {opened}"),
        );
        // The four cards of `On your desktop` stay in Settings: each opens the Library on
        // the tab of its object, filtered to `In use`, whatever filter was left there before.
        let landed: Vec<(String, Option<LibraryTab>, String)> = self.with(|shell, _, cx| {
            let cards = crate::home::desktop_cards(&shell.settings.overview_summary());
            cards
                .iter()
                .map(|card| {
                    shell.library.usage = loof_settings_model::catalog::UsageFilter::All;
                    shell.navigate(Route::new(Element::Overview), cx);
                    shell.navigate(card.route(), cx);
                    let tab = match shell.settings.router().current().element() {
                        Element::Library { tab, item: None } => Some(*tab),
                        _ => None,
                    };
                    (
                        card.name.clone(),
                        tab.filter(|tab| *tab == card.tab),
                        shell.library.usage.id().to_owned(),
                    )
                })
                .collect()
        });
        self.check(
            "Home cards: Theme, Layers, Effects and Modules each open their Library tab, In use",
            landed.len() == 4
                && landed
                    .iter()
                    .all(|(_, tab, usage)| tab.is_some() && usage == "in-use"),
            format!("{landed:?}"),
        );
        // One page per section: the marker says its cost (never Home).
        let markers: Vec<(&str, Option<Cost>)> = self.with(|shell, _, cx| {
            let pages = [
                ("overview", Route::new(Element::Overview)),
                ("system", Route::new(Element::Advanced)),
                (
                    "library",
                    Route::new(Element::Library {
                        tab: LibraryTab::Themes,
                        item: None,
                    }),
                ),
            ];
            pages
                .into_iter()
                .map(|(name, route)| {
                    shell.navigate(route, cx);
                    (
                        name,
                        shell.settings.router().current().element().page_cost(),
                    )
                })
                .collect()
        });
        self.check(
            "page costs by rubric: none on Home, restart on System, immediate on Library",
            markers
                == [
                    ("overview", None),
                    ("system", Some(Cost::Restart)),
                    ("library", Some(Cost::Immediate)),
                ],
            format!("{markers:?}"),
        );
        // Add a Dock as Carve's Add does: ↻ draft, new instance dotted on Home's map.
        let (pending, draft_on_map) = self.with(|shell, _, cx| {
            shell.navigate(Route::new(Element::Overview), cx);
            shell.obj_add_instance(ObjectKind::Dock, cx);
            let map = shell.settings.screen_map(&shell.objects.info);
            (
                Self::pending(shell),
                map.objects.iter().filter(|object| object.draft).count(),
            )
        });
        self.check(
            "Add a Dock to the draft: one restart draft, the new Dock drawn as a draft on Home's map",
            pending.len() == 1
                && pending[0].0 == Entry::Docks
                && pending[0].1 == Cost::Restart
                && draft_on_map == 1,
            format!("{pending:?}, {draft_on_map} draft objects"),
        );
        let clean = self.with(|shell, _, cx| {
            shell.discard_entry(Entry::Docks, cx);
            shell.navigate(Route::new(Element::Overview), cx);
            shell.settings.pending_changes().is_empty()
        });
        self.check("Discard removes the added Dock", clean, "");
    }

    /// What the shell says about itself: to attach to a failure so that it is understandable alone.
    fn context(&mut self) -> String {
        self.with(|shell, _, _| {
            format!(
                "appearance available {} ({:?}), banner {:?}, preview {:?}, previews active {}, link {:?}",
                shell.settings.appearance_available(),
                shell.settings.appearance_unavailable_reason(),
                shell.banner,
                shell.preview_status,
                shell.previews.is_active(),
                shell.conn.link,
            )
        })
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

    fn pending(shell: &Shell) -> Vec<(Entry, Cost, usize)> {
        shell
            .settings
            .pending_changes()
            .into_iter()
            .map(|change| (change.entry, change.cost, change.count))
            .collect()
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

        // 2. Nothing pending: the button is an inactive Save.
        let (clean, label) = self.with(|shell, _, _| {
            (
                shell.settings.pending_changes().is_empty() && !shell.can_save(),
                shell.settings.save_label(),
            )
        });
        self.check(
            "starts clean",
            clean && label.is_none(),
            format!("{label:?}"),
        );
        self.overview_and_markers().await;
        let height0 =
            self.with(|shell, _, _| shell.settings.param_value(HEIGHT).unwrap_or_default());
        let height_edited = height0.parse::<f64>().map_or(61., |value| value + 1.);
        self.facts["height_before"] = json!(height0);
        self.facts["height_edited"] = json!(height_edited);

        // 3. A configuration edit: ↻ badge on Docks, "Save and restart" button.
        self.with(|shell, _, cx| shell.edit_param(HEIGHT, &height_edited.to_string(), cx));
        let (pending, label, can_save) = self.with(|shell, _, _| {
            (
                Self::pending(shell),
                shell.settings.save_label(),
                shell.can_save(),
            )
        });
        self.check(
            "config edit: Docks restart badge and Save and restart",
            pending == [(Entry::Docks, Cost::Restart, 1)]
                && label == Some(SaveLabel::SaveAndRestart)
                && can_save,
            format!("{pending:?} {label:?}"),
        );

        // 3b. The new library's Theme is the gloof factory, which is edited where it is:
        //     there is nothing to prepare.
        let (prepared, detail) = self.prepare_editable_theme().await;
        self.check("an editable Theme is the edited document", prepared, detail);

        // 4. A Theme edit: ◐ badge, preview open on the core side after the coalescing. A value
        //    different from the current one at each run: the test is replayable on the same
        //    profile.
        let color = self.with(|shell, _, _| {
            let current = shell.settings.param_value(THEME_COLOR).unwrap_or_default();
            if current.eq_ignore_ascii_case("#336699") {
                "#993366"
            } else {
                "#336699"
            }
        });
        self.facts["theme_color"] = json!(color);
        self.with(|shell, _, cx| shell.edit_param(THEME_COLOR, color, cx));
        let previewing = self
            .wait(Duration::from_secs(8), |shell| {
                shell.previews.is_active() && shell.preview_status.is_some()
            })
            .await;
        let (pending, status) =
            self.with(|shell, _, _| (Self::pending(shell), shell.preview_status.clone()));
        let context = self.context();
        self.check(
            "theme edit: Theme live badge and preview session opened",
            previewing
                && pending.contains(&(Entry::Theme, Cost::Live, 1))
                && status.as_deref() == Some("settings.theme.preview: previewing"),
            format!("{pending:?}, last preview call: {status:?}; {context}"),
        );

        // 4a. Tab reaches all the chrome: the header (breadcrumb segments, Go to…, Carve) and the foot
        //     (Discard, Save); Shift+Tab does the reverse path.
        self.tab_walk().await;

        // 4b. The recap sheet: it opens from the foot with a sentence per change, all checked,
        //     and Esc closes it (the key goes through the real path of the window's keystrokes).
        self.with(|shell, window, cx| shell.toggle_changes(window, cx));
        self.sleep(Duration::from_millis(600)).await;
        let (open, items, checked, restarts) = self.with(|shell, _, _| {
            let recap = shell.settings.recap();
            (
                shell.changes_open,
                recap.items.len(),
                recap.left_out(&shell.recap.kept) == 0,
                recap.restart_count(&shell.recap.kept),
            )
        });
        self.check(
            "recap sheet opens with a checked sentence per change, one of them restarting",
            open && items >= 2 && checked && restarts == 1,
            format!("open {open}, {items} changes, all checked {checked}, {restarts} restart"),
        );
        self.key("escape").await;
        let closed = self.with(|shell, _, _| !shell.changes_open);
        self.check("Escape closes the recap sheet", closed, "");

        // 5. Close with changes: the recap sheet opens instead of the old dialog, the window stays.
        self.post_close();
        let asked = self
            .wait(Duration::from_secs(3), |shell| {
                shell.close_prompt.is_some() && shell.changes_open
            })
            .await;
        self.sleep(SETTLE).await;
        let still_open = self.handle.update(self.cx, |_, _, _| ()).is_ok();
        self.check(
            "WM_CLOSE with pending changes opens the recap instead of closing",
            asked && still_open,
            format!("recap open {asked}, window open {still_open}"),
        );
        // Escape closes the sheet: that is Cancel, the window and the drafts stay.
        self.key("escape").await;
        let dismissed = self
            .wait(Duration::from_secs(2), |shell| {
                shell.close_prompt.is_none() && !shell.changes_open
            })
            .await;
        let kept = self.with(|shell, _, _| shell.settings.has_pending_changes());
        let still_open = self.handle.update(self.cx, |_, _, _| ()).is_ok();
        self.check(
            "Escape on the recap is Cancel: window and drafts stay",
            dismissed && kept && still_open,
            format!("recap dismissed {dismissed}, drafts kept {kept}, window open {still_open}"),
        );

        // 6. A change left out of the recap: the Theme goes out, the configuration (the item that
        //    restarts the shell) stays a draft, nothing restarts.
        let left_out = self.with(|shell, _, cx| {
            shell.open_recap(cx);
            let recap = shell.settings.recap();
            let config = recap
                .items
                .iter()
                .find(|item| item.cost == Cost::Restart)
                .map(|item| item.id.clone());
            if let Some(id) = &config {
                shell.recap_toggle(id, false, cx);
            }
            (
                config.is_some(),
                recap.left_out(&shell.recap.kept),
                recap.restart_count(&shell.recap.kept),
            )
        });
        self.check(
            "recap: the configuration change is left out, nothing checked restarts",
            left_out == (true, 1, 0),
            format!("{left_out:?}"),
        );
        self.with(|shell, _, cx| shell.save_recap(cx));
        let done = self
            .wait(Duration::from_secs(20), |shell| !shell.saving)
            .await;
        let ended = self
            .wait(Duration::from_secs(8), |shell| {
                !shell.previews.is_active()
                    && shell.preview_status.as_deref() == Some("settings.theme.preview.end: ended")
            })
            .await;
        self.sleep(Duration::from_secs(2)).await;
        let (pending, restart, pid, status) = self.with(|shell, _, _| {
            (
                Self::pending(shell),
                shell.conn.restart.clone(),
                shell.conn.core_pid,
                shell.preview_status.clone(),
            )
        });
        let context = self.context();
        self.check(
            "Save with one change left out: theme saved, config still a draft, no restart, previews ended",
            done && ended
                && pending == [(Entry::Docks, Cost::Restart, 1)]
                && restart == Restart::Idle
                && pid == pid0,
            format!(
                "{pending:?} restart {restart:?} pid {pid:?}, last preview call: {status:?}; {context}"
            ),
        );

        // 6b. The Settings tokens follow the saved Theme (core's composed values).
        let (source, primary) = self.with(|shell, _, cx| {
            (
                shell.theme_values.is_some(),
                loof_gpui_kit::tokens::format_hex(
                    loof_gpui_kit::tokens::tokens(cx).palette.primary_500,
                ),
            )
        });
        self.check(
            "tokens: Settings palette follows the saved Theme from the core",
            source && primary.eq_ignore_ascii_case(color),
            format!("values from the core {source}, primary-500 {primary}, saved {color}"),
        );

        // 7. The rest from the recap: save and restart, core restart, reconnection, snapshot.
        let reopened = self.with(|shell, _, cx| {
            shell.open_recap(cx);
            let recap = shell.settings.recap();
            let all = recap.left_out(&shell.recap.kept) == 0;
            let restarts = recap.restart_count(&shell.recap.kept);
            shell.save_recap(cx);
            (all, restarts)
        });
        self.check(
            "recap: the left-out change is back, checked, and restarts the shell",
            reopened == (true, 1),
            format!("{reopened:?}"),
        );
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
        // The new snapshot arrives after the connection: leave time to adopt it.
        self.sleep(Duration::from_secs(2)).await;
        let (pid1, height, pending, label, revision1) = self.with(|shell, _, _| {
            (
                shell.conn.core_pid,
                shell.settings.param_value(HEIGHT).unwrap_or_default(),
                Self::pending(shell),
                shell.settings.save_label(),
                shell.settings.config().revision().map(str::to_owned),
            )
        });
        self.facts["core_pid_after"] = json!(pid1);
        self.check(
            "Save and restart: core replaced, reconnected, value persisted, drafts clean",
            restarted
                && pid1 != pid0
                && height == height_edited.to_string()
                && pending.is_empty()
                && label.is_none()
                && revision1 != revision0,
            format!("pid {pid0:?} -> {pid1:?}, height {height}, pending {pending:?}"),
        );
        if !restarted {
            return self.finish().await;
        }

        // 8. A conflict: the file changes outside Settings, the save fails, the window
        //    stays open and the recap says why.
        let next = format!("{}", height_edited + 1.);
        self.with(|shell, _, cx| shell.edit_param(HEIGHT, &next, cx));
        let config_path = loof_profile::Profile::current()
            .ok()
            .and_then(|profile| profile.config_file());
        let original = config_path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok());
        let touched = match (&config_path, &original) {
            (Some(path), Some(text)) => std::fs::write(
                path,
                format!("{text}\n# edited outside Settings (selftest)\n"),
            )
            .is_ok(),
            _ => false,
        };
        self.facts["config_path"] =
            json!(config_path.as_ref().map(|path| path.display().to_string()));
        self.check(
            "config file edited outside Settings",
            touched,
            format!("{config_path:?}"),
        );
        self.post_close();
        let asked = self
            .wait(Duration::from_secs(3), |shell| {
                shell.close_prompt.is_some() && shell.changes_open
            })
            .await;
        self.with(|shell, _, cx| shell.save_recap(cx));
        let failed = self
            .wait(Duration::from_secs(30), |shell| {
                !shell.saving && shell.recap.error.is_some()
            })
            .await;
        let (error, open) = (
            self.with(|shell, _, _| shell.recap.error.as_ref().map(ToString::to_string)),
            self.handle.update(self.cx, |_, _, _| ()).is_ok(),
        );
        self.check(
            "failed Save from the closing recap keeps the window open and says why",
            asked && failed && open,
            format!("{error:?}"),
        );
        // Put the file back as it was. The conflict lasts until the next snapshot ("close
        // and reopen Settings"): closing through "Save, restart and close" is the `final`
        // phase, in a new process.
        if let (Some(path), Some(text)) = (&config_path, &original) {
            let _ = std::fs::write(path, text);
        }
        self.with(|shell, window, cx| {
            shell.cancel_close(window, cx);
            shell.discard_all(cx);
        });
        self.finish().await;
    }

    /// `final` phase (`LOOF_SETTINGS_GPUI_SHELL_SELFTEST_FINAL=1`): a fresh process connects,
    /// modifies a value, closes the window (the recap opens) and saves from the recap. The window
    /// closes after the core restart; the script checks the process exit and the persisted value.
    async fn final_phase(&mut self) {
        let ready = self
            .wait(Duration::from_secs(45), |shell| {
                shell.conn.link == Link::Connected
                    && !shell.settings.registry().params().is_empty()
                    && shell.settings.config().revision().is_some()
            })
            .await;
        let (height0, pid0) = self.with(|shell, _, _| {
            (
                shell.settings.param_value(HEIGHT).unwrap_or_default(),
                shell.conn.core_pid,
            )
        });
        self.check(
            "connected, snapshot adopted",
            ready,
            format!("height {height0}, pid {pid0:?}"),
        );
        if !ready {
            return self.finish().await;
        }
        let edited = height0
            .parse::<f64>()
            .map_or(63., |value| value + 1.)
            .to_string();
        self.facts["height_final"] = json!(edited);
        self.facts["config_path"] = json!(
            loof_profile::Profile::current()
                .ok()
                .and_then(|profile| profile.config_file())
                .map(|path| path.display().to_string())
        );
        self.facts["core_pid_before"] = json!(pid0);
        self.with(|shell, _, cx| shell.edit_param(HEIGHT, &edited, cx));
        self.post_close();
        let asked = self
            .wait(Duration::from_secs(3), |shell| {
                shell.close_prompt.is_some() && shell.changes_open
            })
            .await;
        self.check("WM_CLOSE opens the recap", asked, "");
        self.flush("closing");
        self.with(|shell, _, cx| shell.save_recap(cx));
        // The rest (save, restart, close) is observed from outside: if the
        // window is still there after the delay, the test has failed.
        self.sleep(Duration::from_secs(150)).await;
        self.check(
            "window still open 150 s after Save and restart from the closing recap",
            false,
            "",
        );
        self.finish().await;
    }

    /// `capture` phase (`LOOF_SETTINGS_GPUI_SHELL_SELFTEST_CAPTURE=<image.png>`): puts the
    /// connected shell in a state to be photographed (a configuration value and a Theme one
    /// modified, Home open, changes panel open) then the capture **in the process** (swap chain
    /// read back, never the screen).
    async fn capture_phase(&mut self) {
        let ready = self
            .wait(Duration::from_secs(45), |shell| {
                shell.conn.link == Link::Connected && !shell.settings.registry().params().is_empty()
            })
            .await;
        let (prepared, detail) = self.prepare_editable_theme().await;
        self.check("connected, editable Theme", ready && prepared, detail);
        let height =
            self.with(|shell, _, _| shell.settings.param_value(HEIGHT).unwrap_or_default());
        let edited = height
            .parse::<f64>()
            .map_or(77., |value| value + 5.)
            .to_string();
        self.with(|shell, window, cx| {
            shell.edit_param(HEIGHT, &edited, cx);
            shell.edit_param(THEME_COLOR, "#3366ff", cx);
            shell.navigate(
                loof_settings_model::route::Route::new(
                    loof_settings_model::route::Element::Overview,
                ),
                cx,
            );
            shell.toggle_changes(window, cx);
        });
        self.flush("capture");
        self.sleep(SETTLE).await;
        let path = std::env::var("LOOF_SETTINGS_GPUI_SHELL_SELFTEST_CAPTURE").unwrap_or_default();
        let outcome =
            crate::capture::capture_to(self.handle, self.cx, std::path::Path::new(&path)).await;
        self.check(
            "in-process capture",
            outcome.is_ok(),
            outcome.err().unwrap_or(path),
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
