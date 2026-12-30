//! The contrast chosen for one application's icon.
//!
//! One file for the profile, `icon-contrast.json` beside `<surface>-taskbar.json`, whatever the
//! surface: `{ "apps": { "<app_key>": "inverted" } }`. The key is the application's grouping key
//! (`AppIdentity::group_key`). `Auto` is the default and is never written: choosing it removes the
//! key. The file is kept apart from the pins so that unpinning keeps the choice, and so that a
//! file that cannot be parsed stays where it is: it is neither used nor replaced, everything reads
//! `Auto` and the gesture is refused.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use loof_ipc::dock::IconContrast;
use serde::{Deserialize, Serialize};

use crate::state_store::StateStore;

/// Name of the state file, in the folder of the profile's configuration.
const FILE_NAME: &str = "icon-contrast.json";

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct ContrastState {
    #[serde(default)]
    apps: BTreeMap<String, IconContrast>,
}

type Opened = Result<Arc<StateStore<ContrastState>>, String>;

/// The one store of the profile. `None` until first used; a failed opening is remembered so that
/// the log says it once, not at every snapshot.
static STORE: LazyLock<Mutex<Option<Opened>>> = LazyLock::new(|| Mutex::new(None));

fn state_file() -> Option<PathBuf> {
    crate::config::config_path().and_then(|path| path.parent().map(|dir| dir.join(FILE_NAME)))
}

fn store() -> Opened {
    let mut slot = STORE
        .lock()
        .map_err(|_| "icon contrast registry poisoned".to_owned())?;
    slot.get_or_insert_with(|| {
        let file = state_file().ok_or_else(|| "config folder not found".to_owned())?;
        StateStore::open(file.clone())
            .map(Arc::new)
            .map_err(|error| {
                let message = format!(
                    "{} unreadable, kept without overwriting ({error})",
                    file.display()
                );
                eprintln!("[loof-core] icon contrast {message}");
                message
            })
    })
    .clone()
}

/// Makes `file` the store of the profile, for a test of the command.
#[cfg(test)]
pub(crate) fn install_for_test(file: PathBuf) {
    let opened = StateStore::open(file)
        .map(Arc::new)
        .map_err(|e| e.to_string());
    *STORE.lock().unwrap() = Some(opened);
}

/// The choices of the profile, `Auto` left out. Empty when the file is unreadable.
pub(crate) fn choices() -> BTreeMap<String, IconContrast> {
    store()
        .ok()
        .and_then(|store| store.snapshot().ok())
        .map(|state| without_auto(state.apps))
        .unwrap_or_default()
}

fn without_auto(apps: BTreeMap<String, IconContrast>) -> BTreeMap<String, IconContrast> {
    apps.into_iter()
        .filter(|(_, contrast)| !contrast.is_auto())
        .collect()
}

/// Records the choice for `app_key`; `Auto` removes it. Returns whether anything changed.
pub(crate) fn set(app_key: &str, contrast: IconContrast) -> Result<bool, String> {
    set_in(&*store()?, app_key, contrast)
}

fn set_in(
    store: &StateStore<ContrastState>,
    app_key: &str,
    contrast: IconContrast,
) -> Result<bool, String> {
    let current = store
        .snapshot()
        .map_err(|error| format!("icon contrast state unavailable: {error}"))?
        .apps
        .get(app_key)
        .copied()
        .unwrap_or_default();
    if current == contrast {
        return Ok(false);
    }
    store
        .mutate(|state| {
            if contrast.is_auto() {
                state.apps.remove(app_key);
            } else {
                state.apps.insert(app_key.to_owned(), contrast);
            }
        })
        .map(|()| true)
        .map_err(|error| format!("could not write the icon contrast: {error}"))
}

/// A pin changed key (a tentative pin settled): its choice follows. A key that already holds a
/// choice keeps it. Failures are logged, never raised: the pin has moved already.
pub(crate) fn move_keys(moves: &[(String, String)]) {
    if moves.is_empty() {
        return;
    }
    let Ok(store) = store() else { return };
    if let Err(error) = move_keys_in(&store, moves) {
        eprintln!("[loof-core] icon contrast not moved to the new key: {error}");
    }
}

fn move_keys_in(
    store: &StateStore<ContrastState>,
    moves: &[(String, String)],
) -> Result<(), String> {
    let pending = store
        .snapshot()
        .map_err(|error| error.to_string())?
        .apps
        .keys()
        .any(|key| moves.iter().any(|(from, to)| from != to && from == key));
    if !pending {
        return Ok(());
    }
    store
        .mutate(|state| {
            for (from, to) in moves {
                if from == to {
                    continue;
                }
                if let Some(contrast) = state.apps.remove(from) {
                    state.apps.entry(to.clone()).or_insert(contrast);
                }
            }
        })
        .map_err(|error| error.to_string())
}

/// A pinned executable was repaired to a neighbouring version folder (`repair_versioned_exe`), and
/// its key is now `key`: when no choice sits under it, the choice of a key with the same file name
/// and the same grandparent folder, the rule of that repair, moves there. The old path is gone and
/// nothing on disk is read: the rule is about the keys.
pub(crate) fn adopt_repaired(key: &str) {
    let Ok(store) = store() else { return };
    if let Err(error) = adopt_repaired_in(&store, key) {
        eprintln!("[loof-core] icon contrast not moved to the repaired key: {error}");
    }
}

fn adopt_repaired_in(store: &StateStore<ContrastState>, key: &str) -> Result<(), String> {
    let apps = store.snapshot().map_err(|error| error.to_string())?.apps;
    if apps.contains_key(key) {
        return Ok(());
    }
    let Some(previous) = apps
        .keys()
        .filter(|old| old.as_str() != key && same_exe_beside(old, key))
        .max()
        .cloned()
    else {
        return Ok(());
    };
    store
        .mutate(|state| {
            if let Some(contrast) = state.apps.remove(&previous) {
                state.apps.insert(key.to_owned(), contrast);
            }
        })
        .map_err(|error| error.to_string())
}

