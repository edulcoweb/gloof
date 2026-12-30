//! The files gloof shares: a `.gloof-theme`, a `.gloof-effect` or a `.gloof-setup` opens in
//! Settings on a double click, which shows what it is and asks before adding it to the library.
//!
//! The install and update hooks (re)write the association, the uninstall hook removes it; only the
//! public install owns it, like the Start menu entries: a development build, the daily installation
//! or the probe never takes the files over. It lives under the current user's classes
//! (`HKCU\Software\Classes`), no elevation needed:
//!
//! - the extension key names gloof's ProgId (its default value) and lists it under
//!   `OpenWithProgids`, so that another application keeps its place in "Open with";
//! - the ProgId says what the file is, gives Settings' icon and the command
//!   `"<current>\gloof-settings.exe" --open="%1"`. The target lives under `current\`, which every
//!   update swaps in place: the same keys stay right.
//!
//! The uninstaller removes the ProgIds, and an extension key only while it still names gloof.
//! Failures are reported, never fail a hook.

use std::path::{Path, PathBuf};

use loof_profile::install;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_NONE, REG_SZ, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::core::{HSTRING, PCWSTR};

/// Where the current user's file types live.
const CLASSES: &str = r"Software\Classes";
/// What Settings is asked to open (`launch` in Settings reads it).
const OPEN_ARGUMENT: &str = "--open=";

/// A file type gloof owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileType {
    extension: &'static str,
    prog_id: &'static str,
    /// What Explorer says the file is.
    description: &'static str,
}

const FILE_TYPES: [FileType; 3] = [
    FileType {
        extension: ".gloof-theme",
        prog_id: "gloof.theme",
        description: "gloof Theme",
    },
    FileType {
        extension: ".gloof-effect",
        prog_id: "gloof.effect",
        description: "gloof Effect",
    },
    FileType {
        extension: ".gloof-setup",
        prog_id: "gloof.setup",
        description: "gloof shared desktop",
    },
];

/// One value to write: the key under the classes, the value's name (`None`: the key's default),
/// and its text (`None`: an empty `REG_NONE`, as `OpenWithProgids` wants).
#[derive(Debug, PartialEq, Eq)]
struct Entry {
    key: String,
    name: Option<&'static str>,
    text: Option<String>,
}

fn class_key(name: &str) -> String {
    format!(r"{CLASSES}\{name}")
}

/// Every value of the association, for Settings at `settings`.
fn entries(settings: &Path) -> Vec<Entry> {
    let exe = settings.to_string_lossy();
    let mut entries = Vec::new();
    for file_type in FILE_TYPES {
        let extension = class_key(file_type.extension);
        let prog_id = class_key(file_type.prog_id);
        entries.extend([
            Entry {
                key: extension.clone(),
                name: None,
                text: Some(file_type.prog_id.to_owned()),
            },
            Entry {
                key: format!(r"{extension}\OpenWithProgids"),
                name: Some(file_type.prog_id),
                text: None,
            },
            Entry {
                key: prog_id.clone(),
                name: None,
                text: Some(file_type.description.to_owned()),
            },
            Entry {
                key: format!(r"{prog_id}\DefaultIcon"),
                name: None,
                text: Some(format!("\"{exe}\",0")),
            },
            Entry {
                key: format!(r"{prog_id}\shell\open\command"),
                name: None,
                text: Some(format!("\"{exe}\" {OPEN_ARGUMENT}\"%1\"")),
            },
        ]);
    }
    entries
}

/// Settings of the public install, when the running core is it.
fn public_settings() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let local = dirs::data_local_dir()?;
    let current = crate::rescue_shortcut::public_current_dir(&exe, &local)?;
    Some(current.join(install::SETTINGS_EXE))
}

/// Writes the association from the install and update hooks.
pub fn register() {
    let Some(settings) = public_settings() else {
        return;
    };
    let mut failed = false;
    for entry in entries(&settings) {
        if let Err(error) = write(&entry) {
            eprintln!(
                "[loof-core] file type not registered ({}): {error}",
                entry.key
            );
            failed = true;
        }
    }
    if !failed {
        notify_shell();
    }
}

