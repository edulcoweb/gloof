//! Icons of the entries of a pinned folder: the shell icon of each file and
//! sub-folder its Flyout lists.
//!
//! Most files share the icon of their type, so the icon is kept **by extension** and extracted once
//! for all the files of that type; a shortcut, an executable or an icon file has its own, kept **by
//! path** (and date, so that an edited shortcut gets its new icon). Sub-folders share the plain
//! folder icon, unless a `desktop.ini` may give them their own.
//!
//! The listing never waits for an extraction (about a tenth of a second each): it hands out the
//! icons already known and queues the others on a few short-lived shell threads, which end when the
//! queue is empty, so nothing runs at rest. `dock.folder.icons` then waits a moment for them. An
//! extraction that hangs (a shortcut to a share that does not answer) is given up after
//! [`STUCK`]: its thread no longer counts, and its entry keeps its glyph.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;

use crate::service_supervisor::ComApartment;

/// Side of the extracted icons (px): a row shows them at 16 px, up to 300 % of display scale.
const ICON_SIDE: u32 = 48;
/// Shell threads extracting at once.
const WORKERS: usize = 3;
/// Threads alive at most, the hung ones included.
const MAX_WORKERS: usize = 8;
/// An extraction running longer than this is given up.
const STUCK: Duration = Duration::from_secs(4);
/// Icons kept in memory at most; past it, the finished ones are forgotten.
const MAX_SLOTS: usize = 4096;
/// Types whose files each have their own icon.
const OWN_ICON: [&str; 12] = [
    "lnk",
    "url",
    "pif",
    "exe",
    "ico",
    "cur",
    "ani",
    "scr",
    "appref-ms",
    "website",
    "msc",
    "cpl",
];

/// The icon an entry wants: the key it is kept by, and a path the shell draws it from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub key: String,
    pub path: PathBuf,
}

/// The icon of the entry at `path`, a sub-folder or a file last modified at `modified`.
pub(crate) fn wanted(path: &Path, folder: bool, modified: Option<SystemTime>) -> Wanted {
    let lower = || path.to_string_lossy().to_lowercase();
    let key = if folder {
        if path.join("desktop.ini").exists() {
            format!("dir:{}", lower())
        } else {
            "dir".to_owned()
        }
    } else {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if OWN_ICON.contains(&extension.as_str()) {
            let seconds = modified
                .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_secs());
            format!("file:{}:{seconds}", lower())
        } else {
            format!("ext:{extension}")
        }
    };
    Wanted {
        key,
        path: path.to_path_buf(),
    }
}

/// The icons of `wanted` known now (`None` where there is none yet, or none at all), and whether
/// some are still being extracted. The others are queued.
pub(crate) fn known(wanted: &[Wanted]) -> (Vec<Option<String>>, bool) {
    ICONS.known(wanted)
}

/// Like [`known`], but waits at most `budget` for the icons being extracted.
pub(crate) fn wait(wanted: &[Wanted], budget: Duration) -> (Vec<Option<String>>, bool) {
    ICONS.wait(wanted, budget)
}

enum Slot {
    Queued,
    Running(Instant),
    Done(Option<String>),
}

#[derive(Default)]
struct State {
    slots: HashMap<String, Slot>,
    queue: VecDeque<Wanted>,
    /// Living threads, by id, with the start of the extraction each one runs.
    workers: HashMap<u64, Option<Instant>>,
    next_worker: u64,
}

struct Icons {
    state: Mutex<State>,
    /// Raised at each finished extraction.
    done: Condvar,
    /// Extracts an icon: its URL, `None` when the shell has none.
    extract: fn(&Path) -> Option<String>,
    /// Is the icon of this URL still in the cache?
    present: fn(&str) -> bool,
}

static ICONS: LazyLock<Icons> = LazyLock::new(|| Icons::new(extract, present));

#[cfg(not(test))]
fn cache_dir() -> PathBuf {
    crate::dock::icon_cache_dir()
}

/// Tests never write in the icon cache of a real profile.
#[cfg(test)]
fn cache_dir() -> PathBuf {
    std::env::temp_dir().join(format!("loof-folder-icons-test-{}", std::process::id()))
}

fn extract(path: &Path) -> Option<String> {
    let file = loof_winsys::icons::extract_file_icon(path.to_str()?, ICON_SIDE, &cache_dir())?;
    let name = file.file_name()?.to_str()?.to_owned();
    Some(format!("https://{}/{name}", crate::dock::ICON_HOST))
}

fn present(url: &str) -> bool {
    crate::dock::icon_file_exists(url, &cache_dir())
}

impl Icons {
    fn new(extract: fn(&Path) -> Option<String>, present: fn(&str) -> bool) -> Self {
        Self {
            state: Mutex::new(State {
                slots: HashMap::new(),
                queue: VecDeque::new(),
                workers: HashMap::new(),
                next_worker: 0,
            }),
            done: Condvar::new(),
            extract,
            present,
        }
    }

