//! Global Windows shell actions.
//!
//! The public API stays safe and does not expose Win32 types. The Windows button on a surface calls
//! [`open_start_menu`], which injects a complete left Windows key press through the documented
//! `SendInput` API.

use std::mem::size_of;
use std::path::Path;
use std::process::Command;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_NOT_ALL_ASSIGNED, ERROR_SUCCESS, GetLastError, HANDLE, LUID, SetLastError,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, ExitWindowsEx, LockWorkStation,
    SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_APPLICATION, SHTDN_REASON_MINOR_OTHER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_A, VK_LWIN, VK_VOLUME_DOWN, VK_VOLUME_UP,
};

/// Closed vocabulary of operating-system actions exposed by the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemAction {
    Lock,
    Sleep,
    SignOut,
    Restart,
    Shutdown,
}

struct ShutdownPrivilege {
    token: HANDLE,
    previous: TOKEN_PRIVILEGES,
}

impl Drop for ShutdownPrivilege {
    fn drop(&mut self) {
        // SAFETY: `token` remains open until the end of this method and `previous` is the exact
        // state returned by AdjustTokenPrivileges for this token.
        unsafe {
            let _ = AdjustTokenPrivileges(self.token, false, Some(&self.previous), 0, None, None);
            let _ = CloseHandle(self.token);
        }
    }
}

fn enable_shutdown_privilege() -> Result<ShutdownPrivilege, String> {
    let mut token = HANDLE::default();
    // SAFETY: the current-process pseudo handle is valid and `token` is a writable out parameter.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    }
    .map_err(|error| format!("OpenProcessToken failed: {error}"))?;

    let result = (|| {
        let mut luid = LUID::default();
        // SAFETY: `SE_SHUTDOWN_NAME` is a static null-terminated privilege name and `luid` is a
        // writable out parameter.
        unsafe { LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut luid) }
            .map_err(|error| format!("LookupPrivilegeValueW failed: {error}"))?;
        let requested = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let mut previous = TOKEN_PRIVILEGES::default();
        let mut previous_len = 0u32;
        // AdjustTokenPrivileges may return success while reporting ERROR_NOT_ALL_ASSIGNED through
        // GetLastError, so clear the thread value immediately before the call and inspect it after.
        // SAFETY: both privilege structures are valid for the duration of the call.
        unsafe {
            SetLastError(ERROR_SUCCESS);
            AdjustTokenPrivileges(
                token,
                false,
                Some(&requested),
                size_of::<TOKEN_PRIVILEGES>() as u32,
                Some(&mut previous),
                Some(&mut previous_len),
            )
        }
        .map_err(|error| format!("AdjustTokenPrivileges failed: {error}"))?;
        let status = unsafe { GetLastError() };
        if status == ERROR_NOT_ALL_ASSIGNED {
            return Err("the process token does not hold SeShutdownPrivilege".to_string());
        }
        if status != ERROR_SUCCESS {
            return Err(format!(
                "AdjustTokenPrivileges returned Win32 error {}",
                status.0
            ));
        }
        Ok(ShutdownPrivilege { token, previous })
    })();

    if result.is_err() {
        // SAFETY: OpenProcessToken succeeded, so `token` is an owned kernel handle.
        unsafe {
            let _ = CloseHandle(token);
        }
    }
    result
}

fn key_input(key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Opens (or closes when already open) the native Start menu.
///
/// Key-down and key-up are sent in the same call. If injection is partial, a best-effort key-up is
/// sent so the Windows key is never left logically pressed.
pub fn open_start_menu() -> Result<(), String> {
    let down = key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY);
    let up = key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
    let input_size = size_of::<INPUT>() as i32;

    // SAFETY: `inputs` is a valid pair of keyboard `INPUT` values and `cbSize` exactly matches the
    // Win32 type expected by SendInput.
    let inserted = unsafe { SendInput(&[down, up], input_size) };
    if inserted == 2 {
        return Ok(());
    }
    let error = windows::core::Error::from_thread();

    // SAFETY: same invariant; this best-effort key-up prevents a stuck Windows key if the first
    // call inserted only the key-down event.
    unsafe {
        let _ = SendInput(&[up], input_size);
    }
    Err(format!(
        "SendInput inserted only {inserted}/2 keyboard events ({error})",
    ))
}

