//! Activity log vocabulary: the gestures of the editor and the events of the shell that the
//! core keeps, in a ring on disk next to `shell-incidents.jsonl`, to find out afterwards what
//! happened.
//!
//! Settings notes its gestures to the core with [`method::RECORD`], a light command nothing waits
//! for: a core that is absent or refuses it never blocks a gesture, and a lost event is acceptable.
//! The core alone owns the file. It notes the Saves, their refusals and the restarts of the shell
//! itself, and answers [`method::READ`] for the sheet of Settings and for nobody else.
//!
//! What an event may carry is closed: a kind from [`SETTINGS_EVENTS`], and a few scalar details
//! (names of objects, types of Modules, zones, counts). The core cuts every string to a short word
//! without path separators, so that no window title, application content or personal path can
//! come in through here.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Settings-to-core command methods, reserved for the Settings role.
pub mod method {
    /// [`Record`](super::Record): a batch of gestures. Gives `{ "status": "ok", "kept": n }` as
    /// soon as the core has queued them; the write comes later, grouped.
    pub const RECORD: &str = "settings.activity.record";
    /// `{}` gives [`Entries`](super::Entries): the events the ring holds, the most recent first.
    pub const READ: &str = "settings.activity.read";
}

/// Events the ring holds when it is read: older ones are forgotten.
pub const RING_EVENTS: usize = 2_000;
/// Events one [`method::RECORD`] may carry; a longer batch is refused with `-32602`.
pub const MAX_EVENTS_PER_CALL: usize = 64;
/// Bytes of one stored event, newline included. A longer one keeps only its kind.
pub const MAX_EVENT_BYTES: usize = 1024;

/// What Settings notes, the closed list of kinds it may send. The core refuses any other one.
pub const SETTINGS_EVENTS: [&str; 12] = [
    "module_added",
    "module_removed",
    "module_moved",
    "module_reordered",
    "module_standby",
    "module_awake",
    "object_added",
    "object_removed",
    "object_renamed",
    "undo",
    "discard",
    "save_blocked",
];

/// Where an event comes from.
pub const SOURCE_SETTINGS: &str = "settings";
pub const SOURCE_CORE: &str = "core";

/// One gesture, as Settings sends it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub event: String,
    #[serde(default)]
    pub details: Value,
}

impl Event {
    pub fn new(event: &str, details: Value) -> Self {
        Self {
            event: event.to_owned(),
            details,
        }
    }
}

/// Parameters of [`method::RECORD`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub events: Vec<Event>,
}

/// One stored event: what the file holds, one JSON object per line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub timestamp_unix_ms: u64,
    pub source: String,
    pub event: String,
    #[serde(default)]
    pub details: Value,
}

/// The answer of [`method::READ`]: the most recent first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entries {
    pub events: Vec<Entry>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_methods_are_settings_methods() {
        for name in [method::RECORD, method::READ] {
            assert!(name.starts_with("settings.activity."), "{name}");
        }
    }

    #[test]
    fn a_record_round_trips() {
        let record = Record {
            events: vec![Event::new(
                "module_added",
                json!({ "surface": "main", "module": "clock" }),
            )],
        };
        let text = serde_json::to_string(&record).unwrap();
        assert_eq!(serde_json::from_str::<Record>(&text).unwrap(), record);
    }

    #[test]
    fn an_event_without_details_reads() {
        let event: Event = serde_json::from_str(r#"{ "event": "undo" }"#).unwrap();
        assert_eq!(event.details, Value::Null);
    }
}
