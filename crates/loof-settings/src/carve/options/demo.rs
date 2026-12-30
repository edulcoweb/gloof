//! The Options face for the in-process captures (`LOOF_SETTINGS_GPUI_SHELL_DEMO=carve-options…`, with
//! `LOOF_SETTINGS_GPUI_OFFLINE=1`, `LOOF_SETTINGS_GPUI_OFFSCREEN=1` and
//! `LOOF_SETTINGS_GPUI_CAPTURE=<png>`), never active without them.
//!
//! The scenarios use the snapshot of the Objects pages (modules in the zones, two screens) in
//! Carve's compact window (`carve::demo`), on the `Options` face.
//!
//! | Scenario | What it shows |
//! | --- | --- |
//! | `carve-options` | a Dock: scope tool, properties, the modules by zone |
//! | `carve-options-edited` | the same with `Thickness` written and not saved: its full dot, no word after its name |
//! | `carve-options-edited-tip` | the same, the bubble of that dot pinned: set here, `Reset to all docks`, `Changed since the last save.` and `Undo` |
//! | `carve-options-defaults` | the scope tool on `All Docks` |
//! | `carve-options-bar` | a Status bar, with its Theme minimum warning |
//! | `carve-options-module` | a placed module: options, `( Only this … \| Every … )` |
//! | `carve-options-tiles` | a module whose options are illustrated tiles (the system menu) |
//! | `carve-options-system-obsolete` | the System menu's Options, the file still setting labels and descriptions: `Overrides no longer read`, `Remove from the file` |
//! | `carve-options-launcher` | the Launcher |
//! | `carve-options-menu` | the `⋯` menu of a Dock |
//! | `carve-options-rename` | the rename field |
//! | `carve-options-add` / `-add-filtered` | `Add to main-dock`, a popup over the Options face of the Dock, the search empty / typed |
//! | `carve-options-add-object` / `-add-object-filtered` | the root's `Add`, a popup over the root: `Dock`, `Status bar`, the modules, the standby; the search typed |
//! | `carve-options-add-standby` | the root's `Add` with a module in standby: its row and the name of its object |
//! | `carve-options-edges` / `-edges-bar` | a new Dock / Bar being placed: the column folded to its line (`Cancel` with its `Esc`); in the full window, the dialog `Placing …` |
//! | `carve-options-new` | a Dock just added: `New · appears after Save (restarts)` |
//! | `carve-options-root` | the root: the objects and the `+` of their head, `All modules`, `Library` |
//! | `carve-options-modules` | `Modules`: `Shared by all modules`, then the types by where they stand (`N values changed`, a module in standby) |
//! | `carve-options-module-defaults` / `-armed` | `Every Date & time`, `Restore gloof's defaults` (armed) |
//! | `carve-options-type-defaults` | `All Docks` with values of their own, not saved, and `Restore gloof's defaults`: no mark on those rows, whose only news is the change |
//! | `carve-options-datetime-text` | the date blocks with a free text open: the 400 px of its rows |
//! | `carve-options-brand` | the Gloofy gallery in the column |
//! | `carve-options-system` | the lists and the table of the system menu in the column |
//! | `carve-options-launcher-reset` | the Launcher with `Presentation` changed then reset to what gloof ships: its window says nothing of a change |
//! | `carve-options-launcher-selected` | the Launcher with `Selected background` at another alpha, saved: its window offers nothing to follow again |
//! | `carve-options-launcher-window` | the Launcher with `Width` changed and the window of its row open |
//! | `carve-options-launcher-…` | the Launcher states: `-off`, `-empty`, `-listening`, `-hint`, `-unsupported`, `-unchecked`, `-refused`, `-set`, `-error`, `-edited` |
//! | `carve-options-manage` / `-manage-folded` | `Manage applications` (from the applications module) over the column, a group open / none |

use gpui::{Context, Window};
use loof_settings_model::carve::{Face, Object, Selection};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::options::{Scope, Target};

use crate::app::Shell;

const DOCK: &str = "main-dock";
const BAR: &str = "top";

/// Selects `selection` in the shell, on its `Options` face.
pub(crate) fn select(shell: &mut Shell, selection: Selection, cx: &mut Context<Shell>) {
    shell.carve.select(selection.with_face(Face::Options));
    cx.notify();
}

