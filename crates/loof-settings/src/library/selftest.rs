//! End-to-end test of the Library against a **real core** (`LOOF_SETTINGS_GPUI_LIBRARY_SELFTEST=
//! <report.json>`, with `LOOF_SETTINGS_GPUI_LIBRARY_DIR=<folder>` for the test files), never
//! active without these variables. It replays, through the same gestures as the page's buttons, what
//! a user does in the Library, and checks after each immediate action that **the drafts in
//! progress have not moved**:
//!
//! 1. a configuration draft and a Theme draft (on a copy of the active Theme) are in progress;
//! 2. Themes: duplicate, export (file written to disk), reimport, delete by the double gesture
//!    (arming, expiry at 2.4 s, confirmation), refusal to delete the active one or the modified
//!    document, import of a `.gloof-theme` from the repository, restoration of the original preset;
//! 3. Effects: import of an archive (`settings.effect.inspect` then `settings.save`), deletion;
//! 4. Modules: import of an archive **without restarting the core**, usage that blocks the
//!    deletion, deletion;
//! 5. Customize opens Appearance at the right document; the Setups tab lists the Setups gloof ships
//!    (built into the core), each readable by `settings.setup.inspect`, and Try on then Go back
//!    leaves the drafts as they were.
//!
//! The imported files are files of the repository (`mods/`) or copies generated in the `target`
//! folder, never the user's files. To be run in a dedicated profile
//! with a candidate core of that profile, never against the installed shell.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, AsyncApp, Context, Window, WindowHandle};
use loof_settings_model::carve::Object;
use loof_settings_model::catalog::{self, Availability, Destination, Primary, Query};
use loof_settings_model::cost::{Cost, Entry};
use loof_settings_model::route::{Element, LibraryTab};
use serde_json::{Value, json};

use super::Notice;
use super::actions::ExportTarget;
use crate::app::Shell;
use crate::model::{Link, Restart};

