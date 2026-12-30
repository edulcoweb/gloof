//! IPC contract of the dock.
//!
//! Types transported in the generic [`crate`] envelopes. The original dock contract was additive;
//! protocol v2 replaces raw native window/jump-list targets with opaque server-owned IDs.
//!
//! - **Window-list stream** (core → UI): payload of a [`ToUi::Event`](crate::ToUi::Event) on the
//!   [`TOPIC_WINDOWS`] topic — a [`WindowsEvent::Snapshot`] on subscription (and after a `seq`
//!   gap), then deltas. It is exactly the event-driven tracking stream.
//! - **Commands** (UI → core): [`ToCore::Command`](crate::ToCore::Command) `method`/`params` →
//!   [`ToUi::Response`](crate::ToUi::Response) `result`, with the methods of [`method`].
//!
//! **No pixel travels**: icons are **URLs** of the cache served by
//! `SetVirtualHostNameToFolderMapping`; previews are DWM thumbnail placement **rectangles** — the
//! thumbnail is composed by DWM in the dock's HWND, never through the IPC.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Topic of the window-list stream (core → UI). A dock surface subscribes to it through
/// [`ToCore::Subscribe`](crate::ToCore::Subscribe).
pub const TOPIC_WINDOWS: &str = "windows";

/// Core-generated opaque window identifier. It never encodes a HWND or PID and stays in the JS-safe
/// integer range. The core binds it to native identity and authorized surface snapshots.
pub type WindowId = i64;

/// A window as presented to the dock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DockWindow {
    pub id: WindowId,
    /// Grouping key (AUMID or exe path). Two windows with the same `app_key` are grouped under
    /// a single dock icon.
    pub app_key: String,
    pub title: String,
    /// **URL** of the icon (disk cache served by a virtual mapping of the former web host), never
    /// pixels. `None` while the icon is not extracted yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub minimized: bool,
    /// Whether the native window is currently maximized. Additive for older snapshots.
    #[serde(default)]
    pub maximized: bool,
    pub focused: bool,
    /// Whether this window belongs to the owning surface's monitor. Present on Status bar
    /// snapshots so independent `applications` occurrences can choose local or global scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_monitor: Option<bool>,
}

/// How the icon of one application is drawn against the ground it sits on. Chosen
/// per application from the context menu, stored by the core and valid on every surface; the host
/// draws it, the core never touches a pixel.
///
/// A value this version does not know reads [`IconContrast::Auto`]: a later version never blocks an
/// earlier one.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum IconContrast {
    /// The icon is always redrawn for its ground, even with the switch off.
    Inverted,
    /// The icon is never redrawn, even with the switch on.
    Original,
    /// The shell decides, as the `adaptive-icon-contrast` switch says. Never stored. Last, as
    /// serde wants the variant that catches every other word.
    #[default]
    #[serde(other)]
    Auto,
}

impl IconContrast {
    /// Is this the default, which the core never stores?
    pub fn is_auto(self) -> bool {
        self == Self::Auto
    }
}

/// A **pinned** app, as the dock renders it when it is not running (faded icon) and as it merges
/// with its window when it is running (same `app_key`).
///
/// It travels in the [`WindowsEvent::Snapshot`] rather than in a dedicated topic: pinned apps
/// change exactly when the snapshot is republished (pinning, unpinning), and they share the `order`
/// limit — **carried by the primary dock surface**, until the per-dock rework of the
/// window publisher.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinnedEntry {
    /// Grouping key — the same as the windows', hence the merge.
    pub app_key: String,
    pub label: String,
    /// **URL** of the icon (same cache as the windows'), never pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Items of a group, in their order; empty for an application. A group is listed
    /// under its own `app_key`, and its applications are listed nowhere else: a window of one of
    /// them shows inside the group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<PinnedEntry>,
    /// What the item is when it is not an application: [`KIND_FOLDER`] for a directory, [`KIND_FILE`]
    /// for a document. Absent for an application (executable, shortcut, packaged application) and
    /// for a group. Only a hint for drawing and opening: no path comes with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// Why the core says an application is starting ([`Starting::source`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartSource {
    /// The core launched it for the Launcher (`launcher.activate`), before its process exists.
    Launcher,
    /// A top-level window of a process that has just begun became visible, and the core lists none
    /// of the application's windows yet: its first window is on its way to the list.
    FirstWindow,
}

