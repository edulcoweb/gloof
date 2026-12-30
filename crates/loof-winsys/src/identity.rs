//! App identity resolution: AUMID through the property store, UWP resolution through the
//! CoreWindow, **process AUMID** for packaged apps (WinAppSDK/Store) without a per-window AUMID,
//! fallback to the exe path. Assumes COM is initialized by the caller.

use core::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND, PROPERTYKEY};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};
use windows::core::{GUID, PCWSTR, PWSTR, w};

use crate::AppIdentity;

/// `PKEY_AppUserModel_ID` — property key read by the taskbar to group windows. Defined by hand
/// (well-known fmtid + pid) so as not to depend on a constant being exported.
pub(crate) const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 5,
};

/// Resolves the identity key, in order of reliability: AUMID on the window → AUMID through the
/// child CoreWindow of an `ApplicationFrameWindow` (bypasses `ApplicationFrameHost`) → **process
/// AUMID** (packaged WinAppSDK/Store apps without a per-window AUMID — the "official" AUMID the
/// taskbar uses; the exe path under `WindowsApps` carries the version, it would change on every
/// update) → exe.
pub(crate) fn identify(hwnd: HWND, class: &str, exe: &Option<String>) -> AppIdentity {
    if let Some(aumid) = window_aumid(hwnd) {
        return AppIdentity::Aumid(aumid);
    }
    if class == "ApplicationFrameWindow"
        && let Some(aumid) = uwp_aumid_via_corewindow(hwnd)
    {
        return AppIdentity::Aumid(aumid);
    }
    if let Some(aumid) = process_aumid(hwnd) {
        return AppIdentity::Aumid(aumid);
    }
    match exe {
        Some(path) => AppIdentity::Exe(squirrel_launcher(path).unwrap_or_else(|| path.clone())),
        None => AppIdentity::Unknown,
    }
}

/// The stable launcher of an application installed by Squirrel (Discord, Slack, GitHub Desktop…):
/// each update runs it from a new `<root>\app-<version>\<name>.exe`, while `<root>\<name>.exe`
/// (next to `Update.exe`) stays and starts the latest version. The shortcuts the installer creates
/// point to that launcher; identifying the windows and the pins by it keeps a pinned app merged
/// with its windows, and the same key across updates. `None` for any other layout.
pub fn squirrel_launcher(exe: &str) -> Option<String> {
    let path = std::path::Path::new(exe);
    let name = path.file_name()?;
    let version = path.parent()?;
    let root = version.parent()?;
    let folder = version.file_name()?.as_encoded_bytes();
    let versioned =
        folder.len() > 4 && folder[..4].eq_ignore_ascii_case(b"app-") && folder[4].is_ascii_digit();
    let launcher = root.join(name);
    (versioned && root.join("Update.exe").is_file() && launcher.is_file())
        .then(|| launcher.to_string_lossy().into_owned())
}

/// AUMID carried by the window, through its property store. `None` if absent/unreadable or COM
/// absent.
fn window_aumid(hwnd: HWND) -> Option<String> {
    // SAFETY: `SHGetPropertyStoreForWindow` requires COM (guaranteed by the caller), otherwise it
    // returns an error → `None`. `PropVariantToStringAlloc` allocates through CoTaskMemAlloc →
    // freed; the `PROPVARIANT` cleans itself up through its `Drop`.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let value = store.GetValue(&PKEY_APPUSERMODEL_ID).ok()?;
        let pwstr = PropVariantToStringAlloc(&value).ok()?;
        let s = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const c_void));
        s.filter(|s| !s.is_empty())
    }
}

/// AUMID of the **process** owning the window (`GetApplicationUserModelId`, appmodel): filled in
/// for any **packaged** process (WinAppSDK, Store, PWA), `None` otherwise
/// (`APPMODEL_ERROR_NO_APPLICATION` for a classic Win32 one). No COM — a plain kernel32 call on a
/// `PROCESS_QUERY_LIMITED_INFORMATION` handle.
fn process_aumid(hwnd: HWND) -> Option<String> {
    // SAFETY: process handle closed before exiting; the write into `buf` is bounded by `len`
    // (in/out); `WIN32_ERROR` is checked before reading the buffer.
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        // APPLICATION_USER_MODEL_ID_MAX_LENGTH = 130 (NUL included) → a single call is enough.
        let mut buf = [0u16; 130];
        let mut len = buf.len() as u32;
        let err = GetApplicationUserModelId(handle, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(handle);
        if err != ERROR_SUCCESS || len < 2 {
            return None; // not packaged (NO_APPLICATION) or buffer/access failure
        }
        Some(String::from_utf16_lossy(&buf[..len as usize - 1])) // len includes the NUL
    }
}

/// Descends to the child `CoreWindow` of an `ApplicationFrameWindow` and re-reads the AUMID there.
fn uwp_aumid_via_corewindow(frame: HWND) -> Option<String> {
    // SAFETY: read-only `FindWindowExW`; constant searched class.
    let core = unsafe {
        FindWindowExW(
            Some(frame),
            None,
            w!("Windows.UI.Core.CoreWindow"),
            PCWSTR::null(),
        )
    }
    .ok()?;
    window_aumid(core)
}

#[cfg(test)]
mod tests {
    use super::squirrel_launcher;

    fn install(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("loof-squirrel-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("app-1.0.9265")).unwrap();
        for file in ["Update.exe", "Discord.exe", "app-1.0.9265/Discord.exe"] {
            std::fs::write(root.join(file), b"").unwrap();
        }
        root
    }

    #[test]
    fn a_squirrel_version_is_identified_by_its_launcher() {
        let root = install("version");
        let running = root.join("app-1.0.9265").join("Discord.exe");
        assert_eq!(
            squirrel_launcher(&running.to_string_lossy()),
            Some(root.join("Discord.exe").to_string_lossy().into_owned())
        );
        assert_eq!(
            squirrel_launcher(&root.join("Discord.exe").to_string_lossy()),
            None,
            "the launcher is its own identity"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn without_update_exe_or_launcher_the_path_stays() {
        let root = install("partial");
        let running = root.join("app-1.0.9265").join("Discord.exe");
        std::fs::remove_file(root.join("Discord.exe")).unwrap();
        assert_eq!(squirrel_launcher(&running.to_string_lossy()), None);
        std::fs::write(root.join("Discord.exe"), b"").unwrap();
        std::fs::remove_file(root.join("Update.exe")).unwrap();
        assert_eq!(squirrel_launcher(&running.to_string_lossy()), None);
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(
            squirrel_launcher(r"C:\Program Files\app-store\Tool.exe"),
            None,
            "app- must be followed by a version"
        );
    }
}
