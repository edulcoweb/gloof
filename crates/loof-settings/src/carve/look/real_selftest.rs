//! End-to-end test of Carve against a **real core** (`LOOF_SETTINGS_GPUI_CARVE_REALTEST=<report.json>`),
//! never active without the variable. The guard that the pages of the Theme, the Composition and the
//! Effects left behind them: what the offline self-tests cannot check, because
//! nothing leaves their process. It replays the gestures of the faces, through the same functions as
//! the controls, and reads the answer of the core:
//!
//! 1. Look: the first write on the Theme gloof ships writes it where it is (no copy), the
//!    live preview opens on the core with the written value, Save writes the value on disk in the
//!    file of that Theme and ends the preview, a second write is a draft Discard gives back and ends
//!    the preview;
//! 2. composition: base and layers are a live draft previewed with the candidate composition,
//!    Discard ends it, Save persists it without a restart, the original composition is saved back;
//! 3. an Effect: its page, enabling and one setting preview on the core, a value out of range pauses
//!    the preview and refuses Save, Discard ends the preview, Save writes the library on disk; a
//!    setting linked to a Theme token, and the presentations of the popups' Effect;
//! 4. Options: the gestures of the face, the recap, Save with the restart of the core, the
//!    value in the replacement core's snapshot and in `gloof.toml`, then everything undone;
//! 5. closing the window with a draft: the recap opens instead and the window stays, Cancel keeps the
//!    draft, Discard ends the previews and closes the window.
//!
//! The report is rewritten after each step and says when the run started (`started`, milliseconds
//! since 1970). To be run in a dedicated profile, with a candidate core of that same profile
//! and never against the installed shell.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{App, AsyncApp, Context, Window, WindowHandle};
use loof_gpui_kit::color::{parse_color, write_like};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::cost::{Cost, Entry};
use loof_settings_model::datetime::BlockEdit;
use loof_settings_model::effect_tokens::ParamSource;
use loof_settings_model::effects::Scope;
use loof_settings_model::nav::{self, ObjectKind};
use loof_settings_model::objects::{self, EffectHere};
use loof_settings_model::options::{AddPlan, Target};
use loof_settings_model::save::{SaveBlocker, SaveScope};
use loof_style::popup_motion::PresentationKind;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use crate::app::Shell;
use crate::frame::Mode;
use crate::model::{Link, Restart};

/// The Dock's glass grain, a plain slider of the Theme the first write changes.
const OPACITY: &str = "dock.background.grain.opacity";
/// The values written: an opacity moves by steps of 0.01, the core refuses any other.
const SAVED: &str = "0.62";
const DISCARDED: &str = "0.41";
const LEFT_OPEN: &str = "0.33";

/// The Effect of the page: Dock organic motion, shipped with gloof, and the scale of its wave.
const EFFECT: &str = "gloof-dock-organic-motion";
const PARAMETER: &str = "magnification_scale";
/// The Effect and the setting linked to a Theme token: the colour of the call of the Attention
/// situation of Dock app response.
const TOKEN_EFFECT: &str = "gloof-dock-app-response";
const TOKEN_PARAM: &str = "attention-color";
const TOKEN: &str = "--primary-500";
/// The Effect of the popups: Applies to chooses Flyouts, Panels and Overlays.
const MOTION: &str = "gloof-surface-motion";

const NEW_BAR: &str = "b475-harbor";
const RESERVED: i64 = 30;

const PREVIEWING: &str = "settings.theme.preview: previewing";
const THEME_ENDED: &str = "settings.theme.preview.end: ended";
const EFFECTS_PREVIEWING: &str = "settings.effects.preview: previewing";
const EFFECTS_ENDED: &str = "settings.effects.preview.end: ended";

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_CARVE_REALTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        let mut run = Run {
            handle,
            cx,
            path,
            started: now_ms(),
            steps: Vec::new(),
            facts: json!({}),
        };
        run.execute().await;
    })
    .detach();
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

struct Run<'a> {
    handle: WindowHandle<Shell>,
    cx: &'a mut AsyncApp,
    path: String,
    started: u64,
    steps: Vec<Value>,
    facts: Value,
}