const HEIGHT: &str = "dock.defaults.thickness";
const THEME_COLOR: &str = "palette.primary.500";

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(report_path) = std::env::var("LOOF_SETTINGS_GPUI_LIBRARY_SELFTEST") else {
        return;
    };
    let directory = std::env::var("LOOF_SETTINGS_GPUI_LIBRARY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    cx.spawn(async move |cx| {
        let mut run = Run {
            handle,
            cx,
            path: report_path,
            directory,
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
    directory: PathBuf,
    steps: Vec<Value>,
    facts: Value,
}

type Pending = Vec<(Entry, Cost, usize)>;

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
            "[library-selftest] {} {name}: {detail}",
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

    /// Plays a page gesture, then waits for the immediate action it started to finish.
    /// Returns the message the page shows.
    async fn act(&mut self, f: impl FnOnce(&mut Shell, &mut Context<Shell>)) -> Option<Notice> {
        self.with(|shell, _, cx| {
            shell.library.notice = None;
            f(shell, cx);
        });
        self.wait(Duration::from_secs(90), |shell| !shell.library.is_busy())
            .await;
        self.with(|shell, _, _| shell.library.notice.clone())
    }

    fn pending(shell: &Shell) -> Pending {
        shell
            .settings
            .pending_changes()
            .into_iter()
            .map(|change| (change.entry, change.cost, change.count))
            .collect()
    }

    fn theme_ids(shell: &Shell) -> Vec<String> {
        shell
            .settings
            .library()
            .map(|library| {
                library
                    .themes
                    .iter()
                    .map(|theme| theme.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn effect_ids(shell: &Shell) -> Vec<String> {
        shell
            .settings
            .effects()
            .baseline()
            .effects
            .iter()
            .filter_map(|effect| effect["id"].as_str().map(str::to_owned))
            .collect()
    }

    fn selected(shell: &Shell) -> Option<String> {
        match shell.settings.router().current().element() {
            Element::Library { item, .. } => item.clone(),
            _ => None,
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.directory.join(name)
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

    fn immediate(notice: &Option<Notice>) -> bool {
        notice.as_ref().is_some_and(|notice| {
            notice.text.contains("Applied immediately")
                || notice.text.contains("Nothing changed in Settings")
        })
    }

    fn text(notice: &Option<Notice>) -> String {
        notice
            .as_ref()
            .map(|notice| notice.text.to_string())
            .unwrap_or_else(|| "(no message)".to_owned())
    }

    async fn execute(&mut self) {
        // 1. The core is joined, the snapshot adopted, the Library available.
        let ready = self
            .wait(Duration::from_secs(45), |shell| {
                shell.conn.link == Link::Connected
                    && !shell.settings.registry().params().is_empty()
                    && shell.settings.library().is_some()
            })
            .await;
        let (pid0, themes0, effects0, modules0) = self.with(|shell, _, _| {
            (
                shell.conn.core_pid,
                catalog::count(&shell.settings, LibraryTab::Themes),
                catalog::count(&shell.settings, LibraryTab::Effects),
                catalog::count(&shell.settings, LibraryTab::Modules),
            )
        });
        self.check(
            "connected, Library available",
            ready && themes0 > 0,
            format!("core pid {pid0:?}: {themes0} Themes, {effects0} Effects, {modules0} Modules"),
        );
        if !ready {
            return self.finish().await;
        }
        self.facts["core_pid"] = json!(pid0);
        self.facts["initial_counts"] =
            json!({ "themes": themes0, "effects": effects0, "modules": modules0 });
        let initial_theme_ids = self.with(|shell, _, _| Self::theme_ids(shell));
        let initial_effects = self.with(|shell, _, _| Self::effect_ids(shell));

        // 2. The tabs build from the real state: cards and sheets, and the Setups gloof ships.
        let (cards, sheets_ok, setups) = self.with(|shell, _, cx| {
            shell.library_open_tab(LibraryTab::Themes, cx);
            let mut cards = Vec::new();
            let mut sheets_ok = true;
            for tab in [
                LibraryTab::Themes,
                LibraryTab::Layers,
                LibraryTab::Effects,
                LibraryTab::Modules,
            ] {
                let list = catalog::groups(&shell.settings, tab, &Query::default());
                let all: Vec<_> = list.iter().flat_map(|group| group.cards.iter()).collect();
                sheets_ok &= all
                    .iter()
                    .all(|card| catalog::sheet(&shell.settings, tab, &card.id).is_some());
                cards.push((tab.label(), all.len()));
            }
            let setups = catalog::availability(&shell.settings, LibraryTab::Setups)
                == Availability::Ready
                && shell
                    .settings
                    .setups()
                    .entries()
                    .iter()
                    .filter(|entry| entry.bundled)
                    .count()
                    >= 2;
            (cards, sheets_ok, setups)
        });
        self.check(
            "cards and sheets exist for every installed package; the Setups tab lists the ones gloof ships",
            sheets_ok && setups && cards.iter().all(|(_, count)| *count > 0),
            format!("{cards:?}"),
        );

        // 2a. Try on a Setup that gloof ships, then Go back: the drafts are what they were. The
        // core reads the Setup (`settings.setup.inspect`), the model writes drafts, nothing is saved.
        let first_setup = self.with(|shell, _, _| {
            shell
                .settings
                .setups()
                .entries()
                .iter()
                .find(|entry| entry.bundled)
                .map(|entry| entry.id.clone())
        });
        if let Some(id) = first_setup {
            let pending_before = self.with(|shell, _, _| shell.settings.pending_changes().len());
            self.with(|shell, _, cx| shell.library_try_on(&id, cx));
            let trying = self
                .wait(Duration::from_secs(10), |shell| {
                    shell.settings.trying_on().is_some()
                })
                .await;
            self.check(
                "Try on a Setup that gloof ships: the core reads it and the desktop shows it as drafts",
                trying,
                id.clone(),
            );
            self.with(|shell, _, cx| shell.library_go_back(cx));
            let pending_after = self.with(|shell, _, _| shell.settings.pending_changes().len());
            let over = self.with(|shell, _, _| shell.settings.trying_on().is_none());
            self.check(
                "Go back takes off what the Try on wrote and leaves the drafts already in progress",
                pending_after == pending_before && over,
                format!("{pending_before} -> {pending_after}"),
            );
        }

        // 2b. The shipped layers are installed on this profile, listed in the
        // Library, offered for adding to the layers bar, and the composition draft accepts them
        // without saving anything. Capture made by the application itself.
        let wanted = ["compact-dock", "frosted-dock", "wide-dock"];
        let (listed, addable, detail) = self.with(|shell, _, _| {
            let library = shell.settings.library();
            let entries: Vec<_> = wanted
                .iter()
                .map(|id| library.and_then(|library| library.theme(id)))
                .collect();
            let listed = entries.iter().all(|entry| {
                entry.is_some_and(|entry| {
                    entry.is_layer()
                        && entry.author.as_deref() == Some("gloof")
                        && entry
                            .description
                            .as_deref()
                            .is_some_and(|text| !text.is_empty())
                        && entry
                            .provenance
                            .as_ref()
                            .is_some_and(|p| p.source == "bundled")
                        && entry.original.is_some()
                })
            });
            let view = shell.settings.composition_view();
            let addable = wanted
                .iter()
                .all(|id| view.addable_layers.iter().any(|card| card.id == *id));
            let names: Vec<String> = entries
                .iter()
                .flatten()
                .map(|entry| {
                    format!(
                        "{} v{} by {}",
                        entry.name,
                        entry.version.clone().unwrap_or_default(),
                        entry.author.clone().unwrap_or_default()
                    )
                })
                .collect();
            (listed, addable, names.join("; "))
        });
        let activated = self.with(|shell, _, _| {
            wanted
                .iter()
                .all(|id| shell.settings.composition_add_layer(id))
                && wanted
                    .iter()
                    .all(|id| shell.settings.composition().layer_enabled(id))
        });
        self.check(
            "bundled layers: installed on a fresh profile, listed with their metadata, addable to the layer bar and enabled in the draft",
            listed && addable && activated,
            format!("listed {listed}, addable {addable}, enabled {activated}: {detail}"),
        );
        if let Ok(captures) = std::env::var("LOOF_SETTINGS_GPUI_LIBRARY_CAPTURES") {
            let dir = PathBuf::from(captures);
            let _ = std::fs::create_dir_all(&dir);
            self.sleep(Duration::from_millis(800)).await;
            let library_png = dir.join("library-bundled-layers.png");
            let outcome = crate::capture::capture_to(self.handle, self.cx, &library_png).await;
            self.check(
                "bundled layers: in-process capture of the Library",
                outcome.is_ok(),
                outcome
                    .err()
                    .map_or_else(|| library_png.display().to_string(), |e| e.to_string()),
            );
        }
        // The composition draft must not spill over onto the next test.
        self.with(|shell, _, cx| {
            shell.discard_all(cx);
            shell.library_open_tab(LibraryTab::Themes, cx);
        });

        // 3. Two drafts in progress: the configuration (↻), then a Theme (◐) on a copy.
        let height0 =
            self.with(|shell, _, _| shell.settings.param_value(HEIGHT).unwrap_or_default());
        let edited = height0
            .parse::<f64>()
            .map_or(61., |value| value + 1.)
            .to_string();
        self.with(|shell, _, cx| shell.edit_param(HEIGHT, &edited, cx));
        let (active, active_name) = self.with(|shell, _, _| {
            let library = shell.settings.library();
            let active = library
                .and_then(|library| library.active_theme.clone())
                .unwrap_or_default();
            let name = library
                .and_then(|library| library.theme(&active))
                .map(|theme| theme.name.clone())
                .unwrap_or_default();
            (active, name)
        });
        let source = active.clone();
        let notice = self
            .act(move |shell, cx| shell.library_duplicate(&source, cx))
            .await;
        let (duplicate, count1, selected, name) = self.with(|shell, _, _| {
            let ids = Self::theme_ids(shell);
            let new = ids
                .iter()
                .find(|id| !initial_theme_ids.contains(id))
                .cloned();
            let name = new
                .as_deref()
                .and_then(|id| shell.settings.library()?.theme(id))
                .map(|theme| theme.name.clone());
            (new, ids.len(), Self::selected(shell), name)
        });
        let duplicate = duplicate.unwrap_or_default();
        self.check(
            "Duplicate: the copy is installed and selected, the confirmation says it is immediate",
            // `theme_ids` lists the layers too; the Themes tab counts the bases only.
            count1 == initial_theme_ids.len() + 1
                && selected.as_deref() == Some(duplicate.as_str())
                && name.as_deref() == Some(format!("{active_name} copy").as_str())
                && Self::immediate(&notice),
            format!(
                "{duplicate} ({name:?}), {} -> {count1} Themes, selected {selected:?}: {}",
                initial_theme_ids.len(),
                Self::text(&notice)
            ),
        );
        // The copy opens in the editor (an editable document) with a modified value.
        let color = self.with(|shell, _, _| {
            if shell
                .settings
                .param_value(THEME_COLOR)
                .is_ok_and(|value| value.eq_ignore_ascii_case("#336699"))
            {
                "#993366"
            } else {
                "#336699"
            }
        });
        let dup = duplicate.clone();
        let opened = self.with(move |shell, _, cx| {
            let result = shell.settings.open_document(&dup);
            shell.edit_param(THEME_COLOR, color, cx);
            result.is_ok()
        });
        let (pending1, theme_values1, doc1) = self.with(|shell, _, _| {
            (
                Self::pending(shell),
                shell.settings.theme().values().clone(),
                shell.settings.theme().document_id().map(str::to_owned),
            )
        });
        self.check(
            "drafts in progress: configuration (restart) and Theme (live)",
            opened
                && pending1.contains(&(Entry::Docks, Cost::Restart, 1))
                && pending1
                    .iter()
                    .any(|(entry, cost, _)| *entry == Entry::Theme && *cost == Cost::Live)
                && doc1.as_deref() == Some(duplicate.as_str()),
            format!("{pending1:?}"),
        );

        // 4. Export: the file is written, nothing else changes.
        let exported = self.file("exported-theme.gloof-theme");
        let _ = std::fs::remove_file(&exported);
        let (target, dup) = (exported.clone(), duplicate.clone());
        let notice = self
            .act(move |shell, cx| {
                shell.library_export(LibraryTab::Themes, &dup, ExportTarget::Path(target), cx)
            })
            .await;
        let written = std::fs::read_to_string(&exported).unwrap_or_default();
        let (pending, doc, values) = self.with(|shell, _, _| {
            (
                Self::pending(shell),
                shell.settings.theme().document_id().map(str::to_owned),
                shell.settings.theme().values().clone(),
            )
        });
        self.check(
            "Export: the file is on disk, drafts untouched",
            !written.is_empty()
                && written.contains(&active_name)
                && Self::text(&notice).starts_with("Exported")
                && pending == pending1
                && doc == doc1
                && values == theme_values1,
            format!(
                "{} bytes in {}; {}",
                written.len(),
                exported.display(),
                Self::text(&notice)
            ),
        );

        // 5. Reimport this file: a new Theme, selected, never enabled.
        let known = self.with(|shell, _, _| Self::theme_ids(shell));
        let path = exported.clone();
        let notice = self
            .act(move |shell, cx| shell.library_import_path(LibraryTab::Themes, &path, cx))
            .await;
        let (imported, count2, selected, active_after, pending, doc) = self.with(|shell, _, _| {
            let ids = Self::theme_ids(shell);
            (
                ids.iter().find(|id| !known.contains(id)).cloned(),
                ids.len(),
                Self::selected(shell),
                shell
                    .settings
                    .library()
                    .and_then(|library| library.active_theme.clone()),
                Self::pending(shell),
                shell.settings.theme().document_id().map(str::to_owned),
            )
        });
        let imported = imported.unwrap_or_default();
        self.check(
            "Import (round trip): a new Theme is installed and selected, not activated, drafts untouched",
            !imported.is_empty()
                && count2 == count1 + 1
                && selected.as_deref() == Some(imported.as_str())
                && active_after.as_deref() == Some(active.as_str())
                && pending == pending1
                && doc == doc1
                && Self::immediate(&notice),
            format!("{imported}, selected {selected:?}: {}", Self::text(&notice)),
        );

        // 6. The refusals: the active one and the modified document are not deleted, with no call
        //    to the core.
        let ids_before = self.with(|shell, _, _| Self::theme_ids(shell));
        let on_active = active.clone();
        let notice_active = self
            .act(move |shell, cx| {
                // Two presses: the first arms, the second hits the model's refusal.
                shell.library_delete(LibraryTab::Themes, &on_active, cx);
                shell.library_delete(LibraryTab::Themes, &on_active, cx);
            })
            .await;
        let dup = duplicate.clone();
        let notice_edited = self
            .act(move |shell, cx| {
                shell.library_delete(LibraryTab::Themes, &dup, cx);
                shell.library_delete(LibraryTab::Themes, &dup, cx);
            })
            .await;
        let ids_after = self.with(|shell, _, _| Self::theme_ids(shell));
        self.check(
            "Delete is refused for the active Theme and for the Theme being edited (no call)",
            ids_before == ids_after
                // The active one of a fresh profile is the fallback Theme: its deletion is refused
                // with the sentence of the fallback; any other active Theme
                // says it is active.
                && notice_active.as_ref().is_some_and(|notice| {
                    notice.text.contains("fallback Theme")
                        || notice.text.contains("is active")
                        || notice.text.contains("not available")
                })
                && notice_edited
                    .as_ref()
                    .is_some_and(|notice| notice.text.contains("unsaved")),
            format!(
                "{} | {}",
                Self::text(&notice_active),
                Self::text(&notice_edited)
            ),
        );

        // 7. The double gesture: one press arms (nothing is deleted), the arming expires at 2.4 s,
        //    then two presses delete.
        let id = imported.clone();
        self.with(move |shell, _, cx| shell.library_delete(LibraryTab::Themes, &id, cx));
        let probe = imported.clone();
        let (armed, there) = self.with(move |shell, _, _| {
            (
                shell.library.is_armed(LibraryTab::Themes, &probe),
                shell
                    .settings
                    .library()
                    .is_some_and(|library| library.theme(&probe).is_some()),
            )
        });
        self.sleep(Duration::from_millis(3_000)).await;
        let probe = imported.clone();
        let (expired, there_after) = self.with(move |shell, _, _| {
            (
                !shell.library.is_armed(LibraryTab::Themes, &probe),
                shell
                    .settings
                    .library()
                    .is_some_and(|library| library.theme(&probe).is_some()),
            )
        });
        self.check(
            "double gesture: the first press only arms, the arming expires after 2.4 s, nothing is deleted",
            armed && there && expired && there_after,
            format!("armed {armed}, expired {expired}"),
        );
        let id = imported.clone();
        self.with(move |shell, _, cx| shell.library_delete(LibraryTab::Themes, &id, cx));
        let id = imported.clone();
        let notice = self
            .act(move |shell, cx| shell.library_delete(LibraryTab::Themes, &id, cx))
            .await;
        let probe = imported.clone();
        let (gone, selected, count3, pending, doc) = self.with(move |shell, _, _| {
            (
                shell
                    .settings
                    .library()
                    .is_some_and(|library| library.theme(&probe).is_none()),
                Self::selected(shell),
                Self::theme_ids(shell).len(),
                Self::pending(shell),
                shell.settings.theme().document_id().map(str::to_owned),
            )
        });
        self.check(
            "double gesture: the second press deletes; the sheet closes; drafts untouched",
            gone && selected.is_none()
                && count3 == count1
                && pending == pending1
                && doc == doc1
                && Self::immediate(&notice),
            format!("selected {selected:?}: {}", Self::text(&notice)),
        );

        // 8. A `.gloof-theme` from the repository (copy in the target): imported, then deleted.
        let repo_theme = self.file("separator-appearance.gloof-theme");
        if repo_theme.exists() {
            let known = self.with(|shell, _, _| Self::theme_ids(shell));
            let path = repo_theme.clone();
            let notice = self
                .act(move |shell, cx| shell.library_import_path(LibraryTab::Themes, &path, cx))
                .await;
            let fresh = self.with(move |shell, _, _| {
                Self::theme_ids(shell)
                    .into_iter()
                    .find(|id| !known.contains(id))
            });
            self.check(
                "Import of a repository .gloof-theme (separator-appearance)",
                fresh.is_some(),
                Self::text(&notice),
            );
            if let Some(fresh) = fresh {
                let id = fresh.clone();
                self.with(move |shell, _, cx| shell.library_delete(LibraryTab::Themes, &id, cx));
                let id = fresh.clone();
                let _ = self
                    .act(move |shell, cx| shell.library_delete(LibraryTab::Themes, &id, cx))
                    .await;
                let probe = fresh.clone();
                let gone = self.with(move |shell, _, _| {
                    shell
                        .settings
                        .library()
                        .is_some_and(|library| library.theme(&probe).is_none())
                });
                self.check("... and deleted by the double gesture", gone, fresh);
            }
        } else {
            self.check(
                "Import of a repository .gloof-theme",
                false,
                "fixture missing",
            );
        }

        // 9. Restore the original preset of an embedded Theme that the user modified.
        self.restore_original(pid0, &pending1).await;

        // 10. Effects: an Effects draft in progress, then import and deletion of a package.
        let staged = self.with(|shell, _, cx| {
            let first = shell
                .settings
                .effects()
                .baseline()
                .effects
                .iter()
                .find(|effect| {
                    effect["targets"]
                        .as_array()
                        .is_some_and(|targets| targets.iter().any(|target| target == "dock"))
                })
                .and_then(|effect| effect["id"].as_str().map(str::to_owned));
            let Some(effect_id) = first else {
                return false;
            };
            shell.settings.effects_mut().edit(|content| {
                match content
                    .assignments
                    .iter_mut()
                    .find(|assignment| assignment["effect"] == effect_id.as_str())
                {
                    Some(assignment) => {
                        let enabled = assignment["enabled"].as_bool().unwrap_or(true);
                        assignment["enabled"] = json!(!enabled);
                    }
                    None => content.assignments.push(json!({
                        "effect": effect_id, "enabled": true, "scope": { "kind": "all_docks" }
                    })),
                }
            });
            shell.changed(cx);
            true
        });
        let pending_effects = self.with(|shell, _, _| Self::pending(shell));
        self.check(
            "Effects draft in progress (live)",
            staged
                && pending_effects
                    .iter()
                    .any(|(entry, cost, _)| *entry == Entry::Effects && *cost == Cost::Live),
            format!("{pending_effects:?}"),
        );
        let effect_file = self.file("b11-frame.gloof-effect");
        if effect_file.exists() {
            let path = effect_file.clone();
            let notice = self
                .act(move |shell, cx| shell.library_import_path(LibraryTab::Effects, &path, cx))
                .await;
            let (installed, selected, pending, dirty) = self.with(|shell, _, _| {
                (
                    Self::effect_ids(shell).contains(&"b11-frame".to_owned()),
                    Self::selected(shell),
                    Self::pending(shell),
                    shell.settings.effects().is_dirty(),
                )
            });
            self.check(
                "Effect import: inspected then installed immediately; the Effects draft is untouched",
                installed
                    && selected.as_deref() == Some("b11-frame")
                    && dirty
                    && pending == pending_effects
                    && Self::immediate(&notice),
                format!("selected {selected:?}: {}", Self::text(&notice)),
            );
            // An imported Effect exports to an archive the core reads back, and duplicates
            // into a package of its own, assigned nowhere; the Effects draft stays.
            let exported = self.file("exported-effect.gloof-effect");
            let _ = std::fs::remove_file(&exported);
            let target = exported.clone();
            let notice = self
                .act(move |shell, cx| {
                    shell.library_export(
                        LibraryTab::Effects,
                        "b11-frame",
                        ExportTarget::Path(target),
                        cx,
                    )
                })
                .await;
            let archive = std::fs::read(&exported).unwrap_or_default();
            let pending = self.with(|shell, _, _| Self::pending(shell));
            self.check(
                "Effect export: a .gloof-effect archive is on disk, drafts untouched",
                archive.starts_with(b"PK")
                    && Self::text(&notice).starts_with("Exported")
                    && pending == pending_effects,
                format!(
                    "{} bytes in {}; {}",
                    archive.len(),
                    exported.display(),
                    Self::text(&notice)
                ),
            );
            let notice = self
                .act(|shell, cx| shell.library_duplicate_effect("b11-frame", cx))
                .await;
            let (copy, ids, pending, dirty) = self.with(|shell, _, _| {
                (
                    Self::selected(shell),
                    Self::effect_ids(shell),
                    Self::pending(shell),
                    shell.settings.effects().is_dirty(),
                )
            });
            let copied = copy
                .clone()
                .filter(|id| id != "b11-frame" && ids.contains(id));
            self.check(
                "Effect duplicate: a new package, selected, applied immediately; drafts untouched",
                copied.is_some() && dirty && pending == pending_effects && Self::immediate(&notice),
                format!("selected {copy:?}: {}", Self::text(&notice)),
            );
            if let Some(copy) = copied {
                let id = copy.clone();
                self.with(move |shell, _, cx| shell.library_delete(LibraryTab::Effects, &id, cx));
                let _ = self
                    .act(move |shell, cx| shell.library_delete(LibraryTab::Effects, &copy, cx))
                    .await;
            }
            self.with(|shell, _, cx| shell.library_delete(LibraryTab::Effects, "b11-frame", cx));
            let notice = self
                .act(|shell, cx| shell.library_delete(LibraryTab::Effects, "b11-frame", cx))
                .await;
            let (ids, pending, dirty) = self.with(|shell, _, _| {
                (
                    Self::effect_ids(shell),
                    Self::pending(shell),
                    shell.settings.effects().is_dirty(),
                )
            });
            self.check(
                "Effect delete: removed by the double gesture, Effects draft untouched",
                ids == initial_effects
                    && dirty
                    && pending == pending_effects
                    && Self::immediate(&notice),
                Self::text(&notice),
            );
        } else {
            self.check(
                "Effect import",
                false,
                "fixture b11-frame.gloof-effect missing",
            );
        }

        // 11. Modules: import without restart, usage that blocks the deletion, deletion.
        let module_file = self.file("b11-health.gloof-module");
        if module_file.exists() {
            let path = module_file.clone();
            let notice = self
                .act(move |shell, cx| shell.library_import_path(LibraryTab::Modules, &path, cx))
                .await;
            self.sleep(Duration::from_secs(3)).await;
            let (installed, selected, restart, pid, registry, pending, shown) =
                self.with(|shell, _, _| {
                    (
                        shell.settings.modules().installed("b11-health").is_some(),
                        Self::selected(shell),
                        shell.conn.restart.clone(),
                        shell.conn.core_pid,
                        shell
                            .settings
                            .config_schema()
                            .module_definition("b11-health")
                            .is_some(),
                        Self::pending(shell),
                        shell.library.notice.clone(),
                    )
                });
            self.check(
                "Module import: installed, announced as not displayed, no restart (same core, Idle), registry adopted, drafts untouched",
                installed
                    && selected.as_deref() == Some("b11-health")
                    && restart == Restart::Idle
                    && pid == pid0
                    && registry
                    && pending == pending_effects
                    && shown.as_ref().is_some_and(|notice| {
                        notice.text.contains("cannot display installed Modules yet")
                            && !notice.text.contains("restart")
                    }),
                format!("core pid {pid:?}, restart {restart:?}: {}", Self::text(&notice)),
            );
            // Placed in a bar (configuration draft): the deletion is refused.
            let placed = self.with(|shell, _, _| {
                let before = shell.settings.config().draft().clone();
                let index = before["surface"].as_array().and_then(|surfaces| {
                    surfaces.iter().position(|surface| surface["type"] == "bar")
                })?;
                shell.settings.config_mut().edit(|draft| {
                    if let Some(right) = draft["surface"][index]["end"].as_array_mut() {
                        right.push(json!("b11-health"));
                    } else {
                        draft["surface"][index]["end"] = json!(["b11-health"]);
                    }
                });
                Some(before)
            });
            let refused = self
                .act(|shell, cx| {
                    shell.library_delete(LibraryTab::Modules, "b11-health", cx);
                    shell.library_delete(LibraryTab::Modules, "b11-health", cx);
                })
                .await;
            let still =
                self.with(|shell, _, _| shell.settings.modules().installed("b11-health").is_some());
            self.check(
                "Module delete is refused while a Status bar uses it",
                placed.is_some()
                    && still
                    && refused
                        .as_ref()
                        .is_some_and(|notice| notice.text.contains("Used by")),
                Self::text(&refused),
            );
            if let Some(before) = placed {
                self.with(move |shell, _, _| {
                    shell.settings.config_mut().edit(|draft| *draft = before);
                });
            }
            self.with(|shell, _, cx| shell.library_delete(LibraryTab::Modules, "b11-health", cx));
            let notice = self
                .act(|shell, cx| shell.library_delete(LibraryTab::Modules, "b11-health", cx))
                .await;
            let (gone, pending, pid) = self.with(|shell, _, _| {
                (
                    shell.settings.modules().installed("b11-health").is_none(),
                    Self::pending(shell),
                    shell.conn.core_pid,
                )
            });
            self.check(
                "Module delete: removed by the double gesture, no restart",
                gone && pending == pending_effects && pid == pid0 && Self::immediate(&notice),
                Self::text(&notice),
            );
        } else {
            self.check(
                "Module import",
                false,
                "fixture b11-health.gloof-module missing",
            );
        }

        // 11b. The composition (the `Composition` page of Carve): a layer moved and moved
        //      back leaves the composition as it was (Move up / Move down are the same edit of the
        //      live draft as the handle).
        let (listed, moved, back, clean) = self.with(|shell, _, cx| {
            shell.library_open_tab(LibraryTab::Themes, cx);
            let before = shell.settings.composition_view();
            let ids = |view: &loof_settings_model::composition::CompositionView| {
                view.layers
                    .iter()
                    .map(|layer| layer.card.id.clone())
                    .collect::<Vec<_>>()
            };
            let first = ids(&before);
            let (mut moved, mut back) = (None, None);
            if first.len() >= 2 {
                shell.theme_layer_move(0, 1, cx);
                moved = Some(ids(&shell.settings.composition_view()));
                shell.theme_layer_move(1, 0, cx);
                back = Some(ids(&shell.settings.composition_view()));
            }
            (
                before.base.is_some(),
                moved.map(|moved| {
                    let mut swapped = first.clone();
                    swapped.swap(0, 1);
                    moved == swapped
                }),
                back.map(|back| back == first),
                shell.settings.composition_view().dirty == before.dirty,
            )
        });
        self.check(
            "Composition: the base is listed, a layer moved and moved back leaves the composition as it was",
            listed && moved.unwrap_or(true) && back.unwrap_or(true) && clean,
            format!("base listed {listed}, moved {moved:?}, back {back:?}, same dirtiness {clean}"),
        );

        // 12. Customize leads to the right document: the Theme's place names it (the sheet makes
        //     it the base first, then Carve opens on `Look`), the Effect's is its page in Carve
        //     (no Settings page of either exists any more).
        let places = self.with(|shell, _, _| {
            let mut out = Vec::new();
            for tab in [LibraryTab::Themes, LibraryTab::Effects] {
                let list = catalog::groups(&shell.settings, tab, &Query::default());
                if let Some(card) = list.iter().flat_map(|group| group.cards.iter()).next()
                    && let Primary::Customize(place) = &card.primary
                {
                    out.push((card.id.clone(), place.clone()));
                }
            }
            out
        });
        let ok = places.len() == 2
            && matches!(&places[0].1, Destination::Theme(id) if *id == places[0].0)
            && matches!(
                &places[1].1,
                Destination::Carve(selection)
                    if *selection.object() == Object::effect(places[1].0.clone())
            );
        self.check(
            "Customize leads to the right Theme and Effect",
            ok,
            format!("{places:?}"),
        );

        // 12b. The grid: the page draws a card for each item of the tab, and a press on a
        //      card does what a press on its row does (a Setup's opens its sheet). The drafts stay.
        let pending_before_grid = self.with(|shell, _, _| Self::pending(shell));
        let card = self.with(|shell, _, cx| {
            shell.library.layout = super::grid::LibraryLayout::Grid;
            shell.library_open_tab(LibraryTab::Setups, cx);
            catalog::groups(&shell.settings, LibraryTab::Setups, &Query::default())
                .into_iter()
                .flat_map(|group| group.cards)
                .next()
        });
        self.sleep(Duration::from_millis(400)).await;
        let columns = self.with(|shell, _, cx| {
            let pad = loof_gpui_kit::tokens::tokens(cx).spacing.page_padding;
            super::grid::columns(shell.header_width().min(crate::layout::PAGE_MAX_WIDTH) - 2. * pad)
        });
        let pressed = match card {
            Some(card) => {
                let id = card.id.clone();
                let handle = self.handle;
                let _ = self.cx.update_window(handle.into(), |_, window, cx| {
                    let entity = handle.entity(cx).expect("the Settings view");
                    super::view::library_open_action(&card, &entity)(window, cx);
                });
                Some((
                    id.clone(),
                    self.with(|shell, _, _| Self::selected(shell)) == Some(id),
                ))
            }
            None => None,
        };
        let pending_after_grid = self.with(|shell, _, cx| {
            shell.library.layout = super::grid::LibraryLayout::List;
            shell.library_open_tab(LibraryTab::Themes, cx);
            Self::pending(shell)
        });
        self.check(
            "the grid holds the cards of the page and a press on a card opens its sheet like its row",
            columns.is_some()
                && pressed.as_ref().is_none_or(|(_, opened)| *opened)
                && pending_after_grid == pending_before_grid,
            format!("columns {columns:?}, pressed {pressed:?}"),
        );

        // 13. End: the drafts survived all the actions, the core never restarted;
        //     we abandon them and remove the copy.
        let (pending, pid, restart) = self.with(|shell, _, _| {
            (
                Self::pending(shell),
                shell.conn.core_pid,
                shell.conn.restart.clone(),
            )
        });
        self.check(
            "end: the configuration and Theme drafts survived every immediate action; the core never restarted",
            pending.contains(&(Entry::Docks, Cost::Restart, 1))
                && pending.iter().any(|(entry, _, _)| *entry == Entry::Theme)
                && pid == pid0
                && restart == Restart::Idle,
            format!("{pending:?}"),
        );
        self.with(|shell, _, cx| {
            shell.discard_all(cx);
            shell.library_open_tab(LibraryTab::Themes, cx);
        });
        let dup = duplicate.clone();
        self.with(move |shell, _, cx| shell.library_delete(LibraryTab::Themes, &dup, cx));
        let dup = duplicate.clone();
        let notice = self
            .act(move |shell, cx| shell.library_delete(LibraryTab::Themes, &dup, cx))
            .await;
        let ids = self.with(|shell, _, _| Self::theme_ids(shell));
        self.check(
            "cleanup: the copy is deleted once the draft is discarded; the profile is as found",
            ids == initial_theme_ids,
            Self::text(&notice),
        );
        self.finish().await;
    }

    /// Restore the original preset: an embedded Theme (with `original`) that the test modifies by a
    /// direct save (preparation), then restores from the Library.
    async fn restore_original(&mut self, pid0: Option<u32>, pending_before: &Pending) {
        let candidate = self.with(|shell, _, _| {
            let library = shell.settings.library()?;
            let theme = library.themes.iter().find(|theme| {
                theme.original.is_some()
                    && !theme.undeletable
                    && !theme.is_layer()
                    && library.active_theme.as_deref() != Some(theme.id.as_str())
            })?;
            Some((theme.id.clone(), theme.name.clone()))
        });
        let Some((id, name)) = candidate else {
            self.check(
                "Restore original: no bundled preset with an original in this profile",
                true,
                "skipped (nothing to restore)",
            );
            return;
        };
        let probe = id.clone();
        let modified = self.with(move |shell, _, _| {
            let library = shell.settings.library()?;
            let theme = library.theme(&probe)?;
            let original = theme.original.as_ref()?;
            let mut values = original.values.clone();
            values.insert(THEME_COLOR.to_owned(), "#123456".to_owned());
            Some((
                theme.revision.clone()?,
                values,
                library.active_theme.clone()?,
                shell.client.clone(),
            ))
        });
        let Some((revision, values, base, client)) = modified else {
            self.check("Restore original: preparation", false, "no revision");
            return;
        };
        let reply = client
            .call(
                "settings.save",
                json!({
                    "config_changed": false,
                    "appearance": { "theme_id": id, "expected_revision": revision, "values": values },
                    "composition": { "base": base },
                }),
            )
            .await;
        let adopted = match reply {
            Ok(response) => {
                let projection = response["composition"]["appearance"].clone();
                self.with(move |shell, _, cx| {
                    let ok = shell.settings.adopt_library_appearance(&projection).is_ok();
                    cx.notify();
                    ok
                })
            }
            Err(_) => false,
        };
        let probe = id.clone();
        let offered = self.with(move |shell, _, _| {
            catalog::sheet(&shell.settings, LibraryTab::Themes, &probe)
                .is_some_and(|sheet| sheet.lifecycle.restore.is_enabled())
        });
        self.check(
            "Restore original: a bundled preset was modified, the sheet offers the restore",
            adopted && offered,
            format!("{name} ({id})"),
        );
        let target = id.clone();
        let notice = self
            .act(move |shell, cx| shell.library_restore(&target, cx))
            .await;
        let probe = id.clone();
        let (matches, offered_after, pending, pid) = self.with(move |shell, _, _| {
            let theme = shell
                .settings
                .library()
                .and_then(|library| library.theme(&probe));
            (
                theme.is_some_and(|theme| {
                    theme
                        .original
                        .as_ref()
                        .is_some_and(|original| original.values == theme.values)
                }),
                catalog::sheet(&shell.settings, LibraryTab::Themes, &probe)
                    .is_some_and(|sheet| sheet.lifecycle.restore.is_enabled()),
                Self::pending(shell),
                shell.conn.core_pid,
            )
        });
        self.check(
            "Restore original: the preset is back, the restore is no longer offered, drafts untouched",
            matches
                && !offered_after
                && &pending == pending_before
                && pid == pid0
                && Self::immediate(&notice),
            Self::text(&notice),
        );
        // The core itself refuses a second restoration (the Theme already equals its preset).
        let client = self.with(|shell, _, _| shell.client.clone());
        let again = client
            .call("settings.theme.restore", json!({ "theme_id": id }))
            .await;
        self.check(
            "Restore original: the core refuses to restore a Theme that already matches its preset",
            again.is_err(),
            format!("{again:?}"),
        );
    }
}
