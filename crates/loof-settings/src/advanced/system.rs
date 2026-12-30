//! The System rows that the core executes: "Start with Windows",
//! "Save a diagnostic bundle", "Repair gloof" and "Reset desktop layout". Settings asks and shows;
//! the core alone writes the Startup shortcut, the remembered choice and the zip, and the core alone
//! diagnoses `current\` and repairs it (`loof_ipc::maintenance`). The repair shows its diagnostic in
//! a dialog before any action; once started, its phase comes back on the `repair` topic, and this
//! window closes when gloof restarts.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement, SharedString, Window, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::{Dialog, DialogKind};
use loof_gpui_kit::toast::ToastKind;
use loof_ipc::maintenance::{
    AutostartStatus, CrashReport, DiagnosticsExported, ExportDiagnostics, RepairDiagnosis,
    RepairPhase, RepairRequest, RepairStatus, SetAutostart, method,
};
use loof_settings_model::nav::{self, ObjectKind};
use loof_settings_model::repair::{self as words, Tone};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::client::CallError;
use crate::model::Link;

/// What the card of the repair dialog takes around its list of findings: padding, title, a
/// description of a few lines, the buttons and a margin above and below.
const REPAIR_CARD_CHROME: f32 = 300.;
/// Zipping the logs takes a moment on a slow disk.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(60);
/// The diagnostic checks the signature of every program file (tens of megabytes to hash).
const DIAGNOSE_TIMEOUT: Duration = Duration::from_secs(30);

/// What the page knows of these rows, for the connected core.
#[derive(Debug, Default)]
pub(crate) struct System {
    /// The core (its process id) the status was asked of: a new core is asked again.
    asked: Option<u32>,
    pub autostart: Option<AutostartStatus>,
    pub autostart_busy: bool,
    pub diagnostics_busy: bool,
    /// Where the repair stands, as the core last said it.
    pub repair: RepairPhase,
    /// The diagnostic is being read.
    pub repair_checking: bool,
    /// The diagnostic shown in the repair dialog, while it is open.
    pub repair_dialog: Option<RepairDiagnosis>,
    /// The shipped layout is being asked of the core (`settings.layout.default`).
    pub layout_asking: bool,
    /// The confirmation of *Reset desktop layout*, while it is open: the shipped surfaces the draft
    /// will get.
    pub reset_confirm: Option<Vec<Value>>,
    /// The crash of the previous core the user has not dismissed yet: Home's banner.
    pub crash: Option<CrashReport>,
    /// The diagnostic bundle saved last from this window: `Email` shows it.
    pub last_bundle: Option<PathBuf>,
}

/// What the "Start with Windows" row shows.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AutostartLine {
    pub on: bool,
    pub usable: bool,
    pub description: String,
    /// Why the switch cannot act, or what switching it does against Windows: the System page says
    /// it in place of its hint. `None` while the switch does what it says.
    pub explanation: Option<String>,
}

const DISABLED_BY_WINDOWS: &str =
    "Turned off in Windows' Startup apps; switching it on here turns it back on.";

pub(super) const AUTOSTART_TEXT: &str = "Open gloof when you sign in to Windows. At sign-in, gloof also restores a taskbar an earlier session left hidden.";

/// The row from the core's status: unknown while the core has not answered, inactive with the
/// reason where this copy cannot manage it.
pub(crate) fn autostart_line(status: Option<&AutostartStatus>, busy: bool) -> AutostartLine {
    let Some(status) = status else {
        return AutostartLine {
            on: false,
            usable: false,
            description: AUTOSTART_TEXT.to_owned(),
            explanation: None,
        };
    };
    if let Some(reason) = &status.unavailable {
        return AutostartLine {
            on: false,
            usable: false,
            description: reason.clone(),
            explanation: Some(reason.clone()),
        };
    }
    let (description, explanation) = if status.disabled_by_windows {
        (
            format!(
                "{AUTOSTART_TEXT}
{DISABLED_BY_WINDOWS}"
            ),
            Some(DISABLED_BY_WINDOWS.to_owned()),
        )
    } else {
        (AUTOSTART_TEXT.to_owned(), None)
    };
    AutostartLine {
        on: status.enabled,
        usable: !busy,
        description,
        explanation,
    }
}

