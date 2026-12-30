//! IPC vocabulary of the shell's own lifecycle: the host tells the core its surfaces are
//! warm, the core tells it when the work area may change, and, at the end, that the shell is about
//! to go; the host answers once its Bar and Dock have left the screen.
//!
//! - Core to host: an event on [`TOPIC`], sent to the Popup connection only, carrying a
//!   [`ShellEvent`]. A host that does not know the topic or the phase ignores it.
//! - Host to core (Popup role): [`method::READY`] once every Bar and Dock is painted and waits for
//!   its entrance, [`method::LEFT`] once the exit is over. A core that does not know a method
//!   refuses it; neither side waits for the other longer than a bounded delay.
//!
//! New topics, methods and phases are additive: no bump of [`crate::PROTOCOL_VERSION`].

use serde::{Deserialize, Serialize};

/// Topic of the lifecycle events, core to host.
pub const TOPIC: &str = "shell";

/// RPC methods of the shell's lifecycle.
pub mod method {
    /// The host's Bars and Docks are painted, still cloaked, their bands not reserved yet:
    /// `{ "session": <generation> }` gives `{}`. The core answers with [`super::ShellEvent::Enter`]
    /// once the taskbar is handled.
    pub const READY: &str = "shell.ready";
    /// The host's Bars and Docks have played their exit and are cloaked: `{ "bands": [hwnd…] }`
    /// gives `{}`. `bands`, on a relaunch only, lists the windows whose bands the host leaves
    /// reserved for its successor.
    pub const LEFT: &str = "shell.left";
}

/// What the core tells the host on [`TOPIC`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum ShellEvent {
    /// The taskbar is handled: the host reserves its bands in one pass, then its surfaces enter.
    Enter {
        /// Windows of the previous host, gone, whose bands it left reserved through a relaunch:
        /// the new host removes them in the same pass as its own reservations.
        #[serde(default)]
        stale: Vec<i64>,
    },
    /// The shell stops, hands over, or relaunches its host: the surfaces play their entrance
    /// backwards and disappear, then the host answers [`method::LEFT`].
    Leave {
        /// The surfaces give their bands back to the work area as they go: on a stop and a
        /// hand-over, not on a relaunch whose next host takes them over.
        #[serde(default)]
        release: bool,
    },
    /// A preview of Settings shows a Bar or a Dock the running shell has not: the host opens
    /// its window, from the same description as a surface of its launch (`--surfaces`). The core
    /// accepts its connection from then on.
    Open { surface: serde_json::Value },
    /// The preview that showed the surface `name` ended, or shows it no more: the host closes its
    /// window and gives its band back.
    Close { name: String },
}

impl ShellEvent {
    /// Reads the payload of an event on [`TOPIC`]. An unknown phase, from a newer core, is `None`:
    /// the host ignores it.
    pub fn parse(payload: &serde_json::Value) -> Option<Self> {
        serde_json::from_value(payload.clone()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_leave_round_trips_through_serde() {
        let event = ShellEvent::Leave { release: true };
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(value, json!({ "phase": "leave", "release": true }));
        assert_eq!(ShellEvent::parse(&value), Some(event));
        assert_eq!(
            ShellEvent::parse(&json!({ "phase": "leave", "release": false })),
            Some(ShellEvent::Leave { release: false })
        );
    }

    #[test]
    fn a_surface_of_a_preview_opens_and_closes() {
        let open = ShellEvent::Open {
            surface: json!({ "name": "side", "type": "dock" }),
        };
        let value = serde_json::to_value(&open).unwrap();
        assert_eq!(
            value,
            json!({ "phase": "open", "surface": { "name": "side", "type": "dock" } })
        );
        assert_eq!(ShellEvent::parse(&value), Some(open));
        assert_eq!(
            ShellEvent::parse(&json!({ "phase": "close", "name": "side" })),
            Some(ShellEvent::Close {
                name: "side".into()
            })
        );
    }

    #[test]
    fn a_leave_without_release_keeps_the_bands() {
        assert_eq!(
            ShellEvent::parse(&json!({ "phase": "leave" })),
            Some(ShellEvent::Leave { release: false })
        );
    }

    #[test]
    fn an_enter_carries_the_stale_bands_and_defaults_to_none() {
        let event = ShellEvent::Enter {
            stale: vec![0x1234, 0x5678],
        };
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(
            value,
            json!({ "phase": "enter", "stale": [0x1234, 0x5678] })
        );
        assert_eq!(ShellEvent::parse(&value), Some(event));
        assert_eq!(
            ShellEvent::parse(&json!({ "phase": "enter" })),
            Some(ShellEvent::Enter { stale: Vec::new() })
        );
    }

    #[test]
    fn an_unknown_phase_is_ignored_without_error() {
        assert_eq!(ShellEvent::parse(&json!({ "phase": "pause" })), None);
        assert_eq!(ShellEvent::parse(&json!({ "phase": 3 })), None);
        assert_eq!(ShellEvent::parse(&json!({})), None);
        assert_eq!(ShellEvent::parse(&json!(null)), None);
    }
}
