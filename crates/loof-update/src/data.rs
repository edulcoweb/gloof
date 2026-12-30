//! The copy of the data root taken before the swap, and its restoration on rollback.
//!
//! The whole root is copied (`%APPDATA%\gloof` for the default profile) except `logs\`: logs stay
//! where they are, so a rollback keeps the journal of the failure. Links and junctions are skipped,
//! never followed. A `.git` of the configuration is copied like any other folder.
//!
//! The restoration only moves folders, and each step checks what is already done, so a rollback
//! interrupted at any point resumes:
//!
//! 1. the live root, as N left it, moves aside to `failed-data` (kept for the diagnostic). On the
//!    same volume this is a rename or nothing: a file held open in the root (an antivirus, an editor)
//!    fails the rollback with the root intact, and the next run retries. Across volumes
//!    the root is copied aside first, then removed;
//! 2. the copy becomes the live root (a rename, else a copy through a staging folder), and a marker
//!    next to `failed-data` records it;
//! 3. `logs\` comes back from the root set aside.

use std::fs;
use std::io;
use std::path::Path;
use std::time::Instant;

/// Top-level folders of the data root left out of the copy and kept in place on restoration.
const KEPT_IN_PLACE: [&str; 1] = ["logs"];

/// What a copy took, for the guardian's log and the B4 measurements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyReport {
    pub files: u64,
    pub bytes: u64,
    pub millis: u128,
}

/// Copies `root` into `destination`, which must not exist yet (a previous partial copy is removed
/// by the caller: before the swap the live root is still untouched).
pub fn copy_root(root: &Path, destination: &Path) -> io::Result<CopyReport> {
    let started = Instant::now();
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", destination.display()),
        ));
    }
    let mut report = CopyReport::default();
    fs::create_dir_all(destination)?;
    if root.is_dir() {
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let name = entry.file_name();
            if KEPT_IN_PLACE
                .iter()
                .any(|kept| name.to_string_lossy().eq_ignore_ascii_case(kept))
            {
                continue;
            }
            copy_tree(&entry.path(), &destination.join(&name), &mut report)?;
        }
    }
    report.millis = started.elapsed().as_millis();
    Ok(report)
}

fn copy_tree(source: &Path, target: &Path, report: &mut CopyReport) -> io::Result<()> {
    let kind = fs::symlink_metadata(source)?.file_type();
    if kind.is_symlink() {
        return Ok(());
    }
    if kind.is_dir() {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(&entry.path(), &target.join(entry.file_name()), report)?;
        }
    } else {
        report.bytes += fs::copy(source, target)?;
        report.files += 1;
    }
    Ok(())
}

/// `ERROR_NOT_SAME_DEVICE`: a rename across volumes.
const NOT_SAME_DEVICE: i32 = 17;

/// The marker of a finished step 2, next to `aside`.
fn restored_marker(aside: &Path) -> std::path::PathBuf {
    let mut name = aside.file_name().unwrap_or_default().to_os_string();
    name.push(".restored");
    aside.with_file_name(name)
}

/// Puts `copy` back as `root`, setting the current `root` aside as `aside`; idempotent.
pub fn restore_root(root: &Path, copy: &Path, aside: &Path) -> io::Result<()> {
    let marker = restored_marker(aside);
    // Step 2 done by a run that died before its marker: the copy was renamed into place.
    let restored = marker.exists() || (root.exists() && aside.exists() && !copy.exists());
    if !restored {
        if !copy.exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "the copy {} of {} is missing: nothing restored",
                    copy.display(),
                    root.display()
                ),
            ));
        }
        // 1. The live root moves aside, unless a previous run already did it; what is left of it
        // after a copy across volumes goes.
        if root.exists() {
            if !aside.exists() {
                if let Some(parent) = aside.parent() {
                    fs::create_dir_all(parent)?;
                }
                set_aside(root, aside)?;
            }
            if root.exists() {
                fs::remove_dir_all(root)?;
            }
        }
        // 2. The copy becomes the live root.
        if !root.exists() {
            put_in_place(copy, root)?;
        }
        fs::write(&marker, b"")?;
        // Only left by a copy across volumes.
        let _ = fs::remove_dir_all(copy);
    }
    // 3. The logs of the failure come back.
    for kept in KEPT_IN_PLACE {
        let from = aside.join(kept);
        let to = root.join(kept);
        if from.exists() && !to.exists() {
            move_dir(&from, &to)?;
        }
    }
    Ok(())
}

