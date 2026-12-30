//! In-process test of Carve's Options face (`LOOF_SETTINGS_GPUI_CARVE_OPTIONS_SELFTEST=<report.json>`
//! with `LOOF_SETTINGS_GPUI_OFFLINE=1` and `LOOF_SETTINGS_GPUI_OFFSCREEN=1`), never active without
//! them. It plays the gestures of the face on the shell of the Objects demonstration snapshot (no
//! core, the window is off any screen) and reads the configuration draft back:
//!
//! 1. a row written under `Only this Dock`, then under `All Docks`; undone by its saved value;
//! 2. `Add`: a module lands right after the selected one, in its zone, and is selected; the draft
//!    still applies live; an object lands on an edge, is `New`, and does not apply live;
//! 4. `⋯`: Duplicate, Rename (and a refused name), Remove armed then confirmed;
//! 5. the root (`Add › Object` on it, a popup over its page), the list of the module types and `Restore gloof's defaults`
//!    (armed, then confirmed: one step of the draft, one sentence of the recap);
//! 6. the Library panel, the Effect switch of an instance, the « Used in » jump and `Manage
//!    applications…` (the dialog opens over the column without leaving Carve, builds at 400 px
//!    with a group open and none, and closes);
//! 7. the face builds for every kind of selection without a panic, and the special editors (the
//!    date blocks with a free text open, Gloofy, the system menu's lists and table, the Launcher's
//!    shortcut listening and refused) build in the single column;
//! 8. what the Objects pages' end-to-end test checked and still means: the date blocks (a free text
//!    is added, a valid full format rewrites the blocks, a refused one is flagged and changes
//!    nothing), the Status bars' reserved band is offered under `All Status bars`, and a number
//!    field keeps its width whether `↶` shows or not;
//! 9. `⋯` on a module: `Put in standby` and its banner, `Undo`, `Back on the Dock`, the applications of
//!    a Dock refused, `Remove` armed then confirmed;
//! 10. the band of the modules: on both faces of the Dock and on the page of a part,
//!     not on the page of a module; `Shift+F10` on a chip opens its menu, the focus on the first
//!     entry; `Put in standby` from it and `Undo`, then `Remove` in two presses, the page of the Dock
//!     staying.
//!
//! The report is rewritten after each step. Nothing is saved, nothing leaves the process.

use std::time::Duration;

use gpui::{App, AsyncApp, Context, Window, WindowHandle};
use loof_settings_model::carve::{Face, Object, Selection};
use loof_settings_model::catalog::{self, Query, Visual};
use loof_settings_model::modules_list::{self, CatalogModule};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::object_page::Section;
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::options::{AddPlan, Scope, Target};
use loof_settings_model::overview::Edge;
use loof_settings_model::route::{Element, LibraryTab};
use serde_json::{Value, json};

use super::scope;
use crate::app::Shell;

const DOCK: &str = "main-dock";
const SETTLE: Duration = Duration::from_millis(250);

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_CARVE_OPTIONS_SELFTEST") else {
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

impl Run<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R) -> R {
        self.handle
            .update(self.cx, f)
            .expect("the Settings window is open")
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        eprintln!(
            "[carve-options-selftest] {} {name}: {detail}",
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
        self.with(|shell, window, cx| {
            super::demo::apply(shell, "carve-options", window, cx);
        });
        self.settle().await;
        self.rows();
        self.settle().await;
        self.add_module();
        self.settle().await;
        self.object_actions();
        self.settle().await;
        self.add_object();
        self.settle().await;
        self.root_and_defaults();
        self.settle().await;
        self.restore_defaults();
        self.settle().await;
        self.composition_page();
        self.settle().await;
        self.library_panel();
        self.settle().await;
        self.effect_switch();
        self.settle().await;
        self.manage_dialog();
        self.settle().await;
        self.faces_build();
        self.special_editors();
        self.settle().await;
        self.date_blocks();
        self.bar_defaults();
        self.reset_keeps_widths().await;
        self.standby();
        self.settle().await;
        self.band().await;
        self.types_without_instances();
        self.finish();
    }

    fn finish(&mut self) -> ! {
        let ok = self.steps.iter().all(|step| step["ok"] == json!(true));
        self.write(Some(ok));
        let _ = self.cx.update(|cx| cx.quit());
        std::process::exit(i32::from(!ok));
    }

    /// 1. A row under each scope, and its undo.
    fn rows(&mut self) {
        let here = Target::Instance(ObjectKind::Dock, DOCK.into());
        let all = Target::TypeDefaults(ObjectKind::Dock);
        let (before_here, before_all) = self.with(|shell, _, _| {
            (
                effective(shell, &here, "thickness"),
                effective(shell, &all, "thickness"),
            )
        });
        let (after_here, after_all) = self.with(|shell, _, cx| {
            shell.obj_write_field(&here, "thickness", Some(json!(72)), cx);
            let first = effective(shell, &here, "thickness");
            shell.obj_write_field(&all, "thickness", Some(json!(52)), cx);
            (first, effective(shell, &all, "thickness"))
        });
        self.check(
            "a row writes the instance under `Only this Dock`",
            after_here == Some(json!(72)),
            format!("{before_here:?} -> {after_here:?}"),
        );
        self.check(
            "a row writes the defaults under `All Docks`",
            after_all == Some(json!(52)),
            format!("{before_all:?} -> {after_all:?}"),
        );
        let undone = self.with(|shell, _, cx| {
            let saved = shell.settings.saved_option(&here, "thickness");
            shell.obj_write_field(&here, "thickness", saved, cx);
            let saved_all = shell.settings.saved_option(&all, "thickness");
            shell.obj_write_field(&all, "thickness", saved_all, cx);
            (
                effective(shell, &here, "thickness"),
                effective(shell, &all, "thickness"),
            )
        });
        self.check(
            "undo brings both rows back to their saved value",
            undone == (before_here, before_all),
            format!("{undone:?}"),
        );
    }

