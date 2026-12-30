//! Keyboard run sheet of GPUI Settings:
//! `LOOF_SETTINGS_GPUI_KEYBOARD_SELFTEST=<report.json>`, never active without the variable. In the
//! real window, **without a mouse**, it goes through each section by keyboard alone: it arrives
//! there from the breadcrumb menu, sweeps the page's Tab stops (Tab, Shift+Tab, loop),
//! activates each stop with Enter then Space and notes what changes (route, drafts, panels, menus),
//! then checks that the page's main controls were reached and activated. The gestures specific to
//! menus and lists (Esc, arrows) have their own steps.
//!
//! The keys go through `Window::dispatch_keystroke`, in the process: no mouse, and no keystrokes
//! sent to the system (nothing reaches another application). The file pickers and the clipboard are
//! made inert (`crate::inert`): activating an "Import" or "Copy" button does not leave the process.
//! The run sheet runs **without a core** on the demonstration snapshot
//! (`LOOF_SETTINGS_GPUI_OFFLINE=1`, dedicated profile): saving or
//! restarting is impossible, which the run sheet does not seek (the ↻ gestures are covered by
//! `shell_selftest`, against a real core).
//!
//! The report is rewritten after each step; `failed` counts the failed steps, and the process exit
//! code is 1 if there are any. It also carries, per page, the Tab stops and what each did
//! (`pages`), enough to read what is not reachable.

mod chrome;
mod menus;
mod pages;
mod probe;

use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, AsyncApp, Context, FocusHandle, Keystroke, Window, WindowHandle};
use loof_settings_model::route::Route;
use serde_json::{Value, json};

use crate::app::Shell;

/// Wait after a key: the time of one paint, so that the focus tree follows the state.
const SETTLE: Duration = Duration::from_millis(30);

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_KEYBOARD_SELFTEST") else {
        return;
    };
    crate::inert::set(true);
    cx.spawn(async move |cx| {
        let mut run = Run {
            handle,
            cx,
            path,
            steps: Vec::new(),
            pages: Vec::new(),
            facts: json!({}),
            started: Instant::now(),
            prepare: None,
            last_ring: Vec::new(),
        };
        run.execute().await;
    })
    .detach();
}

/// What the application shows of its state, to note that a gesture had an effect.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sig {
    pub(crate) route: String,
    /// The node open in the route (Advanced section…).
    node: Option<String>,
    pending: String,
    /// Fingerprint of the four drafts: a rewritten value changes the fingerprint even when the
    /// number of pending changes stays the same.
    drafts: u64,
    flags: Vec<String>,
    toasts: Vec<String>,
    focus: Option<FocusHandle>,
}

impl Sig {
    fn read(shell: &Shell, window: &Window, cx: &App) -> Self {
        let mut flags = Vec::new();
        let mut flag = |name: &str, on: bool| {
            if on {
                flags.push(name.to_owned());
            }
        };
        flag("changes-open", shell.changes_open);
        flag("close-prompt", shell.close_prompt.is_some());
        flag("manage-open", shell.objects.manage.is_some());
        flag("library-delete-armed", shell.library.armed.is_some());
        flag("library-busy", shell.library.busy.is_some());
        flag("library-notice", shell.library.notice.is_some());
        flag("banner", shell.banner.is_some());
        flag("dev-page", shell.dev.is_some());
        let drafts = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            shell
                .settings
                .config()
                .draft()
                .to_string()
                .hash(&mut hasher);
            format!("{:?}", shell.settings.theme().values()).hash(&mut hasher);
            shell.settings.theme().name().hash(&mut hasher);
            shell.settings.theme().description().hash(&mut hasher);
            format!("{:?}", shell.settings.composition().draft()).hash(&mut hasher);
            format!("{:?}", shell.settings.effects().draft()).hash(&mut hasher);
            hasher.finish()
        };
        Self {
            // A page of the editor is not in the route: it is named by what it edits. The usage
            // filter a Library route names (Home's cards) is part of where it leads.
            route: if shell.on_carve_page() {
                let screen = if shell.look.all.open.is_some() {
                    " [all settings]"
                } else {
                    ""
                };
                format!("editor {:?}{screen}", shell.carve.selection().object())
            } else {
                format!(
                    "{:?}{}",
                    shell.settings.router().current().element(),
                    shell
                        .settings
                        .router()
                        .current()
                        .usage()
                        .map_or(String::new(), |usage| format!(" [{}]", usage.id()))
                )
            },
            node: shell.settings.router().current().node().map(str::to_owned),
            drafts,
            pending: shell
                .settings
                .pending_changes()
                .iter()
                .map(|change| format!("{:?}:{:?}:{}", change.entry, change.cost, change.count))
                .collect::<Vec<_>>()
                .join(","),
            flags,
            toasts: shell.toasts.read(cx).messages(),
            focus: window.focused(cx),
        }
    }

    /// What changed from `self` to `after`, in words ("route", "pending +Docks", "focus"…).
    fn effects(&self, after: &Sig) -> Vec<String> {
        let mut effects = Vec::new();
        if self.route != after.route {
            effects.push(format!("route -> {}", after.route));
        } else if self.node != after.node {
            effects.push(format!("node -> {:?}", after.node));
        }
        if self.pending != after.pending {
            effects.push(format!("pending {} -> {}", self.pending, after.pending));
        }
        if self.drafts != after.drafts && self.pending == after.pending {
            effects.push("drafts edited".to_owned());
        }
        for toast in &after.toasts {
            if !self.toasts.contains(toast) {
                effects.push(format!("+toast {toast}"));
            }
        }
        for flag in &after.flags {
            if !self.flags.contains(flag) {
                effects.push(format!("+{flag}"));
            }
        }
        for flag in &self.flags {
            if !after.flags.contains(flag) {
                effects.push(format!("-{flag}"));
            }
        }
        if self.focus != after.focus && effects.is_empty() {
            effects.push("focus".to_owned());
        }
        effects
    }
}

