//! The notes of the Scratchpad on disk: one UTF-8 text file, `scratchpad.txt`, in the roaming
//! root of the profile ([`loof_profile::Profile::scratchpad_file`]).
//!
//! The host alone reads and writes it: Settings only relays a copied key as an event, and the core
//! never touches the file. The window stages its text with [`queue`] at every change and the file is
//! written by [`flush`], at the end of a short pause in the typing and at every close, so that a
//! burst of keystrokes costs one write and a closed window loses nothing. The write is atomic (a
//! temporary file in the same folder, then a rename): a crash leaves the previous notes whole.

use std::cell::RefCell;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Most bytes the notes hold, in the window and on disk. A longer text is cut when it is loaded,
/// typed or pasted.
pub const MAX_BYTES: usize = 256 * 1024;

thread_local! {
    /// The text waiting to be written; `None` when the file is up to date.
    static STAGED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Where the notes live; `None` when the profile has no roaming root.
#[cfg(not(test))]
fn path() -> Option<PathBuf> {
    loof_profile::Profile::current().ok()?.scratchpad_file()
}

/// In the tests the notes live where [`use_path`] says, never in the profile of the user.
#[cfg(test)]
fn path() -> Option<PathBuf> {
    TEST_PATH.with(|path| path.borrow().clone())
}

#[cfg(test)]
thread_local! {
    static TEST_PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub fn use_path(path: PathBuf) {
    TEST_PATH.with(|slot| *slot.borrow_mut() = Some(path));
}

/// The notes saved last time, or `None` when there are none (a first opening, an unreadable file).
/// A file that is not UTF-8 text is moved aside as `scratchpad.txt.bad` rather than overwritten.
pub fn load() -> Option<String> {
    load_from(&path()?)
}

fn load_from(path: &Path) -> Option<String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            eprintln!(
                "[loof-gpui-host] Scratchpad notes not read ({}: {error})",
                path.display()
            );
            return None;
        }
    };
    match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(_) => {
            let aside = path.with_extension("txt.bad");
            eprintln!(
                "[loof-gpui-host] Scratchpad notes are not UTF-8 text: kept as {}",
                aside.display()
            );
            if let Err(error) = std::fs::rename(path, &aside) {
                eprintln!("[loof-gpui-host] Scratchpad notes not moved aside ({error})");
            }
            None
        }
    }
}

/// Stages `text` to be written by the next [`flush`].
pub fn queue(text: String) {
    STAGED.with(|staged| *staged.borrow_mut() = Some(text));
}

/// Writes the staged text, if any. A failure is logged and the text stays staged for the next try.
pub fn flush() {
    let Some(text) = STAGED.with(|staged| staged.borrow_mut().take()) else {
        return;
    };
    let Some(path) = path() else {
        return;
    };
    if let Err(error) = save_to(&path, &text) {
        eprintln!(
            "[loof-gpui-host] Scratchpad notes not saved ({}: {error})",
            path.display()
        );
        // Newer text, staged meanwhile, wins; otherwise this one is tried again.
        STAGED.with(|staged| {
            staged.borrow_mut().get_or_insert(text);
        });
    }
}

fn save_to(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("txt.tmp");
    let written = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    // Replaces the previous notes in one step.
    std::fs::rename(&temporary, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "loof-scratchpad-notes-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn notes_are_written_whole_and_read_back() {
        let folder = folder("roundtrip");
        let path = folder.join("scratchpad.txt");
        assert_eq!(load_from(&path), None);
        save_to(&path, "dock.frame.radius\nshape.radius-lg\n").unwrap();
        assert_eq!(
            load_from(&path).as_deref(),
            Some("dock.frame.radius\nshape.radius-lg\n")
        );
        // A second write replaces the first, and leaves no temporary file behind.
        save_to(&path, "short").unwrap();
        assert_eq!(load_from(&path).as_deref(), Some("short"));
        let names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["scratchpad.txt"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_folder_is_created_when_missing() {
        let folder = folder("create");
        let path = folder.join("deeper").join("scratchpad.txt");
        save_to(&path, "x").unwrap();
        assert_eq!(load_from(&path).as_deref(), Some("x"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn an_empty_note_is_a_note() {
        let folder = folder("empty");
        let path = folder.join("scratchpad.txt");
        save_to(&path, "").unwrap();
        assert_eq!(load_from(&path).as_deref(), Some(""));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_that_is_not_text_is_kept_aside_not_overwritten() {
        let folder = folder("binary");
        let path = folder.join("scratchpad.txt");
        std::fs::write(&path, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert_eq!(load_from(&path), None);
        assert!(!path.exists());
        assert_eq!(
            std::fs::read(folder.join("scratchpad.txt.bad")).unwrap(),
            [0xff, 0xfe, 0x00, 0x80]
        );
        // The next save starts a new file.
        save_to(&path, "fresh").unwrap();
        assert_eq!(load_from(&path).as_deref(), Some("fresh"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_staged_text_is_the_last_one_queued() {
        queue("first".into());
        queue("second".into());
        let staged = STAGED.with(|staged| staged.borrow_mut().take());
        assert_eq!(staged.as_deref(), Some("second"));
        // Nothing staged: a flush writes nothing and does not fail.
        flush();
    }
}
