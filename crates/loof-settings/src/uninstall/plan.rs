//! Pure logic of the uninstaller: command lines, guards and the verdict. Everything
//! here is tested without touching the machine; [`super::system`] performs the effects.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use loof_profile::install::{SETTINGS_UNINSTALL_ARG, same_path};

/// Argument of the temporary copy that performs the uninstallation.
pub const RUN_ARG: &str = "--uninstall-run";
const ROOT_ARG: &str = "--install-root";
const DELETE_ARG: &str = "--delete-user-data";
/// Prefix of the temporary folder holding the copy, under `%TEMP%`.
pub const WORK_DIR_PREFIX: &str = "gloof-uninstall-";

/// What `gloof-settings.exe` was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Settings, the normal application.
    Settings,
    /// The confirmation window (`--uninstall`), opened from the notification-area menu or Settings.
    Confirm,
    /// The temporary copy that runs Velopack's uninstaller, then verifies and cleans.
    Run(RunRequest),
}

/// What the confirmation hands to the temporary copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRequest {
    /// `%LOCALAPPDATA%\gloof`, checked again by the copy before anything runs.
    pub install_root: PathBuf,
    /// "Also delete my settings, themes and logs".
    pub delete_user_data: bool,
}

/// The mode of this process from its arguments (program name excluded). Anything unknown is
/// Settings, as before this mode existed; a malformed run request is refused rather than guessed.
pub fn parse_mode(arguments: &[OsString]) -> Result<Mode, String> {
    let Some(first) = arguments.first().and_then(|value| value.to_str()) else {
        return Ok(Mode::Settings);
    };
    if first == SETTINGS_UNINSTALL_ARG && arguments.len() == 1 {
        return Ok(Mode::Confirm);
    }
    if first != RUN_ARG {
        return Ok(Mode::Settings);
    }
    let mut install_root = None;
    let mut delete_user_data = false;
    let mut rest = arguments[1..].iter();
    while let Some(argument) = rest.next() {
        match argument.to_str() {
            Some(ROOT_ARG) if install_root.is_none() => {
                let value = rest
                    .next()
                    .ok_or_else(|| format!("{ROOT_ARG} requires a path"))?;
                install_root = Some(PathBuf::from(value));
            }
            Some(DELETE_ARG) if !delete_user_data => delete_user_data = true,
            _ => return Err(format!("unexpected uninstall argument {argument:?}")),
        }
    }
    let install_root = install_root.ok_or_else(|| format!("{RUN_ARG} requires {ROOT_ARG}"))?;
    Ok(Mode::Run(RunRequest {
        install_root,
        delete_user_data,
    }))
}

/// Arguments the confirmation passes to the temporary copy; [`parse_mode`] reads them back.
pub fn run_arguments(request: &RunRequest) -> Vec<OsString> {
    let mut arguments = vec![
        OsString::from(RUN_ARG),
        OsString::from(ROOT_ARG),
        request.install_root.clone().into_os_string(),
    ];
    if request.delete_user_data {
        arguments.push(OsString::from(DELETE_ARG));
    }
    arguments
}

/// `%TEMP%\gloof-uninstall-<id>`: the folder of the copy, outside the install root that Velopack
/// empties and whose processes it kills.
pub fn work_dir(temp: &Path, id: &str) -> PathBuf {
    temp.join(format!("{WORK_DIR_PREFIX}{id}"))
}

/// Whether `directory` is a folder this uninstaller created (a direct child of `%TEMP%` named
/// [`WORK_DIR_PREFIX`]`<id>`): the only folder it ever schedules for removal.
pub fn is_work_dir(directory: &Path, temp: &Path) -> bool {
    let named = directory
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.len() > WORK_DIR_PREFIX.len() && name.starts_with(WORK_DIR_PREFIX)
        });
    named
        && directory
            .parent()
            .is_some_and(|parent| same_path(parent, temp))
}

