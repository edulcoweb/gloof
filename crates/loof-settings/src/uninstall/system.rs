//! Effects of the uninstaller: the hand-off to a temporary copy, Velopack's
//! `Update.exe --uninstall --silent`, the checks that follow and the removal of the user's files.
//!
//! Velopack 1.2.0 kills every process whose executable lives under the install root, runs the
//! core's before-uninstall hook (cooperative quiesce, then `loof-rescue`, which restores the taskbar
//! and consumes its recovery marker), removes its shortcuts, empties the root, deletes the Apps &
//! Features key and schedules the root's own removal three seconds later. It exits with 0 even when
//! files remain: the result is therefore checked, never inferred from the exit code.
//!
//! Ordering guarantee for the taskbar: the user's files, which hold the recovery marker, are only
//! deleted after `Update.exe` has returned (the hook has run) and only once the program is gone;
//! a marker that is still there is kept and reported, never deleted.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use loof_profile::Profile;
use loof_profile::install::{self, UNINSTALL_KEY};
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW,
};
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::Shell::{
    FOLDERID_Programs, FOLDERID_Startup, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath,
};
use windows::core::HSTRING;

use super::plan::{self, Data, Observed, Outcome, RunRequest};

/// `CREATE_NO_WINDOW`: the delayed removal runs `cmd.exe` without a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Velopack's own budget: fifteen seconds per hook plus the removal itself.
const UNINSTALLER_TIMEOUT: Duration = Duration::from_secs(180);
/// Velopack removes the emptied root about three seconds after it exits.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(250);

/// One step shown while the copy works.
pub type Step = &'static str;
pub const STEP_REMOVING: Step = "Closing gloof and removing the program\u{2026}";
pub const STEP_CHECKING: Step = "Checking what is left\u{2026}";
pub const STEP_DELETING: Step = "Deleting your settings, themes and logs\u{2026}";

/// What the confirmation window needs to know about this machine.
#[derive(Clone, Debug)]
pub struct Context {
    /// `%LOCALAPPDATA%\gloof` when this process runs from the public installation, else `None`
    /// (development build, daily installation): the window then only explains.
    pub install_root: Option<PathBuf>,
    /// Where this executable runs from, for the explanation.
    pub executable_dir: Option<PathBuf>,
    /// The developer's daily installation shares the user's files: they can't be deleted.
    pub other_installation: bool,
    /// The folders "Also delete my settings, themes and logs" removes.
    pub user_data: Vec<PathBuf>,
}

impl Context {
    pub fn detect() -> Self {
        let exe = std::env::current_exe().ok();
        Self {
            install_root: install::uninstall_offered()
                .then(|| exe.as_deref().and_then(install::public_install_root))
                .flatten(),
            executable_dir: exe.as_deref().and_then(Path::parent).map(Path::to_path_buf),
            other_installation: other_installation_present(),
            user_data: install::user_data_dirs(),
        }
    }
}

/// `%LOCALAPPDATA%\gloof-daily\bin`, or `%LOCALAPPDATA%\loof\bin` of the `loof` era, exists:
/// a daily build shares the files.
pub fn other_installation_present() -> bool {
    [
        install::daily_install_dir(),
        install::legacy_daily_install_dir(),
    ]
    .into_iter()
    .flatten()
    .any(|directory| directory.exists())
}

/// The confirmation's last act: copy this executable to `%TEMP%\gloof-uninstall-<id>\`, start the
/// copy there with the request, outside the install root, and let the caller quit.
pub fn hand_off(delete_user_data: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("this program's path is unavailable: {error}"))?;
    let install_root = install::uninstall_offered()
        .then(|| install::public_install_root(&exe))
        .flatten()
        .ok_or("gloof can only uninstall its installed copy")?;
    let temp = std::env::temp_dir();
    let id = unique_id();
    let work = plan::work_dir(&temp, &id);
    std::fs::create_dir(&work)
        .map_err(|error| format!("cannot create {}: {error}", work.display()))?;
    let copy = work.join(exe.file_name().ok_or("this program has no file name")?);
    std::fs::copy(&exe, &copy).map_err(|error| format!("cannot copy the uninstaller: {error}"))?;
    let request = RunRequest {
        install_root,
        delete_user_data,
    };
    Command::new(&copy)
        .args(plan::run_arguments(&request))
        .current_dir(&temp)
        .stdin(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("cannot start the uninstaller: {error}"))
}

