#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};

mod guardian;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments
        .first()
        .is_some_and(|first| first == "--transaction")
    {
        run_guardian(&arguments[1..]);
        return;
    }
    let options = match RescueOptions::parse(arguments.into_iter()) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("[loof-rescue] invalid arguments: {error}");
            std::process::exit(2);
        }
    };
    match rescue(&options) {
        Ok(report) => {
            if options.dry_run || cfg!(debug_assertions) {
                eprintln!(
                    "[loof-rescue] targets={}, terminated={}, taskbars_shown={}, state_restored={}",
                    report.targets, report.terminated, report.taskbars_shown, report.state_restored
                );
            }
        }
        Err(error) => {
            eprintln!("[loof-rescue] rescue failed: {error}");
            std::process::exit(1);
        }
    }
}

/// `gloof-rescue --transaction <update\transaction.json> [--no-launch]`.
fn run_guardian(arguments: &[String]) {
    let mut options = guardian::GuardianOptions::default();
    let mut arguments = arguments.iter();
    match arguments.next() {
        Some(path) => options.transaction_file = PathBuf::from(path),
        None => {
            eprintln!("[gloof-rescue] --transaction requires the transaction file");
            std::process::exit(2);
        }
    }
    for argument in arguments {
        match argument.as_str() {
            "--no-launch" => options.no_launch = true,
            unknown => {
                eprintln!("[gloof-rescue] unknown guardian option '{unknown}'");
                std::process::exit(2);
            }
        }
    }
    match guardian::run(&options) {
        Ok(outcome) => {
            if cfg!(debug_assertions) {
                eprintln!("[gloof-rescue] guardian: {outcome:?}");
            }
        }
        Err(error) => {
            eprintln!("[gloof-rescue] guardian failed: {error}");
            std::process::exit(1);
        }
    }
}

#[derive(Debug, Default)]
struct RescueOptions {
    dry_run: bool,
    restore_only: bool,
    installation_directory: Option<PathBuf>,
    excluded_pids: BTreeSet<u32>,
    restore_taskbar_state: Option<usize>,
}

impl RescueOptions {
    fn parse(arguments: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut options = Self::default();
        let mut arguments = arguments.peekable();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--dry-run" => options.dry_run = true,
                // Post-mortem pass run by the GPUI host once its core died: no process to stop.
                "--restore-only" => options.restore_only = true,
                "--installation-directory" => {
                    let value = arguments
                        .next()
                        .ok_or_else(|| "--installation-directory requires a path".to_owned())?;
                    options.installation_directory = Some(PathBuf::from(value));
                }
                "--exclude-pid" => {
                    let value = arguments
                        .next()
                        .ok_or_else(|| "--exclude-pid requires a process id".to_owned())?;
                    let pid = value
                        .parse::<u32>()
                        .map_err(|_| format!("invalid process id '{value}'"))?;
                    options.excluded_pids.insert(pid);
                }
                "--restore-taskbar-state" => {
                    let value = arguments.next().ok_or_else(|| {
                        "--restore-taskbar-state requires an ABM state".to_owned()
                    })?;
                    options.restore_taskbar_state = Some(
                        value
                            .parse::<usize>()
                            .map_err(|_| format!("invalid ABM state '{value}'"))?,
                    );
                }
                unknown => return Err(format!("unknown option '{unknown}'")),
            }
        }
        Ok(options)
    }
}

#[derive(Debug, Default)]
struct RescueReport {
    targets: usize,
    terminated: usize,
    taskbars_shown: usize,
    transitions_restored: usize,
    state_restored: bool,
}

fn rescue(options: &RescueOptions) -> Result<RescueReport, Box<dyn std::error::Error>> {
    let mut report = if options.restore_only {
        RescueReport::default()
    } else {
        terminate_loof_processes(options)?
    };
    if options.dry_run {
        return Ok(report);
    }
    let incomplete_termination =
        options.installation_directory.is_some() && report.terminated != report.targets;

    report.taskbars_shown = loof_winsys::taskbar::emergency_show_native();
    // The windows whose minimize animation gloof had replaced get Windows' own back.
    report.transitions_restored = loof_winsys::flight::restore_everywhere();
    let recovery = options
        .restore_taskbar_state
        .map(|previous| (recovery_marker_path(), previous))
        .or_else(|| recovery_state().map(|(path, previous)| (Some(path), previous)));
    if let Some((path, previous)) = recovery {
        let _ = loof_winsys::taskbar::repair_native_reservations();
        if loof_winsys::taskbar::restore_autohide(previous) {
            // Best-effort: a transient lock on the marker (AV / indexer) or an ACL must not abort the
            // remaining restoration steps (refresh_layout + the second show pass). Autohide is already
            // restored (the `&&` guard succeeded), which is what state_restored records.
            if let Some(path) = path {
                let _ = std::fs::remove_file(path);
            }
            report.state_restored = true;
        }
    }
    loof_winsys::taskbar::refresh_layout();
    // Explorer may have recreated a tray while appbar state was restored.
    report.taskbars_shown += loof_winsys::taskbar::emergency_show_native();
    if incomplete_termination {
        return Err(format!(
            "only {} of {} scoped product processes terminated",
            report.terminated, report.targets
        )
        .into());
    }
    Ok(report)
}