fn send_complete_inputs(inputs: &[INPUT], release: &[INPUT], action: &str) -> Result<(), String> {
    let input_size = size_of::<INPUT>() as i32;
    // SAFETY: every value is an initialized keyboard INPUT and cbSize matches Win32's INPUT.
    let inserted = unsafe { SendInput(inputs, input_size) };
    if inserted == inputs.len() as u32 {
        return Ok(());
    }
    let error = windows::core::Error::from_thread();
    // SAFETY: best-effort key releases prevent a partially injected chord from leaving keys down.
    unsafe {
        let _ = SendInput(release, input_size);
    }
    Err(format!(
        "{action}: SendInput inserted only {inserted}/{} keyboard events ({error})",
        inputs.len()
    ))
}

/// Opens (or closes) Windows 11 Quick Settings with the documented Win+A shell shortcut.
pub fn open_quick_settings() -> Result<(), String> {
    let win_down = key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY);
    let a_down = key_input(VK_A, KEYBD_EVENT_FLAGS(0));
    let a_up = key_input(VK_A, KEYEVENTF_KEYUP);
    let win_up = key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
    send_complete_inputs(
        &[win_down, a_down, a_up, win_up],
        &[a_up, win_up],
        "open Quick Settings",
    )
}

/// Changes the default output volume by one native Windows media-key step.
pub fn adjust_volume(up: bool) -> Result<(), String> {
    let key = if up { VK_VOLUME_UP } else { VK_VOLUME_DOWN };
    let down = key_input(key, KEYEVENTF_EXTENDEDKEY);
    let up_event = key_input(key, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
    send_complete_inputs(&[down, up_event], &[up_event], "adjust volume")
}

/// Opens one of the two first-party Windows performance tools accepted by the config schema.
pub fn open_performance_manager(manager: &str) -> Result<(), String> {
    let executable = match manager {
        "resource_monitor" => "resmon.exe",
        "task_manager" => "taskmgr.exe",
        _ => return Err(format!("unknown performance manager: {manager}")),
    };
    crate::launch::launch(&crate::launch::LaunchTarget::Path(executable.to_owned()))
}

/// Opens a closed Windows Settings URI owned by gloof, never a renderer-provided URI.
pub fn open_settings_uri(destination: &str) -> Result<(), String> {
    let uri = match destination {
        "storage" => "ms-settings:storagesense",
        "battery" => "ms-settings:batterysaver",
        "notifications" => "ms-settings:privacy-notifications",
        // The bottom actions of the NET and Volume Flyouts.
        "network" => "ms-settings:network",
        "available_networks" => "ms-availablenetworks:",
        "sound" => "ms-settings:sound",
        "volume_mixer" => "ms-settings:apps-volume",
        // The calendar of the date and time module.
        "datetime" => "ms-settings:dateandtime",
        // The Bar Modules.
        "bluetooth" => "ms-settings:bluetooth",
        "windows_update" => "ms-settings:windowsupdate",
        "privacy_microphone" => "ms-settings:privacy-microphone",
        "privacy_webcam" => "ms-settings:privacy-webcam",
        "region_language" => "ms-settings:regionlanguage",
        "display" => "ms-settings:display",
        "night_light" => "ms-settings:nightlight",
        _ => {
            return Err(format!(
                "unknown Windows Settings destination: {destination}"
            ));
        }
    };
    crate::launch::launch(&crate::launch::LaunchTarget::Path(uri.to_owned()))
}

/// Opens the Windows Clock application (alarms, timer, stopwatch): the Date & time Flyout links to
/// it instead of copying it.
pub fn open_clock() -> Result<(), String> {
    crate::launch::launch(&crate::launch::LaunchTarget::Path("ms-clock:".to_owned()))
}

/// Opens a core-resolved local file through its Windows association. The renderer never receives
/// the path and cannot substitute a command line or executable. Delegating to Explorer preserves
/// the exact association behavior of a double-click while process spawning keeps the RPC loop free.
pub fn open_file(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("the requested file is unavailable".to_owned());
    }
    Command::new("explorer.exe")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Explorer file dispatch failed: {error}"))
}

/// Opens a local drive root (`D:\`) in Explorer, from the Disk Flyout. Anything but a bare
/// drive root is refused, so the renderer can never pass a path, a share or a command line.
pub fn open_drive(root: &str) -> Result<(), String> {
    let bytes = root.as_bytes();
    let bare_root =
        bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    if !bare_root || !Path::new(root).is_dir() {
        return Err("the requested drive is unavailable".to_owned());
    }
    Command::new("explorer.exe")
        .arg(root)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Explorer drive dispatch failed: {error}"))
}