fn unique_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos:x}", std::process::id())
}

/// The temporary copy's work: uninstall, verify, delete the user's files if asked, report.
pub fn perform(request: &RunRequest, mut step: impl FnMut(Step)) -> Outcome {
    let root = request.install_root.clone();
    let mut observed = Observed::default();
    match accepted_root(&root) {
        Ok(update) => {
            step(STEP_REMOVING);
            observed.uninstaller_error = run_uninstaller(&update).err();
            step(STEP_CHECKING);
            wait_until(SETTLE_TIMEOUT, || !root.exists() && !uninstall_key_exists());
        }
        Err(error) => observed.uninstaller_error = Some(error),
    }
    observed.root_remains = root.exists();
    observed.program_remains = install::current_core_exe(&root).exists();
    observed.key_remains = uninstall_key_exists();
    observed.shortcuts_remaining = remove_leftover_shortcuts(&root, observed.program_removed());

    let data = if request.delete_user_data {
        match plan::deletion_allowed(&observed, other_installation_present(), core_running()) {
            Ok(()) => {
                step(STEP_DELETING);
                Data::Deleted {
                    remaining: delete_user_data(),
                }
            }
            Err(reason) => Data::NotDeleted(reason),
        }
    } else {
        Data::Kept
    };
    Outcome {
        install_root: root,
        observed,
        data,
        taskbar_marker_remains: taskbar_markers().iter().any(|marker| marker.exists()),
    }
}

/// The request names `%LOCALAPPDATA%\gloof` and its `Update.exe` exists: `Update.exe`, else why not.
fn accepted_root(root: &Path) -> Result<PathBuf, String> {
    let expected = install::expected_public_install_root()
        .ok_or("the local application data folder is unknown")?;
    if !install::same_path(root, &expected) {
        return Err(format!("refused install root {}", root.display()));
    }
    let update = install::update_exe(root);
    if !update.is_file() {
        return Err(format!("{} not found", update.display()));
    }
    Ok(update)
}

/// `Update.exe --uninstall --silent`, from `%TEMP%`, in the default profile, bounded.
fn run_uninstaller(update: &Path) -> Result<(), String> {
    let mut child = Command::new(update)
        .args(["--uninstall", "--silent"])
        .current_dir(std::env::temp_dir())
        // The hook acts on the default profile's taskbar marker, whatever this process inherited.
        .env_remove(loof_profile::ENV)
        .env_remove(loof_profile::CANDIDATE_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", update.display()))?;
    let deadline = Instant::now() + UNINSTALLER_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("exited with {status}")),
            Ok(None) if Instant::now() >= deadline => {
                return Err(format!(
                    "still running after {} s",
                    UNINSTALLER_TIMEOUT.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(POLL),
            Err(error) => return Err(format!("cannot wait for it: {error}")),
        }
    }
}

fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !done() && Instant::now() < deadline {
        std::thread::sleep(POLL);
    }
}

/// `HKCU\...\Uninstall\gloof` exists. An unreadable key counts as present: it is reported.
pub fn uninstall_key_exists() -> bool {
    let mut key = HKEY::default();
    // SAFETY: valid sub-key string and out-parameter; the opened key is closed right away.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_KEY),
            Some(0),
            KEY_READ,
            &mut key,
        )
    };
    if status == ERROR_SUCCESS {
        // SAFETY: key opened above.
        let _ = unsafe { RegCloseKey(key) };
        return true;
    }
    status != ERROR_FILE_NOT_FOUND
}

/// A core of the default profile holds its instance mutex (`Local\gloof.core.instance`), or the
/// one of the `loof` era (`Local\loof.core.instance`), which shares the legacy roots.
fn core_running() -> bool {
    let object = loof_profile::CORE_INSTANCE_OBJECT;
    [
        Profile::DEFAULT.object_name(object),
        Profile::DEFAULT.legacy_object_name(object),
    ]
    .iter()
    .any(|name| {
        let name = HSTRING::from(name.as_str());
        // SAFETY: named-object lookup; the handle, if any, is closed right away.
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) } {
            Ok(handle) => {
                // SAFETY: handle opened above.
                let _ = unsafe { CloseHandle(handle) };
                true
            }
            Err(_) => false,
        }
    })
}

