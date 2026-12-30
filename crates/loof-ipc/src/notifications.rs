//! IPC contract of notifications.
//!
//! **Additive** (one topic + one method) → **no bump** of
//! [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION), like the dock and the systray.
//!
//! - **Stream** (core → UI): payload of a [`ToUi::Event`](crate::ToUi::Event) on the
//!   [`TOPIC_NOTIFICATIONS`] topic — a complete [`NotificationsEvent::Snapshot`] on every change
//!   (v1, like the window-list and the systray). Icons are cache **URLs**, never pixels.
//! - **Commands** (UI → core): [`method::DISMISS`] dismisses a notification and
//!   [`method::CLEAR`] empties the notification center.
//!
//! Access to the stream depends on a Windows privacy setting; the Snapshot therefore carries an
//! [`AccessStatus`] so that the widget degrades cleanly when it is denied.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Topic of the notifications stream (core → UI).
pub const TOPIC_NOTIFICATIONS: &str = "notifications";

/// Access status to the `UserNotificationListener` (derived from `RequestAccessAsync`). Denied =
/// the widget shows a prompt to enable "Let desktop apps access your
/// notifications", never a blunt error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessStatus {
    /// Access granted — the stream is real.
    Granted,
    /// Access denied — `items` is empty, the widget prompts to enable the setting.
    Denied,
    /// Undetermined (neither granted nor denied) — treated as "to be enabled".
    Unspecified,
}

/// An active notification, as presented to the bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotificationItem {
    /// **Instance** identity of the notification (`UserNotification.Id`) — target of `dismiss`.
    pub id: u32,
    /// **Stable** key of the source app (lowercase exe basename / AUMID), **aligned with the dock's
    /// and the systray's** → allows the per-app notification badge on the dock. Empty if
    /// unknown.
    #[serde(default)]
    pub app: String,
    /// Whether the source app can be launched (it exposes a launch AUMID). The AUMID itself
    /// **never** crosses the IPC: activation carries the notification's opaque `id`, which the core
    /// resolves against its own live list before launching.
    #[serde(default)]
    pub launchable: bool,
    /// Readable name of the source app (`AppInfo.DisplayInfo.DisplayName`).
    pub app_name: String,
    /// Title (1st line of the toast text, best-effort).
    #[serde(default)]
    pub title: String,
    /// Body (remaining text lines, best-effort).
    #[serde(default)]
    pub body: String,
    /// **URL** of the app's icon (cache served by a virtual mapping of the former web host). `None`
    /// if unavailable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Payload of the [`TOPIC_NOTIFICATIONS`] topic. Discriminated by `kind` (the JS switches on it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NotificationsEvent {
    /// Complete state of the active notifications (republished on every change, v1). `access` says
    /// whether the stream is real; denied → `items` empty + prompt on the widget side.
    Snapshot {
        access: AccessStatus,
        items: Vec<NotificationItem>,
    },
}

impl NotificationsEvent {
    /// Serializes into the `payload` of a [`ToUi::Event`](crate::ToUi::Event).
    pub fn to_payload(&self) -> Value {
        serde_json::to_value(self).expect("NotificationsEvent is always serializable")
    }

    /// Rebuilds from the received `payload` (`Err` on an unknown shape, never a panic).
    pub fn from_payload(payload: &Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(payload.clone())
    }
}

/// Command methods of the notifications (UI → core).
pub mod method {
    /// Dismiss a notification (removes it from the system center). Params:
    /// [`DismissRef`](super::DismissRef).
    pub const DISMISS: &str = "notifications.dismiss";
    /// Dismiss all active notifications. Params: empty object.
    pub const CLEAR: &str = "notifications.clear";
    /// Open the source application of a notification. Params: [`ActivateRef`](super::ActivateRef).
    pub const ACTIVATE: &str = "notifications.activate";
}

/// Params of `dismiss`: which notification (by its instance `id`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DismissRef {
    pub id: u32,
}

/// Params of `activate`: instance `id` of the notification to activate. The core resolves it
/// against its own live list to find the AUMID — no AUMID crosses the renderer IPC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivateRef {
    pub id: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ToCore, ToUi};

    #[test]
    fn snapshot_roundtrips_in_envelope() {
        let ev = NotificationsEvent::Snapshot {
            access: AccessStatus::Granted,
            items: vec![
                NotificationItem {
                    id: 28441,
                    app: "claude".into(),
                    launchable: true,
                    app_name: "Claude".into(),
                    title: "New message".into(),
                    body: "…".into(),
                    icon: Some("https://loof.icons/notif-claude.png".into()),
                },
                NotificationItem {
                    id: 28282,
                    app: "powershell".into(),
                    launchable: false,
                    app_name: "Windows PowerShell".into(),
                    title: String::new(),
                    body: String::new(),
                    icon: None,
                },
            ],
        };
        let msg = ToUi::event(TOPIC_NOTIFICATIONS, 4, ev.to_payload());
        let back: ToUi = serde_json::from_str(&serde_json::to_string(&msg).unwrap()).unwrap();
        let ToUi::Event { topic, payload, .. } = back else {
            panic!("expected Event");
        };
        assert_eq!(topic, "notifications");
        assert_eq!(NotificationsEvent::from_payload(&payload).unwrap(), ev);
    }

    #[test]
    fn access_status_serializes_snake_case() {
        let ev = NotificationsEvent::Snapshot {
            access: AccessStatus::Denied,
            items: vec![],
        };
        let s = ev.to_payload().to_string();
        assert!(
            s.contains(r#""access":"denied""#),
            "expected access denied: {s}"
        );
    }

    #[test]
    fn absent_icon_is_omitted() {
        let s = serde_json::to_string(&NotificationItem {
            id: 1,
            app: "x".into(),
            launchable: false,
            app_name: "X".into(),
            title: String::new(),
            body: String::new(),
            icon: None,
        })
        .unwrap();
        assert!(!s.contains("icon"), "icon absent when None: {s}");
    }

    #[test]
    fn dismiss_params_roundtrip() {
        let cmd = ToCore::Command {
            id: 3,
            method: method::DISMISS.into(),
            params: serde_json::to_value(DismissRef { id: 28441 }).unwrap(),
            target_surface: None,
        };
        let back: ToCore = serde_json::from_str(&serde_json::to_string(&cmd).unwrap()).unwrap();
        let ToCore::Command { method, params, .. } = back else {
            panic!("expected Command");
        };
        assert_eq!(method, "notifications.dismiss");
        let p: DismissRef = serde_json::from_value(params).unwrap();
        assert_eq!(p.id, 28441);
    }

    #[test]
    fn clear_method_is_stable() {
        assert_eq!(method::CLEAR, "notifications.clear");
    }

    #[test]
    fn activate_params_roundtrip() {
        let params = serde_json::to_value(ActivateRef { id: 28441 }).unwrap();
        let back: ActivateRef = serde_json::from_value(params).unwrap();
        assert_eq!(back.id, 28441);
        assert_eq!(method::ACTIVATE, "notifications.activate");
    }
}
