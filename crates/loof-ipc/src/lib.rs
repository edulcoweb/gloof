//! loof-ipc — types of the core ↔ UI IPC protocol.
//!
//! **Transport-agnostic**: these same types travel whether the transport is stdio + `postMessage`
//! (v1) or WebSocket (future migration). JSON serialization through serde, versioned
//! envelope. This is the durable part of the protocol; changing the transport does not touch it.
//!
//! Model: two typed directions. [`ToCore`] (UI → core) and [`ToUi`] (core → UI). Every message
//! carries a `type` tag (contract with the JS, which discriminates on it). Events by **topic** with
//! a sequence number (`seq`) to detect gaps; commands as request/response by `id`
//! (JSON-RPC-ish); `Heartbeat` emitted by the JS (its absence = frozen surface → core watchdog).

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod activity;
pub mod attention;
pub mod bar_modules;
pub mod bluetooth;
pub mod brightness;
pub mod carve;
mod connection_ticket;
pub mod datetime;
pub mod dock;
pub mod gpu;
pub mod launcher;
pub mod live_config;
pub mod maintenance;
pub mod module_detail;
pub mod net;
pub mod notifications;
pub mod object_names;
pub mod pick;
pub mod settings {
    /// RPC methods reserved for the native Settings role.
    pub mod method {
        pub const VALIDATE: &str = "settings.validate";
        pub const SAVE: &str = "settings.save";
        pub const RELOAD: &str = "settings.reload";
        /// `{}` gives `{ surface, config }`: the product's default layout (the Status bar and the
        /// Dock gloof ships with, their default Modules), and the whole configuration gloof ships,
        /// in the form of the snapshot's `config`. No effect at all: Settings puts one or the other
        /// in its draft (`System › Reset`).
        pub const LAYOUT_DEFAULT: &str = "settings.layout.default";
        /// `{}` gives the screens as the snapshot's `monitors` lists them, read now: Home follows a
        /// screen plugged in or out without a new snapshot.
        pub const MONITORS: &str = "settings.monitors";
        pub const THEME_PREVIEW: &str = "settings.theme.preview";
        pub const THEME_PREVIEW_END: &str = "settings.theme.preview.end";
        /// Live preview of Effects: a draft of assignments applied in memory to the
        /// real surfaces, specific to one Settings connection, never written to disk.
        pub const EFFECTS_PREVIEW: &str = "settings.effects.preview";
        pub const EFFECTS_PREVIEW_END: &str = "settings.effects.preview.end";
        /// Preview of a configuration draft that changes live Module options alone: the
        /// surfaces show its Modules until `.end`, a save, or the connection closes; nothing is
        /// written.
        pub const CONFIG_PREVIEW: &str = "settings.config.preview";
        pub const CONFIG_PREVIEW_END: &str = "settings.config.preview.end";
        pub const THEME_ACTIVATE: &str = "settings.theme.activate";
        /// Resets a shipped Theme to its original content, immediately.
        pub const THEME_RESTORE: &str = "settings.theme.restore";
        /// `Bring them back`: reinstalls the shipped Themes (`kind: "theme"`) or
        /// layers (`kind: "layer"`) the user removed, as gloof ships them, immediately.
        pub const THEME_BRING_BACK: &str = "settings.theme.bring_back";
        pub const THEME_LAYER_TOGGLE: &str = "settings.theme.layer.toggle";
        pub const THEME_DUPLICATE: &str = "settings.theme.duplicate";
        pub const THEME_DELETE: &str = "settings.theme.delete";
        pub const THEME_EXPORT: &str = "settings.theme.export";
        pub const THEME_IMPORT: &str = "settings.theme.import";
        pub const EFFECT_INSPECT: &str = "settings.effect.inspect";
        /// An installed Effect as a `.gloof-effect` archive: `{ effect_id }` gives
        /// `{ status: "exported", filename, archive_base64 }`, the archive `EFFECT_INSPECT` reads.
        pub const EFFECT_EXPORT: &str = "settings.effect.export";
        /// A copy of an installed Effect, applied at once and assigned nowhere:
        /// `{ effect_id, name }` gives `{ status: "duplicated", effect_id, effects }`, `effects`
        /// being the Effect library as the snapshot carries it.
        pub const EFFECT_DUPLICATE: &str = "settings.effect.duplicate";
        /// What a `.gloof-setup` archive or a Setup of the library holds, and what importing it
        /// would do: writes nothing. See [`crate::setup`].
        pub const SETUP_INSPECT: &str = "settings.setup.inspect";
        /// Keeps a Setup in the library and installs the Themes and Effects it embeds.
        pub const SETUP_IMPORT: &str = "settings.setup.import";
        /// The saved desktop as a `.gloof-setup` archive, optionally kept in the library.
        pub const SETUP_EXPORT: &str = "settings.setup.export";
        /// Removes a Setup from the library.
        pub const SETUP_DELETE: &str = "settings.setup.delete";
        /// Carve's editor is hidden by `H` with a draft pending, or is not any more:
        /// `{ hidden, color? }`, see [`crate::carve::Hidden`]. The core shows a `warn` dot on the
        /// notification-area icon while it is; the dot also goes when the connection closes.
        pub const CARVE_HIDDEN: &str = "settings.carve.hidden";
        /// A batch of gestures for the activity log: [`crate::activity::Record`]. Queued by
        /// the core, written grouped; nothing waits for it.
        pub const ACTIVITY_RECORD: &str = crate::activity::method::RECORD;
        /// The activity log, the most recent first: [`crate::activity::Entries`].
        pub const ACTIVITY_READ: &str = crate::activity::method::READ;
        pub const MODULE_IMPORT: &str = "settings.module.import";
        pub const MODULE_DELETE: &str = "settings.module.delete";
        /// Opens or closes the Scratchpad of the GPUI host, relayed as a `SCRATCHPAD_TOPIC` event
        /// to the Popup connection.
        pub const SCRATCHPAD_TOGGLE: &str = "settings.scratchpad.toggle";
        /// Appends a line to the notes of the Scratchpad: `{ text }`, one line of at most
        /// [`super::SCRATCHPAD_APPEND_MAX_BYTES`] bytes (a Theme key), gives `{ status: "sent" }`.
        /// Relayed as a `SCRATCHPAD_TOPIC` event; a closed Scratchpad ignores it, and the core
        /// cannot tell whether it is open.
        pub const SCRATCHPAD_APPEND: &str = "settings.scratchpad.append";
        /// Installed applications offered for pinning:
        /// `{ applications: [{ id, label, pinned }] }`, sorted by label. `id` is opaque and valid
        /// until the next listing; `pinned` tells whether the Dock `surface`, when given, holds it.
        pub const APPLICATIONS_LIST: &str = "settings.applications.list";
        /// Icons of listed applications: `{ ids }` (32 at most) gives `{ icons: { id: url | null } }`.
        pub const APPLICATIONS_ICONS: &str = "settings.applications.icons";
        /// Pins a listed application on a Dock: `{ surface, id, group? }` gives `{ status }`;
        /// `group` (an `id` of the pinned tree) pins it straight into that group.
        pub const APPLICATIONS_PIN: &str = "settings.applications.pin";
        /// Pins an arbitrary file or folder on a Dock: `{ surface, path, group? }` gives
        /// `{ status }`. `path` is absolute and exists, chosen by the user in the system picker;
        /// `group` (an `id` of the pinned tree) pins it straight into that group.
        pub const APPLICATIONS_PIN_PATH: &str = "settings.applications.pin_path";
        /// Pinned items of a Dock, in the order of its list: `{ surface }` gives
        /// `{ pinned: [{ id, label, icon, kind?, items? }], held: [id] }`. `items` (same shape, no
        /// `items`) lists the applications of a group; `kind` (`"folder"` or `"file"`) is absent
        /// for an application; `held` lists the `id`s of the last listing the Dock pins, groups
        /// included.
        pub const APPLICATIONS_PINNED: &str = "settings.applications.pinned";
        /// Unpins an item of a Dock: `{ surface, id }`, `id` from the pinned tree. A group goes
        /// with everything in it.
        pub const APPLICATIONS_UNPIN: &str = "settings.applications.unpin";
        /// Puts an application of the pinned tree in a group: `{ surface, id, onto }`. `onto` is
        /// a group, which the application joins, or an application, around which a new group
        /// forms; an application inside a group stands for its group.
        pub const APPLICATIONS_GROUP: &str = "settings.applications.group";
        /// Moves an application out of its group, right after it: `{ surface, id }`.
        pub const APPLICATIONS_UNGROUP: &str = "settings.applications.ungroup";
        /// Reorders pinned items: `{ surface, ids, group? }`. Without `group`, `ids` are
        /// top-level items of the pinned tree and take the ranks those held; the other keys the
        /// Dock ranks, such as running applications, keep theirs. With `group`, `ids` are the
        /// applications of that group.
        pub const APPLICATIONS_REORDER: &str = "settings.applications.reorder";
        /// Sets the label of a group: `{ surface, id, label }`; an empty label restores the
        /// default one.
        pub const APPLICATIONS_RENAME: &str = "settings.applications.rename";
    }