    /// 2a. Add a module after the selected one.
    fn add_module(&mut self) {
        let module = Object::module(ObjectKind::Dock, DOCK, Zone::Center, 0, "applications");
        let outcome = self.with(|shell, window, cx| {
            shell.carve_select(module.clone(), cx);
            shell.opt_open_add(module.clone(), window, cx);
            let selection = Selection::new(module.clone());
            let AddPlan::Modules(plan) = shell.settings.add_plan(&selection, &shell.objects.info)
            else {
                return Err("a module selected must offer modules".to_owned());
            };
            let Some(entry) = plan
                .entries
                .iter()
                .find(|entry| entry.module_type == "datetime")
            else {
                return Err("the date and time module is not offered".to_owned());
            };
            let module_type = entry.module_type.clone();
            shell.opt_add_module(&plan, &module_type, cx);
            let selected = shell.carve_selection().object().clone();
            let center = objects::occurrences(
                shell.settings.config().draft(),
                ObjectKind::Dock,
                DOCK,
                Zone::Center,
            );
            Ok((
                selected,
                center
                    .into_iter()
                    .map(|o| o.module_type)
                    .collect::<Vec<_>>(),
                shell.settings.config_applies_live(),
                shell.carve.options.add.is_none(),
            ))
        });
        match outcome {
            Ok((selected, center, live, closed)) => {
                self.check(
                    "Add puts the module right after the selected one",
                    center.get(1).map(String::as_str) == Some("datetime"),
                    format!("center: {center:?}"),
                );
                self.check(
                    "the new module is selected",
                    matches!(&selected, Object::Module { zone: Zone::Center, index: 1, module_type, .. } if module_type == "datetime"),
                    format!("{selected:?}"),
                );
                self.check(
                    "adding a module applies live",
                    live,
                    format!("live: {live}"),
                );
                self.check("the popup closes once the module is added", closed, "");
                let trail = self.with(|shell, _, _| {
                    let selection = shell.carve.selection();
                    let last = selection
                        .breadcrumb()
                        .last()
                        .map(|crumb| crumb.target.clone());
                    (selection.face(), last)
                });
                // A module is one page: the face is its page's.
                self.check(
                    "the breadcrumb of the shell follows the module, on its page",
                    trail.0 == Face::Look
                        && trail.1.as_ref().map(Selection::object) == Some(&selected),
                    format!("{trail:?}"),
                );
            }
            Err(reason) => self.check("Add offers modules", false, reason),
        }
    }

    /// 9. `⋯` on a module, on a fresh snapshot.
    ///
    /// `Put in standby` keeps the module declared and selected, and its face opens with the banner;
    /// then `Undo`, `Back on the Dock`, the applications of a Dock refused, and `Remove` armed then
    /// confirmed.
    fn standby(&mut self) {
        let module = Object::module(ObjectKind::Dock, DOCK, Zone::Center, 2, "systray");
        let outcome = self.with(|shell, window, cx| {
            super::demo::apply(shell, "carve-options", window, cx);
            let draft = |shell: &Shell| shell.settings.config().draft().clone();
            let in_standby = |shell: &Shell| {
                objects::occurrence_at(
                    shell.settings.config().draft(),
                    ObjectKind::Dock,
                    DOCK,
                    Zone::Center,
                    2,
                )
                .is_some_and(|occurrence| occurrence.standby())
            };
            let original = draft(shell);
            super::demo::select(shell, Selection::new(module.clone()), cx);
            let t = loof_gpui_kit::tokens::tokens(cx);
            let no_banner = shell.opt_standby_banner(&t, &module, cx).is_none();

            shell.opt_standby(module.clone(), true, cx);
            let after = draft(shell);
            let put = in_standby(shell)
                && shell.carve_selection().object() == &module
                && shell.opt_standby_banner(&t, &module, cx).is_some();
            let selection = shell.carve_selection();
            let _ = super::render(shell, &selection, window, cx);

            shell.undo_drop(&original, &after, selection, cx);
            let undone = draft(shell) == original && !in_standby(shell);

            shell.opt_standby(module.clone(), true, cx);
            shell.opt_standby(module.clone(), false, cx);
            let back = draft(shell) == original && shell.carve_selection().object() == &module;

            // The applications of a Dock go to standby like any module (the Dock keeps its pins).
            let applications =
                Object::module(ObjectKind::Dock, DOCK, Zone::Center, 0, "applications");
            let apps_held = |shell: &Shell| {
                objects::occurrence_at(
                    shell.settings.config().draft(),
                    ObjectKind::Dock,
                    DOCK,
                    Zone::Center,
                    0,
                )
                .is_some_and(|occurrence| occurrence.standby())
            };
            shell.opt_standby(applications.clone(), true, cx);
            let apps_put = apps_held(shell);
            shell.opt_standby(applications, false, cx);
            let refused = apps_put && !apps_held(shell) && draft(shell) == original;

            let before = objects::occurrences(&original, ObjectKind::Dock, DOCK, Zone::Center);
            shell.opt_remove(module.clone(), cx);
            let armed =
                shell.carve.options.armed == Some(module.clone()) && draft(shell) == original;
            shell.opt_remove(module.clone(), cx);
            let left = objects::occurrences(
                shell.settings.config().draft(),
                ObjectKind::Dock,
                DOCK,
                Zone::Center,
            );
            let removed = left.len() + 1 == before.len()
                && shell.carve_selection().object() == &Object::instance(ObjectKind::Dock, DOCK);
            // The menu is shut and nothing is armed once the module is gone, and a third press
            // where the module's `Remove` was only arms the Dock around it, which a fourth, within a
            // double click, does not confirm.
            let quiet = !shell.carve.options.menu && shell.carve.options.armed.is_none();
            let dock = Object::instance(ObjectKind::Dock, DOCK);
            let there = |shell: &Shell| {
                objects::find_instance(shell.settings.config().draft(), ObjectKind::Dock, DOCK)
                    .is_some()
            };
            shell.opt_press_remove(dock.clone(), cx);
            let third = there(shell) && shell.carve.options.armed == Some(dock.clone());
            shell.opt_press_remove(dock.clone(), cx);
            let fourth = there(shell);
            // Another selection disarms.
            super::demo::select(shell, Selection::new(module.clone()), cx);
            shell.opt_disarm_on_change();
            let moved = shell.carve.options.armed.is_none();
            (
                no_banner,
                put,
                undone,
                back,
                refused,
                armed,
                removed && quiet,
                third && fourth && moved,
            )
        });
        let (no_banner, put, undone, back, refused, armed, removed, kept) = outcome;
        self.check(
            "Put in standby keeps the module declared and selected, with the banner",
            no_banner && put,
            "",
        );
        self.check("Undo gives the draft back as it was", undone, "");
        self.check("Back on the Dock shows it again, where it was", back, "");
        self.check(
            "the applications of a Dock can be put in standby and come back",
            refused,
            "",
        );
        self.check(
            "Remove on a module is armed first, then removes it, shuts the menu and selects its Dock",
            armed && removed,
            "",
        );
        self.check(
            "a third press arms the Dock around the module and a double click never removes it",
            kept,
            "",
        );
    }

