//! The public Velopack installation of gloof: where it lives, how a binary knows that
//! it runs from it, and which user-data roots a full uninstallation removes.
//!
//! Velopack installs per user under `%LOCALAPPDATA%\gloof` (`Update.exe`, `current\`) and registers
//! `HKCU\<UNINSTALL_KEY>`. The same folder is the default profile's local root: caches and session
//! files that a setup or an uninstallation may remove (Velopack wipes the root on both, and kills
//! what runs from it; it reserves `app-*` and `staging`). The developer's daily installation
//! (under `%LOCALAPPDATA%\gloof-daily\bin`) and development builds never run from
//! there: the uninstall entry is offered to the public installation only, and a full
//! uninstallation keeps the data a daily installation shares (the default profile roots).

use std::path::{Path, PathBuf};

use crate::Profile;

/// Install root name under `%LOCALAPPDATA%`: the Velopack package id of the public product.
pub const PUBLIC_INSTALL_DIR: &str = "gloof";
/// Velopack's own executable at the install root, which owns `--uninstall`.
pub const UPDATE_EXE: &str = "Update.exe";
/// Apps & Features key of the public installation, under `HKEY_CURRENT_USER`.
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\gloof";
/// Start Menu entry created by the install hook of the core, in `FOLDERID_Programs`.
pub const RESCUE_SHORTCUT_FILE: &str = "gloof \u{2013} Restore taskbar.lnk";
/// Start Menu entry of Settings created by the install and update hooks of the core: a
/// system-level way into Settings that depends neither on the shell nor on its notification-area icon.
pub const SETTINGS_SHORTCUT_FILE: &str = "gloof Settings.lnk";
/// Logon entry of the public install, in the user's Startup folder (`FOLDERID_Startup`): created by
/// the setup (Velopack names it after the package title), then owned by the core's "Start with
/// Windows" setting and checked by the uninstaller.
pub const STARTUP_SHORTCUT_FILE: &str = "gloof.lnk";
/// Velopack package id of the disposable identity that the packaging and update tests install.
pub const PROBE_PACKAGE_ID: &str = "gloof.velopack-probe";
/// The probe's Settings entry: it never looks like, nor replaces, the public one.
pub const PROBE_SETTINGS_SHORTCUT_FILE: &str = "gloof probe Settings.lnk";
/// AppUserModelID of the Settings entry, also declared by the Settings process of the public
/// install: the Start menu lists applications by app id, and folded entries without one into the
/// shell's `velopack.gloof`, which then vanished from it.
pub const SETTINGS_APP_ID: &str = "gloof.settings";
/// AppUserModelID of the probe's Settings entry.
pub const PROBE_SETTINGS_APP_ID: &str = "gloof.velopack-probe.settings";
/// AppUserModelID of the Restore taskbar entry.
pub const RESCUE_APP_ID: &str = "gloof.rescue";

/// Argument of `gloof-settings.exe` that opens the uninstaller window instead of Settings, given by
/// the core's notification-area menu and by Settings itself.
pub const SETTINGS_UNINSTALL_ARG: &str = "--uninstall";

/// Argument of `gloof-settings.exe` that opens Carve, the compact editor, instead of full Settings:
/// given by the core's notification-area icon and the Launcher. A Settings that already runs
/// switches itself to Carve instead of starting another window.
pub const SETTINGS_CARVE_ARG: &str = "--carve";

/// Whether this process may offer "Uninstall gloof": it runs from the public installation, in
/// the default profile (a named or candidate profile never removes the default one's data).
pub fn uninstall_offered() -> bool {
    let default_profile = Profile::current().is_ok_and(|profile| *profile == Profile::DEFAULT);
    default_profile
        && std::env::current_exe()
            .ok()
            .and_then(|exe| public_install_root(&exe))
            .is_some()
}

