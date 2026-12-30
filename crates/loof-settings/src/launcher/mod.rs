//! The controls of the keyboard Launcher's options, which Carve's Launcher face
//! (`carve/options/launcher.rs`) draws in its compact rows. The Launcher page of Settings is gone
//! (4G1): `objects/launcher` resolves into Carve.
//!
//! Five settings of the `[launcher]` table of `gloof.toml`, all live, come from the registry.
//! Two rows are not settings:
//!
//! - **Status** is read-only: what the running core says of the Launcher
//!   (`settings.launcher.status`), asked when the face opens and again after Save.
//! - **History** is an action, applied at once (`settings.launcher.history.clear`).
//!
//! The **Shortcut** control is a field of its own, which listens for a key combination
//! ([`capture`]). A combination reaches the draft only after the core agreed to register it
//! (`settings.launcher.check_shortcut`), so a refused one never reaches Save.
//!
//! While the Launcher is off, the rows that depend on it stay visible but inactive, as the Dock's
//! Auto-hide ones do: their registry `when` decides, not a rule written here.

mod capture;

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, ElementId, Entity, IntoElement, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::interaction::ring;
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::slider::Slider;
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::Tokens;
use loof_ipc::launcher::{CheckShortcutParams, CheckShortcutResult, Status, method};
use loof_settings_model::engine::evaluate_when;
use loof_settings_model::options::{launcher_press_sentence, launcher_shortcut_to_offer};
use loof_settings_model::registry::Param;
use serde_json::{Value, json};

use crate::app::Shell;
use crate::client::CallError;
use crate::kinds::{format_number, split_number};
use crate::kinds_page::read_only;
use crate::model::Link;
use capture::{Capture, Held};

const SHORTCUT: &str = "launcher.shortcut";
const ENABLED: &str = "launcher.enabled";

/// The check and the status are quick; a core that does not answer in this time is not there.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// How long "Cleared" stays on the History button.
const CLEARED_FOR: Duration = Duration::from_millis(2500);
/// A plain Enter or Space the capture just swallowed also reaches the focused Record button: that
/// echo must not press it.
const KEY_ECHO: Duration = Duration::from_millis(150);
/// Right after a restart the core registers the shortcut a moment later: the status is asked
/// again, this many times, while it still says "waiting".
const WAITING_RETRIES: u8 = 6;
const WAITING_RETRY_AFTER: Duration = Duration::from_millis(900);

/// What the page knows of the running Launcher.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Known {
    /// Not asked yet, or the core is gone.
    #[default]
    Unknown,
    Status(Status),
    /// The core did not answer; the reason.
    Failed(String),
}

/// Where the History button stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Forgetting {
    #[default]
    Idle,
    Busy,
    Done,
}

/// The Shortcut field is listening: dropping this stops it.
struct Recording {
    _keys: Subscription,
    _away: Subscription,
}

/// What Carve's Launcher face keeps between two frames.
pub(crate) struct State {
    recording: Option<Recording>,
    /// While listening: what the last keystroke still lacks.
    hint: Option<&'static str>,
    /// The last refusal, shown under the field until the next try.
    problem: Option<String>,
    /// A combination the core is being asked about.
    checking: Option<String>,
    /// Until when a Record press is the echo of a swallowed keystroke.
    echo_until: Option<Instant>,
    status: Known,
    /// The status is a demonstration's: losing the connection, which the demo never had, does not
    /// erase it.
    status_demo: bool,
    /// The status is asked at the next frame (the page opened, a restart went through).
    status_stale: bool,
    status_busy: bool,
    waiting_retries: u8,
    history: Forgetting,
}

impl Default for State {
    fn default() -> Self {
        Self {
            recording: None,
            hint: None,
            problem: None,
            checking: None,
            echo_until: None,
            status: Known::Unknown,
            status_demo: false,
            status_stale: true,
            status_busy: false,
            waiting_retries: 0,
            history: Forgetting::Idle,
        }
    }
}

impl State {
    /// The page is left: nothing keeps listening, and the next visit asks the status again.
    pub(crate) fn leave(&mut self) {
        self.recording = None;
        self.hint = None;
        self.problem = None;
        self.status_stale = true;
        self.waiting_retries = 0;
    }