    /// 10. The band of the modules and the menu of a chip.
    async fn band(&mut self) {
        let dock = Object::instance(ObjectKind::Dock, DOCK);
        let separator = Object::module(ObjectKind::Dock, DOCK, Zone::Center, 1, "separator");
        let shows = self.with(|shell, window, cx| {
            super::demo::apply(shell, "carve-options", window, cx);
            let t = loof_gpui_kit::tokens::tokens(cx);
            let look = Selection::new(dock.clone());
            let options = look.clone().with_face(Face::Options);
            let mut part = look.clone();
            let on_part = part.descend_part("dock.items");
            // The band is in the `Modules` of the page of the Dock: an old `Options` is the
            // page, and a part of its appearance is a page of its own, without it.
            let faces = shell.opt_band(&t, &look, window, cx).is_some()
                && shell.opt_band(&t, &options, window, cx).is_some()
                && on_part
                && shell.opt_band(&t, &part, window, cx).is_none();
            let module_look = shell
                .opt_band(&t, &Selection::new(separator.clone()), window, cx)
                .is_none();
            let module_options = shell
                .opt_band(
                    &t,
                    &Selection::new(separator.clone()).with_face(Face::Options),
                    window,
                    cx,
                )
                .is_none();
            // A zone with no module has no line: the other Dock has none at all.
            let lines = |shell: &Shell, name: &str| shell.opt_band_layout(ObjectKind::Dock, name);
            let no_empty = lines(shell, DOCK)
                .iter()
                .all(|(_, chips)| !chips.is_empty())
                && lines(shell, "side-dock").is_empty();
            (faces && no_empty, module_look && module_options)
        });
        self.check(
            "the band is on the page of the Dock and not on the page of a part, with no empty line",
            shows.0,
            "",
        );
        self.check("the band is not on the page of a module", shows.1, "");

        // The keyboard: the chip takes the focus, `Shift+F10` opens its menu. The Launcher's field
        // listened to the keys in an earlier step: it would take this one.
        self.with(|shell, window, cx| {
            shell.stop_shortcut_recording(cx);
            super::demo::select(shell, Selection::new(dock.clone()), cx);
            // The band is in `Modules`, which a Dock's page folds the first time (only its first
            // two sections are open): a folded section draws no chip to take the key.
            shell.page_open_section(&dock, &Section::Contents);
            let t = loof_gpui_kit::tokens::tokens(cx);
            let _ = shell.opt_band(&t, &Selection::new(dock.clone()), window, cx);
            if let Some(handle) = shell.carve.options.band.focus.get("center-1") {
                window.focus(handle);
            }
            cx.notify();
        });
        self.settle().await;
        let before = self.with(|shell, window, _| {
            let band = &shell.carve.options.band;
            format!(
                "chip focused before: {:?}, band drawn: {}, face: {:?}",
                band.focus
                    .get("center-1")
                    .map(|handle| handle.is_focused(window)),
                band.last.is_some(),
                shell.carve.selection().face(),
            )
        });
        // Through the window, as a key press: the shell is not being updated while it answers.
        let window: gpui::AnyWindowHandle = self.handle.into();
        let _ = gpui::AppContext::update_window(self.cx, window, |_, window, cx| {
            if let Ok(keys) = gpui::Keystroke::parse("shift-f10") {
                window.dispatch_keystroke(keys, cx);
            }
        });
        let keyed = self.with(|shell, _, _| {
            shell
                .carve
                .options
                .band
                .menu
                .as_ref()
                .map(|menu| (menu.module.clone(), menu.at.is_none()))
        });
        self.settle().await;
        let first = self.with(|shell, window, _| {
            shell
                .carve
                .options
                .band
                .menu
                .as_ref()
                .is_some_and(|menu| menu.entries[0].is_focused(window))
        });
        self.check(
            "Shift+F10 on a chip opens the menu of its module, anchored, the focus on its first entry",
            keyed
                .as_ref()
                .is_some_and(|(module, anchored)| *module == separator && *anchored)
                && first,
            format!("{keyed:?}, first entry focused: {first}; {before}"),
        );

        // `Put in standby` from the menu, then `Undo`: the page of the Dock stays.
        let outcome = self.with(|shell, window, cx| {
            let draft = |shell: &Shell| shell.settings.config().draft().clone();
            let held = |shell: &Shell| {
                objects::occurrence_at(
                    shell.settings.config().draft(),
                    ObjectKind::Dock,
                    DOCK,
                    Zone::Center,
                    1,
                )
                .map(|occurrence| occurrence.standby())
            };
            let original = draft(shell);
            let selection = shell.carve_selection();
            shell.opt_chip_standby(separator.clone(), true, window, cx);
            let after = draft(shell);
            let focused = shell
                .carve
                .options
                .band
                .focus
                .get("center-1")
                .is_some_and(|handle| handle.is_focused(window));
            let put = held(shell) == Some(true)
                && shell.carve_selection() == selection
                && shell.carve.options.band.menu.is_none()
                && focused;
            shell.undo_drop(&original, &after, selection.clone(), cx);
            let undone = draft(shell) == original && held(shell) == Some(false);

            // `Remove` in two presses: the first arms, a second within a double click does not
            // remove, a later one does.
            shell.opt_open_chip_menu(
                separator.clone(),
                "center-1".to_owned(),
                Some(gpui::point(gpui::px(200.), gpui::px(500.))),
                window,
                cx,
            );
            shell.opt_chip_press_remove(separator.clone(), window, cx);
            let armed = shell.carve.options.armed == Some(separator.clone())
                && shell.carve.options.band.menu.is_some()
                && draft(shell) == original;
            shell.opt_disarm_on_change();
            let kept_armed = shell.carve.options.armed == Some(separator.clone());
            shell.opt_chip_press_remove(separator.clone(), window, cx);
            let double = draft(shell) == original;
            shell.carve.options.armed_at =
                Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
            shell.opt_chip_press_remove(separator.clone(), window, cx);
            let removed = objects::occurrences(
                shell.settings.config().draft(),
                ObjectKind::Dock,
                DOCK,
                Zone::Center,
            )
            .iter()
            .all(|occurrence| occurrence.module_type != "separator")
                && shell.carve_selection() == selection
                && shell.carve.options.band.menu.is_none()
                && shell.carve.options.armed.is_none();
            (
                (put, focused),
                undone,
                armed && kept_armed && double,
                removed,
            )
        });
        let ((put, focused), undone, armed, removed) = outcome;
        self.check(
            "Put in standby from the menu of a chip keeps the page of the Dock and the focus on the chip",
            put,
            format!("focus on the chip: {focused}"),
        );
        self.check("Undo gives the chip back to its zone", undone, "");
        self.check(
            "Remove on a chip is armed first, and a double click does not confirm it",
            armed,
            "",
        );
        self.check(
            "a second press removes the module, the page of the Dock staying",
            removed,
            "",
        );
    }

