//! Application launching.
//!
//! **A single path**, `ShellExecuteExW`, to cover the whole panel without activation COM or shell
//! elevation:
//! - **exe / `.lnk`** → direct path (the shell resolves the shortcut, applies the `working dir`, etc.);
//! - **packaged app / UWP / PWA** → pseudo-path `shell:AppsFolder\<AUMID>` (the applications' virtual
//!   folder) — the shell activates the app by its AUMID without us touching
//!   `IApplicationActivationManager` (fallback noted if an AUMID ever resists).
//!
//! Non-blocking for the core: `SEE_MASK_NOASYNC` only guarantees that our wide strings stay valid
//! for the duration of the call (we do not return before); `SEE_MASK_FLAG_NO_UI` prevents a system
//! error box from being displayed in our place.

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::SIGDN_NORMALDISPLAY;
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, FOLDERID_Programs, FOLDERID_Startup, IShellItem, IShellLinkW,
    KNOWN_FOLDER_FLAG, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHCreateItemInKnownFolder,
    SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Interface, PCWSTR};

/// Display name of an `AppsFolder` app, from its AUMID — "Zen Browser" rather than
/// `F0DC299D809B9700`.
///
/// Without it, a pinned app identified by AUMID is labelled with **its AUMID**: unreadable tooltip,
/// and an absurd initial if the icon is missing (the "F" of `F0DC…`).
///
/// **No `KF_FLAG_DONT_VERIFY`**: we want the call to fail if the AUMID is not registered (the
/// "per-window" AUMIDs that some apps declare are not). Assumes COM is initialized; `None` = no
/// name, the caller falls back to its default.
pub fn aumid_display_name(aumid: &str) -> Option<String> {
    if aumid.is_empty() {
        return None;
    }
    let wide: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated wide string valid for the duration of the call; `GetDisplayName`
    // allocates a string that we free with `CoTaskMemFree` after copying.
    unsafe {
        let item: IShellItem = SHCreateItemInKnownFolder(
            &FOLDERID_AppsFolder,
            KNOWN_FOLDER_FLAG(0),
            PCWSTR(wide.as_ptr()),
        )
        .ok()?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
        s.filter(|s| !s.is_empty())
    }
}

/// Launch target, aligned on [`AppIdentity`](crate::AppIdentity) (a pinned app's grouping key is
/// the corresponding window's — trivial matching).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchTarget {
    /// Path of an executable **or** of a `.lnk` shortcut — launched as is.
    Path(String),
    /// AUMID of a packaged app/PWA — launched through `shell:AppsFolder\<AUMID>`.
    Aumid(String),
}

impl LaunchTarget {
    /// Pseudo-path passed to `ShellExecuteExW` (raw path, or the applications' virtual folder).
    fn shell_path(&self) -> String {
        match self {
            LaunchTarget::Path(p) => p.clone(),
            LaunchTarget::Aumid(aumid) => format!("shell:AppsFolder\\{aumid}"),
        }
    }
}

/// Launches the target. `Err(message)` if the shell refuses (path not found, unknown AUMID…). Never
/// elevates: an app that requires elevation will trigger the standard UAC prompt, not a shell
/// elevation.
pub fn launch(target: &LaunchTarget) -> Result<(), String> {
    let file = wide(&target.shell_path());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info` and `file` live until the end of the call (synchronous through NOASYNC); all
    // the unset pointers are null (Default), the shell treats them as absent.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| format!("ShellExecuteExW: {e}"))
}

/// Runs a **jump list task**: an exe **plus arguments** (`steam.exe` `-exitsteam`,
/// `firefox.exe --new-window`…). Same `ShellExecuteExW` path as [`launch`], but with `lpParameters`
/// set. No elevation (standard UAC if the app requires it). Empty `args` → no parameter passed.
pub fn launch_path_args(path: &str, args: &str) -> Result<(), String> {
    let file = wide(path);
    let params = wide(args); // lives until the end of the call, even if `args` is empty
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: if args.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(params.as_ptr())
        },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info`, `file`, `params` live until the end of the call (synchronous through
    // NOASYNC).
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| format!("ShellExecuteExW: {e}"))
}