fn dock() -> Object {
    Object::instance(ObjectKind::Dock, DOCK)
}

/// Puts the shell on the scenario `name`. `true` if `name` is one of Options'.
pub fn apply(shell: &mut Shell, name: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
    let Some(scenario) = name.strip_prefix("carve-options") else {
        return false;
    };
    let scenario = scenario.trim_start_matches('-');
    // The Objects snapshot first (its modules, its screens), then Carve's compact window.
    crate::objects::demo::load_snapshot(shell, cx);
    crate::carve::demo::apply(shell, "carve", window, cx);
    tall_if_requested(shell, cx);
    let object = match scenario {
        "bar" => Object::instance(ObjectKind::StatusBar, BAR),
        "module" => Object::module(ObjectKind::StatusBar, BAR, Zone::End, 2, "datetime"),
        "tiles" | "system-obsolete" => {
            Object::module(ObjectKind::Dock, DOCK, Zone::End, 0, "system_menu")
        }
        // `Manage applications` is the `⋯` of the module that holds the applications of the Dock.
        "manage" | "manage-folded" => {
            Object::module(ObjectKind::Dock, DOCK, Zone::Center, 0, "applications")
        }
        "launcher" => Object::Launcher,
        "add-object" | "add-object-filtered" | "add-standby" | "edges" | "edges-bar" | "root" => {
            Object::Root
        }
        "modules" => Object::Modules,
        "module-defaults" | "module-defaults-armed" | "datetime-text" => {
            Object::module_type("datetime")
        }
        "brand" => Object::module_type("brand"),
        "system" => Object::module_type("system_menu"),
        "type-defaults" | "type-defaults-armed" => Object::Type {
            kind: ObjectKind::Dock,
        },
        // `All Status bars` of a desktop with no Status bar: the defaults are still there to edit.
        "no-bar" => Object::Type {
            kind: ObjectKind::StatusBar,
        },
        s if s.starts_with("launcher") => Object::Launcher,
        // `type:<id>`: the page of every module of that type (`Every CPU`); `module:<id>`: one
        // placed at the end of the Dock (the alignment pass walks every type).
        s if s.starts_with("type:") => Object::module_type(&s["type:".len()..]),
        s if s.starts_with("module:") => {
            let module_type = &s["module:".len()..];
            let mut index = 0;
            shell.obj_edit_config(
                |config, _| {
                    let dock = config["surface"].as_array_mut().and_then(|surfaces| {
                        surfaces.iter_mut().find(|surface| surface["name"] == DOCK)
                    });
                    if let Some(end) = dock.and_then(|dock| dock["end"].as_array_mut()) {
                        index = end.len();
                        end.push(serde_json::json!({ "type": module_type }));
                    }
                },
                cx,
            );
            Object::module(ObjectKind::Dock, DOCK, Zone::End, index, module_type)
        }
        _ => dock(),
    };
    select(shell, Selection::new(object.clone()), cx);
    match scenario {
        "edited" | "edited-tip" => {
            let target = Target::Instance(ObjectKind::Dock, DOCK.to_owned());
            shell.obj_write_field(&target, "thickness", Some(serde_json::json!(80)), cx);
            // The window of its row open: set here, then the change with its `Undo`.
            // After the page has settled: the demonstration still moves the selection once.
            if scenario == "edited-tip" {
                let id = crate::carve::row_window::real::config_row_id(&target, "thickness");
                cx.spawn(async move |shell, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1_500))
                        .await;
                    shell
                        .update(cx, |shell, cx| {
                            shell.row_window_follow(id);
                            cx.notify();
                        })
                        .ok();
                })
                .detach();
            }
        }
        "no-bar" => shell.obj_edit_config(
            |config, _| {
                if let Some(surfaces) = config
                    .get_mut("surface")
                    .and_then(serde_json::Value::as_array_mut)
                {
                    surfaces.retain(|surface| surface["type"] != "bar");
                }
            },
            cx,
        ),
        // The page of the object, for all of its kind.
        "defaults" => {
            let _ = object;
            shell.carve.selection_mut().set_scope(Scope::All);
            cx.notify();
        }
        // A file that still sets labels and descriptions of the System menu: `Overrides no longer
        // read` at the end of its Options.
        "system-obsolete" => shell.obj_edit_config(
            |config, _| {
                let menu = &mut config["defaults"]["modules"]["system_menu"];
                menu["labels"] = serde_json::json!({ "restart": "Reboot" });
                menu["descriptions"] = serde_json::json!({ "shutdown": "Off" });
            },
            cx,
        ),
        "modules" => {
            // Two module types with values of their own: `N values changed`.
            let datetime = Target::ModuleDefaults("datetime".to_owned());
            shell.obj_write_field(&datetime, "blocks", Some(datetime_blocks()), cx);
            let brand = Target::ModuleDefaults("brand".to_owned());
            shell.obj_write_field(&brand, "motion", Some(serde_json::json!("playful")), cx);
            // The first module of the Dock in standby: a type that stands in standby only.
            shell.obj_edit_config(
                |config, _| {
                    objects::set_module_standby(
                        config,
                        ObjectKind::Dock,
                        DOCK,
                        Zone::Start,
                        0,
                        true,
                    );
                },
                cx,
            );
        }
        "module-defaults" | "module-defaults-armed" | "datetime-text" => {
            let datetime = Target::ModuleDefaults("datetime".to_owned());
            shell.obj_write_field(&datetime, "blocks", Some(datetime_blocks()), cx);
            if scenario == "module-defaults-armed" {
                shell.opt_restore_defaults(datetime, cx);
            }
            if scenario == "datetime-text" {
                // The free text `UTC` of the blocks, open under the row.
                shell.objects.open_text = Some(("opt-module-datetime-blocks".to_owned(), 4));
            }
        }
        "brand" => {
            let brand = Target::ModuleDefaults("brand".to_owned());
            shell.obj_write_field(&brand, "motion", Some(serde_json::json!("playful")), cx);
        }
        "type-defaults" | "type-defaults-armed" => {
            let docks = Target::TypeDefaults(ObjectKind::Dock);
            shell.obj_write_field(&docks, "thickness", Some(serde_json::json!(120)), cx);
            shell.obj_write_field(&docks, "auto_hide", Some(serde_json::json!(true)), cx);
            if scenario == "type-defaults-armed" {
                shell.opt_restore_defaults(docks, cx);
            }
        }
        // The states of the Launcher's shortcut and status rows. The next three press a real key
        // on the window, after the frame: they go through the keystroke interceptor the field
        // installs, as a user's would.
        s if s.starts_with("launcher-") || s == "launcher" => {
            launcher_state(shell, s, window, cx);
        }
        "menu" => shell.opt_ui(cx, |ui| ui.menu = true),
        "manage" | "manage-folded" => {
            let mut demo = crate::objects::demo::manage_demo(false);
            if scenario == "manage-folded" {
                demo.unfolded = None;
            }
            shell.obj_manage_demo(demo, cx);
        }
        "rename" => shell.opt_start_rename(ObjectKind::Dock, DOCK.to_owned(), cx),
        "add" => shell.opt_open_add(object, window, cx),
        "add-filtered" | "add-object-filtered" => {
            shell.opt_open_add(object, window, cx);
            if let Some(search) = shell.carve.options.search.clone() {
                search.update(cx, |input, cx| input.set_value_at_start("date", cx));
            }
        }
        "add-object" => shell.opt_open_add(object, window, cx),
        "add-standby" => {
            // The Start module of the Dock and of the Status bar put in standby, and `start` typed: the
            // root's popup lists the module, then both in standby, each with its object.
            shell.obj_edit_config(
                |config, _| {
                    for (kind, name) in [(ObjectKind::Dock, DOCK), (ObjectKind::StatusBar, BAR)] {
                        objects::set_module_standby(config, kind, name, Zone::Start, 0, true);
                    }
                },
                cx,
            );
            shell.carve_select(Object::Root, cx);
            shell.opt_open_add(Object::Root, window, cx);
            if let Some(search) = shell.carve.options.search.clone() {
                search.update(cx, |input, cx| input.set_value_at_start("start", cx));
            }
        }
        // The column folds to its line; the full window keeps its size and shows the dialog.
        "edges" | "edges-bar" => {
            let kind = if scenario == "edges-bar" {
                ObjectKind::StatusBar
            } else {
                ObjectKind::Dock
            };
            shell.begin_place_object(kind, window, cx);
            if !shell.is_extended() {
                folded_for_capture(shell, cx);
            }
        }
        "new" => {
            let choices = shell
                .settings
                .add_objects_plan(Some(ObjectKind::Dock), &shell.objects.info);
            let monitor = choices
                .choice(ObjectKind::Dock)
                .and_then(|choice| choice.screens.first())
                .map(|screen| screen.target.clone());
            if let Some(monitor) = monitor {
                shell.obj_edit_config(
                    |config, _| {
                        let _ = choices.add(
                            config,
                            ObjectKind::Dock,
                            &monitor,
                            loof_settings_model::overview::Edge::Right,
                        );
                    },
                    cx,
                );
                let newest = loof_settings_model::nav::object_instances(
                    shell.settings.config().draft(),
                    ObjectKind::Dock,
                )
                .last()
                .cloned();
                if let Some(name) = newest {
                    shell.carve_select(Object::instance(ObjectKind::Dock, name), cx);
                }
            }
        }
        _ => {}
    }
    true
}