    /// 4. `⋯`.
    fn object_actions(&mut self) {
        let copy = self.with(|shell, _, cx| {
            shell.opt_duplicate(ObjectKind::Dock, DOCK, cx);
            shell.carve_selection().object().clone()
        });
        let copy_name = match &copy {
            Object::Instance { name, .. } => name.clone(),
            _ => String::new(),
        };
        self.check(
            "Duplicate selects the copy",
            copy_name == "main-dock-copy",
            format!("{copy:?}"),
        );
        let (refused, accepted) = self.with(|shell, _, cx| {
            shell.opt_start_rename(ObjectKind::Dock, copy_name.clone(), cx);
            shell.opt_apply_rename(ObjectKind::Dock, &copy_name, "Not A Name!", cx);
            let refused = shell
                .carve
                .options
                .rename
                .as_ref()
                .and_then(|rename| rename.error)
                .is_some();
            shell.opt_apply_rename(ObjectKind::Dock, &copy_name, "harbor", cx);
            (refused, shell.carve_selection().object().clone())
        });
        self.check(
            "a refused name stays in the field with its reason",
            refused,
            "",
        );
        self.check(
            "Rename selects the instance under its new name",
            accepted == Object::instance(ObjectKind::Dock, "harbor"),
            format!("{accepted:?}"),
        );
        let (armed, gone) = self.with(|shell, _, cx| {
            let harbor = Object::instance(ObjectKind::Dock, "harbor");
            shell.opt_remove(harbor.clone(), cx);
            let armed = shell.carve.options.armed == Some(harbor.clone());
            let still_there =
                objects::find_instance(shell.settings.config().draft(), ObjectKind::Dock, "harbor")
                    .is_some();
            shell.opt_remove(harbor, cx);
            let gone =
                objects::find_instance(shell.settings.config().draft(), ObjectKind::Dock, "harbor")
                    .is_none();
            (armed && still_there, gone)
        });
        self.check("the first press on Remove only arms it", armed, "");
        self.check("the second press removes the object", gone, "");
    }

    /// 2b. Add an object.
    fn add_object(&mut self) {
        let outcome = self.with(|shell, _, cx| {
            let choices = shell.settings.add_objects_plan(None, &shell.objects.info);
            let Some(screen) = choices
                .choice(ObjectKind::StatusBar)
                .and_then(|choice| choice.screens.first())
            else {
                return Err("no screen to put a Status bar on".to_owned());
            };
            let monitor = screen.target.clone();
            shell.opt_add_object(&choices, ObjectKind::StatusBar, &monitor, Edge::Bottom, cx);
            let selected = shell.carve_selection().object().clone();
            let saved = match &selected {
                Object::Instance { kind, name } => {
                    objects::find_instance(shell.settings.config().baseline(), *kind, name)
                        .is_some()
                }
                _ => true,
            };
            Ok((selected, saved, shell.settings.config_applies_live()))
        });
        match outcome {
            Ok((selected, saved, live)) => {
                self.check(
                    "Add › Object selects the new object",
                    matches!(
                        &selected,
                        Object::Instance {
                            kind: ObjectKind::StatusBar,
                            ..
                        }
                    ),
                    format!("{selected:?}"),
                );
                self.check("a new object is not in the saved configuration", !saved, "");
                // A Bar or a Dock that comes is applied at Save by relaunching the host alone, never
                // the core: the draft counts as live, where it once restarted.
                self.check(
                    "a new object applies live at Save (the host relaunches, not the core)",
                    live,
                    format!("live: {live}"),
                );
            }
            Err(reason) => self.check("Add › Object offers an edge", false, reason),
        }
    }