/// `cmd.exe` arguments that remove `directory` three seconds after this process has exited, as
/// Velopack does for the install root. `None` for any folder that is not a [`work_dir`].
pub fn self_delete_command_line(directory: &Path, temp: &Path) -> Option<String> {
    if !is_work_dir(directory, temp) {
        return None;
    }
    let text = directory.to_str()?;
    if text.contains('"') {
        return None;
    }
    Some(format!(
        "/D /C choice /C Y /N /D Y /T 3 >NUL & rmdir /S /Q \"{text}\""
    ))
}

/// What the machine looks like once Velopack's uninstaller has returned.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observed {
    /// `Update.exe --uninstall` could not be started, or exceeded its time.
    pub uninstaller_error: Option<String>,
    /// `%LOCALAPPDATA%\gloof` still exists.
    pub root_remains: bool,
    /// `current\gloof-core.exe` still exists: the program itself was not removed.
    pub program_remains: bool,
    /// `HKCU\...\Uninstall\gloof` still exists.
    pub key_remains: bool,
    /// Windows entries of the program still there after the uninstaller and this window's own pass
    /// ([`shortcut_fate`]).
    pub shortcuts_remaining: Vec<RemainingShortcut>,
}

/// A Windows entry that leads to the program and must be gone with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    /// Start Menu "gloof – Restore taskbar".
    RestoreTaskbar,
    /// Start Menu "gloof Settings".
    Settings,
    /// `Startup\gloof.lnk`, the logon entry.
    Startup,
}

impl Shortcut {
    pub const ALL: [Self; 3] = [Self::RestoreTaskbar, Self::Settings, Self::Startup];

    pub fn file_name(self) -> &'static str {
        match self {
            Self::RestoreTaskbar => loof_profile::install::RESCUE_SHORTCUT_FILE,
            Self::Settings => loof_profile::install::SETTINGS_SHORTCUT_FILE,
            Self::Startup => loof_profile::install::STARTUP_SHORTCUT_FILE,
        }
    }

    /// Where Windows shows it, for the user.
    pub fn place(self) -> &'static str {
        match self {
            Self::RestoreTaskbar | Self::Settings => "Start Menu",
            Self::Startup => "Startup apps",
        }
    }

    /// Only the program's own names live in the Start Menu, but `Startup\gloof.lnk` is also the
    /// name of the daily installation's logon entry: that one is the program's
    /// only when it starts something under the install root.
    pub fn needs_target_check(self) -> bool {
        self == Self::Startup
    }
}

/// An entry still on the machine, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemainingShortcut {
    pub shortcut: Shortcut,
    pub path: PathBuf,
}

/// What becomes of one entry once Velopack's uninstaller has returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutFate {
    /// Not there: nothing to do.
    Gone,
    /// Another installation's entry of the same name: left alone, not a leftover.
    NotOurs,
    /// The program is gone but its entry is not: this window removes it.
    Remove,
    /// The program is still installed: its entry stays, and is reported.
    Remains,
}

/// The fate of `shortcut`, found or not. `target_in_root` tells whether the entry starts something
/// under the install root (`None`: unreadable), consulted only where
/// [`Shortcut::needs_target_check`]; an entry that cannot be attributed is never removed.
pub fn shortcut_fate(
    shortcut: Shortcut,
    exists: bool,
    target_in_root: Option<bool>,
    program_removed: bool,
) -> ShortcutFate {
    if !exists {
        ShortcutFate::Gone
    } else if shortcut.needs_target_check() && target_in_root != Some(true) {
        ShortcutFate::NotOurs
    } else if program_removed {
        ShortcutFate::Remove
    } else {
        ShortcutFate::Remains
    }
}

/// Whether a shortcut's target lies under the install root.
pub fn target_in_root(target: &Path, install_root: &Path) -> bool {
    target
        .ancestors()
        .skip(1)
        .any(|folder| same_path(folder, install_root))
}