/// Do two keys name the same executable file under the same grandparent folder?
fn same_exe_beside(a: &str, b: &str) -> bool {
    fn parts(key: &str) -> Option<(String, String)> {
        let path = Path::new(key);
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        let grandparent = path.parent()?.parent()?.to_string_lossy().to_lowercase();
        Some((name, grandparent))
    }
    matches!((parts(a), parts(b)), (Some(a), Some(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("loof-icon-contrast-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open(dir: &Path) -> StateStore<ContrastState> {
        StateStore::open(dir.join(FILE_NAME)).expect("state store")
    }

    #[test]
    fn a_choice_round_trips_through_the_file() {
        let dir = scratch("round-trip");
        let store = open(&dir);
        assert!(set_in(&store, "a", IconContrast::Inverted).unwrap());
        assert!(set_in(&store, "b", IconContrast::Original).unwrap());
        assert!(
            !set_in(&store, "a", IconContrast::Inverted).unwrap(),
            "no change"
        );
        let body: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(FILE_NAME)).unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({ "apps": { "a": "inverted", "b": "original" } })
        );
        let reopened = open(&dir);
        let apps = without_auto(reopened.snapshot().unwrap().apps);
        assert_eq!(apps["a"], IconContrast::Inverted);
        assert_eq!(apps["b"], IconContrast::Original);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_removes_the_key_and_is_never_written() {
        let dir = scratch("auto");
        let store = open(&dir);
        set_in(&store, "a", IconContrast::Inverted).unwrap();
        assert!(set_in(&store, "a", IconContrast::Auto).unwrap());
        let body = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(!body.contains("\"a\""), "{body}");
        assert!(!body.contains("auto"), "{body}");
        // Auto on a key with no choice writes nothing.
        assert!(!set_in(&store, "nobody", IconContrast::Auto).unwrap());
        // A stored `auto` or a value from a later version reads Auto and is not listed.
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{ "apps": { "a": "auto", "b": "sepia", "c": "original" } }"#,
        )
        .unwrap();
        let apps = without_auto(open(&dir).snapshot().unwrap().apps);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps["c"], IconContrast::Original);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_malformed_file_is_refused_and_not_overwritten() {
        let dir = scratch("malformed");
        std::fs::write(dir.join(FILE_NAME), "{ not json").unwrap();
        assert!(StateStore::<ContrastState>::open(dir.join(FILE_NAME)).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join(FILE_NAME)).unwrap(),
            "{ not json"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_settled_pin_takes_its_choice_with_it() {
        let dir = scratch("settle");
        let store = open(&dir);
        set_in(&store, "old", IconContrast::Inverted).unwrap();
        set_in(&store, "held", IconContrast::Original).unwrap();
        move_keys_in(
            &store,
            &[
                ("old".into(), "new".into()),
                ("nothing".into(), "elsewhere".into()),
            ],
        )
        .unwrap();
        let apps = store.snapshot().unwrap().apps;
        assert_eq!(apps.get("new"), Some(&IconContrast::Inverted));
        assert!(!apps.contains_key("old"));
        assert!(!apps.contains_key("elsewhere"));
        // A key that already holds a choice keeps it; the stale one goes.
        set_in(&store, "again", IconContrast::Inverted).unwrap();
        move_keys_in(&store, &[("again".into(), "held".into())]).unwrap();
        let apps = store.snapshot().unwrap().apps;
        assert_eq!(apps["held"], IconContrast::Original);
        assert!(!apps.contains_key("again"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_repaired_pin_adopts_the_choice_of_the_old_version_even_when_its_path_is_gone() {
        let dir = scratch("repaired");
        let store = open(&dir);
        // Neither folder exists on disk: the rule is about the keys.
        let old = "c:\\users\\x\\appdata\\local\\app\\app-1.0.1\\app.exe";
        let new = "c:\\users\\x\\appdata\\local\\app\\app-1.0.2\\app.exe";
        let other_exe = "c:\\users\\x\\appdata\\local\\app\\app-1.0.1\\other.exe";
        let elsewhere = "c:\\users\\x\\appdata\\local\\app2\\app-1.0.1\\app.exe";
        set_in(&store, old, IconContrast::Inverted).unwrap();
        set_in(&store, other_exe, IconContrast::Original).unwrap();
        set_in(&store, elsewhere, IconContrast::Original).unwrap();
        adopt_repaired_in(&store, new).unwrap();
        let apps = store.snapshot().unwrap().apps;
        assert_eq!(apps.get(new), Some(&IconContrast::Inverted));
        assert!(
            !apps.contains_key(old),
            "the choice moved, it was not copied"
        );
        assert!(apps.contains_key(other_exe), "another exe is not guessed");
        assert!(
            apps.contains_key(elsewhere),
            "another folder is not guessed"
        );

        // A key that already has a choice keeps it.
        let newer = "c:\\users\\x\\appdata\\local\\app\\app-1.0.3\\app.exe";
        set_in(&store, newer, IconContrast::Original).unwrap();
        adopt_repaired_in(&store, newer).unwrap();
        assert_eq!(
            store.snapshot().unwrap().apps[newer],
            IconContrast::Original
        );
        // Without a candidate, nothing is written.
        let alone = "c:\\somewhere\\v1\\none.exe";
        adopt_repaired_in(&store, alone).unwrap();
        assert!(!store.snapshot().unwrap().apps.contains_key(alone));
        let _ = std::fs::remove_dir_all(dir);
    }
}
