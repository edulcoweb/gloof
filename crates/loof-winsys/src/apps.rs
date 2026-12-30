//! Installed applications, as the Start menu lists them: the items of `shell:AppsFolder`.
//!
//! That virtual folder is the shell's own merge of the packaged applications (Store, MSIX, PWA)
//! and of the Start menu shortcuts, per user and per machine, already deduplicated and named. It
//! is read on demand: nothing is indexed nor watched ([performance] contract).

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2,
    KNOWN_FOLDER_FLAG, SHGetKnownFolderItem, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{GUID, Interface, PWSTR};

/// `System.Link.TargetParsingPath`: the target of the Start menu shortcut behind an item.
const PKEY_LINK_TARGET_PARSING_PATH: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
    pid: 2,
};

/// `System.Link.Arguments`: the arguments of that shortcut.
const PKEY_LINK_ARGUMENTS: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x436f2667_14e2_4feb_b30a_146c53b5b674),
    pid: 100,
};

/// One item of `shell:AppsFolder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    /// The item's name inside `AppsFolder`, which `shell:AppsFolder\<app_id>` launches: the AUMID
    /// of a packaged application, the AppUserModelID a Start menu shortcut declares, or the one
    /// Windows derives from the shortcut's target path (`{known folder}\…\app.exe`).
    pub app_id: String,
    /// Display name, as the Start menu shows it.
    pub name: String,
    /// Target of the Start menu shortcut behind the item; `None` for a packaged application.
    pub target: Option<String>,
    /// The shortcut passes arguments to its target (a web application, a profile, a mode).
    pub arguments: bool,
}

/// Every item of `shell:AppsFolder`, in the shell's order. Assumes COM is initialized by the
/// caller (STA); an empty list when the shell refuses the folder.
pub fn installed() -> Vec<InstalledApp> {
    // SAFETY: COM is initialized by the caller. Every interface is released by its `Drop`; every
    // string the shell allocates is copied then freed by `take`.
    unsafe {
        let Ok(folder) =
            SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KNOWN_FOLDER_FLAG(0), None)
        else {
            return Vec::new();
        };
        let Ok(items) =
            folder.BindToHandler::<_, IEnumShellItems>(None::<&IBindCtx>, &BHID_EnumItems)
        else {
            return Vec::new();
        };
        let mut apps = Vec::new();
        loop {
            let mut slot: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0;
            if items.Next(&mut slot, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = slot[0].take() else {
                break;
            };
            let Some(app_id) = item
                .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                .ok()
                .and_then(|text| take(text))
            else {
                continue;
            };
            let Some(name) = item
                .GetDisplayName(SIGDN_NORMALDISPLAY)
                .ok()
                .and_then(|text| take(text))
            else {
                continue;
            };
            let properties = item.cast::<IShellItem2>().ok();
            let text = |key: &PROPERTYKEY| {
                properties
                    .as_ref()
                    .and_then(|properties| properties.GetString(key).ok())
                    .and_then(|text| take(text))
            };
            apps.push(InstalledApp {
                app_id,
                name,
                target: text(&PKEY_LINK_TARGET_PARSING_PATH),
                arguments: text(&PKEY_LINK_ARGUMENTS).is_some(),
            });
        }
        apps
    }
}

/// The target of the Start menu shortcut behind the item `app_id` of `shell:AppsFolder`, and
/// whether it passes arguments; `None` for a packaged application or an unknown item. Assumes COM
/// is initialized by the caller.
pub fn shortcut_of(app_id: &str) -> Option<(String, bool)> {
    if app_id.is_empty() {
        return None;
    }
    let wide: Vec<u16> = app_id.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated wide string valid for the duration of the call; COM is initialized by
    // the caller; the strings the shell allocates are copied then freed by `take`.
    unsafe {
        let item: IShellItem2 = windows::Win32::UI::Shell::SHCreateItemInKnownFolder(
            &FOLDERID_AppsFolder,
            KNOWN_FOLDER_FLAG(0),
            windows::core::PCWSTR(wide.as_ptr()),
        )
        .ok()?;
        let text = |key: &PROPERTYKEY| item.GetString(key).ok().and_then(|text| take(text));
        let target = text(&PKEY_LINK_TARGET_PARSING_PATH)?;
        Some((target, text(&PKEY_LINK_ARGUMENTS).is_some()))
    }
}

/// Copies then frees a string allocated by the shell; `None` when it is empty.
///
/// # Safety
/// `text` must be a NUL-terminated string allocated by `CoTaskMemAlloc`, not used afterwards.
unsafe fn take(text: PWSTR) -> Option<String> {
    // SAFETY: guaranteed by the caller.
    unsafe {
        let copy = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const core::ffi::c_void));
        copy.filter(|copy| !copy.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Empirical probe** (ignored in CI: depends on the installed applications). Prints the
    /// shape of the list, never its content beyond a few samples.
    ///
    /// `cargo test -p loof-winsys -- --ignored --nocapture installed_probe`
    #[test]
    #[ignore]
    fn installed_probe() {
        // SAFETY: STA init for this test thread; ignored if already initialized.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let started = std::time::Instant::now();
        let apps = installed();
        println!("{} items in {:?}", apps.len(), started.elapsed());
        let packaged = apps.iter().filter(|app| app.target.is_none()).count();
        let exe = apps
            .iter()
            .filter(|app| {
                app.target
                    .as_deref()
                    .is_some_and(|target| target.to_lowercase().ends_with(".exe"))
            })
            .count();
        let derived = apps.iter().filter(|app| app.app_id.contains('\\')).count();
        let with_arguments = apps.iter().filter(|app| app.arguments).count();
        println!(
            "without target {packaged}, exe target {exe}, path-derived id {derived}, arguments {with_arguments}"
        );
        let limit = std::env::var("LOOF_APPS_PROBE")
            .ok()
            .and_then(|limit| limit.parse().ok())
            .unwrap_or(0);
        for app in apps.iter().take(limit) {
            println!("{app:?}");
        }
    }
}

#[cfg(test)]
mod shortcut_probe {
    /// **Empirical probe** (ignored in CI): `LOOF_PROBE_APP_ID=<app id> cargo test -p loof-winsys
    /// -- --ignored --nocapture shortcut_of_probe`.
    #[test]
    #[ignore]
    fn shortcut_of_probe() {
        // SAFETY: STA init for this test thread; ignored if already initialized.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let id = std::env::var("LOOF_PROBE_APP_ID").unwrap_or_default();
        println!("{id}: {:?}", super::shortcut_of(&id));
    }
}
