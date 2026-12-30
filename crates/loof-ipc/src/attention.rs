//! IPC contract of attention requests: which apps "flash" (`FlashWindowEx` flash).
//!
//! **Additive** (one topic, no command) → **no bump** of
//! [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION). The core publishes a complete
//! [`AttentionEvent::Snapshot`] (the set of app keys requesting attention) on every change; the
//! dock marks the matching tiles (`.item.attention`). The keys are **the same** as the window
//! list's (shared identity resolver) → exact match with the dock tiles.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Topic of the "attention requests" stream (core → UI).
pub const TOPIC_ATTENTION: &str = "attention";

/// Payload of the [`TOPIC_ATTENTION`] topic. Discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttentionEvent {
    /// Current set of **app keys** requesting attention (flash in progress).
    Snapshot { apps: Vec<String> },
}

impl AttentionEvent {
    /// Serializes into the `payload` of a [`ToUi::Event`](crate::ToUi::Event).
    pub fn to_payload(&self) -> Value {
        serde_json::to_value(self).expect("AttentionEvent is always serializable")
    }

    /// Rebuilds from the received `payload` (`Err` on an unknown shape, never a panic).
    pub fn from_payload(payload: &Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(payload.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToUi;

    #[test]
    fn snapshot_roundtrips_in_envelope() {
        let ev = AttentionEvent::Snapshot {
            apps: vec![
                "msteams_8wekyb3d8bbwe!msteams".into(),
                "c:\\...\\spark desktop.exe".into(),
            ],
        };
        let msg = ToUi::event(TOPIC_ATTENTION, 1, ev.to_payload());
        let back: ToUi = serde_json::from_str(&serde_json::to_string(&msg).unwrap()).unwrap();
        let ToUi::Event { topic, payload, .. } = back else {
            panic!("expected Event");
        };
        assert_eq!(topic, "attention");
        assert_eq!(AttentionEvent::from_payload(&payload).unwrap(), ev);
    }

    #[test]
    fn empty_snapshot_parses() {
        let ev = AttentionEvent::Snapshot { apps: vec![] };
        assert_eq!(AttentionEvent::from_payload(&ev.to_payload()).unwrap(), ev);
    }
}
