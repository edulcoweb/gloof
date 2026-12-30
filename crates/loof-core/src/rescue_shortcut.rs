//! Start Menu entry "gloof – Restore taskbar" pointing to the installed `gloof-rescue.exe`.
//! A tester whose taskbar stays hidden finds it by pressing Win
//! and typing "taskbar", instead of typing a path into Win+R.
//!
//! Only the public Velopack install (`%LOCALAPPDATA%\gloof\current\gloof-core.exe`) owns the entry:
//! disposable probe identities and development builds never create it. The install and update hooks
//! (re)create it, the uninstall hook removes it. Failures are reported but never fail a hook. The
//! entry declares an AppUserModelID of its own (`gloof.rescue`): without one, the Start menu folded it
//! into the shell's `velopack.gloof` application.

use std::path::{Path, PathBuf};

/// Shared with the uninstaller, which checks the hook removed it.
const SHORTCUT_FILE: &str = loof_profile::install::RESCUE_SHORTCUT_FILE;
const DESCRIPTION: &str = "Bring the Windows taskbar back if gloof left it hidden";

/// `current\` directory of the public install when `exe` runs from it. This is the one rule for
/// "the public install" ([`loof_profile::install::public_install_root_in`]), shared with the
/// Settings entry: a package of the same name installed elsewhere (`--installto`) is not it.
pub(crate) fn public_current_dir<'a>(exe: &'a Path, local_app_data: &Path) -> Option<&'a Path> {
    loof_profile::install::public_install_root_in(exe, local_app_data)?;
    exe.parent()
}

/// [`public_current_dir`] for the running executable, against the real `%LOCALAPPDATA%`.
fn running_public_current_dir(exe: &Path) -> Option<PathBuf> {
    let local = dirs::data_local_dir()?;
    public_current_dir(exe, &local).map(Path::to_path_buf)
}

fn shortcut_path() -> Option<PathBuf> {
    loof_winsys::launch::start_menu_programs_folder().map(|folder| folder.join(SHORTCUT_FILE))
}

pub(crate) fn initialize_com() {
    // SAFETY: STA init on the hook thread before any shell COM call; an existing apartment is kept.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
    }
}

/// Creates or refreshes the entry from the install and update hooks.
pub fn install() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(current) = running_public_current_dir(&exe) else {
        return;
    };
    let Some(lnk) = shortcut_path() else {
        eprintln!("[loof-core] Start Menu folder unavailable: no Restore taskbar entry");
        return;
    };
    initialize_com();
    let rescue = current.join(loof_profile::install::RESCUE_EXE);
    if let Err(error) = loof_winsys::launch::create_shortcut_with_app_id(
        &lnk.to_string_lossy(),
        &rescue.to_string_lossy(),
        &current.to_string_lossy(),
        DESCRIPTION,
        &exe.to_string_lossy(),
        Some(loof_profile::install::RESCUE_APP_ID),
    ) {
        eprintln!("[loof-core] Restore taskbar entry not written: {error}");
    }
}

/// Rewrites the entry when it no longer declares its own app id. Velopack's update runs its own
/// shortcut pass *after* the update hook: every shortcut that targets the install folder gets the
/// `velopack.gloof` id and the shell's icon, and the Start menu folds the three entries into one.
/// The core calls this at startup, off the start path; COM must be initialized. An absent
/// entry is left to the hooks.
pub fn repair() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if running_public_current_dir(&exe).is_none() {
        return;
    }
    let Some(lnk) = shortcut_path().filter(|lnk| lnk.is_file()) else {
        return;
    };
    let expected = loof_profile::install::RESCUE_APP_ID;
    if loof_winsys::launch::shortcut_app_id(&lnk.to_string_lossy()).as_deref() != Some(expected) {
        install();
    }
}

/// Removes the entry from the uninstall hook.
pub fn remove() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if running_public_current_dir(&exe).is_none() {
        return;
    }
    if let Some(lnk) = shortcut_path() {
        match std::fs::remove_file(&lnk) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => eprintln!("[loof-core] Restore taskbar entry not removed: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: &str = r"C:\Users\u\AppData\Local";

    fn public(exe: &str) -> Option<&Path> {
        public_current_dir(Path::new(exe), Path::new(LOCAL))
    }

    #[test]
    fn only_the_public_install_owns_the_entry() {
        assert_eq!(
            public(r"C:\Users\u\AppData\Local\gloof\current\gloof-core.exe"),
            Some(Path::new(r"C:\Users\u\AppData\Local\gloof\current"))
        );
        let probe = r"C:\Users\u\AppData\Local\gloof.velopack-probe\current\gloof-core.exe";
        assert_eq!(public(probe), None);
        let stub = r"C:\Users\u\AppData\Local\gloof\gloof-core.exe";
        assert_eq!(public(stub), None);
        let development = r"D:\src\loof\x\target\release\gloof-core.exe";
        assert_eq!(public(development), None);
    }

    #[test]
    fn an_installto_root_is_not_the_public_install() {
        // Same folder name as the public install, elsewhere: neither Start Menu entry is created.
        assert_eq!(public(r"D:\gloof\current\gloof-core.exe"), None);
    }
}
