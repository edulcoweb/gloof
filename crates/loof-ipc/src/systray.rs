//! IPC contract of the systray.
//!
//! **Additive** (one topic + one method) → **no bump** of
//! [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION), like the dock.
//!
//! - **Stream** (core → UI): payload of a [`ToUi::Event`](crate::ToUi::Event) on the
//!   [`TOPIC_SYSTRAY`] topic — a complete [`SystrayEvent::Snapshot`] on every change (v1, like the
//!   window-list). Icons are cache **URLs** (`SetVirtualHostNameToFolderMapping`), never
//!   pixels.
//! - **Command** (UI → core): [`method::ACTIVATE`] sends a click back to the owner app.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Topic of the systray stream (core → UI).
pub const TOPIC_SYSTRAY: &str = "systray";

/// A notification-area icon, as presented to the bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystrayIcon {
    /// **Instance** key (the core formed it from `owner:uid`) — target of `activate`. Changes when
    /// the app restarts.
    pub id: String,
    /// **Stable** key of the app (exe basename, lowercase) — survives restarts; used for pinning
    /// and for the ordering on the bar side. Empty if the exe is inaccessible.
    #[serde(default)]
    pub app: String,
    /// Stable key of the icon within its app (`app:uid`). Unlike `app`, it tells apart the several
    /// icons published by a single process (Explorer notably publishes USB, sound and Bluetooth).
    /// Empty in old payloads.
    #[serde(default)]
    pub order_key: String,
    /// Control icon owned by the product: the core pins it once, then it folds and moves like the
    /// others.
    #[serde(default, skip_serializing_if = "is_false")]
    pub system: bool,
    pub tooltip: String,
    /// **URL** of the icon (cache served by a virtual mapping of the former web host). `None` if
    /// not extracted yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Payload of the [`TOPIC_SYSTRAY`] topic. Discriminated by `kind` (the JS switches on it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SystrayEvent {
    /// Complete state of the icons (republished on every change, v1). `pinned` = stable app keys
    /// pinned by the user (drag & drop, [`method::PINS`]), in display order. The list is always
    /// explicit; its absence in an old payload reads as an empty list.
    Snapshot {
        icons: Vec<SystrayIcon>,
        #[serde(default)]
        pinned: Vec<String>,
    },
}

impl SystrayEvent {
    /// Serializes into the `payload` of a [`ToUi::Event`](crate::ToUi::Event).
    pub fn to_payload(&self) -> Value {
        serde_json::to_value(self).expect("SystrayEvent is always serializable")
    }

    /// Rebuilds from the received `payload` (`Err` on an unknown shape, never a panic).
    pub fn from_payload(payload: &Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(payload.clone())
    }
}

/// Command methods of the systray (UI → core).
pub mod method {
    /// Send a click back to the owner app of an icon. Params: [`ActivateRef`](super::ActivateRef).
    pub const ACTIVATE: &str = "systray.activate";
    /// Persist a new icon order (drag-reorder). Params: [`ReorderRef`](super::ReorderRef).
    pub const REORDER: &str = "systray.reorder";
    /// Persist the list of pinned apps (drag & drop between zones). Params:
    /// [`PinsRef`](super::PinsRef).
    pub const PINS: &str = "systray.pins";
    /// Inspection details of an icon (Alt+right-click → popup). Params:
    /// [`InfoRef`](super::InfoRef). Response: `{ hwnd, uid, callback, version, exe }`.
    pub const INFO: &str = "systray.info";
}

/// Params of `activate`: which icon, which gesture (`"left"` / `"right"` / `"double"`).
///
/// `"double"` = **second** click of a left double-click; the first one has already been sent as
/// `"left"`, exactly as Windows relays both. Some apps (SteelSeries GG) only listen to the
/// double-click. **Additive** change: no bump of `PROTOCOL_VERSION`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivateRef {
    pub id: String,
    pub button: String,
}

/// Params of `reorder`: the new sequence of **stable icon keys**
/// (`SystrayIcon::order_key`). The core still accepts the old app keys when reading the state,
/// then replaces them at the next reordering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReorderRef {
    pub order: Vec<String>,
}