/// Resolves a `.lnk` shortcut to its **target path** (the executable it points to). Used for
/// matching pinned apps: the grouping key of a pinned `.lnk` becomes that of the target exe, hence
/// **equal to the open window's** — the pinned app blends into it (without this, the key would be
/// the `.lnk` path, never equal to the exe). The **launch**, for its part, stays on the `.lnk` (the
/// shortcut's working dir, args, "run as" preserved). Assumes COM is initialized by the caller.
/// `None` if the resolution fails (advanced/MSI shortcut without a file path, empty target, COM
/// absent).
pub fn resolve_shortcut(lnk_path: &str) -> Option<String> {
    // SAFETY: COM initialized by the caller; all failures → `None`. The COM objects are released
    // through their `Drop`; `buf` is sized to MAX_PATH, `GetPath` writes a NUL-terminated string.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        let wide = wide(lnk_path);
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 260]; // MAX_PATH
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let target = String::from_utf16_lossy(&buf[..end]);
        (!target.is_empty()).then_some(target)
    }
}

/// The user's Start Menu `Programs` folder (`FOLDERID_Programs`), redirection included. `None` if
/// the shell cannot resolve it.
pub fn start_menu_programs_folder() -> Option<std::path::PathBuf> {
    known_folder(&FOLDERID_Programs)
}

/// The user's Startup folder (`FOLDERID_Startup`), whose shortcuts Windows starts at logon,
/// redirection included. `None` if the shell cannot resolve it.
pub fn startup_folder() -> Option<std::path::PathBuf> {
    known_folder(&FOLDERID_Startup)
}

fn known_folder(id: &windows::core::GUID) -> Option<std::path::PathBuf> {
    // SAFETY: the shell allocates the returned path; it is copied, then freed by `CoTaskMemFree`.
    unsafe {
        let path = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let folder = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const core::ffi::c_void));
        folder
            .filter(|folder| !folder.is_empty())
            .map(std::path::PathBuf::from)
    }
}

/// Writes a `.lnk` shortcut to `target`, replacing any existing one. The icon is taken from
/// `icon_path` (index 0). Assumes COM is initialized by the caller.
pub fn create_shortcut(
    lnk_path: &str,
    target: &str,
    working_directory: &str,
    description: &str,
    icon_path: &str,
) -> Result<(), String> {
    create_shortcut_with_app_id(
        lnk_path,
        target,
        working_directory,
        description,
        icon_path,
        None,
    )
}

/// [`create_shortcut`], declaring `app_id` as the shortcut's AppUserModelID when there is one. The
/// Start menu lists applications by app id, and it may fold a shortcut that declares none into the
/// application of the same install folder: gloof's own entries (Settings, Restore taskbar) took the
/// place of the `velopack.gloof` entry of the shell. An explicit id keeps each one listed.
pub fn create_shortcut_with_app_id(
    lnk_path: &str,
    target: &str,
    working_directory: &str,
    description: &str,
    icon_path: &str,
    app_id: Option<&str>,
) -> Result<(), String> {
    // SAFETY: COM is initialized by the caller; every wide string outlives the call that uses it.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| format!("ShellLink: {error}"))?;
        link.SetPath(PCWSTR(wide(target).as_ptr()))
            .map_err(|error| format!("SetPath: {error}"))?;
        link.SetWorkingDirectory(PCWSTR(wide(working_directory).as_ptr()))
            .map_err(|error| format!("SetWorkingDirectory: {error}"))?;
        link.SetDescription(PCWSTR(wide(description).as_ptr()))
            .map_err(|error| format!("SetDescription: {error}"))?;
        link.SetIconLocation(PCWSTR(wide(icon_path).as_ptr()), 0)
            .map_err(|error| format!("SetIconLocation: {error}"))?;
        if let Some(app_id) = app_id {
            set_app_id(&link, app_id)?;
        }
        let persist: IPersistFile = link
            .cast()
            .map_err(|error| format!("IPersistFile: {error}"))?;
        persist
            .Save(PCWSTR(wide(lnk_path).as_ptr()), true)
            .map_err(|error| format!("Save {lnk_path}: {error}"))
    }
}

