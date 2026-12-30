//! The tour of the first launch: the first time the public install starts, the core
//! opens Settings on its tour, whose last step asks whether gloof starts with Windows. An update
//! whose novelties deserve a tour raises [`TOUR_EDITION`]: its first start opens the tour again,
//! and Settings shows only the steps the user has not seen.
//!
//! The setup cannot ask (Velopack's setup has no option screen), so the question comes with
//! the tour. Start with Windows stays on by default: skipping or closing the tour changes nothing.
//!
//! Only the copy that owns the logon entry (the public install, in the default profile) offers it:
//! development builds and the daily installation never open the tour by themselves. Each edition is
//! offered once per profile and remembered in the durable root (`tour-offered`, the edition), which
//! neither an update nor a new setup touches. Settings itself keeps the edition seen
//! (`tour_edition`, module `tour` of Settings) and does not show a step twice.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use loof_ipc::SurfaceId;
use loof_ipc::system::{TOUR_ARGUMENT, TOUR_EDITION};

use crate::publisher::Publisher;

/// The file, in the durable root, that holds the last edition of the tour offered.
const OFFERED_FILE: &str = "tour-offered";

/// How long the core is up before it opens the tour: the desktop shows first.
const SETTLE: Duration = Duration::from_secs(3);

/// Whether the tour is offered at this start: an edition not offered yet, by the copy that owns
/// the logon entry, and no Settings already open (the user is busy elsewhere).
fn must_offer(offered: u32, owns_entry: bool, settings_connected: bool) -> bool {
    offered < TOUR_EDITION && owns_entry && !settings_connected
}

/// The edition in the file: none (0) when it is absent or unreadable.
fn parse_offered(text: Option<&str>) -> u32 {
    text.and_then(|text| text.trim().parse().ok()).unwrap_or(0)
}

fn read_offered(path: &Path) -> u32 {
    parse_offered(std::fs::read_to_string(path).ok().as_deref())
}

fn offered_path() -> Option<PathBuf> {
    loof_profile::Profile::DEFAULT
        .roaming_dir()
        .map(|root| root.join(OFFERED_FILE))
}

fn remember_offered(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::config::write_atomic(path, &TOUR_EDITION.to_string())
}

/// Opens the tour once, a few seconds after the start, when this start is the first one.
pub(crate) fn spawn(publisher: Arc<Publisher>) {
    let owns_entry = crate::autostart::owned_here();
    let Some(path) = offered_path() else {
        return;
    };
    if !must_offer(read_offered(&path), owns_entry, false) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("first-launch-tour".to_owned())
        .spawn(move || {
            std::thread::sleep(SETTLE);
            let connected = publisher.has_surface(&SurfaceId::internal_settings());
            if !must_offer(read_offered(&path), owns_entry, connected) {
                return;
            }
            // Remembered before it opens: a tour that fails to open is not retried at each start.
            if let Err(error) = remember_offered(&path) {
                eprintln!("[loof-core] first launch: the tour offer was not kept ({error})");
                return;
            }
            if let Err(error) = crate::control_tray::open_settings_with(&[TOUR_ARGUMENT.to_owned()])
            {
                eprintln!("[loof-core] first launch: the tour did not open ({error})");
            }
        });
    if let Err(error) = spawned {
        eprintln!("[loof-core] first launch: the tour thread did not start ({error})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_edition_is_offered_once_by_the_copy_that_owns_the_logon_entry() {
        assert!(must_offer(0, true, false));
        // Already offered: a later start does not ask again.
        assert!(!must_offer(TOUR_EDITION, true, false));
        // An update that raises the edition offers its new steps.
        assert!(must_offer(TOUR_EDITION - 1, true, false));
        // A development build or the daily installation never opens it by itself.
        assert!(!must_offer(0, false, false));
        // Settings already open: not on top of what the user is doing.
        assert!(!must_offer(0, true, true));
    }

    #[test]
    fn a_missing_or_unreadable_file_counts_as_no_edition() {
        assert_eq!(parse_offered(None), 0);
        assert_eq!(parse_offered(Some("0.42.0")), 0);
        assert_eq!(parse_offered(Some("1\n")), 1);
    }
}
