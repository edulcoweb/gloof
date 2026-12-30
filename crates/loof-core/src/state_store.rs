//! Transactional JSON state persistence.
//!
//! A store owns one in-memory value and serializes the entire mutate -> persist -> publish sequence.
//! The published in-memory value changes only after the atomically replaced file is durable enough
//! for the process contract. Temporary files are unique and created exclusively, so independent
//! writers never share a predictable staging path.

use std::fs::OpenOptions;
use std::io::{Error, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) struct StateStore<T> {
    path: PathBuf,
    state: Mutex<T>,
}

impl<T> StateStore<T>
where
    T: Default + DeserializeOwned,
{
    /// Opens one JSON state file. A missing file starts with `T::default`; malformed or unreadable
    /// existing state is an error and is never silently overwritten.
    pub(crate) fn open(path: PathBuf) -> std::io::Result<Self> {
        sweep_stale_temps(&path);
        let state = match std::fs::read_to_string(&path) {
            // A BOM, as an editor may add, is not part of the JSON.
            Ok(body) => {
                serde_json::from_str(body.trim_start_matches('\u{feff}')).map_err(|error| {
                    Error::new(
                        ErrorKind::InvalidData,
                        format!("invalid state file {}: {error}", path.display()),
                    )
                })?
            }
            Err(error) if error.kind() == ErrorKind::NotFound => T::default(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            state: Mutex::new(state),
        })
    }
}

impl<T> StateStore<T>
where
    T: Clone + Serialize,
{
    pub(crate) fn snapshot(&self) -> std::io::Result<T> {
        self.state
            .lock()
            .map(|state| state.clone())
            .map_err(|_| Error::other("state store lock poisoned"))
    }

    /// Applies a closure to a private copy, persists that copy, then publishes it in memory. A
    /// failed serialization or replace leaves the previously published value untouched.
    pub(crate) fn mutate<R>(&self, mutate: impl FnOnce(&mut T) -> R) -> std::io::Result<R> {
        let mut current = self
            .state
            .lock()
            .map_err(|_| Error::other("state store lock poisoned"))?;
        let mut next = current.clone();
        let result = mutate(&mut next);
        let body = serde_json::to_string_pretty(&next).map_err(Error::other)?;
        write_atomic(&self.path, body.as_bytes())?;
        *current = next;
        Ok(result)
    }

    pub(crate) fn replace(&self, value: T) -> std::io::Result<()> {
        self.mutate(|state| *state = value)
    }
}

/// Best-effort reaping of orphaned `.{name}.{pid}.{id}.tmp` siblings. `write_atomic` removes its own
/// temp on any in-process failure, but a hard crash / `TerminateProcess` (exactly what loof-rescue
/// does to loof-core) between `create_new` and `rename` leaves one behind, and the pid+id name means
/// they never get reused. Only temps older than a minute are removed — a fresh one may be an
/// in-progress write by a briefly coexisting single-instance-handoff process.
fn sweep_stale_temps(path: &Path) {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
    else {
        return;
    };
    let prefix = format!(".{name}.");
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        if !file_name.starts_with(&prefix) || !file_name.ends_with(".tmp") {
            continue;
        }
        if let Ok(modified) = entry.metadata().and_then(|meta| meta.modified())
            && now
                .duration_since(modified)
                .map(|age| age.as_secs() >= 60)
                .unwrap_or(false)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Atomically replaces `path` through a unique sibling created with `create_new`. The temporary is
/// flushed and synced before rename and is removed on every pre-rename failure.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "state path has no parent"))?;
    std::fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state");

    let (tmp, mut file) = (0..32)
        .find_map(|_| {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let tmp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), id));
            match OpenOptions::new().write(true).create_new(true).open(&tmp) {
                Ok(file) => Some(Ok((tmp, file))),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => None,
                Err(error) => Some(Err(error)),
            }
        })
        .unwrap_or_else(|| {
            Err(Error::new(
                ErrorKind::AlreadyExists,
                "temporary name exhausted",
            ))
        })?;

    let write_result = file
        .write_all(contents)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    if let Err(error) = loof_winsys::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
    struct Pair {
        left: u32,
        right: u32,
    }

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "loof-state-store-{name}-{}-{}",
            std::process::id(),
            NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn concurrent_field_updates_are_serialized_without_lost_mutations() {
        let path = temp_file("transaction.json");
        let store = Arc::new(StateStore::<Pair>::open(path.clone()).unwrap());
        let barrier = Arc::new(Barrier::new(3));
        let left = {
            let store = store.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                for _ in 0..20 {
                    store.mutate(|state| state.left += 1).unwrap();
                }
            })
        };
        let right = {
            let store = store.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                for _ in 0..20 {
                    store.mutate(|state| state.right += 1).unwrap();
                }
            })
        };
        barrier.wait();
        left.join().unwrap();
        right.join().unwrap();

        let state = store.snapshot().unwrap();
        assert_eq!((state.left, state.right), (20, 20));
        let disk: Pair = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!((disk.left, disk.right), (20, 20));
        let target_name = path.file_name().unwrap().to_string_lossy().into_owned();
        let temps: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.contains(&target_name) && name.ends_with(".tmp")
            })
            .collect();
        assert!(temps.is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn malformed_existing_state_is_not_replaced_with_defaults() {
        let path = temp_file("malformed.json");
        std::fs::write(&path, "not-json").unwrap();
        assert!(StateStore::<Pair>::open(path.clone()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not-json");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn failed_persistence_does_not_publish_the_private_mutation() {
        let path = temp_file("rollback").join("state.json");
        let store = StateStore::<Pair>::open(path.clone()).unwrap();
        store.mutate(|state| state.left = 1).unwrap();

        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        std::fs::write(path.parent().unwrap(), "blocks-directory-recreation").unwrap();
        assert!(store.mutate(|state| state.left = 2).is_err());
        assert_eq!(store.snapshot().unwrap().left, 1);

        let _ = std::fs::remove_file(path.parent().unwrap());
    }
}