    fn known(&'static self, wanted: &[Wanted]) -> (Vec<Option<String>>, bool) {
        let Ok(mut state) = self.state.lock() else {
            return (vec![None; wanted.len()], false);
        };
        let answer = self.look(&mut state, wanted);
        self.staff(&mut state);
        answer
    }

    fn wait(&'static self, wanted: &[Wanted], budget: Duration) -> (Vec<Option<String>>, bool) {
        let deadline = Instant::now() + budget;
        let Ok(mut state) = self.state.lock() else {
            return (vec![None; wanted.len()], false);
        };
        loop {
            let (icons, pending) = self.look(&mut state, wanted);
            self.staff(&mut state);
            let now = Instant::now();
            if !pending || now >= deadline {
                return (icons, pending);
            }
            state = match self.done.wait_timeout(state, deadline - now) {
                Ok((state, _)) => state,
                Err(_) => return (icons, pending),
            };
        }
    }

    /// The icon of each entry and whether one is still coming; queues those never asked for, or
    /// whose file the cache pruned.
    fn look(&self, state: &mut State, wanted: &[Wanted]) -> (Vec<Option<String>>, bool) {
        let mut pending = false;
        let icons = wanted
            .iter()
            .map(|entry| match state.slots.get(&entry.key) {
                Some(Slot::Done(Some(url))) if (self.present)(url) => Some(url.clone()),
                Some(Slot::Done(None)) => None,
                Some(Slot::Running(since)) if since.elapsed() >= STUCK => None,
                Some(Slot::Queued | Slot::Running(_)) => {
                    pending = true;
                    None
                }
                Some(Slot::Done(Some(_))) | None => {
                    if state.slots.len() >= MAX_SLOTS {
                        state.slots.retain(|_, slot| !matches!(slot, Slot::Done(_)));
                    }
                    state.slots.insert(entry.key.clone(), Slot::Queued);
                    state.queue.push_back(entry.clone());
                    pending = true;
                    None
                }
            })
            .collect();
        (icons, pending)
    }

    /// Starts threads while the queue waits and fewer than [`WORKERS`] are making progress.
    fn staff(&'static self, state: &mut State) {
        loop {
            // Threads about to take a job, and those whose extraction still progresses.
            let starting = state.workers.values().filter(|at| at.is_none()).count();
            let running = state
                .workers
                .values()
                .filter(|at| at.is_some_and(|since| since.elapsed() < STUCK))
                .count();
            if starting >= state.queue.len()
                || starting + running >= WORKERS
                || state.workers.len() >= MAX_WORKERS
            {
                break;
            }
            let id = state.next_worker;
            state.next_worker += 1;
            state.workers.insert(id, None);
            let started = std::thread::Builder::new()
                .name("loof-folder-icons".into())
                .spawn(move || self.work(id));
            if started.is_err() {
                state.workers.remove(&id);
                break;
            }
        }
    }

    /// One thread: extracts from the queue until it is empty, then ends.
    fn work(&self, id: u64) {
        let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED).ok();
        loop {
            let entry = {
                let Ok(mut state) = self.state.lock() else {
                    return;
                };
                let Some(entry) = state.queue.pop_front() else {
                    state.workers.remove(&id);
                    return;
                };
                let now = Instant::now();
                state.workers.insert(id, Some(now));
                state.slots.insert(entry.key.clone(), Slot::Running(now));
                entry
            };
            let icon = (self.extract)(&entry.path);
            // A file gone meanwhile says nothing of its type: the next entry asking for it brings
            // its own path instead of inheriting "no icon".
            let vanished = icon.is_none() && !entry.path.exists();
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if vanished {
                state.slots.remove(&entry.key);
            } else {
                state.slots.insert(entry.key, Slot::Done(icon));
            }
            state.workers.insert(id, None);
            drop(state);
            self.done.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, path: &str) -> Wanted {
        Wanted {
            key: key.into(),
            path: PathBuf::from(path),
        }
    }

