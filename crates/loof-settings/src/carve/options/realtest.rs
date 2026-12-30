//! End-to-end test of Carve's Options against a **real core**
//! (`LOOF_SETTINGS_GPUI_CARVE_OPTIONS_REALTEST=<report.json>`), never active without the variable.
//! What the offline self-test ([`super::selftest`]) cannot check, because nothing leaves its
//! process. It replays the gestures of the face, then:
//!
//! 1. the recap lists every change; one is left out, the others are saved, the core restarts;
//! 2. the saved values are in the replacement core's snapshot and in `gloof.toml`, and the change
//!    left out is still a draft, nothing dropped;
//! 3. that change is saved in turn: the core accepts the reserved band of `All Status bars`;
//! 4. everything is undone, saved, and the configuration is exactly the starting one again;
//! 5. a Dock is removed and another one is put on its edge in the same draft: the edge is
//!    free at once, Save brings up a replacement core with the new Dock alone on it, then the
//!    original Dock comes back.
//!
//! The report is rewritten after each step. To be run in a dedicated profile, with a candidate core
//! of that same profile, never against the installed shell.

use std::time::{Duration, Instant};

use gpui::{App, AsyncApp, Context, Window, WindowHandle};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::datetime::BlockEdit;
use loof_settings_model::nav::{self, ObjectKind};
use loof_settings_model::objects::{self, EffectHere};
use loof_settings_model::options::{AddPlan, Target};
use loof_settings_model::recap::RecapId;
use serde_json::{Value, json};

use crate::app::Shell;
use crate::model::{Link, Restart};