/// One state of the Launcher face: `launcher` (a shortcut set and live, a draft of its own),
/// `launcher-off` (the dependents inactive), `launcher-empty` (on, "Not set"), `-listening` (the
/// field listens), `-hint` (a key without a modifier was pressed), `-unsupported` (a key the core
/// cannot register), `-unchecked` (a valid combination, with no core to check it), `-refused` (a
/// combination another program holds), `-set` (a shortcut, the running core ready), `-error` (the
/// core could not register it) and `-edited` (a draft the core has not seen).
fn launcher_state(shell: &mut Shell, scenario: &str, window: &mut Window, cx: &mut Context<Shell>) {
    use crate::launcher::Known;
    use loof_ipc::launcher::Status;
    let known = |enabled: bool, shortcut: &str, registered: bool, error: Option<&str>| {
        Known::Status(Status {
            enabled,
            shortcut: shortcut.to_owned(),
            registered,
            error: error.map(str::to_owned),
        })
    };
    match scenario {
        "launcher" => {
            shell
                .launcher
                .show_status(known(true, "Ctrl+Alt+Space", true, None));
            shell.edit_param("launcher.enabled", "true", cx);
            shell.edit_param("launcher.shortcut", "Ctrl+Alt+Space", cx);
            shell.edit_param("launcher.width", "640", cx);
        }
        "launcher-off" => shell.launcher.show_status(known(false, "", false, None)),
        "launcher-empty" => {
            shell.launcher.show_status(known(true, "", false, None));
            shell.edit_param("launcher.enabled", "true", cx);
        }
        "launcher-listening" | "launcher-hint" | "launcher-unsupported" | "launcher-unchecked" => {
            shell.launcher.show_status(known(true, "", false, None));
            shell.edit_param("launcher.enabled", "true", cx);
            shell.toggle_shortcut_recording(window, cx);
            match scenario {
                "launcher-hint" => press_later(shell, "k", cx),
                "launcher-unsupported" => press_later(shell, "ctrl-,", cx),
                "launcher-unchecked" => press_later(shell, "ctrl-alt-k", cx),
                _ => {}
            }
        }
        "launcher-refused" => {
            shell.launcher.show_status(known(true, "", false, None));
            shell.edit_param("launcher.enabled", "true", cx);
            shell.launcher.show_listening(
                None,
                Some("Ctrl+Alt+K: Another program already uses this shortcut.".to_owned()),
            );
        }
        "launcher-set" => shell
            .launcher
            .show_status(known(true, "Ctrl+Alt+Space", true, None)),
        "launcher-error" => shell.launcher.show_status(known(
            true,
            "Ctrl+Alt+K",
            false,
            Some("Another program already uses this shortcut."),
        )),
        // `Presentation` changed, then given back what gloof ships: the window has no block of
        // a change, the value being the saved one again.
        "launcher-reset" => {
            shell.launcher.show_status(known(false, "", false, None));
            shell.edit_param("launcher.enabled", "true", cx);
            shell.edit_param("launcher.presentation", "fullscreen", cx);
            shell.reset_param("launcher.presentation", cx);
            cx.spawn(async move |shell, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1_500))
                    .await;
                shell
                    .update(cx, |shell, cx| {
                        shell.row_window_follow("rw-launcher-launcher.presentation".into());
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
        }
        // The selection of the Launcher at another alpha than the shipped one, saved: it
        // still follows the accent, so its window offers nothing to follow again.
        "launcher-selected" => {
            shell.launcher.show_status(known(false, "", false, None));
            shell.edit_param("launcher.enabled", "true", cx);
            const KEY: &str = "launcher.items.selected-background";
            crate::carve::look::demo::ship_theme(
                shell,
                &[],
                &[(
                    KEY,
                    "color-mix(in srgb, {palette.primary.500} 49%, transparent)",
                )],
            );
            cx.spawn(async move |shell, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1_500))
                    .await;
                shell
                    .update(cx, |shell, cx| {
                        shell.row_window_follow(crate::carve::row_window::real::look_row_id(KEY));
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
        }
        "launcher-edited" | "launcher-window" => {
            shell.launcher.show_status(known(false, "", false, None));
            shell.edit_param("launcher.enabled", "true", cx);
            shell.edit_param("launcher.shortcut", "Ctrl+Alt+Space", cx);
            shell.edit_param("launcher.width", "640", cx);
            // The window of `Width`, changed and not saved: after the page has settled.
            if scenario == "launcher-window" {
                cx.spawn(async move |shell, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1_500))
                        .await;
                    shell
                        .update(cx, |shell, cx| {
                            shell.row_window_follow("rw-launcher-launcher.width".into());
                            cx.notify();
                        })
                        .ok();
                })
                .detach();
            }
        }
        _ => {}
    }
}