impl Observed {
    /// The program is gone: no core can start again and nothing lists it in Apps & Features. The
    /// empty root may still be waiting for Velopack's delayed removal.
    pub fn program_removed(&self) -> bool {
        !self.program_remains && !self.key_remains
    }
}

/// Why the user's files were not deleted although asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeepReason {
    /// The program is still installed: its files must not disappear under it.
    ProgramRemains,
    /// The developer's daily installation shares them (`%LOCALAPPDATA%\gloof-daily\bin`).
    OtherInstallation,
    /// A gloof core of the default profile is running (its instance mutex is held).
    CoreRunning,
}

impl KeepReason {
    pub fn text(&self) -> &'static str {
        match self {
            Self::ProgramRemains => "gloof is still installed",
            Self::OtherInstallation => "another gloof installation on this PC uses them",
            Self::CoreRunning => "gloof is still running",
        }
    }
}

/// Whether the user's files may be deleted now. Order matters only for the reason shown.
pub fn deletion_allowed(
    observed: &Observed,
    other_installation: bool,
    core_running: bool,
) -> Result<(), KeepReason> {
    if !observed.program_removed() {
        Err(KeepReason::ProgramRemains)
    } else if other_installation {
        Err(KeepReason::OtherInstallation)
    } else if core_running {
        Err(KeepReason::CoreRunning)
    } else {
        Ok(())
    }
}

/// What happened to the user's files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    /// The box was not checked: they are kept on purpose.
    Kept,
    /// Asked, but not deleted.
    NotDeleted(KeepReason),
    /// Deleted, except these paths (locked or denied).
    Deleted { remaining: Vec<PathBuf> },
}

/// The whole result shown to the user and written to the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub install_root: PathBuf,
    pub observed: Observed,
    pub data: Data,
    /// The taskbar recovery marker survived: the auto-hide setting gloof may have changed was not
    /// restored. The marker is kept so that a reinstall can still restore it.
    pub taskbar_marker_remains: bool,
}

impl Outcome {
    /// Everything asked was done: nothing of gloof remains but what the user chose to keep.
    pub fn succeeded(&self) -> bool {
        let observed = &self.observed;
        let data_done = match &self.data {
            Data::Kept => true,
            Data::NotDeleted(_) => false,
            Data::Deleted { remaining } => remaining.is_empty(),
        };
        observed.uninstaller_error.is_none()
            && !observed.root_remains
            && observed.program_removed()
            && observed.shortcuts_remaining.is_empty()
            && data_done
            && !self.taskbar_marker_remains
    }

    /// What is left on the machine, one line each, for the result window and the report.
    pub fn leftovers(&self, uninstall_key: &str) -> Vec<String> {
        let observed = &self.observed;
        let mut lines = Vec::new();
        if let Some(error) = &observed.uninstaller_error {
            lines.push(format!("Velopack uninstaller: {error}"));
        }
        if observed.program_remains {
            lines.push(format!("Program: {}", self.install_root.display()));
        } else if observed.root_remains {
            lines.push(format!("Folder: {}", self.install_root.display()));
        }
        if observed.key_remains {
            lines.push(format!("Registry: HKEY_CURRENT_USER\\{uninstall_key}"));
        }
        for remaining in &observed.shortcuts_remaining {
            lines.push(format!(
                "{}: {}",
                remaining.shortcut.place(),
                remaining.path.display()
            ));
        }
        match &self.data {
            Data::Kept => {}
            Data::NotDeleted(reason) => {
                lines.push(format!("Your files were kept: {}.", reason.text()));
            }
            Data::Deleted { remaining } => {
                lines.extend(
                    remaining
                        .iter()
                        .map(|path| format!("Not deleted: {}", path.display())),
                );
            }
        }
        if self.taskbar_marker_remains {
            lines.push(
                "The taskbar auto-hide setting may still be on: Settings > Personalization > Taskbar > Taskbar behaviors."
                    .to_owned(),
            );
        }
        lines
    }

