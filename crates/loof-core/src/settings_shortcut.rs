//! Start Menu entry "gloof Settings" pointing to the installed `gloof-settings.exe`: Settings
//! is reachable from Windows search whatever the state of the shell or of its notification-area icon.
//!
//! The install and update hooks (re)create it, the uninstall hook removes it. The target lives under
//! `current\`, which every update swaps in place: the hook of the new release rewrites the same
//! `.lnk`, so an update neither duplicates the entry nor leaves a stale target. Failures are reported
//! but never fail a hook.
//!
//! Two identities own an entry, under different names so that a disposable install never looks like,
//! nor replaces, the public one:
//! - the public install (`%LOCALAPPDATA%\gloof\current`): `gloof Settings.lnk`;
//! - the disposable Velopack probe (`gloof.velopack-probe`, wherever it is installed, since the
//!   tests use `--installto`): `gloof probe Settings.lnk`.
//!
//! Development builds and the daily installation never own one. The shortcut declares an
//! AppUserModelID of its own (`gloof.settings`), which the Settings process of the public install
//! declares too: Settings is its own application, not the shell's `velopack.<package id>`. Without
//! it, the Start menu folded the entry and the shell's into one, and showed only Settings.

use std::path::{Path, PathBuf};

use loof_profile::install;

/// Description shown by the shell search and the Start Menu tooltip.
const DESCRIPTION: &str = "Open the gloof settings";
/// Velopack manifest of a release, next to its executables.
const MANIFEST_FILE: &str = "sq.version";

/// Which installation a hook runs from.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Identity {
    Public,
    Probe,
}

impl Identity {
    fn app_id(self) -> &'static str {
        match self {
            Self::Public => install::SETTINGS_APP_ID,
            Self::Probe => install::PROBE_SETTINGS_APP_ID,
        }
    }

    fn shortcut_file(self) -> &'static str {
        match self {
            Self::Public => install::SETTINGS_SHORTCUT_FILE,
            Self::Probe => install::PROBE_SETTINGS_SHORTCUT_FILE,
        }
    }
}

/// Text of the first `<id>` element of a Velopack manifest: the package id.
fn manifest_package_id(manifest: &str) -> Option<&str> {
    let start = manifest.find("<id>")? + "<id>".len();
    let end = manifest[start..].find("</id>")? + start;
    Some(manifest[start..end].trim())
}

/// The identity owning `exe` (a core running from a `current\` directory) and that directory.
/// `local_app_data` names the public install; `manifest` is the content of `current\sq.version`.
fn owner<'a>(
    exe: &'a Path,
    local_app_data: &Path,
    manifest: Option<&str>,
) -> Option<(Identity, &'a Path)> {
    // The same rule as the Restore taskbar entry: one definition of "the public install".
    if let Some(current) = crate::rescue_shortcut::public_current_dir(exe, local_app_data) {
        return Some((Identity::Public, current));
    }
    let current = exe.parent()?;
    let named_current = current
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("current"));
    let is_probe =
        named_current && manifest.and_then(manifest_package_id) == Some(install::PROBE_PACKAGE_ID);
    is_probe.then_some((Identity::Probe, current))
}

fn running_owner() -> Option<(Identity, PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    let local = dirs::data_local_dir()?;
    let current = exe.parent()?;
    let manifest = std::fs::read_to_string(current.join(MANIFEST_FILE)).ok();
    owner(&exe, &local, manifest.as_deref()).map(|(identity, dir)| (identity, dir.to_owned()))
}

fn shortcut_path(identity: Identity) -> Option<PathBuf> {
    loof_winsys::launch::start_menu_programs_folder()
        .map(|folder| folder.join(identity.shortcut_file()))
}

/// Creates or refreshes the entry from the install and update hooks.
pub fn install() {
    let Some((identity, current)) = running_owner() else {
        return;
    };
    let Some(lnk) = shortcut_path(identity) else {
        eprintln!("[loof-core] Start Menu folder unavailable: no Settings entry");
        return;
    };
    crate::rescue_shortcut::initialize_com();
    let settings = current.join(install::SETTINGS_EXE);
    if let Err(error) = loof_winsys::launch::create_shortcut_with_app_id(
        &lnk.to_string_lossy(),
        &settings.to_string_lossy(),
        &current.to_string_lossy(),
        DESCRIPTION,
        &settings.to_string_lossy(),
        Some(identity.app_id()),
    ) {
        eprintln!("[loof-core] Settings entry not written: {error}");
    }
}