/// Presses `keys` (`ctrl-alt-k`) on the window a moment later, outside the update that sets the
/// scenario up.
fn press_later(shell: &Shell, keys: &'static str, cx: &mut Context<Shell>) {
    let window = shell.window;
    cx.spawn(async move |_, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(400))
            .await;
        let _ = gpui::AppContext::update_window(cx, window, |_, window, cx| {
            if let Ok(stroke) = gpui::Keystroke::parse(keys) {
                window.dispatch_keystroke(stroke, cx);
            }
        });
    })
    .detach();
}

/// The blocks of the date-time defaults the scenarios write: the free text `UTC` is the fifth.
fn datetime_blocks() -> serde_json::Value {
    serde_json::json!([
        "hour_24",
        "separator_colon",
        "minute_2",
        "space",
        "literal:UTC"
    ])
}

/// The capture window is made the size of the folded column once it has taken its compact size: the
/// off-screen window is never moved onto a screen, so the fold itself is not played.
pub(crate) fn folded_for_capture(shell: &Shell, cx: &mut Context<Shell>) {
    let handle = shell.window;
    cx.spawn(async move |_, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1_600))
            .await;
        let Some(handle) = handle.downcast::<Shell>() else {
            return;
        };
        let Ok((hwnd, scale)) = handle.update(cx, |shell, window, _| {
            (shell.frame.hwnd(), window.scale_factor())
        }) else {
            return;
        };
        crate::frame::force_folded_rules(true);
        crate::frame::resize_client(hwnd, crate::frame::FOLDED_SIZE, scale);
    })
    .detach();
}

/// `LOOF_SETTINGS_GPUI_CARVE_OPTIONS_HEIGHT=<px>`: the capture window is made taller than Carve's
/// 560 px once it has taken its compact size, so that a whole face shows without scrolling (the
/// width stays 400 px).
pub(crate) fn tall_if_requested(shell: &Shell, cx: &mut Context<Shell>) {
    let Some(height) = std::env::var("LOOF_SETTINGS_GPUI_CARVE_OPTIONS_HEIGHT")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
    else {
        return;
    };
    let handle = shell.window;
    cx.spawn(async move |_, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1_600))
            .await;
        let Some(handle) = handle.downcast::<Shell>() else {
            return;
        };
        let Ok((hwnd, scale)) = handle.update(cx, |shell, window, _| {
            (shell.frame.hwnd(), window.scale_factor())
        }) else {
            return;
        };
        // `LOOF_SETTINGS_GPUI_CARVE_OPTIONS_WIDTH=<px>` narrows the column (its minimum is 480).
        let width = std::env::var("LOOF_SETTINGS_GPUI_CARVE_OPTIONS_WIDTH")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(crate::frame::COMPACT_SIZE.0);
        crate::frame::resize_client(hwnd, (width, height), scale);
    })
    .detach();
}
