//! "Start with Windows": the logon entry `Startup\gloof.lnk` of the public install.
//!
//! The setup creates the entry (Velopack `--shortcuts …,Startup`, `package.ps1`): gloof starts with
//! Windows by default, because a shell left out of a session would leave the taskbar auto-hidden
//! until its next launch (owner decision of 2026-10-05, confirmed 2026-10-20). Settings shows and
//! changes it (`settings.system.autostart*`); this module is the only writer. One mechanism: the
//! shortcut, never a `Run` key beside it.
//!
//! - **State** is Windows' own: the shortcut exists and Windows' Startup apps switch (Task Manager,
//!   `Explorer\StartupApproved\StartupFolder`) has not turned it off.
//! - **On** creates the shortcut to `current\gloof-core.exe` and clears Windows' "disabled" mark.
//! - **Off** removes the shortcut and remembers the choice in the durable root
//!   (`%APPDATA%\gloof\startup.json`), which neither an update nor a new setup touches. A setup
//!   creates the shortcut again whatever the user chose, and the order of Velopack's shortcut pass
//!   and of our hooks is not established, so the choice is re-applied by the install and update
//!   hooks **and** at each start of the core. Only "off" is remembered: a shortcut the user removed
//!   in Explorer is never brought back.
//! - Only the public install, in the default profile, owns the entry: the disposable identity, the
//!   daily installation and development builds report why they cannot (the daily installation's own
//!   `Startup\gloof.lnk` belongs to that one).

use std::path::{Path, PathBuf};

use loof_ipc::RpcError;
use loof_ipc::maintenance::{AutostartStatus, SetAutostart, method};
use loof_profile::install::{CORE_EXE, STARTUP_SHORTCUT_FILE};
use serde_json::Value;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegDeleteKeyValueW, RegGetValueW,
};
use windows::core::HSTRING;

/// Where Windows' Startup apps switch keeps one value per shortcut of the Startup folder, named
/// after the shortcut file.
const STARTUP_APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";
/// The remembered choice, in the profile's durable root.
const CHOICE_FILE: &str = "startup.json";
const DESCRIPTION: &str = "gloof";

/// Whether the running copy owns the logon entry, or why not (for the user).
fn availability(
    exe: &Path,
    local_app_data: &Path,
    default_profile: bool,
) -> Result<PathBuf, String> {
    let Some(current) = crate::rescue_shortcut::public_current_dir(exe, local_app_data) else {
        let place = exe
            .parent()
            .map(|directory| format!("\nThis copy runs from {}.", directory.display()))
            .unwrap_or_default();
        return Err(format!(
            "Only gloof installed by its setup can start with Windows.{place}"
        ));
    };
    if !default_profile {
        return Err("Only the default profile of gloof starts with Windows.".to_owned());
    }
    Ok(current.to_path_buf())
}

fn running_availability() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let local = dirs::data_local_dir().ok_or("The local application data folder is unknown.")?;
    let default_profile = loof_profile::Profile::current()
        .is_ok_and(|profile| *profile == loof_profile::Profile::DEFAULT && !profile.is_candidate());
    availability(&exe, &local, default_profile)
}

/// Windows' Startup apps switch: the first byte of the value is even when enabled (`02`, `06`),
/// odd when the user turned the entry off (`03`, `07`). An absent value means enabled.
fn disabled_by_flag(value: Option<&[u8]>) -> bool {
    value
        .and_then(|bytes| bytes.first())
        .is_some_and(|first| first & 1 == 1)
}

/// The remembered choice: `Some(false)` when the user turned gloof off from Settings.
fn parse_choice(text: &str) -> Option<bool> {
    serde_json::from_str::<Value>(text).ok()?["start_with_windows"].as_bool()
}

fn choice_text(enabled: bool) -> String {
    format!("{}\n", serde_json::json!({ "start_with_windows": enabled }))
}

/// What the re-application does with the shortcut: only a remembered "off" acts.
fn must_remove(choice: Option<bool>, present: bool) -> bool {
    choice == Some(false) && present
}

fn shortcut_path() -> Option<PathBuf> {
    loof_winsys::launch::startup_folder().map(|folder| folder.join(STARTUP_SHORTCUT_FILE))
}

