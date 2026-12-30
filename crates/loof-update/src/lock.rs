//! One guardian per install root: `update\guardian.lock`, opened without sharing for the whole run.
//! Windows releases it when the process ends, even killed, so a stale lock never blocks a resume.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use loof_profile::install::update;

pub struct GuardianLock {
    _file: File,
}

impl GuardianLock {
    /// Takes the lock, or fails with `WouldBlock` when another guardian holds it.
    pub fn acquire(root: &Path) -> io::Result<Self> {
        let path = update::lock_file(root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(&path)
        {
            Ok(file) => Ok(Self { _file: file }),
            // ERROR_SHARING_VIOLATION
            Err(error) if error.raw_os_error() == Some(32) => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("another guardian holds {}", path.display()),
            )),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;

    #[test]
    fn a_second_guardian_is_refused_until_the_first_releases() {
        let root = Root::new("lock");
        let first = GuardianLock::acquire(root.path()).unwrap();
        assert_eq!(
            GuardianLock::acquire(root.path()).err().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(first);
        assert!(GuardianLock::acquire(root.path()).is_ok());
    }
}