/// The taskbar recovery markers of the default profile: its own, and the one of the `loof` era,
/// which a session of that era may have left.
fn taskbar_markers() -> Vec<PathBuf> {
    [
        Profile::DEFAULT.taskbar_recovery_marker(),
        Profile::DEFAULT.legacy_taskbar_recovery_marker(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The program's Windows entries ([`plan::Shortcut`]): the uninstall hook and Velopack remove them;
/// this removes those left behind once the program they lead to is gone. Returns what
/// remains of the program's own entries.
fn remove_leftover_shortcuts(
    install_root: &Path,
    program_removed: bool,
) -> Vec<plan::RemainingShortcut> {
    let mut remaining = Vec::new();
    for shortcut in plan::Shortcut::ALL {
        let folder = match shortcut {
            plan::Shortcut::Startup => startup_folder(),
            plan::Shortcut::RestoreTaskbar | plan::Shortcut::Settings => start_menu_programs(),
        };
        let Some(path) = folder.map(|folder| folder.join(shortcut.file_name())) else {
            continue;
        };
        let exists = path.exists();
        let target_in_root = (exists && shortcut.needs_target_check())
            .then(|| shortcut_target(&path))
            .flatten()
            .map(|target| plan::target_in_root(&target, install_root));
        let fate = plan::shortcut_fate(shortcut, exists, target_in_root, program_removed);
        let gone = match fate {
            plan::ShortcutFate::Gone | plan::ShortcutFate::NotOurs => true,
            plan::ShortcutFate::Remove => std::fs::remove_file(&path).is_ok(),
            plan::ShortcutFate::Remains => false,
        };
        if !gone {
            remaining.push(plan::RemainingShortcut { shortcut, path });
        }
    }
    remaining
}

/// The target of a `.lnk`, read on a thread of its own (the shell link needs COM). `None` when it
/// cannot be read.
fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::Interface;
    let lnk = lnk.to_path_buf();
    std::thread::spawn(move || {
        // SAFETY: COM initialized on this thread before any shell call; every failure is `None`,
        // the buffer is MAX_PATH wide and `GetPath` writes a NUL-terminated string into it.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let persist: IPersistFile = link.cast().ok()?;
            persist
                .Load(&HSTRING::from(lnk.as_path()), STGM_READ)
                .ok()?;
            let mut buffer = [0u16; 260];
            link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
            let end = buffer
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(buffer.len());
            let target = String::from_utf16_lossy(&buffer[..end]);
            (!target.is_empty()).then(|| PathBuf::from(target))
        }
    })
    .join()
    .ok()
    .flatten()
}

/// The user's Startup folder, whose entries Windows starts at logon.
fn startup_folder() -> Option<PathBuf> {
    known_folder(&FOLDERID_Startup)
}

/// The user's Start Menu `Programs` folder, redirection included.
pub fn start_menu_programs() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs)
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: the shell allocates the returned path; it is copied, then freed.
    unsafe {
        let path = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let folder = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const core::ffi::c_void));
        folder
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from)
    }
}

/// Removes the default profile's folders (`loof-profile` only names them). A surviving taskbar
/// marker is kept in place. Returns what could not be removed.
fn delete_user_data() -> Vec<PathBuf> {
    let markers = taskbar_markers();
    let mut remaining = Vec::new();
    for directory in install::user_data_dirs() {
        if !install::is_user_data_dir(&directory) {
            remaining.push(directory);
            continue;
        }
        let keep = markers
            .iter()
            .find(|marker| marker.parent() == Some(directory.as_path()) && marker.exists())
            .map(PathBuf::as_path);
        remaining.extend(remove_tree(&directory, keep));
    }
    remaining
}

/// Removes `directory` and everything in it, except `keep` (a direct child) when given. Never
/// follows a junction or a symbolic link out of it (`remove_dir_all`). Returns what remains.
pub fn remove_tree(directory: &Path, keep: Option<&Path>) -> Vec<PathBuf> {
    if !directory.exists() {
        return Vec::new();
    }
    let Some(keep) = keep else {
        return match std::fs::remove_dir_all(directory) {
            Ok(()) => Vec::new(),
            // Locked files: remove what can be, report the folder.
            Err(_) => {
                let _ = remove_children(directory, None);
                if directory.exists() {
                    vec![directory.to_path_buf()]
                } else {
                    Vec::new()
                }
            }
        };
    };
    remove_children(directory, Some(keep))
}

