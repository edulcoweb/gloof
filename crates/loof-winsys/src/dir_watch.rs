//! Changes in a directory, seen without waking up while nothing changes.
//!
//! The `notify` crate's Windows backend waits on its semaphore with a 100 ms timeout: each of its
//! watcher threads wakes up ten times a second, whatever happens on disk (measured: two
//! `notify-rs windows loop` threads at 10.4 wake-ups/s each, at rest and under a full screen). This
//! watcher blocks on the overlapped `ReadDirectoryChangesW` of the directory and on its stop event,
//! with no timeout: an idle directory costs no wake-up at all.
//!
//! The callback runs on the watcher's own thread with the paths the system reported, joined to the
//! watched directory. When the system reports changes without naming them (its buffer overflowed),
//! the callback receives an empty list: something changed, nobody knows what. Dropping the
//! [`DirWatcher`] stops its thread and waits for it.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_CREATION,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SECURITY, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThreadId, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects,
};
use windows::core::{HSTRING, PCWSTR};

/// What the directory reports: the same changes `notify` asked Windows for.
const FILTER: FILE_NOTIFY_CHANGE = FILE_NOTIFY_CHANGE(
    FILE_NOTIFY_CHANGE_FILE_NAME.0
        | FILE_NOTIFY_CHANGE_DIR_NAME.0
        | FILE_NOTIFY_CHANGE_ATTRIBUTES.0
        | FILE_NOTIFY_CHANGE_SIZE.0
        | FILE_NOTIFY_CHANGE_LAST_WRITE.0
        | FILE_NOTIFY_CHANGE_CREATION.0
        | FILE_NOTIFY_CHANGE_SECURITY.0,
);

/// Size of the change buffer, in `u32` (64 KiB, the most a network share accepts).
const BUFFER_WORDS: usize = 16 * 1024;

/// A handle moved to the watcher's thread.
struct Owned(isize);

impl Owned {
    fn handle(&self) -> HANDLE {
        HANDLE(self.0 as *mut core::ffi::c_void)
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: a handle this module opened, closed exactly once.
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

/// A directory watched on a thread of its own, until dropped.
pub struct DirWatcher {
    stop: std::sync::Arc<Owned>,
    thread: Option<JoinHandle<()>>,
    thread_id: u32,
}

impl DirWatcher {
    /// Watches `dir` (and its subdirectories when `recursive`) on a thread named `name`; `on_change`
    /// receives the paths of each batch of changes. Fails when the directory cannot be opened.
    pub fn watch(
        name: &str,
        dir: &Path,
        recursive: bool,
        mut on_change: impl FnMut(Vec<PathBuf>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let wide = HSTRING::from(dir.as_os_str());
        // SAFETY: a NUL-terminated path; the handle is owned by `Owned` from here on.
        let directory = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
        }
        .map(|handle| Owned(handle.0 as isize))
        .map_err(std::io::Error::from)?;
        // SAFETY: unnamed manual-reset events, owned by `Owned`.
        let event = || {
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
                .map(|handle| Owned(handle.0 as isize))
                .map_err(std::io::Error::from)
        };
        let (completed, stop) = (event()?, std::sync::Arc::new(event()?));
        let thread_stop = stop.clone();
        let root = dir.to_path_buf();
        let (started, thread_id) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // SAFETY: no precondition.
                let _ = started.send(unsafe { GetCurrentThreadId() });
                pump(&directory, &completed, &thread_stop, recursive, |names| {
                    on_change(names.into_iter().map(|name| root.join(name)).collect())
                });
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
            thread_id: thread_id.recv().unwrap_or(0),
        })
    }