/// `gloof-diagnostics-2026-10-20T21-04-05.zip`, from a UTC timestamp (the core's default name too).
fn default_bundle_name(timestamp: &str) -> String {
    let stamp: String = timestamp
        .chars()
        .take(19)
        .map(|character| if character == ':' { '-' } else { character })
        .collect();
    format!("gloof-diagnostics-{stamp}.zip")
}

/// The user's Desktop, where the save dialog opens.
fn desktop_folder() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath};
    // SAFETY: the shell allocates the returned path; it is copied, then freed.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let folder = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const core::ffi::c_void));
        folder
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from)
    }
}

/// Copies the bundle the core wrote to where the user chose, then removes the core's copy. Only a
/// `gloof-diagnostics-*.zip` of the core's own folder (`%TEMP%\gloof-diagnostics\`) is accepted.
fn place_bundle(written: &Path, chosen: &Path, temp: &Path) -> Result<(), String> {
    let in_folder = written.parent().is_some_and(|folder| {
        loof_profile::install::same_path(folder, &temp.join("gloof-diagnostics"))
    });
    let named = written
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("gloof-diagnostics-") && name.ends_with(".zip"));
    if !in_folder || !named {
        return Err(format!("unexpected bundle {}", written.display()));
    }
    std::fs::copy(written, chosen)
        .map_err(|error| format!("cannot write {}: {error}", chosen.display()))?;
    let _ = std::fs::remove_file(written);
    Ok(())
}

fn call_error_text(error: &CallError) -> String {
    match error {
        CallError::Rejected(rpc) => rpc.message.clone(),
        other => other.to_string(),
    }
}