/// The product executables, siblings in every installation: the only source of their names. Their
/// stems match the `[[bin]]` names of the crates.
pub const CORE_EXE: &str = "gloof-core.exe";
pub const GPUI_HOST_EXE: &str = "gloof-gpui-host.exe";
pub const SETTINGS_EXE: &str = "gloof-settings.exe";
pub const JUMPLIST_EXE: &str = "gloof-jumplist.exe";
pub const RESCUE_EXE: &str = "gloof-rescue.exe";
/// Stem of [`CORE_EXE`]: the identity Windows gives the core's own notification-area icon.
pub const CORE_STEM: &str = "gloof-core";

/// Executables of the `loof` era that a rescue still stops (`loof-ui-host.exe` is the web host,
/// retired), and the core's former stem, still found in saved notification-area state.
pub const LEGACY_EXES: [&str; 5] = [
    "loof-core.exe",
    "loof-gpui-host.exe",
    "loof-ui-host.exe",
    "loof-jumplist.exe",
    "loof-settings.exe",
];
pub const LEGACY_CORE_STEM: &str = "loof-core";

/// Directory of the active release under the install root.
const CURRENT_DIR: &str = "current";
/// Root of the daily installation, apart from the Velopack root that a setup wipes, and its
/// binaries folder.
const DAILY_INSTALL_ROOT: &str = "gloof-daily";
const DAILY_INSTALL_DIR: &str = "bin";

/// Install root (`%LOCALAPPDATA%\gloof`) when `exe` runs from its `current\` directory, else
/// `None`: development builds, the daily installation and disposable probe identities.
pub fn public_install_root(exe: &Path) -> Option<PathBuf> {
    public_install_root_in(exe, &dirs::data_local_dir()?)
}

/// `%LOCALAPPDATA%\gloof`, whether installed or not: the only root a full uninstallation accepts.
pub fn expected_public_install_root() -> Option<PathBuf> {
    dirs::data_local_dir().map(|local| local.join(PUBLIC_INSTALL_DIR))
}

/// Whether `root` is the public install root (`%LOCALAPPDATA%\gloof`), compared the Windows way. The
/// update test knobs are ignored there: unlike [`public_install_root`], it needs no running
/// executable, so the guardian, which runs from `%TEMP%`, can ask it about its transaction's root.
pub fn is_public_install_root(root: &Path) -> bool {
    dirs::data_local_dir().is_some_and(|local| is_public_install_root_in(root, &local))
}

/// [`is_public_install_root`] against an explicit `%LOCALAPPDATA%`.
pub fn is_public_install_root_in(root: &Path, local_app_data: &Path) -> bool {
    same_path(root, &local_app_data.join(PUBLIC_INSTALL_DIR))
}

/// [`public_install_root`] against an explicit `%LOCALAPPDATA%`.
pub fn public_install_root_in(exe: &Path, local_app_data: &Path) -> Option<PathBuf> {
    let root = local_app_data.join(PUBLIC_INSTALL_DIR);
    let directory = exe.parent()?;
    same_path(directory, &root.join(CURRENT_DIR)).then_some(root)
}

/// `Update.exe` of an install root.
pub fn update_exe(root: &Path) -> PathBuf {
    root.join(UPDATE_EXE)
}

/// The core of the active release of an install root: its absence means the program is gone even
/// when Velopack's delayed removal of the root has not run yet.
pub fn current_core_exe(root: &Path) -> PathBuf {
    root.join(CURRENT_DIR).join(CORE_EXE)
}

/// `current\` of an install root: the release Velopack replaces at each swap.
pub fn current_dir(root: &Path) -> PathBuf {
    root.join(CURRENT_DIR)
}

/// The update transaction of an install root: `<root>\update\`, outside what an update
/// replaces, wiped with the root by a setup or an uninstallation.
pub mod update {
    use std::path::{Path, PathBuf};