/// An application the core knows is starting, so that its icon can answer before its window is
/// listed (Dock app response). The core says it once, whatever started the application: a
/// surface plays it when it sees a `seq` it has not played. It ends by itself for the surface: the
/// window shows up in `windows`, or the Effect's timeout runs out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Starting {
    /// The `app_key` of the item that starts, as a pin or a window of it carries it. The core
    /// resolves it to the pinned item when there is one (by AUMID or by executable); for an
    /// application that is not pinned it is the key its windows will most likely carry.
    pub app_key: String,
    pub source: StartSource,
    /// Counter of the core's starts, increasing for as long as the core runs. Never reused.
    pub seq: u64,
}

/// [`PinnedEntry::kind`] of a pinned directory.
pub const KIND_FOLDER: &str = "folder";
/// [`PinnedEntry::kind`] of a pinned document.
pub const KIND_FILE: &str = "file";

/// Payload of the [`TOPIC_WINDOWS`] topic. Discriminated by `kind` (the JS switches on it, as on
/// the envelope's `type`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WindowsEvent {
    /// Complete state of the surface's windows (subscription / resnapshot after a `seq` gap).
    /// Carries the persisted **display order** (drag-reorder): app keys in the wanted order,
    /// applied **client-side** by the dock (which merges pinned apps + windows). Empty = default
    /// order. Absent from the deltas — the order only changes on `reorder`, which republishes a
    /// full snapshot.
    Snapshot {
        windows: Vec<DockWindow>,
        #[serde(default)]
        order: Vec<String>,
        /// Current pinned apps. **Additive**: a snapshot from before hot pinning still reads (empty
        /// list). Republished on every `dock.pin`, which makes pinning visible **without
        /// restarting** — previously they only arrived at the handshake.
        #[serde(default)]
        pinned: Vec<PinnedEntry>,
        /// Applications that are starting, oldest first, for as long as the core keeps them (about
        /// a quarter of a minute, or until their first window is listed). **Additive**: absent
        /// from a snapshot that carries none. Serves the sole animation of an icon.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        starting: Vec<Starting>,
        /// The contrast chosen for an icon, by `app_key`; `Auto` is never listed.
        /// **Additive**: omitted when empty, empty when absent.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        icon_contrast: std::collections::BTreeMap<String, IconContrast>,
    },
    /// An eligible window appeared.
    Added { window: DockWindow },
    /// A window disappeared.
    Removed { id: WindowId },
    /// The focus changed (`None` = no tracked window in the foreground any more).
    Focused { id: Option<WindowId> },
    /// The title changed.
    TitleChanged { id: WindowId, title: String },
    /// The minimized state changed.
    Minimized { id: WindowId, minimized: bool },
}

impl WindowsEvent {
    /// Serializes into the `payload` of a [`ToUi::Event`](crate::ToUi::Event).
    pub fn to_payload(&self) -> Value {
        serde_json::to_value(self).expect("WindowsEvent is always serializable")
    }

    /// Rebuilds from the received `payload` (returns `Err` on an unknown shape, never a panic).
    pub fn from_payload(payload: &Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(payload.clone())
    }
}

