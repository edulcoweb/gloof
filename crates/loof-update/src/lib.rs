//! The update transaction: its durable state, the rollback history kept across
//! transactions, the guardian's lock, the publisher check of the releases, and the release channel
//! the user chose.
//!
//! The core opens a transaction (`prepared`, then `quiescing` before it exits); the guardian
//! `gloof-rescue --transaction` drives it to `committed`, `aborted` or `rolled_back`. Every change is
//! written atomically: a transaction interrupted at any point (power cut, reboot) resumes from the
//! last state on disk. Only `loof-profile` names the files (`loof_profile::install::update`).

pub mod auto_check;
pub mod channel;
pub mod data;
pub mod fault;
pub mod guardian_copies;
pub mod health;
pub mod history;
pub mod lock;
pub mod offer;
pub mod repair;
pub mod transaction;
pub mod trust;

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Writes `contents` to `path` through a sibling temporary file, synced, then renamed over it: a
/// reader sees the old file or the new one, never a truncated one. A reader that holds `path` open
/// without `FILE_SHARE_DELETE` (an antivirus, a script polling the state) refuses the rename while
/// its handle lives: the rename is retried for a moment, then the error names the file.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("tmp.{}", std::process::id()));
    let written = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = loof_winsys::fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(io::Error::new(
            error.kind(),
            format!("{} not replaced: {error}", path.display()),
        ));
    }
    Ok(())
}

/// Milliseconds since the Unix epoch, the clock of every transaction timestamp.
pub fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// `bytes` in lowercase hexadecimal, the form of every SHA-256 gloof writes or compares (the
/// digests of `sha2` 0.11 no longer implement `LowerHex`).
pub fn lower_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

#[cfg(test)]
pub(crate) mod scratch {
    use std::path::{Path, PathBuf};

    /// A temporary install root, removed on drop.
    pub struct Root(pub PathBuf);

    impl Root {
        pub fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "loof-update-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::Duration;

    const FILE_SHARE_READ: u32 = 0x1;

    #[test]
    fn lower_hex_writes_two_lowercase_digits_per_byte() {
        assert_eq!(lower_hex(&[0x00, 0xab, 0x0f, 0xff]), "00ab0fff");
        assert_eq!(lower_hex(&[]), "");
    }

    /// A reader as an antivirus or a polling script opens the file: shared for reading only.
    fn hold(path: &Path) -> fs::File {
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .unwrap()
    }

    #[test]
    fn a_reader_without_share_delete_only_delays_the_write() {
        let root = Root::new("held-briefly");
        let path = root.path().join("transaction.json");
        write_atomic(&path, b"old").unwrap();
        let reader = hold(&path);
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(reader);
        });
        write_atomic(&path, b"new").unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn a_reader_that_never_lets_go_fails_the_write_cleanly() {
        let root = Root::new("held-for-good");
        let path = root.path().join("transaction.json");
        write_atomic(&path, b"old").unwrap();
        let reader = hold(&path);
        let error = write_atomic(&path, b"new").unwrap_err();
        drop(reader);
        assert!(error.to_string().contains("transaction.json"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"old");
        let left: Vec<_> = fs::read_dir(root.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "the temporary file is removed");
    }
}