/// The profile's marker, or failing that the one of the `loof` era that no gloof core has adopted
/// yet: an install hook can precede the first start of a gloof core.
fn recovery_marker_path() -> Option<PathBuf> {
    let profile = loof_profile::Profile::current().ok()?;
    let marker = profile.taskbar_recovery_marker()?;
    if marker.exists() {
        return Some(marker);
    }
    profile
        .legacy_taskbar_recovery_marker()
        .filter(|legacy| legacy.exists())
        .or(Some(marker))
}

fn recovery_state() -> Option<(PathBuf, usize)> {
    let path = recovery_marker_path()?;
    let contents = std::fs::read_to_string(&path).ok()?;
    let previous = loof_winsys::taskbar::parse_recovery_state(&contents)?;
    Some((path, previous))
}

/// The product's executables that the rescue stops, itself excepted.
const STOPPED: [&str; 4] = [
    loof_profile::install::CORE_EXE,
    loof_profile::install::GPUI_HOST_EXE,
    loof_profile::install::JUMPLIST_EXE,
    loof_profile::install::SETTINGS_EXE,
];
fn is_loof_process(name: &str) -> bool {
    // The executables of the `loof` era too, still stopped if they are running.
    STOPPED
        .iter()
        .chain(&loof_profile::install::LEGACY_EXES)
        .any(|exe| exe.eq_ignore_ascii_case(name))
}

fn terminate_loof_processes(options: &RescueOptions) -> windows::core::Result<RescueReport> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? };
    let mut report = RescueReport::default();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let current = std::process::id();

    let mut next = unsafe { Process32FirstW(snapshot, &mut entry) };
    while next.is_ok() {
        let end = entry
            .szExeFile
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
        if entry.th32ProcessID != current
            && !options.excluded_pids.contains(&entry.th32ProcessID)
            && is_loof_process(&name)
            && process_is_in_directory(
                entry.th32ProcessID,
                options.installation_directory.as_deref(),
            )
        {
            report.targets += 1;
            if !options.dry_run
                && let Ok(process) = unsafe {
                    OpenProcess(
                        PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                        false,
                        entry.th32ProcessID,
                    )
                }
            {
                if unsafe { TerminateProcess(process, 0x4c4f_4f46) }.is_ok() {
                    report.terminated += 1;
                    // TerminateProcess only INITIATES termination and returns immediately. Wait
                    // (bounded) so the dying core's taskbar-hide thread cannot re-hide the tray AFTER
                    // rescue has restored it — the exact stranded-taskbar state this tool exists to fix.
                    let _ = unsafe { WaitForSingleObject(process, 2000) };
                }
                let _ = unsafe { CloseHandle(process) };
            }
        }
        next = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    let _ = unsafe { CloseHandle(snapshot) };
    Ok(report)
}

fn process_is_in_directory(pid: u32, expected: Option<&Path>) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    process_executable_path(pid)
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .is_some_and(|actual| same_windows_path(&actual, expected))
}

fn process_executable_path(pid: u32) -> Option<PathBuf> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    result.ok()?;
    Some(PathBuf::from(String::from_utf16_lossy(
        &buffer[..length as usize],
    )))
}

fn same_windows_path(left: &Path, right: &Path) -> bool {
    fn normalized(path: &Path) -> String {
        path.to_string_lossy()
            .replace('/', "\\")
            .trim_start_matches("\\\\?\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    }
    normalized(left) == normalized(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The binary's name is that of `loof_profile::install`.
    #[test]
    fn this_binary_has_the_name_of_loof_profile() {
        assert_eq!(
            format!("{}.exe", env!("CARGO_BIN_NAME")),
            loof_profile::install::RESCUE_EXE
        );
    }

    #[test]
    fn rescue_targets_only_owned_product_processes() {
        for name in [
            "gloof-core.exe",
            "GLOOF-GPUI-HOST.EXE",
            "gloof-jumplist.exe",
            "gloof-settings.exe",
            "loof-core.exe",
            "LOOF-GPUI-HOST.EXE",
            "loof-ui-host.exe",
            "loof-jumplist.exe",
            "loof-settings.exe",
        ] {
            assert!(is_loof_process(name));
        }
        for name in [
            "gloof-rescue.exe",
            "loof-rescue.exe",
            "explorer.exe",
            "msedge.exe",
            "gloof-core.com",
        ] {
            assert!(!is_loof_process(name));
        }
    }

    #[test]
    fn updater_scope_is_case_insensitive_and_directory_exact() {
        assert!(same_windows_path(
            Path::new(r"C:\Users\Test\App\current"),
            Path::new(r"\\?\c:\users\test\app\current\")
        ));
        assert!(!same_windows_path(
            Path::new(r"C:\Users\Test\App\current-old"),
            Path::new(r"C:\Users\Test\App\current")
        ));
    }

    #[test]
    fn updater_scope_arguments_are_closed_and_explicit() {
        let options = RescueOptions::parse(
            [
                "--installation-directory",
                r"C:\App\current",
                "--exclude-pid",
                "42",
                "--restore-taskbar-state",
                "0",
                "--dry-run",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        assert!(options.dry_run);
        assert_eq!(
            options.installation_directory.as_deref(),
            Some(Path::new(r"C:\App\current"))
        );
        assert!(options.excluded_pids.contains(&42));
        assert_eq!(options.restore_taskbar_state, Some(0));
        assert!(RescueOptions::parse(["--unknown".to_owned()].into_iter()).is_err());
    }

    #[test]
    fn recovery_marker_uses_the_shared_versioned_contract() {
        let encoded = loof_winsys::taskbar::encode_recovery_state(3);
        assert_eq!(
            loof_winsys::taskbar::parse_recovery_state(&encoded),
            Some(3)
        );
    }
}