/// Command methods of the dock (UI → core), for
/// [`ToCore::Command::method`](crate::ToCore::Command).
pub mod method {
    /// Bring a window to the foreground. Params: [`WindowRef`](super::WindowRef).
    pub const FOCUS: &str = "window.focus";
    /// Minimize. Params: [`WindowRef`](super::WindowRef).
    pub const MINIMIZE: &str = "window.minimize";
    /// Restore. Params: [`WindowRef`](super::WindowRef).
    pub const RESTORE: &str = "window.restore";
    /// Maximize a normal window, or restore an already maximized window.
    /// Params: [`WindowRef`](super::WindowRef).
    pub const MAXIMIZE: &str = "window.maximize";
    /// Close cleanly (`WM_CLOSE`, never a process kill). Params: [`WindowRef`](super::WindowRef).
    pub const CLOSE: &str = "window.close";
    /// Launch a pinned app by its app key. Params: [`LaunchRef`](super::LaunchRef).
    pub const LAUNCH: &str = "app.launch";
    /// Show/position the preview thumbnail. Params: [`PreviewRect`](super::PreviewRect).
    pub const PREVIEW_SHOW: &str = "preview.show";
    /// Move/resize the thumbnail. Params: [`PreviewRect`](super::PreviewRect).
    pub const PREVIEW_MOVE: &str = "preview.move";
    /// Hide the thumbnail. Params: [`WindowRef`](super::WindowRef).
    pub const PREVIEW_HIDE: &str = "preview.hide";
    /// Persist the dock's display order (drag-reorder). Params: [`ReorderRef`](super::ReorderRef).
    pub const REORDER: &str = "dock.reorder";
    /// Where the surface shows the icons of its applications' windows, so that every minimize and
    /// restore of those windows flies into or out of one. Params:
    /// [`IconsRef`](super::IconsRef).
    pub const ICONS: &str = "dock.icons";
    /// Pin / unpin an app (dock context menu). Params: [`PinRef`](super::PinRef).
    pub const PIN: &str = "dock.pin";
    /// Group an application with another entry of the list: into the group `onto`, or
    /// into a new group formed around the application `onto`. Params: [`GroupRef`](super::GroupRef).
    pub const GROUP: &str = "dock.group";
    /// Move an application out of its group, right after it, or next to the entry `before` or
    /// `after` names (a drop from the Flyout onto the Dock). Params:
    /// [`UngroupRef`](super::UngroupRef).
    pub const UNGROUP: &str = "dock.ungroup";
    /// Rename a group. Params: [`RenameRef`](super::RenameRef). A blank label restores
    /// the default one.
    pub const RENAME: &str = "dock.rename";
    /// Choose the contrast of one application's icon, for every surface. Params:
    /// [`IconContrastRef`](super::IconContrastRef). `auto` removes the choice.
    pub const ICON_CONTRAST: &str = "dock.icon_contrast";
    /// Read an app's jump list **tasks** for the context menu. Params:
    /// [`LaunchRef`](super::LaunchRef) (by `app_key`). Response:
    /// `{ tasks: [`[`JumpTask`](super::JumpTask)`] }`. The core launches an **isolated helper**
    /// that reads the jump list — never the core itself.
    pub const JUMPLIST: &str = "dock.jumplist";
    /// Execute a selected task through an opaque, one-shot [`JumpExecRef`](super::JumpExecRef).
    pub const JUMPLIST_EXEC: &str = "dock.jumplist.exec";
    /// Pin an arbitrary file or folder. The path comes from the user's own
    /// gesture (a drop on the Dock). Params: [`PinPathRef`](super::PinPathRef); answer `"ok"`.
    pub const PIN_PATH: &str = "dock.pin_path";
    /// List the content of a pinned folder, read on demand. Params:
    /// [`FolderRef`](super::FolderRef); answer: [`FolderListing`](super::FolderListing).
    pub const FOLDER: &str = "dock.folder";
    /// Open an entry of a listing, or the folder itself, through an opaque one-shot
    /// [`FolderOpenRef`](super::FolderOpenRef). Answer `"ok"`.
    pub const FOLDER_OPEN: &str = "dock.folder.open";
    /// The icons of entries of a listing that came without one, named by their
    /// tokens. Params: [`FolderIconsRef`](super::FolderIconsRef); answer:
    /// [`FolderIcons`](super::FolderIcons).
    pub const FOLDER_ICONS: &str = "dock.folder.icons";
}

/// `dock.pin_path`, also reachable here.
pub use method::PIN_PATH;

/// Params of `dock.pin_path`: the absolute path of an existing file or folder, and where it goes.
/// Without `onto` it is appended to the pinned items; `onto` is a group key (`group:<id>`), which it
/// joins, or an application key, around which a group forms (same semantics as `dock.group`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinPathRef {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onto: Option<String>,
}

/// Params of `dock.folder`: the `app_key` of a pinned folder of the calling Dock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderRef {
    pub app_key: String,
}

/// One entry of a pinned folder. No path: the host opens the entry through its one-shot
/// `action_id`, and draws its icon, or a folder or file glyph while it has none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderEntry {
    pub label: String,
    /// `true` for a sub-folder, `false` for a file.
    pub folder: bool,
    pub action_id: String,
    /// URL of the shell icon of the entry (the icon of its type, or its own for a shortcut or an
    /// executable), when the core already has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Answer of `dock.folder`: the sub-folders, then the files, by name (case-insensitive), hidden and
/// system entries left out, bounded. Every token is valid for 30 seconds, bound to the asking Dock,
/// and consumed by its first use; asking again for the same folder invalidates the earlier ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderListing {
    pub entries: Vec<FolderEntry>,
    /// More entries exist than `entries` holds.
    pub truncated: bool,
    /// Token that opens the folder itself in the Explorer.
    pub open_action_id: String,
    /// The core is extracting icons the entries came without: `dock.folder.icons` brings them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub icons_pending: bool,
}

/// Params of `dock.folder.icons`: the tokens of the entries still without an icon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderIconsRef {
    pub action_ids: Vec<String>,
}

/// Answer of `dock.folder.icons`. The core waits a moment for the icons it is extracting, never
/// long: the connection of the Dock is held meanwhile.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderIcons {
    /// Icon URL by token, for the entries that have one now.
    pub icons: std::collections::BTreeMap<String, String>,
    /// Some of the asked entries are still being extracted: asking again brings them.
    pub pending: bool,
}

/// Params of `dock.folder.open`: execute an opaque one-shot action owned by the core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderOpenRef {
    pub action_id: String,
}