    /// The core changed (a new snapshot): what it said before is asked again.
    pub(crate) fn expire_status(&mut self) {
        self.status_stale = true;
        self.waiting_retries = 0;
    }

    /// The core is gone: what it said is no longer true.
    pub(crate) fn forget_status(&mut self) {
        if self.status_demo {
            return;
        }
        self.status = Known::Unknown;
        self.status_stale = true;
    }

    /// For the demonstration without a core: shows `status` as if the core had said it.
    pub(crate) fn show_status(&mut self, status: Known) {
        self.status = status;
        self.status_demo = true;
        self.status_stale = false;
    }

    /// For the demonstration without a core: the field shows what it shows while it listens.
    pub(crate) fn show_listening(&mut self, hint: Option<&'static str>, problem: Option<String>) {
        self.hint = hint;
        self.problem = problem;
    }

    #[cfg(test)]
    pub(crate) fn is_listening(&self) -> bool {
        self.recording.is_some()
    }
}

// -------------------------------------------------------------------------------------------------
// What the rows say
// -------------------------------------------------------------------------------------------------

/// How the Status row reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// The shortcut answers.
    Ready,
    /// Nothing is wrong, nothing is running.
    Idle,
    /// The shortcut cannot work.
    Problem,
}

/// The sentence of the Status row, its tone and, when the draft holds Launcher changes the running
/// core does not know yet (`pending`), the note that says so.
pub(crate) fn status_line(
    known: &Known,
    linked: bool,
    pending: bool,
) -> (Tone, String, Option<&'static str>) {
    let (tone, text) = match known {
        Known::Unknown if !linked => (
            Tone::Idle,
            "Connect to the running gloof to read its state.".to_owned(),
        ),
        Known::Unknown => (Tone::Idle, "Reading\u{2026}".to_owned()),
        Known::Failed(reason) => (
            Tone::Problem,
            format!("The state could not be read: {reason}"),
        ),
        Known::Status(status) if !status.enabled => (Tone::Idle, "Off.".to_owned()),
        Known::Status(status) if status.shortcut.is_empty() => (
            Tone::Idle,
            "On, with no shortcut: the Launcher cannot be opened from the keyboard.".to_owned(),
        ),
        Known::Status(status) if status.registered => (
            Tone::Ready,
            format!("Ready. {} opens the Launcher.", status.shortcut),
        ),
        Known::Status(status) => match &status.error {
            Some(error) => (
                Tone::Problem,
                format!("Not active. {}", capture::sentence(error)),
            ),
            None => (
                Tone::Idle,
                format!("Waiting for Windows to accept {}.", status.shortcut),
            ),
        },
    };
    let note = pending.then_some("Shows the running gloof. Save to apply your changes.");
    (tone, text, note)
}

/// The status says the core has not finished: it is asked again shortly.
fn still_waiting(known: &Known) -> bool {
    matches!(known, Known::Status(status)
        if status.enabled && !status.shortcut.is_empty() && !status.registered && status.error.is_none())
}

/// Whether a parameter applies now: its registry `when`, read on the draft. A condition the page
/// cannot read leaves the row active, never silently disabled.
pub(crate) fn applies(param: &Param, value_of: &dyn Fn(&str) -> Option<String>) -> bool {
    match param.when.as_deref().filter(|when| !when.is_empty()) {
        None => true,
        Some(when) => evaluate_when(when, &|id| Ok(value_of(id))).unwrap_or(true),
    }
}

/// What the Shortcut field shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FieldText {
    pub text: String,
    /// The text is a placeholder or an instruction, not the value.
    pub muted: bool,
}

pub(crate) fn field_text(
    value: &str,
    listening: bool,
    hint: Option<&str>,
    checking: Option<&str>,
) -> FieldText {
    let (text, muted) = if let Some(combination) = checking {
        (format!("Checking {combination}\u{2026}"), true)
    } else if listening || hint.is_some() {
        (
            hint.unwrap_or("Press the shortcut, or Esc to cancel")
                .to_owned(),
            true,
        )
    } else if value.is_empty() {
        ("Not set".to_owned(), true)
    } else {
        (value.to_owned(), false)
    };
    FieldText { text, muted }
}

fn element_id(prefix: &str, id: &str) -> ElementId {
    ElementId::from(SharedString::from(format!("{prefix}-{id}")))
}