fn choice_path() -> Option<PathBuf> {
    loof_profile::Profile::DEFAULT
        .roaming_dir()
        .map(|root| root.join(CHOICE_FILE))
}

fn read_choice() -> Option<bool> {
    parse_choice(&std::fs::read_to_string(choice_path()?).ok()?)
}

fn approved_value() -> Option<Vec<u8>> {
    let key = HSTRING::from(STARTUP_APPROVED_KEY);
    let name = HSTRING::from(STARTUP_SHORTCUT_FILE);
    let mut size = 0u32;
    // SAFETY: valid strings; a size query, then a read into a buffer of that size.
    unsafe {
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        );
        if status != ERROR_SUCCESS || size == 0 || size > 1024 {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_BINARY,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        );
        (status == ERROR_SUCCESS).then(|| {
            bytes.truncate(size as usize);
            bytes
        })
    }
}

/// Clears Windows' "disabled" mark: an absent value is an enabled entry.
fn clear_approved_value() -> Result<(), String> {
    // SAFETY: valid strings; deletes one value of a key of the current user.
    let status = unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(STARTUP_APPROVED_KEY),
            &HSTRING::from(STARTUP_SHORTCUT_FILE),
        )
    };
    if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!(
            "Windows' Startup apps switch is not writable ({status:?})"
        ))
    }
}

/// Whether the running copy owns the logon entry: the public install, in the default profile.
pub fn owned_here() -> bool {
    running_availability().is_ok()
}

/// What Windows will do at the next logon.
pub fn status() -> AutostartStatus {
    let current = match running_availability() {
        Ok(current) => current,
        Err(reason) => {
            return AutostartStatus {
                unavailable: Some(reason),
                ..AutostartStatus::default()
            };
        }
    };
    let owned = shortcut_path().is_some_and(|lnk| starts_installation(&lnk, &current));
    let (enabled, disabled_by_windows) = entry_state(owned, approved_value().as_deref());
    AutostartStatus {
        unavailable: None,
        enabled,
        disabled_by_windows,
    }
}

/// `(enabled, disabled_by_windows)` of the entry: only a shortcut that starts this installation
/// counts, whatever its name.
fn entry_state(owned: bool, flag: Option<&[u8]>) -> (bool, bool) {
    let disabled_by_windows = owned && disabled_by_flag(flag);
    (owned && !disabled_by_windows, disabled_by_windows)
}

/// Writes the shortcut on a short-lived thread of its own: the shell link needs COM, which the
/// calling thread (the WebSocket server, a hook) must not have to initialize.
fn create_shortcut(lnk: &Path, current: &Path) -> Result<(), String> {
    let (lnk, current) = (lnk.to_path_buf(), current.to_path_buf());
    std::thread::spawn(move || {
        crate::rescue_shortcut::initialize_com();
        let core = current.join(CORE_EXE);
        if let Some(folder) = lnk.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("cannot create {}: {error}", folder.display()))?;
        }
        loof_winsys::launch::create_shortcut(
            &lnk.to_string_lossy(),
            &core.to_string_lossy(),
            &current.to_string_lossy(),
            DESCRIPTION,
            &core.to_string_lossy(),
        )
    })
    .join()
    .map_err(|_| "the shortcut writer stopped unexpectedly".to_owned())?
}

fn remove_shortcut(lnk: &Path) -> Result<(), String> {
    match std::fs::remove_file(lnk) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot remove {}: {error}", lnk.display())),
    }
}

/// Applies the user's choice from Settings, then remembers it.
pub fn set(enabled: bool) -> Result<AutostartStatus, String> {
    let current = running_availability()?;
    let lnk = shortcut_path().ok_or("The Startup folder is unavailable.")?;
    let choice = choice_path().ok_or("The gloof data folder is unavailable.")?;
    if enabled {
        if !starts_installation(&lnk, &current) {
            if lnk.is_file() {
                // Same file name as the daily installation's entry: never overwrite it.
                return Err("The Startup entry belongs to another gloof installation.".to_owned());
            }
            create_shortcut(&lnk, &current)?;
        }
        clear_approved_value()?;
        // Back to the default: nothing to re-apply after an update or a setup.
        match std::fs::remove_file(&choice) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("cannot forget the choice: {error}")),
        }
    } else {
        if let Some(folder) = choice.parent() {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        std::fs::write(&choice, choice_text(false))
            .map_err(|error| format!("cannot remember the choice: {error}"))?;
        if starts_installation(&lnk, &current) {
            remove_shortcut(&lnk)?;
        }
    }
    crate::diagnostics::record(
        "autostart_set",
        serde_json::json!({ "start_with_windows": enabled }),
    );
    Ok(status())
}