/// Writes `app_id` into the property store of `link`, as the `VT_LPWSTR` the shell expects.
///
/// # Safety
/// COM must be initialized on the calling thread.
unsafe fn set_app_id(link: &IShellLinkW, app_id: &str) -> Result<(), String> {
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PVCHF_DEFAULT, PropVariantChangeType,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    let store: IPropertyStore = link
        .cast()
        .map_err(|error| format!("IPropertyStore: {error}"))?;
    let text = PROPVARIANT::from(app_id);
    let mut value = PROPVARIANT::default();
    // SAFETY: both variants are valid for the call; `value` owns the converted string.
    unsafe {
        PropVariantChangeType(&mut value, &text, PVCHF_DEFAULT, VT_LPWSTR)
            .map_err(|error| format!("app id: {error}"))?;
        store
            .SetValue(&crate::identity::PKEY_APPUSERMODEL_ID, &value)
            .map_err(|error| format!("SetValue app id: {error}"))?;
        store
            .Commit()
            .map_err(|error| format!("Commit app id: {error}"))
    }
}

/// The AppUserModelID a shortcut declares, `None` when it declares none or cannot be read.
///
/// COM must be initialized on the calling thread.
pub fn shortcut_app_id(lnk_path: &str) -> Option<String> {
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    // SAFETY: COM is initialized by the caller; the read string is freed after its copy.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist
            .Load(PCWSTR(wide(lnk_path).as_ptr()), STGM_READ)
            .ok()?;
        let store: IPropertyStore = link.cast().ok()?;
        let value = store
            .GetValue(&crate::identity::PKEY_APPUSERMODEL_ID)
            .ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let app_id = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const core::ffi::c_void));
        app_id.filter(|id| !id.is_empty())
    }
}