    fn leak(extract: fn(&Path) -> Option<String>) -> &'static Icons {
        Box::leak(Box::new(Icons::new(extract, |_| true)))
    }

    #[test]
    fn files_share_the_icon_of_their_type_and_shortcuts_have_their_own() {
        let at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(42));
        let file = |name: &str| wanted(Path::new(&format!(r"C:\Nowhere\{name}")), false, at);
        assert_eq!(file("a.txt").key, "ext:txt");
        assert_eq!(file("B.TXT").key, "ext:txt");
        assert_eq!(file("README").key, "ext:");
        assert_eq!(file("Report.docx").key, "ext:docx");
        assert_eq!(file("Tool.lnk").key, r"file:c:\nowhere\tool.lnk:42");
        assert_eq!(file("setup.EXE").key, r"file:c:\nowhere\setup.exe:42");
        assert_ne!(file("a.lnk").key, file("b.lnk").key);
        // A plain folder shares the folder icon; one that may have its own is kept by path.
        let root =
            std::env::temp_dir().join(format!("loof-folder-icon-keys-{}", std::process::id()));
        let (plain, custom) = (root.join("plain"), root.join("custom"));
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::create_dir_all(&custom).unwrap();
        std::fs::write(custom.join("desktop.ini"), "[.ShellClassInfo]").unwrap();
        assert_eq!(wanted(&plain, true, None).key, "dir");
        assert!(wanted(&custom, true, None).key.starts_with("dir:"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_icon_is_extracted_once_per_key_then_known() {
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let icons = leak(|path| {
            CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(format!("https://loof.icons/{}.png", path.display()))
        });
        let wanted = [
            entry("ext:txt", "a"),
            entry("ext:txt", "b"),
            entry("ext:doc", "c"),
        ];
        let (first, pending) = icons.known(&wanted);
        assert_eq!(first, vec![None, None, None]);
        assert!(pending);
        let (icons_now, pending) = icons.wait(&wanted, Duration::from_secs(5));
        assert!(!pending);
        // The two text files share the icon drawn from the first one.
        assert_eq!(
            icons_now,
            vec![
                Some("https://loof.icons/a.png".into()),
                Some("https://loof.icons/a.png".into()),
                Some("https://loof.icons/c.png".into()),
            ]
        );
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 2);
        // Asked again, nothing is extracted: the answer is immediate.
        assert_eq!(icons.known(&wanted), (icons_now, false));
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn a_type_without_icon_is_not_asked_again() {
        let icons = leak(|_| None);
        let present = std::env::temp_dir().to_string_lossy().into_owned();
        let wanted = [entry("ext:zzz", &present)];
        let (_, pending) = icons.wait(&wanted, Duration::from_secs(5));
        assert!(!pending);
        assert_eq!(icons.known(&wanted), (vec![None], false));
    }

    #[test]
    fn a_file_gone_before_its_extraction_does_not_answer_for_its_type() {
        let icons = leak(|path| path.exists().then(|| path.display().to_string()));
        let gone = entry("ext:gone", r"C:\nowhere\deleted.gone");
        assert!(icons.known(std::slice::from_ref(&gone)).1);
        let deadline = Instant::now() + Duration::from_secs(5);
        while icons.state.lock().unwrap().slots.contains_key("ext:gone") {
            assert!(Instant::now() < deadline, "the failed extraction was kept");
            std::thread::sleep(Duration::from_millis(10));
        }
        // The next file of that type is drawn from its own path.
        let present = std::env::temp_dir().to_string_lossy().into_owned();
        let next = [entry("ext:gone", &present)];
        assert_eq!(
            icons.wait(&next, Duration::from_secs(5)),
            (vec![Some(present)], false)
        );
    }

    #[test]
    fn waiting_ends_with_its_budget_and_says_more_is_coming() {
        let icons = leak(|path| {
            std::thread::sleep(Duration::from_millis(400));
            Some(path.display().to_string())
        });
        let wanted = [entry("ext:slow", "slow")];
        let started = Instant::now();
        let (now, pending) = icons.wait(&wanted, Duration::from_millis(50));
        assert!(started.elapsed() < Duration::from_millis(300));
        assert_eq!((now, pending), (vec![None], true));
        let (later, pending) = icons.wait(&wanted, Duration::from_secs(5));
        assert_eq!((later, pending), (vec![Some("slow".into())], false));
    }

    #[test]
    fn the_threads_end_when_the_queue_is_empty() {
        let icons = leak(|path| Some(path.display().to_string()));
        let wanted: Vec<Wanted> = (0..20)
            .map(|index| entry(&format!("file:{index}"), &index.to_string()))
            .collect();
        let (all, pending) = icons.wait(&wanted, Duration::from_secs(5));
        assert!(!pending);
        assert!(all.iter().all(Option::is_some));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !icons.state.lock().unwrap().workers.is_empty() {
            assert!(Instant::now() < deadline, "a thread outlived the queue");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_pruned_icon_is_extracted_again() {
        static GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let icons = Box::leak(Box::new(Icons::new(
            |path| Some(path.display().to_string()),
            |_| !GONE.load(std::sync::atomic::Ordering::SeqCst),
        )));
        let wanted = [entry("ext:txt", "a")];
        assert!(!icons.wait(&wanted, Duration::from_secs(5)).1);
        GONE.store(true, std::sync::atomic::Ordering::SeqCst);
        // The file left the cache: the icon is queued again instead of handed out.
        assert_eq!(icons.known(&wanted), (vec![None], true));
    }
}
