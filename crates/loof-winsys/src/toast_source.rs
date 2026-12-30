//! Opening the source of a notification of the system center, like a click on it in Windows.
//!
//! `UserNotificationListener` gives a notification's text and app, never what its click does: the
//! toast's `launch` argument and its `activationType` stay in the notification store of the
//! current user (`wpndatabase.db`, SQLite, read through the system's own `winsqlite3.dll`). From
//! them, in order:
//!
//! 1. a **protocol** toast opens its URI, as Windows does (`nimbra:notification?…`);
//! 2. a toast of an app that registered a **COM activator** (`CustomActivator` of its AUMID) gets
//!    its `launch` argument through `INotificationActivationCallback::Activate`;
//! 3. a **system** toast (`Windows.SystemToast.*`, no app behind it) opens the page that matches
//!    its source ([`system_page`]): a storage device opens This PC, where its drive is;
//! 4. any other toast launches its application by AUMID, as before.
//!
//! Only the core calls this, with a notification id it found in its own live list: the
//! renderer never supplies a URI, an AUMID or an argument.
//!
//! **Threading**: COM is initialized on the calling thread (the notifications thread).

use std::ffi::{CString, c_char, c_int, c_void};

use windows::Data::Xml::Dom::XmlDocument;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CLSIDFromString, CoCreateInstance, CoTaskMemFree,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath};
use windows::core::{GUID, HSTRING, PCWSTR};

use crate::launch::{LaunchTarget, launch, launch_path_args};

/// Opens what a click on notification `id`, shown under `aumid`, opens in Windows.
/// `Err(message)` when nothing could be opened.
pub fn open(id: u32, aumid: &str) -> Result<(), String> {
    let toast = stored_toast(id);
    if let Some(uri) = toast.as_ref().and_then(Toast::protocol_uri) {
        return launch_path_args(uri, "");
    }
    if let Some(toast) = toast.as_ref().filter(|t| !t.launch.is_empty())
        && let Some(clsid) = activator_of(aumid)
        && activate(clsid, aumid, &toast.launch).is_ok()
    {
        return Ok(());
    }
    if let Some(page) = system_page(aumid) {
        return launch_path_args(page, "");
    }
    launch(&LaunchTarget::Aumid(aumid.to_owned()))
}

/// The root of a stored toast: what its click does.
#[derive(Debug, Default, PartialEq, Eq)]
struct Toast {
    /// `launch`: the argument passed to the app, or the URI of a protocol toast.
    launch: String,
    /// `activationType`: `foreground` (default), `background`, `protocol`.
    activation_type: String,
}

impl Toast {
    /// The URI to open, for a protocol toast whose scheme is safe to hand to the shell.
    fn protocol_uri(&self) -> Option<&str> {
        (self.activation_type.eq_ignore_ascii_case("protocol") && is_openable_uri(&self.launch))
            .then_some(self.launch.as_str())
    }
}

/// Schemes the shell would resolve to a file, a folder, a search or a troubleshooter: never opened
/// from a notification, whatever its toast says.
const REFUSED_SCHEMES: [&str; 5] = ["file", "shell", "search-ms", "search", "ms-msdt"];

/// Is `uri` a URI with a scheme of its own (not a path), outside [`REFUSED_SCHEMES`]?
fn is_openable_uri(uri: &str) -> bool {
    let Some((scheme, rest)) = uri.split_once(':') else {
        return false;
    };
    let well_formed = scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    well_formed
        && !rest.is_empty()
        && !REFUSED_SCHEMES
            .iter()
            .any(|refused| scheme.eq_ignore_ascii_case(refused))
}

/// The page a system toast leads to, by its source (`Windows.SystemToast.<source>`). `None` for an
/// app's toast. A storage device asks for attention in This PC, where its drive appears; a source
/// with no known page opens Settings. To check against real toasts in acceptance.
fn system_page(aumid: &str) -> Option<&'static str> {
    let source = aumid.strip_prefix("Windows.SystemToast.")?;
    let page = match source.to_ascii_lowercase().as_str() {
        "autoplay" | "usb.notification" | "storsvc" => "shell:MyComputerFolder",
        "displaysettings" => "ms-settings:display",
        "devices" | "bthprintnotification" => "ms-settings:connecteddevices",
        _ => "ms-settings:",
    };
    Some(page)
}

/// Reads the root of toast `id` from the notification store. `None` when the store cannot be read
/// or no longer has it.
fn stored_toast(id: u32) -> Option<Toast> {
    let payload = store::payload(&store_path()?, id)?;
    root_of(&String::from_utf8_lossy(&payload))
}

/// `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`.
fn store_path() -> Option<String> {
    // SAFETY: the shell allocates a NUL-terminated path, copied by `to_string` then freed.
    let local = unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let copy = raw.to_string();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        copy.ok()?
    };
    Some(format!(
        r"{local}\Microsoft\Windows\Notifications\wpndatabase.db"
    ))
}

/// The `launch` and `activationType` of the `<toast>` root of `xml`.
fn root_of(xml: &str) -> Option<Toast> {
    let doc = XmlDocument::new().ok()?;
    doc.LoadXml(&HSTRING::from(xml)).ok()?;
    let root = doc.DocumentElement().ok()?;
    let attribute = |name: &str| {
        root.GetAttribute(&HSTRING::from(name))
            .map(|value| value.to_string())
            .unwrap_or_default()
    };
    Some(Toast {
        launch: attribute("launch"),
        activation_type: attribute("activationType"),
    })
}