    /// 5a. The root: `Add › Object` opens a popup over it, and the module types list their changed
    /// defaults.
    fn root_and_defaults(&mut self) {
        let built = self.with(|shell, window, cx| {
            super::demo::select(shell, Selection::root(), cx);
            let selection = shell.carve_selection();
            let t = loof_gpui_kit::tokens::tokens(cx);
            let drawn_closed = shell.opt_add_popup(&t, window, cx).is_none();
            shell.opt_open_add(Object::Root, window, cx);
            let drawn_open = shell.opt_add_popup(&t, window, cx).is_some();
            let popup = shell.carve.options.add.clone();
            // The page under it is the same one.
            let page = shell.carve_selection() == selection;
            // Closing the popup leaves the root as it was.
            shell.opt_close_add(cx);
            (
                popup,
                drawn_closed,
                drawn_open,
                page && shell.carve_selection() == selection,
                shell.carve.options.add.is_none(),
            )
        });
        self.check(
            "the root opens the one `Add` popup over its page, and closes it",
            built == (Some(Object::Root), true, true, true, true),
            format!("{built:?}"),
        );
        let rows = self.with(|shell, _, cx| {
            let rows = |shell: &Shell| {
                modules_list::catalog(
                    shell.settings.registry(),
                    shell.settings.config_schema(),
                    shell.settings.config().draft(),
                )
            };
            let before = rows(shell);
            let datetime = Target::ModuleDefaults("datetime".to_owned());
            shell.obj_write_field(
                &datetime,
                "blocks",
                Some(json!(["hour_24", "separator_colon", "minute_2"])),
                cx,
            );
            (before, rows(shell))
        });
        let (before, after) = rows;
        let count = |rows: &[CatalogModule], module_type: &str| {
            rows.iter()
                .find(|row| row.module_type == module_type)
                .map(|row| row.changed)
        };
        self.check(
            "the module types list every type of the catalog, options or not",
            !before.is_empty() && count(&before, "datetime").is_some(),
            format!("{} types", before.len()),
        );
        let moved = count(&before, "datetime").map(|changed| changed + 1);
        self.check(
            "a module default written counts one more value changed, on its type only",
            count(&after, "datetime") == moved
                && before
                    .iter()
                    .zip(&after)
                    .filter(|(row, _)| row.module_type != "datetime")
                    .all(|(row, next)| row.changed == next.changed),
            format!(
                "{:?} -> {:?}",
                count(&before, "datetime"),
                count(&after, "datetime")
            ),
        );
        // The list is a page with no tabs: it builds on either face, `Shared by all modules` is a
        // page of its own with the `Look` face only, and a module type of the list opens on its
        // one page, seen as `Look`, whatever face the list was on.
        let opened = self.with(|shell, window, cx| {
            let mut faces = Vec::new();
            for face in Face::ALL {
                // Not `demo::select`, which forces the `Options` face: the face is what is tested.
                shell
                    .carve
                    .select(Selection::new(Object::Modules).with_face(face));
                cx.notify();
                let selection = shell.carve_selection();
                let _ = super::render(shell, &selection, window, cx);
                shell.carve_select(Object::module_type("datetime"), cx);
                faces.push(shell.carve_selection().face() == Face::Look);
            }
            shell.carve_select(Object::AllModules, cx);
            let shared = shell.carve_selection();
            shell.carve_select(Object::module_type("datetime"), cx);
            let selection = shell.carve_selection();
            let scope = scope::current(&shell.settings, &selection);
            let plan = shell.settings.options_plan(&selection, scope);
            (
                faces,
                shared.faces().to_vec(),
                plan.scopes
                    .iter()
                    .map(|(_, label)| label.clone())
                    .collect::<Vec<_>>(),
            )
        });
        self.check(
            "the list of the modules builds on both faces and opens a type on its one page, `Look`",
            opened.0 == [true, true],
            format!("{:?}", opened.0),
        );
        self.check(
            "`Shared by all modules` has the Look face only",
            opened.1 == [Face::Look],
            format!("{:?}", opened.1),
        );
        self.check(
            "a module type opens on `All <Module> modules`",
            opened.2 == ["All Date & time modules"],
            format!("{:?}", opened.2),
        );
    }

    /// 5c. `Composition`: the page builds on both faces, `New layer` adds a row that
    /// applies everywhere, last, and opens its sheet, and Discard takes it away.
    fn composition_page(&mut self) {
        let outcome = self.with(|shell, window, cx| {
            // The drafts of the earlier scenarios are not this one's: it measures its own change.
            shell.discard_all(cx);
            let mut built = true;
            for face in Face::ALL {
                shell
                    .carve
                    .select(Selection::new(Object::Composition).with_face(face));
                cx.notify();
                let selection = shell.carve_selection();
                let _ = super::render(shell, &selection, window, cx);
                built &= selection.is_page();
            }
            let before = shell.settings.composition_view().layers.len();
            shell.composition_new_layer(cx);
            let view = shell.settings.composition_view();
            let row = view.layers.last().cloned();
            let sheet = shell.look.layer_popup.is_some();
            shell.look.layer_popup = None;
            let dirty = shell.settings.has_pending_changes();
            shell.discard_all(cx);
            let after = shell.settings.composition_view().layers.len();
            (
                built,
                before,
                row.map(|row| (row.started, row.enabled, row.reach)),
                sheet,
                dirty,
                after,
            )
        });
        self.check(
            "the composition page builds on both faces, New layer adds an empty row that applies everywhere and opens its sheet, Discard takes it away",
            outcome.0
                && outcome.2 == Some((true, true, "Everywhere".to_owned()))
                && outcome.3
                && !outcome.4
                && outcome.5 == outcome.1,
            format!("{outcome:?}"),
        );
    }