    /// The id of the watcher's thread: what its wake-ups are counted under.
    pub fn thread_id(&self) -> u32 {
        self.thread_id
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        // SAFETY: the stop event lives as long as `self.stop`.
        let _ = unsafe { SetEvent(self.stop.handle()) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reads the changes of `directory` until `stop` is set. An empty list means changes the system
/// could not name.
fn pump(
    directory: &Owned,
    completed: &Owned,
    stop: &Owned,
    recursive: bool,
    mut on_change: impl FnMut(Vec<String>),
) {
    let mut buffer = vec![0u32; BUFFER_WORDS];
    loop {
        let mut overlapped = OVERLAPPED {
            hEvent: completed.handle(),
            ..Default::default()
        };
        // SAFETY: the event belongs to this thread; the buffer and `overlapped` outlive the read,
        // which is completed or cancelled (and waited for) before either is touched again.
        let issued = unsafe {
            let _ = ResetEvent(completed.handle());
            ReadDirectoryChangesW(
                directory.handle(),
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 4) as u32,
                recursive,
                FILTER,
                None,
                Some(&mut overlapped),
                None,
            )
        };
        if let Err(error) = issued {
            eprintln!("[winsys::dir_watch] directory no longer watched ({error})");
            return;
        }
        // SAFETY: two live event handles; no timeout, so nothing wakes this thread but a change or
        // the stop.
        let woken = unsafe {
            WaitForMultipleObjects(&[completed.handle(), stop.handle()], false, INFINITE)
        };
        let mut bytes = 0u32;
        if woken != WAIT_OBJECT_0 {
            // Stopped (or the wait failed): the read is cancelled, then awaited, so that the system
            // no longer writes into the buffer once it is freed.
            // SAFETY: the read issued above, on this handle, with this `overlapped`.
            unsafe {
                let _ = CancelIoEx(directory.handle(), Some(&overlapped));
                let _ = GetOverlappedResult(directory.handle(), &overlapped, &mut bytes, true);
            }
            return;
        }
        // SAFETY: the read completed (its event is set): the result is read without waiting.
        if unsafe { GetOverlappedResult(directory.handle(), &overlapped, &mut bytes, false) }
            .is_err()
        {
            eprintln!("[winsys::dir_watch] change read failed: directory no longer watched");
            return;
        }
        let bytes = (bytes as usize).min(buffer.len() * 4);
        let raw: Vec<u8> = buffer
            .iter()
            .flat_map(|word| word.to_ne_bytes())
            .take(bytes)
            .collect();
        on_change(changed_names(&raw));
    }
}

/// The names in a buffer of `FILE_NOTIFY_INFORMATION` records (offset of the next record, action,
/// length of the name in bytes, then the UTF-16 name), in order and each once. An empty buffer
/// means the system dropped the details: no name.
fn changed_names(bytes: &[u8]) -> Vec<String> {
    let word = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|four| u32::from_ne_bytes([four[0], four[1], four[2], four[3]]) as usize)
    };
    let mut names: Vec<String> = Vec::new();
    let mut at = 0;
    while let (Some(next), Some(length)) = (word(at), word(at + 8)) {
        let Some(name) = bytes.get(at + 12..at + 12 + length) else {
            break;
        };
        let units: Vec<u16> = name
            .chunks_exact(2)
            .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
            .collect();
        let name = String::from_utf16_lossy(&units);
        if !names.contains(&name) {
            names.push(name);
        }
        if next == 0 {
            break;
        }
        at += next;
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// One `FILE_NOTIFY_INFORMATION` record, padded to a multiple of four bytes.
    fn record(next_follows: bool, name: &str) -> Vec<u8> {
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_ne_bytes).collect();
        let mut length = 12 + units.len();
        length += (4 - length % 4) % 4;
        let mut bytes = Vec::new();
        bytes.extend((if next_follows { length as u32 } else { 0 }).to_ne_bytes());
        bytes.extend(3u32.to_ne_bytes());
        bytes.extend((units.len() as u32).to_ne_bytes());
        bytes.extend(units);
        bytes.resize(length, 0);
        bytes
    }

    #[test]
    fn the_records_give_their_names_in_order_each_once() {
        let mut bytes = record(true, "wpndatabase.db-wal");
        bytes.extend(record(true, "a\\b.toml"));
        bytes.extend(record(false, "wpndatabase.db-wal"));
        assert_eq!(changed_names(&bytes), ["wpndatabase.db-wal", "a\\b.toml"]);
        // The system dropped the details.
        assert!(changed_names(&[]).is_empty());
        // A record cut short is not read past the buffer.
        let cut = record(false, "long-name.txt");
        assert!(changed_names(&cut[..14]).is_empty());
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "loof-dir-watch-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Context switches of the thread `tid` of this process so far.
    fn switches(tid: u32) -> u32 {
        crate::perf::snapshot(&[std::process::id()])
            .unwrap()
            .into_iter()
            .flat_map(|process| process.threads)
            .find(|thread| thread.tid == tid)
            .expect("the watcher thread is alive")
            .context_switches
    }

    #[test]
    fn a_write_is_reported_and_a_still_directory_wakes_nothing() {
        let dir = temp_dir("idle");
        let (changes, received) = mpsc::channel();
        let watcher = DirWatcher::watch("dir-watch-test", &dir, false, move |paths| {
            let _ = changes.send(paths);
        })
        .unwrap();
        std::fs::write(dir.join("wpndatabase.db-wal"), b"x").unwrap();
        let paths = received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(paths.contains(&dir.join("wpndatabase.db-wal")), "{paths:?}");
        // Let the writes of the file settle, then count the watcher's wake-ups over a second of
        // silence: `notify` woke up ten times in that second.
        std::thread::sleep(Duration::from_millis(300));
        while received.try_recv().is_ok() {}
        let before = switches(watcher.thread_id());
        std::thread::sleep(Duration::from_secs(1));
        let after = switches(watcher.thread_id());
        assert!(
            after.wrapping_sub(before) <= 1,
            "an idle watcher woke up {} times in a second",
            after.wrapping_sub(before)
        );
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recursive_watch_sees_a_subdirectory_and_drop_stops_at_once() {
        let dir = temp_dir("recursive");
        std::fs::create_dir_all(dir.join("effect")).unwrap();
        let (changes, received) = mpsc::channel();
        let watcher = DirWatcher::watch("dir-watch-test", &dir, true, move |paths| {
            let _ = changes.send(paths);
        })
        .unwrap();
        std::fs::write(dir.join("effect").join("manifest.toml"), b"id = 1").unwrap();
        let paths = received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            paths
                .iter()
                .any(|path| path.ends_with(Path::new("effect").join("manifest.toml"))),
            "{paths:?}"
        );
        let started = std::time::Instant::now();
        drop(watcher);
        assert!(started.elapsed() < Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_directory_is_refused() {
        let missing = std::env::temp_dir().join("loof-dir-watch-missing-never-created");
        assert!(DirWatcher::watch("dir-watch-test", &missing, false, |_| {}).is_err());
    }
}