    /// The report written next to the logs (or in `%TEMP%` when the logs were deleted).
    pub fn report(&self, uninstall_key: &str, timestamp: &str) -> String {
        let verdict = if self.succeeded() {
            "succeeded"
        } else {
            "incomplete"
        };
        let data = match &self.data {
            Data::Kept => "kept (not requested)".to_owned(),
            Data::NotDeleted(reason) => format!("kept: {}", reason.text()),
            Data::Deleted { remaining } if remaining.is_empty() => "deleted".to_owned(),
            Data::Deleted { remaining } => format!("deleted except {} path(s)", remaining.len()),
        };
        let mut text = format!(
            "=== {timestamp} gloof uninstall {verdict}\ninstall root: {}\nuser data: {data}\n",
            self.install_root.display()
        );
        for line in self.leftovers(uninstall_key) {
            text.push_str("- ");
            text.push_str(&line);
            text.push('\n');
        }
        text.push('\n');
        text
    }
}

/// Where the report goes: the log folder when it still exists, else a file in `%TEMP%` (next to,
/// never inside, the self-removed work folder) when something must be reported, else nowhere.
pub fn report_destination(
    logs_dir: Option<&Path>,
    logs_dir_exists: bool,
    succeeded: bool,
    temp: &Path,
    id: &str,
) -> Option<PathBuf> {
    match logs_dir {
        Some(logs) if logs_dir_exists => Some(logs.join(REPORT_FILE)),
        _ if !succeeded => Some(temp.join(format!("{WORK_DIR_PREFIX}{id}.log"))),
        _ => None,
    }
}

/// Report file in the log folder.
pub const REPORT_FILE: &str = "uninstall.log";

#[cfg(test)]
mod tests {
    use super::*;