    const DIR: &str = "update";
    const TRANSACTION_FILE: &str = "transaction.json";
    const HISTORY_FILE: &str = "history.json";
    const DISMISSED_FILE: &str = "dismissed.json";
    const CHANNEL_FILE: &str = "channel.json";
    const AUTO_CHECK_FILE: &str = "auto_check.json";
    const TRANSACTIONS_FILE: &str = "transactions.json";
    const LOCK_FILE: &str = "guardian.lock";
    const GUARDIAN_DIR_PREFIX: &str = "gloof-guardian-";
    /// The full package of the release installed when the transaction opened, kept aside before N
    /// is downloaded (an SDK download deletes it).
    pub const PREVIOUS_PACKAGE: &str = "n-1.nupkg";
    /// The full package of the target release.
    pub const TARGET_PACKAGE: &str = "n.nupkg";
    /// Copy of `%APPDATA%\gloof` taken before the swap.
    pub const DATA_COPY: &str = "data";
    /// The data root as N left it, set aside by a rollback for the diagnostic.
    pub const FAILED_DATA: &str = "failed-data";
    /// Health proof written by the core of the target release.
    pub const HEALTH_FILE: &str = "health.json";
    pub const GUARDIAN_LOG: &str = "guardian.log";
    /// Environment variable that hands the transaction id to the core the guardian launches.
    pub const TRANSACTION_ENV: &str = "LOOF_UPDATE_TRANSACTION";
    /// Environment variable with which the guardian relaunches the installed release after a
    /// rollback it could not finish: that core starts its shell with the
    /// taskbar visible instead of handing the open transaction back. A later start retries it.
    pub const FALLBACK_ENV: &str = "LOOF_UPDATE_FALLBACK";

    pub fn dir(root: &Path) -> PathBuf {
        root.join(DIR)
    }

    /// The durable state of the open transaction, if any.
    pub fn transaction_file(root: &Path) -> PathBuf {
        dir(root).join(TRANSACTION_FILE)
    }

    /// Rollbacks per target version, kept across transactions (two of the same target
    /// stop the automatic offer).
    pub fn history_file(root: &Path) -> PathBuf {
        dir(root).join(HISTORY_FILE)
    }

    /// The release whose Bar element the user hid, kept across sessions.
    pub fn dismissed_file(root: &Path) -> PathBuf {
        dir(root).join(DISMISSED_FILE)
    }

    /// The release channel the user chose, owned by the core. It escapes the swap and
    /// the rollback, so the choice outlives the channel inscribed in whichever package is applied;
    /// a setup wipes it with the root and the channel becomes the setup's own again.
    pub fn channel_file(root: &Path) -> PathBuf {
        dir(root).join(CHANNEL_FILE)
    }

    /// Whether the core checks for updates on its own (*Check automatically*), owned by the
    /// core next to the channel and kept like it.
    pub fn auto_check_file(root: &Path) -> PathBuf {
        dir(root).join(AUTO_CHECK_FILE)
    }

    /// The recent closed transactions, as Settings shows them, kept by the core:
    /// `transaction.json` holds only the last transaction, and a new transaction removes the
    /// folders of the older ones with their logs.
    pub fn transactions_file(root: &Path) -> PathBuf {
        dir(root).join(TRANSACTIONS_FILE)
    }

    /// Held by the guardian while it runs: one guardian per install root.
    pub fn lock_file(root: &Path) -> PathBuf {
        dir(root).join(LOCK_FILE)
    }

    /// Where the core copies the guardian of transaction `id` before handing over:
    /// `%TEMP%\gloof-guardian-<id>\`, **outside the install root**. `Update.exe` stops every process
    /// running from under the root before it swaps, the guardian included. Same rule as
    /// the uninstaller's temporary copy.
    pub fn guardian_exe(id: &str) -> PathBuf {
        guardian_exe_in(&std::env::temp_dir(), id)
    }

    /// [`guardian_exe`] against an explicit temporary folder.
    pub fn guardian_exe_in(temp: &Path, id: &str) -> PathBuf {
        temp.join(format!("{GUARDIAN_DIR_PREFIX}{id}"))
            .join(super::RESCUE_EXE)
    }

    /// The guardian copies of every transaction in `temp`, whichever install root made them.
    pub fn guardian_copies_in(temp: &Path) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(temp) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with(GUARDIAN_DIR_PREFIX))
                    && entry.file_type().is_ok_and(|kind| kind.is_dir())
            })
            .map(|entry| entry.path())
            .collect()
    }

    /// The working folder of one transaction.
    pub fn transaction_dir(root: &Path, id: &str) -> PathBuf {
        dir(root).join(id)
    }
}