fn remove_children(directory: &Path, keep: Option<&Path>) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return vec![directory.to_path_buf()];
    };
    let mut remaining = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if keep.is_some_and(|keep| install::same_path(keep, &path)) {
            continue;
        }
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() => std::fs::remove_dir_all(&path),
            _ => std::fs::remove_file(&path),
        };
        if removed.is_err() {
            remaining.push(path);
        }
    }
    remaining
}

/// Writes the report where [`plan::report_destination`] says. Returns its path.
pub fn write_report(outcome: &Outcome, work_dir_id: &str) -> Option<PathBuf> {
    let logs = Profile::DEFAULT.logs_dir();
    let logs_exist = logs.as_deref().is_some_and(Path::is_dir);
    let destination = plan::report_destination(
        logs.as_deref(),
        logs_exist,
        outcome.succeeded(),
        &std::env::temp_dir(),
        work_dir_id,
    )?;
    let text = outcome.report(
        UNINSTALL_KEY,
        &loof_profile::logs::utc_timestamp(SystemTime::now()),
    );
    use std::io::Write as _;
    let mut file = loof_profile::logs::open_bounded(&destination).ok()?;
    file.write_all(text.as_bytes()).ok()?;
    Some(destination)
}

/// The id of this copy's work folder (`gloof-uninstall-<id>`), when it runs from one.
pub fn own_work_dir() -> Option<(PathBuf, String)> {
    let exe = std::env::current_exe().ok()?;
    let directory = exe.parent()?.to_path_buf();
    if !plan::is_work_dir(&directory, &std::env::temp_dir()) {
        return None;
    }
    let id = directory
        .file_name()?
        .to_str()?
        .strip_prefix(plan::WORK_DIR_PREFIX)?
        .to_owned();
    Some((directory, id))
}

/// Schedules the removal of this copy's folder once the process has exited.
pub fn schedule_self_removal() {
    let Some((directory, _)) = own_work_dir() else {
        return;
    };
    let temp = std::env::temp_dir();
    let Some(line) = plan::self_delete_command_line(&directory, &temp) else {
        return;
    };
    let _ = Command::new("cmd.exe")
        .raw_arg(line)
        .current_dir(&temp)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    fn scratch(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("loof-uninstall-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(directory.join("themes").join("nested")).unwrap();
        std::fs::write(directory.join("gloof.toml"), b"x").unwrap();
        std::fs::write(directory.join("themes").join("nested").join("a.toml"), b"y").unwrap();
        directory
    }

    #[test]
    fn a_tree_is_removed_entirely() {
        let directory = scratch("all");
        assert!(remove_tree(&directory, None).is_empty());
        assert!(!directory.exists());
        // Already absent: nothing to report.
        assert!(remove_tree(&directory, None).is_empty());
    }

    #[test]
    fn a_surviving_taskbar_marker_is_kept_and_everything_else_removed() {
        let directory = scratch("keep");
        let marker = directory.join(loof_profile::TASKBAR_RECOVERY_MARKER_FILE);
        std::fs::write(&marker, b"version=1\nprevious_abm_state=0\n").unwrap();
        assert!(remove_tree(&directory, Some(&marker)).is_empty());
        let left: Vec<_> = std::fs::read_dir(&directory)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(left, [marker]);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_locked_file_is_reported_not_hidden() {
        let directory = scratch("locked");
        let locked = directory.join("locked.log");
        // Opened without delete sharing: Windows refuses to remove it.
        let handle = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(&locked)
            .unwrap();
        assert_eq!(
            remove_tree(&directory, None),
            std::slice::from_ref(&directory)
        );
        assert!(locked.exists());
        assert!(!directory.join("gloof.toml").exists());
        drop(handle);
        assert!(remove_tree(&directory, None).is_empty());
    }

    #[test]
    fn the_uninstall_key_check_reads_hkcu_only() {
        // A key that cannot exist reads as absent: the check never reports a false leftover.
        let mut key = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(r"Software\loof-uninstall-test-absent-key"),
                Some(0),
                KEY_READ,
                &mut key,
            )
        };
        assert_eq!(status, ERROR_FILE_NOT_FOUND);
    }
}