    /// Connection ticket of Settings, written by the core and read by each Settings application.
    pub use crate::connection_ticket::{
        BuildInfo, ConnectionTicket, Provenance, TICKET_FILE_NAME, TICKET_VERSION,
    };

    /// How the core read `gloof.toml`. Empty when the file loaded whole.
    #[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    pub struct ConfigLoad {
        /// Why the core runs on its safe defaults instead of the file, which it preserves.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub fallback: Option<String>,
        /// Values the core could not read, each with its path and reason: they take their
        /// defaults while the rest of the file applies.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub set_aside: Vec<String>,
        /// Why the core leaves the file as it is and refuses to save the configuration: a
        /// development build on the default profile keeps the installed release's schema.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub read_only: Option<String>,
    }

    impl ConfigLoad {
        pub fn is_clean(&self) -> bool {
            self.fallback.is_none() && self.set_aside.is_empty() && self.read_only.is_none()
        }
    }

    /// Event received by the Popup connection when Settings toggles the Scratchpad, appends a line to
    /// it, or closes. Its payload carries `action`: [`SCRATCHPAD_TOGGLE_ACTION`],
    /// [`SCRATCHPAD_APPEND_ACTION`] (with `text`) or [`SCRATCHPAD_CLOSE_ACTION`].
    pub const SCRATCHPAD_TOPIC: &str = "scratchpad";
    pub const SCRATCHPAD_TOGGLE_ACTION: &str = "toggle";
    /// A line for the notes of the Scratchpad, in the `text` of the payload: a Theme key copied in
    /// Settings. An open Scratchpad appends it; a closed one ignores it, and nothing opens.
    pub const SCRATCHPAD_APPEND_ACTION: &str = "append";
    /// Longest `text` of an append, in bytes: a Theme key is far shorter.
    pub const SCRATCHPAD_APPEND_MAX_BYTES: usize = 512;
    /// Settings closed, or crashed: the Scratchpad, which exists only for it, closes.
    pub const SCRATCHPAD_CLOSE_ACTION: &str = "close";
}
pub mod language;
pub mod media;
pub mod mic;
pub mod privacy;
pub mod setup;
pub mod shell;
mod surface_id;
pub mod system;
pub mod systray;
pub mod update;
pub mod weather;
pub mod windows_update;