fn call_error_text(error: &CallError) -> String {
    match error {
        CallError::Rejected(rpc) => rpc.message.clone(),
        other => other.to_string(),
    }
}

// -------------------------------------------------------------------------------------------------
// The controls Carve's Launcher face takes
// -------------------------------------------------------------------------------------------------

impl Shell {
    /// The last refusal of the Shortcut field, shown under it until the next try.
    pub(crate) fn launcher_problem(&self) -> Option<String> {
        self.launcher.problem.clone()
    }

    /// Whether the registry condition of `id` holds on the draft.
    pub(crate) fn launcher_applies(&self, id: &str) -> bool {
        let value_of = |other: &str| self.settings.param_value(other).ok();
        self.settings
            .registry()
            .param(id)
            .is_none_or(|param| applies(param, &value_of))
    }

    /// The Shortcut field and its buttons: the combination (or "Not set"), Record, Clear. The
    /// field takes the room the buttons leave (Carve's single column) and truncates.
    pub(crate) fn shortcut_control(
        &self,
        param: &Param,
        value: &str,
        active: bool,
        entity: &Entity<Shell>,
        t: &Tokens,
    ) -> AnyElement {
        let c = &t.colors;
        let listening = self.launcher.recording.is_some();
        let checking = self.launcher.checking.as_deref();
        let shown = field_text(value, listening, self.launcher.hint, checking);
        let refused = self.launcher.problem.is_some() && !listening;
        let field = div()
            .id(element_id("launcher-field", &param.id))
            .h(px(t.spacing.control_height))
            .flex_1()
            .min_w_0()
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(if listening {
                c.primary_600
            } else if refused {
                c.danger
            } else {
                c.border_subtle
            })
            .bg(c.field_bg)
            .when(listening, |field| field.shadow(vec![ring(c.focus_ring)]))
            .when(!active, |field| field.opacity(0.42))
            .text_size(px(t.typography.body))
            .text_color(if shown.muted {
                c.text_muted
            } else {
                c.text_strong
            })
            .child(
                div()
                    .min_w_0()
                    .ellipsis()
                    .child(SharedString::from(shown.text)),
            );
        let record = {
            let entity = entity.clone();
            Button::new(
                "launcher-record",
                if listening { "Cancel" } else { "Record" },
            )
            .disabled(!active || checking.is_some())
            .on_click(move |window, cx| {
                entity.update(cx, |shell, cx| shell.toggle_shortcut_recording(window, cx));
            })
        };
        // Always there, so that the other buttons keep their place; inactive without a value.
        let clear = {
            let entity = entity.clone();
            Button::new("launcher-clear-shortcut", "Clear")
                .ghost()
                .disabled(!active || value.is_empty() || listening || checking.is_some())
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.clear_shortcut(cx));
                })
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(field)
            .child(record)
            .child(clear)
            .into_any_element()
    }

    /// What the Status row says: its tone, its sentence and the note about a draft the running
    /// core does not know yet. Shared with Carve's Launcher face.
    pub(crate) fn launcher_status_line(&self) -> (Tone, String, Option<&'static str>) {
        let linked = self.conn.link == Link::Connected;
        let pending = self
            .settings
            .pending_changes()
            .iter()
            .any(|change| change.entry == loof_settings_model::Entry::Launcher);
        status_line(&self.launcher.status, linked, pending)
    }

    /// The draft holds Launcher changes the running gloof has not saved.
    fn launcher_pending(&self) -> bool {
        self.settings
            .pending_changes()
            .iter()
            .any(|change| change.entry == loof_settings_model::Entry::Launcher)
    }

    /// `Enable the Launcher` turned on or off. Turned on without a shortcut, it is offered
    /// `Ctrl+Alt+Space`, which reaches the draft once the core agreed to register it, as a recorded
    /// one does; a shortcut the user set is kept.
    pub(crate) fn turn_launcher(&mut self, on: bool, cx: &mut Context<Self>) {
        self.edit_param(ENABLED, if on { "true" } else { "false" }, cx);
        if on {
            let current = self.settings.param_value(SHORTCUT).unwrap_or_default();
            if let Some(offer) = launcher_shortcut_to_offer(&current)
                && self.launcher.checking.is_none()
                && self.launcher.recording.is_none()
            {
                self.check_shortcut(offer.to_owned(), cx);
            }
        }
        self.launcher.expire_status();
        cx.notify();
    }

    /// `Press Ctrl+Alt+Space to open it`, once the Launcher is on with a shortcut that is not
    /// known to fail, and why `Try it` cannot open it now (`None`: it can).
    pub(crate) fn launcher_try_line(&self) -> Option<(String, Option<&'static str>)> {
        let value = |id: &str| self.settings.param_value(id).unwrap_or_default();
        if value(ENABLED) != "true" {
            return None;
        }
        let shortcut = value(SHORTCUT);
        if shortcut.trim().is_empty() {
            return None;
        }
        // A shortcut Windows refused does not open it: the Status row says why.
        if let Known::Status(status) = &self.launcher.status
            && status.shortcut == shortcut
            && status.error.is_some()
        {
            return None;
        }
        let blocked = if self.conn.link != Link::Connected {
            Some("Connect to the running gloof to try it")
        } else if self.previews.is_held() && self.launcher_pending() {
            // `Compare` shows the saved state: the Launcher of the draft is not running.
            Some("Save to try it")
        } else {
            None
        };
        Some((launcher_press_sentence(&shortcut), blocked))
    }

    /// `Try it`: the running gloof opens the Launcher now, as the shortcut would. The draft's
    /// Launcher runs while the draft is previewed (its options are live); when the running one is
    /// still off, it says so.
    pub(crate) fn try_launcher(&mut self, cx: &mut Context<Self>) {
        if self.conn.link != Link::Connected {
            return;
        }
        let call = self
            .client
            .call_with_timeout(method::TOGGLE, json!({}), CALL_TIMEOUT);
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| shell.finish_try_launcher(outcome, cx));
        })
        .detach();
    }

    fn finish_try_launcher(&mut self, outcome: Result<Value, CallError>, cx: &mut Context<Self>) {
        match outcome {
            Ok(answer) if answer.get("opened").and_then(Value::as_bool) == Some(true) => {}
            Ok(_) => self.toast(
                ToastKind::Info,
                "The Launcher did not open: save to try it.",
                cx,
            ),
            Err(error) => self.toast(
                ToastKind::Error,
                format!(
                    "The Launcher did not open: {}",
                    capture::sentence(&call_error_text(&error))
                ),
                cx,
            ),
        }
    }

    /// The History button: its label, whether a press is possible, and whether it just worked.
    pub(crate) fn launcher_history_button(&self) -> (&'static str, bool, bool) {
        let state = self.launcher.history;
        let label = match state {
            Forgetting::Idle => "Clear history",
            Forgetting::Busy => "Clearing\u{2026}",
            Forgetting::Done => "Cleared",
        };
        let usable = state == Forgetting::Idle && self.conn.link == Link::Connected;
        (label, usable, state == Forgetting::Done)
    }

    // ---------------------------------------------------------------------------------------------
    // Shortcut capture
    // ---------------------------------------------------------------------------------------------

    /// "Record" starts listening; pressed again (now "Cancel") it stops.
    pub(crate) fn toggle_shortcut_recording(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .launcher
            .echo_until
            .is_some_and(|until| Instant::now() < until)
        {
            return;
        }
        if self.launcher.recording.is_some() {
            self.stop_shortcut_recording(cx);
            return;
        }
        self.launcher.problem = None;
        self.launcher.hint = None;
        let (weak, here) = (cx.weak_entity(), window.window_handle());
        // Every keystroke goes to the field first: the window's own shortcuts (Tab, Ctrl K, Alt
        // arrows…) must not act on a combination that is being recorded.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != here {
                return;
            }
            let stroke = &event.keystroke;
            let held = Held {
                ctrl: stroke.modifiers.control,
                alt: stroke.modifiers.alt,
                shift: stroke.modifiers.shift,
                win: stroke.modifiers.platform,
            };
            let echo = held == Held::default() && matches!(stroke.key.as_str(), "enter" | "space");
            let capture = capture::interpret(&stroke.key, held);
            // Tab keeps its meaning: the window moves the focus on, the capture ends.
            if capture != Capture::Leave {
                cx.stop_propagation();
            }
            let _ = weak.update(cx, |shell, cx| shell.heard_shortcut_key(capture, echo, cx));
        });
        let away = cx.observe_window_activation(window, |shell, window, cx| {
            if !window.is_window_active() {
                shell.stop_shortcut_recording(cx);
            }
        });
        self.launcher.recording = Some(Recording {
            _keys: keys,
            _away: away,
        });
        cx.notify();
    }

    pub(crate) fn stop_shortcut_recording(&mut self, cx: &mut Context<Self>) {
        self.launcher.recording = None;
        self.launcher.hint = None;
        cx.notify();
    }

    fn heard_shortcut_key(&mut self, capture: Capture, echo: bool, cx: &mut Context<Self>) {
        if echo {
            self.launcher.echo_until = Some(Instant::now() + KEY_ECHO);
        }
        match capture {
            Capture::Ignore => {}
            Capture::Cancel | Capture::Leave => self.stop_shortcut_recording(cx),
            Capture::NeedsModifier => {
                self.launcher.hint = Some("Hold Ctrl, Alt or Shift with the key");
                self.launcher.problem = None;
            }
            Capture::Refused(text) => {
                self.launcher.hint = None;
                self.launcher.problem = Some(text);
            }
            Capture::Combination(text) => {
                self.launcher.recording = None;
                self.launcher.hint = None;
                self.check_shortcut(text, cx);
            }
        }
        cx.notify();
    }

    /// Asks the core whether it can register `text`; only a yes reaches the draft.
    fn check_shortcut(&mut self, text: String, cx: &mut Context<Self>) {
        if self.conn.link != Link::Connected {
            self.launcher.problem =
                Some(format!("{text} was not checked: gloof is not connected."));
            return;
        }
        self.launcher.problem = None;
        self.launcher.checking = Some(text.clone());
        let call = self.client.call_with_timeout(
            method::SETTINGS_CHECK_SHORTCUT,
            json!(CheckShortcutParams {
                shortcut: text.clone()
            }),
            CALL_TIMEOUT,
        );
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                shell.finish_shortcut_check(text, outcome, cx)
            });
        })
        .detach();
    }

    fn finish_shortcut_check(
        &mut self,
        text: String,
        outcome: Result<Value, CallError>,
        cx: &mut Context<Self>,
    ) {
        self.launcher.checking = None;
        let verdict = outcome
            .map_err(|error| call_error_text(&error))
            .and_then(|value| {
                serde_json::from_value::<CheckShortcutResult>(value)
                    .map_err(|error| format!("Unreadable answer: {error}"))
            });
        match verdict {
            Ok(result) if result.ok => {
                self.launcher.problem = None;
                self.edit_param(SHORTCUT, &text, cx);
            }
            Ok(result) => {
                let why = result
                    .error
                    .unwrap_or_else(|| "gloof cannot register this shortcut.".to_owned());
                self.launcher.problem = Some(format!("{text}: {}", capture::sentence(&why)));
            }
            Err(reason) => {
                self.launcher.problem = Some(format!(
                    "{text} could not be checked: {}",
                    capture::sentence(&reason)
                ));
            }
        }
        cx.notify();
    }

    /// "Clear": no shortcut. The key leaves the draft, as the default is an empty text.
    fn clear_shortcut(&mut self, cx: &mut Context<Self>) {
        self.launcher.problem = None;
        self.launcher.hint = None;
        self.edit_param(SHORTCUT, "", cx);
    }

    // ---------------------------------------------------------------------------------------------
    // What the core says and does
    // ---------------------------------------------------------------------------------------------

    /// Asks the running core how the Launcher stands, when the page opens and after a restart.
    pub(crate) fn refresh_launcher_status(&mut self, cx: &mut Context<Self>) {
        let launcher = &mut self.launcher;
        if !launcher.status_stale || launcher.status_busy || self.conn.link != Link::Connected {
            return;
        }
        launcher.status_stale = false;
        launcher.status_busy = true;
        let call = self
            .client
            .call_with_timeout(method::SETTINGS_STATUS, json!({}), CALL_TIMEOUT);
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| shell.adopt_launcher_status(outcome, cx));
        })
        .detach();
    }

    fn adopt_launcher_status(&mut self, outcome: Result<Value, CallError>, cx: &mut Context<Self>) {
        self.launcher.status_busy = false;
        self.launcher.status =
            match outcome
                .map_err(|error| call_error_text(&error))
                .and_then(|value| {
                    serde_json::from_value::<Status>(value)
                        .map_err(|error| format!("Unreadable answer: {error}"))
                }) {
                Ok(status) => Known::Status(status),
                Err(reason) => Known::Failed(reason),
            };
        // A core that has just restarted registers the shortcut a moment after it answers.
        if still_waiting(&self.launcher.status) && self.launcher.waiting_retries < WAITING_RETRIES {
            self.launcher.waiting_retries += 1;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(WAITING_RETRY_AFTER).await;
                let _ = this.update(cx, |shell, cx| {
                    shell.launcher.status_stale = true;
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// "Clear history": the core forgets the launches and the favorites; a short confirmation.
    pub(crate) fn clear_launcher_history(&mut self, cx: &mut Context<Self>) {
        if self.launcher.history != Forgetting::Idle {
            return;
        }
        if self.conn.link != Link::Connected {
            self.toast(
                ToastKind::Error,
                "The history cannot be cleared: gloof is not connected.",
                cx,
            );
            return;
        }
        self.launcher.history = Forgetting::Busy;
        let call =
            self.client
                .call_with_timeout(method::SETTINGS_HISTORY_CLEAR, json!({}), CALL_TIMEOUT);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let done = this
                .update(cx, |shell, cx| shell.finish_clear_history(outcome, cx))
                .unwrap_or(false);
            if done {
                cx.background_executor().timer(CLEARED_FOR).await;
                let _ = this.update(cx, |shell, cx| {
                    shell.launcher.history = Forgetting::Idle;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Returns whether the history was cleared.
    fn finish_clear_history(
        &mut self,
        outcome: Result<Value, CallError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let done = match outcome {
            Ok(_) => {
                self.launcher.history = Forgetting::Done;
                self.toast(ToastKind::Success, "Launcher history cleared.", cx);
                true
            }
            Err(error) => {
                self.launcher.history = Forgetting::Idle;
                self.toast(
                    ToastKind::Error,
                    format!(
                        "The history was not cleared: {}",
                        capture::sentence(&call_error_text(&error))
                    ),
                    cx,
                );
                false
            }
        };
        cx.notify();
        done
    }
}

// -------------------------------------------------------------------------------------------------
// Controls
// -------------------------------------------------------------------------------------------------

/// A closed choice of a few short words as a segmented control (Presentation, Fullscreen apps).
pub(crate) fn segments_control(
    param: &Param,
    value: &str,
    active: bool,
    entity: &Entity<Shell>,
) -> AnyElement {
    let labels = param.value_labels.as_deref().unwrap_or_default();
    let choices = param.values.iter().flatten().map(|option| {
        let label = labels
            .iter()
            .find(|(key, _)| key == option)
            .map_or_else(|| option.clone(), |(_, label)| label.clone());
        Choice::new(option.clone(), label)
    });
    let (entity, id) = (entity.clone(), param.id.clone());
    Segmented::new(element_id("launcher-segmented", &param.id))
        .fill()
        .choices(choices)
        .selected(value.to_owned())
        .disabled(!active)
        .on_select(move |choice, _, cx| {
            entity.update(cx, |shell, cx| shell.edit_param(&id, choice, cx));
        })
        .into_any_element()
}

/// A bounded number as a slider with the `- / value / +` stepper (Width).
pub(crate) fn width_control(
    param: &Param,
    value: &str,
    active: bool,
    entity: &Entity<Shell>,
    t: &Tokens,
) -> AnyElement {
    let (Some(min), Some(max)) = (param.min, param.max) else {
        return read_only(value, "the registry gives no range", t);
    };
    let Some((number, _)) = split_number(value) else {
        return read_only(value, "not a plain number", t);
    };
    let (entity, id) = (entity.clone(), param.id.clone());
    let slider = Slider::new(element_id("launcher-slider", &param.id), number)
        .range(min, max.max(number))
        .step(param.step.unwrap_or(1.))
        .min_track(loof_gpui_kit::slider::ROW_TRACK_MIN)
        .plain_field()
        .field_width(loof_gpui_kit::slider::ROW_FIELD_WIDTH)
        .disabled(!active)
        .on_change(move |next, _, cx| {
            entity.update(cx, |shell, cx| {
                shell.edit_param(&id, &format_number(next), cx)
            });
        });
    match param.unit.as_deref().filter(|unit| !unit.is_empty()) {
        Some(unit) => slider.unit(unit.to_owned()),
        None => slider,
    }
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use loof_settings_model::Registry;

    use super::*;
    use crate::kinds::{KindWidget, widget_for_param};

    const ENABLED: &str = "launcher.enabled";
    const PRESENTATION: &str = "launcher.presentation";
    const WIDTH: &str = "launcher.width";
    const FULLSCREEN: &str = "launcher.fullscreen";
    /// The `launcher.*` parameters of the registry, in the order of Carve's rows.
    const PARAMS: [&str; 5] = [ENABLED, SHORTCUT, PRESENTATION, WIDTH, FULLSCREEN];

    fn registry() -> Registry {
        Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
    }

    fn status(enabled: bool, shortcut: &str, registered: bool, error: Option<&str>) -> Known {
        Known::Status(Status {
            enabled,
            shortcut: shortcut.to_owned(),
            registered,
            error: error.map(str::to_owned),
        })
    }

    #[test]
    fn carve_shows_every_launcher_parameter_of_the_registry_once_in_row_order() {
        let registry = registry();
        let in_registry: Vec<&str> = registry
            .params()
            .iter()
            .filter(|param| param.document == "config" && param.id.starts_with("launcher."))
            .map(|param| param.id.as_str())
            .collect();
        assert_eq!(in_registry.len(), PARAMS.len(), "{in_registry:?}");
        let mut placed = PARAMS.to_vec();
        placed.sort_unstable();
        let mut known = in_registry.clone();
        known.sort_unstable();
        assert_eq!(
            placed, known,
            "a parameter without a row, or a row without one"
        );
        // The order of the brief: Enable, Shortcut, Presentation, Width, Fullscreen apps.
        assert_eq!(
            PARAMS,
            [
                "launcher.enabled",
                "launcher.shortcut",
                "launcher.presentation",
                "launcher.width",
                "launcher.fullscreen"
            ]
        );
    }

    #[test]
    fn every_row_has_the_widget_its_kind_calls_for() {
        let registry = registry();
        let widget = |id: &str| widget_for_param(registry.param(id).unwrap());
        assert_eq!(widget(ENABLED), Some(KindWidget::Switch));
        assert_eq!(widget(PRESENTATION), Some(KindWidget::Choice));
        assert_eq!(widget(FULLSCREEN), Some(KindWidget::Choice));
        assert_eq!(widget(WIDTH), Some(KindWidget::Slider));
        // The shortcut is a text in the document; the page gives it a field that listens.
        assert_eq!(widget(SHORTCUT), Some(KindWidget::TextField));
        // The two segmented rows have a closed list of short labels the registry provides.
        for id in [PRESENTATION, FULLSCREEN] {
            let param = registry.param(id).unwrap();
            let values = param.values.as_deref().unwrap();
            let labels = param.value_labels.as_deref().unwrap();
            assert_eq!(values.len(), 2, "{id}");
            for value in values {
                assert!(labels.iter().any(|(key, _)| key == value), "{id}: {value}");
            }
        }
        // Width has the bounds of the brief, so the slider and the stepper are bounded by them.
        let width = registry.param(WIDTH).unwrap();
        assert_eq!((width.min, width.max), (Some(400.), Some(960.)));
        assert_eq!(width.unit.as_deref(), Some("px"));
    }

    #[test]
    fn every_launcher_setting_applies_live() {
        let registry = registry();
        for id in PARAMS {
            assert_eq!(registry.param(id).unwrap().live, Some(true), "{id}");
        }
    }

    #[test]
    fn the_dependents_follow_the_enable_switch_by_their_registry_condition() {
        let registry = registry();
        let off = |id: &str| (id == ENABLED).then(|| "false".to_owned());
        let on = |id: &str| (id == ENABLED).then(|| "true".to_owned());
        let active = |id: &str, value_of: &dyn Fn(&str) -> Option<String>| {
            applies(registry.param(id).unwrap(), value_of)
        };
        // The switch itself is always usable.
        assert!(active(ENABLED, &off));
        for id in [SHORTCUT, PRESENTATION, WIDTH, FULLSCREEN] {
            assert!(
                !active(id, &off),
                "{id} is inactive while the Launcher is off"
            );
            assert!(active(id, &on), "{id} is active once it is on");
        }
        // A key never written reads as the registry default: off.
        assert!(!active(SHORTCUT, &|_: &str| None));
    }

    #[test]
    fn the_field_shows_the_value_or_what_the_user_should_do() {
        let shown = |value, listening, hint, checking| field_text(value, listening, hint, checking);
        assert_eq!(
            shown("", false, None, None),
            FieldText {
                text: "Not set".into(),
                muted: true
            }
        );
        assert_eq!(
            shown("Ctrl+Alt+Space", false, None, None),
            FieldText {
                text: "Ctrl+Alt+Space".into(),
                muted: false
            }
        );
        // Listening hides the old value: the next combination replaces it.
        assert_eq!(
            shown("Ctrl+Alt+Space", true, None, None).text,
            "Press the shortcut, or Esc to cancel"
        );
        assert_eq!(
            shown("", true, Some("Hold Ctrl, Alt or Shift with the key"), None).text,
            "Hold Ctrl, Alt or Shift with the key"
        );
        assert_eq!(
            shown("", false, None, Some("Ctrl+K")).text,
            "Checking Ctrl+K\u{2026}"
        );
    }

    #[test]
    fn the_status_row_tells_whether_the_shortcut_answers_and_why_not() {
        let line = |known: &Known, linked, pending| status_line(known, linked, pending);
        assert_eq!(
            line(&Known::Unknown, false, false).1,
            "Connect to the running gloof to read its state."
        );
        assert_eq!(line(&Known::Unknown, true, false).1, "Reading\u{2026}");
        assert_eq!(
            line(&status(false, "", false, None), true, false),
            (Tone::Idle, "Off.".into(), None)
        );
        assert_eq!(
            line(&status(true, "", false, None), true, false).1,
            "On, with no shortcut: the Launcher cannot be opened from the keyboard."
        );
        assert_eq!(
            line(&status(true, "Ctrl+Alt+Space", true, None), true, false),
            (
                Tone::Ready,
                "Ready. Ctrl+Alt+Space opens the Launcher.".into(),
                None
            )
        );
        assert_eq!(
            line(
                &status(
                    true,
                    "Ctrl+Alt+K",
                    false,
                    Some("Another program already uses this shortcut.")
                ),
                true,
                false
            ),
            (
                Tone::Problem,
                "Not active. Another program already uses this shortcut.".into(),
                None
            )
        );
        assert_eq!(
            line(&status(true, "Ctrl+Alt+K", false, None), true, false),
            (
                Tone::Idle,
                "Waiting for Windows to accept Ctrl+Alt+K.".into(),
                None
            )
        );
        assert_eq!(
            line(&Known::Failed("timed out".into()), true, false).0,
            Tone::Problem
        );
        // A draft the core has not seen is said, so "Ready" is not read as the draft's state.
        assert!(
            line(&status(false, "", false, None), true, true)
                .2
                .is_some()
        );
    }

    #[test]
    fn only_a_shortcut_still_being_registered_is_asked_again() {
        assert!(still_waiting(&status(true, "Ctrl+Alt+K", false, None)));
        assert!(!still_waiting(&status(true, "Ctrl+Alt+K", true, None)));
        assert!(!still_waiting(&status(
            true,
            "Ctrl+Alt+K",
            false,
            Some("Another program already uses this shortcut.")
        )));
        assert!(!still_waiting(&status(false, "Ctrl+Alt+K", false, None)));
        assert!(!still_waiting(&status(true, "", false, None)));
        assert!(!still_waiting(&Known::Unknown));
    }

    #[test]
    fn leaving_the_page_stops_the_capture_and_asks_the_status_again() {
        let mut state = State {
            status: status(true, "Ctrl+Alt+K", true, None),
            status_stale: false,
            ..State::default()
        };
        state.show_listening(Some("Hold Ctrl, Alt or Shift with the key"), None);
        state.leave();
        assert!(!state.is_listening());
        assert!(state.hint.is_none() && state.problem.is_none());
        assert!(state.status_stale);
        // Losing the core makes what it said unknown.
        state.forget_status();
        assert_eq!(state.status, Known::Unknown);
        // A demonstration's status, which never had a core, stays.
        state.show_status(status(true, "Ctrl+Alt+K", true, None));
        state.forget_status();
        assert_ne!(state.status, Known::Unknown);
    }
}