/// Params of `pins`: the pinned **stable app keys**, in display order. Full list on every send
/// (like `reorder`); the core persists it and the snapshot carries it over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinsRef {
    pub pinned: Vec<String>,
}

/// Params of `info`: which icon (by its instance `id`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InfoRef {
    pub id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ToCore, ToUi};

    #[test]
    fn snapshot_roundtrips_in_envelope() {
        let ev = SystrayEvent::Snapshot {
            icons: vec![
                SystrayIcon {
                    id: "2040e:7".into(),
                    app: "radeonsoftware".into(),
                    order_key: "radeonsoftware:7".into(),
                    system: false,
                    tooltip: "AMD Software".into(),
                    icon: Some("https://loof.icons/systray-2040e_7.png".into()),
                },
                SystrayIcon {
                    id: "10a0e:0".into(),
                    app: "nativeui".into(),
                    order_key: "nativeui:0".into(),
                    system: false,
                    tooltip: "Synology".into(),
                    icon: None,
                },
            ],
            pinned: vec!["radeonsoftware".into()],
        };
        let msg = ToUi::event(TOPIC_SYSTRAY, 3, ev.to_payload());
        let back: ToUi = serde_json::from_str(&serde_json::to_string(&msg).unwrap()).unwrap();
        let ToUi::Event { topic, payload, .. } = back else {
            panic!("expected Event");
        };
        assert_eq!(topic, "systray");
        assert_eq!(SystrayEvent::from_payload(&payload).unwrap(), ev);
    }

    /// A snapshot from before `pinned` still reads as an explicit empty list.
    #[test]
    fn snapshot_without_pinned_still_parses() {
        let payload = serde_json::json!({ "kind": "snapshot", "icons": [] });
        let ev = SystrayEvent::from_payload(&payload).unwrap();
        assert_eq!(
            ev,
            SystrayEvent::Snapshot {
                icons: vec![],
                pinned: vec![]
            }
        );
        assert_eq!(ev.to_payload()["pinned"], serde_json::json!([]));
    }

    #[test]
    fn icon_without_order_key_keeps_the_legacy_app_fallback() {
        let icon: SystrayIcon = serde_json::from_value(serde_json::json!({
            "id": "owner:100",
            "app": "explorer",
            "tooltip": "Volume"
        }))
        .unwrap();

        assert_eq!(icon.app, "explorer");
        assert!(icon.order_key.is_empty());
    }

    /// Round-trip of the `pins` params in the command envelope.
    #[test]
    fn pins_params_roundtrip() {
        let cmd = ToCore::Command {
            id: 2,
            method: method::PINS.into(),
            params: serde_json::to_value(PinsRef {
                pinned: vec!["1password".into(), "steelseriesgg".into()],
            })
            .unwrap(),
            target_surface: None,
        };
        let back: ToCore = serde_json::from_str(&serde_json::to_string(&cmd).unwrap()).unwrap();
        let ToCore::Command { method, params, .. } = back else {
            panic!("expected Command");
        };
        assert_eq!(method, "systray.pins");
        let p: PinsRef = serde_json::from_value(params).unwrap();
        assert_eq!(p.pinned, vec!["1password", "steelseriesgg"]);
    }

    #[test]
    fn absent_icon_is_omitted() {
        let s = serde_json::to_string(&SystrayIcon {
            id: "a".into(),
            app: "x".into(),
            order_key: "x:1".into(),
            system: false,
            tooltip: "t".into(),
            icon: None,
        })
        .unwrap();
        assert!(!s.contains("icon"), "icon absent when None: {s}");
    }

    #[test]
    fn activate_params_roundtrip() {
        let cmd = ToCore::Command {
            id: 1,
            method: method::ACTIVATE.into(),
            params: serde_json::to_value(ActivateRef {
                id: "2040e:7".into(),
                button: "right".into(),
            })
            .unwrap(),
            target_surface: None,
        };
        let back: ToCore = serde_json::from_str(&serde_json::to_string(&cmd).unwrap()).unwrap();
        let ToCore::Command { method, params, .. } = back else {
            panic!("expected Command");
        };
        assert_eq!(method, "systray.activate");
        let a: ActivateRef = serde_json::from_value(params).unwrap();
        assert_eq!(a.id, "2040e:7");
        assert_eq!(a.button, "right");
    }
}