/// NUL-terminated UTF-16 for the `PCWSTR` APIs.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aumid_becomes_apps_folder_path() {
        let t = LaunchTarget::Aumid("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into());
        assert_eq!(
            t.shell_path(),
            "shell:AppsFolder\\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"
        );
    }

    #[test]
    fn exe_path_is_passed_through() {
        let t = LaunchTarget::Path("C:\\Tools\\zed.exe".into());
        assert_eq!(t.shell_path(), "C:\\Tools\\zed.exe");
    }

    /// Full round trip: we build a shortcut to the test exe (guaranteed to exist), then resolve it
    /// — validates the `IShellLinkW`/`IPersistFile` chain end to end, target found again.
    #[test]
    fn resolve_shortcut_roundtrip() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: COM (STA) init for this test thread; ignored if already initialized.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let target = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let lnk =
            std::env::temp_dir().join(format!("loof-shortcut-test-{}.lnk", std::process::id()));
        let lnk_str = lnk.to_string_lossy().into_owned();

        // SAFETY: COM initialized above; the `wide(...)` values live for the duration of each call.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(PCWSTR(wide(&target).as_ptr())).unwrap();
            let persist: IPersistFile = link.cast().unwrap();
            persist.Save(PCWSTR(wide(&lnk_str).as_ptr()), true).unwrap();
        }

        let resolved = resolve_shortcut(&lnk_str).expect("the .lnk resolves to its target");
        assert!(
            resolved.eq_ignore_ascii_case(&target),
            "resolved target {resolved} != {target}"
        );
        let _ = std::fs::remove_file(&lnk);
    }

    #[test]
    fn created_shortcut_resolves_to_its_target_and_is_replaced() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: STA init for this test thread; ignored if already initialized.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let target = std::env::current_exe().unwrap();
        let target_str = target.to_string_lossy().into_owned();
        let directory = target.parent().unwrap().to_string_lossy().into_owned();
        let lnk = std::env::temp_dir().join(format!(
            "loof-created-shortcut-test-{}.lnk",
            std::process::id()
        ));
        let lnk_str = lnk.to_string_lossy().into_owned();

        for _ in 0..2 {
            create_shortcut(&lnk_str, &target_str, &directory, "test", &target_str)
                .expect("the shortcut is written, then overwritten");
        }
        let resolved = resolve_shortcut(&lnk_str).expect("the created .lnk resolves");
        assert!(resolved.eq_ignore_ascii_case(&target_str));
        let _ = std::fs::remove_file(&lnk);
    }

    #[test]
    fn a_created_shortcut_declares_its_app_id() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: STA init for this test thread; ignored if already initialized.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let target = std::env::current_exe().unwrap();
        let target_str = target.to_string_lossy().into_owned();
        let directory = target.parent().unwrap().to_string_lossy().into_owned();
        let lnk = std::env::temp_dir().join(format!(
            "loof-app-id-shortcut-test-{}.lnk",
            std::process::id()
        ));
        let lnk_str = lnk.to_string_lossy().into_owned();
        create_shortcut(&lnk_str, &target_str, &directory, "test", &target_str)
            .expect("the shortcut is written");
        let without = shortcut_app_id(&lnk_str);
        create_shortcut_with_app_id(
            &lnk_str,
            &target_str,
            &directory,
            "test",
            &target_str,
            Some("gloof.settings"),
        )
        .expect("the shortcut is rewritten");
        let with = shortcut_app_id(&lnk_str);
        let _ = std::fs::remove_file(&lnk);
        assert_eq!(without, None);
        assert_eq!(with.as_deref(), Some("gloof.settings"));
        assert_eq!(
            shortcut_app_id(&lnk_str),
            None,
            "a missing shortcut has none"
        );
    }

    #[test]
    fn start_menu_programs_folder_is_resolved() {
        let folder = start_menu_programs_folder().expect("FOLDERID_Programs resolves");
        assert!(folder.is_absolute());
    }

    /// **Empirical probe** (ignored in CI: depends on the installed apps). Does the
    /// [`aumid_in_apps_folder`] criterion tell a real packaged AUMID apart from the "per-profile"
    /// AUMID that Firefox derivatives (Zen) set?
    ///
    /// `cargo test -p loof-winsys -- --ignored --nocapture aumid_probe`
    #[test]
    #[ignore]
    fn aumid_probe() {
        // SAFETY: COM (STA) required by the shell; init at the top of the test.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        for aumid in [
            "F0DC299D809B9700", // Zen: AUMID without `!` — IS in AppsFolder
            "AmazonVideo.PrimeVideo_pwbj9vvecjh7j!PWA", // packaged PWA
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", // Store
            "bc0c9776.5dcef9ab", // window AUMID, absent from AppsFolder
            "",                 // empty
            "anything_that_does_not_exist", // negative control
        ] {
            println!("{:>50} -> name = {:?}", aumid, aumid_display_name(aumid));
        }
    }

    /// **Empirical probe**: is the icon of a pinned app identified by an AUMID **without `!`**
    /// (Zen) extracted? Without an exe (an AUMID pinned app has none), the only possible source is
    /// `AppsFolder`.
    ///
    /// `cargo test -p loof-winsys -- --ignored --nocapture icon_probe`
    ///
    /// `LOOF_ICON_PROBE` overrides the probed identities with a `;`-separated list, so any reported
    /// icon can be diagnosed without editing this file:
    /// `LOOF_ICON_PROBE="Microsoft.WindowsCalculator_8wekyb3d8bbwe!App" cargo test ...`
    #[test]
    #[ignore]
    fn icon_probe() {
        // SAFETY: COM (STA) required by the shell.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let dir = std::env::temp_dir().join("loof-icon-probe");
        let _ = std::fs::create_dir_all(&dir);
        let from_env = std::env::var("LOOF_ICON_PROBE").ok();
        let identities: Vec<String> = match from_env.as_deref() {
            Some(list) if !list.trim().is_empty() => {
                list.split(';').map(|s| s.trim().to_owned()).collect()
            }
            _ => [
                "F0DC299D809B9700",
                "AmazonVideo.PrimeVideo_pwbj9vvecjh7j!PWA",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        };
        for aumid in identities {
            let aumid = aumid.as_str();
            let out =
                crate::icons::extract(0, &crate::AppIdentity::Aumid(aumid.into()), &None, &dir);
            println!(
                "{:>45} -> source={:<12} size={:?} png={}",
                aumid,
                out.source,
                out.size,
                out.png.is_some()
            );
        }
    }
}