/// The files of the dedicated profile's folder (Themes, Effects) that contain `needle`: the proof
/// that the core wrote the value, not merely that the application rereads it.
fn profile_files_with(needle: &str) -> Vec<String> {
    fn walk(dir: &std::path::Path, needle: &str, depth: usize, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 4 {
                    walk(&path, needle, depth + 1, found);
                }
            } else if entry.metadata().is_ok_and(|meta| meta.len() < 4_000_000)
                && std::fs::read_to_string(&path).is_ok_and(|text| text.contains(needle))
            {
                found.push(path.display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    if let Some(root) = loof_profile::Profile::current()
        .ok()
        .and_then(|profile| profile.roaming_dir())
    {
        walk(&root, needle, 0, &mut found);
    }
    found
}

fn effects_library_text() -> Option<String> {
    let directory = loof_profile::Profile::current().ok()?.roaming_dir()?;
    std::fs::read_to_string(directory.join("effects").join("library.toml")).ok()
}

fn config_text() -> String {
    loof_profile::Profile::current()
        .ok()
        .and_then(|profile| profile.config_file())
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
}

/// A number as the core's snapshot gives it, integer or not.
fn number(value: &Option<Value>) -> Option<i64> {
    value.as_ref()?.as_f64().map(|number| number as i64)
}

fn pending(shell: &Shell) -> Vec<(Entry, Cost, usize)> {
    shell
        .settings
        .pending_changes()
        .into_iter()
        .map(|change| (change.entry, change.cost, change.count))
        .collect()
}

/// The value of a setting in the draft of the Theme, as written (`None`: no key).
fn written(shell: &Shell, id: &str) -> Option<String> {
    shell.settings.theme().values().get(id).cloned()
}

/// The Effects preview in flight is the one the draft asks for.
fn effects_match_draft(shell: &Shell) -> bool {
    match (
        shell.previews.effects_sent(),
        shell
            .settings
            .effects_preview_params()
            .and_then(|params| serde_json::to_value(params).ok()),
    ) {
        (Some(sent), Some(wanted)) => *sent == wanted,
        _ => false,
    }
}

/// What the gestures of Options touched, to find it again after the Save and to undo it.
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
            "[carve-realtest] {} {name}: {detail}",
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
            "started": self.started,
            "written": now_ms(),
            "steps": self.steps,
            "facts": self.facts,
        });
        let _ = std::fs::write(
            &self.path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    }

    fn verdict(&self) -> &'static str {
        if self.failed() == 0 {
            "passed"
        } else {
            "failed"
        }
    }

    fn finish(&mut self) -> ! {
        self.flush(self.verdict());
        let _ = self.cx.update(|cx| cx.quit());
        std::process::exit(i32::from(self.failed() != 0));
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

    /// `WM_CLOSE`, as the window's cross does.
    fn post_close(&mut self) {
        let hwnd = self.hwnd();
        // SAFETY: message posted to the window of this process.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    fn ready(shell: &Shell) -> bool {
        shell.conn.link == Link::Connected
            && !shell.settings.registry().params().is_empty()
            && shell.settings.library().is_some()
            && shell.settings.config().revision().is_some()
            && shell.settings.effects().is_available()
            && shell.settings.effects().revision().is_some()
    }

    /// The Theme preview is open on the core side: the last call is "previewing".
    async fn theme_previewing(&mut self) -> bool {
        self.wait(Duration::from_secs(10), |shell| {
            shell.previews.is_active() && shell.preview_status.as_deref() == Some(PREVIEWING)
        })
        .await
    }

    /// The Theme preview in flight carries `composition`, and the core answered "previewing".
    async fn composition_previewing(&mut self, expected: Value) -> bool {
        self.wait(Duration::from_secs(10), |shell| {
            shell
                .previews
                .theme_sent()
                .is_some_and(|sent| sent["composition"] == expected)
                && shell.preview_status.as_deref() == Some(PREVIEWING)
        })
        .await
    }

    /// The Theme preview has ended on the core side.
    async fn theme_ended(&mut self) -> bool {
        self.wait(Duration::from_secs(10), |shell| {
            !shell.previews.is_active() && shell.preview_status.as_deref() == Some(THEME_ENDED)
        })
        .await
    }

    async fn effects_previewing(&mut self) -> bool {
        self.wait(Duration::from_secs(10), |shell| {
            effects_match_draft(shell)
                && shell.preview_status.as_deref() == Some(EFFECTS_PREVIEWING)
        })
        .await
    }

    async fn effects_ended(&mut self) -> bool {
        self.wait(Duration::from_secs(10), |shell| {
            !shell.previews.effects_active()
                && shell.preview_status.as_deref() == Some(EFFECTS_ENDED)
        })
        .await
    }

    /// The Save of Carve, as the user presses it: the recap opens with every change checked, `Save`
    /// sends them. `restarts`: the core comes back as another process. `true` when the save went
    /// through, the recap closed and the snapshot is adopted.
    async fn save(&mut self, restarts: bool) -> bool {
        let pid = self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.open_recap(cx);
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
        if restarts {
            self.sleep(Duration::from_secs(2)).await;
        }
        done
    }

    /// The Discard of Carve: the recap opens, `Discard` drops every draft.
    fn discard(&mut self) {
        self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.open_recap(cx);
            shell.discard_recap(cx);
        });
    }

    async fn execute(&mut self) {
        let ready = self.wait(Duration::from_secs(60), Self::ready).await;
        let (pid, profile, candidate) = self.with(|shell, _, _| {
            (
                shell.conn.core_pid,
                std::env::var("LOOF_PROFILE").unwrap_or_default(),
                std::env::var_os("LOOF_CANDIDATE").is_some(),
            )
        });
        self.facts["core_pid"] = json!(pid);
        self.facts["profile"] = json!(profile);
        self.check(
            "a dedicated profile and a candidate core, connected, snapshot adopted",
            ready && !profile.is_empty() && profile != "default" && candidate,
            format!("profile {profile:?}, candidate {candidate}, core pid {pid:?}"),
        );
        if !ready || profile.is_empty() || !candidate {
            self.finish();
        }
        // Carve's compact window, as the demonstrations take it: the window is off any screen.
        self.with(|shell, _, cx| {
            shell.set_mode(Mode::Compact);
            cx.notify();
        });
        if self.look().await.is_none() {
            self.finish();
        }
        self.composition().await;
        self.effect().await;
        self.token_link().await;
        self.surface_motion().await;
        self.options().await;
        self.close_with_draft().await;
    }

    // -----------------------------------------------------------------------------------------
    // 1. Look
    // -----------------------------------------------------------------------------------------

    /// Returns the id of the Theme the profile started with (`gloof`), written where it is.
    async fn look(&mut self) -> Option<String> {
        let (document, themes0, clean) = self.with(|shell, _, _| {
            (
                shell
                    .settings
                    .edited_document()
                    .map(|document| document.entry.id.clone()),
                shell
                    .settings
                    .library()
                    .map_or(0, |library| library.themes.len()),
                shell.settings.pending_changes().is_empty(),
            )
        });
        self.check(
            "the profile starts clean, on the Theme of gloof",
            clean && document.as_deref() == Some("gloof"),
            format!("{document:?}, {themes0} Themes"),
        );
        let theme = document?;
        self.facts["shipped_theme"] = json!(theme);

        // The first write on the Theme gloof ships: it is written where it is, with no copy.
        self.with(|shell, _, cx| {
            let dock = shell.look_object_selection("dock");
            shell.carve.select(dock);
            shell.preview_status = None;
            shell.look_write(OPACITY, SAVED, cx);
            shell.look_commit(OPACITY, cx);
        });
        let (edited, themes1, value, steps, base) = self.with(|shell, _, _| {
            (
                shell
                    .settings
                    .edited_document()
                    .map(|document| document.entry.id.clone()),
                shell
                    .settings
                    .library()
                    .map_or(0, |library| library.themes.len()),
                written(shell, OPACITY),
                shell.look.log.len(),
                shell.settings.composition().draft().base.clone(),
            )
        });
        self.check(
            "the first write on the Theme gloof ships writes it where it is: no copy, one step",
            edited.as_deref() == Some(theme.as_str())
                && themes1 == themes0
                && value.as_deref() == Some(SAVED)
                && steps == 1
                && base.as_deref() == Some(theme.as_str()),
            format!(
                "edited {edited:?}, {themes0} -> {themes1} Themes, value {value:?}, {steps} step(s), draft base {base:?}"
            ),
        );

        // The live preview: open on the core, carrying the value.
        let open = self.theme_previewing().await;
        let (sent, status, badges) = self.with(|shell, _, _| {
            (
                shell.previews.theme_sent().map(Value::to_string),
                shell.preview_status.clone(),
                pending(shell),
            )
        });
        let sent = sent.unwrap_or_default();
        self.check(
            "the write opens the live preview on the core, with the value on the Theme",
            open && sent.contains(OPACITY)
                && sent.contains(SAVED)
                && sent.contains(&theme)
                && badges
                    .iter()
                    .any(|(entry, cost, _)| *entry == Entry::Theme && *cost == Cost::Live),
            format!("{status:?} {badges:?}"),
        );

        // Save: the one Save of Carve. The value is on disk, in the file of the Theme, the preview is over.
        let saved = self.save(false).await;
        let ended = self.theme_ended().await;
        let (clean, baseline, active, restart) = self.with(|shell, _, _| {
            (
                shell.settings.pending_changes().is_empty(),
                shell
                    .settings
                    .theme()
                    .baseline_values()
                    .get(OPACITY)
                    .cloned(),
                shell
                    .settings
                    .library()
                    .and_then(|library| library.active_theme.clone()),
                shell.conn.restart.clone(),
            )
        });
        // The line the core writes in the file of the Theme, `"key" = "value"` in its `[values]`.
        let files = profile_files_with(&format!("\"{OPACITY}\" = \"{SAVED}\""));
        self.facts["saved_in"] = json!(files);
        self.check(
            "Save writes the value in the Theme, which stays the active one, and ends the preview",
            saved
                && ended
                && clean
                && baseline.as_deref() == Some(SAVED)
                && active.as_deref() == Some(theme.as_str())
                && restart == Restart::Idle,
            format!("baseline {baseline:?}, active {active:?}, restart {restart:?}"),
        );
        self.check(
            "the saved value is in the file of the Theme, written by the core, and in no other",
            files.len() == 1 && files[0].ends_with(&format!("{theme}.toml")),
            format!("{files:?}"),
        );

        // A second write makes no copy either; Discard gives the draft back.
        let themes2 = self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.look_write(OPACITY, DISCARDED, cx);
            shell.look_commit(OPACITY, cx);
            shell
                .settings
                .library()
                .map_or(0, |library| library.themes.len())
        });
        let open = self.theme_previewing().await;
        self.discard();
        let ended = self.theme_ended().await;
        let (value, baseline, clean) = self.with(|shell, _, _| {
            (
                written(shell, OPACITY),
                shell
                    .settings
                    .theme()
                    .baseline_values()
                    .get(OPACITY)
                    .cloned(),
                shell.settings.pending_changes().is_empty(),
            )
        });
        self.check(
            "a second write is a draft: previewed, then Discard gives the saved value back and ends the preview",
            themes2 == themes1 && open && ended && clean && value.as_deref() == Some(SAVED)
                && baseline.as_deref() == Some(SAVED),
            format!("value {value:?}, {themes1} -> {themes2} Themes"),
        );
        Some(theme)
    }

    // -----------------------------------------------------------------------------------------
    // 2. Composition
    // -----------------------------------------------------------------------------------------

    async fn composition(&mut self) {
        let setup = self.with(|shell, _, _| {
            let base = shell.settings.composition().active().base.clone()?;
            let layers: Vec<String> = shell
                .settings
                .composition_view()
                .addable_layers
                .iter()
                .map(|card| card.id.clone())
                .collect();
            Some((base, layers.first().cloned(), layers.get(1).cloned()))
        });
        let Some((base, Some(layer), Some(second))) = setup else {
            self.check(
                "the library ships two layers to compose with",
                false,
                format!("{setup:?}"),
            );
            return;
        };
        // The base the draft moves to: another installed Theme than the active one (the Look above
        // wrote `gloof` where it is, so `gloof` is still the base and choosing it is no change).
        let shipped = self.with(|shell, _, _| {
            shell.settings.library().and_then(|library| {
                library
                    .themes
                    .iter()
                    .find(|theme| theme.id != base && theme.kind.as_deref() != Some("layer"))
                    .map(|theme| theme.id.clone())
            })
        });
        let Some(shipped) = shipped else {
            self.check(
                "the library ships a second Theme to take as the base",
                false,
                format!("base {base:?}"),
            );
            return;
        };
        let shipped = shipped.as_str();
        self.facts["composition"] =
            json!({ "base": base, "moved_to": shipped, "layers": [layer, second] });

        // a. The base changes in the draft: previewed with the candidate composition.
        self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.theme_set_base(shipped, cx);
        });
        let open = self
            .composition_previewing(json!({ "base": shipped }))
            .await;
        let (dirty, saved_base, badges) = self.with(|shell, _, _| {
            (
                shell.settings.composition().is_dirty(),
                shell.settings.composition().active().base.clone(),
                pending(shell),
            )
        });
        self.check(
            "changing the base is a live draft, previewed with the candidate composition",
            open && dirty
                && saved_base.as_deref() == Some(base.as_str())
                && badges
                    .iter()
                    .any(|(entry, cost, _)| *entry == Entry::Theme && *cost == Cost::Live),
            format!("{badges:?}"),
        );

        // b. A layer: added, switched off (it stays listed), switched on again.
        self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.theme_add_layer(&layer, cx);
        });
        let added = self.with(|shell, _, _| shell.settings.composition().draft().layers.clone());
        let open_added = self
            .composition_previewing(json!({ "base": shipped, "layers": added }))
            .await;
        self.with(|shell, _, cx| shell.theme_layer_enabled(&layer, false, cx));
        let (listed_off, out_of_order) = self.with(|shell, _, _| {
            (
                shell
                    .settings
                    .composition()
                    .layer_slots()
                    .iter()
                    .any(|slot| slot.id == layer && !slot.enabled),
                !shell.settings.composition().draft().layers.contains(&layer),
            )
        });
        self.with(|shell, _, cx| shell.theme_layer_enabled(&layer, true, cx));
        let on_again =
            self.with(|shell, _, _| shell.settings.composition().draft().layers.contains(&layer));
        self.check(
            "a layer is added and previewed; switched off it stays listed; switched on again",
            open_added && listed_off && out_of_order && on_again,
            format!("added {added:?}"),
        );

        // c. A second layer moved first: the order is that of the preview.
        self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.theme_add_layer(&second, cx);
            shell.theme_layer_move(1, 0, cx);
        });
        let order = self.with(|shell, _, _| shell.settings.composition().draft().layers.clone());
        let open_order = self
            .composition_previewing(json!({ "base": shipped, "layers": order }))
            .await;
        self.check(
            "a second layer moved first reorders the candidate composition",
            open_order && order.first() == Some(&second) && order.len() == 2,
            format!("{order:?}"),
        );

        // d. Discard: the active composition again, the preview ends.
        self.discard();
        let ended = self.theme_ended().await;
        let back = self.with(|shell, _, _| {
            !shell.settings.composition().is_dirty()
                && shell.settings.composition().draft().base.as_deref() == Some(base.as_str())
                && shell.settings.pending_changes().is_empty()
        });
        self.check(
            "Discard returns to the active composition and ends the preview",
            ended && back,
            "",
        );

        // e. Save: the composition is persisted live, without a restart.
        let pid0 = self.with(|shell, _, _| shell.conn.core_pid);
        self.with(|shell, _, cx| {
            shell.theme_set_base(shipped, cx);
            shell.theme_add_layer(&layer, cx);
            shell.theme_add_layer(&second, cx);
            shell.theme_layer_move(1, 0, cx);
        });
        let _ = self.theme_previewing().await;
        let saved = self.save(false).await;
        let ended = self.theme_ended().await;
        let (active_base, active_layers, restart, pid1, clean, library_base) =
            self.with(|shell, _, _| {
                (
                    shell.settings.composition().active().base.clone(),
                    shell.settings.composition().active().layers.clone(),
                    shell.conn.restart.clone(),
                    shell.conn.core_pid,
                    shell.settings.pending_changes().is_empty(),
                    shell
                        .settings
                        .library()
                        .and_then(|library| library.active_theme.clone()),
                )
            });
        self.check(
            "Save persists the base and the layers live: no restart, the preview ended",
            saved
                && ended
                && clean
                && active_base.as_deref() == Some(shipped)
                && active_layers.first() == Some(&second)
                && active_layers.contains(&layer)
                && library_base.as_deref() == Some(shipped)
                && restart == Restart::Idle
                && pid1 == pid0,
            format!("base {active_base:?}, layers {active_layers:?}, restart {restart:?}"),
        );

        // f. The original composition is saved back.
        self.with(|shell, _, cx| {
            shell.theme_set_base(&base, cx);
            shell.theme_layer_remove(&layer, cx);
            shell.theme_layer_remove(&second, cx);
        });
        let saved = self.save(false).await;
        let (active_base, active_layers) = self.with(|shell, _, _| {
            (
                shell.settings.composition().active().base.clone(),
                shell.settings.composition().active().layers.clone(),
            )
        });
        self.check(
            "the original composition is saved back",
            saved && active_base.as_deref() == Some(base.as_str()) && active_layers.is_empty(),
            format!("base {active_base:?}, layers {active_layers:?}"),
        );
    }

    // -----------------------------------------------------------------------------------------
    // 3. Effects
    // -----------------------------------------------------------------------------------------

    async fn effect(&mut self) {
        let (present, was_enabled, was_value, revision) = self.with(|shell, _, _| {
            let assignment = shell.settings.effects().assignment(EFFECT);
            (
                shell.settings.effects_catalog().effect(EFFECT).is_some(),
                assignment.as_ref().is_some_and(|a| a.enabled),
                assignment.and_then(|a| a.parameters.get(PARAMETER).cloned()),
                shell.settings.effects().revision().map(str::to_owned),
            )
        });
        self.check("the Effects catalog has Dock organic motion", present, "");
        if !present {
            return;
        }

        // The page of the Effect, in Carve's column.
        let opened = self.with(|shell, _, cx| {
            shell.carve_open_effect(EFFECT, cx);
            *shell.carve.selection().object() == Object::effect(EFFECT)
        });
        self.check("an Effect opens as a page of the column", opened, "");

        // Enabling it: the badge, the preview on the core.
        let target = !was_enabled;
        self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.edit_effects(cx, |draft| {
                draft.set_effect_enabled(EFFECT, target);
            });
        });
        let previewing = self.effects_previewing().await;
        let (badges, label) =
            self.with(|shell, _, _| (pending(shell), shell.settings.save_label()));
        self.check(
            "enabling an Effect opens its live preview on the core",
            previewing && badges == [(Entry::Effects, Cost::Live, 1)] && label.is_some(),
            format!("{badges:?} {label:?}"),
        );

        // A setting: the preview is sent again with the new value.
        let value = if was_value == Some(json!(2.5)) {
            1.5
        } else {
            2.5
        };
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.set_parameter(EFFECT, None, PARAMETER, json!(value));
            });
        });
        let resent = self
            .wait(Duration::from_secs(10), |shell| {
                effects_match_draft(shell)
                    && shell.previews.effects_sent().is_some_and(|sent| {
                        sent.to_string()
                            .contains(&format!("\"{PARAMETER}\":{value}"))
                    })
            })
            .await;
        self.check(
            "changing a setting sends the preview again with the new value",
            resent,
            format!("{value}"),
        );

        // A value out of range: the preview stops, Save is refused before any call.
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.set_parameter(EFFECT, None, PARAMETER, json!(9));
            });
        });
        let paused = self.effects_ended().await;
        let blockers = self.with(|shell, _, _| shell.settings.save_blockers(SaveScope::All));
        self.with(|shell, _, cx| {
            shell.open_recap(cx);
            shell.save_recap(cx);
        });
        let (saving, error, banner) = self.with(|shell, _, _| {
            (
                shell.saving,
                shell.recap.error.clone(),
                shell.banner.clone(),
            )
        });
        self.check(
            "a value out of range pauses the preview and refuses Save before any request",
            paused
                && matches!(blockers.as_slice(), [SaveBlocker::EffectsInvalid(_)])
                && !saving
                && (error.is_some() || banner.is_some()),
            format!("{blockers:?}, recap {error:?}, banner {banner:?}"),
        );
        self.with(|shell, window, cx| {
            shell.close_recap(window, cx);
            shell.banner = None;
            shell.edit_effects(cx, |draft| {
                draft.set_parameter(EFFECT, None, PARAMETER, json!(value));
            });
        });
        let back = self.effects_previewing().await;
        self.check("fixing the value resumes the preview", back, "");

        // Discard: the saved state again, the preview ends.
        self.discard();
        let ended = self.effects_ended().await;
        let (badges, enabled) = self.with(|shell, _, _| {
            (
                pending(shell),
                shell
                    .settings
                    .effects()
                    .assignment(EFFECT)
                    .is_some_and(|a| a.enabled),
            )
        });
        self.check(
            "Discard gives the saved state back and ends the preview",
            ended && badges.is_empty() && enabled == was_enabled,
            format!("{badges:?}, enabled {enabled}"),
        );

        // Save: the activation and the setting are written in the library of the profile.
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.set_effect_enabled(EFFECT, target);
                draft.set_parameter(EFFECT, None, PARAMETER, json!(value));
            });
        });
        let _ = self.effects_previewing().await;
        let saved = self.save(false).await;
        let ended = self.effects_ended().await;
        let (badges, assignment, revision1, restart, banner) = self.with(|shell, _, _| {
            (
                pending(shell),
                shell.settings.effects().assignment(EFFECT),
                shell.settings.effects().revision().map(str::to_owned),
                shell.conn.restart.clone(),
                shell.banner.clone(),
            )
        });
        let on_disk = effects_library_text().unwrap_or_default();
        self.check(
            "Save writes the Effect and its setting: no restart, drafts clean, preview ended",
            saved
                && ended
                && badges.is_empty()
                && assignment.as_ref().is_some_and(|a| a.enabled) == target
                && assignment
                    .as_ref()
                    .and_then(|a| a.parameters.get(PARAMETER).cloned())
                    == Some(json!(value))
                && revision1 != revision
                && restart == Restart::Idle
                && banner.is_none(),
            format!("{assignment:?}, revision {revision:?} -> {revision1:?}, banner {banner:?}"),
        );
        self.check(
            "the library of Effects on disk carries the assignment",
            on_disk.contains(EFFECT) && on_disk.contains(&format!("{PARAMETER} = {value}")),
            format!("{} bytes", on_disk.len()),
        );

        // The original state is saved back.
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.set_effect_enabled(EFFECT, was_enabled);
                match &was_value {
                    Some(original) => {
                        draft.set_parameter(EFFECT, None, PARAMETER, original.clone());
                    }
                    None => {
                        draft.clear_parameter(EFFECT, None, PARAMETER);
                    }
                }
            });
        });
        let saved = self.save(false).await;
        let badges = self.with(|shell, _, _| pending(shell));
        self.check(
            "the original state of the Effect is saved back",
            saved && badges.is_empty(),
            format!("{badges:?}"),
        );
    }

    /// A setting linked to a token of the active Theme: preview, an incompatible token refused
    /// before any call, Save writes the reference, back to a free value, a translucent colour.
    async fn token_link(&mut self) {
        let (offered, was_enabled, was_value) = self.with(|shell, _, _| {
            let catalog = shell.settings.effects_catalog();
            let offered: Vec<String> = catalog
                .effect(TOKEN_EFFECT)
                .and_then(|effect| effect.param(TOKEN_PARAM))
                .map(|spec| {
                    shell
                        .settings
                        .effect_token_choices(spec)
                        .into_iter()
                        .map(|choice| choice.token.name)
                        .collect()
                })
                .unwrap_or_default();
            let assignment = shell.settings.effects().assignment(TOKEN_EFFECT);
            (
                offered,
                assignment.as_ref().is_some_and(|a| a.enabled),
                assignment.and_then(|a| a.parameters.get(TOKEN_PARAM).cloned()),
            )
        });
        self.check(
            "the active Theme offers its colour tokens to an Effect, and no length token",
            offered.iter().any(|name| name == TOKEN)
                && offered.iter().any(|name| name == "--primary-200")
                && !offered.iter().any(|name| name == "--radius"),
            format!("{} tokens", offered.len()),
        );
        if !offered.iter().any(|name| name == TOKEN) {
            return;
        }

        let reference = format!("{{\"theme\":\"{TOKEN}\"}}");
        self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.edit_effects_model(cx, |model| {
                model.effects_mut().set_effect_enabled(TOKEN_EFFECT, true);
                model.bind_effect_param_token(TOKEN_EFFECT, None, TOKEN_PARAM, TOKEN);
            });
        });
        let sent = self
            .wait(Duration::from_secs(10), |shell| {
                effects_match_draft(shell)
                    && shell
                        .previews
                        .effects_sent()
                        .is_some_and(|sent| sent.to_string().contains(&reference))
            })
            .await;
        let issues = self.with(|shell, _, _| shell.settings.effects().local_issues());
        self.check(
            "linking a setting to a Theme token previews the reference",
            sent && issues.is_empty(),
            format!("{issues:?}"),
        );

        // A token of another kind: refused locally, the preview stops, Save is refused.
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.set_parameter(
                    TOKEN_EFFECT,
                    None,
                    TOKEN_PARAM,
                    json!({ "theme": "--radius" }),
                );
            });
        });
        let paused = self
            .wait(Duration::from_secs(10), |shell| {
                !shell.previews.effects_active()
            })
            .await;
        let (blockers, issues) = self.with(|shell, _, _| {
            (
                shell.settings.save_blockers(SaveScope::All),
                shell.settings.effects().local_issues(),
            )
        });
        self.check(
            "an incompatible Theme token pauses the preview and blocks Save",
            paused
                && matches!(blockers.as_slice(), [SaveBlocker::EffectsInvalid(_)])
                && issues
                    .iter()
                    .any(|issue| issue.contains("incompatible Theme token")),
            format!("{issues:?}"),
        );
        self.with(|shell, _, cx| {
            shell.edit_effects_model(cx, |model| {
                model.bind_effect_param_token(TOKEN_EFFECT, None, TOKEN_PARAM, TOKEN);
            });
        });
        let _ = self.effects_previewing().await;

        // Save: the reference is what is saved.
        let saved = self.save(false).await;
        let (value, badges) = self.with(|shell, _, _| {
            (
                shell
                    .settings
                    .effects()
                    .assignment(TOKEN_EFFECT)
                    .and_then(|a| a.parameters.get(TOKEN_PARAM).cloned()),
                pending(shell),
            )
        });
        let on_disk = effects_library_text().unwrap_or_default();
        self.check(
            "Save writes the Theme reference as { theme = \"--token\" }",
            saved
                && badges.is_empty()
                && value == Some(json!({ "theme": TOKEN }))
                && on_disk.contains(TOKEN),
            format!("{value:?}"),
        );

        // Back to a free value: the token's value becomes the value of the setting.
        self.with(|shell, _, cx| {
            shell.edit_effects_model(cx, |model| {
                model.set_effect_param_source(TOKEN_EFFECT, None, TOKEN_PARAM, ParamSource::Custom);
            });
        });
        let _ = self.effects_previewing().await;
        let saved = self.save(false).await;
        let (value, on_disk) = self.with(|shell, _, _| {
            (
                shell
                    .settings
                    .effects()
                    .assignment(TOKEN_EFFECT)
                    .and_then(|a| a.parameters.get(TOKEN_PARAM).cloned()),
                effects_library_text().unwrap_or_default(),
            )
        });
        self.check(
            "back to a custom value: a free colour is saved and no reference is left",
            saved
                && value
                    .as_ref()
                    .and_then(Value::as_str)
                    .is_some_and(|text| text.starts_with('#'))
                && !on_disk.contains(TOKEN),
            format!("{value:?}"),
        );

        // A translucent colour: the picker's notation, alpha included, accepted by the core.
        let translucent = value
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|text| {
                let parsed = parse_color(text).ok()?;
                Some(write_like(
                    text,
                    gpui::Rgba {
                        a: 0.5,
                        ..parsed.color
                    },
                ))
            })
            .unwrap_or_default();
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.set_parameter(TOKEN_EFFECT, None, TOKEN_PARAM, json!(translucent));
            });
        });
        let previewed = self
            .wait(Duration::from_secs(10), |shell| {
                effects_match_draft(shell)
                    && shell
                        .previews
                        .effects_sent()
                        .is_some_and(|sent| sent.to_string().contains(&translucent))
            })
            .await;
        let saved = self.save(false).await;
        let on_disk = effects_library_text().unwrap_or_default();
        self.check(
            "a translucent colour is accepted by the core: previewed, saved, written on disk",
            !translucent.is_empty() && previewed && saved && on_disk.contains(&translucent),
            translucent.clone(),
        );

        // The original state is saved back.
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                draft.set_effect_enabled(TOKEN_EFFECT, was_enabled);
                match &was_value {
                    Some(original) => {
                        draft.set_parameter(TOKEN_EFFECT, None, TOKEN_PARAM, original.clone());
                    }
                    None => {
                        draft.clear_parameter(TOKEN_EFFECT, None, TOKEN_PARAM);
                    }
                }
            });
        });
        let saved = self.save(false).await;
        let badges = self.with(|shell, _, _| pending(shell));
        self.check(
            "the original token state is saved back",
            saved && badges.is_empty(),
            format!("{badges:?}"),
        );
    }

    /// Popup motion: it ships on for the three presentations; leaving the Panels out previews and
    /// saves the scope, and a setting reaches the popups' preview.
    async fn surface_motion(&mut self) {
        let all = Scope::Presentations(PresentationKind::ALL.into_iter().collect());
        let original = self.with(|shell, _, _| shell.settings.effects().assignment(MOTION));
        self.check(
            "Popup motion ships on, for Flyouts, Panels and Overlays",
            original
                .as_ref()
                .is_some_and(|a| a.enabled && a.scope == all),
            format!("{original:?}"),
        );
        if original.is_none() {
            return;
        }
        self.with(|shell, _, cx| {
            shell.preview_status = None;
            shell.edit_effects(cx, |draft| {
                draft.set_scope_presentation(MOTION, PresentationKind::Panel, false);
                draft.set_parameter(MOTION, None, "fade", json!(false));
            });
        });
        let scoped = self
            .wait(Duration::from_secs(10), |shell| {
                effects_match_draft(shell)
                    && shell.preview_status.as_deref() == Some(EFFECTS_PREVIEWING)
                    && shell.previews.effects_sent().is_some_and(|sent| {
                        let text = sent.to_string();
                        text.contains("\"kinds\":[\"flyout\",\"overlay\"]")
                            && text.contains("\"fade\":false")
                    })
            })
            .await;
        let saved = self.save(false).await;
        let (assignment, badges) =
            self.with(|shell, _, _| (shell.settings.effects().assignment(MOTION), pending(shell)));
        let on_disk = effects_library_text().unwrap_or_default();
        self.check(
            "leaving the Panels out previews and saves the presentations scope, and a setting reaches the popups",
            scoped
                && saved
                && badges.is_empty()
                && on_disk.contains("kind = \"presentations\"")
                && on_disk.contains("fade")
                && assignment.is_some_and(|a| {
                    a.scope
                        == Scope::Presentations(
                            [PresentationKind::Flyout, PresentationKind::Overlay]
                                .into_iter()
                                .collect(),
                        )
                }),
            format!("scoped {scoped}, saved {saved}, {badges:?}"),
        );

        // The original state is saved back.
        self.with(|shell, _, cx| {
            shell.edit_effects(cx, |draft| {
                for kind in PresentationKind::ALL {
                    draft.set_scope_presentation(MOTION, kind, true);
                }
                draft.clear_parameter(MOTION, None, "fade");
            });
        });
        let saved = self.save(false).await;
        let (assignment, badges) =
            self.with(|shell, _, _| (shell.settings.effects().assignment(MOTION), pending(shell)));
        self.check(
            "the original Popup motion state is saved back",
            saved
                && badges.is_empty()
                && assignment.is_some_and(|a| a.scope == all && a.parameters.is_empty()),
            format!("{badges:?}"),
        );
    }

    // -----------------------------------------------------------------------------------------
    // 4. Options
    // -----------------------------------------------------------------------------------------

    async fn options(&mut self) {
        let (initial, initial_effects) = self.with(|shell, _, _| {
            (
                shell.settings.config().baseline().clone(),
                shell.settings.effects().baseline().clone(),
            )
        });
        let Some(touched) = self.option_gestures() else {
            return;
        };
        self.option_save(&touched).await;
        self.option_undo(&touched).await;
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
        let toml = config_text();
        self.check(
            "gloof.toml no longer holds what was added",
            !toml.contains(NEW_BAR) && !toml.contains("literal:UTC"),
            format!("{} bytes", toml.len()),
        );
    }

    /// The gestures of the face, all in the draft: a row of the Dock under `Only this Dock`, a module
    /// through `Add`, the date blocks of `Every Date & time`, a new Status bar renamed, the reserved
    /// band of `All Status bars`, an Effect off for this Dock.
    fn option_gestures(&mut self) -> Option<Touched> {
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
            let _ = crate::carve::options::render(shell, &Selection::new(object), window, cx);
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
            let effects = shell.settings.effects();
            let id = objects::instance_effects(
                effects.draft(),
                effects.baseline(),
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
            "an Effect is turned off for this Dock",
            effect.is_some(),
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

    /// The recap, Save and the restart of the core, what is persisted.
    async fn option_save(&mut self, touched: &Touched) {
        let (count, restart, plumbing, sentences) = self.with(|shell, _, cx| {
            shell.open_recap(cx);
            let recap = shell.settings.recap();
            let plumbing = recap
                .items
                .iter()
                .any(|item| item.group.contains(".toml") || item.sentence.contains(".toml"));
            let sentences: Vec<String> = recap
                .items
                .iter()
                .map(|item| format!("{}: {}", item.group, item.sentence))
                .collect();
            (recap.items.len(), recap.restart, plumbing, sentences)
        });
        self.facts["recap"] = json!(sentences);
        self.check(
            "the recap lists the changes, says the restart, and hides the storage",
            count >= 5 && restart && !plumbing,
            format!("{count} changes, restart {restart}"),
        );

        let pid0 = self.with(|shell, _, _| shell.conn.core_pid);
        let saved = self.save(true).await;
        let pid1 = self.with(|shell, _, _| shell.conn.core_pid);
        self.facts["restarted_core_pid"] = json!(pid1);
        self.check(
            "Save restarts the core, which comes back as another process",
            saved && pid1 != pid0,
            format!("{pid0:?} -> {pid1:?}"),
        );
        if !saved {
            self.finish();
        }

        let here = Target::Instance(ObjectKind::Dock, touched.dock.clone());
        let all_bars = Target::TypeDefaults(ObjectKind::StatusBar);
        let (thickness, bar, module, effect, reserved, banner) = self.with(|shell, _, _| {
            let baseline = shell.settings.config().baseline();
            let effects = shell.settings.effects();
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
                        effects.draft(),
                        effects.baseline(),
                        ObjectKind::Dock,
                        &touched.dock,
                    )
                    .into_iter()
                    .find(|effect| &effect.id == id)
                    .map(|effect| effect.state)
                }),
                shell.settings.saved_option(&all_bars, "reserved"),
                shell.banner.clone(),
            )
        });
        self.check(
            "the replacement core holds the thickness, the new Status bar and the module",
            number(&thickness) == Some(touched.thickness_after) && bar && module,
            format!("thickness {thickness:?}, bar {bar}, module {module}"),
        );
        self.check(
            "the core accepts a reserved band for All Status bars",
            number(&reserved) == Some(RESERVED) && banner.is_none(),
            format!("{reserved:?}, banner {banner:?}"),
        );
        if touched.effect.is_some() {
            self.check(
                "the Effect stays off for this Dock after the restart",
                effect == Some(EffectHere::OffHere),
                format!("{effect:?}"),
            );
        }
        let toml = config_text();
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

    /// Everything back as it was, through the same gestures, and saved.
    async fn option_undo(&mut self, touched: &Touched) {
        let here = Target::Instance(ObjectKind::Dock, touched.dock.clone());
        let defaults = Target::ModuleDefaults("datetime".to_owned());
        let all_bars = Target::TypeDefaults(ObjectKind::StatusBar);
        self.with(|shell, _, cx| {
            let bar = Object::instance(ObjectKind::StatusBar, NEW_BAR);
            // `Remove` is armed by a first press and done by the second.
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
        });
        let saved = self.save(true).await;
        self.check("the undoing is saved, the core comes back", saved, "");
    }

    // -----------------------------------------------------------------------------------------
    // 5. Closing with a draft
    // -----------------------------------------------------------------------------------------

    async fn close_with_draft(&mut self) {
        // A draft of the Theme, previewed.
        self.with(|shell, _, cx| {
            let dock = shell.look_object_selection("dock");
            shell.carve.select(dock);
            shell.preview_status = None;
            shell.look_write(OPACITY, LEFT_OPEN, cx);
            shell.look_commit(OPACITY, cx);
        });
        let open = self.theme_previewing().await;

        // The cross of the window: the recap opens instead, the window stays, the draft stays.
        self.post_close();
        let asked = self
            .wait(Duration::from_secs(5), |shell| {
                shell.close_prompt.is_some() && shell.changes_open
            })
            .await;
        let open_window = self.handle.update(self.cx, |_, _, _| ()).is_ok();
        self.check(
            "closing the window with a draft opens the recap instead, and the window stays",
            open && asked && open_window,
            format!("preview {open}, recap {asked}, window {open_window}"),
        );

        // Cancel (Esc): the window and the draft stay.
        self.with(|shell, window, cx| shell.cancel_close(window, cx));
        let (prompt, dirty, previewing) = self.with(|shell, _, _| {
            (
                shell.close_prompt.is_some() || shell.changes_open,
                shell.settings.has_pending_changes(),
                shell.previews.is_active(),
            )
        });
        self.check(
            "Cancel keeps the window, the draft and its preview",
            !prompt && dirty && previewing,
            format!("prompt {prompt}, draft {dirty}, preview {previewing}"),
        );

        // Discard: the previews end at once, the draft is gone, the window closes. The verdict is
        // written beforehand: the window closing may stop the application.
        self.post_close();
        let asked = self
            .wait(Duration::from_secs(5), |shell| {
                shell.close_prompt.is_some() && shell.changes_open
            })
            .await;
        let ended = self.with(|shell, _, cx| {
            shell.discard_recap(cx);
            (
                shell.settings.pending_changes().is_empty(),
                !shell.previews.is_active(),
                shell.close_prompt.is_none(),
            )
        });
        self.check(
            "Discard in the recap drops the draft, ends the previews and answers the close",
            asked && ended == (true, true, true),
            format!("recap {asked}, (clean, previews ended, prompt answered) {ended:?}"),
        );
        self.flush(self.verdict());
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut closed = false;
        while Instant::now() < deadline {
            if self.handle.update(self.cx, |_, _, _| ()).is_err() {
                closed = true;
                break;
            }
            self.sleep(Duration::from_millis(100)).await;
        }
        self.check("the window closes", closed, "");
        self.finish();
    }
}

fn module_zone(object: &Object) -> objects::Zone {
    match object {
        Object::Module { zone, .. } => *zone,
        _ => objects::Zone::Center,
    }
}