    fn os(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn modes_come_from_closed_arguments() {
        assert_eq!(parse_mode(&[]), Ok(Mode::Settings));
        assert_eq!(parse_mode(&os(&["--other"])), Ok(Mode::Settings));
        assert_eq!(parse_mode(&os(&["--uninstall"])), Ok(Mode::Confirm));
        // `--uninstall` takes nothing: extra words are not a confirmation request.
        assert_eq!(parse_mode(&os(&["--uninstall", "x"])), Ok(Mode::Settings));
        assert!(parse_mode(&os(&["--uninstall-run"])).is_err());
        assert!(parse_mode(&os(&["--uninstall-run", "--install-root"])).is_err());
        assert!(parse_mode(&os(&["--uninstall-run", "--install-root", "a", "--x"])).is_err());
        assert!(
            parse_mode(&os(&[
                "--uninstall-run",
                "--install-root",
                "a",
                "--install-root",
                "b"
            ]))
            .is_err()
        );
    }

    #[test]
    fn run_arguments_round_trip() {
        for delete_user_data in [false, true] {
            let request = RunRequest {
                install_root: PathBuf::from(r"C:\Users\Jean Dupont\AppData\Local\gloof"),
                delete_user_data,
            };
            let arguments = run_arguments(&request);
            assert_eq!(arguments[0], RUN_ARG);
            assert_eq!(parse_mode(&arguments), Ok(Mode::Run(request)));
        }
    }

    #[test]
    fn only_our_own_temporary_folder_is_ever_scheduled_for_removal() {
        let temp = Path::new(r"C:\Users\Jean Dupont\AppData\Local\Temp");
        let work = work_dir(temp, "42-7");
        assert_eq!(
            work,
            Path::new(r"C:\Users\Jean Dupont\AppData\Local\Temp\gloof-uninstall-42-7")
        );
        assert!(is_work_dir(&work, temp));
        assert_eq!(
            self_delete_command_line(&work, temp).unwrap(),
            "/D /C choice /C Y /N /D Y /T 3 >NUL & rmdir /S /Q \"C:\\Users\\Jean Dupont\\AppData\\Local\\Temp\\gloof-uninstall-42-7\""
        );
        for other in [
            temp.to_path_buf(),
            temp.join("gloof-uninstall-"),
            temp.join("gloof"),
            temp.join("x").join("gloof-uninstall-1"),
            PathBuf::from(r"C:\Users\Jean Dupont\AppData\Local\gloof"),
            PathBuf::from(r"C:\gloof-uninstall-1"),
        ] {
            assert!(!is_work_dir(&other, temp), "{}", other.display());
            assert_eq!(self_delete_command_line(&other, temp), None);
        }
    }

    fn removed() -> Observed {
        Observed::default()
    }

    #[test]
    fn user_files_are_deleted_only_once_nothing_can_use_them() {
        assert_eq!(deletion_allowed(&removed(), false, false), Ok(()));
        let program = Observed {
            program_remains: true,
            ..removed()
        };
        assert_eq!(
            deletion_allowed(&program, false, false),
            Err(KeepReason::ProgramRemains)
        );
        let key = Observed {
            key_remains: true,
            ..removed()
        };
        assert_eq!(
            deletion_allowed(&key, false, false),
            Err(KeepReason::ProgramRemains)
        );
        // An empty root waiting for Velopack's delayed removal does not block.
        let root = Observed {
            root_remains: true,
            ..removed()
        };
        assert_eq!(deletion_allowed(&root, false, false), Ok(()));
        assert_eq!(
            deletion_allowed(&removed(), true, false),
            Err(KeepReason::OtherInstallation)
        );
        assert_eq!(
            deletion_allowed(&removed(), false, true),
            Err(KeepReason::CoreRunning)
        );
    }

    fn outcome(observed: Observed, data: Data) -> Outcome {
        Outcome {
            install_root: PathBuf::from(r"C:\L\gloof"),
            observed,
            data,
            taskbar_marker_remains: false,
        }
    }

    #[test]
    fn the_verdict_requires_every_trace_gone() {
        let key = "Software\\X\\gloof";
        let clean = outcome(removed(), Data::Kept);
        assert!(clean.succeeded());
        assert!(clean.leftovers(key).is_empty());
        assert!(
            outcome(
                removed(),
                Data::Deleted {
                    remaining: Vec::new()
                }
            )
            .succeeded()
        );

        let partial = outcome(
            Observed {
                root_remains: true,
                key_remains: true,
                ..removed()
            },
            Data::NotDeleted(KeepReason::ProgramRemains),
        );
        assert!(!partial.succeeded());
        assert_eq!(
            partial.leftovers(key),
            [
                r"Folder: C:\L\gloof",
                r"Registry: HKEY_CURRENT_USER\Software\X\gloof",
                "Your files were kept: gloof is still installed.",
            ]
        );

        let locked = outcome(
            removed(),
            Data::Deleted {
                remaining: vec![PathBuf::from(r"C:\R\loof\x.json")],
            },
        );
        assert!(!locked.succeeded());
        assert_eq!(locked.leftovers(key), [r"Not deleted: C:\R\loof\x.json"]);

        let mut marker = outcome(removed(), Data::Kept);
        marker.taskbar_marker_remains = true;
        assert!(!marker.succeeded());
        assert!(marker.leftovers(key)[0].contains("auto-hide"));

        let failed = outcome(
            Observed {
                uninstaller_error: Some("timed out".into()),
                program_remains: true,
                root_remains: true,
                shortcuts_remaining: vec![
                    RemainingShortcut {
                        shortcut: Shortcut::RestoreTaskbar,
                        path: PathBuf::from(r"C:\P\s.lnk"),
                    },
                    RemainingShortcut {
                        shortcut: Shortcut::Startup,
                        path: PathBuf::from(r"C:\S\gloof.lnk"),
                    },
                ],
                ..removed()
            },
            Data::Kept,
        );
        assert_eq!(
            failed.leftovers(key),
            [
                "Velopack uninstaller: timed out",
                r"Program: C:\L\gloof",
                r"Start Menu: C:\P\s.lnk",
                r"Startup apps: C:\S\gloof.lnk",
            ]
        );
        let report = failed.report(key, "2026-10-05T12:00:00.000Z");
        assert!(report.starts_with("=== 2026-10-05T12:00:00.000Z gloof uninstall incomplete\n"));
        assert!(report.contains("user data: kept (not requested)\n"));
        assert!(report.contains("- Program: C:\\L\\gloof\n"));
    }

    #[test]
    fn the_verdict_checks_the_startup_and_settings_entries_too() {
        let names: Vec<&str> = Shortcut::ALL
            .iter()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(
            names,
            [
                "gloof \u{2013} Restore taskbar.lnk",
                "gloof Settings.lnk",
                "gloof.lnk"
            ]
        );
        // A Startup entry left behind fails the verdict like any other trace.
        let startup = outcome(
            Observed {
                shortcuts_remaining: vec![RemainingShortcut {
                    shortcut: Shortcut::Startup,
                    path: PathBuf::from(r"C:\S\gloof.lnk"),
                }],
                ..removed()
            },
            Data::Kept,
        );
        assert!(!startup.succeeded());
    }

    #[test]
    fn an_entry_is_removed_only_once_the_program_is_gone_and_only_if_it_is_ours() {
        use ShortcutFate::*;
        for shortcut in Shortcut::ALL {
            assert_eq!(shortcut_fate(shortcut, false, None, true), Gone);
        }
        // The Start Menu names are the program's own.
        assert_eq!(shortcut_fate(Shortcut::Settings, true, None, true), Remove);
        assert_eq!(
            shortcut_fate(Shortcut::RestoreTaskbar, true, None, false),
            Remains
        );
        // `Startup\gloof.lnk` is also the daily installation's name: only an entry that starts
        // something under the install root is the program's.
        assert_eq!(
            shortcut_fate(Shortcut::Startup, true, Some(true), true),
            Remove
        );
        assert_eq!(
            shortcut_fate(Shortcut::Startup, true, Some(true), false),
            Remains
        );
        assert_eq!(
            shortcut_fate(Shortcut::Startup, true, Some(false), true),
            NotOurs
        );
        assert_eq!(shortcut_fate(Shortcut::Startup, true, None, true), NotOurs);

        let root = Path::new(r"C:\Users\u\AppData\Local\gloof");
        assert!(target_in_root(
            Path::new(r"C:\Users\u\AppData\Local\gloof\current\gloof-core.exe"),
            root
        ));
        assert!(target_in_root(
            Path::new(r"c:\users\u\appdata\local\GLOOF\gloof.exe"),
            root
        ));
        assert!(!target_in_root(
            Path::new(r"C:\Users\u\AppData\Local\gloof-daily\bin\gloof-core.exe"),
            root
        ));
        assert!(!target_in_root(root, root));
    }

    #[test]
    fn the_report_follows_the_logs_and_never_lands_in_the_removed_folder() {
        let (logs, temp) = (Path::new(r"C:\R\gloof\logs"), Path::new(r"C:\T"));
        assert_eq!(
            report_destination(Some(logs), true, true, temp, "1"),
            Some(PathBuf::from(r"C:\R\gloof\logs\uninstall.log"))
        );
        assert_eq!(report_destination(Some(logs), false, true, temp, "1"), None);
        let fallback = report_destination(Some(logs), false, false, temp, "1").unwrap();
        assert_eq!(fallback, Path::new(r"C:\T\gloof-uninstall-1.log"));
        assert!(!fallback.starts_with(work_dir(temp, "1")));
        assert_eq!(
            report_destination(None, false, false, temp, "1"),
            Some(fallback)
        );
    }
}
