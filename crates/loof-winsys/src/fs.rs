//! File-system operations that tolerate Windows' transient refusals.
//!
//! A file or folder that was just written is often opened for a moment by another process (the
//! antivirus scanning it, the search indexer). While that handle is open, renaming it, or renaming
//! the folder that holds it, fails with `ERROR_ACCESS_DENIED` or `ERROR_SHARING_VIOLATION`, though
//! nothing is wrong. It was seen under load; a user's antivirus can cause it too.

use std::io::{Error, ErrorKind};
use std::path::Path;
use std::time::Duration;

/// Waits between attempts, about 0.6 s in all: long enough for a scan, short for a real refusal.
const BACKOFF: [Duration; 6] = [
    Duration::from_millis(10),
    Duration::from_millis(20),
    Duration::from_millis(40),
    Duration::from_millis(80),
    Duration::from_millis(160),
    Duration::from_millis(320),
];

const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;

/// `std::fs::rename`, retried while Windows refuses it for a handle another process holds.
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    retry(|| std::fs::rename(from, to))
}

fn retry(mut operation: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for wait in BACKOFF {
        match operation() {
            Err(error) if is_transient(&error) => std::thread::sleep(wait),
            outcome => return outcome,
        }
    }
    operation()
}

fn is_transient(error: &Error) -> bool {
    error.kind() == ErrorKind::PermissionDenied
        || matches!(
            error.raw_os_error(),
            Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_transient_refusal_is_retried_until_it_clears() {
        let calls = Cell::new(0);
        let outcome = retry(|| {
            calls.set(calls.get() + 1);
            if calls.get() < 3 {
                Err(Error::from_raw_os_error(ERROR_SHARING_VIOLATION))
            } else {
                Ok(())
            }
        });
        assert!(outcome.is_ok());
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn a_lasting_refusal_is_reported_and_other_errors_are_not_retried() {
        let calls = Cell::new(0);
        let denied = retry(|| {
            calls.set(calls.get() + 1);
            Err(Error::from(ErrorKind::PermissionDenied))
        });
        assert_eq!(denied.unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(calls.get(), BACKOFF.len() + 1);

        calls.set(0);
        let missing = retry(|| {
            calls.set(calls.get() + 1);
            Err(Error::from(ErrorKind::NotFound))
        });
        assert_eq!(missing.unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_folder_just_filled_is_renamed() {
        let root = std::env::temp_dir().join(format!("loof-winsys-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let stage = root.join(".stage");
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::write(stage.join("manifest.toml"), "id = \"x\"").unwrap();
        rename(&stage, root.join("x")).unwrap();
        assert!(root.join("x").join("manifest.toml").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