/// Removes the association from the uninstall hook: the ProgIds, and an extension that still
/// names gloof (another application may have taken it since).
pub fn remove() {
    if public_settings().is_none() {
        return;
    }
    for file_type in FILE_TYPES {
        let extension = class_key(file_type.extension);
        if default_text(&extension).as_deref() == Some(file_type.prog_id) {
            report(delete_tree(&extension), &extension);
        } else {
            report(
                delete_tree(&format!(r"{extension}\OpenWithProgids")),
                &extension,
            );
        }
        let prog_id = class_key(file_type.prog_id);
        report(delete_tree(&prog_id), &prog_id);
    }
    notify_shell();
}

fn report(result: Result<(), String>, key: &str) {
    if let Err(error) = result {
        eprintln!("[loof-core] file type not removed ({key}): {error}");
    }
}

fn write(entry: &Entry) -> Result<(), String> {
    let key = HSTRING::from(entry.key.as_str());
    let name = entry.name.map(HSTRING::from);
    let name = name
        .as_ref()
        .map_or(PCWSTR::null(), |name| PCWSTR(name.as_ptr()));
    let status = match &entry.text {
        Some(text) => {
            // REG_SZ: UTF-16 with its terminating zero.
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = u32::try_from(wide.len() * 2).map_err(|_| "value too long".to_owned())?;
            // SAFETY: valid strings; `wide` outlives the call and holds `bytes` bytes.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &key,
                    name,
                    REG_SZ.0,
                    Some(wide.as_ptr().cast()),
                    bytes,
                )
            }
        }
        // SAFETY: valid strings; an empty value.
        None => unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, name, REG_NONE.0, None, 0) },
    };
    checked(status)
}

/// The default value of a key of the classes, when it is text.
fn default_text(key: &str) -> Option<String> {
    let key = HSTRING::from(key);
    let mut size = 0u32;
    // SAFETY: valid strings; a size query, then a read into a buffer of that size.
    unsafe {
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
        if status != ERROR_SUCCESS || size == 0 || size > 4096 {
            return None;
        }
        let mut wide = vec![0u16; (size as usize).div_ceil(2)];
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(wide.as_mut_ptr().cast()),
            Some(&mut size),
        );
        if status != ERROR_SUCCESS {
            return None;
        }
        let end = wide
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(wide.len());
        Some(String::from_utf16_lossy(&wide[..end]))
    }
}

fn delete_tree(key: &str) -> Result<(), String> {
    // SAFETY: a valid string; deletes a key of the current user's classes and what is under it.
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    checked(status)
}

fn checked(status: WIN32_ERROR) -> Result<(), String> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("{status:?}"))
    }
}

/// Explorer rereads the file types: the icons and the double click follow at once.
fn notify_shell() {
    // SAFETY: a notification without items.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_file_opens_in_settings_with_its_path() {
        let settings = Path::new(r"C:\Users\a\AppData\Local\gloof\current\gloof-settings.exe");
        let entries = entries(settings);
        let command = entries
            .iter()
            .find(|entry| entry.key == r"Software\Classes\gloof.theme\shell\open\command")
            .and_then(|entry| entry.text.as_deref());
        assert_eq!(
            command,
            Some(r#""C:\Users\a\AppData\Local\gloof\current\gloof-settings.exe" --open="%1""#)
        );
        let extension = entries
            .iter()
            .find(|entry| entry.key == r"Software\Classes\.gloof-setup" && entry.name.is_none());
        assert_eq!(
            extension.and_then(|entry| entry.text.as_deref()),
            Some("gloof.setup")
        );
        assert!(entries.iter().any(|entry| {
            entry.key == r"Software\Classes\.gloof-effect\OpenWithProgids"
                && entry.name == Some("gloof.effect")
                && entry.text.is_none()
        }));
    }

    #[test]
    fn the_three_shared_files_are_owned_and_nothing_else() {
        let extensions: Vec<_> = FILE_TYPES.iter().map(|file| file.extension).collect();
        assert_eq!(
            extensions,
            [".gloof-theme", ".gloof-effect", ".gloof-setup"]
        );
        assert_eq!(entries(Path::new("s.exe")).len(), 5 * FILE_TYPES.len());
    }
}