/// Re-applies a remembered "off" after the setup or an update recreated the shortcut: from the
/// install and update hooks, and at each start of the core. Failures are reported, never fatal.
pub fn reapply_choice() {
    let Ok(current) = running_availability() else {
        return;
    };
    let Some(lnk) = shortcut_path() else {
        return;
    };
    if must_remove(read_choice(), starts_installation(&lnk, &current)) {
        match remove_shortcut(&lnk) {
            Ok(()) => eprintln!("[loof-core] Start with Windows stays off: Startup entry removed"),
            Err(error) => eprintln!("[loof-core] Start with Windows: {error}"),
        }
    }
}

/// The shortcut's target is the core of this installation's `current\` folder.
fn points_into(target: Option<&str>, current: &Path) -> bool {
    target
        .map(Path::new)
        .and_then(Path::parent)
        .is_some_and(|folder| loof_profile::install::same_path(folder, current))
}

/// Removes the logon entry from the before-uninstall hook, when it starts this installation: the
/// daily installation's entry of the same name is left alone. Velopack removes the
/// entry it created; this covers the one Settings recreated.
pub fn remove_for_uninstall() {
    let Ok(current) = running_availability() else {
        return;
    };
    let Some(lnk) = shortcut_path() else {
        return;
    };
    if starts_installation(&lnk, &current)
        && let Err(error) = remove_shortcut(&lnk)
    {
        eprintln!("[loof-core] Startup entry not removed: {error}");
    }
}

/// The shortcut exists and its target is the core of `current\`: the daily installation's entry of
/// the same name is not ours. The shell link needs COM, so it is read on a
/// short-lived thread of its own.
fn starts_installation(lnk: &Path, current: &Path) -> bool {
    if !lnk.is_file() {
        return false;
    }
    let lnk = lnk.to_path_buf();
    let resolved = std::thread::spawn(move || {
        crate::rescue_shortcut::initialize_com();
        loof_winsys::launch::resolve_shortcut(&lnk.to_string_lossy())
    })
    .join()
    .ok()
    .flatten();
    points_into(resolved.as_deref(), current)
}