    /// 5b. `Restore gloof's defaults`: armed, then confirmed; one step of the draft, one sentence.
    fn restore_defaults(&mut self) {
        let docks = Target::TypeDefaults(ObjectKind::Dock);
        let outcome = self.with(|shell, _, cx| {
            shell.obj_write_field(&docks, "thickness", Some(json!(130)), cx);
            let written = effective(shell, &docks, "thickness");
            let version = shell.settings.config().version();
            shell.opt_restore_defaults(docks.clone(), cx);
            let armed = shell.carve.options.restore_armed == Some(docks.clone())
                && shell.settings.config().version() == version
                && effective(shell, &docks, "thickness") == written;
            shell.opt_restore_defaults(docks.clone(), cx);
            let steps = shell.settings.config().version() - version;
            let restored = effective(shell, &docks, "thickness");
            let recap = shell.settings.recap();
            let sentences: Vec<String> = recap
                .items
                .iter()
                .filter(|item| item.scope == "All docks")
                .map(|item| item.sentence.clone())
                .collect();
            (
                written,
                armed,
                steps,
                restored,
                shell.carve.options.restore_armed.is_none(),
                sentences,
            )
        });
        let (written, armed, steps, restored, disarmed, sentences) = outcome;
        self.check(
            "the first press on `Restore gloof's defaults` only arms it",
            written == Some(json!(130)) && armed,
            format!("{written:?}"),
        );
        self.check(
            "the second press forgets the type's defaults in one step of the draft",
            steps == 1 && restored != written && disarmed,
            format!("{steps} step(s), {restored:?}"),
        );
        self.check(
            "the recap says what the restore changed, for `All Docks`",
            sentences.iter().any(|sentence| !sentence.contains("130")),
            format!("{sentences:?}"),
        );
        let module = Target::ModuleDefaults("applications".to_owned());
        let outcome = self.with(|shell, _, cx| {
            let version = shell.settings.config().version();
            shell.opt_restore_defaults(module.clone(), cx);
            let armed = shell.carve.options.restore_armed == Some(module.clone());
            shell.opt_restore_defaults(module.clone(), cx);
            let count = objects::module_default_override_count(
                shell.settings.registry(),
                shell.settings.config_schema(),
                shell.settings.config().draft(),
                "applications",
            );
            let scopes: Vec<String> = shell
                .settings
                .recap()
                .items
                .iter()
                .map(|item| item.scope.clone())
                .collect();
            (
                armed,
                shell.settings.config().version() - version,
                count,
                scopes,
            )
        });
        self.check(
            "`Restore gloof's defaults` of a module type: armed, one step, nothing left over",
            outcome.0 && outcome.1 == 1 && outcome.2 == 0,
            format!("{outcome:?}"),
        );
        self.check(
            "the recap names the module type's scope (`All … modules`)",
            outcome
                .3
                .iter()
                .any(|scope| scope == "All Applications modules"),
            format!("{:?}", outcome.3),
        );
    }

    /// 6a. The Library panel: it opens on the router's Library, builds, `Esc` closes it, a selection
    /// puts it away; « Used in » leads to the Options of the module it names.
    fn library_panel(&mut self) {
        let outcome = self.with(|shell, window, cx| {
            shell.carve_open_library(cx);
            let t = loof_gpui_kit::tokens::tokens(cx);
            let _ = shell.carve_library_body(&t, window, cx);
            let opened = shell.carve.library
                && matches!(
                    shell.settings.router().current().element(),
                    loof_settings_model::route::Element::Library { .. }
                );
            let escaped = shell.carve_escape(cx);
            let closed = !shell.carve.library;
            shell.carve_open_library(cx);
            shell.carve.select(Selection::root());
            let put_away = !shell.carve.library;
            let at = shell.library_usage_selection(
                Selection::new(Object::instance(ObjectKind::Dock, DOCK)),
                Some((Zone::Center, 0)),
            );
            (
                opened,
                escaped && closed,
                put_away,
                at.object().clone(),
                at.face(),
            )
        });
        self.check("the Library opens in Carve's column", outcome.0, "");
        self.check("`Esc` closes the panel", outcome.1, "");
        self.check("a selection puts the panel away", outcome.2, "");
        self.check(
            "« Used in » leads to the page of the module it names",
            matches!(&outcome.3, Object::Module { zone: Zone::Center, index: 0, module_type, .. } if module_type == "applications")
                && outcome.4 == Face::Look,
            format!("{:?} {:?}", outcome.3, outcome.4),
        );
        self.library_click_previews();
    }

    /// 6a'. A click on a Theme or an Effect in the panel previews it and stays in the Library: the
    /// base of the draft and the Effects draft change, the panel and its route do not.
    fn library_click_previews(&mut self) {
        let outcome = self.with(|shell, _, cx| {
            shell.carve_open_library(cx);
            let card = |shell: &Shell, tab: LibraryTab, off: &dyn Fn(&Shell, &str) -> bool| {
                catalog::groups(&shell.settings, tab, &Query::default())
                    .iter()
                    .flat_map(|group| group.cards.iter())
                    .find(|card| {
                        !matches!(&card.visual, Visual::Theme { layer: Some(_), .. })
                            && off(shell, &card.id)
                    })
                    .map(|card| card.id.clone())
            };
            let theme = card(shell, LibraryTab::Themes, &|shell, id| {
                shell.settings.composition().draft().base.as_deref() != Some(id)
            });
            let effect = card(shell, LibraryTab::Effects, &|shell, id| {
                !shell
                    .settings
                    .effects()
                    .assignments()
                    .iter()
                    .any(|assignment| assignment.effect == id && assignment.enabled)
            });
            // This snapshot holds no Theme library: the Theme is shown by the capture
            // `library-carve-preview`, and played here only when there is one.
            let theme_done = theme.as_ref().is_none_or(|id| {
                shell.carve_library_preview(LibraryTab::Themes, id, cx)
                    && shell.settings.composition().draft().base.as_deref() == Some(id.as_str())
            });
            let effect_done = effect.as_ref().is_some_and(|id| {
                shell.carve_library_preview(LibraryTab::Effects, id, cx)
                    && shell
                        .settings
                        .effects()
                        .assignments()
                        .iter()
                        .any(|assignment| assignment.effect == *id && assignment.enabled)
            });
            let stayed = shell.carve.library
                && matches!(
                    shell.settings.router().current().element(),
                    Element::Library { .. }
                );
            // A Module has no preview: its row opens as usual.
            let module = !shell.carve_library_preview(LibraryTab::Modules, "cpu", cx);
            shell.carve_close_library(cx);
            (theme, effect, theme_done, effect_done, stayed, module)
        });
        self.check(
            "a click on a Theme or an Effect of the panel previews it and stays in the Library",
            outcome.2 && outcome.3 && outcome.4 && outcome.5,
            format!("{outcome:?}"),
        );
    }