/// Params of a command targeting a window (focus / minimize / restore / close / preview.hide).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowRef {
    pub id: WindowId,
    /// The icon the command was given from, when it came from a click on an icon of the
    /// Applications module: a minimize flies the window into it, a focus of a minimized window
    /// out of it. Absent: the native animation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<IconRect>,
}

/// The icons a surface shows for windows, replacing what it told before.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IconsRef {
    pub icons: Vec<WindowIcons>,
}

/// One icon of a surface and the windows it stands for (an application's, a group's).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowIcons {
    pub windows: Vec<WindowId>,
    pub icon: IconRect,
}

/// An icon on the screen, in **physical pixels** of the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Launch params of a pinned app (by its app key).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaunchRef {
    pub app_key: String,
}

/// Params of `dock.reorder`: the new sequence of **app keys** (`DockWindow::app_key` / pinned
/// apps) in the wanted display order. Full list on every send (like the systray); the core
/// persists it (`dock-order.json`) and carries it over into every snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReorderRef {
    pub order: Vec<String>,
    /// Reorder the items of this group instead of the list itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// Params of `dock.ungroup`: the application to move out of its group, and where it lands. Without
/// `before` nor `after` it lands right after the group it leaves; with one, right before or after
/// the entry of the list that key names (a pinned application, a group, a file or a folder). A key
/// the core cannot place by keeps the default. Both at once are refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UngroupRef {
    pub app_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Params of `dock.group`: the application to move, and the entry it joins, a group or an
/// application (pinned or running: both get pinned, a group being a pinned item).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupRef {
    pub app_key: String,
    pub onto: String,
}

/// Params of `dock.rename`: the key of the group (`group:<id>`) and its new label. A label that is
/// blank once trimmed goes back to the default one; the core bounds its length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenameRef {
    pub app_key: String,
    pub label: String,
}

/// Params of `dock.icon_contrast`: the application, by its `app_key`, and how its icon is drawn.
/// The core refuses `<unknown>`, a group key and a key it knows neither from a window nor from a
/// pin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IconContrastRef {
    pub app_key: String,
    pub contrast: IconContrast,
}

/// Params of `dock.pin`: pin (`pinned: true`) or unpin an app, by its **grouping key**.
/// Pinning requires the app to be **known to the dock** (an open window, or already pinned) — that
/// is where its exact identity (AUMID or exe path) comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinRef {
    pub app_key: String,
    pub pinned: bool,
}

/// Raw task emitted by the isolated helper. This type never crosses the renderer boundary.
///
/// A **separator** (`separator: true`) is a shell link with neither title nor target: the menu
/// renders it as a line, with no action.
///
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RawJumpTask {
    /// Displayed label ("Online", "New window") — comes from `PKEY_Title`, not from the
    /// link's description. Absent for a separator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Target executable of the task. Absent for a separator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Arguments passed to the target (`steam://…`, `-exitsteam`). Empty if none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
    /// Icon of the task (icon file path), if the shell link carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// `true` = visual separator (neither label nor action).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub separator: bool,
}

/// Renderer-facing jump-list entry. Executable paths and arguments remain in the core.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct JumpTask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Ephemeral, one-shot action token. Absent for separators.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub separator: bool,
}

/// Params for `dock.jumplist.exec`: execute an opaque one-shot action owned by the core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JumpExecRef {
    pub action_id: String,
}