pub use surface_id::{MAX_SURFACE_ID_LEN, SurfaceId, SurfaceIdError};

/// Protocol version. Incremented on **any** breaking change. The handshake compares it;
/// a mismatch = refusal + UI reload (core and UI are shipped together).
///
/// v3: `ToUi::Style` (`loof_style::Style`) goes from an index by CSS name
/// (`--bar-background-color`) to an index by canonical registry identifier
/// (`bar.background.color`, `loof_registry::ids::*`) — a change in the JSON shape, breaking
/// for any consumer that indexed `style.values` by name.
pub const PROTOCOL_VERSION: u32 = 3;

/// **UI → core** messages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToCore {
    /// Opening handshake: protocol version + identity of the surface ("bar", "dock"…).
    /// An old `backend` field is ignored without refusal: serde ignores unknown fields.
    Hello { protocol: u32, surface: SurfaceId },
    /// Subscription to topics — the surface only receives what it displays ([D3]).
    Subscribe { topics: Vec<String> },
    /// Unsubscription.
    Unsubscribe { topics: Vec<String> },
    /// Command: the core answers with a [`ToUi::Response`] of the same `id`.
    Command {
        id: u64,
        method: String,
        params: Value,
        /// Product surface on whose behalf the shared popup surface executes a command.
        /// Ignored for every connection other than the private popup surface.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_surface: Option<SurfaceId>,
    },
    /// Periodic beat emitted by the JS; its absence over N periods = frozen surface.
    Heartbeat { seq: u64 },
}