/// `settings.system.autostart*` from the Settings connection.
pub fn handle_command(method: &str, params: &Value) -> Result<Value, RpcError> {
    let refused = |message: String| RpcError {
        code: -32000,
        message,
    };
    let status = match method {
        method::AUTOSTART => status(),
        method::AUTOSTART_SET => {
            let request: SetAutostart =
                serde_json::from_value(params.clone()).map_err(|error| RpcError {
                    code: -32602,
                    message: format!("invalid params: {error}"),
                })?;
            set(request.enabled).map_err(refused)?
        }
        _ => return Err(refused(format!("unknown method {method}"))),
    };
    serde_json::to_value(status).map_err(|error| refused(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: &str = r"C:\Users\u\AppData\Local";

    fn available(exe: &str, default_profile: bool) -> Result<PathBuf, String> {
        availability(Path::new(exe), Path::new(LOCAL), default_profile)
    }

    #[test]
    fn only_the_public_install_in_the_default_profile_owns_the_entry() {
        assert_eq!(
            available(
                r"C:\Users\u\AppData\Local\gloof\current\gloof-core.exe",
                true
            ),
            Ok(PathBuf::from(r"C:\Users\u\AppData\Local\gloof\current"))
        );
        let profile = available(
            r"C:\Users\u\AppData\Local\gloof\current\gloof-core.exe",
            false,
        );
        assert!(profile.unwrap_err().contains("default profile"));
        for exe in [
            r"C:\Users\u\AppData\Local\gloof.velopack-probe\current\gloof-core.exe",
            r"C:\Users\u\AppData\Local\gloof-daily\bin\gloof-core.exe",
            r"D:\src\loof\x\target\release\gloof-core.exe",
            r"D:\gloof\current\gloof-core.exe",
        ] {
            let reason = available(exe, true).unwrap_err();
            assert!(
                reason.starts_with("Only gloof installed by its setup"),
                "{exe}"
            );
            assert!(reason.contains("This copy runs from"), "{exe}");
        }
    }

    #[test]
    fn windows_startup_switch_is_off_when_its_first_byte_is_odd() {
        assert!(!disabled_by_flag(None));
        assert!(!disabled_by_flag(Some(&[])));
        assert!(!disabled_by_flag(Some(&[
            0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ])));
        assert!(!disabled_by_flag(Some(&[0x06, 0, 0])));
        assert!(disabled_by_flag(Some(&[0x03, 0x1f, 0x7a])));
        assert!(disabled_by_flag(Some(&[0x07])));
    }

    #[test]
    fn only_a_remembered_off_removes_the_shortcut() {
        assert!(must_remove(Some(false), true));
        assert!(!must_remove(Some(false), false));
        // Turned on again, or never chosen: a shortcut the user removed stays removed, one the
        // setup created stays.
        assert!(!must_remove(Some(true), true));
        assert!(!must_remove(None, true));
        assert!(!must_remove(None, false));
    }

    #[test]
    fn the_uninstaller_removes_only_an_entry_that_starts_this_installation() {
        let current = Path::new(r"C:\Users\u\AppData\Local\gloof\current");
        assert!(points_into(
            Some(r"C:\Users\u\AppData\Local\gloof\current\gloof-core.exe"),
            current
        ));
        assert!(points_into(
            Some(r"c:\users\u\appdata\local\GLOOF\current\gloof-core.exe"),
            current
        ));
        // The daily installation's entry has the same file name.
        assert!(!points_into(
            Some(r"C:\Users\u\AppData\Local\gloof-daily\bin\gloof-core.exe"),
            current
        ));
        assert!(!points_into(None, current));
    }

    #[test]
    fn a_startup_entry_of_another_installation_is_neither_enabled_nor_removed() {
        // Not ours: reported as absent, even when Windows would run it.
        assert_eq!(entry_state(false, None), (false, false));
        assert_eq!(entry_state(false, Some(&[0x03])), (false, false));
        assert_eq!(entry_state(true, None), (true, false));
        assert_eq!(entry_state(true, Some(&[0x02])), (true, false));
        assert_eq!(entry_state(true, Some(&[0x03])), (false, true));
        // And a remembered "off" does not remove it.
        assert!(!must_remove(Some(false), false));
    }

    #[test]
    fn only_a_real_shortcut_into_this_installation_is_ours() {
        let root = std::env::temp_dir().join(format!("gloof-autostart-{}", std::process::id()));
        let (current, other) = (root.join("gloof").join("current"), root.join("gloof-daily"));
        std::fs::create_dir_all(&current).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let (ours, theirs) = (root.join("ours.lnk"), root.join("theirs.lnk"));
        create_shortcut(&ours, &current).unwrap();
        create_shortcut(&theirs, &other).unwrap();
        assert!(starts_installation(&ours, &current));
        assert!(!starts_installation(&theirs, &current));
        assert!(!starts_installation(&root.join("missing.lnk"), &current));
        // Left in place by a refused removal.
        assert!(theirs.is_file());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_choice_round_trips_and_garbage_is_no_choice() {
        assert_eq!(parse_choice(&choice_text(false)), Some(false));
        assert_eq!(parse_choice(&choice_text(true)), Some(true));
        assert_eq!(parse_choice(""), None);
        assert_eq!(parse_choice("{}"), None);
        assert_eq!(parse_choice(r#"{ "start_with_windows": "no" }"#), None);
    }

    #[test]
    fn this_test_binary_reports_why_it_cannot_start_with_windows() {
        // Runs from target\: never the public installation, whatever the machine has.
        let status = status();
        assert!(status.unavailable.is_some());
        assert!(!status.enabled);
        assert!(set(false).is_err());
        assert!(handle_command(method::AUTOSTART_SET, &serde_json::json!({})).is_err());
        let answer = handle_command(method::AUTOSTART, &serde_json::json!({})).unwrap();
        assert_eq!(answer["enabled"], false);
    }
}