/// The COM activator an unpackaged app registered for its toasts:
/// `HKCU\Software\Classes\AppUserModelId\<aumid>`, value `CustomActivator`.
fn activator_of(aumid: &str) -> Option<GUID> {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{aumid}"));
    let mut buffer = [0u16; 64];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: `buffer` and `size` describe the same writable memory; the strings live for the call.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            windows::core::w!("CustomActivator"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    // SAFETY: `RegGetValueW` wrote a NUL-terminated string into `buffer`.
    unsafe { CLSIDFromString(PCWSTR(buffer.as_ptr())) }.ok()
}

/// Hands `arguments` to the app's activator, as Windows does on a click.
fn activate(clsid: GUID, aumid: &str, arguments: &str) -> windows::core::Result<()> {
    // SAFETY: COM is initialized by the caller; the strings live for the call.
    unsafe {
        let callback: INotificationActivationCallback =
            CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)?;
        callback.Activate(&HSTRING::from(aumid), &HSTRING::from(arguments), &[])
    }
}

/// The notification store, read-only, through the system's SQLite (`winsqlite3.dll`, in every
/// Windows 10 and 11): no database engine shipped with gloof for one query per click.
mod store {
    use super::*;

    const SQLITE_OK: c_int = 0;
    const SQLITE_ROW: c_int = 100;
    const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;

    #[link(name = "winsqlite3", kind = "raw-dylib")]
    unsafe extern "system" {
        fn sqlite3_open_v2(
            filename: *const c_char,
            db: *mut *mut c_void,
            flags: c_int,
            vfs: *const c_char,
        ) -> c_int;
        fn sqlite3_close(db: *mut c_void) -> c_int;
        fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
        fn sqlite3_prepare_v2(
            db: *mut c_void,
            sql: *const c_char,
            bytes: c_int,
            statement: *mut *mut c_void,
            tail: *mut *const c_char,
        ) -> c_int;
        fn sqlite3_bind_int64(statement: *mut c_void, index: c_int, value: i64) -> c_int;
        fn sqlite3_step(statement: *mut c_void) -> c_int;
        fn sqlite3_column_blob(statement: *mut c_void, column: c_int) -> *const c_void;
        fn sqlite3_column_bytes(statement: *mut c_void, column: c_int) -> c_int;
        fn sqlite3_finalize(statement: *mut c_void) -> c_int;
    }

    const QUERY: &str = "SELECT Payload FROM Notification WHERE Id = ?1 AND Type = 'toast'";

    /// The XML payload of toast `id` in the store at `path`.
    pub(super) fn payload(path: &str, id: u32) -> Option<Vec<u8>> {
        let path = CString::new(path).ok()?;
        let sql = CString::new(QUERY).ok()?;
        let mut db = std::ptr::null_mut();
        // SAFETY: every pointer handed to SQLite lives for its call; the connection and the
        // statement are closed on every path below.
        unsafe {
            if sqlite3_open_v2(
                path.as_ptr(),
                &mut db,
                SQLITE_OPEN_READONLY,
                std::ptr::null(),
            ) != SQLITE_OK
            {
                sqlite3_close(db);
                return None;
            }
            // The notification service writes the store: wait for it rather than fail.
            sqlite3_busy_timeout(db, 500);
            let mut statement = std::ptr::null_mut();
            let mut payload = None;
            if sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut statement, std::ptr::null_mut())
                == SQLITE_OK
                && sqlite3_bind_int64(statement, 1, i64::from(id)) == SQLITE_OK
                && sqlite3_step(statement) == SQLITE_ROW
            {
                let bytes = sqlite3_column_bytes(statement, 0);
                let data = sqlite3_column_blob(statement, 0);
                if !data.is_null() && bytes > 0 {
                    payload = Some(
                        std::slice::from_raw_parts(data.cast::<u8>(), bytes as usize).to_vec(),
                    );
                }
            }
            sqlite3_finalize(statement);
            sqlite3_close(db);
            payload
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_protocol_toast_opens_its_uri() {
        let toast = Toast {
            launch: "nimbra:notification?action=open&id=1".to_owned(),
            activation_type: "protocol".to_owned(),
        };
        assert_eq!(
            toast.protocol_uri(),
            Some("nimbra:notification?action=open&id=1")
        );
    }

    #[test]
    fn an_app_toast_has_no_uri_to_open() {
        let toast = Toast {
            launch: "action=open&id=1".to_owned(),
            activation_type: String::new(),
        };
        assert_eq!(toast.protocol_uri(), None);
    }

    #[test]
    fn paths_and_shell_schemes_are_never_opened() {
        for uri in [
            r"C:\Windows\System32\cmd.exe",
            "file:///C:/Windows/System32/cmd.exe",
            "shell:startup",
            "SEARCH-MS:query=x",
            "ms-msdt:/id",
            "x:",
            "noscheme",
        ] {
            assert!(!is_openable_uri(uri), "{uri}");
        }
        assert!(is_openable_uri("ms-settings:display"));
        assert!(is_openable_uri("https://example.org"));
    }

    #[test]
    fn a_storage_device_opens_this_pc_and_an_app_has_no_system_page() {
        assert_eq!(
            system_page("Windows.SystemToast.AutoPlay"),
            Some("shell:MyComputerFolder")
        );
        assert_eq!(
            system_page("Windows.SystemToast.SomethingNew"),
            Some("ms-settings:")
        );
        assert_eq!(
            system_page("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
            None
        );
    }

    #[test]
    fn the_root_of_a_toast_gives_its_launch_and_activation() {
        let toast = root_of(
            r#"<toast launch="nimbra:open?a=1&amp;b=2" activationType="protocol"><visual/></toast>"#,
        );
        assert_eq!(
            toast,
            Some(Toast {
                launch: "nimbra:open?a=1&b=2".to_owned(),
                activation_type: "protocol".to_owned(),
            })
        );
    }
}