/// **Core → UI** messages.
// `SettingsSnapshot` carries the whole Settings bootstrap payload (config/registry/schemas) over
// the WebSocket — it is deliberately the "big" variant, sent once per handshake, not a hot-path
// value copied in a loop. Adding `registry: Value` pushed it past clippy's
// default `large_enum_variant` threshold; boxing individual fields would only defer the same lint
// to the next field this snapshot grows (it is meant to keep growing, one JSON blob per product
// area), for no runtime benefit here.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToUi {
    /// Answer to the [`ToCore::Hello`]: accepted version. Followed by the snapshot then the deltas.
    Welcome { protocol: u32 },
    /// Layout of the surface (config → UI). `surface` = generic declaration (geometry + modules
    /// per zone) that the UI builds. The core owns the config and pushes it.
    Config {
        surface: Value,
        /// true: apply at once (a live edit, or the first one at handshake); absent: the host
        /// may animate the change.
        #[serde(default, skip_serializing_if = "is_false")]
        immediate: bool,
    },
    /// Read-only Settings bootstrap. This additive message is emitted only to the private Settings
    /// role after `Welcome`: semantic configuration, opaque content revision and the registry.
    /// Mutations use separate commands added by the write path; this snapshot grants none.
    SettingsSnapshot {
        revision: String,
        config: Value,
        /// Canonical parameter registry (`loof_registry::Registry::to_json()`): roots,
        /// nodes, params (kind/bounds/values/widget/…), macros and facet order — everything the
        /// generic Settings engine needs, for both the Theme (`document = "theme"`) and the
        /// configuration (`document = "config"`) domains.
        /// This is the sole source of parameter metadata: the two
        /// legacy schemas and the separate snapshot fields that used to carry them are both
        /// retired.
        registry: Value,
        /// Editable appearance-token projection. Raw CSS and its paths never cross into the renderer.
        appearance: Value,
        /// Active monitor choices and virtual-desktop bounds, refreshed by the core for each
        /// Settings handshake.
        monitors: Value,
        /// Installed visual Effects, their semantic assignments and the opaque library revision.
        /// Package paths and CSS bodies never cross into the renderer.
        effects: Value,
        /// Installed executable Modules and their editable option schemas. Source files and package
        /// paths stay out of Settings; public surfaces receive only the sources they can execute.
        modules: Value,
        /// How the core read `gloof.toml`; absent from older cores, read as a clean load.
        #[serde(default, skip_serializing_if = "settings::ConfigLoad::is_clean")]
        config_load: settings::ConfigLoad,
    },
    /// **Typed** style resolved by the core for a shell surface (registry L3):
    /// values, provenance and diagnostics. Pushed at the handshake then on every layer change; the
    /// renderer evaluates no CSS and never reads the disk.
    Style {
        style: loof_style::Style,
        /// true: apply at once (a live edit, or the first one at handshake); absent: the host
        /// may animate the change.
        #[serde(default, skip_serializing_if = "is_false")]
        immediate: bool,
    },
    /// Event of a `topic`. `seq` grows per topic → a gap triggers a resnapshot on the UI side.
    Event {
        topic: String,
        seq: u64,
        payload: Value,
    },
    /// Answer to a [`ToCore::Command`] of the same `id`: `result` **or** `error`, never both.
    Response {
        id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<RpcError>,
    },
}

