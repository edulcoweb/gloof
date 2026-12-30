//! The `windows_update` topic: whether Windows waits for a restart (and, when a Bar asks for
//! it, how many updates wait to be installed), the detail its Flyout reads, and the names of the
//! `module.windows_update.<name>` commands.
//!
//! Every struct reads with serde defaults, so a host and a core of different versions still
//! understand each other. A payload without `restart` and without `pending` is a Module with
//! nothing to say: its chip is hidden.

use serde::{Deserialize, Serialize};

/// Topic the core publishes [`WindowsUpdateState`] on; also the config type of the Module.
pub const TOPIC: &str = "windows_update";

/// The updates the Flyout lists; the rest is a count, Windows Update has the full list.
pub const LISTED: usize = 3;

/// The commands of the Module, as `module.windows_update.<name>`
/// ([`crate::bar_modules::module_command`]).
pub mod command {
    /// `{}`: opens Windows Update in Settings.
    pub const OPEN: &str = "open";
    /// `{}`: restarts the computer, only while Windows asks for a restart. Applications keep their
    /// normal shutdown veto and save path.
    pub const RESTART_NOW: &str = "restart_now";
    /// `{ "pending": bool }`: whether the core also counts the updates waiting to be installed
    /// (`show = "pending"`), by a search of the Windows Update Agent every six hours at most.
    pub const WATCH_PENDING: &str = "watch_pending";
}

/// The same commands as the methods a client sends: `module.windows_update.<name>`. Literals,
/// because a Bar's link takes `&'static str`; the test below ties them to [`module_command`].
///
/// [`module_command`]: crate::bar_modules::module_command
pub mod method {
    pub const OPEN: &str = "module.windows_update.open";
    pub const RESTART_NOW: &str = "module.windows_update.restart_now";
    pub const WATCH_PENDING: &str = "module.windows_update.watch_pending";
}

/// A wall-clock time of the user's time zone, as Windows' Task Scheduler gives the planned restart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

impl LocalTime {
    /// The wall-clock time of a count of seconds since 1970-01-01 00:00 of the user's own time
    /// zone (a UTC time moved by the zone's offset): the minute, the seconds dropped.
    pub fn from_local_seconds(seconds: i64) -> Self {
        let days = seconds.div_euclid(86_400);
        let minutes = seconds.rem_euclid(86_400) / 60;
        // Days since 1970-01-01 to a calendar date (proleptic Gregorian).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let day_of_era = z.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * day_of_year + 2) / 153;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        Self {
            year: (year_of_era + era * 400 + i64::from(month <= 2)) as u16,
            month: month as u8,
            day: (day_of_year - (153 * shifted + 2) / 5 + 1) as u8,
            hour: (minutes / 60) as u8,
            minute: (minutes % 60) as u8,
        }
    }

    /// The time of day as the chip and the Flyout say it: `03:00`.
    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// Payload of [`TOPIC`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowsUpdateState {
    /// Windows waits for a restart (`RebootRequired` or `RebootPending`).
    pub restart: bool,
    /// The updates waiting to be installed, as of the last search. Counted only while `watching`.
    pub pending: u32,
    /// The core counts pending updates (see [`command::WATCH_PENDING`]); echoed so that a Bar can
    /// tell a core that forgot its request (a restart) and ask again.
    pub watching: bool,
    /// When Windows plans to restart, if it plans to and the core can read it.
    pub scheduled: Option<LocalTime>,
    /// Counts every change of what the detail says: the Flyout asks for it again when it moves.
    pub rev: u64,
}

/// The hours Windows does not restart by itself: `start` and `end` are hours of the day, 0 to 23.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActiveHours {
    pub start: u8,
    pub end: u8,
}

/// What the Flyout's list of updates is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListKind {
    /// Updates ready to be installed.
    Ready,
    /// Installed updates that wait for the restart (also a list this version does not know).
    #[default]
    #[serde(other)]
    Waiting,
}

/// One update of the list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateItem {
    pub title: String,
}

/// What the Flyout reads (`system.module_detail` with `{ "module": "windows_update" }`) when it
/// opens and whenever the topic's `rev` moves.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowsUpdateDetail {
    pub state: WindowsUpdateState,
    pub active_hours: Option<ActiveHours>,
    pub kind: ListKind,
    /// A search has answered: until then `updates` is not known, not empty.
    pub known: bool,
    /// A search is running; its answer moves `rev`.
    pub searching: bool,
    /// How many updates the search found, [`LISTED`] of which are in `updates`.
    pub total: u32,
    pub updates: Vec<UpdateItem>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar_modules::{module_command, parse_module_command};
    use crate::module_detail::DetailModule;

    #[test]
    fn the_methods_are_the_commands_of_the_modules_namespace() {
        for (name, method) in [
            (command::OPEN, method::OPEN),
            (command::RESTART_NOW, method::RESTART_NOW),
            (command::WATCH_PENDING, method::WATCH_PENDING),
        ] {
            assert_eq!(module_command(TOPIC, name), method);
            assert_eq!(
                parse_module_command(method),
                Some((DetailModule::WindowsUpdate, name))
            );
        }
    }

    #[test]
    fn a_count_of_local_seconds_is_a_wall_clock_time() {
        // 2026-10-29 14:05:59 is 1_793_282_759 s after 1970-01-01 00:00.
        let time = LocalTime::from_local_seconds(1_793_282_759);
        assert_eq!(
            time,
            LocalTime {
                year: 2026,
                month: 10,
                day: 29,
                hour: 14,
                minute: 5
            }
        );
        assert_eq!(
            LocalTime::from_local_seconds(0),
            LocalTime {
                year: 1970,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0
            }
        );
        // A leap day, and a time before the epoch.
        assert_eq!(LocalTime::from_local_seconds(951_782_400).day, 29);
        assert_eq!(LocalTime::from_local_seconds(-60).clock(), "23:59");
    }

    #[test]
    fn a_time_of_day_has_two_digits_each() {
        let time = LocalTime {
            hour: 3,
            minute: 5,
            ..LocalTime::default()
        };
        assert_eq!(time.clock(), "03:05");
    }

    #[test]
    fn an_empty_payload_is_a_module_with_nothing_to_say() {
        let state: WindowsUpdateState = serde_json::from_str("{}").unwrap();
        assert_eq!(state, WindowsUpdateState::default());
        assert!(!state.restart && state.pending == 0 && state.scheduled.is_none());
    }

    #[test]
    fn a_newer_core_still_reads() {
        let detail: WindowsUpdateDetail = serde_json::from_str(
            r#"{"state":{"restart":true,"scheduled":{"year":2026,"month":10,"day":30,"hour":3,"minute":0,"zone":1},"rev":4,"later":1},"kind":"drivers","known":true,"total":5,"updates":[{"title":"KB1","size":3}],"active_hours":{"start":8,"end":18},"extra":1}"#,
        )
        .unwrap();
        assert!(detail.state.restart);
        assert_eq!(detail.state.scheduled.unwrap().hour, 3);
        // A list kind this version does not know is the one that waits for the restart.
        assert_eq!(detail.kind, ListKind::Waiting);
        assert_eq!(detail.total, 5);
        assert_eq!(detail.updates[0].title, "KB1");
        assert_eq!(detail.active_hours, Some(ActiveHours { start: 8, end: 18 }));
    }
}