/// `%LOCALAPPDATA%\gloof-daily\bin`, where the developer's daily build is installed. Its
/// presence means another installation shares the default profile roots.
pub fn daily_install_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|local| local.join(DAILY_INSTALL_ROOT).join(DAILY_INSTALL_DIR))
}

/// `%LOCALAPPDATA%\loof\bin`, the daily installation of the `loof` era, which still shares the
/// legacy roots until a promotion of gloof removes it.
pub fn legacy_daily_install_dir() -> Option<PathBuf> {
    Profile::DEFAULT
        .legacy_local_dir()
        .map(|root| root.join(DAILY_INSTALL_DIR))
}

/// Whether `exe` runs from an installation of gloof, the public one or the developer's daily one.
/// A development build runs from a `target\` directory instead: on the default profile it shares
/// the configuration of the installed release, which may read an older schema.
pub fn runs_from_installation(exe: &Path) -> bool {
    match (dirs::data_local_dir(), daily_install_dir()) {
        (Some(local), Some(daily)) => runs_from_installation_in(exe, &local, &daily),
        _ => false,
    }
}

/// [`runs_from_installation`] against an explicit `%LOCALAPPDATA%` and daily installation.
pub fn runs_from_installation_in(exe: &Path, local_app_data: &Path, daily: &Path) -> bool {
    public_install_root_in(exe, local_app_data).is_some()
        || exe
            .parent()
            .is_some_and(|directory| same_path(directory, daily))
}

/// Where a running executable comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    /// The public Velopack release (`%LOCALAPPDATA%\gloof\current`).
    Public,
    /// The developer's daily installation, or the one of the `loof` era.
    Daily,
    /// Anything else: a build run from a `target\` directory.
    Development,
}

/// [`InstallKind`] of `exe` on this PC.
pub fn install_kind(exe: &Path) -> InstallKind {
    let Some(local) = dirs::data_local_dir() else {
        return InstallKind::Development;
    };
    let daily = local.join(DAILY_INSTALL_ROOT).join(DAILY_INSTALL_DIR);
    let legacy = Profile::DEFAULT
        .legacy_local_dir()
        .map(|root| root.join(DAILY_INSTALL_DIR));
    install_kind_in(exe, &local, &daily, legacy.as_deref())
}

/// [`install_kind`] against an explicit `%LOCALAPPDATA%`, daily installation and legacy daily one.
pub fn install_kind_in(
    exe: &Path,
    local_app_data: &Path,
    daily: &Path,
    legacy_daily: Option<&Path>,
) -> InstallKind {
    if public_install_root_in(exe, local_app_data).is_some() {
        return InstallKind::Public;
    }
    let in_daily = exe.parent().is_some_and(|directory| {
        std::iter::once(daily)
            .chain(legacy_daily)
            .any(|dir| same_path(directory, dir))
    });
    if in_daily {
        InstallKind::Daily
    } else {
        InstallKind::Development
    }
}

/// What a full uninstallation removes besides the install root: the default profile's roaming
/// root (settings, themes, effects, modules, per-surface state, recovery marker, and the logs of
/// every profile) and both roots of the `loof` era. The default local root is the install
/// root itself, which Velopack removes. Named profiles are never included.
pub fn user_data_dirs() -> Vec<PathBuf> {
    match (dirs::config_dir(), dirs::data_local_dir()) {
        (Some(appdata), Some(local)) => user_data_dirs_in(&appdata, &local),
        _ => Vec::new(),
    }
}

/// [`user_data_dirs`] against explicit `%APPDATA%` and `%LOCALAPPDATA%`.
pub fn user_data_dirs_in(appdata: &Path, local_app_data: &Path) -> Vec<PathBuf> {
    let legacy = Profile::DEFAULT.legacy_dir_name();
    vec![
        crate::public_roaming_dir_in(appdata),
        appdata.join(&legacy),
        local_app_data.join(&legacy),
    ]
}

