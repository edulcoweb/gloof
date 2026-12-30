//! What the core does about a crash of the one before it.
//!
//! The UI host saw the previous core die, wrote the crash down in the profile's log folder
//! ([`loof_profile::crashes`]) and started this core again, unless it crashed too often. At the start,
//! this core:
//! - records it once in `shell-incidents.jsonl` (`core_crashed`), so the diagnostic bundle says it;
//! - shows a Windows toast, a few seconds after it is up: `Report` opens Settings on Home, where the
//!   banner offers to save the report and to send it (by email, or described in a GitHub issue), `Dismiss` closes it.
//!
//! Settings reads the crash ([`method::CRASH`]) and forgets it ([`method::CRASH_DISMISS`]). A saved
//! diagnostic bundle marks it saved ([`mark_saved`]): the banner then offers to send it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use loof_ipc::RpcError;
use loof_ipc::maintenance::{CrashReport, method};
use loof_profile::crashes::{self, Pending};
use loof_winsys::toast::{self, ToastAction};
use serde_json::{Value, json};

/// How long the core is up before the toast: the shell is back, so the toast is not lost in the
/// start.
const SETTLE: Duration = Duration::from_secs(8);
/// The protocol `Report` activates: Settings on Home, where the banner is.
const SCHEME: &str = "gloof-report";
/// The route of Settings the protocol opens.
const ROUTE_ARGUMENT: &str = "--route=overview";
/// The title of the toast, and of the banner of Home.
pub(crate) const TITLE: &str = "gloof stopped unexpectedly";

/// Never in a test build: a test must neither read nor clear the real profile's pending crash.
fn folder() -> Option<PathBuf> {
    if cfg!(test) {
        None
    } else {
        loof_profile::logs::dir()
    }
}

/// The report Settings shows for a pending crash.
fn report(pending: &Pending) -> CrashReport {
    CrashReport {
        unix_ms: pending.unix_ms,
        exit_code: format!("{:#010X}", pending.exit_code).replacen("0X", "0x", 1),
        in_window: pending.in_window,
        gave_up: pending.gave_up,
        saved: pending.saved,
    }
}

/// What the toast says.
pub(crate) fn toast_body(pending: &Pending) -> String {
    let first = if pending.gave_up {
        format!(
            "It stopped {} times in ten minutes and was not started again.",
            pending.in_window
        )
    } else {
        "It started again on its own.".to_owned()
    };
    format!("{first} A report helps fix it; nothing is sent without you.")
}

/// Takes the pending crash in, once: an incident in the journal, then the toast. Never blocks the
/// start and never fails it.
pub(crate) fn spawn() {
    let Some(dir) = folder() else {
        return;
    };
    let Some(mut pending) = crashes::read_pending(&dir) else {
        return;
    };
    if pending.notified {
        return;
    }
    crate::diagnostics::record(
        "core_crashed",
        json!({
            "exit_code": report(&pending).exit_code,
            "crashed_unix_ms": pending.unix_ms,
            "in_window": pending.in_window,
            "gave_up": pending.gave_up,
        }),
    );
    pending.notified = true;
    if let Err(error) = crashes::write_pending(&dir, &pending) {
        eprintln!("[loof-core] crash notice: not marked as told ({error})");
    }
    let spawned = std::thread::Builder::new()
        .name("crash-notice".to_owned())
        .spawn(move || {
            std::thread::sleep(SETTLE);
            show(&pending);
        });
    if let Err(error) = spawned {
        eprintln!("[loof-core] crash notice: the notification thread did not start ({error})");
    }
}

fn show(pending: &Pending) {
    let command = match crate::control_tray::settings_executable_path() {
        Ok(path) => toast::protocol_command(&path, ROUTE_ARGUMENT),
        Err(error) => {
            eprintln!("[loof-core] crash notice: Settings was not found ({error})");
            return;
        }
    };
    // SAFETY: apartment initialization of this thread, before the WinRT calls; an existing
    // apartment is kept.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    let uri = format!("{SCHEME}:home");
    let result = toast::show_with_actions(
        TITLE,
        &toast_body(pending),
        Some(&uri),
        &[
            ToastAction::Protocol {
                label: "Report",
                uri: &uri,
            },
            ToastAction::Dismiss { label: "Dismiss" },
        ],
        Some((SCHEME, "gloof Settings", &command)),
    );
    if let Err(error) = result {
        eprintln!("[loof-core] crash notice: the notification was not shown ({error})");
    }
}

/// A diagnostic bundle was saved: the pending crash, if any, now offers to send it.
pub(crate) fn mark_saved() {
    let Some(dir) = folder() else {
        return;
    };
    mark_saved_in(&dir);
}

fn mark_saved_in(dir: &Path) {
    if let Some(mut pending) = crashes::read_pending(dir)
        && !pending.saved
    {
        pending.saved = true;
        if let Err(error) = crashes::write_pending(dir, &pending) {
            eprintln!("[loof-core] crash notice: the saved report was not kept ({error})");
        }
    }
}

/// [`method::CRASH`] and [`method::CRASH_DISMISS`], for Settings.
pub(crate) fn handle_command(method_name: &str, _params: &Value) -> Result<Value, RpcError> {
    let dir = folder();
    match method_name {
        method::CRASH => Ok(dir
            .as_deref()
            .and_then(crashes::read_pending)
            .map(|pending| report(&pending))
            .map_or(Value::Null, |report| json!(report))),
        method::CRASH_DISMISS => {
            if let Some(dir) = dir {
                crashes::clear_pending(&dir).map_err(|error| RpcError {
                    code: -32000,
                    message: format!("The crash was not dismissed: {error}"),
                })?;
            }
            Ok(Value::Null)
        }
        other => Err(RpcError {
            code: -32601,
            message: format!("unknown method: {other}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(gave_up: bool) -> Pending {
        Pending {
            unix_ms: 1_794_841_969_231,
            exit_code: 0xC000_0374,
            gave_up,
            in_window: if gave_up { 3 } else { 1 },
            notified: false,
            saved: false,
        }
    }

    #[test]
    fn the_report_writes_the_code_as_windows_does() {
        let report = report(&pending(false));
        assert_eq!(report.exit_code, "0xC0000374");
        assert_eq!(report.in_window, 1);
        assert!(!report.gave_up && !report.saved);
    }

    #[test]
    fn the_toast_says_whether_gloof_started_again() {
        assert_eq!(
            toast_body(&pending(false)),
            "It started again on its own. A report helps fix it; nothing is sent without you."
        );
        assert_eq!(
            toast_body(&pending(true)),
            "It stopped 3 times in ten minutes and was not started again. A report helps fix it; \
             nothing is sent without you."
        );
    }

    #[test]
    fn a_saved_bundle_marks_the_crash_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("loof-crash-notice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // No crash: nothing is written.
        mark_saved_in(&dir);
        assert_eq!(crashes::read_pending(&dir), None);
        crashes::write_pending(&dir, &pending(false)).unwrap();
        mark_saved_in(&dir);
        assert!(crashes::read_pending(&dir).unwrap().saved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_two_crash_methods_are_answered() {
        assert!(handle_command("settings.system.crash.other", &json!({})).is_err());
    }
}
