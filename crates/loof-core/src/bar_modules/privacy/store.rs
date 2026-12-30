//! What the Privacy Module reads from Windows: the consent store, which records for each app
//! when it last started and stopped using the microphone and the camera, and the processes that
//! run, which tell a record that is still true from one an app crashed without closing.
//!
//! The store is `HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\
//! {microphone,webcam}`: one key per packaged app (its package family name) and, under
//! `NonPackaged`, one per desktop program (its path, `\` written `#`), each with the FILETIMEs
//! `LastUsedTimeStart` and `LastUsedTimeStop`; a stop of 0 means "in use". Nothing here writes, and
//! nothing here changes a consent.

use std::collections::HashSet;
use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_ENUMERATE_SUB_KEYS, KEY_NOTIFY, KEY_QUERY_VALUE,
    REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, REG_NOTIFY_THREAD_AGNOSTIC, REG_QWORD,
    REG_VALUE_TYPE, RegCloseKey, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows::Win32::System::Threading::{
    CreateEventW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, SetEvent, WaitForMultipleObjects,
};
use windows::core::{PCWSTR, PWSTR, w};

const STORE: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

/// A device the store records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Device {
    Microphone,
    Camera,
}

impl Device {
    pub(super) const ALL: [Self; 2] = [Self::Microphone, Self::Camera];

    /// The key of the device under the store.
    fn key(self) -> &'static str {
        match self {
            Self::Microphone => "microphone",
            Self::Camera => "webcam",
        }
    }
}

/// An app the store says uses a device, before anyone checked that it still runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub device: Device,
    /// The package family name of a packaged app, the path (`#` for `\`) of the others.
    pub key: String,
    pub packaged: bool,
    /// `LastUsedTimeStart`, a FILETIME.
    pub start: u64,
}

/// Whether a record's two FILETIMEs say "in use": it started, and has not stopped.
pub(super) fn in_use(start: u64, stop: u64) -> bool {
    start != 0 && stop == 0
}

// ── Registry ─────────────────────────────────────────────────────────────────────────────────

/// An open key, closed with it.
struct Key(HKEY);

impl Key {
    fn open(
        parent: HKEY,
        path: &str,
        access: windows::Win32::System::Registry::REG_SAM_FLAGS,
    ) -> Option<Self> {
        let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let mut key = HKEY::default();
        // SAFETY: a NUL-terminated local path and a local key handle.
        unsafe { RegOpenKeyExW(parent, PCWSTR(wide.as_ptr()), None, access, &mut key) }
            .is_ok()
            .then_some(Self(key))
    }

    /// The names of the subkeys.
    fn children(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut index = 0;
        loop {
            let mut buffer = [0u16; 520];
            let mut length = buffer.len() as u32;
            // SAFETY: a local buffer and its length.
            let read = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    Some(PWSTR(buffer.as_mut_ptr())),
                    &mut length,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if read != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&buffer[..length as usize]));
            index += 1;
        }
        names
    }

    /// A QWORD value, `0` when it is absent or of another type.
    fn qword(&self, name: PCWSTR) -> u64 {
        let mut value = 0u64;
        let mut size = size_of::<u64>() as u32;
        let mut kind = REG_VALUE_TYPE::default();
        // SAFETY: a local value and its size.
        let read = unsafe {
            RegQueryValueExW(
                self.0,
                name,
                None,
                Some(&mut kind),
                Some((&mut value as *mut u64).cast()),
                Some(&mut size),
            )
        };
        if read == ERROR_SUCCESS && kind == REG_QWORD && size == 8 {
            value
        } else {
            0
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is owned by `self` and closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// The records of `device` whose times say "in use": the packaged apps, then the others.
fn records_of(device: Device) -> Vec<Record> {
    let mut records = Vec::new();
    let Some(root) = Key::open(
        HKEY_CURRENT_USER,
        &format!(r"{STORE}\{}", device.key()),
        KEY_ENUMERATE_SUB_KEYS | KEY_QUERY_VALUE,
    ) else {
        return records;
    };
    let mut collect = |parent: &Key, name: &str, packaged: bool, path: &str| {
        let Some(key) = Key::open(parent.0, name, KEY_QUERY_VALUE) else {
            return;
        };
        let (start, stop) = (
            key.qword(w!("LastUsedTimeStart")),
            key.qword(w!("LastUsedTimeStop")),
        );
        if in_use(start, stop) {
            records.push(Record {
                device,
                key: path.to_owned(),
                packaged,
                start,
            });
        }
    };
    for name in root.children() {
        if name == "NonPackaged" {
            if let Some(unpackaged) = Key::open(
                root.0,
                "NonPackaged",
                KEY_ENUMERATE_SUB_KEYS | KEY_QUERY_VALUE,
            ) {
                for program in unpackaged.children() {
                    collect(&unpackaged, &program, false, &program);
                }
            }
        } else {
            collect(&root, &name, true, &name);
        }
    }
    records
}

/// Every record of both devices that says "in use", whether or not the app still runs.
pub(super) fn records() -> Vec<Record> {
    Device::ALL.into_iter().flat_map(records_of).collect()
}

// ── Processes ────────────────────────────────────────────────────────────────────────────────

/// What runs: enough to tell whether the app of a record is alive.
#[derive(Debug, Default)]
pub(super) struct Running {
    /// Full image paths, lowercase.
    pub paths: HashSet<String>,
    /// File names, lowercase, of the processes whose path Windows does not let this one read (a
    /// service of another account): they can only be matched by name.
    pub names: HashSet<String>,
    /// Package family names, lowercase.
    pub families: HashSet<String>,
}

fn string_of(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// A process's image path and package family, as far as Windows lets this process see them.
fn identity(pid: u32) -> (Option<String>, Option<String>) {
    // SAFETY: a documented query on a handle opened and closed here, with local buffers.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return (None, None);
        };
        let mut path = [0u16; 1040];
        let mut length = path.len() as u32;
        let image = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        )
        .ok()
        .map(|()| String::from_utf16_lossy(&path[..length as usize]));
        let mut family = [0u16; 130];
        let mut size = family.len() as u32;
        let packaged = GetPackageFamilyName(process, &mut size, Some(PWSTR(family.as_mut_ptr())));
        let family = (packaged == ERROR_SUCCESS).then(|| string_of(&family));
        let _ = CloseHandle(process);
        (image, family)
    }
}