/// Last check before a recursive removal: `path` is exactly one of [`user_data_dirs`].
pub fn is_user_data_dir(path: &Path) -> bool {
    match (dirs::config_dir(), dirs::data_local_dir()) {
        (Some(appdata), Some(local)) => is_user_data_dir_in(path, &appdata, &local),
        _ => false,
    }
}

/// [`is_user_data_dir`] against explicit `%APPDATA%` and `%LOCALAPPDATA%`.
pub fn is_user_data_dir_in(path: &Path, appdata: &Path, local_app_data: &Path) -> bool {
    user_data_dirs_in(appdata, local_app_data)
        .iter()
        .any(|candidate| same_path(candidate, path))
}

/// Windows path equality: case-insensitive, `/` and `\` alike, without a verbatim prefix or a
/// trailing separator.
pub fn same_path(left: &Path, right: &Path) -> bool {
    normalized(left) == normalized(right)
}

fn normalized(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_start_matches("\\\\?\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Moves an installed process out of the folder of its release. A process working from there
/// holds that folder open, and so does every program it starts without a folder of its own: an app
/// opened from a Dock or the Launcher keeps it open after the shell is gone, and Windows then
/// refuses the folder swap of the next update. Velopack starts the core from the release folder, so
/// the core leaves it first. Development builds are left where they were started.
pub fn leave_release_dir() {
    let (Ok(exe), Ok(cwd)) = (std::env::current_exe(), std::env::current_dir()) else {
        return;
    };
    if !runs_from_installation(&exe) {
        return;
    }
    let Some(release) = exe.parent() else {
        return;
    };
    let neutral = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
    if let Some(target) = working_dir_outside(&cwd, release, &neutral) {
        let _ = std::env::set_current_dir(target);
    }
}

/// `neutral` when `cwd` is `release` or lies under it, else `None`: a working folder elsewhere
/// is left as it is.
pub fn working_dir_outside(cwd: &Path, release: &Path, neutral: &Path) -> Option<PathBuf> {
    let (cwd, release) = (normalized(cwd), normalized(release));
    let inside = cwd == release || cwd.starts_with(&format!("{release}\\"));
    inside.then(|| neutral.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: &str = r"C:\Users\tester\AppData\Local";
    const ROAMING: &str = r"C:\Users\tester\AppData\Roaming";

    /// A process working from its release folder moves out, wherever it is under it; a folder
    /// that only shares the name's start stays.
    #[test]
    fn a_working_folder_in_the_release_moves_to_the_neutral_folder() {
        let release = Path::new(r"C:\Users\tester\AppData\Local\gloof\current");
        let home = Path::new(r"C:\Users\tester");
        for cwd in [
            r"C:\Users\tester\AppData\Local\gloof\current",
            r"c:\users\TESTER\appdata\local\gloof\Current\",
            r"C:\Users\tester\AppData\Local\gloof\current\assets",
            r"\\?\C:\Users\tester\AppData\Local\gloof\current",
        ] {
            let target = working_dir_outside(Path::new(cwd), release, home);
            assert_eq!(target.as_deref(), Some(home), "{cwd}");
        }
        for cwd in [
            r"C:\Users\tester",
            r"C:\Users\tester\AppData\Local\gloof",
            r"C:\Users\tester\AppData\Local\gloof\current-old",
        ] {
            assert_eq!(
                working_dir_outside(Path::new(cwd), release, home),
                None,
                "{cwd}"
            );
        }
    }

    /// Only the public and the daily installations count; a development build runs
    /// from its `target\` directory.
    #[test]
    fn a_development_build_does_not_run_from_an_installation() {
        let local = Path::new(LOCAL);
        let daily = Path::new(r"C:\Users\tester\AppData\Local\gloof-daily\bin");
        for exe in [
            r"C:\Users\tester\AppData\Local\gloof\current\gloof-core.exe",
            r"c:\users\TESTER\appdata\local\GLOOF-DAILY\Bin\gloof-core.exe",
        ] {
            assert!(
                runs_from_installation_in(Path::new(exe), local, daily),
                "{exe}"
            );
        }
        for exe in [
            r"D:\src\loof\target\debug\gloof-core.exe",
            r"C:\Users\tester\AppData\Local\gloof-daily\bin\nested\gloof-core.exe",
            r"C:\Users\tester\AppData\Local\gloof.velopack-probe\current\gloof-core.exe",
        ] {
            assert!(
                !runs_from_installation_in(Path::new(exe), local, daily),
                "{exe}"
            );
        }
    }

    #[test]
    fn an_executable_is_the_public_release_the_daily_install_or_a_development_build() {
        let local = Path::new(LOCAL);
        let daily = Path::new(r"C:\Users\tester\AppData\Local\gloof-daily\bin");
        let legacy = Path::new(r"C:\Users\tester\AppData\Local\loof\bin");
        let kind = |exe: &str| install_kind_in(Path::new(exe), local, daily, Some(legacy));
        assert_eq!(
            kind(r"C:\Users\tester\AppData\Local\gloof\current\gloof-core.exe"),
            InstallKind::Public
        );
        assert_eq!(
            kind(r"c:\users\TESTER\appdata\local\GLOOF-DAILY\Bin\gloof-core.exe"),
            InstallKind::Daily
        );
        assert_eq!(
            kind(r"C:\Users\tester\AppData\Local\loof\bin\loof-core.exe"),
            InstallKind::Daily
        );
        for exe in [
            r"D:\src\loof\target\debug\gloof-core.exe",
            r"C:\Users\tester\AppData\Local\gloof.velopack-probe\current\gloof-core.exe",
            r"C:\Users\tester\AppData\Local\gloof-daily\bin\nested\gloof-core.exe",
        ] {
            assert_eq!(kind(exe), InstallKind::Development, "{exe}");
        }
        // Without a legacy installation, the legacy folder is just another folder.
        assert_eq!(
            install_kind_in(
                Path::new(r"C:\Users\tester\AppData\Local\loof\bin\loof-core.exe"),
                local,
                daily,
                None
            ),
            InstallKind::Development
        );
    }

    #[test]
    fn only_the_current_release_of_the_public_install_is_public() {
        let local = Path::new(LOCAL);
        assert_eq!(
            public_install_root_in(
                Path::new(r"C:\Users\tester\AppData\Local\gloof\current\gloof-settings.exe"),
                local
            ),
            Some(PathBuf::from(r"C:\Users\tester\AppData\Local\gloof"))
        );
        // Case and a verbatim prefix do not matter.
        assert!(
            public_install_root_in(
                Path::new(r"\\?\c:\users\TESTER\appdata\local\GLOOF\Current\gloof-core.exe"),
                local
            )
            .is_some()
        );
        for exe in [
            // Root stub, disposable probe, daily installation, development build.
            r"C:\Users\tester\AppData\Local\gloof\gloof-core.exe",
            r"C:\Users\tester\AppData\Local\gloof.velopack-probe\current\gloof-core.exe",
            r"C:\Users\tester\AppData\Local\gloof-daily\bin\gloof-settings.exe",
            r"D:\src\loof\x\target\release\gloof-settings.exe",
            // Same names under another parent: not the user's install.
            r"D:\copy\gloof\current\gloof-settings.exe",
            r"C:\Users\tester\AppData\Local\gloof\current\nested\gloof-settings.exe",
            // The temporary copy that runs the uninstallation.
            r"C:\Users\tester\AppData\Local\Temp\gloof-uninstall-1\gloof-settings.exe",
        ] {
            assert_eq!(public_install_root_in(Path::new(exe), local), None, "{exe}");
        }
    }

    #[test]
    fn the_public_install_root_is_known_without_an_executable() {
        let local = Path::new(LOCAL);
        for public in [
            r"C:\Users\tester\AppData\Local\gloof",
            r"\\?\c:\users\TESTER\appdata\local\GLOOF\",
            "C:/Users/tester/AppData/Local/gloof",
        ] {
            assert!(
                is_public_install_root_in(Path::new(public), local),
                "{public}"
            );
        }
        for other in [
            r"C:\Users\tester\AppData\Local\gloof.velopack-probe",
            r"D:\src\loof\x\artifacts\velopack\b7-P02\install",
            r"C:\Users\tester\AppData\Local\gloof\current",
            r"C:\Users\tester\AppData\Local\Temp\gloof-guardian-1",
        ] {
            assert!(
                !is_public_install_root_in(Path::new(other), local),
                "{other}"
            );
        }
    }

    #[test]
    fn install_root_paths() {
        let root = Path::new(r"C:\L\gloof");
        assert_eq!(update_exe(root), Path::new(r"C:\L\gloof\Update.exe"));
        assert_eq!(
            current_core_exe(root),
            Path::new(r"C:\L\gloof\current\gloof-core.exe")
        );
        assert!(UNINSTALL_KEY.ends_with(r"\Uninstall\gloof"));
    }

    /// The transaction lives under the install root, outside `current\`.
    #[test]
    fn update_paths_stay_outside_the_replaced_release() {
        let root = Path::new(r"C:\L\gloof");
        assert_eq!(
            update::transaction_file(root),
            Path::new(r"C:\L\gloof\update\transaction.json")
        );
        // The guardian runs from outside the root: Update.exe stops what runs under it.
        let guardian = update::guardian_exe_in(Path::new(r"C:\T"), "t1");
        assert_eq!(
            guardian,
            Path::new(r"C:\T\gloof-guardian-t1\gloof-rescue.exe")
        );
        assert!(!guardian.starts_with(root));
        assert_eq!(
            update::transaction_dir(root, "t1").join(update::PREVIOUS_PACKAGE),
            Path::new(r"C:\L\gloof\update\t1\n-1.nupkg")
        );
        for path in [
            update::transaction_file(root),
            update::history_file(root),
            update::lock_file(root),
        ] {
            assert!(!path.starts_with(current_dir(root)), "{}", path.display());
        }
    }

    #[test]
    fn user_data_is_the_default_roaming_root_and_the_legacy_roots_only() {
        let (roaming, local) = (Path::new(ROAMING), Path::new(LOCAL));
        assert_eq!(
            user_data_dirs_in(roaming, local),
            [
                PathBuf::from(r"C:\Users\tester\AppData\Roaming\gloof"),
                PathBuf::from(r"C:\Users\tester\AppData\Roaming\loof"),
                PathBuf::from(r"C:\Users\tester\AppData\Local\loof"),
            ]
        );
        // Never the install root itself (Velopack's own), nor a named profile, nor a parent.
        for path in [
            r"C:\Users\tester\AppData\Local\gloof",
            r"C:\Users\tester\AppData\Roaming\gloof-profile-gpui",
            r"C:\Users\tester\AppData\Local\gloof-profile-gpui",
            r"C:\Users\tester\AppData\Roaming\loof-profile-gpui",
            r"C:\Users\tester\AppData\Local\loof-profile-gpui",
            r"C:\Users\tester\AppData\Roaming",
            r"C:\Users\tester\AppData\Local",
            r"C:\Users\tester\AppData\Roaming\gloof\logs",
            r"C:\",
        ] {
            assert!(
                !is_user_data_dir_in(Path::new(path), roaming, local),
                "{path}"
            );
        }
        assert!(is_user_data_dir_in(
            Path::new(r"c:\users\tester\appdata\roaming\GLOOF\"),
            roaming,
            local
        ));
        // The log folder of every profile lives inside the public roaming root.
        let logs = Profile::DEFAULT.logs_dir_in(roaming);
        assert!(logs.starts_with(&user_data_dirs_in(roaming, local)[0]));
    }

    #[test]
    fn the_daily_installation_stays_out_of_the_install_root() {
        let daily = daily_install_dir().unwrap();
        let local = dirs::data_local_dir().unwrap();
        assert_eq!(daily, local.join("gloof-daily").join("bin"));
        // Component-wise: `gloof-daily` is not inside the Velopack root `gloof`.
        assert!(!daily.starts_with(expected_public_install_root().unwrap()));
        assert_eq!(
            legacy_daily_install_dir(),
            Some(local.join("loof").join("bin"))
        );
    }
}