/// Step 1: a rename; across volumes only, a copy through a staging folder (the root stays).
fn set_aside(root: &Path, aside: &Path) -> io::Result<()> {
    match loof_winsys::fs::rename(root, aside) {
        Ok(()) => Ok(()),
        Err(error) if error.raw_os_error() == Some(NOT_SAME_DEVICE) => {
            let staging = aside.with_extension("moving");
            let _ = fs::remove_dir_all(&staging);
            copy_tree(root, &staging, &mut CopyReport::default())?;
            loof_winsys::fs::rename(&staging, aside)
        }
        Err(error) => Err(error),
    }
}

/// Step 2: a rename, else a copy through a staging folder renamed into place.
fn put_in_place(copy: &Path, root: &Path) -> io::Result<()> {
    if loof_winsys::fs::rename(copy, root).is_ok() {
        return Ok(());
    }
    let staging = root.with_extension("moving");
    let _ = fs::remove_dir_all(&staging);
    copy_tree(copy, &staging, &mut CopyReport::default())?;
    loof_winsys::fs::rename(&staging, root)
}

/// A rename when both are on the same volume, else a copy followed by the removal of the source.
fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    if loof_winsys::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let staging = to.with_extension("moving");
    let _ = fs::remove_dir_all(&staging);
    copy_tree(from, &staging, &mut CopyReport::default())?;
    loof_winsys::fs::rename(&staging, to)?;
    fs::remove_dir_all(from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;
    use std::path::PathBuf;

    fn write(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    /// A data root with configuration, a Theme, a `.git` and logs.
    fn data_root(base: &Path) -> PathBuf {
        let root = base.join("Roaming").join("gloof");
        write(&root.join("gloof.toml"), "version = 12\n");
        write(&root.join("themes/mine/theme.toml"), "accent = 1");
        write(&root.join(".git/HEAD"), "ref: refs/heads/main");
        write(&root.join("logs/crash.log"), "before");
        root
    }

    #[test]
    fn the_copy_takes_everything_but_the_logs() {
        let scratch = Root::new("data-copy");
        let root = data_root(scratch.path());
        let copy = scratch.path().join("update/t1/data");
        let report = copy_root(&root, &copy).unwrap();
        assert_eq!(report.files, 3);
        assert_eq!(report.bytes, 13 + 10 + 20);
        assert_eq!(read(&copy.join("gloof.toml")), "version = 12\n");
        assert_eq!(read(&copy.join("themes/mine/theme.toml")), "accent = 1");
        assert!(copy.join(".git/HEAD").is_file());
        assert!(!copy.join("logs").exists());
        // An existing destination is never merged into.
        assert_eq!(
            copy_root(&root, &copy).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn a_rollback_puts_the_copy_back_and_keeps_the_failure_aside() {
        let scratch = Root::new("data-restore");
        let root = data_root(scratch.path());
        let copy = scratch.path().join("update/t1/data");
        let aside = scratch.path().join("update/t1/failed-data");
        copy_root(&root, &copy).unwrap();
        // N migrates the configuration, adds a file and logs its failure.
        write(&root.join("gloof.toml"), "version = 13\n");
        write(&root.join("new-state.json"), "{}");
        write(&root.join("logs/crash.log"), "N failed");

        restore_root(&root, &copy, &aside).unwrap();
        assert_eq!(read(&root.join("gloof.toml")), "version = 12\n");
        assert!(!root.join("new-state.json").exists());
        assert_eq!(read(&root.join("themes/mine/theme.toml")), "accent = 1");
        // The logs of the failure stay with the restored root.
        assert_eq!(read(&root.join("logs/crash.log")), "N failed");
        // N's state is kept aside for the diagnostic; the copy is consumed.
        assert_eq!(read(&aside.join("gloof.toml")), "version = 13\n");
        assert!(!copy.exists());
        // Run again (a guardian resumed after a crash): nothing changes.
        restore_root(&root, &copy, &aside).unwrap();
        assert_eq!(read(&root.join("gloof.toml")), "version = 12\n");
        assert_eq!(read(&root.join("logs/crash.log")), "N failed");
    }

    #[test]
    fn a_rollback_interrupted_after_setting_aside_resumes() {
        let scratch = Root::new("data-resume");
        let root = data_root(scratch.path());
        let copy = scratch.path().join("update/t1/data");
        let aside = scratch.path().join("update/t1/failed-data");
        copy_root(&root, &copy).unwrap();
        write(&root.join("gloof.toml"), "version = 13\n");
        // Interrupted right after step 1: the live root is aside, nothing in its place.
        fs::rename(&root, &aside).unwrap();
        assert!(!root.exists());

        restore_root(&root, &copy, &aside).unwrap();
        assert_eq!(read(&root.join("gloof.toml")), "version = 12\n");
        assert_eq!(read(&root.join("logs/crash.log")), "before");
    }

    #[test]
    fn a_file_held_open_in_the_root_fails_the_restore_with_the_root_intact() {
        use std::os::windows::fs::OpenOptionsExt;
        let scratch = Root::new("data-held");
        let root = data_root(scratch.path());
        let copy = scratch.path().join("update/t1/data");
        let aside = scratch.path().join("update/t1/failed-data");
        copy_root(&root, &copy).unwrap();
        write(&root.join("gloof.toml"), "version = 13\n");
        write(&root.join("gloof.toml.v8.bak"), "version = 8\n");
        // An antivirus or an editor: read shared, no delete sharing.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(root.join("gloof.toml.v8.bak"))
            .unwrap();
        assert!(restore_root(&root, &copy, &aside).is_err());
        // Nothing of N's root was lost, nothing was set aside half-way.
        assert_eq!(read(&root.join("gloof.toml")), "version = 13\n");
        assert_eq!(read(&root.join("themes/mine/theme.toml")), "accent = 1");
        assert!(!aside.exists());
        assert!(copy.join("gloof.toml").is_file());
        drop(held);
        // Released: the resumed rollback restores and keeps N's root whole aside.
        restore_root(&root, &copy, &aside).unwrap();
        assert_eq!(read(&root.join("gloof.toml")), "version = 12\n");
        assert!(!root.join("gloof.toml.v8.bak").exists());
        assert_eq!(read(&aside.join("gloof.toml")), "version = 13\n");
        assert_eq!(read(&aside.join("gloof.toml.v8.bak")), "version = 8\n");
    }

    #[test]
    fn a_rollback_interrupted_after_the_copy_was_renamed_is_not_redone() {
        let scratch = Root::new("data-renamed");
        let root = data_root(scratch.path());
        let copy = scratch.path().join("update/t1/data");
        let aside = scratch.path().join("update/t1/failed-data");
        copy_root(&root, &copy).unwrap();
        write(&root.join("gloof.toml"), "version = 13\n");
        // Steps 1 and 2 done, the marker not written yet.
        fs::rename(&root, &aside).unwrap();
        fs::rename(&copy, &root).unwrap();
        restore_root(&root, &copy, &aside).unwrap();
        assert_eq!(read(&root.join("gloof.toml")), "version = 12\n");
        assert_eq!(read(&aside.join("gloof.toml")), "version = 13\n");
    }

    #[test]
    fn a_rollback_without_copy_nor_root_is_an_error() {
        let scratch = Root::new("data-missing");
        let root = scratch.path().join("Roaming/gloof");
        let copy = scratch.path().join("update/t1/data");
        let aside = scratch.path().join("update/t1/failed-data");
        assert_eq!(
            restore_root(&root, &copy, &aside).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    /// B4 measurement: `LOOF_COPY_SAMPLE=<a real data root>` (read only; the copy goes to %TEMP%).
    #[test]
    #[ignore = "needs a real data root"]
    fn measure_the_copy_of_a_real_root() {
        let sample = std::env::var_os("LOOF_COPY_SAMPLE").expect("LOOF_COPY_SAMPLE");
        let scratch = Root::new("data-measure");
        let report = copy_root(Path::new(&sample), &scratch.path().join("data")).unwrap();
        println!(
            "B4 copy: {} files, {} bytes, {} ms",
            report.files, report.bytes, report.millis
        );
    }
}