    /// 6b. The Effect switch of an instance (Look's Effects list): the same write as the Effect's
    /// page, in the Effects draft.
    fn effect_switch(&mut self) {
        let outcome = self.with(|shell, _, cx| {
            // As the page reads it: the Theme's view of an Effect it carries.
            let state = |shell: &Shell| {
                objects::instance_effects(
                    &shell.settings.effects_view(false),
                    &shell.settings.effects_view(true),
                    ObjectKind::Dock,
                    DOCK,
                )
                .into_iter()
                .find(|effect| effect.id == "dock-organic-motion")
                .map(|effect| effect.state)
            };
            let before = state(shell);
            shell.look_set_effect_here(ObjectKind::Dock, DOCK, "dock-organic-motion", false, cx);
            let off = state(shell);
            let dirty = shell.settings.has_pending_changes();
            shell.look_set_effect_here(ObjectKind::Dock, DOCK, "dock-organic-motion", true, cx);
            (before, off, dirty, state(shell))
        });
        self.check(
            "the Effect switch turns an Effect off for one Dock and back on",
            outcome
                == (
                    Some(objects::EffectHere::Follows),
                    Some(objects::EffectHere::OffHere),
                    true,
                    Some(objects::EffectHere::Follows),
                ),
            format!("{outcome:?}"),
        );
    }

    /// 6c. `Manage applications` from the `⋯` menu of the applications module of the Dock: the
    /// dialog is over Carve's column, the window stays compact, the page does not change; it builds
    /// with a group open and with none, at the width of the window; closing it leaves the selection
    /// as it was.
    fn manage_dialog(&mut self) {
        use crate::frame::Mode;
        let outcome = self.with(|shell, window, cx| {
            super::demo::apply(shell, "carve-options-manage", window, cx);
            let route = shell.settings.router().current().to_path();
            let selection = shell.carve_selection();
            let on_the_module = selection.object()
                == &Object::module(ObjectKind::Dock, DOCK, Zone::Center, 0, "applications");
            shell.opt_manage(DOCK, window, cx);
            let opened = shell
                .objects
                .manage
                .as_ref()
                .map(|dialog| dialog.surface.clone());
            // The dialog has content (no core here), with a group open then folded.
            let mut built = Vec::new();
            for folded in [false, true] {
                let mut demo = crate::objects::demo::manage_demo(false);
                if folded {
                    demo.unfolded = None;
                }
                shell.obj_manage_demo(demo, cx);
                let _ = shell.render_carve(window, cx);
                let t = loof_gpui_kit::tokens::tokens(cx);
                built.push(shell.obj_manage_dialog(&t, cx).is_some());
            }
            let width = shell.viewport_width.get();
            let kept = shell.mode() == Mode::Compact
                && shell.settings.router().current().to_path() == route
                && shell.carve_selection() == selection;
            shell.obj_close_manage(window, cx);
            let closed = shell.objects.manage.is_none() && shell.carve_selection() == selection;
            (opened, built, width, kept && on_the_module, closed)
        });
        self.check(
            "`Manage applications` opens the dialog of the Dock over Carve's column",
            outcome.0.as_deref() == Some(DOCK) && outcome.3,
            format!("{:?}", outcome.0),
        );
        self.check(
            "the dialog builds with a group open and with none, at the window's width",
            outcome.1 == [true, true] && outcome.2 <= 520.,
            format!("{:?} at {} px", outcome.1, outcome.2),
        );
        self.check(
            "closing the dialog leaves the selection as it was",
            outcome.4,
            "",
        );
    }

    /// 7b. The special editors build in the column, in the states that were wide: the date blocks
    /// with a free text open, the Gloofy gallery, the lists and the table of the system menu, the
    /// Launcher's shortcut listening and refused.
    fn special_editors(&mut self) {
        let mut built = 0;
        for scenario in [
            "carve-options-datetime-text",
            "carve-options-brand",
            "carve-options-system",
            "carve-options-launcher-listening",
            "carve-options-launcher-refused",
        ] {
            self.with(|shell, window, cx| {
                super::demo::apply(shell, scenario, window, cx);
                let selection = shell.carve_selection();
                let _ = super::render(shell, &selection, window, cx);
            });
            built += 1;
        }
        self.check(
            "the special editors build in the single column",
            true,
            format!("{built} scenarios"),
        );
    }

    /// 8a. The date blocks, on the defaults of the date-time module: a free text lands after the
    /// inherited blocks; a valid full format rewrites the blocks (free text included); a refused
    /// one is flagged under the field and leaves the blocks alone. Put back as it was.
    fn date_blocks(&mut self) {
        let target = Target::ModuleDefaults("datetime".to_owned());
        let slot = "opt-module-datetime-blocks-format";
        let outcome = self.with(|shell, _, cx| {
            let explicit = shell
                .obj_field_for(&target, "blocks")
                .and_then(|field| field.explicit);
            let inherited = shell.obj_datetime_blocks_for_test(&target);
            shell.obj_datetime_edit(
                &target,
                "blocks",
                &loof_settings_model::datetime::BlockEdit::AddText("UTC".to_owned()),
                cx,
            );
            let with_text = shell.obj_datetime_blocks_for_test(&target);
            shell.obj_datetime_format_typed(&target, "blocks", slot, "%HH:%mm UTC", cx);
            let rewritten = shell.obj_datetime_blocks_for_test(&target);
            shell.obj_datetime_format_typed(&target, "blocks", slot, "%HH:%mm %QQ", cx);
            let error = shell
                .objects
                .format_notes
                .get(slot)
                .map(|note| note.error.message.clone());
            let unchanged = shell.obj_datetime_blocks_for_test(&target) == rewritten;
            shell.obj_write_field(&target, "blocks", explicit, cx);
            (inherited, with_text, rewritten, error, unchanged)
        });
        let (inherited, with_text, rewritten, error, unchanged) = outcome;
        self.check(
            "date blocks: Custom text adds a literal:UTC block after the inherited blocks",
            with_text.len() == inherited.len() + 1
                && with_text.last().map(String::as_str) == Some("literal:UTC")
                && with_text[..inherited.len()] == inherited[..],
            format!("{with_text:?}"),
        );
        self.check(
            "date blocks: a valid full format rewrites the blocks (free text included)",
            rewritten
                == [
                    "hour_24",
                    "separator_colon",
                    "minute_2",
                    "space",
                    "literal:UTC",
                ],
            format!("{rewritten:?}"),
        );
        self.check(
            "date blocks: an invalid full format is flagged and leaves the blocks alone",
            unchanged
                && error
                    .as_deref()
                    .is_some_and(|message| message.starts_with("Unknown token at character 9")),
            format!("{error:?}"),
        );
    }