impl Shell {
    /// Asks the connected core where "Start with Windows" stands, once per core.
    pub(crate) fn refresh_advanced_system(&mut self, cx: &mut Context<Self>) {
        let core = (self.conn.link == Link::Connected)
            .then_some(self.conn.core_pid)
            .flatten();
        if core.is_none() || core == self.advanced.system.asked {
            return;
        }
        self.advanced.system.asked = core;
        self.advanced.system.autostart = None;
        // A new core knows nothing of the previous one's repair: its own phase is asked.
        self.advanced.system.repair = RepairPhase::Idle;
        let repair = self.client.call(method::REPAIR_STATUS, json!({}));
        cx.spawn(async move |this, cx| {
            let outcome = repair.await;
            let _ = this.update(cx, |shell, cx| {
                if let Ok(status) = outcome.map(serde_json::from_value::<RepairStatus>) {
                    if let Ok(status) = status {
                        shell.advanced.system.repair = status.phase;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        let call = self.client.call(method::AUTOSTART, json!({}));
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| shell.adopt_autostart(outcome, cx));
        })
        .detach();
        let call = self.client.call(method::CRASH, json!({}));
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                // `null`, or a core older than the method: no banner.
                shell.advanced.system.crash = outcome
                    .ok()
                    .and_then(|value| serde_json::from_value::<Option<CrashReport>>(value).ok())
                    .flatten();
                cx.notify();
            });
        })
        .detach();
    }

    /// `Dismiss` of Home's crash banner: the core forgets the crash, the banner leaves.
    pub(crate) fn dismiss_crash(&mut self, cx: &mut Context<Self>) {
        if self.advanced.system.crash.take().is_none() {
            return;
        }
        cx.notify();
        let call = self.client.call(method::CRASH_DISMISS, json!({}));
        cx.spawn(async move |this, cx| {
            if let Err(error) = call.await {
                let _ = this.update(cx, |shell, cx| {
                    shell.toast(
                        ToastKind::Error,
                        format!("The crash was not dismissed: {}", call_error_text(&error)),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// `Email` of Home's crash banner: Windows' Share panel with the saved report attached and the
    /// message, for Outlook or any app that takes a file. Without the panel, a prefilled `mailto:`
    /// and the report shown in the Explorer, to attach it by hand.
    pub(crate) fn email_crash_report(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.advanced.system.crash.clone() else {
            return;
        };
        let (now, offset) = crate::updates::clock();
        let bundle = self.advanced.system.last_bundle.clone();
        let file = bundle
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned());
        let version = self
            .conn
            .update
            .as_ref()
            .map(|status| status.current_version.clone())
            .or_else(|| self.conn.core_version.clone());
        if let Some(path) = bundle.as_deref().filter(|path| path.exists()) {
            let subject = crate::crash_report::subject(&report, version.as_deref());
            let text = crate::crash_report::share_text(
                &report,
                version.as_deref(),
                file.as_deref(),
                now,
                offset,
            );
            let shared = crate::share::Shared {
                title: &subject,
                description: file.as_deref().unwrap_or_default(),
                text: &text,
                file: path,
            };
            match crate::share::share_file(self.frame.hwnd(), &shared) {
                Ok(()) => return,
                Err(error) => eprintln!("[loof-settings] Share panel unavailable ({error})"),
            }
        }
        cx.open_url(&crate::crash_report::mailto(
            &report,
            version.as_deref(),
            file.as_deref(),
            now,
            offset,
        ));
        self.reveal_last_bundle(cx);
    }

    /// `GitHub issue` of Home's crash banner: a new public issue, without the report, which can
    /// hold personal details.
    pub(crate) fn github_crash_issue(&mut self, cx: &mut Context<Self>) {
        cx.open_url(crate::crash_report::ISSUES);
    }

    fn reveal_last_bundle(&self, cx: &mut Context<Self>) {
        if let Some(path) = self.advanced.system.last_bundle.as_deref()
            && path.exists()
        {
            cx.reveal_path(path);
        }
    }

    fn adopt_autostart(&mut self, outcome: Result<Value, CallError>, cx: &mut Context<Self>) {
        self.advanced.system.autostart_busy = false;
        match outcome
            .map_err(|error| call_error_text(&error))
            .and_then(|value| {
                serde_json::from_value::<AutostartStatus>(value)
                    .map_err(|error| format!("Unreadable answer: {error}"))
            }) {
            Ok(status) => self.advanced.system.autostart = Some(status),
            Err(text) => {
                // Asked again at the next connection.
                self.advanced.system.asked = None;
                self.toast(ToastKind::Error, format!("Start with Windows: {text}"), cx);
            }
        }
        cx.notify();
    }

    /// The "Start with Windows" switch: applied at once by the core.
    pub(crate) fn set_autostart(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.advanced.system.autostart_busy {
            return;
        }
        self.advanced.system.autostart_busy = true;
        let call = self
            .client
            .call(method::AUTOSTART_SET, json!(SetAutostart { enabled: on }));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| shell.adopt_autostart(outcome, cx));
        })
        .detach();
    }

    /// "Save diagnostic bundle": the system's save dialog on the Desktop, then the core writes the
    /// zip in its own folder and this window copies it where the user chose.
    pub(crate) fn save_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.advanced.system.diagnostics_busy || crate::inert::is_on() {
            return;
        }
        let name = default_bundle_name(&loof_profile::logs::utc_timestamp(SystemTime::now()));
        let receiver = cx.prompt_for_new_path(&desktop_folder().unwrap_or_default(), Some(&name));
        self.advanced.system.diagnostics_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let chosen = match receiver.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |shell, cx| {
                        shell.advanced.system.diagnostics_busy = false;
                        shell.toast(
                            ToastKind::Error,
                            format!("Cannot open the save dialog: {error}"),
                            cx,
                        );
                    });
                    return;
                }
                // Cancelled: nothing was written.
                _ => {
                    let _ = this.update(cx, |shell, cx| {
                        shell.advanced.system.diagnostics_busy = false;
                        cx.notify();
                    });
                    return;
                }
            };
            let Ok(call) = this.update(cx, |shell, _| {
                shell.client.call_with_timeout(
                    method::DIAGNOSTICS_EXPORT,
                    json!(ExportDiagnostics {}),
                    EXPORT_TIMEOUT,
                )
            }) else {
                return;
            };
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                shell.advanced.system.diagnostics_busy = false;
                let saved = outcome
                    .map_err(|error| call_error_text(&error))
                    .and_then(|value| {
                        serde_json::from_value::<DiagnosticsExported>(value)
                            .map_err(|error| format!("Unreadable answer: {error}"))
                    })
                    .and_then(|done| {
                        place_bundle(Path::new(&done.path), &chosen, &std::env::temp_dir())
                            .map(|()| done.files.len())
                    });
                if saved.is_ok() {
                    // A crash waiting on Home now offers to send this report.
                    shell.advanced.system.last_bundle = Some(chosen.clone());
                    if let Some(crash) = shell.advanced.system.crash.as_mut() {
                        crash.saved = true;
                    }
                }
                match saved {
                    Ok(files) => shell.toast(
                        ToastKind::Success,
                        format!(
                            "Diagnostic bundle saved to {} ({files} files). Nothing was sent.",
                            chosen.display()
                        ),
                        cx,
                    ),
                    Err(text) => shell.toast(
                        ToastKind::Error,
                        format!("The diagnostic bundle was not saved: {text}"),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Shell {
    /// "Reset desktop layout": the core gives the layout it ships, which the dialog confirms
    /// before the draft takes it.
    pub(crate) fn ask_reset_layout(&mut self, cx: &mut Context<Self>) {
        if self.advanced.system.layout_asking || crate::inert::is_on() {
            return;
        }
        self.advanced.system.layout_asking = true;
        let call = self
            .client
            .call(loof_ipc::settings::method::LAYOUT_DEFAULT, json!({}));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                shell.advanced.system.layout_asking = false;
                match outcome
                    .map_err(|error| call_error_text(&error))
                    .and_then(|answer| {
                        words::default_layout(&answer)
                            .ok_or_else(|| "Unreadable answer: no layout".to_owned())
                    }) {
                    Ok(layout) => shell.show_reset_dialog(layout, cx),
                    Err(text) => shell.toast(
                        ToastKind::Error,
                        format!("Reset desktop layout: {text}"),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the confirmation on `layout` (also the demonstrations of the captures).
    pub(crate) fn show_reset_dialog(&mut self, layout: Vec<Value>, cx: &mut Context<Self>) {
        self.advanced.system.reset_confirm = Some(layout);
        cx.notify();
    }

    pub(crate) fn close_reset_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.advanced.system.reset_confirm = None;
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// The confirmed reset: the configuration draft takes the shipped layout. Nothing is saved;
    /// Discard undoes it, Save restarts the shell.
    pub(crate) fn reset_desktop_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.advanced.system.reset_confirm.take() else {
            return;
        };
        window.focus(&self.root_focus);
        let mut changed = false;
        self.obj_edit_config(
            |config, _| changed = words::reset_layout(config, &layout),
            cx,
        );
        let text = if changed {
            "Desktop layout reset in your unsaved changes. Save to apply it, Discard to undo."
        } else {
            "Your unsaved changes already have the layout gloof ships."
        };
        self.toast(ToastKind::Info, text, cx);
    }

    /// "Repair gloof": the core reads the diagnostic, which the dialog shows before anything is
    /// done.
    pub(crate) fn open_repair(&mut self, cx: &mut Context<Self>) {
        let system = &self.advanced.system;
        if system.repair_checking || system.repair.is_busy() || crate::inert::is_on() {
            return;
        }
        self.advanced.system.repair_checking = true;
        let call =
            self.client
                .call_with_timeout(method::REPAIR_DIAGNOSE, json!({}), DIAGNOSE_TIMEOUT);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                shell.advanced.system.repair_checking = false;
                match outcome
                    .map_err(|error| call_error_text(&error))
                    .and_then(|value| {
                        serde_json::from_value::<RepairDiagnosis>(value)
                            .map_err(|error| format!("Unreadable answer: {error}"))
                    }) {
                    Ok(diagnosis) => shell.show_repair_dialog(diagnosis, cx),
                    Err(text) => shell.toast(ToastKind::Error, format!("Repair gloof: {text}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the dialog on `diagnosis` (also the demonstrations of the captures).
    pub(crate) fn show_repair_dialog(
        &mut self,
        diagnosis: RepairDiagnosis,
        cx: &mut Context<Self>,
    ) {
        self.advanced.system.repair_dialog = Some(diagnosis);
        cx.notify();
    }

    pub(crate) fn close_repair_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.advanced.system.repair_dialog = None;
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// "Repair and restart": the core repairs and the session stops; its phase follows on the
    /// topic.
    pub(crate) fn start_repair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_repair_dialog(window, cx);
        if self.advanced.system.repair.is_busy() || crate::inert::is_on() {
            return;
        }
        let call = self
            .client
            .call(method::REPAIR_START, json!(RepairRequest {}));
        self.advanced.system.repair = RepairPhase::Downloading { percent: 0 };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                match outcome
                    .map_err(|error| call_error_text(&error))
                    .and_then(|value| {
                        serde_json::from_value::<RepairStatus>(value)
                            .map_err(|error| format!("Unreadable answer: {error}"))
                    }) {
                    // A push on the topic may have overtaken the answer (a refusal right away, a
                    // percentage): only the phase this window assumed is replaced.
                    Ok(status) => {
                        if shell.advanced.system.repair == (RepairPhase::Downloading { percent: 0 })
                        {
                            shell.advanced.system.repair = status.phase;
                        }
                    }
                    Err(message) => {
                        shell.advanced.system.repair = RepairPhase::Failed {
                            message,
                            needs_setup: false,
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A phase the core pushed on the `repair` topic.
    pub(crate) fn adopt_repair_event(&mut self, payload: &Value, cx: &mut Context<Self>) {
        let Ok(status) = serde_json::from_value::<RepairStatus>(payload.clone()) else {
            return;
        };
        if let RepairPhase::Failed { message, .. } = &status.phase
            && !matches!(self.advanced.system.repair, RepairPhase::Failed { .. })
        {
            self.toast(
                ToastKind::Error,
                format!("The repair did not start. {message}."),
                cx,
            );
        }
        self.advanced.system.repair = status.phase;
        cx.notify();
    }

    /// The captures without a core (`LOOF_SETTINGS_GPUI_OFFLINE`): the Troubleshooting part in
    /// view, a repair phase, and the dialog on a diagnostic. `advanced-repair` (the row at rest),
    /// `-damaged`, `-intact` and `-unavailable` (the dialog), `-downloading` and `-failed` (the row),
    /// `-reset` (the confirmation of *Reset desktop layout*, in the Reset and remove part).
    pub(crate) fn apply_repair_demo(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        use loof_ipc::maintenance::{RepairFinding, RepairProblem};
        if !name.starts_with("advanced-repair") {
            return false;
        }
        let checked: Vec<String> = [
            "gloof-core.exe",
            "gloof-gpui-host.exe",
            "gloof-jumplist.exe",
            "gloof-rescue.exe",
            "gloof-settings.exe",
            "Microsoft.WindowsAppRuntime.Bootstrap.dll",
        ]
        .map(str::to_owned)
        .to_vec();
        let diagnosis = |findings: Vec<RepairFinding>| RepairDiagnosis {
            version: "0.2.0-beta.1".into(),
            publisher: Some("Yann Mithieux".into()),
            checked: checked.clone(),
            findings,
            ..RepairDiagnosis::default()
        };
        let damaged = vec![
            RepairFinding {
                file: "gloof-settings.exe".into(),
                problem: RepairProblem::Missing,
            },
            RepairFinding {
                file: "gloof-jumplist.exe".into(),
                problem: RepairProblem::InvalidSignature {
                    status: 0x800B_0003_u32 as i32,
                },
            },
            RepairFinding {
                file: "Microsoft.WindowsAppRuntime.Bootstrap.dll".into(),
                problem: RepairProblem::OtherPublisher {
                    found: None,
                    expected: "Yann Mithieux".into(),
                },
            },
        ];
        match name {
            "advanced-repair-damaged" => self.show_repair_dialog(diagnosis(damaged), cx),
            "advanced-repair-intact" => self.show_repair_dialog(diagnosis(Vec::new()), cx),
            "advanced-repair-unavailable" => self.show_repair_dialog(
                RepairDiagnosis {
                    unavailable: Some(
                        "An update is still being completed: repair gloof after it ends.".into(),
                    ),
                    ..diagnosis(Vec::new())
                },
                cx,
            ),
            // *Reset desktop layout* asks before it edits the draft.
            "advanced-repair-reset" => self.show_reset_dialog(
                vec![
                    serde_json::json!({ "type": "bar", "name": "bar" }),
                    serde_json::json!({ "type": "dock", "name": "dock" }),
                ],
                cx,
            ),
            "advanced-repair-downloading" => {
                self.advanced.system.repair = RepairPhase::Downloading { percent: 42 };
            }
            "advanced-repair-failed" => {
                self.advanced.system.repair = RepairPhase::Failed {
                    message: "No trusted copy of this version could be found. Connect to the Internet and try again, or reinstall gloof with its setup".into(),
                    needs_setup: true,
                };
            }
            _ => {}
        }
        if self.dev.is_none() {
            self.navigate(
                loof_settings_model::route::Route::new(
                    loof_settings_model::route::Element::Advanced,
                ),
                cx,
            );
            // The reset confirmation belongs to the part that removes; the repair, to the tools.
            let part = if name == "advanced-repair-reset" {
                "reset-and-remove"
            } else {
                "troubleshooting"
            };
            // The part opens at once; once the page is laid out, it is brought to the top.
            self.pick_advanced_section(part, None, cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let _ = this.update(cx, |shell, cx| shell.pick_advanced_section(part, None, cx));
            })
            .detach();
        }
        cx.notify();
        true
    }

    /// The setup's page, when no trusted copy of gloof could be found.
    pub(crate) fn open_setup_page(&mut self, cx: &mut Context<Self>) {
        cx.open_url(words::DOWNLOAD_URL);
    }

    /// The repair dialog: the diagnostic, then what can be done about it. Focus on *Cancel*.
    pub(crate) fn repair_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.advanced.system.reset_confirm.is_some() {
            return Some(self.reset_dialog(cx));
        }
        let diagnosis = self.advanced.system.repair_dialog.as_ref()?;
        let t = loof_gpui_kit::tokens::tokens(cx);
        let shown = words::dialog(diagnosis);
        let entity = cx.entity();
        let close = {
            let entity = entity.clone();
            move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |shell, cx| shell.close_repair_dialog(window, cx));
            }
        };
        let mut dialog = Dialog::new("repair-dialog")
            .kind(match shown.tone {
                Tone::Info => DialogKind::Info,
                Tone::Plain => DialogKind::Plain,
            })
            .width(480.)
            .title(shown.title)
            .description(shown.description)
            .on_dismiss({
                let close = close.clone();
                move |window, cx| close(window, cx)
            });
        if let Some(list_title) = shown.list_title {
            let rows = shown.findings.into_iter().map(|(file, problem)| {
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(t.spacing.md))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(t.colors.border_subtle)
                    .child(
                        div()
                            .flex_none()
                            .font_family(t.typography.mono.clone())
                            .text_size(px(t.typography.small))
                            .text_color(t.colors.text_strong)
                            .child(SharedString::from(file)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(t.typography.small))
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(problem)),
                    )
            });
            dialog = dialog.child(
                div()
                    .id("repair-findings")
                    .flex()
                    .flex_col()
                    // A long list scrolls when the window is short (704 x 480 at the least).
                    .max_h(px(crate::layout::dialog_body_max(
                        self.viewport_height.get(),
                        REPAIR_CARD_CHROME,
                    )))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .pb(px(4.))
                            .text_size(px(t.typography.caption))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text)
                            .child(SharedString::from(list_title)),
                    )
                    .children(rows),
            );
        }
        let cancel_label = if shown.confirm.is_some() {
            "Cancel"
        } else {
            "Close"
        };
        dialog = dialog.action(
            Button::new("repair-dialog-close", cancel_label)
                .ghost()
                .on_click(close.clone()),
        );
        if shown.offers_bundle {
            let entity = entity.clone();
            dialog = dialog.action(
                Button::new("repair-dialog-bundle", "Save diagnostic bundle").on_click(
                    move |window, cx| {
                        entity.update(cx, |shell, cx| {
                            shell.close_repair_dialog(window, cx);
                            shell.save_diagnostics(cx);
                        });
                    },
                ),
            );
        }
        if let Some(confirm) = shown.confirm {
            dialog = dialog.action(
                Button::new("repair-dialog-confirm", confirm)
                    .primary()
                    .on_click(move |window, cx| {
                        entity.update(cx, |shell, cx| shell.start_repair(window, cx));
                    }),
            );
        }
        Some(dialog.into_any_element())
    }
}

impl Shell {
    /// The confirmation of *Reset desktop layout*: what is replaced, what it costs, how to undo.
    /// Focus on *Cancel*.
    fn reset_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let config = self.settings.config().draft();
        let objects = [ObjectKind::StatusBar, ObjectKind::Dock]
            .into_iter()
            .map(|kind| nav::object_instances(config, kind).len())
            .sum();
        let entity = cx.entity();
        let close = {
            let entity = entity.clone();
            move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |shell, cx| shell.close_reset_dialog(window, cx));
            }
        };
        Dialog::new("reset-layout-dialog")
            .kind(DialogKind::Plain)
            .width(480.)
            .title(words::RESET_TITLE)
            .description(words::reset_warning(objects))
            .on_dismiss({
                let close = close.clone();
                move |window, cx| close(window, cx)
            })
            .action(
                Button::new("reset-layout-cancel", "Cancel")
                    .ghost()
                    .on_click(close),
            )
            .action(
                Button::new("reset-layout-confirm", words::RESET_CONFIRM)
                    .primary()
                    .icon(loof_gpui_kit::icons::Icon::Restart)
                    .on_click(move |window, cx| {
                        entity.update(cx, |shell, cx| shell.reset_desktop_layout(window, cx));
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_waits_for_the_core_and_explains_where_it_cannot_act() {
        let unknown = autostart_line(None, false);
        assert!(!unknown.on && !unknown.usable);

        let elsewhere = AutostartStatus {
            unavailable: Some("Only gloof installed by its setup can start with Windows.".into()),
            ..AutostartStatus::default()
        };
        let line = autostart_line(Some(&elsewhere), false);
        assert!(!line.usable);
        assert!(line.description.starts_with("Only gloof installed"));
        assert_eq!(line.explanation, Some(line.description.clone()));

        let on = AutostartStatus {
            enabled: true,
            ..AutostartStatus::default()
        };
        assert_eq!(
            autostart_line(Some(&on), false),
            AutostartLine {
                on: true,
                usable: true,
                description: AUTOSTART_TEXT.to_owned(),
                explanation: None,
            }
        );
        // While the core applies a change, the switch holds still.
        assert!(!autostart_line(Some(&on), true).usable);

        let windows_off = AutostartStatus {
            enabled: false,
            disabled_by_windows: true,
            ..AutostartStatus::default()
        };
        let line = autostart_line(Some(&windows_off), false);
        assert!(!line.on && line.usable);
        assert!(line.description.contains("Startup apps"));
        assert_eq!(line.explanation.as_deref(), Some(DISABLED_BY_WINDOWS));
    }

    #[test]
    fn only_the_cores_own_bundle_is_copied_then_removed() {
        let temp = std::env::temp_dir().join(format!("loof-bundle-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        let folder = temp.join("gloof-diagnostics");
        std::fs::create_dir_all(&folder).unwrap();
        let written = folder.join("gloof-diagnostics-2026-10-20T21-04-05.zip");
        std::fs::write(&written, b"zip").unwrap();
        let chosen = temp.join("mine.zip");
        assert_eq!(place_bundle(&written, &chosen, &temp), Ok(()));
        assert_eq!(std::fs::read(&chosen).unwrap(), b"zip");
        assert!(!written.exists());
        // Anything else the answer could name is refused, never copied.
        let elsewhere = temp.join("gloof-diagnostics-x.zip");
        std::fs::write(&elsewhere, b"x").unwrap();
        assert!(place_bundle(&elsewhere, &temp.join("b.zip"), &temp).is_err());
        let other = folder.join("notes.txt");
        std::fs::write(&other, b"x").unwrap();
        assert!(place_bundle(&other, &temp.join("c.zip"), &temp).is_err());
        assert!(!temp.join("b.zip").exists() && !temp.join("c.zip").exists());
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn the_suggested_bundle_name_is_dated_and_safe_for_windows() {
        let name = default_bundle_name("2026-10-20T21:04:05.123Z");
        assert_eq!(name, "gloof-diagnostics-2026-10-20T21-04-05.zip");
        assert!(!name.contains(':'));
    }
}