/// Executes one action from the closed system vocabulary.
///
/// Restart, shutdown and sleep temporarily enable `SeShutdownPrivilege`, then restore its previous
/// token state. No force flag is used: applications keep their normal shutdown veto/save path.
pub fn execute_system_action(action: SystemAction) -> Result<(), String> {
    let reason =
        SHTDN_REASON_MAJOR_APPLICATION | SHTDN_REASON_MINOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
    match action {
        SystemAction::Lock => {
            unsafe { LockWorkStation() }.map_err(|error| format!("LockWorkStation failed: {error}"))
        }
        SystemAction::Sleep => {
            let _privilege = enable_shutdown_privilege()?;
            // SAFETY: false selects sleep rather than hibernate, does not force, and preserves wake
            // events. The privilege guard remains alive through the call.
            if unsafe { SetSuspendState(false, false, false) } {
                Ok(())
            } else {
                Err(format!(
                    "SetSuspendState failed: {}",
                    windows::core::Error::from_thread()
                ))
            }
        }
        SystemAction::SignOut => unsafe { ExitWindowsEx(EWX_LOGOFF, reason) }
            .map_err(|error| format!("ExitWindowsEx(logoff) failed: {error}")),
        SystemAction::Restart => {
            let _privilege = enable_shutdown_privilege()?;
            unsafe { ExitWindowsEx(EWX_REBOOT, reason) }
                .map_err(|error| format!("ExitWindowsEx(reboot) failed: {error}"))
        }
        SystemAction::Shutdown => {
            let _privilege = enable_shutdown_privilege()?;
            unsafe { ExitWindowsEx(EWX_POWEROFF, reason) }
                .map_err(|error| format!("ExitWindowsEx(poweroff) failed: {error}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_menu_input_is_a_complete_extended_windows_key_press() {
        let down = key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY);
        let up = key_input(VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);

        assert_eq!(down.r#type, INPUT_KEYBOARD);
        // SAFETY: `key_input` initialized the union through its keyboard branch.
        unsafe {
            assert_eq!(down.Anonymous.ki.wVk, VK_LWIN);
            assert!(down.Anonymous.ki.dwFlags.contains(KEYEVENTF_EXTENDEDKEY));
            assert!(!down.Anonymous.ki.dwFlags.contains(KEYEVENTF_KEYUP));
            assert!(up.Anonymous.ki.dwFlags.contains(KEYEVENTF_EXTENDEDKEY));
            assert!(up.Anonymous.ki.dwFlags.contains(KEYEVENTF_KEYUP));
        }
    }

    #[test]
    fn quick_settings_chord_and_volume_keys_have_complete_releases() {
        let a_up = key_input(VK_A, KEYEVENTF_KEYUP);
        let volume_up = key_input(VK_VOLUME_UP, KEYEVENTF_EXTENDEDKEY);
        let volume_down_up = key_input(VK_VOLUME_DOWN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
        // SAFETY: key_input initialized the keyboard union branch.
        unsafe {
            assert_eq!(a_up.Anonymous.ki.wVk, VK_A);
            assert!(a_up.Anonymous.ki.dwFlags.contains(KEYEVENTF_KEYUP));
            assert_eq!(volume_up.Anonymous.ki.wVk, VK_VOLUME_UP);
            assert!(!volume_up.Anonymous.ki.dwFlags.contains(KEYEVENTF_KEYUP));
            assert_eq!(volume_down_up.Anonymous.ki.wVk, VK_VOLUME_DOWN);
            assert!(
                volume_down_up
                    .Anonymous
                    .ki
                    .dwFlags
                    .contains(KEYEVENTF_KEYUP)
            );
        }
    }

    #[test]
    fn system_action_vocabulary_is_closed_and_copyable() {
        let actions = [
            SystemAction::Lock,
            SystemAction::Sleep,
            SystemAction::SignOut,
            SystemAction::Restart,
            SystemAction::Shutdown,
        ];
        assert_eq!(actions.len(), 5);
        assert_eq!(actions[0], SystemAction::Lock);
    }

    #[test]
    #[ignore = "interactive probe: opens the session's Start menu"]
    fn open_start_menu_probe() {
        open_start_menu().expect("the Windows key press should be injected");
    }
}