/// `skip_serializing_if` helper: a `false` hint is not emitted.
fn is_false(value: &bool) -> bool {
    !*value
}

/// Error of a command (JSON-RPC shape: code + message).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

impl ToUi {
    /// Builds a topic event.
    pub fn event(topic: impl Into<String>, seq: u64, payload: Value) -> Self {
        ToUi::Event {
            topic: topic.into(),
            seq,
            payload,
        }
    }

    /// Successful command response.
    pub fn ok(id: u64, result: Value) -> Self {
        ToUi::Response {
            id,
            result: Some(result),
            error: None,
        }
    }

    /// Failed command response.
    pub fn err(id: u64, code: i32, message: impl Into<String>) -> Self {
        ToUi::Response {
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn roundtrip_to_core(m: &ToCore) {
        let s = serde_json::to_string(m).unwrap();
        let back: ToCore = serde_json::from_str(&s).unwrap();
        assert_eq!(m, &back, "round-trip ToCore: {s}");
    }

    fn roundtrip_to_ui(m: &ToUi) {
        let s = serde_json::to_string(m).unwrap();
        let back: ToUi = serde_json::from_str(&s).unwrap();
        assert_eq!(m, &back, "round-trip ToUi: {s}");
    }

    #[test]
    fn immediate_hint_is_optional_and_not_emitted_when_false() {
        // Absent reads as false, true roundtrips, false is not serialized.
        let config: ToUi = serde_json::from_str(r#"{"type":"config","surface":{}}"#).unwrap();
        assert_eq!(
            config,
            ToUi::Config {
                surface: json!({}),
                immediate: false
            }
        );
        let default_style = serde_json::to_string(&loof_style::Style::default()).unwrap();
        let style: ToUi =
            serde_json::from_str(&format!(r#"{{"type":"style","style":{default_style}}}"#))
                .unwrap();
        assert!(matches!(
            style,
            ToUi::Style {
                immediate: false,
                ..
            }
        ));

        for immediate in [false, true] {
            let style = ToUi::Style {
                style: loof_style::Style::default(),
                immediate,
            };
            roundtrip_to_ui(&style);
            let text = serde_json::to_string(&style).unwrap();
            assert_eq!(text.contains("\"immediate\":true"), immediate, "{text}");
            assert!(!text.contains("\"immediate\":false"), "{text}");
            let config = ToUi::Config {
                surface: json!({}),
                immediate,
            };
            roundtrip_to_ui(&config);
            let text = serde_json::to_string(&config).unwrap();
            assert_eq!(text.contains("\"immediate\":true"), immediate, "{text}");
            assert!(!text.contains("\"immediate\":false"), "{text}");
        }
    }

    #[test]
    fn hello_ignores_a_legacy_backend_field() {
        for text in [
            r#"{"type":"hello","protocol":2,"surface":"bar"}"#,
            r#"{"type":"hello","protocol":2,"surface":"bar","backend":"legacy"}"#,
            r#"{"type":"hello","protocol":2,"surface":"bar","backend":"gpui"}"#,
        ] {
            let hello: ToCore = serde_json::from_str(text).unwrap();
            assert_eq!(
                hello,
                ToCore::Hello {
                    protocol: 2,
                    surface: SurfaceId::new_public("bar").unwrap(),
                }
            );
        }
    }

    #[test]
    fn to_core_variants_roundtrip() {
        roundtrip_to_core(&ToCore::Hello {
            protocol: PROTOCOL_VERSION,
            surface: SurfaceId::new_public("bar").unwrap(),
        });
        roundtrip_to_core(&ToCore::Subscribe {
            topics: vec!["clock".into(), "cpu".into()],
        });
        roundtrip_to_core(&ToCore::Unsubscribe {
            topics: vec!["cpu".into()],
        });
        roundtrip_to_core(&ToCore::Command {
            id: 7,
            method: "window.focus".into(),
            params: json!({ "id": 42 }),
            target_surface: None,
        });
        roundtrip_to_core(&ToCore::Command {
            id: 8,
            method: "dock.pin".into(),
            params: json!({ "app_key": "terminal", "pinned": true }),
            target_surface: Some(SurfaceId::new_public("dock-left").unwrap()),
        });
        roundtrip_to_core(&ToCore::Heartbeat { seq: 99 });
    }

    #[test]
    fn to_ui_variants_roundtrip() {
        roundtrip_to_ui(&ToUi::Welcome {
            protocol: PROTOCOL_VERSION,
        });
        roundtrip_to_ui(&ToUi::Config {
            surface: json!({ "end": ["cpu", "ram"] }),
            immediate: false,
        });
        roundtrip_to_ui(&ToUi::Config {
            surface: json!({ "end": ["cpu"] }),
            immediate: true,
        });
        roundtrip_to_ui(&ToUi::SettingsSnapshot {
            revision: "sha256:abc".into(),
            config: json!({ "version": 2, "surface": [] }),
            registry: json!({ "params": [], "nodes": [], "roots": [], "macros": [], "facets": [] }),
            appearance: json!({
                "available": true,
                "revision": "sha256:def",
                "values": { "palette.primary.500": "#b853ca" }
            }),
            monitors: json!([
                { "target": "primary", "label": "Primary display" },
                {
                    "target": "edid:LEN:68C7:SERIAL",
                    "device": r"\\.\DISPLAY2",
                    "primary": true,
                    "bounds": { "x": -2560, "y": 0, "width": 2560, "height": 1440 }
                }
            ]),
            effects: json!({
                "available": true,
                "revision": "sha256:effects",
                "effects": [],
                "assignments": [],
                "surfaces": []
            }),
            modules: json!({
                "available": true,
                "revision": "sha256:modules",
                "modules": []
            }),
            config_load: settings::ConfigLoad {
                fallback: None,
                set_aside: vec!["surface[0].monitor: invalid type".to_owned()],
                read_only: Some("gloof.toml is at schema v11".to_owned()),
            },
        });
        roundtrip_to_ui(&ToUi::event("cpu", 3, json!({ "pct": 12 })));
        roundtrip_to_ui(&ToUi::ok(1, json!("done")));
        roundtrip_to_ui(&ToUi::err(2, -32601, "method not found"));
    }

    #[test]
    fn tag_shape_is_stable_for_js() {
        // The JS discriminates on `type`: this shape contract must not break silently.
        assert_eq!(
            serde_json::to_string(&ToUi::Welcome {
                protocol: PROTOCOL_VERSION,
            })
            .unwrap(),
            r#"{"type":"welcome","protocol":3}"#
        );
        assert_eq!(
            serde_json::to_string(&ToCore::Heartbeat { seq: 5 }).unwrap(),
            r#"{"type":"heartbeat","seq":5}"#
        );
    }

    #[test]
    fn response_omits_absent_side() {
        // result present → error absent from the JSON (and conversely).
        assert_eq!(
            serde_json::to_string(&ToUi::ok(1, json!("ok"))).unwrap(),
            r#"{"type":"response","id":1,"result":"ok"}"#
        );
        assert_eq!(
            serde_json::to_string(&ToUi::err(2, 1, "boom")).unwrap(),
            r#"{"type":"response","id":2,"error":{"code":1,"message":"boom"}}"#
        );
    }

    #[test]
    fn unknown_type_is_rejected_cleanly() {
        // A message of unknown type → Err, never a panic (parsing robustness).
        let r: Result<ToCore, _> = serde_json::from_str(r#"{"type":"bogus"}"#);
        assert!(r.is_err());
    }
}