/// The processes that run now: one snapshot, then one query each. Made when the store moves and
/// while an app is in use, never at rest.
pub(super) fn running() -> Running {
    let mut running = Running::default();
    // SAFETY: a documented snapshot walked with a local entry, closed before returning.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return running;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let (image, family) = identity(entry.th32ProcessID);
            match image {
                Some(path) => {
                    running.paths.insert(path.to_lowercase());
                }
                None => {
                    running
                        .names
                        .insert(string_of(&entry.szExeFile).to_lowercase());
                }
            }
            if let Some(family) = family {
                running.families.insert(family.to_lowercase());
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    running
}

/// The path a non-packaged record's key stands for.
pub(super) fn path_of(key: &str) -> String {
    key.replace('#', "\\")
}

/// Whether the app of `record` runs. A record an app left open when it was killed says "in use"
/// for ever, and so does the one of an older version of a program that updated itself: what runs
/// is the only way to tell them from a capture that is still going.
pub(super) fn is_running(record: &Record, running: &Running) -> bool {
    if record.packaged {
        return running.families.contains(&record.key.to_lowercase());
    }
    let path = path_of(&record.key).to_lowercase();
    if running.paths.contains(&path) {
        return true;
    }
    let name = path.rsplit('\\').next().unwrap_or(&path);
    running.names.contains(name)
}

// ── Watch ────────────────────────────────────────────────────────────────────────────────────

/// An event handle, closed with its last owner.
pub(super) struct Event(HANDLE);

// SAFETY: an event handle may be signalled and waited on from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    /// An auto-reset event, not signalled.
    pub(super) fn new() -> Result<Arc<Self>, String> {
        unsafe { CreateEventW(None, false, false, None) }
            .map(|handle| Arc::new(Self(handle)))
            .map_err(|error| format!("event unavailable: {error}"))
    }

    pub(super) fn signal(&self) {
        // SAFETY: the handle is owned by `self`.
        unsafe {
            let _ = SetEvent(self.0);
        }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by `self` and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A device's whole subtree, watched for the writes of the times and for new apps.
struct Watch {
    key: Key,
    event: Arc<Event>,
}

impl Watch {
    fn open(device: Device) -> Result<Self, String> {
        let key = Key::open(
            HKEY_CURRENT_USER,
            &format!(r"{STORE}\{}", device.key()),
            KEY_NOTIFY,
        )
        .ok_or_else(|| format!("the consent store of the {} is unreadable", device.key()))?;
        let watch = Self {
            key,
            event: Event::new()?,
        };
        watch.arm()?;
        Ok(watch)
    }

    /// Asks Windows to signal the event at the next change. A signal is consumed by one change:
    /// this is called again before the store is read, so that nothing falls in between.
    fn arm(&self) -> Result<(), String> {
        // SAFETY: the key and the event are owned by `self`; the registration is not tied to the
        // thread, so it outlives a restarted service generation.
        unsafe {
            RegNotifyChangeKeyValue(
                self.key.0,
                true,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC,
                Some(self.event.0),
                true,
            )
        }
        .ok()
        .map_err(|error| format!("registry watch refused: {error}"))
    }
}

/// What the provider slept on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Woken {
    /// The store changed: an app started or stopped using a device.
    Changed,
    /// The core is stopping.
    Stop,
    /// The time ran out.
    Timeout,
}

/// The two devices' subtrees, watched while a Bar declares the Module.
pub(super) struct Watches {
    watches: [Watch; 2],
    stop: Arc<Event>,
}

impl Watches {
    pub(super) fn start(stop: Arc<Event>) -> Result<Self, String> {
        Ok(Self {
            watches: [
                Watch::open(Device::Microphone)?,
                Watch::open(Device::Camera)?,
            ],
            stop,
        })
    }

    /// Sleeps until the store changes, the core stops, or `timeout_ms` passes. A change is re-armed
    /// before it is returned.
    pub(super) fn wait(&self, timeout_ms: u32) -> Woken {
        let handles = [
            self.stop.0,
            self.watches[0].event.0,
            self.watches[1].event.0,
        ];
        // SAFETY: the handles are owned by the events this value keeps alive.
        let woken = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
        if woken == WAIT_FAILED {
            return Woken::Timeout;
        }
        match woken.0.wrapping_sub(WAIT_OBJECT_0.0) {
            0 => Woken::Stop,
            at @ 1..=2 => {
                if let Err(error) = self.watches[at as usize - 1].arm() {
                    eprintln!("[privacy] {error}");
                }
                Woken::Changed
            }
            _ => Woken::Timeout,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(key: &str, packaged: bool) -> Record {
        Record {
            device: Device::Microphone,
            key: key.to_owned(),
            packaged,
            start: 1,
        }
    }

    fn running_with(paths: &[&str], names: &[&str], families: &[&str]) -> Running {
        let set = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
        Running {
            paths: set(paths),
            names: set(names),
            families: set(families),
        }
    }

    #[test]
    fn an_app_is_in_use_from_its_start_until_a_stop_is_written() {
        assert!(in_use(134_347_122_532_000_295, 0));
        // Stopped.
        assert!(!in_use(134_347_122_532_000_295, 134_347_132_745_240_023));
        // Never used: both are absent.
        assert!(!in_use(0, 0));
        // A stop without a start is not a use.
        assert!(!in_use(0, 5));
    }

    #[test]
    fn a_program_is_the_path_its_key_is_named_after() {
        assert_eq!(
            path_of("C:#Program Files#obs-studio#bin#64bit#obs64.exe"),
            r"C:\Program Files\obs-studio\bin\64bit\obs64.exe"
        );
    }

    #[test]
    fn a_record_of_a_program_that_does_not_run_is_stale() {
        let running = running_with(
            &[r"c:\users\me\appdata\local\discord\app-1.0.9260\discord.exe"],
            &[],
            &[],
        );
        // The version that runs.
        assert!(is_running(
            &record(
                "C:#Users#me#AppData#Local#Discord#app-1.0.9260#Discord.exe",
                false
            ),
            &running
        ));
        // An older version of the same program, left open when it updated.
        assert!(!is_running(
            &record(
                "C:#Users#me#AppData#Local#Discord#app-1.0.9229#Discord.exe",
                false
            ),
            &running
        ));
    }

    #[test]
    fn a_service_whose_path_is_hidden_is_matched_by_its_file_name() {
        let running = running_with(&[], &["amdrsserv.exe"], &[]);
        assert!(is_running(
            &record("C:#Program Files#AMD#CNext#CNext#AMDRSServ.exe", false),
            &running
        ));
        assert!(!is_running(
            &record("C:#Program Files#AMD#CNext#CNext#Other.exe", false),
            &running
        ));
    }

    #[test]
    fn a_packaged_app_is_matched_by_its_family() {
        let running = running_with(&[], &[], &["msteams_8wekyb3d8bbwe"]);
        assert!(is_running(&record("MSTeams_8wekyb3d8bbwe", true), &running));
        assert!(!is_running(
            &record("Raycast.Raycast_qypenmj9wpt2a", true),
            &running
        ));
        // A packaged app is never matched by a path.
        let by_path = running_with(&["msteams_8wekyb3d8bbwe"], &[], &[]);
        assert!(!is_running(
            &record("MSTeams_8wekyb3d8bbwe", true),
            &by_path
        ));
    }

    #[test]
    fn nothing_runs_when_the_snapshot_failed() {
        assert!(!is_running(&record("C:#a.exe", false), &Running::default()));
    }

    #[test]
    fn the_store_of_each_device_is_a_key_of_windows() {
        assert_eq!(Device::Microphone.key(), "microphone");
        assert_eq!(Device::Camera.key(), "webcam");
    }

    #[test]
    fn a_watch_arms_on_the_real_store_and_a_stop_ends_the_wait() {
        let stop = Event::new().unwrap();
        let watches = Watches::start(stop.clone()).expect("the consent store is readable");
        assert_eq!(watches.wait(20), Woken::Timeout);
        stop.signal();
        assert_eq!(watches.wait(5_000), Woken::Stop);
    }
}