    /// 8b. `All Status bars` offers the reserved band.
    fn bar_defaults(&mut self) {
        let offered = self.with(|shell, _, _| {
            shell
                .obj_field_for(&Target::TypeDefaults(ObjectKind::StatusBar), "reserved")
                .is_some()
        });
        self.check(
            "All Status bars offers the reserved band",
            offered,
            String::new(),
        );
    }

    /// 8c. A number field keeps its x and its width whether `↶` shows (a value of its own) or
    /// not: the kit's layout probe measures the fields of `All Docks` as drawn, then with the
    /// thickness written, then with it removed.
    async fn reset_keeps_widths(&mut self) {
        let docks = Target::TypeDefaults(ObjectKind::Dock);
        loof_gpui_kit::probe::start();
        self.with(|shell, _, cx| {
            let object = Object::Type {
                kind: ObjectKind::Dock,
            };
            super::demo::select(shell, Selection::new(object), cx);
        });
        self.frames().await;
        let inherited = measured_fields("number");
        self.with(|shell, _, cx| shell.obj_write_field(&docks, "thickness", Some(json!(72)), cx));
        self.frames().await;
        let overridden = measured_fields("number");
        self.with(|shell, _, cx| shell.obj_write_field(&docks, "thickness", None, cx));
        self.frames().await;
        let back = measured_fields("number");
        loof_gpui_kit::probe::stop();
        self.check(
            "the number fields keep their width whether `↶` shows or not",
            same_fields(&inherited, &overridden) && same_fields(&inherited, &back),
            format!("{} controls measured", inherited.len()),
        );
    }

    /// 7c. A desktop with no Status bar and no Dock: the types are still objects to edit. Their
    /// `All` opens on both faces without a panic, the root keeps a section for each, and what the root
    /// leads to for a type with no instance is that `All`.
    fn types_without_instances(&mut self) {
        let outcome = self.with(|shell, window, cx| {
            shell.obj_edit_config(
                |config, _| {
                    if let Some(surfaces) = config.get_mut("surface").and_then(Value::as_array_mut)
                    {
                        surfaces.clear();
                    }
                },
                cx,
            );
            let draft = shell.settings.config().draft().clone();
            let none_left = [ObjectKind::StatusBar, ObjectKind::Dock]
                .into_iter()
                .all(|kind| loof_settings_model::nav::object_instances(&draft, kind).is_empty());
            let mut built = 0;
            let mut leads = true;
            for (node, kind) in [("bar", ObjectKind::StatusBar), ("dock", ObjectKind::Dock)] {
                let all = Selection::new(Object::Type { kind });
                leads &= shell.look_object_selection(node) == all;
                // The page draws in a frame (its captures: `carve-look-no-bar-all`); it builds here
                // too, from an old `Options`.
                let selection = all.clone().with_face(Face::Options);
                super::demo::select(shell, selection.clone(), cx);
                let _ = shell.render_options_face(&selection, window, cx);
                built += 1;
            }
            (none_left, leads, built)
        });
        self.check(
            "with no Status bar and no Dock, `All` still opens its page and the root leads to it",
            outcome.0 && outcome.1 && outcome.2 == 2,
            format!("{outcome:?}"),
        );
    }

    /// Frames are drawn between two measures.
    async fn frames(&mut self) {
        self.cx
            .background_executor()
            .timer(Duration::from_millis(350))
            .await;
    }

    /// 7a. The face builds for every selection.
    fn faces_build(&mut self) {
        let selections = [
            Object::Root,
            Object::Launcher,
            Object::Type {
                kind: ObjectKind::Dock,
            },
            Object::instance(ObjectKind::Dock, DOCK),
            Object::instance(ObjectKind::StatusBar, "top"),
            Object::module(ObjectKind::Dock, DOCK, Zone::End, 0, "system_menu"),
            Object::module(ObjectKind::StatusBar, "top", Zone::End, 2, "datetime"),
            Object::module_type("battery"),
            Object::Modules,
            Object::Composition,
            Object::AllModules,
            Object::instance(ObjectKind::Dock, "gone"),
        ];
        let mut built = 0;
        for object in selections {
            for scope in Scope::ALL {
                self.with(|shell, window, cx| {
                    super::demo::select(shell, Selection::new(object.clone()), cx);
                    // The one scope of the page, for this object only where it has one.
                    shell.carve.selection_mut().set_scope(scope);
                    let selection = shell.carve_selection();
                    let _ = super::render(shell, &selection, window, cx);
                });
                built += 1;
            }
        }
        self.check(
            "the face builds for every selection and scope",
            true,
            format!("{built} faces"),
        );
    }
}

/// What the layout probe measured, for the controls whose name contains `filter`: their x and width.
fn measured_fields(filter: &str) -> std::collections::BTreeMap<String, (f32, f32)> {
    loof_gpui_kit::probe::snapshot()
        .into_iter()
        .filter(|(name, _)| name.contains(filter))
        .map(|(name, bounds)| {
            (
                name,
                (f32::from(bounds.origin.x), f32::from(bounds.size.width)),
            )
        })
        .collect()
}

/// Same controls, same x and same widths (to within half a pixel).
fn same_fields(
    a: &std::collections::BTreeMap<String, (f32, f32)>,
    b: &std::collections::BTreeMap<String, (f32, f32)>,
) -> bool {
    !a.is_empty()
        && a.len() == b.len()
        && a.iter().all(|(name, (x, w))| {
            b.get(name)
                .is_some_and(|(bx, bw)| (x - bx).abs() < 0.5 && (w - bw).abs() < 0.5)
        })
}

/// The effective value of a row in the draft.
fn effective(shell: &Shell, target: &Target, key: &str) -> Option<Value> {
    shell
        .settings
        .option_fields(target)
        .into_iter()
        .find(|field| field.key == key)
        .and_then(|field| field.effective().cloned())
}
