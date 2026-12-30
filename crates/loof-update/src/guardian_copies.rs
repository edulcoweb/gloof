//! The guardian copies left in `%TEMP%`. Each transaction copies the guardian to
//! `%TEMP%\gloof-guardian-<id>\` so that it runs outside the install root; nothing removed them.
//! The core removes those that no longer run when it starts. A running guardian keeps its image
//! open without delete sharing, so its copy refuses the removal and stays.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use loof_profile::install::{RESCUE_EXE, update};

/// A copy this recent may belong to a core of another install root that is about to start it:
/// left alone until the next start.
pub const MIN_AGE: Duration = Duration::from_secs(120);

/// Removes the guardian copies of `temp` older than `min_age` whose guardian is not running;
/// returns how many went.
pub fn purge(temp: &Path, min_age: Duration) -> usize {
    let now = SystemTime::now();
    update::guardian_copies_in(temp)
        .into_iter()
        .filter(|copy| {
            fs::metadata(copy)
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| now.duration_since(modified).unwrap_or_default() >= min_age)
        })
        .filter(|copy| {
            // The executable first: a running guardian refuses it, and its folder stays whole.
            let exe = copy.join(RESCUE_EXE);
            (!exe.exists() || fs::remove_file(&exe).is_ok()) && fs::remove_dir_all(copy).is_ok()
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    fn copy(temp: &Path, id: &str) -> std::path::PathBuf {
        let exe = update::guardian_exe_in(temp, id);
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"MZ").unwrap();
        exe
    }

    #[test]
    fn the_copies_that_no_longer_run_go_and_the_running_one_stays() {
        let temp = Root::new("guardian-copies");
        copy(temp.path(), "old-1");
        copy(temp.path(), "old-2");
        let running = copy(temp.path(), "running");
        fs::create_dir_all(temp.path().join("other-folder")).unwrap();
        // A running image is open for reading and execution, without delete sharing.
        let image = OpenOptions::new()
            .read(true)
            .share_mode(0x1)
            .open(&running)
            .unwrap();

        assert_eq!(purge(temp.path(), Duration::ZERO), 2);
        drop(image);

        let left: Vec<_> = fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(running.exists());
        assert!(temp.path().join("other-folder").exists());
    }

    #[test]
    fn a_copy_just_made_is_left_for_the_next_start() {
        let temp = Root::new("guardian-copies-recent");
        let exe = copy(temp.path(), "fresh");
        assert_eq!(purge(temp.path(), MIN_AGE), 0);
        assert!(exe.exists());
    }
}