const NEW_BAR: &str = "b475-harbor";
const FRESH_DOCK: &str = "b559-fresh";
const RESERVED: i64 = 30;

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_CARVE_OPTIONS_REALTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        let mut run = Run {
            handle,
            cx,
            path,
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

/// What the gestures touched, to find it again after the save and to undo it.
struct Touched {
    dock: String,
    thickness_before: Option<Value>,
    thickness_after: i64,
    module: Object,
    blocks_before: Option<Value>,
    reserved_before: Option<Value>,
    effect: Option<String>,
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
            "[carve-options-realtest] {} {name}: {detail}",
            if ok { "ok  " } else { "FAIL" }
        );
        self.steps
            .push(json!({ "name": name, "ok": ok, "detail": detail }));
        self.flush("running");
    }

    fn failed(&self) -> usize {
        self.steps
            .iter()
            .filter(|step| !step["ok"].as_bool().unwrap_or(false))
            .count()
    }

    fn flush(&self, state: &str) {
        let report = json!({
            "state": state,
            "failed": self.failed(),
            "steps": self.steps,
            "facts": self.facts,
        });
        let _ = std::fs::write(
            &self.path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    }

    fn finish(&mut self) -> ! {
        let failed = self.failed();
        self.flush(if failed == 0 { "passed" } else { "failed" });
        let _ = self.cx.update(|cx| cx.quit());
        std::process::exit(i32::from(failed != 0));
    }

    fn ready(shell: &Shell) -> bool {
        shell.conn.link == Link::Connected
            && !shell.settings.registry().params().is_empty()
            && shell.settings.config().revision().is_some()
            && shell.settings.effects().revision().is_some()
    }

    /// `Save` in the recap as it stands, then the reconnection to the replacement core when the
    /// save restarts it. The answer tells whether the save went through and the core is back.
    async fn save_recap(&mut self, restarts: bool) -> bool {
        let pid = self.with(|shell, _, cx| {
            shell.save_recap(cx);
            shell.conn.core_pid
        });
        let done = self
            .wait(Duration::from_secs(150), |shell| {
                shell.conn.link == Link::Connected
                    && shell.conn.restart == Restart::Idle
                    && !shell.saving
                    && !shell.changes_open
                    && (!restarts || (shell.conn.core_pid.is_some() && shell.conn.core_pid != pid))
                    && Self::ready(shell)
            })
            .await;
        // The snapshot follows the connection: let it be adopted.
        self.sleep(Duration::from_secs(2)).await;
        done
    }

    fn toml(&mut self) -> String {
        loof_profile::Profile::current()
            .ok()
            .and_then(|profile| profile.config_file())
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default()
    }

    async fn execute(&mut self) {
        let ready = self.wait(Duration::from_secs(60), Self::ready).await;
        self.check("connected, snapshot adopted", ready, "");
        if !ready {
            self.finish();
        }
        let (initial, initial_effects) = self.with(|shell, _, _| {
            (
                shell.settings.config().baseline().clone(),
                shell.settings.effects().baseline().clone(),
            )
        });
        self.facts["initial_config"] = initial.clone();
        let Some(touched) = self.gestures() else {
            self.finish();
        };
        self.partial_save(&touched).await;
        self.save_left_out().await;
        self.undo(&touched).await;
        let (config, effects, clean) = self.with(|shell, _, _| {
            (
                shell.settings.config().baseline().clone(),
                shell.settings.effects().baseline().clone(),
                !shell.settings.has_pending_changes(),
            )
        });
        let differences: Vec<String> = loof_settings_model::config_diff::diff(&initial, &config)
            .into_iter()
            .map(|change| change.path)
            .collect();
        self.check(
            "after the last Save the configuration and the Effects are exactly the initial ones",
            config == initial && effects == initial_effects && clean,
            format!("differences {differences:?}, clean {clean}"),
        );
        let toml = self.toml();
        self.check(
            "gloof.toml no longer holds what was added",
            !toml.contains(NEW_BAR) && !toml.contains("literal:UTC"),
            format!("{} bytes", toml.len()),
        );
        self.replace_on_the_same_edge().await;
        self.finish();
    }

    /// 5. A Dock removed and another put on its edge before any Save.
    async fn replace_on_the_same_edge(&mut self) {
        let found = self.with(|shell, _, _| {
            let baseline = shell.settings.config().baseline().clone();
            let dock = baseline["surface"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .find(|(_, surface)| surface["type"] == "dock")
                .map(|(index, surface)| (index, surface.clone()));
            dock.map(|dock| (baseline, dock))
        });
        let Some((before, (index, original))) = found else {
            self.check("a Dock to replace", false, "no Dock in the configuration");
            return;
        };
        let name = original["name"].as_str().unwrap_or_default().to_owned();
        let edge = original
            .get("edge")
            .and_then(Value::as_str)
            .unwrap_or("bottom")
            .to_owned();
        let on_edge = |place: &loof_settings_model::options::EdgePlace| {
            format!("{:?}", place.edge).eq_ignore_ascii_case(&edge)
        };
        let (deleted, freed) = self.with(|shell, _, cx| {
            let deleted =
                shell
                    .settings
                    .delete_instance(ObjectKind::Dock, &name, &shell.objects.info);
            shell.changed(cx);
            let places = shell
                .settings
                .edge_places(ObjectKind::Dock, &shell.objects.info);
            let freed = places.iter().any(|place| on_edge(place) && place.is_free())
                && !places.iter().any(|place| place.taken_by.contains(&name));
            (deleted, freed)
        });
        self.check(
            "a removed Dock frees its edge before any Save",
            deleted && freed,
            format!("{name} on {edge}: deleted {deleted}, freed {freed}"),
        );
        let taken = self.with(|shell, _, cx| {
            let mut fresh = original.clone();
            fresh["name"] = json!(FRESH_DOCK);
            shell.settings.config_mut().edit(|config| {
                if let Some(surfaces) = config["surface"].as_array_mut() {
                    surfaces.insert(index.min(surfaces.len()), fresh);
                }
            });
            shell.changed(cx);
            shell
                .settings
                .edge_places(ObjectKind::Dock, &shell.objects.info)
                .iter()
                .any(|place| on_edge(place) && place.taken_by == [FRESH_DOCK.to_owned()])
        });
        self.check(
            "a new Dock takes that edge in the same draft, alone",
            taken,
            format!("{FRESH_DOCK} on {edge}"),
        );
        self.with(|shell, _, cx| shell.open_recap(cx));
        let saved = self.save_recap(true).await;
        let (fresh_saved, old_saved) = self.with(|shell, _, _| {
            let baseline = shell.settings.config().baseline();
            (
                objects::find_instance(baseline, ObjectKind::Dock, FRESH_DOCK).is_some(),
                objects::find_instance(baseline, ObjectKind::Dock, &name).is_some(),
            )
        });
        let toml = self.toml();
        self.check(
            "Save brings up a core with the new Dock alone on the edge",
            saved && fresh_saved && !old_saved && toml.contains(FRESH_DOCK),
            format!(
                "saved {saved}, {FRESH_DOCK} {fresh_saved}, {name} {old_saved}, toml {}",
                toml.contains(FRESH_DOCK)
            ),
        );
        // The original Dock back, in its place.
        self.with(|shell, _, cx| {
            shell.settings.config_mut().edit(|config| {
                if let Some(surfaces) = config["surface"].as_array_mut() {
                    surfaces.retain(|surface| surface["name"] != FRESH_DOCK);
                    surfaces.insert(index.min(surfaces.len()), original.clone());
                }
            });
            shell.changed(cx);
            shell.open_recap(cx);
        });
        let restored = self.save_recap(true).await;
        let after = self.with(|shell, _, _| shell.settings.config().baseline().clone());
        let differences: Vec<String> = loof_settings_model::config_diff::diff(&before, &after)
            .into_iter()
            .map(|change| change.path)
            .collect();
        self.check(
            "the original Dock is back and the configuration is the one before",
            restored && after == before,
            format!("saved {restored}, differences {differences:?}"),
        );
    }

    /// The gestures of the face, all in the draft: a row of the Dock under `Only this Dock`, a
    /// module through `Add`, the date blocks of `Every Date & time`, a new Status bar renamed, the
    /// reserved band of `All Status bars`, an Effect off for this Dock.
    fn gestures(&mut self) -> Option<Touched> {
        let dock = self.with(|shell, _, _| {
            nav::object_instances(shell.settings.config().draft(), ObjectKind::Dock)
                .into_iter()
                .next()
        });
        self.check(
            "the configuration has a Dock",
            dock.is_some(),
            format!("{dock:?}"),
        );
        let dock = dock?;
        let here = Target::Instance(ObjectKind::Dock, dock.clone());
        let (thickness_before, thickness_after) = self.with(|shell, _, _| {
            let field = shell.obj_field_for(&here, "thickness");
            let effective = field
                .as_ref()
                .and_then(|field| field.effective().and_then(Value::as_i64))
                .unwrap_or(110);
            (field.and_then(|field| field.explicit), effective + 7)
        });
        self.with(|shell, window, cx| {
            let object = Object::instance(ObjectKind::Dock, dock.clone());
            shell.carve_select(object.clone(), cx);
            let _ = super::render(shell, &Selection::new(object), window, cx);
            shell.obj_write_field(&here, "thickness", Some(json!(thickness_after)), cx);
        });

        let module = self.with(|shell, _, cx| {
            let selection = Selection::new(Object::instance(ObjectKind::Dock, dock.clone()));
            let AddPlan::Modules(plan) = shell.settings.add_plan(&selection, &shell.objects.info)
            else {
                return None;
            };
            plan.entries
                .iter()
                .any(|entry| entry.module_type == "datetime")
                .then(|| {
                    shell.opt_add_module(&plan, "datetime", cx);
                    shell.carve_selection().object().clone()
                })
        });
        let module = module.filter(|object| matches!(object, Object::Module { .. }));
        self.check(
            "Add puts a Date & time module in the Dock and selects it",
            module.is_some(),
            format!("{module:?}"),
        );
        let module = module?;

        let defaults = Target::ModuleDefaults("datetime".to_owned());
        let blocks_before = self.with(|shell, _, cx| {
            let before = shell
                .obj_field_for(&defaults, "blocks")
                .and_then(|field| field.explicit);
            shell.obj_datetime_edit(
                &defaults,
                "blocks",
                &BlockEdit::AddText("UTC".to_owned()),
                cx,
            );
            before
        });

        let bar = self.with(|shell, _, cx| {
            let choices = shell.settings.add_objects_plan(None, &shell.objects.info);
            let (monitor, edge) = choices
                .choice(ObjectKind::StatusBar)?
                .screens
                .iter()
                .find_map(|screen| {
                    let edge = screen.edges.first()?.edge;
                    Some((screen.target.clone(), edge))
                })?;
            shell.opt_add_object(&choices, ObjectKind::StatusBar, &monitor, edge, cx);
            let Object::Instance { name, .. } = shell.carve_selection().object().clone() else {
                return None;
            };
            shell.opt_start_rename(ObjectKind::StatusBar, name.clone(), cx);
            shell.opt_apply_rename(ObjectKind::StatusBar, &name, NEW_BAR, cx);
            Some(shell.carve_selection().object().clone())
        });
        self.check(
            "Add › Object puts a new Status bar on an edge, Rename follows it",
            bar == Some(Object::instance(ObjectKind::StatusBar, NEW_BAR)),
            format!("{bar:?}"),
        );

        let all_bars = Target::TypeDefaults(ObjectKind::StatusBar);
        let (offered, reserved_before) = self.with(|shell, _, cx| {
            let field = shell.obj_field_for(&all_bars, "reserved");
            let offered = field.is_some();
            let before = field.and_then(|field| field.explicit);
            shell.obj_write_field(&all_bars, "reserved", Some(json!(RESERVED)), cx);
            (offered, before)
        });
        self.check("All Status bars offers the reserved band", offered, "");

        let effect = self.with(|shell, _, cx| {
            // As the page reads it: the Theme's view of an Effect it carries.
            let id = objects::instance_effects(
                &shell.settings.effects_view(false),
                &shell.settings.effects_view(true),
                ObjectKind::Dock,
                &dock,
            )
            .into_iter()
            .next()
            .map(|effect| effect.id)?;
            shell.look_set_effect_here(ObjectKind::Dock, &dock, &id, false, cx);
            Some(id)
        });
        self.check(
            "an Effect is turned off for this Dock, or none applies to it",
            true,
            format!("{effect:?}"),
        );
        Some(Touched {
            dock,
            thickness_before,
            thickness_after,
            module,
            blocks_before,
            reserved_before,
            effect,
        })
    }

    /// 1 and 2. The recap, one change left out, Save and restart, what is persisted.
    async fn partial_save(&mut self, touched: &Touched) {
        let (count, restart, reserved, plumbing, ids) = self.with(|shell, _, cx| {
            shell.open_recap(cx);
            let recap = shell.settings.recap();
            let ids: Vec<String> = recap
                .items
                .iter()
                .map(|item| format!("{:?}: {}", item.id, item.sentence))
                .collect();
            let reserved = recap
                .items
                .iter()
                .find(|item| matches!(&item.id, RecapId::Config(path) if path.contains("reserved")))
                .map(|item| item.id.clone());
            let plumbing = recap
                .items
                .iter()
                .any(|item| item.group.contains(".toml") || item.sentence.contains(".toml"));
            if let Some(id) = &reserved {
                shell.recap_toggle(id, false, cx);
            }
            (recap.items.len(), recap.restart, reserved, plumbing, ids)
        });
        self.facts["recap"] = json!(ids);
        self.check(
            "the recap lists the changes, says the restart, and hides the storage",
            count >= 5 && restart && !plumbing,
            format!("{count} changes, restart {restart}"),
        );
        self.check(
            "the reserved band is one change of the recap, and can be left out",
            reserved.is_some(),
            format!("{reserved:?}"),
        );

        let saved = self.save_recap(true).await;
        self.check("Save restarts the core, which comes back", saved, "");
        if !saved {
            self.finish();
        }

        let here = Target::Instance(ObjectKind::Dock, touched.dock.clone());
        let all_bars = Target::TypeDefaults(ObjectKind::StatusBar);
        let (thickness, bar, module, effect, reserved_saved, reserved_draft, banner) =
            self.with(|shell, _, _| {
                let baseline = shell.settings.config().baseline();
                let (effects_now, effects_saved) = (
                    shell.settings.effects_view(false),
                    shell.settings.effects_view(true),
                );
                (
                    shell.settings.saved_option(&here, "thickness"),
                    objects::find_instance(baseline, ObjectKind::StatusBar, NEW_BAR).is_some(),
                    objects::occurrences(
                        baseline,
                        ObjectKind::Dock,
                        &touched.dock,
                        module_zone(&touched.module),
                    )
                    .iter()
                    .any(|occurrence| occurrence.module_type == "datetime"),
                    touched.effect.as_ref().and_then(|id| {
                        objects::instance_effects(
                            &effects_now,
                            &effects_saved,
                            ObjectKind::Dock,
                            &touched.dock,
                        )
                        .into_iter()
                        .find(|effect| &effect.id == id)
                        .map(|effect| effect.state)
                    }),
                    shell.settings.saved_option(&all_bars, "reserved"),
                    shell
                        .obj_field_for(&all_bars, "reserved")
                        .and_then(|field| field.explicit),
                    shell.banner.clone(),
                )
            });
        self.check(
            "the replacement core holds the thickness, the new Status bar and the module",
            number(&thickness) == Some(touched.thickness_after) && bar && module,
            format!("thickness {thickness:?}, bar {bar}, module {module}"),
        );
        if touched.effect.is_some() {
            self.check(
                "the Effect stays off for this Dock after the restart",
                effect == Some(EffectHere::OffHere),
                format!("{effect:?}"),
            );
        }
        self.check(
            "the change left out is not saved",
            number(&reserved_saved) != Some(RESERVED),
            format!("{reserved_saved:?}"),
        );
        self.check(
            "the change left out is still a draft after the restart",
            number(&reserved_draft) == Some(RESERVED),
            format!("{reserved_draft:?}, banner {banner:?}"),
        );

        let toml = self.toml();
        let has_thickness = toml.lines().any(|line| {
            let line = line.trim();
            line.starts_with("thickness")
                && line.split('=').nth(1).is_some_and(|value| {
                    value.trim().trim_end_matches(".0") == touched.thickness_after.to_string()
                })
        });
        self.check(
            "gloof.toml holds the thickness, the Status bar, the module and the date blocks",
            has_thickness
                && toml.contains(NEW_BAR)
                && toml.contains("datetime")
                && toml.contains("literal:UTC"),
            format!("thickness {has_thickness}, {} bytes", toml.len()),
        );
    }

    /// 3. The change left out, saved on its own: the core accepts it.
    async fn save_left_out(&mut self) {
        let pending = self.with(|shell, _, cx| {
            shell.open_recap(cx);
            shell.changes_open
        });
        if !pending {
            self.check(
                "the change left out can be saved in turn",
                false,
                "no draft",
            );
            return;
        }
        let saved = self.save_recap(true).await;
        let all_bars = Target::TypeDefaults(ObjectKind::StatusBar);
        let (value, banner) = self.with(|shell, _, _| {
            (
                shell.settings.saved_option(&all_bars, "reserved"),
                shell.banner.clone(),
            )
        });
        self.check(
            "the core accepts a reserved band for All Status bars",
            saved && number(&value) == Some(RESERVED) && banner.is_none(),
            format!("saved {saved}, {value:?}, banner {banner:?}"),
        );
    }

    /// 4. Everything back as it was, through the same gestures, and saved.
    async fn undo(&mut self, touched: &Touched) {
        let here = Target::Instance(ObjectKind::Dock, touched.dock.clone());
        let defaults = Target::ModuleDefaults("datetime".to_owned());
        let all_bars = Target::TypeDefaults(ObjectKind::StatusBar);
        self.with(|shell, _, cx| {
            let bar = Object::instance(ObjectKind::StatusBar, NEW_BAR);
            shell.opt_remove(bar.clone(), cx);
            shell.opt_remove(bar, cx);
            shell.opt_remove(touched.module.clone(), cx);
            shell.opt_remove(touched.module.clone(), cx);
            shell.obj_write_field(&here, "thickness", touched.thickness_before.clone(), cx);
            shell.obj_write_field(&defaults, "blocks", touched.blocks_before.clone(), cx);
            shell.obj_write_field(&all_bars, "reserved", touched.reserved_before.clone(), cx);
            if let Some(id) = &touched.effect {
                shell.look_set_effect_here(ObjectKind::Dock, &touched.dock, id, true, cx);
            }
            shell.open_recap(cx);
        });
        let saved = self.save_recap(true).await;
        self.check("the undoing is saved, the core comes back", saved, "");
    }
}

/// A number as the core's snapshot gives it, integer or not.
fn number(value: &Option<Value>) -> Option<i64> {
    value.as_ref()?.as_f64().map(|number| number as i64)
}

fn module_zone(object: &Object) -> objects::Zone {
    match object {
        Object::Module { zone, .. } => *zone,
        _ => objects::Zone::Center,
    }
}