/// Rewrites the entry when Velopack's shortcut pass took its app id after an update, like
/// [`crate::rescue_shortcut::repair`]. COM must be initialized; an absent entry is left to the hooks.
pub fn repair() {
    let Some((identity, _)) = running_owner() else {
        return;
    };
    let Some(lnk) = shortcut_path(identity).filter(|lnk| lnk.is_file()) else {
        return;
    };
    if loof_winsys::launch::shortcut_app_id(&lnk.to_string_lossy()).as_deref()
        != Some(identity.app_id())
    {
        install();
    }
}

/// Removes the entry from the uninstall hook.
pub fn remove() {
    let Some((identity, _)) = running_owner() else {
        return;
    };
    if let Some(lnk) = shortcut_path(identity) {
        match std::fs::remove_file(&lnk) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => eprintln!("[loof-core] Settings entry not removed: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: &str = r"C:\Users\u\AppData\Local";
    const PROBE_MANIFEST: &str = "<?xml version=\"1.0\"?><package><metadata>\
        <id>gloof.velopack-probe</id><version>0.1.0</version></metadata></package>";

    const PUBLIC_MANIFEST: &str = "<package><metadata><id>gloof</id></metadata></package>";

    fn owner_of(exe: &str, manifest: Option<&str>) -> Option<Identity> {
        owner(Path::new(exe), Path::new(LOCAL), manifest).map(|(identity, _)| identity)
    }

    #[test]
    fn public_install_owns_the_public_entry() {
        let exe = Path::new(r"C:\Users\u\AppData\Local\gloof\current\gloof-core.exe");
        assert_eq!(
            owner(exe, Path::new(LOCAL), None),
            Some((
                Identity::Public,
                Path::new(r"C:\Users\u\AppData\Local\gloof\current")
            ))
        );
    }

    #[test]
    fn probe_is_recognised_by_its_manifest_wherever_it_is_installed() {
        let smoke = r"D:\src\loof\x\artifacts\velopack\smoke-install\current\gloof-core.exe";
        assert_eq!(owner_of(smoke, Some(PROBE_MANIFEST)), Some(Identity::Probe));
        let default_root = r"C:\Users\u\AppData\Local\gloof.velopack-probe\current\gloof-core.exe";
        assert_eq!(
            owner_of(default_root, Some(PROBE_MANIFEST)),
            Some(Identity::Probe)
        );
    }

    #[test]
    fn nothing_else_owns_an_entry() {
        // Development build, daily installation: no Velopack layout, no manifest.
        assert_eq!(
            owner_of(r"D:\src\loof\x\target\release\gloof-core.exe", None),
            None
        );
        assert_eq!(
            owner_of(
                r"C:\Users\u\AppData\Local\gloof-daily\bin\gloof-core.exe",
                None
            ),
            None
        );
        // The root stub is not `current\`.
        assert_eq!(
            owner_of(
                r"C:\Users\u\AppData\Local\gloof.velopack-probe\gloof.exe",
                Some(PROBE_MANIFEST)
            ),
            None
        );
        // A package named like the public one but installed elsewhere (`--installto`) is neither
        // the public install nor the probe, whatever the other Start Menu entry does.
        assert_eq!(
            owner_of(r"D:\gloof\current\gloof-core.exe", Some(PUBLIC_MANIFEST)),
            None
        );
        // Another package installed elsewhere is not the probe.
        let other = "<package><metadata><id>gloof</id></metadata></package>";
        assert_eq!(
            owner_of(r"D:\apps\gloof\current\gloof-core.exe", Some(other)),
            None
        );
        // A missing or unreadable manifest never grants ownership.
        assert_eq!(owner_of(r"D:\apps\x\current\gloof-core.exe", None), None);
    }

    #[test]
    fn entry_names_never_collide() {
        assert_ne!(
            Identity::Public.shortcut_file(),
            Identity::Probe.shortcut_file()
        );
        assert!(Identity::Probe.shortcut_file().contains("probe"));
        assert!(!Identity::Public.shortcut_file().contains("probe"));
        assert!(Identity::Public.shortcut_file().ends_with(".lnk"));
    }

    #[test]
    fn manifest_id_is_the_first_id_element() {
        assert_eq!(
            manifest_package_id(PROBE_MANIFEST),
            Some("gloof.velopack-probe")
        );
        assert_eq!(manifest_package_id("<package></package>"), None);
        assert_eq!(manifest_package_id("<id>unterminated"), None);
    }
}