pub(crate) struct Run<'a> {
    pub(crate) handle: WindowHandle<Shell>,
    pub(crate) cx: &'a mut AsyncApp,
    path: String,
    steps: Vec<Value>,
    pages: Vec<Value>,
    pub(crate) facts: Value,
    started: Instant,
    /// Called after each reset: puts the page in the state the run sheet sweeps (a tab…).
    pub(crate) prepare: Option<fn(&mut Shell, &mut Context<Shell>)>,
    /// The focus handles of the last Tab round (`walk_stops`).
    pub(crate) last_ring: Vec<FocusHandle>,
}

impl Run<'_> {
    pub(crate) fn with<R>(
        &mut self,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
    ) -> R {
        self.handle
            .update(self.cx, f)
            .expect("the Settings window is open")
    }

    pub(crate) async fn sleep(&mut self, duration: Duration) {
        self.cx.background_executor().timer(duration).await;
    }

    pub(crate) fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        eprintln!(
            "[keyboard-selftest] {} {name}: {detail}",
            if ok { "ok  " } else { "FAIL" }
        );
        self.steps
            .push(json!({ "name": name, "ok": ok, "detail": detail }));
        self.flush("running");
    }

    pub(crate) fn add_page(&mut self, page: Value) {
        self.pages.push(page);
        self.flush("running");
    }

    pub(crate) fn flush(&self, state: &str) {
        let failed = self
            .steps
            .iter()
            .filter(|step| !step["ok"].as_bool().unwrap_or(false))
            .count();
        let report = json!({
            "state": state,
            "failed": failed,
            "steps": self.steps,
            "pages": self.pages,
            "facts": self.facts,
            "seconds": self.started.elapsed().as_secs(),
        });
        let _ = std::fs::write(
            &self.path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    }

    /// Types a key, like the keyboard: it goes to the element that has the focus. The root view is
    /// not borrowed during the keystroke (`update_window`, not `WindowHandle::update`).
    pub(crate) async fn key(&mut self, keystroke: &str) {
        let parsed = Keystroke::parse(keystroke).expect("valid keystroke");
        let _ = self
            .cx
            .update_window(self.handle.into(), move |_, window, cx| {
                window.dispatch_keystroke(parsed, cx);
            });
        self.sleep(SETTLE).await;
    }

    pub(crate) async fn keys(&mut self, keystroke: &str, count: usize) {
        for _ in 0..count {
            self.key(keystroke).await;
        }
    }

    /// Types a key without waiting for a paint: the focus tree stays that of the last frame.
    pub(crate) fn key_now(&mut self, keystroke: &str) {
        let parsed = Keystroke::parse(keystroke).expect("valid keystroke");
        let _ = self
            .cx
            .update_window(self.handle.into(), move |_, window, cx| {
                window.dispatch_keystroke(parsed, cx);
            });
    }

    /// Types the same key `count` times in a row, then waits for a paint. To replay a Tab path
    /// already traveled: without a paint between two keystrokes, the focus tree stays that of the
    /// page.
    pub(crate) async fn keys_fast(&mut self, keystroke: &str, count: usize) {
        let parsed = Keystroke::parse(keystroke).expect("valid keystroke");
        for _ in 0..count {
            let parsed = parsed.clone();
            let _ = self
                .cx
                .update_window(self.handle.into(), move |_, window, cx| {
                    window.dispatch_keystroke(parsed, cx);
                });
        }
        self.sleep(SETTLE).await;
    }

    /// Snapshots the window's rendering (read back from its own swap chain, never the screen) into
    /// `LOOF_SETTINGS_GPUI_KEYBOARD_SNAPSHOTS=<folder>`; without the variable, does nothing. Used
    /// to understand a run sheet failure.
    pub(crate) async fn snapshot(&mut self, name: &str) {
        let Ok(dir) = std::env::var("LOOF_SETTINGS_GPUI_KEYBOARD_SNAPSHOTS") else {
            return;
        };
        let file: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let path = std::path::Path::new(&dir).join(format!("{file}.png"));
        let _ = crate::capture::capture_to(self.handle, self.cx, &path).await;
    }

    pub(crate) fn sig(&mut self) -> Sig {
        self.with(|shell, window, cx| Sig::read(shell, window, cx))
    }

    pub(crate) fn focused(&mut self) -> Option<FocusHandle> {
        self.with(|_, window, cx| window.focused(cx))
    }

    /// Puts the application back in a neutral state on `route`: nothing pending, no panel, menu or
    /// dialog open, the lists at the top, the focus at the root. The application first goes through
    /// a neutral page, for the time of one paint: the elements of the swept page (scrolling areas,
    /// menus, control states) disappear and are reborn fresh, so that two sweeps start from the
    /// same state and the Tab stops find themselves at the same positions.
    pub(crate) async fn reset(&mut self, route: Route) {
        let prepare = self.prepare;
        let neutral = if matches!(
            route.element(),
            loof_settings_model::route::Element::Updates
        ) {
            loof_settings_model::route::Element::Overview
        } else {
            loof_settings_model::route::Element::Updates
        };
        self.with(|shell, window, cx| {
            shell.reset_for_recipe(Route::new(neutral), window, cx);
        });
        self.sleep(Duration::from_millis(80)).await;
        self.with(|shell, window, cx| {
            shell.reset_for_recipe(route, window, cx);
            if let Some(prepare) = prepare {
                prepare(shell, cx);
            }
        });
        self.sleep(Duration::from_millis(140)).await;
    }

    async fn execute(&mut self) {
        // The rich snapshot of the Objects (Modules in the areas, assigned Effects, a Theme layer,
        // two screens): enough to sweep pages that have content. Without a core, like `offline`.
        self.with(|shell, _, cx| {
            crate::objects::demo::load_snapshot(shell, cx);
        });
        self.sleep(Duration::from_millis(300)).await;
        // Without a snapshot, nothing to go through: the shell must be without a core with its test
        // data.
        let ready = self.with(|shell, _, _| shell.settings.registry().params().len());
        self.check(
            "the recipe runs on the demo snapshot (registry loaded, no core)",
            ready > 0,
            format!("{ready} registry parameters"),
        );
        // `LOOF_SETTINGS_GPUI_KEYBOARD_ONLY=menus,pages` replays only those parts (tuning).
        let only = std::env::var("LOOF_SETTINGS_GPUI_KEYBOARD_ONLY").unwrap_or_default();
        let wants = |part: &str| only.is_empty() || only.split(',').any(|name| name.trim() == part);
        if ready > 0 {
            if wants("chrome") {
                chrome::navigation(self).await;
            }
            if wants("pages") {
                pages::run(self).await;
            }
            if wants("menus") {
                menus::run(self).await;
            }
        }
        let failed = self
            .steps
            .iter()
            .filter(|step| !step["ok"].as_bool().unwrap_or(false))
            .count();
        self.flush("done");
        let _ = self.cx.update(|cx| cx.quit());
        // `quit` hands control back to `main`, which exits; code 1 signals the failures to the
        // calling script.
        if failed > 0 {
            std::process::exit(1);
        }
    }
}

impl Shell {
    /// Puts the shell back in a neutral state for the keyboard run sheet (never called outside it).
    pub(crate) fn reset_for_recipe(
        &mut self,
        route: Route,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.discard_all(cx);
        self.changes_open = false;
        self.close_prompt = None;
        self.banner = None;
        self.library.usage = loof_settings_model::catalog::UsageFilter::All;
        self.library
            .search
            .update(cx, |input, cx| input.set_value("", cx));
        self.objects.manage = None;
        self.library.armed = None;
        self.library.arm_timer = None;
        self.library.busy = None;
        self.library.notice = None;
        self.navigate(route, cx);
        window.focus(&self.root_focus);
    }
}