/// Destination rectangle of a DWM thumbnail, in **physical pixels** (per-monitor DPI v2). Origin =
/// top-left corner of the dock surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Params of `preview.show` / `preview.move`: which window, in which rectangle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewRect {
    pub id: WindowId,
    pub rect: Rect,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ToCore, ToUi};
    use serde_json::json;

    fn windows_event_roundtrip(e: &WindowsEvent) {
        let payload = e.to_payload();
        let back = WindowsEvent::from_payload(&payload).unwrap();
        assert_eq!(e, &back, "round-trip WindowsEvent: {payload}");
    }

    #[test]
    fn windows_event_variants_roundtrip() {
        let w = DockWindow {
            id: 0x1234,
            app_key: "c:\\...\\zed.exe".into(),
            title: "loof — gloof.toml".into(),
            icon: Some("https://loof.icons/zed.png".into()),
            minimized: false,
            maximized: true,
            focused: true,
            on_monitor: Some(true),
        };
        windows_event_roundtrip(&WindowsEvent::Snapshot {
            windows: vec![w.clone()],
            order: vec!["c:\\...\\zed.exe".into()],
            pinned: vec![PinnedEntry {
                app_key: "c:\\...\\zed.exe".into(),
                label: "Zed".into(),
                icon: Some("https://loof.icons/zed.png".into()),
                items: Vec::new(),
                kind: None,
            }],
            starting: vec![
                Starting {
                    app_key: "zed".into(),
                    source: StartSource::Launcher,
                    seq: 3,
                },
                Starting {
                    app_key: "other".into(),
                    source: StartSource::FirstWindow,
                    seq: 4,
                },
            ],
            icon_contrast: [(r"c:\...\zed.exe".to_owned(), IconContrast::Inverted)].into(),
        });
        windows_event_roundtrip(&WindowsEvent::Added { window: w });
        windows_event_roundtrip(&WindowsEvent::Removed { id: 42 });
        windows_event_roundtrip(&WindowsEvent::Focused { id: Some(7) });
        windows_event_roundtrip(&WindowsEvent::Focused { id: None });
        windows_event_roundtrip(&WindowsEvent::TitleChanged {
            id: 7,
            title: "new".into(),
        });
        windows_event_roundtrip(&WindowsEvent::Minimized {
            id: 7,
            minimized: true,
        });
    }

    #[test]
    fn windows_event_kind_shape_is_stable_for_js() {
        // The JS discriminates on `kind`: frozen shape.
        assert_eq!(
            serde_json::to_string(&WindowsEvent::Removed { id: 3 }).unwrap(),
            r#"{"kind":"removed","id":3}"#
        );
        assert_eq!(
            serde_json::to_string(&WindowsEvent::Focused { id: None }).unwrap(),
            r#"{"kind":"focused","id":null}"#
        );
    }

    #[test]
    fn dock_window_omits_absent_icon() {
        let w = DockWindow {
            id: 1,
            app_key: "a".into(),
            title: "t".into(),
            icon: None,
            minimized: false,
            maximized: false,
            focused: false,
            on_monitor: None,
        };
        let s = serde_json::to_string(&w).unwrap();
        assert!(!s.contains("icon"), "icon absent when None: {s}");
    }

    #[test]
    fn windows_event_rides_in_generic_envelope() {
        // The window-list stream travels as a ToUi::Event of the `windows` topic.
        let ev = WindowsEvent::Minimized {
            id: 9,
            minimized: true,
        };
        let msg = ToUi::event(TOPIC_WINDOWS, 12, ev.to_payload());
        let s = serde_json::to_string(&msg).unwrap();
        let back: ToUi = serde_json::from_str(&s).unwrap();
        match back {
            ToUi::Event {
                topic,
                seq,
                payload,
            } => {
                assert_eq!(topic, "windows");
                assert_eq!(seq, 12);
                assert_eq!(WindowsEvent::from_payload(&payload).unwrap(), ev);
            }
            other => panic!("expected Event, got {other:?}"),
        }
    }

    #[test]
    fn command_params_roundtrip() {
        // Command params travel in ToCore::Command.params.
        let cmd = ToCore::Command {
            id: 5,
            method: method::PREVIEW_SHOW.into(),
            params: serde_json::to_value(PreviewRect {
                id: 9,
                rect: Rect {
                    x: 10,
                    y: 20,
                    w: 160,
                    h: 90,
                },
            })
            .unwrap(),
            target_surface: None,
        };
        let s = serde_json::to_string(&cmd).unwrap();
        let back: ToCore = serde_json::from_str(&s).unwrap();
        let ToCore::Command { method, params, .. } = back else {
            panic!("expected Command");
        };
        assert_eq!(method, "preview.show");
        let pr: PreviewRect = serde_json::from_value(params).unwrap();
        assert_eq!(pr.rect.w, 160);

        // A simple command targeting a window.
        let focus = serde_json::to_value(WindowRef { id: 3, icon: None }).unwrap();
        assert_eq!(focus, json!({ "id": 3 }));
        // From an icon of the Applications module: the icon travels along, and a command
        // without it still reads.
        let icon = IconRect {
            left: 10,
            top: 20,
            right: 58,
            bottom: 68,
        };
        let from_icon =
            json!({ "id": 3, "icon": { "left": 10, "top": 20, "right": 58, "bottom": 68 } });
        let read: WindowRef = serde_json::from_value(from_icon.clone()).unwrap();
        assert_eq!(read.icon, Some(icon));
        assert_eq!(serde_json::to_value(&read).unwrap(), from_icon);
        let plain: WindowRef = serde_json::from_value(json!({ "id": 3 })).unwrap();
        assert_eq!(plain.icon, None);
        let launch = serde_json::to_value(LaunchRef {
            app_key: "app".into(),
        })
        .unwrap();
        assert_eq!(launch, json!({ "app_key": "app" }));

        // Reorder: ordered list of app keys.
        let reorder = serde_json::to_value(ReorderRef {
            order: vec!["a".into(), "b".into()],
            group: None,
        })
        .unwrap();
        assert_eq!(reorder, json!({ "order": ["a", "b"] }));

        // Pin: pin / unpin by app key.
        let pin = serde_json::to_value(PinRef {
            app_key: "app".into(),
            pinned: true,
        })
        .unwrap();
        assert_eq!(pin, json!({ "app_key": "app", "pinned": true }));
    }

    /// `pinned` is **additive**: a snapshot emitted by a core of an older version still reads, and the
    /// dock simply renders it with no pinned app. That is what spares bumping `PROTOCOL_VERSION`.
    #[test]
    fn snapshot_without_pinned_still_parses() {
        let payload = json!({ "kind": "snapshot", "windows": [], "order": [] });
        let ev = WindowsEvent::from_payload(&payload).unwrap();
        assert_eq!(
            ev,
            WindowsEvent::Snapshot {
                windows: vec![],
                order: vec![],
                pinned: vec![],
                starting: vec![],
                icon_contrast: Default::default(),
            }
        );
    }

    /// `starting` is **additive** like `pinned`: a core that announces no start does not write the
    /// field, a snapshot without it reads with no start, and the shape of the starts is frozen
    /// for the surfaces (sources in snake_case, `seq` an integer).
    #[test]
    fn starting_is_additive_and_its_shape_is_stable() {
        let quiet = WindowsEvent::Snapshot {
            windows: vec![],
            order: vec![],
            pinned: vec![],
            starting: vec![],
            icon_contrast: Default::default(),
        };
        assert!(
            !quiet.to_payload().to_string().contains("starting"),
            "absent when nothing starts"
        );
        assert!(
            !quiet.to_payload().to_string().contains("icon_contrast"),
            "absent when no icon has a choice"
        );
        let payload = json!({
            "kind": "snapshot",
            "windows": [],
            "starting": [
                { "app_key": "a", "source": "launcher", "seq": 1 },
                { "app_key": "b", "source": "first_window", "seq": 2 }
            ]
        });
        let WindowsEvent::Snapshot { starting, .. } = WindowsEvent::from_payload(&payload).unwrap()
        else {
            panic!("a snapshot");
        };
        assert_eq!(
            starting,
            [
                Starting {
                    app_key: "a".into(),
                    source: StartSource::Launcher,
                    seq: 1
                },
                Starting {
                    app_key: "b".into(),
                    source: StartSource::FirstWindow,
                    seq: 2
                }
            ]
        );
        assert!(
            WindowsEvent::from_payload(&json!({
                "kind": "snapshot", "windows": [],
                "starting": [{ "app_key": "a", "source": "elsewhere", "seq": 1 }]
            }))
            .is_err(),
            "an unknown source is rejected, never guessed"
        );
    }

    #[test]
    fn dock_window_without_maximized_still_parses() {
        let window: DockWindow = serde_json::from_value(json!({
            "id": 1,
            "app_key": "app",
            "title": "Title",
            "minimized": false,
            "focused": true
        }))
        .unwrap();
        assert!(!window.maximized);
    }

    /// Renderer-facing tasks expose only an opaque action token.
    #[test]
    fn jump_task_omits_defaults_and_roundtrips() {
        // A real task.
        let task = JumpTask {
            label: Some("Online".into()),
            action_id: Some("opaque-token".into()),
            icon: Some("F:\\Steam\\public\\check.ico".into()),
            separator: false,
        };
        let s = serde_json::to_string(&task).unwrap();
        assert!(
            !s.contains("separator"),
            "separator omitted when false: {s}"
        );
        assert_eq!(
            serde_json::from_str::<JumpTask>(&s).unwrap(),
            task,
            "round-trip"
        );

        // A separator carries no token.
        let sep = JumpTask {
            separator: true,
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&sep).unwrap(),
            r#"{"separator":true}"#,
            "a separator carries only its flag"
        );

        assert!(!s.contains("path"));
        assert!(!s.contains("args"));
    }

    /// A pinned app without an icon (failed extraction) must not emit `icon: null`: the field
    /// disappears, as for `DockWindow`.
    #[test]
    fn pinned_entry_omits_missing_icon() {
        let e = serde_json::to_value(PinnedEntry {
            app_key: "app".into(),
            label: "App".into(),
            icon: None,
            items: Vec::new(),
            kind: None,
        })
        .unwrap();
        assert_eq!(e, json!({ "app_key": "app", "label": "App" }));
    }

    /// A group carries its applications; an entry from before groups still reads.
    #[test]
    fn a_group_entry_carries_its_items_and_an_older_entry_has_none() {
        let group = PinnedEntry {
            app_key: "group:1".into(),
            label: "Work".into(),
            icon: None,
            items: vec![PinnedEntry {
                app_key: "app".into(),
                label: "App".into(),
                icon: None,
                items: Vec::new(),
                kind: None,
            }],
            kind: None,
        };
        let wire = serde_json::to_value(&group).unwrap();
        assert_eq!(
            wire,
            json!({ "app_key": "group:1", "label": "Work",
                    "items": [{ "app_key": "app", "label": "App" }] })
        );
        assert_eq!(serde_json::from_value::<PinnedEntry>(wire).unwrap(), group);
        let older: PinnedEntry =
            serde_json::from_value(json!({ "app_key": "app", "label": "App" })).unwrap();
        assert!(older.items.is_empty());
        let reorder: ReorderRef = serde_json::from_value(json!({ "order": ["a"] })).unwrap();
        assert_eq!(reorder.group, None);
        let grouping: GroupRef =
            serde_json::from_value(json!({ "app_key": "a", "onto": "group:1" })).unwrap();
        assert_eq!(grouping.onto, "group:1");
        // `dock.ungroup` without a place is the older `{ app_key }`.
        let leaving: UngroupRef = serde_json::from_value(json!({ "app_key": "a" })).unwrap();
        assert_eq!((leaving.before, leaving.after), (None, None));
    }

    #[test]
    fn leaving_a_group_names_the_neighbour_only_when_there_is_one() {
        assert_eq!(method::UNGROUP, "dock.ungroup");
        let plain = UngroupRef {
            app_key: "a".into(),
            before: None,
            after: None,
        };
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            json!({ "app_key": "a" })
        );
        let placed = UngroupRef {
            before: Some("b".into()),
            ..plain
        };
        let wire = serde_json::to_value(&placed).unwrap();
        assert_eq!(wire, json!({ "app_key": "a", "before": "b" }));
        assert_eq!(serde_json::from_value::<UngroupRef>(wire).unwrap(), placed);
    }

    #[test]
    fn renaming_a_group_names_its_key_and_the_new_label() {
        assert_eq!(method::RENAME, "dock.rename");
        let rename = RenameRef {
            app_key: "group:1".into(),
            label: "Work".into(),
        };
        let wire = serde_json::to_value(&rename).unwrap();
        assert_eq!(wire, json!({ "app_key": "group:1", "label": "Work" }));
        assert_eq!(serde_json::from_value::<RenameRef>(wire).unwrap(), rename);
        // Both fields are needed: a blank label is sent as an empty string, not omitted.
        assert!(serde_json::from_value::<RenameRef>(json!({ "app_key": "group:1" })).is_err());
    }

    /// The kind of a pinned folder or document is additive: absent for an application, and an
    /// entry from before still reads.
    #[test]
    fn a_pinned_folder_or_file_carries_its_kind_and_an_application_none() {
        let folder = PinnedEntry {
            app_key: "c:\\users\\me\\projects".into(),
            label: "Projects".into(),
            icon: None,
            items: Vec::new(),
            kind: Some(KIND_FOLDER.into()),
        };
        let wire = serde_json::to_value(&folder).unwrap();
        assert_eq!(
            wire,
            json!({ "app_key": "c:\\users\\me\\projects", "label": "Projects", "kind": "folder" })
        );
        assert_eq!(serde_json::from_value::<PinnedEntry>(wire).unwrap(), folder);
        let file: PinnedEntry = serde_json::from_value(
            json!({ "app_key": "k", "label": "Notes.txt", "kind": KIND_FILE }),
        )
        .unwrap();
        assert_eq!(file.kind.as_deref(), Some("file"));
        let application: PinnedEntry =
            serde_json::from_value(json!({ "app_key": "k", "label": "App" })).unwrap();
        assert_eq!(application.kind, None);
        // An application never serializes a kind.
        assert!(
            !serde_json::to_string(&application)
                .unwrap()
                .contains("kind")
        );
    }

    #[test]
    fn pin_path_and_folder_commands_have_their_wire_shapes() {
        assert_eq!(PIN_PATH, "dock.pin_path");
        assert_eq!(method::PIN_PATH, PIN_PATH);
        assert_eq!(method::FOLDER, "dock.folder");
        assert_eq!(method::FOLDER_OPEN, "dock.folder.open");
        // `onto` is optional and omitted when absent.
        let plain = serde_json::to_value(PinPathRef {
            path: "C:\\Users\\me\\Documents".into(),
            onto: None,
        })
        .unwrap();
        assert_eq!(plain, json!({ "path": "C:\\Users\\me\\Documents" }));
        let onto: PinPathRef =
            serde_json::from_value(json!({ "path": "C:\\a", "onto": "group:2" })).unwrap();
        assert_eq!(onto.onto.as_deref(), Some("group:2"));
        assert_eq!(
            serde_json::from_value::<PinPathRef>(plain).unwrap().onto,
            None
        );
        // A missing path is refused.
        assert!(serde_json::from_value::<PinPathRef>(json!({ "onto": "group:2" })).is_err());

        let listing = FolderListing {
            entries: vec![
                FolderEntry {
                    label: "src".into(),
                    folder: true,
                    action_id: "t1".into(),
                    icon: None,
                },
                FolderEntry {
                    label: "Cargo.toml".into(),
                    folder: false,
                    action_id: "t2".into(),
                    icon: None,
                },
            ],
            truncated: true,
            open_action_id: "t0".into(),
            icons_pending: false,
        };
        let wire = serde_json::to_value(&listing).unwrap();
        assert_eq!(
            wire,
            json!({
                "entries": [
                    { "label": "src", "folder": true, "action_id": "t1" },
                    { "label": "Cargo.toml", "folder": false, "action_id": "t2" },
                ],
                "truncated": true,
                "open_action_id": "t0",
            })
        );
        assert_eq!(
            serde_json::from_value::<FolderListing>(wire).unwrap(),
            listing
        );
        assert_eq!(
            serde_json::to_value(FolderRef {
                app_key: "k".into()
            })
            .unwrap(),
            json!({ "app_key": "k" })
        );
        assert_eq!(
            serde_json::to_value(FolderOpenRef {
                action_id: "t1".into()
            })
            .unwrap(),
            json!({ "action_id": "t1" })
        );
        // No path crosses the connection: the listing names entries, never locates them.
        assert!(!serde_json::to_string(&listing).unwrap().contains('\\'));
    }

    /// An entry may carry its icon, and the icons that were missing come by token.
    #[test]
    fn folder_icons_have_their_wire_shapes() {
        assert_eq!(method::FOLDER_ICONS, "dock.folder.icons");
        let listing: FolderListing = serde_json::from_value(json!({
            "entries": [
                { "label": "a.txt", "folder": false, "action_id": "t1",
                  "icon": "https://loof.icons/ab.png" },
            ],
            "truncated": false,
            "open_action_id": "t0",
            "icons_pending": true,
        }))
        .unwrap();
        assert_eq!(
            listing.entries[0].icon.as_deref(),
            Some("https://loof.icons/ab.png")
        );
        assert!(listing.icons_pending);
        // The fields are optional both ways: an older core sends neither.
        let older: FolderListing = serde_json::from_value(
            json!({ "entries": [], "truncated": false, "open_action_id": "t0" }),
        )
        .unwrap();
        assert!(!older.icons_pending);
        assert_eq!(
            serde_json::to_value(FolderIconsRef {
                action_ids: vec!["t1".into()]
            })
            .unwrap(),
            json!({ "action_ids": ["t1"] })
        );
        let answer = FolderIcons {
            icons: [("t1".to_owned(), "https://loof.icons/ab.png".to_owned())].into(),
            pending: true,
        };
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({ "icons": { "t1": "https://loof.icons/ab.png" }, "pending": true })
        );
    }

    /// `icon_contrast` is **additive**: an older snapshot reads with no choice, the values
    /// are lowercase words, and a value from a later version reads `Auto`.
    #[test]
    fn icon_contrast_is_additive_lowercase_and_lenient() {
        let WindowsEvent::Snapshot { icon_contrast, .. } = WindowsEvent::from_payload(&json!({
            "kind": "snapshot", "windows": [],
            "icon_contrast": { "a": "inverted", "b": "original", "c": "sepia", "d": "auto" }
        }))
        .unwrap() else {
            panic!("a snapshot");
        };
        assert_eq!(icon_contrast["a"], IconContrast::Inverted);
        assert_eq!(icon_contrast["b"], IconContrast::Original);
        assert_eq!(icon_contrast["c"], IconContrast::Auto, "unknown reads Auto");
        assert_eq!(icon_contrast["d"], IconContrast::Auto);
        assert_eq!(
            serde_json::to_value(IconContrast::Inverted).unwrap(),
            json!("inverted")
        );
        let old = WindowsEvent::from_payload(&json!({ "kind": "snapshot", "windows": [] }));
        assert!(matches!(
            old,
            Ok(WindowsEvent::Snapshot { icon_contrast, .. }) if icon_contrast.is_empty()
        ));
        let command = serde_json::to_value(IconContrastRef {
            app_key: "app".into(),
            contrast: IconContrast::Original,
        })
        .unwrap();
        assert_eq!(command, json!({ "app_key": "app", "contrast": "original" }));
        assert_eq!(method::ICON_CONTRAST, "dock.icon_contrast");
    }
}
