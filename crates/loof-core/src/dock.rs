//! Dock adapter: plugs the native subsystem [`loof_winsys`] into the
//! [`loof_ipc::dock`] protocol.
//!
//! - **Window-list publisher**: a thread runs [`loof_winsys::watch::run`], maintains the state of
//!   the dock's windows ([`DockState`]) and publishes on the [`dock::TOPIC_WINDOWS`] topic. A
//!   **complete `Snapshot` is always published** (v1): the [`Publisher`] memorizes the last payload
//!   per topic and replays it on subscription → a dock that (re)connects receives the complete
//!   state without special logic. The contract's deltas remain a later optimization.
//! - **Command handler**: routes the dock's `Command`s to [`loof_winsys::commands`].
//!
//! Icons ([`loof_winsys::icons`]) are written to the disk cache; `DockWindow.icon` carries a
//! **URL** (`https://loof.icons/<file>`), served by a virtual mapping of the former web host on the
//! host side.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use loof_ipc::dock::{self, DockWindow, PinnedEntry, WindowId, WindowsEvent};
use loof_ipc::{RpcError, ToUi};
use loof_winsys::launch::{self, LaunchTarget};
use loof_winsys::watch::WindowEvent;
use loof_winsys::{AppIdentity, WindowInfo, commands, icons};
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;

use crate::config::PinnedApp;
use crate::dock_starts::Starts;
use crate::icon_contrast;
use crate::pin_groups;
use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};
use crate::state_store::StateStore;

/// Virtual host that will serve the icon cache (mapped on the UI host side).
pub(crate) const ICON_HOST: &str = "loof.icons";
const JUMP_ACTION_TTL: Duration = Duration::from_secs(30);
const PREVIEW_REQUEST_LIMIT: u64 = 8 * 1024;
const PREVIEW_RESOLVE_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_PREVIEW_IDS: usize = 16;
const MAX_PREVIEW_RESOLVER_CONNECTIONS: usize = 4;

struct PreviewResolverPermit(Arc<AtomicUsize>);

impl Drop for PreviewResolverPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn acquire_preview_resolver(active: &Arc<AtomicUsize>) -> Option<PreviewResolverPermit> {
    active
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < MAX_PREVIEW_RESOLVER_CONNECTIONS).then_some(count + 1)
        })
        .ok()
        .map(|_| PreviewResolverPermit(active.clone()))
}

/// What an opaque one-shot action is for. A token is consumed only by the command of its own
/// scope: a folder entry cannot be run as a jump-list task, nor the other way round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionScope {
    JumpList,
    Folder,
}

struct JumpAction {
    surface: String,
    app_key: String,
    path: String,
    args: String,
    scope: ActionScope,
    expires_at: Instant,
}

static JUMP_ACTIONS: LazyLock<Mutex<HashMap<String, JumpAction>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn new_jump_action_id() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[derive(serde::Deserialize)]
struct PreviewResolveRequest {
    token: String,
    surface: String,
    ids: Vec<WindowId>,
}

#[derive(serde::Serialize)]
struct PreviewResolveResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    ids: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
}

/// Starts a native-only resolver used by the UI host for DWM thumbnail source HWNDs. Its bearer is
/// passed to the host process but never injected into a surface document.
pub fn start_preview_resolver() -> std::io::Result<(u16, String)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = new_jump_action_id()
        .ok_or_else(|| std::io::Error::other("secure preview resolver token unavailable"))?;
    let server_token = token.clone();
    std::thread::spawn(move || {
        let active = Arc::new(AtomicUsize::new(0));
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let Some(permit) = acquire_preview_resolver(&active) else {
                continue;
            };
            let token = server_token.clone();
            std::thread::spawn(move || {
                let _permit = permit;
                handle_preview_resolver(stream, &token);
            });
        }
    });
    Ok((port, token))
}

fn handle_preview_resolver(mut stream: TcpStream, expected_token: &str) {
    let _ = stream.set_read_timeout(Some(PREVIEW_RESOLVE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(PREVIEW_RESOLVE_TIMEOUT));
    let mut bytes = Vec::new();
    let response = match Read::by_ref(&mut stream)
        .take(PREVIEW_REQUEST_LIMIT + 1)
        .read_to_end(&mut bytes)
    {
        Ok(_) if bytes.len() as u64 <= PREVIEW_REQUEST_LIMIT => {
            resolve_preview_request(&bytes, expected_token)
        }
        _ => PreviewResolveResponse {
            ids: None,
            error: Some("invalid_request"),
        },
    };
    if let Ok(json) = serde_json::to_vec(&response) {
        let _ = stream.write_all(&json);
        let _ = stream.flush();
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn resolve_preview_request(bytes: &[u8], expected_token: &str) -> PreviewResolveResponse {
    let Ok(request) = serde_json::from_slice::<PreviewResolveRequest>(bytes) else {
        return PreviewResolveResponse {
            ids: None,
            error: Some("invalid_request"),
        };
    };
    if request.token != expected_token
        || request.ids.is_empty()
        || request.ids.len() > MAX_PREVIEW_IDS
    {
        return PreviewResolveResponse {
            ids: None,
            error: Some("denied"),
        };
    }
    let resolved: Result<Vec<_>, _> = request
        .ids
        .into_iter()
        .map(|id| resolve_window_target(&request.surface, id))
        .collect();
    match resolved {
        Ok(ids) => PreviewResolveResponse {
            ids: Some(ids),
            error: None,
        },
        Err(_) => PreviewResolveResponse {
            ids: None,
            error: Some("denied"),
        },
    }
}

/// Issues one opaque, one-shot token for each target `(path, args)` (`None` gets none), bound to
/// `surface` and valid [`JUMP_ACTION_TTL`]. The tokens an earlier call issued for the same surface,
/// application and scope are dropped with it: asking again supersedes. The path and arguments stay
/// in the core.
fn issue_actions(
    surface: &str,
    app_key: &str,
    scope: ActionScope,
    targets: Vec<Option<(String, String)>>,
) -> Vec<Option<String>> {
    let now = Instant::now();
    let mut actions = JUMP_ACTIONS.lock().unwrap();
    actions.retain(|_, action| {
        action.expires_at > now
            && !(action.surface == surface && action.app_key == app_key && action.scope == scope)
    });
    targets
        .into_iter()
        .map(|target| {
            let (path, args) = target?;
            let id = new_jump_action_id()?;
            actions.insert(
                id.clone(),
                JumpAction {
                    surface: surface.to_string(),
                    app_key: app_key.to_string(),
                    path,
                    args,
                    scope,
                    expires_at: now + JUMP_ACTION_TTL,
                },
            );
            Some(id)
        })
        .collect()
}

fn issue_jump_tasks(
    surface: &str,
    app_key: &str,
    raw: Vec<dock::RawJumpTask>,
) -> Vec<dock::JumpTask> {
    let targets = raw
        .iter()
        .map(|task| {
            if task.separator {
                None
            } else {
                task.path.clone().map(|path| (path, task.args.clone()))
            }
        })
        .collect();
    let ids = issue_actions(surface, app_key, ActionScope::JumpList, targets);
    raw.into_iter()
        .zip(ids)
        .map(|(task, action_id)| dock::JumpTask {
            label: task.label,
            action_id,
            icon: task.icon,
            separator: task.separator,
        })
        .collect()
}

/// Consumes the token `id` of the given `scope`: `(path, args)` once, for the surface it was issued
/// to, within its lifetime. A token of another scope is unknown here and stays valid for its own.
fn consume_action(
    surface: &str,
    id: &str,
    scope: ActionScope,
) -> Result<(String, String), RpcError> {
    let mut actions = JUMP_ACTIONS.lock().unwrap();
    let now = Instant::now();
    actions.retain(|_, action| action.expires_at > now);
    let Some(action) = actions.get(id).filter(|action| action.scope == scope) else {
        return Err(RpcError {
            code: -32004,
            message: "unknown or expired action".into(),
        });
    };
    if action.surface != surface {
        return Err(RpcError {
            code: -32003,
            message: "action belongs to another surface".into(),
        });
    }
    let action = actions
        .remove(id)
        .expect("action was checked under the same lock");
    Ok((action.path, action.args))
}

/// The path behind the folder token `id` of `surface`, without consuming it: what
/// `dock.folder.icons` draws the icon from. `None` for an unknown, expired or foreign token.
fn peek_folder_action(surface: &str, id: &str) -> Option<PathBuf> {
    let actions = JUMP_ACTIONS.lock().ok()?;
    actions
        .get(id)
        .filter(|action| {
            action.scope == ActionScope::Folder
                && action.surface == surface
                && action.expires_at > Instant::now()
        })
        .map(|action| PathBuf::from(&action.path))
}

/// How long `dock.folder.icons` waits for icons being extracted. The connection of the Dock waits
/// with it, so a click meanwhile is late by as much at most.
const FOLDER_ICONS_WAIT: Duration = Duration::from_millis(150);

/// The icons of the folder entries named by `action_ids`, waiting a moment for those being
/// extracted.
fn folder_icons(surface: &str, action_ids: &[String]) -> dock::FolderIcons {
    let asked: Vec<(&String, crate::folder_icons::Wanted)> = action_ids
        .iter()
        .take(MAX_FOLDER_ENTRIES)
        .filter_map(|id| {
            let path = peek_folder_action(surface, id)?;
            let metadata = std::fs::metadata(&path).ok()?;
            let wanted =
                crate::folder_icons::wanted(&path, metadata.is_dir(), metadata.modified().ok());
            Some((id, wanted))
        })
        .collect();
    let wanted: Vec<_> = asked.iter().map(|(_, wanted)| wanted.clone()).collect();
    let (icons, pending) = crate::folder_icons::wait(&wanted, FOLDER_ICONS_WAIT);
    dock::FolderIcons {
        icons: asked
            .into_iter()
            .zip(icons)
            .filter_map(|((id, _), icon)| Some((id.clone(), icon?)))
            .collect(),
        pending,
    }
}

// ---- Content of a pinned folder --------------------------------------------------

/// Entries one listing returns; more set `truncated`.
const MAX_FOLDER_ENTRIES: usize = 200;
/// Directory entries one listing reads at most. A folder of millions of files is not walked to its
/// end: past this, the listing is `truncated` and the order holds for what was read.
const MAX_FOLDER_SCAN: usize = 20_000;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

/// An entry of a folder as read from the disk.
#[derive(Debug, PartialEq, Eq)]
struct Listed {
    label: String,
    folder: bool,
    path: PathBuf,
    modified: Option<std::time::SystemTime>,
}

/// A [`Listed`] with its place in the listing: sub-folders first, then by name (case-insensitive).
#[derive(Debug, PartialEq, Eq)]
struct Ranked {
    rank: (bool, String, String),
    entry: Listed,
}

impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank.cmp(&other.rank)
    }
}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The name the Explorer shows for the file `name`: a shortcut (`.lnk`, `.url`, `.pif`) loses its
/// extension, unless nothing else is left of its name.
fn shown_name(name: String) -> String {
    if !loof_winsys::icons::is_shortcut(&name) {
        return name;
    }
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_owned(),
        _ => name,
    }
}

/// Reads `dir` once: its visible sub-folders then files by name, at most [`MAX_FOLDER_ENTRIES`], and
/// whether more exist. Nothing is kept after the call. Hidden and system entries, and those whose
/// name is not Unicode, are left out. Memory stays bounded whatever the folder holds.
fn list_folder(dir: &Path) -> std::io::Result<(Vec<Listed>, bool)> {
    use std::os::windows::fs::MetadataExt;
    let mut kept = std::collections::BinaryHeap::with_capacity(MAX_FOLDER_ENTRIES + 1);
    let mut truncated = false;
    for (index, entry) in std::fs::read_dir(dir)?.flatten().enumerate() {
        if index >= MAX_FOLDER_SCAN {
            truncated = true;
            break;
        }
        let Ok(label) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
            continue;
        }
        // A link to a folder is a folder: only a link needs a second look.
        let folder = if metadata.file_type().is_symlink() {
            std::fs::metadata(entry.path()).is_ok_and(|target| target.is_dir())
        } else {
            metadata.is_dir()
        };
        // A shortcut is named without its extension, as in the Explorer: its arrow tells what it is.
        let label = if folder { label } else { shown_name(label) };
        kept.push(Ranked {
            rank: (!folder, label.to_lowercase(), label.clone()),
            entry: Listed {
                label,
                folder,
                path: entry.path(),
                modified: metadata.modified().ok(),
            },
        });
        if kept.len() > MAX_FOLDER_ENTRIES {
            kept.pop();
            truncated = true;
        }
    }
    let entries = kept
        .into_sorted_vec()
        .into_iter()
        .map(|ranked| ranked.entry)
        .collect();
    Ok((entries, truncated))
}

/// The listing of the folder `dir` pinned as `app_key` on `surface`, each entry (and the folder
/// itself) with an opaque one-shot token that `dock.folder.open` consumes.
fn folder_listing(
    surface: &str,
    app_key: &str,
    dir: &Path,
) -> Result<dock::FolderListing, RpcError> {
    let (entries, truncated) = list_folder(dir).map_err(|error| RpcError {
        code: -32000,
        message: format!("folder unavailable: {error}"),
    })?;
    let as_target = |path: &Path| path.to_str().map(|path| (path.to_owned(), String::new()));
    let mut targets = vec![as_target(dir)];
    targets.extend(entries.iter().map(|entry| as_target(&entry.path)));
    let mut ids = issue_actions(surface, app_key, ActionScope::Folder, targets).into_iter();
    let unavailable = || RpcError {
        code: -32000,
        message: "secure action token unavailable".into(),
    };
    let open_action_id = ids.next().flatten().ok_or_else(unavailable)?;
    // The icons already known come with the listing; the others are extracted meanwhile, for
    // `dock.folder.icons`.
    let wanted: Vec<_> = entries
        .iter()
        .map(|entry| crate::folder_icons::wanted(&entry.path, entry.folder, entry.modified))
        .collect();
    let (icons, icons_pending) = crate::folder_icons::known(&wanted);
    let entries = entries
        .into_iter()
        .zip(ids)
        .zip(icons)
        .filter_map(|((entry, id), icon)| {
            Some(dock::FolderEntry {
                label: entry.label,
                folder: entry.folder,
                action_id: id?,
                icon,
            })
        })
        .collect();
    Ok(dock::FolderListing {
        entries,
        truncated,
        open_action_id,
        icons_pending,
    })
}

/// The directory behind the pinned folder `app_key` of the Dock `surface`: the pin must be a folder
/// of that Dock, and still be a directory.
fn pinned_folder(surface: &str, app_key: &str) -> Result<PathBuf, RpcError> {
    let refused = |message: String| RpcError {
        code: -32602,
        message,
    };
    let is_folder = pinned_entries(surface)
        .iter()
        .any(|entry| entry.app_key == app_key && entry.kind.as_deref() == Some(dock::KIND_FOLDER));
    if !is_folder {
        return Err(refused(format!("not a pinned folder: {app_key}")));
    }
    let target = PINNED_LAUNCH
        .read()
        .ok()
        .and_then(|launch| launch.get(app_key).cloned());
    match target {
        Some(LaunchTarget::Path(path)) if Path::new(&path).is_dir() => Ok(PathBuf::from(path)),
        _ => Err(refused(format!("folder unavailable: {app_key}"))),
    }
}

/// Icon cache folder: `%LOCALAPPDATA%\gloof\icons` (Local — a cache outside Roaming), inside
/// the root of the session profile.
pub fn icon_cache_dir() -> PathBuf {
    let profile = loof_profile::Profile::current().expect("profile validated at startup");
    profile
        .icon_cache_dir()
        .unwrap_or_else(|| std::env::temp_dir().join(profile.dir_name()).join("icons"))
}

// ---- State of the dock's "taskbar": order + pinned apps, ONE file per surface ------
// The display order (drag-reorder) AND the pinned apps live in a state document **per dock
// surface**: `%APPDATA%\loof\<surface-name>-taskbar.json` (schema `{ pinned, order }`). Separates
// the declarative CONFIG (`gloof.toml`: which surfaces exist) from the runtime STATE (order/pins,
// editable, drag-to-pin target). Replaces `dock-order.json` (migrated) and takes `pinned` out of
// the TOML (migrated, see `init_taskbar_state`). The dock applies the order **client-side**
// (merge of pinned apps + windows), carried over into each snapshot.
//
// **The order is per dock** — as the pinned apps already were. Each dock
// lives on its screen and arranges itself its own way; the `windows` topic therefore carries a
// payload **per surface** (see [`crate::publisher::Publisher::register_surface_topic`]), and no
// longer a global value.

#[derive(Clone, serde::Serialize, serde::Deserialize, Default)]
struct TaskbarState {
    #[serde(default)]
    pinned: Vec<PinnedApp>,
    #[serde(default)]
    order: Vec<String>,
}

/// Display order **per dock surface**, loaded at init and refreshed by `dock.reorder`.
static ORDERS: LazyLock<RwLock<HashMap<String, Vec<String>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// One transactional owner per surface state file. Holding this map while opening prevents two
/// first-use callers from constructing independent read-modify-write domains for the same path.
static STATE_STORES: LazyLock<Mutex<HashMap<String, Arc<StateStore<TaskbarState>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Names of the declared dock surfaces, in TOML order. Serves to rebuild the launch map
/// (union of the pinned apps of **all** docks): unpinning here must not break launching there.
static DOCK_SURFACES: LazyLock<RwLock<Vec<String>>> = LazyLock::new(|| RwLock::new(Vec::new()));

/// Names of the Status bars that hold an `applications` Module. Like a Dock, such a
/// Bar has its own `<surface>-taskbar.json`, its pinned entries in its `windows` snapshot and its
/// share of the launch map; unlike a Dock it has neither groups nor files and folders (a state
/// that holds them is still read, the host shows what it can).
static BAR_SURFACES: LazyLock<RwLock<Vec<String>>> = LazyLock::new(|| RwLock::new(Vec::new()));

/// Every surface that keeps pinned applications: the Docks, then the Bars that list applications.
fn pin_surfaces() -> Vec<String> {
    let mut surfaces = DOCK_SURFACES
        .read()
        .map(|surfaces| surfaces.clone())
        .unwrap_or_default();
    if let Ok(bars) = BAR_SURFACES.read() {
        surfaces.extend(bars.iter().cloned());
    }
    surfaces
}

/// Does `surface` keep pinned applications, as a Dock or as a Bar that lists applications?
fn is_pin_surface(surface: &str) -> bool {
    is_dock_surface(surface)
        || BAR_SURFACES
            .read()
            .is_ok_and(|surfaces| surfaces.iter().any(|name| name == surface))
}

/// Window scope per surface: `Some(screen target)` = this surface only
/// receives the windows of its screen (`"primary"` or a device); absent = it receives them all.
/// Docks and Bars reuse the same native projection.
#[derive(Clone, PartialEq)]
struct WindowScope {
    target: String,
    filter: bool,
}

static WINDOW_SCOPES: LazyLock<RwLock<HashMap<String, WindowScope>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn scope_of(surface: &str) -> Option<WindowScope> {
    WINDOW_SCOPES
        .read()
        .ok()
        .and_then(|s| s.get(surface).cloned())
}

/// Declares which surfaces only receive the windows of their screen: `(surface name, screen
/// target, the core filters)`, at startup and again with each declaration applied without a restart. Returns whether they changed: the windows must then be published again.
pub fn set_window_scopes(scopes: Vec<(String, String, bool)>) -> bool {
    let scopes: HashMap<String, WindowScope> = scopes
        .into_iter()
        .map(|(surface, target, filter)| (surface, WindowScope { target, filter }))
        .collect();
    let Ok(mut current) = WINDOW_SCOPES.write() else {
        return false;
    };
    if *current == scopes {
        return false;
    }
    *current = scopes;
    true
}

/// State file of a dock surface: `%APPDATA%\loof\<surface>-taskbar.json`.
fn state_file(surface: &str) -> Option<PathBuf> {
    crate::config::config_path().and_then(|p| {
        p.parent()
            .map(|d| d.join(format!("{surface}-taskbar.json")))
    })
}

fn state_store(surface: &str) -> std::io::Result<Arc<StateStore<TaskbarState>>> {
    let mut stores = STATE_STORES
        .lock()
        .map_err(|_| std::io::Error::other("dock state store registry poisoned"))?;
    if let Some(store) = stores.get(surface) {
        return Ok(store.clone());
    }
    let path = state_file(surface).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "config folder not found")
    })?;
    let store = Arc::new(StateStore::open(path)?);
    stores.insert(surface.to_owned(), store.clone());
    Ok(store)
}

fn load_state(surface: &str) -> std::io::Result<TaskbarState> {
    state_store(surface)?.snapshot()
}

/// Persists the state of a surface (**atomic** write). Returns an error if the config folder
/// cannot be found, if serialization fails, or if the disk write fails — the caller decides
/// (a migration must only empty `pinned` from the TOML after a success here).
fn save_state(surface: &str, st: &TaskbarState) -> std::io::Result<()> {
    state_store(surface)?.replace(st.clone())
}

/// Display order of a dock surface (empty if it never persisted one).
fn order_of(surface: &str) -> Vec<String> {
    ORDERS
        .read()
        .ok()
        .and_then(|o| o.get(surface).cloned())
        .unwrap_or_default()
}

/// Persists the new order (drag-reorder) in THIS surface's file, **preserving** its pinned apps
/// (read-modify-write of the same document).
fn save_order(surface: &str, order: &[String]) -> std::io::Result<()> {
    state_store(surface)?.mutate(|state| state.order = order.to_vec())
}

/// Initializes the taskbar state of a dock surface: registers the surface (it now carries
/// **its own** order), loads this order in memory, and **migrates** the legacy if the
/// state file is absent — pinned apps from the TOML (`toml_pinned`), and, for the **first** dock
/// surface only, the order from the old global `dock-order.json` (saved as `.bak`).
///
/// `absorb_legacy_order`: the old `dock-order.json` was unique for all docks; only one can
/// therefore inherit it. The caller (which knows the TOML order) designates the first.
///
/// Returns `(effective pinned apps, migration_done)`; `migration_done = true` **requires the
/// core to rewrite `gloof.toml` without `pinned`** (the pins now live in the JSON). Idempotent:
/// at the 2nd launch, the JSON exists → plain read.
pub fn init_taskbar_state(
    surface: &str,
    toml_pinned: Vec<PinnedApp>,
    absorb_legacy_order: bool,
) -> (Vec<PinnedApp>, bool) {
    if let Ok(mut s) = DOCK_SURFACES.write() {
        s.push(surface.to_string());
    }
    let Some(file) = state_file(surface) else {
        return (toml_pinned, false);
    };
    if file.exists() {
        // Already migrated: the JSON is authoritative (pins **and** order).
        match load_state(surface) {
            Ok(st) => {
                remember_order(surface, st.order);
                return (st.pinned, false);
            }
            Err(error) => {
                eprintln!(
                    "[loof-core] dock state {} unreadable, kept without overwriting ({error})",
                    file.display()
                );
                return (toml_pinned, false);
            }
        }
    }
    // Legacy → JSON migration for THIS surface. Only one dock absorbs the old global order.
    let order: Vec<String> = if absorb_legacy_order {
        file.parent()
            .map(|d| d.join("dock-order.json"))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let saved = save_state(
        surface,
        &TaskbarState {
            pinned: toml_pinned.clone(),
            order: order.clone(),
        },
    )
    .is_ok();
    remember_order(surface, order);
    // The old `dock-order.json` is only switched to `.bak` — AND the migration is only reported to
    // the core (which then removes `pinned` from gloof.toml) — IF the JSON was actually written.
    // Failed write → we return `migrated = false`: `pinned` stays in gloof.toml, the migration is
    // retried at the next launch. Never any pinned apps lost on both sides (anti-loss invariant,
    // release-blocking).
    if saved
        && absorb_legacy_order
        && let Some(d) = file.parent()
    {
        let old = d.join("dock-order.json");
        if old.exists() {
            let bak = d.join("dock-order.json.bak");
            let _ = std::fs::remove_file(&bak); // `rename` fails if the target exists (Windows)
            let _ = std::fs::rename(&old, &bak);
        }
    }
    let migrated = saved && !toml_pinned.is_empty();
    (toml_pinned, migrated)
}

/// Registers a Status bar that holds an `applications` Module and reads its pinned applications
/// from its own `<surface>-taskbar.json`. There is nothing to migrate: the file is
/// created by the first pin. A state that cannot be read is kept as it is, without overwriting it,
/// and the Bar starts with no pinned application.
///
/// The returned pins feed [`init_pinned_multi`], like the Docks'.
pub fn init_bar_taskbar_state(surface: &str) -> Vec<PinnedApp> {
    if let Ok(mut bars) = BAR_SURFACES.write()
        && !bars.iter().any(|name| name == surface)
    {
        bars.push(surface.to_string());
    }
    match load_state(surface) {
        Ok(state) => {
            remember_order(surface, state.order);
            state.pinned
        }
        Err(error) => {
            eprintln!(
                "[loof-core] pinned applications of the Bar {surface} unreadable, kept ({error})"
            );
            Vec::new()
        }
    }
}

/// Memorizes the order of a surface (cache read at each snapshot).
fn remember_order(surface: &str, order: Vec<String>) {
    if let Ok(mut o) = ORDERS.write() {
        o.insert(surface.to_string(), order);
    }
}

/// Republishes the current snapshot (installed by [`register_window_publisher`]): `dock.reorder`
/// thus refreshes the `latest` replayed on subscription — without this, a dock relaunched after a
/// drag would start from the previous order.
type Republish = Arc<dyn Fn() + Send + Sync>;
static REPUBLISH: LazyLock<RwLock<Option<Republish>>> = LazyLock::new(|| RwLock::new(None));

/// The applications that are starting, and the windows the core lists for each: the Docks are told
/// of the first in the `windows` snapshot (`starting`, see [`crate::dock_starts`]).
static STARTS: LazyLock<Mutex<Starts>> = LazyLock::new(|| Mutex::new(Starts::default()));

fn starts() -> std::sync::MutexGuard<'static, Starts> {
    STARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The keys of every application pinned on a Dock, the ones in a group included.
fn pinned_keys() -> HashSet<String> {
    PINNED_ENTRIES
        .read()
        .map(|entries| {
            entries
                .values()
                .flat_map(|entries| entry_applications(entries))
                .map(|entry| entry.app_key.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The applications whose windows were seen, with the lowercase executable of their process.
fn known_executables() -> Vec<(String, Option<String>)> {
    KNOWN_APPS
        .read()
        .map(|known| {
            known
                .iter()
                .map(|(key, app)| (key.clone(), app.exe.as_deref().map(str::to_lowercase)))
                .collect()
        })
        .unwrap_or_default()
}

/// Tells the Docks that `key` starts: once, and only if it is news to them. The snapshot goes out
/// when someone listens to it.
fn announce_start(key: String, source: dock::StartSource) {
    if starts().announce(key, source, Instant::now()) {
        republish();
    }
}

/// Is anyone listening to the `windows` topic? The first window of a starting process costs
/// nothing to the core when no one is.
pub fn starts_wanted(publisher: &Publisher) -> bool {
    publisher.has_subscribers(dock::TOPIC_WINDOWS)
}

/// The first window of a process that has just started became visible (shell hook, see
/// [`loof_winsys::attention`]): the application it belongs to starts, unless the core lists a
/// window of it already.
pub fn note_window_created(created: &loof_winsys::attention::Created) {
    let aliased = AUMID_ALIASES
        .read()
        .ok()
        .and_then(|aliases| aliases.get(&created.key).map(AppIdentity::group_key));
    let key = crate::dock_starts::window_key(
        aliased.as_deref().unwrap_or(&created.key),
        created.exe_key.as_deref(),
        &pinned_keys(),
        &known_executables(),
    );
    announce_start(key, dock::StartSource::FirstWindow);
}

/// The Launcher launched an application: the Docks that hold it answer at once, before its window
/// exists. `app_id` is its AppsFolder name, `exe` the executable its windows group under (if the
/// shortcut tells), `identity` the key its windows will most likely carry.
pub fn announce_launcher_start(app_id: &str, exe: Option<&str>, identity: String) {
    let keys = crate::dock_starts::launcher_keys(
        app_id,
        exe,
        identity,
        &pinned_keys(),
        &known_executables(),
    );
    for key in keys {
        announce_start(key, dock::StartSource::Launcher);
    }
}

#[derive(Clone)]
struct WindowTarget {
    native_id: i64,
    pid: u32,
    process_started: u64,
    surfaces: HashSet<String>,
}

static NEXT_WINDOW_ID: AtomicI64 = AtomicI64::new(1);
static WINDOW_TARGETS: LazyLock<RwLock<HashMap<WindowId, WindowTarget>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn allocate_window_id() -> WindowId {
    NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed)
}

fn register_window_target(id: WindowId, info: &WindowInfo) {
    if let Ok(mut targets) = WINDOW_TARGETS.write() {
        targets.insert(
            id,
            WindowTarget {
                native_id: info.id,
                pid: info.pid,
                process_started: info.process_started,
                surfaces: HashSet::new(),
            },
        );
    }
}

fn unregister_window_target(id: WindowId) {
    if let Ok(mut targets) = WINDOW_TARGETS.write() {
        targets.remove(&id);
    }
}

fn set_surface_window_targets(surface: &str, visible: &[WindowId]) {
    let visible: HashSet<_> = visible.iter().copied().collect();
    if let Ok(mut targets) = WINDOW_TARGETS.write() {
        for (id, target) in targets.iter_mut() {
            if visible.contains(id) {
                target.surfaces.insert(surface.to_string());
            } else {
                target.surfaces.remove(surface);
            }
        }
    }
}

fn resolve_window_target(surface: &str, id: WindowId) -> Result<i64, RpcError> {
    let target = WINDOW_TARGETS
        .read()
        .ok()
        .and_then(|targets| targets.get(&id).cloned())
        .ok_or_else(|| RpcError {
            code: -32004,
            message: "unknown or expired window id".into(),
        })?;
    if !target.surfaces.contains(surface) {
        return Err(RpcError {
            code: -32003,
            message: "window id is outside this surface snapshot".into(),
        });
    }
    if !commands::identity_is_current(target.native_id, target.pid, target.process_started) {
        unregister_window_target(id);
        return Err(RpcError {
            code: -32004,
            message: "window identity is stale".into(),
        });
    }
    Ok(target.native_id)
}

pub(crate) fn republish() {
    let callback = REPUBLISH.read().ok().and_then(|value| value.clone());
    if let Some(f) = callback {
        f();
    }
}

/// Converts a native window into the protocol's `DockWindow`, extracting its icon on the way.
///
/// **Intended side effect**: memorizes the **exact** identity of the app in [`KNOWN_APPS`]. It is
/// the only occasion to see it — `app_key` (the `group_key()`) is lowercase and does not allow
/// rebuilding it. Without this, `dock.pin` would not know what to persist nor how to relaunch the
/// app.
/// Icons already extracted this session from a source that depends only on the application (its
/// AppsFolder tile or its exe), by group key and exe. Each extraction renders two 256 px shell
/// images, scores them and writes a PNG: at start, every window of the same application paid it
/// again, which kept `loof-window-watch` busy for seconds after each restart.
static SESSION_ICONS: LazyLock<Mutex<IconMemo>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Icon URL by group key and exe.
type IconMemo = HashMap<(String, Option<String>), String>;

/// Does an icon from `source` depend only on the application? A window's own icon (`WM_GETICON`,
/// class icon) can differ from one window to the next, and is extracted for each.
fn icon_of_application(source: &str) -> bool {
    matches!(source, "uwp" | "shell-exe" | "shortcut")
}

/// The icon URL of a window of the application `key`, from `memo` when an earlier window already
/// gave it, else from `extract`, kept in `memo` when it belongs to the application.
fn memoized_icon(
    memo: &mut IconMemo,
    key: (String, Option<String>),
    extract: impl FnOnce() -> icons::IconOutcome,
) -> Option<String> {
    if let Some(icon) = memo.get(&key) {
        return Some(icon.clone());
    }
    let outcome = extract();
    let icon = outcome
        .png
        .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
        .map(|file| format!("https://{ICON_HOST}/{file}"));
    if let Some(icon) = &icon
        && icon_of_application(outcome.source)
    {
        memo.insert(key, icon.clone());
    }
    icon
}

/// The AUMID a window that shows only its executable groups under, when a pin holds both and the
/// AUMID is the application's own: `exe group key -> AUMID identity`.
static AUMID_ALIASES: LazyLock<RwLock<HashMap<String, AppIdentity>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Is `aumid`, shown by a window of some executable, the application's own? Assumes COM is
/// initialized. See [`own_shortcut`].
fn own_aumid(aumid: &str) -> bool {
    own_shortcut(loof_winsys::apps::shortcut_of(aumid))
}

/// Does the Start menu shortcut `(target, passes arguments)` behind an AUMID stand for the
/// application itself: it starts it with no argument, either from the window's executable or from
/// a launcher of its own (Argus starts `argus.exe`, whose window runs from `argus-admin.exe`). A
/// shortcut with arguments stands for a profile or a web application sharing the executable.
fn own_shortcut(shortcut: Option<(String, bool)>) -> bool {
    shortcut.is_some_and(|(_, arguments)| !arguments)
}

/// The aliases the pins `pins` give (see [`AUMID_ALIASES`]). Assumes COM is initialized.
fn own_aumid_aliases<'a>(
    pins: impl Iterator<Item = &'a PinnedApp>,
) -> HashMap<String, AppIdentity> {
    let mut aliases = HashMap::new();
    for pin in pins.flat_map(|pin| match pin {
        PinnedApp::Group { items, .. } => items.iter().collect::<Vec<_>>(),
        other => vec![other],
    }) {
        if let Some((exe_key, aumid)) = aumid_alias(pin)
            && !aliases.contains_key(&exe_key)
            && own_aumid(&aumid)
        {
            aliases.insert(exe_key, AppIdentity::Aumid(aumid));
        }
    }
    aliases
}

/// The `(exe group key, AUMID)` a settled pin holding both stands for, `None` for any other.
fn aumid_alias(pin: &PinnedApp) -> Option<(String, String)> {
    let PinnedApp::Detailed {
        exe: Some(exe),
        aumid: Some(aumid),
        tentative: false,
        ..
    } = pin
    else {
        return None;
    };
    if exe.is_empty() || aumid.is_empty() || is_lnk(exe) {
        return None;
    }
    Some((AppIdentity::Exe(exe.clone()).group_key(), aumid.clone()))
}

/// The identity a window groups under: the one it shows, or the AUMID of its pin when it shows
/// only its executable. An application may set its AUMID after its first window appears, and the
/// window keeps the identity read then.
fn grouping_identity(identity: &AppIdentity) -> AppIdentity {
    if matches!(identity, AppIdentity::Exe(_))
        && let Some(alias) = AUMID_ALIASES
            .read()
            .ok()
            .and_then(|aliases| aliases.get(&identity.group_key()).cloned())
    {
        return alias;
    }
    identity.clone()
}

fn to_dock_window(w: &WindowInfo, id: WindowId, cache_dir: &Path) -> DockWindow {
    let identity = grouping_identity(&w.identity);
    let app_key = identity.group_key();
    let extract = || {
        loof_winsys::watch_trace::measure("· icon extraction", || {
            icons::extract(w.id, &w.identity, &w.exe, cache_dir)
        })
    };
    let icon = match SESSION_ICONS.lock() {
        Ok(mut memo) => memoized_icon(&mut memo, (app_key.clone(), w.exe.clone()), extract),
        Err(_) => memoized_icon(
            &mut HashMap::new(),
            (app_key.clone(), w.exe.clone()),
            extract,
        ),
    };
    let known_app = KnownApp {
        identity,
        icon: icon.clone(),
        exe: w.exe.clone(),
    };
    if let Ok(mut known) = KNOWN_APPS.write() {
        known.insert(app_key.clone(), known_app.clone());
    }
    enrich_pinned_source(&app_key, &known_app);
    settle_tentative_pins(&known_app.identity);
    adopt_aumid_pins(&known_app.identity, w.exe.as_deref());
    DockWindow {
        id,
        app_key,
        title: w.title.clone(),
        icon,
        minimized: w.minimized,
        maximized: w.maximized,
        focused: w.focused,
        on_monitor: None,
    }
}

/// Current state of the dock's windows, kept by diffing the [`WindowEvent`]s.
struct DockState {
    /// Native HWND value → renderer-facing opaque ID and projected fields.
    windows: HashMap<i64, DockWindow>,
    /// Screen of each window (`id → device`) — outside the IPC protocol: the per-screen filtering
    /// is done **here**, each dock receiving only its windows. Empty if no dock
    /// filters.
    monitors: HashMap<i64, String>,
    cache_dir: PathBuf,
}

impl DockState {
    /// Seeds from the bootstrap enumeration — the **same** one as passed as `seed` to the tracking
    /// ([`loof_winsys::watch::run`]). Two concurrent enumerations left a gap: a window
    /// that appeared between the two was known to the tracking but unknown from here → never an
    /// `Added`, missing from all docks, and the focus repaired nothing.
    fn seed(all: &[WindowInfo], cache_dir: PathBuf) -> Self {
        let monitors = all.iter().map(|w| (w.id, w.monitor.clone())).collect();
        let windows = all
            .iter()
            .map(|w| {
                let id = allocate_window_id();
                register_window_target(id, w);
                (w.id, to_dock_window(w, id, &cache_dir))
            })
            .collect();
        let seeded = Self {
            windows,
            monitors,
            cache_dir,
        };
        starts().seed(
            seeded
                .windows
                .values()
                .map(|window| window.app_key.as_str()),
        );
        publish_display_keys();
        seeded
    }

    /// Applies a tracking event to the state.
    fn apply(&mut self, ev: WindowEvent) {
        match ev {
            WindowEvent::Added(info) => {
                let id = allocate_window_id();
                register_window_target(id, &info);
                let native_id = info.id;
                let dw = to_dock_window(&info, id, &self.cache_dir);
                self.monitors.insert(native_id, info.monitor);
                // A window that is listed again under the same handle is one window, not two: its
                // former id leaves the targets, which no snapshot carries any more.
                if let Some(previous) = self.windows.insert(native_id, dw.clone()) {
                    unregister_window_target(previous.id);
                    starts().closed(&previous.app_key);
                }
                starts().opened(&dw.app_key, Instant::now());
            }
            WindowEvent::Removed { id, .. } => {
                if let Some(window) = self.windows.remove(&id) {
                    unregister_window_target(window.id);
                    starts().closed(&window.app_key);
                }
                self.monitors.remove(&id);
            }
            WindowEvent::Focused { id, .. } => {
                for (native_id, window) in &mut self.windows {
                    window.focused = *native_id == id;
                }
            }
            WindowEvent::FocusCleared => {
                for window in self.windows.values_mut() {
                    window.focused = false;
                }
            }
            WindowEvent::TitleChanged { id, new, .. } => {
                if let Some(w) = self.windows.get_mut(&id) {
                    w.title = new;
                }
            }
            WindowEvent::Minimized { id, minimized } => {
                if let Some(w) = self.windows.get_mut(&id) {
                    apply_minimized(w, minimized);
                }
            }
            WindowEvent::Maximized { id, maximized } => {
                if let Some(window) = self.windows.get_mut(&id) {
                    window.maximized = maximized;
                }
            }
            WindowEvent::MonitorChanged { id, monitor } => {
                self.monitors.insert(id, monitor);
            }
        }
        // The displayed set changes with every window that appears or disappears.
        publish_display_keys();
    }

    /// Payload of a complete `Snapshot` **for a given dock surface**: the windows are common
    /// (ordered by id for a deterministic rendering), but the **display order** (drag-reorder) and
    /// the **pinned apps** belong to that dock.
    ///
    /// The pinned apps travel with the snapshot: a `dock.pin` republishes, and the dock sees them
    /// appear/disappear without a restart (they only arrived at the handshake before).
    fn snapshot_payload(&self, surface: &str) -> Value {
        // Scope of this dock: all the windows, or only those of its screen.
        // The screen is **re-resolved at each snapshot**: if the declared monitor has been
        // unplugged, the dock's window has folded back onto the primary one — its filter must fold
        // back with it, otherwise it would show nothing any more.
        let scope = scope_of(surface);
        let device = scope.as_ref().map(|scope| {
            loof_winsys::watch_trace::measure("· monitor resolve", || {
                loof_winsys::monitors::resolve(&scope.target)
            })
        });
        let mut windows: Vec<DockWindow> = self
            .windows
            .iter()
            .filter(|(native_id, _)| match &device {
                Some(device) if scope.as_ref().is_some_and(|scope| scope.filter) => self
                    .monitors
                    .get(native_id)
                    .is_some_and(|monitor| monitor == device),
                None => true,
                Some(_) => true,
            })
            .map(|(native_id, window)| {
                let mut window = window.clone();
                if let Some(device) = &device
                    && scope.as_ref().is_some_and(|scope| !scope.filter)
                {
                    window.on_monitor = Some(
                        self.monitors
                            .get(native_id)
                            .is_some_and(|monitor| monitor == device),
                    );
                }
                window
            })
            .collect();
        windows.sort_by_key(|w| w.id);
        set_surface_window_targets(
            surface,
            &windows.iter().map(|window| window.id).collect::<Vec<_>>(),
        );
        let pinned = PINNED_ENTRIES
            .read()
            .ok()
            .and_then(|p| p.get(surface).cloned())
            .unwrap_or_default();
        WindowsEvent::Snapshot {
            windows,
            order: order_of(surface),
            pinned,
            starting: starts().snapshot(Instant::now()),
            icon_contrast: icon_contrast::choices(),
        }
        .to_payload()
    }
}

/// Starts the window-list publisher thread. Independent of UI restarts (like the providers):
/// it publishes on `windows`, the [`Publisher`] filters by subscription and replays the snapshot on
/// the dock's subscription.
///
/// The windows' screen is always tracked: a scope can come with a declaration applied without a
/// restart, and tracking costs no hook, one `MonitorFromWindow` per move.
pub fn register_window_publisher(
    supervisor: &mut ServiceSupervisor,
    publisher: Arc<Publisher>,
    exclude_pids: Vec<u32>,
) {
    supervisor.spawn("window-watch", move |context| {
        run_window_publisher(context, publisher.clone(), exclude_pids.clone())
    });
}

fn run_window_publisher(
    context: ServiceContext,
    publisher: Arc<Publisher>,
    exclude_pids: Vec<u32>,
) -> Result<(), String> {
    // COM (STA) for identity resolution + icons; the tracking has its message pump.
    // SAFETY: COM init at the start of the thread.
    let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED)?;
    let cache_dir = icon_cache_dir();
    if let Err(e) = std::fs::create_dir_all(&cache_dir) {
        eprintln!("[loof-core] icon cache unavailable ({e})");
    }

    // ONE bootstrap enumeration, shared between the dock state and the tracking: the seed's
    // icon extraction takes seconds when cold — two enumerations framing this delay
    // diverged precisely when apps open in a burst (session boot).
    let all = loof_winsys::taskbar_windows(&exclude_pids);
    crate::startup_phases::mark("windows_listed");
    let state = Arc::new(Mutex::new(loof_winsys::watch_trace::measure(
        "seed",
        || DockState::seed(&all, cache_dir),
    )));
    crate::startup_phases::mark("windows_ready");

    // `windows` is a **per-surface** topic: same windows, but the order and the
    // pinned apps of THIS dock. The producer replaces the memorized `latest` — it is always up to
    // date, so a dock's subscription (first launch as well as reconnection) replays it as is.
    publisher.register_surface_topic(dock::TOPIC_WINDOWS, {
        let state = state.clone();
        move |surface| state.lock().unwrap().snapshot_payload(surface.as_str())
    });
    eprintln!(
        "[loof-core] window-list: {} windows at startup",
        state.lock().unwrap().windows.len()
    );
    // Bootstrap emission: this thread starts BEFORE the WS server, but `DockState::seed` extracts
    // the icons of all windows — a dock may therefore have subscribed during the bootstrap,
    // when no producer was registered yet. Without a producer or a `latest`, its
    // `subscribe` received nothing; it is caught up here. (A dock subscribing afterwards sees the
    // producer.)
    publisher.publish_for_surfaces(dock::TOPIC_WINDOWS);

    // On-demand republication (`dock.reorder`, `dock.pin`): re-emits the topic for each
    // subscribed surface → a dock sees its pinning/reordering without waiting for a window event.
    if let Ok(mut republish) = REPUBLISH.write() {
        let publisher = publisher.clone();
        *republish = Some(Arc::new(move || {
            publisher.publish_for_surfaces(dock::TOPIC_WINDOWS)
        }));
    }

    let pubc = publisher.clone();
    let stop_context = context.clone();
    let heartbeat_context = context.clone();
    loof_winsys::watch::run(
        &exclude_pids,
        true,
        &all,
        move |ev| {
            loof_winsys::watch_trace::measure("· apply", || state.lock().unwrap().apply(ev));
            loof_winsys::watch_trace::measure("· publish", || {
                pubc.publish_for_surfaces(dock::TOPIC_WINDOWS)
            });
        },
        move || stop_context.is_stopping(),
        move || heartbeat_context.heartbeat(),
    );
    Ok(())
}

// ---- Pinned apps ----------------------------------------------
// Map `app_key → launch target`, frozen at startup from the config (`[dock] pinned`). The
// config is not hot-reloaded (out of v1, see transverse-config) → a `OnceLock` is enough and avoids
// passing a mutable state down to the command handler (free function, called by ws).

/// Map `app_key → launch target`. **Mutable since 2026-07-10**: hot pinning
/// (`dock.pin`) feeds it along the way. It was a `OnceLock` frozen at startup, back when
/// the pinned apps only came from the config, never hot-reloaded.
static PINNED_LAUNCH: LazyLock<RwLock<HashMap<String, LaunchTarget>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Pinned apps **per dock surface**, as the snapshot carries them. The launch
/// map, for its part, stays global: launching an app does not depend on the dock that asks.
static PINNED_ENTRIES: LazyLock<RwLock<HashMap<String, Vec<PinnedEntry>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// What the dock knows about an app **currently listed**: its exact identity, its icon, and the
/// **exe path of the window's process**.
///
/// `exe` is distinct from the `identity`: an app may carry an **AUMID** identity (Zen, Firefox
/// forks, packaged ones) while running from a classic exe (`zen.exe`). The jump list, for its part,
/// is keyed by this exe → without it, [`exe_for_app_key`] would not find the tasks file.
#[derive(Clone)]
struct KnownApp {
    identity: AppIdentity,
    icon: Option<String>,
    exe: Option<String>,
}

/// `app_key → exact identity`, fed by the window publisher at each window seen.
///
/// **Why**: `app_key` is a `group_key()`, hence **lowercase** — a faithful AUMID or exe path
/// cannot be rebuilt from it. To pin an app, its identity as it was resolved is needed,
/// not a reverse-engineering of its key.
static KNOWN_APPS: LazyLock<RwLock<HashMap<String, KnownApp>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Resolution of a pinned app. The identity and the target keep their historical semantics;
/// `icon_exe` additionally keeps the native path observed for the Win32 applications that publish
/// an AUMID without providing a usable `AppsFolder` entry when cold.
struct ResolvedPin {
    identity: AppIdentity,
    target: LaunchTarget,
    label: Option<String>,
    icon_exe: Option<String>,
    /// The executable's path was repaired to a neighbouring version folder
    /// ([`repair_versioned_exe`]): the key moved with the version, and with it the choices that
    /// belong to the application.
    repaired: bool,
}

/// Resolves a config pinned app into an identity (grouping key + matching), launch target,
/// label and icon source. AUMID takes priority over exe if both are given: the complementary exe
/// alters neither the matching nor the launch, it only completes the cold discovery.
/// `None` = empty entry (neither exe nor aumid).
///
/// **`.lnk` shortcut**: we **identify by the target** (the pointed exe, resolved through the shell)
/// so that the grouping key equals the open window's — the pinned app merges into it; but we
/// **launch the `.lnk`** (working dir, args, "run as" preserved). Unresolved target → fallback to
/// the `.lnk` path (the pinned app launches but does not merge — the behavior from before).
fn resolve_pin(p: &PinnedApp) -> Option<ResolvedPin> {
    let r = p.resolved();
    if let Some(aumid) = r.aumid.filter(|s| !s.is_empty()) {
        let icon_exe = r
            .exe
            .filter(|s| !s.is_empty())
            .map(|path| repair_versioned_exe(&path).unwrap_or(path));
        return Some(ResolvedPin {
            identity: AppIdentity::Aumid(aumid.clone()),
            target: LaunchTarget::Aumid(aumid),
            label: r.label,
            icon_exe,
            // The key is the AUMID: stable across versions.
            repaired: false,
        });
    }
    if let Some(path) = r.exe.filter(|s| !s.is_empty()) {
        let repaired = repair_versioned_exe(&path);
        let was_repaired = repaired.is_some();
        let path = repaired.unwrap_or(path);
        let identity_path = if is_lnk(&path) {
            launch::resolve_shortcut(&path).unwrap_or_else(|| path.clone())
        } else {
            path.clone()
        };
        // A Squirrel version is known by its launcher, as its windows are.
        let identity_path = loof_winsys::squirrel_launcher(&identity_path).unwrap_or(identity_path);
        return Some(ResolvedPin {
            identity: AppIdentity::Exe(identity_path),
            target: LaunchTarget::Path(path.clone()),
            label: r.label,
            icon_exe: Some(path),
            repaired: was_repaired,
        });
    }
    None
}

/// Repairs the path of a pinned app whose exe lives in a **versioned** folder.
///
/// Some applications reinstall themselves at each update into a neighboring folder — Discord goes
/// from `…\Discord\app-1.0.9244\Discord.exe` to `app-1.0.9248`. The persisted pinned app then
/// points to a path that no longer exists: neither icon nor launch, and the entry renders as the
/// label's first letter.
///
/// When the exact path is missing, we search the **grandparent** folder for a sibling carrying an
/// executable of the same name, and keep the most recently modified one. Nothing is guessed: if no
/// sibling carries this exe, the original path is kept and the failure stays visible.
fn repair_versioned_exe(path: &str) -> Option<String> {
    let original = Path::new(path);
    if original.exists() {
        return None;
    }
    let file_name = original.file_name()?;
    let grandparent = original.parent()?.parent()?;
    std::fs::read_dir(grandparent)
        .ok()?
        .flatten()
        .filter(|sibling| sibling.path().is_dir())
        .map(|sibling| sibling.path().join(file_name))
        .filter(|candidate| candidate.is_file())
        .max_by_key(|candidate| {
            std::fs::metadata(candidate)
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
        })
        .map(|repaired| repaired.to_string_lossy().into_owned())
}

/// Does the path designate a Windows shortcut (`.lnk`)? (case-insensitive extension.)
fn is_lnk(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
}

/// Display name that the **shell** knows for an AUMID identity ("Zen", "Prime Video").
///
/// Without it, [`default_label`] labels the pinned app with its raw AUMID: unreadable tooltip, and
/// absurd initial if the icon is missing. Requires COM (STA) — both callers run in such a
/// thread. `None` for an exe or an unregistered AUMID → the caller falls back to its default.
fn shell_label(identity: &AppIdentity) -> Option<String> {
    match identity {
        AppIdentity::Aumid(aumid) => launch::aumid_display_name(aumid),
        _ => None,
    }
}

/// Default display label: file name (without extension) for an exe, the AUMID otherwise.
fn default_label(identity: &AppIdentity) -> String {
    match identity {
        AppIdentity::Exe(p) => Path::new(p)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.clone()),
        AppIdentity::Aumid(a) => a.clone(),
        AppIdentity::Unknown => "?".to_string(),
    }
}

fn normalized_app_name(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn aumid_name_candidates(aumid: &str) -> HashSet<String> {
    aumid
        .split(|character: char| !character.is_alphanumeric())
        .map(normalized_app_name)
        // Short generic segments (`App`, architecture, suffixes) would produce too many false
        // positives. An exact and meaningful product name is enough for this conservative fallback.
        .filter(|candidate| candidate.len() >= 5)
        .collect()
}

fn collect_matching_shortcuts(
    directory: &Path,
    names: &HashSet<String>,
    targets: &mut HashMap<String, String>,
) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry
            .file_type()
            .is_ok_and(|file_type| file_type.is_dir() && !file_type.is_symlink())
        {
            collect_matching_shortcuts(&path, names, targets);
            continue;
        }
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !names.contains(&normalized_app_name(stem)) {
            continue;
        }
        let Some(target) = launch::resolve_shortcut(&path.to_string_lossy()) else {
            continue;
        };
        if Path::new(&target).is_file()
            && Path::new(&target)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        {
            targets.insert(target.to_lowercase(), target);
        }
    }
}

/// Carefully finds the executable of an old AUMID-only pin from the Start menu shortcuts.
/// A meaningful name must match exactly and all the matches must designate the same target;
/// an ambiguity abandons the fallback instead of choosing arbitrarily.
/// Assumes COM initialized by the caller to resolve the `.lnk`s.
fn discover_start_menu_icon_exe(aumid: &str) -> Option<String> {
    let names = aumid_name_candidates(aumid);
    if names.is_empty() {
        return None;
    }
    let mut roots = Vec::new();
    if let Some(roaming) = dirs::data_dir() {
        roots.push(roaming.join("Microsoft/Windows/Start Menu/Programs"));
    }
    if let Some(program_data) = std::env::var_os("ProgramData") {
        roots.push(PathBuf::from(program_data).join("Microsoft/Windows/Start Menu/Programs"));
    }
    let mut targets = HashMap::new();
    for root in roots {
        collect_matching_shortcuts(&root, &names, &mut targets);
    }
    (targets.len() == 1)
        .then(|| targets.into_values().next())
        .flatten()
}

fn cold_icon_exe(pin: &ResolvedPin) -> Option<String> {
    if pin.icon_exe.is_some() {
        return pin.icon_exe.clone();
    }
    let AppIdentity::Aumid(aumid) = &pin.identity else {
        return None;
    };
    let discovered = discover_start_menu_icon_exe(aumid);
    if let Some(exe) = &discovered {
        eprintln!("[loof-core] icon source found through the Start menu for {aumid}: {exe}");
    }
    discovered
}

/// Prepares the pinned apps: populates the launch map (`PINNED_LAUNCH`) and returns the **layout of
/// the dock surface** (`{ pinned: [{ app_key, label, icon }] }`) pushed to the UI at the handshake.
/// Icons are extracted (same sources as the windows — shell/exe or AppsFolder/AUMID) and put **in
/// the same cache** (key = `group_key`): a pinned app that is running shares its window's icon URL.
///
/// Shell extraction requires COM → run in a dedicated STA thread (like the publisher), for the
/// duration of a one-shot at startup.
/// Prepares the pinned apps of **all dock surfaces** in a single pass (COM/icons):
/// **global** launch map (union of the keys — launching is per app, not per surface) +
/// `{ pinned: [...] }` payload **per surface** (key = name), pushed to each one on its handshake.
pub fn init_pinned_multi(
    lists: Vec<(String, Vec<PinnedApp>)>,
    cache_dir: PathBuf,
) -> HashMap<String, Value> {
    let (map, payloads, entries_by_surface, aliases) = std::thread::spawn(move || {
        // SAFETY: COM (STA) init at the head of the thread; required by icon extraction through the
        // shell.
        let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED).ok();
        let _ = std::fs::create_dir_all(&cache_dir);
        let mut map = HashMap::new();
        let mut payloads = HashMap::new();
        let mut entries_by_surface: HashMap<String, Vec<PinnedEntry>> = HashMap::new();
        let aliases = own_aumid_aliases(lists.iter().flat_map(|(_, pinned)| pinned.iter()));
        for (surface, pinned) in &lists {
            let mut entries = Vec::new();
            for p in pinned {
                // launch map: union of all the docks
                match pinned_entry(p, &HashMap::new(), &cache_dir, &mut map) {
                    Some(entry) => entries.push(entry),
                    None => {
                        eprintln!("[loof-core] pinned app ignored (neither exe nor aumid): {p:?}")
                    }
                }
            }
            let json_entries: Vec<Value> = entries.iter().map(pin_entry_json).collect();
            payloads.insert(surface.clone(), json!({ "pinned": json_entries }));
            entries_by_surface.insert(surface.clone(), entries);
        }
        (map, payloads, entries_by_surface, aliases)
    })
    .join()
    .unwrap_or_else(|_| {
        (
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        )
    });
    // Before the window publisher lists any window: a window seen at startup groups under the
    // AUMID of its pin too.
    if let Ok(mut a) = AUMID_ALIASES.write() {
        *a = aliases;
    }

    eprintln!("[loof-core] {} pinned app(s) ready", map.len());
    if let Ok(mut m) = PINNED_LAUNCH.write() {
        *m = map;
    }
    if let Ok(mut e) = PINNED_ENTRIES.write() {
        *e = entries_by_surface;
    }
    publish_display_keys();
    payloads
}

/// Serializes a pinned app for the handshake payload (historical shape `{ app_key, label, icon }`).
fn pin_entry_json(e: &PinnedEntry) -> Value {
    let mut entry = json!({ "app_key": e.app_key, "label": e.label, "icon": e.icon });
    if let Some(kind) = &e.kind {
        entry["kind"] = json!(kind);
    }
    if !e.items.is_empty() {
        entry["items"] = e.items.iter().map(pin_entry_json).collect();
    }
    entry
}

/// Entry of a pinned item as the snapshot carries it, recording in `launch` the target of every
/// application in it. A group holds the entries of its items and is dropped when none
/// of them resolves. `known` spares a new extraction for an application that runs.
fn pinned_entry(
    pin: &PinnedApp,
    known: &HashMap<String, KnownApp>,
    cache_dir: &Path,
    launch: &mut HashMap<String, LaunchTarget>,
) -> Option<PinnedEntry> {
    if let PinnedApp::Group {
        group,
        label,
        items,
    } = pin
    {
        let items: Vec<PinnedEntry> = items
            .iter()
            .filter_map(|item| pinned_entry(item, known, cache_dir, launch))
            .collect();
        return (!items.is_empty()).then(|| PinnedEntry {
            app_key: pin_groups::group_key(group),
            label: label.clone().unwrap_or_else(|| "Group".to_owned()),
            icon: None,
            items,
            kind: None,
        });
    }
    let pin = resolve_pin(pin)?;
    let app_key = pin.identity.group_key();
    if pin.repaired {
        icon_contrast::adopt_repaired(&app_key);
    }
    let kind = pin_kind(&pin);
    // The icon of a running app is already known: no needless re-extraction.
    let icon = known
        .get(&app_key)
        .and_then(|k| k.icon.clone())
        .filter(|url| icon_file_exists(url, cache_dir))
        .or_else(|| {
            let icon_exe = cold_icon_exe(&pin);
            extract_icon_url(&pin.identity, icon_exe.as_deref(), cache_dir)
        });
    // Explicit label (config) > folder or document name > name known to the shell > default derived
    // from the identity.
    let label = pin
        .label
        .clone()
        .or_else(|| match (&pin.target, kind) {
            (LaunchTarget::Path(path), Some(_)) => Some(path_label(path)),
            _ => None,
        })
        .or_else(|| shell_label(&pin.identity))
        .unwrap_or_else(|| default_label(&pin.identity));
    launch.insert(app_key.clone(), pin.target);
    Some(PinnedEntry {
        app_key,
        label,
        icon,
        items: Vec::new(),
        kind: kind.map(str::to_owned),
    })
}

/// Extensions of the files that are applications to the Dock: they launch, and merge with their
/// windows. Any other file is a document.
const APPLICATION_EXTENSIONS: [&str; 7] = ["exe", "lnk", "com", "bat", "cmd", "url", "appref-ms"];

/// What the file system says a pinned path is: [`dock::KIND_FOLDER`] for a directory,
/// [`dock::KIND_FILE`] for a document, `None` for an application (an executable or a shortcut, or
/// anything that is not an absolute path, such as a legacy relative entry). Read at resolve time:
/// the pin itself stores nothing but the path, so an older core reads it as a plain pin.
fn path_kind(path: &str) -> Option<&'static str> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return None;
    }
    if path.is_dir() {
        return Some(dock::KIND_FOLDER);
    }
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension)
            if APPLICATION_EXTENSIONS
                .iter()
                .any(|application| application.eq_ignore_ascii_case(extension)) =>
        {
            None
        }
        Some(_) => Some(dock::KIND_FILE),
        None => path.is_file().then_some(dock::KIND_FILE),
    }
}

/// Kind of a resolved pin: only a launch by path can be a folder or a document.
fn pin_kind(pin: &ResolvedPin) -> Option<&'static str> {
    match &pin.target {
        LaunchTarget::Path(path) => path_kind(path),
        LaunchTarget::Aumid(_) => None,
    }
}

/// Label of a folder (its name) or of a document (its name, extension included, unlike an
/// executable's). A root such as `C:\` has no name: the path stands for it.
fn path_label(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

/// The applications of a list of entries: those of a group stand for it.
fn entry_applications(entries: &[PinnedEntry]) -> impl Iterator<Item = &PinnedEntry> {
    entries.iter().flat_map(|entry| {
        if entry.items.is_empty() {
            vec![entry]
        } else {
            entry.items.iter().collect()
        }
    })
}

/// Does the file behind an already memorized icon URL still exist?
///
/// A URL survives in memory (`KNOWN_APPS`, `PINNED_ENTRIES`) while its PNG may have disappeared
/// from the cache — purge, manual cleanup, naming scheme change. Republishing this URL as is
/// rendered the entry as the label's first letter, with no recourse. The cache being an
/// **optimization** and not a source of truth, the absence of the file must trigger a
/// new extraction.
pub(crate) fn icon_file_exists(url: &str, cache_dir: &Path) -> bool {
    url.rsplit('/')
        .next()
        .filter(|file| !file.is_empty())
        .is_some_and(|file| cache_dir.join(file).exists())
}

/// Declares to the icon cache the exact set of keys that are **displayed** — listed apps
/// ([`KNOWN_APPS`]) and pinned apps of **all** dock surfaces ([`PINNED_ENTRIES`]). Their PNGs
/// become exempt from the purge as long as they are displayed: the UI holds a URL to these files,
/// and a file purged from under its feet rendered as the label's first letter.
///
/// To be called after any mutation of either registry.
fn publish_display_keys() {
    let mut keys: HashSet<String> = HashSet::new();
    if let Ok(known) = KNOWN_APPS.read() {
        keys.extend(known.keys().cloned());
    }
    if let Ok(entries) = PINNED_ENTRIES.read() {
        keys.extend(
            entries
                .values()
                .flat_map(|entries| entry_applications(entries))
                .map(|e| e.app_key.clone()),
        );
    }
    icons::set_display_keys(&icon_cache_dir(), &keys);
}

/// Extracts (or finds in the cache) the icon URL of an identity. **Requires COM (STA)**.
pub(crate) fn extract_icon_url(
    identity: &AppIdentity,
    icon_exe: Option<&str>,
    cache_dir: &Path,
) -> Option<String> {
    let exe = icon_exe.map(str::to_owned).or_else(|| match identity {
        AppIdentity::Exe(path) => Some(path.clone()),
        _ => None,
    });
    icons::extract(0, identity, &exe, cache_dir)
        .png
        .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
        .map(|f| format!("https://{ICON_HOST}/{f}"))
}

/// Grouping key of a persisted pinned app (the one that makes it merge with its window).
fn pin_key(p: &PinnedApp) -> Option<String> {
    match p {
        PinnedApp::Group { group, .. } => Some(pin_groups::group_key(group)),
        _ => resolve_pin(p).map(|pin| pin.identity.group_key()),
    }
}

/// Exe path of an app to read its jump list: first a **known window**
/// (`KNOWN_APPS`, running app), otherwise a **pinned app** (`PINNED_LAUNCH`, `Path` target). `None`
/// for a packaged app (AUMID identity, no exe → jump list out of v1 scope).
fn exe_for_app_key(app_key: &str) -> Option<String> {
    if let Some(app) = KNOWN_APPS.read().ok().and_then(|k| k.get(app_key).cloned()) {
        // The process's **real exe** first (right even when the identity is an AUMID — Zen, Firefox
        // forks); failing that, an exe-type identity.
        if let Some(exe) = app.exe {
            return Some(exe);
        }
        if let AppIdentity::Exe(p) = app.identity {
            return Some(p);
        }
    }
    PINNED_LAUNCH
        .read()
        .ok()
        .and_then(|m| match m.get(app_key) {
            Some(LaunchTarget::Path(p)) => Some(p.clone()),
            _ => None,
        })
}

/// Persistable descriptor of a resolved identity. An AUMID is stored as is; an exe keeps its
/// **original path** (the one seen on the window), not the lowercase key.
fn pinned_app_of(known: &KnownApp) -> Option<PinnedApp> {
    match &known.identity {
        AppIdentity::Exe(path) => Some(PinnedApp::Path(path.clone())),
        AppIdentity::Aumid(aumid) => Some(PinnedApp::Detailed {
            exe: known.exe.clone(),
            aumid: Some(aumid.clone()),
            label: None,
            tentative: false,
        }),
        AppIdentity::Unknown => None,
    }
}

fn enrich_pin_descriptor(pin: &mut PinnedApp, aumid: &str, exe: &str) -> bool {
    let PinnedApp::Detailed {
        exe: pin_exe,
        aumid: Some(pin_aumid),
        ..
    } = pin
    else {
        return false;
    };
    if pin_exe.is_some() || !pin_aumid.eq_ignore_ascii_case(aumid) {
        return false;
    }
    *pin_exe = Some(exe.to_owned());
    true
}

/// Automatically completes an old AUMID-only pin as soon as a window reveals its real
/// executable. The current rendering immediately recovers the already extracted icon and the disk
/// state keeps the source for the next cold starts. It is deliberately based on the observed
/// identity, with no catalog or per-application rule.
fn enrich_pinned_source(app_key: &str, known: &KnownApp) {
    if let Some(icon) = &known.icon
        && let Ok(mut entries_by_surface) = PINNED_ENTRIES.write()
    {
        for entry in entries_by_surface.values_mut().flatten() {
            if entry.app_key == app_key {
                entry.icon = Some(icon.clone());
            }
            for item in &mut entry.items {
                if item.app_key == app_key {
                    item.icon = Some(icon.clone());
                }
            }
        }
    }

    let (AppIdentity::Aumid(aumid), Some(exe)) = (&known.identity, &known.exe) else {
        return;
    };
    for surface in pin_surfaces() {
        let Ok(store) = state_store(&surface) else {
            continue;
        };
        let needs_enrichment = store.snapshot().is_ok_and(|state| {
            pin_groups::leaves(&state.pinned).any(|pin| match pin {
                PinnedApp::Detailed {
                    exe: None,
                    aumid: Some(pin_aumid),
                    ..
                } => pin_aumid.eq_ignore_ascii_case(aumid),
                _ => false,
            })
        });
        if !needs_enrichment {
            continue;
        }
        if let Err(error) = store.mutate(|state| {
            for pin in pin_groups::leaves_mut(&mut state.pinned) {
                enrich_pin_descriptor(pin, aumid, exe);
            }
        }) {
            eprintln!(
                "[loof-core] icon source of pinned app {app_key} not persisted on {surface}: {error}"
            );
        }
    }
}

/// Pins or unpins an app **hot** **on the dock surface that asks**: persists into
/// that surface's state, updates the launch map, and **republishes** the snapshot so
/// that the dock sees it right away. The other docks keep their own pinned apps.
///
/// Pinning requires the app to be **known** (a listed window made it go through
/// [`to_dock_window`]): `app_key` alone does not allow rebuilding a faithful identity.
pub fn set_pinned(surface: &str, app_key: &str, pinned: bool) -> Result<(), String> {
    // A Bar that lists no application has no pinned state; a Popup menu cannot create one.
    if !is_pin_surface(surface) {
        return Err(format!("`{surface}` keeps no pinned applications"));
    }
    let store = state_store(surface).map_err(|error| format!("dock state unavailable: {error}"))?;
    if pinned
        && store
            .snapshot()
            .map_err(|error| format!("dock state unavailable: {error}"))
            .map(|state| {
                pin_groups::leaves(&state.pinned)
                    .any(|pin| pin_key(pin).as_deref() == Some(app_key))
            })?
    {
        return Ok(());
    }
    let entry = if pinned {
        let known = KNOWN_APPS
            .read()
            .ok()
            .and_then(|k| k.get(app_key).cloned())
            .ok_or_else(|| format!("app unknown to the dock: {app_key}"))?;
        Some(pinned_app_of(&known).ok_or_else(|| format!("identity cannot be pinned: {app_key}"))?)
    } else {
        None
    };
    write_pin(surface, app_key, entry)
}

/// Pins `entry` on `surface`, whatever its source: an application the Dock never listed comes from
/// the installed applications ([`crate::installed_apps`]).
pub(crate) fn pin_descriptor(surface: &str, entry: PinnedApp) -> Result<(), String> {
    let app_key = pin_key(&entry).ok_or("pin without executable nor AUMID")?;
    write_pin(surface, &app_key, Some(entry))
}

/// Pinned items of the Dock `surface`, groups included, in the order its list shows them: the
/// persisted order first, then the pins it does not rank yet.
pub(crate) fn pinned_tree(surface: &str) -> Vec<PinnedEntry> {
    let mut entries = PINNED_ENTRIES
        .read()
        .ok()
        .and_then(|entries| entries.get(surface).cloned())
        .unwrap_or_default();
    let order = order_of(surface);
    entries.sort_by_key(|entry| {
        order
            .iter()
            .position(|key| *key == entry.app_key)
            .unwrap_or(usize::MAX)
    });
    entries
}

/// Pinned applications of the Dock `surface`, in the order its list shows them. The applications
/// of a group stand at its rank.
pub(crate) fn pinned_entries(surface: &str) -> Vec<PinnedEntry> {
    entry_applications(&pinned_tree(surface)).cloned().collect()
}

/// Is `surface` a declared Dock, the only kind of surface that holds pinned applications?
pub(crate) fn is_dock_surface(surface: &str) -> bool {
    DOCK_SURFACES
        .read()
        .is_ok_and(|surfaces| surfaces.iter().any(|name| name == surface))
}

/// Identity under which a running application groups its windows, when one of them is listed:
/// the AUMID `aumid` if a window carries it, else the executable `exe` if a window groups under it.
pub(crate) fn observed_identity(aumid: &str, exe: Option<&str>) -> Option<AppIdentity> {
    let known = KNOWN_APPS.read().ok()?;
    let aumid_key = AppIdentity::Aumid(aumid.to_owned()).group_key();
    if let Some(app) = known.get(&aumid_key)
        && matches!(app.identity, AppIdentity::Aumid(_))
    {
        return Some(app.identity.clone());
    }
    let exe_key = AppIdentity::Exe(exe?.to_owned()).group_key();
    known
        .get(&exe_key)
        .filter(|app| matches!(app.identity, AppIdentity::Exe(_)))
        .map(|app| app.identity.clone())
}

/// Appends `entry`, whose key is `app_key`, to the pinned items. `false` when the list already
/// holds that key, at the top or inside a group: nothing changes.
fn append_pin(state: &mut TaskbarState, app_key: &str, entry: PinnedApp) -> bool {
    if pin_groups::leaves(&state.pinned).any(|pin| pin_key(pin).as_deref() == Some(app_key)) {
        return false;
    }
    state.pinned.push(entry);
    true
}

/// Adds (`Some`) or removes (`None`) the pin of `app_key` in `store`, the state of one surface.
/// Returns whether anything changed, then the pinned list and the order now persisted.
fn apply_pin(
    store: &StateStore<TaskbarState>,
    app_key: &str,
    entry: Option<PinnedApp>,
) -> Result<(bool, Vec<PinnedApp>, Vec<String>), String> {
    store
        .mutate(|state| {
            let changed = if let Some(entry) = entry {
                append_pin(state, app_key, entry)
            } else if pin_groups::is_group_key(app_key) {
                // A whole group, with everything in it.
                let before = state.pinned.len();
                state
                    .pinned
                    .retain(|pin| pin_key(pin).as_deref() != Some(app_key));
                state.order.retain(|key| key != app_key);
                state.pinned.len() != before
            } else {
                pin_groups::take(&mut state.pinned, &mut state.order, app_key, &pin_key).is_some()
            };
            (changed, state.pinned.clone(), state.order.clone())
        })
        .map_err(|e| format!("could not write the state: {e}"))
}

/// Adds (`Some`) or removes (`None`) the pin of `app_key` in the state of `surface`, then refreshes
/// the launch map and republishes.
fn write_pin(surface: &str, app_key: &str, entry: Option<PinnedApp>) -> Result<(), String> {
    let store = state_store(surface).map_err(|error| format!("dock state unavailable: {error}"))?;
    // The disk state is authoritative: the memory caches are only touched after a successful write
    // (same anti-loss invariant as the migration).
    let (changed, pins, order) = on_shell_thread(|| apply_pin(&store, app_key, entry))?;
    if !changed {
        return Ok(());
    }
    remember_order(surface, order);
    rebuild_pins(surface, &pins);
    republish();
    Ok(())
}

/// Applies `edit` to the pinned list and the order of `surface`, then refreshes the launch map and
/// republishes. Nothing changes when `edit` refuses.
fn edit_pins(
    surface: &str,
    edit: impl FnOnce(&mut TaskbarState) -> Result<(), String> + Send,
) -> Result<(), String> {
    let (pins, order) = edit_state(surface, edit)?;
    remember_order(surface, order);
    rebuild_pins(surface, &pins);
    republish();
    Ok(())
}

/// Runs `work` on a thread with COM initialized (STA). The key of a pinned shortcut is the key of
/// its target, which the shell resolves: an edit that finds a pin by key (group, unpin, reorder)
/// computes the keys on such a thread, as the Dock does when it lists the pins, whatever thread
/// the command arrived on.
fn on_shell_thread<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED).ok();
                work()
            })
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Applies `edit` to the persisted state of `surface`, on a thread where the keys of the pins can
/// be computed. Returns the pinned list and the order now persisted.
fn edit_state(
    surface: &str,
    edit: impl FnOnce(&mut TaskbarState) -> Result<(), String> + Send,
) -> Result<(Vec<PinnedApp>, Vec<String>), String> {
    let store = state_store(surface).map_err(|error| format!("dock state unavailable: {error}"))?;
    on_shell_thread(|| edit_store(&store, edit))
}

/// Applies `edit` to the state held by `store` and persists it; nothing changes when `edit`
/// refuses. Returns the pinned list and the order now persisted.
fn edit_store(
    store: &StateStore<TaskbarState>,
    edit: impl FnOnce(&mut TaskbarState) -> Result<(), String>,
) -> Result<(Vec<PinnedApp>, Vec<String>), String> {
    store
        .mutate(|state| {
            let mut next = state.clone();
            edit(&mut next)?;
            *state = next;
            Ok::<_, String>((state.pinned.clone(), state.order.clone()))
        })
        .map_err(|e| format!("could not write the state: {e}"))?
}

/// Descriptor to persist for a listed application that is not pinned yet.
fn known_descriptor(app_key: &str) -> Option<PinnedApp> {
    KNOWN_APPS.read().ok()?.get(app_key).and_then(pinned_app_of)
}

/// Groups the application `app_key` with the entry `onto` of the Dock `surface`: into
/// the group `onto`, or into a new group formed around the application `onto`. A running
/// application that is not pinned gets pinned on the way: a group is a pinned item.
pub fn group_pins(surface: &str, app_key: &str, onto: &str) -> Result<(), String> {
    let (fresh_item, fresh_onto) = (known_descriptor(app_key), known_descriptor(onto));
    edit_pins(surface, |state| {
        group_in(state, app_key, onto, fresh_item, fresh_onto)
    })
}

/// The edit behind [`group_pins`], on the state itself. `fresh_item` and `fresh_onto` describe the
/// application and its target when they are running without being pinned.
fn group_in(
    state: &mut TaskbarState,
    app_key: &str,
    onto: &str,
    fresh_item: Option<PinnedApp>,
    fresh_onto: Option<PinnedApp>,
) -> Result<(), String> {
    let item = pin_groups::take(&mut state.pinned, &mut state.order, app_key, &pin_key)
        .or(fresh_item)
        .ok_or_else(|| format!("app unknown to the dock: {app_key}"))?;
    pin_groups::join(
        &mut state.pinned,
        &mut state.order,
        item,
        app_key,
        onto,
        fresh_onto,
        &pin_key,
    )
    .map(|_| ())
}

/// Moves the application `app_key` out of its group, right after it.
pub fn ungroup_pin(surface: &str, app_key: &str) -> Result<(), String> {
    ungroup_pin_at(surface, app_key, None)
}

/// Moves the application `app_key` out of its group, next to the entry `place` names (before or
/// after it), or right after the group without one.
pub(crate) fn ungroup_pin_at(
    surface: &str,
    app_key: &str,
    place: Option<pin_groups::Place>,
) -> Result<(), String> {
    edit_pins(surface, |state| match place {
        Some(place) => pin_groups::leave_at(
            &mut state.pinned,
            &mut state.order,
            app_key,
            place,
            &pin_key,
        ),
        None => pin_groups::leave(&mut state.pinned, &mut state.order, app_key, &pin_key),
    })
}

/// The place a `dock.ungroup` asks for: at most one of `before` and `after`.
fn ungroup_place(request: &dock::UngroupRef) -> Result<Option<pin_groups::Place<'_>>, RpcError> {
    match (request.before.as_deref(), request.after.as_deref()) {
        (None, None) => Ok(None),
        (Some(key), None) => Ok(Some(pin_groups::Place::Before(key))),
        (None, Some(key)) => Ok(Some(pin_groups::Place::After(key))),
        (Some(_), Some(_)) => Err(RpcError {
            code: -32602,
            message: "invalid params: `before` and `after` are exclusive".to_owned(),
        }),
    }
}

/// Reorders the items of the group `group`.
pub fn reorder_group(surface: &str, group: &str, order: &[String]) -> Result<(), String> {
    edit_pins(surface, |state| {
        pin_groups::reorder(&mut state.pinned, group, order, &pin_key)
    })
}

/// Reorders the pinned items of the Dock `surface` (groups included) to follow `keys`, from a
/// caller that sees only those: the other keys of the persisted order, such as running
/// applications that are not pinned, keep their rank.
pub(crate) fn reorder_pinned(surface: &str, keys: &[String]) -> Result<(), String> {
    edit_pins(surface, |state| {
        let pinned: Vec<String> = state.pinned.iter().filter_map(pin_key).collect();
        state.order = pin_groups::reorder_top(&state.order, &pinned, keys);
        Ok(())
    })
}

/// Pins `entry` straight into the group `group` of the Dock `surface`, whatever its source; an
/// application the Dock already pins moves into the group.
pub(crate) fn pin_into_group(surface: &str, entry: PinnedApp, group: &str) -> Result<(), String> {
    edit_pins(surface, |state| join_pin(state, entry, group, None))
}

/// Puts `entry` in `state` together with the entry `onto`: into the group `onto`, or into a new
/// group formed around the application `onto` (`fresh_onto` describes it when it is not pinned
/// yet, as for a running application). An item the list already holds moves instead of being
/// pinned twice.
fn join_pin(
    state: &mut TaskbarState,
    entry: PinnedApp,
    onto: &str,
    fresh_onto: Option<PinnedApp>,
) -> Result<(), String> {
    let key = pin_key(&entry).ok_or("pin without executable nor AUMID")?;
    let item =
        pin_groups::take(&mut state.pinned, &mut state.order, &key, &pin_key).unwrap_or(entry);
    pin_groups::join(
        &mut state.pinned,
        &mut state.order,
        item,
        &key,
        onto,
        fresh_onto,
        &pin_key,
    )
    .map(|_| ())
}

/// Why a path could not be pinned.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PinPathError {
    /// The request is wrong: not a usable path, or not a Dock.
    Invalid(String),
    /// The request was fine and the pin failed.
    Failed(String),
}

impl PinPathError {
    pub(crate) fn into_rpc(self) -> RpcError {
        match self {
            Self::Invalid(message) => RpcError {
                code: -32602,
                message: format!("invalid params: {message}"),
            },
            Self::Failed(message) => RpcError {
                code: -32000,
                message,
            },
        }
    }
}

/// Longest path a pin takes, in characters.
const MAX_PIN_PATH: usize = 4096;

/// The pin for a path a user picked or dropped: an absolute path that exists, written as a plain
/// path pin so that an older core reads it too. The path is cleaned (surrounding quotes, `.` and
/// `..`, `/`, a trailing separator) so that two spellings of one path make one pin.
fn path_pin(path: &str) -> Result<PinnedApp, PinPathError> {
    use std::path::{Component, Prefix};
    let invalid = |message: &str| PinPathError::Invalid(message.to_owned());
    let path = path.trim();
    let path = path
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(path);
    if path.is_empty() || path.chars().count() > MAX_PIN_PATH || path.contains(['\0', '\n', '\r']) {
        return Err(invalid("not a usable path"));
    }
    let raw = Path::new(path);
    if !raw.is_absolute() {
        return Err(invalid("the path must be absolute"));
    }
    let mut clean = PathBuf::new();
    for component in raw.components() {
        match component {
            Component::Prefix(prefix)
                if prefix.kind().is_verbatim() || matches!(prefix.kind(), Prefix::DeviceNS(_)) =>
            {
                return Err(invalid("this form of path is not supported"));
            }
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            other => clean.push(other.as_os_str()),
        }
    }
    if !clean.exists() {
        return Err(invalid("the path does not exist"));
    }
    clean
        .into_os_string()
        .into_string()
        .map(PinnedApp::Path)
        .map_err(|_| invalid("the path is not Unicode"))
}

/// Pins the file or folder at `path` on the Dock `surface`. The path comes from the
/// user's own gesture (a drop on the Dock, the picker of Settings); it is checked here and never
/// travels back to a surface. Without `onto` it is appended to the pinned items, a path
/// already pinned staying as it is; with `onto` it joins that group, or forms one around that
/// application, as `dock.group` does.
pub(crate) fn pin_path(surface: &str, path: &str, onto: Option<&str>) -> Result<(), PinPathError> {
    if !is_dock_surface(surface) {
        return Err(PinPathError::Invalid(format!("`{surface}` is not a Dock")));
    }
    // A shortcut resolves to its target through the shell, which needs COM (STA): the keys of the
    // pins must be computed on such a thread, as the Dock does when it lists them.
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED).ok();
                let entry = path_pin(path)?;
                let pinned = match onto {
                    None => {
                        let key = pin_key(&entry)
                            .ok_or_else(|| PinPathError::Failed("path without a key".into()))?;
                        write_pin(surface, &key, Some(entry))
                    }
                    Some(onto) => {
                        let fresh_onto = known_descriptor(onto);
                        edit_pins(surface, |state| join_pin(state, entry, onto, fresh_onto))
                    }
                };
                pinned.map_err(PinPathError::Failed)
            })
            .join()
            .unwrap_or_else(|_| Err(PinPathError::Failed("pinning panicked".into())))
    })
}

/// Gives the group `group` of the Dock `surface` the label `label`.
pub(crate) fn rename_group(surface: &str, group: &str, label: &str) -> Result<(), String> {
    edit_pins(surface, |state| rename_in(state, group, label))
}

/// The edit behind [`rename_group`], on the state itself.
fn rename_in(state: &mut TaskbarState, group: &str, label: &str) -> Result<(), String> {
    pin_groups::rename(&mut state.pinned, group, label)
}

/// Longest label of a group, in characters.
pub(crate) const MAX_GROUP_LABEL: usize = 64;

/// The descriptor a tentative pin becomes once a window of `identity` is seen, `None` when that
/// window is not its application: the AUMID its shortcut declares is confirmed, or the windows
/// group under the executable and the pin follows them.
fn settled(pin: &PinnedApp, identity: &AppIdentity) -> Option<PinnedApp> {
    let PinnedApp::Detailed {
        exe: Some(exe),
        aumid: Some(aumid),
        label,
        tentative: true,
    } = pin
    else {
        return None;
    };
    let aumid = match identity {
        AppIdentity::Aumid(seen) if seen.to_lowercase() == aumid.to_lowercase() => {
            Some(aumid.clone())
        }
        AppIdentity::Exe(seen) if seen.to_lowercase() == exe.to_lowercase() => None,
        _ => return None,
    };
    Some(PinnedApp::Detailed {
        exe: Some(exe.clone()),
        aumid,
        label: label.clone(),
        tentative: false,
    })
}

/// Settles in `state` every tentative pin that `identity` resolves. A pin that changes key keeps
/// its rank in the persisted order, and yields to a pin that already held the new key.
#[cfg(test)]
fn settle_state(state: &mut TaskbarState, identity: &AppIdentity) -> bool {
    settle_state_moving(state, identity, &mut Vec::new())
}

/// [`settle_state`], noting in `moves` each `(old key, new key)` of a pin that changed key: what
/// belongs to the application, its icon contrast, follows it.
fn settle_state_moving(
    state: &mut TaskbarState,
    identity: &AppIdentity,
    moves: &mut Vec<(String, String)>,
) -> bool {
    rekey_state(state, |pin| settled(pin, identity), moves)
}

/// Replaces in `state` every pin `next` gives a new descriptor for. A pin that changes key keeps its
/// rank in the persisted order, and yields to a pin that already held the new key; `moves` notes
/// each `(old key, new key)`.
fn rekey_state(
    state: &mut TaskbarState,
    next: impl Fn(&PinnedApp) -> Option<PinnedApp>,
    moves: &mut Vec<(String, String)>,
) -> bool {
    let TaskbarState { pinned, order } = state;
    let mut changed = false;
    for pin in pin_groups::leaves_mut(pinned) {
        let Some(next) = next(pin) else {
            continue;
        };
        let (before, after) = (pin_key(pin), pin_key(&next));
        *pin = next;
        changed = true;
        if let (Some(before), Some(after)) = (before, after)
            && before != after
        {
            moves.push((before.clone(), after.clone()));
            for key in order.iter_mut() {
                if *key == before {
                    *key = after.clone();
                }
            }
        }
    }
    if changed {
        // One pin per application, the first in the list; a group emptied this way goes.
        let mut seen = HashSet::new();
        pinned.retain_mut(|pin| match pin {
            PinnedApp::Group { items, .. } => {
                items.retain(|item| pin_key(item).is_none_or(|key| seen.insert(key)));
                !items.is_empty()
            }
            other => pin_key(other).is_none_or(|key| seen.insert(key)),
        });
        pin_groups::dissolve_singles(pinned, order, &pin_key);
        let mut seen = HashSet::new();
        order.retain(|key| seen.insert(key.clone()));
    }
    changed
}

/// The descriptor a pin by executable becomes once a window of that executable shows the AUMID
/// `aumid`: the pin keeps its executable and its label and takes the AUMID, the key its
/// windows group under. `None` for any other pin, a group, a shortcut or a pin that has an AUMID.
fn adopted(pin: &PinnedApp, exe: &str, aumid: &str) -> Option<PinnedApp> {
    let (path, label) = match pin {
        PinnedApp::Path(path) => (path, None),
        PinnedApp::Detailed {
            exe: Some(path),
            aumid: None,
            label,
            tentative: false,
        } => (path, label.clone()),
        _ => return None,
    };
    if is_lnk(path) || pin_key(pin)? != AppIdentity::Exe(exe.to_owned()).group_key() {
        return None;
    }
    Some(PinnedApp::Detailed {
        exe: Some(path.clone()),
        aumid: Some(aumid.to_owned()),
        label,
        tentative: false,
    })
}

/// The AUMIDs that were checked and are not their executable's own (a profile, a web
/// application, a window that names itself): asked once each.
static FOREIGN_AUMIDS: LazyLock<Mutex<HashSet<(String, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// A window of the executable `exe` groups under the AUMID of `identity`: a pin of that
/// executable on any Dock takes the AUMID, so that the pin and its windows are one item — as long
/// as the AUMID is the application's own ([`own_shortcut`]). Called from the window publisher (COM
/// initialized).
fn adopt_aumid_pins(identity: &AppIdentity, exe: Option<&str>) {
    let (AppIdentity::Aumid(aumid), Some(exe)) = (identity, exe) else {
        return;
    };
    let surfaces: Vec<(String, Arc<StateStore<TaskbarState>>)> = pin_surfaces()
        .into_iter()
        .filter_map(|surface| state_store(&surface).ok().map(|store| (surface, store)))
        .filter(|(_, store)| {
            store.snapshot().is_ok_and(|state| {
                pin_groups::leaves(&state.pinned).any(|pin| adopted(pin, exe, aumid).is_some())
            })
        })
        .collect();
    if surfaces.is_empty() {
        return;
    }
    let asked = (aumid.to_lowercase(), exe.to_lowercase());
    let foreign = |set: &HashSet<(String, String)>| set.contains(&asked);
    if FOREIGN_AUMIDS.lock().is_ok_and(|set| foreign(&set)) {
        return;
    }
    if !own_aumid(aumid) {
        if let Ok(mut set) = FOREIGN_AUMIDS.lock() {
            set.insert(asked);
        }
        return;
    }
    for (surface, store) in surfaces {
        match store.mutate(|state| {
            let mut moves = Vec::new();
            rekey_state(state, |pin| adopted(pin, exe, aumid), &mut moves);
            (state.pinned.clone(), state.order.clone(), moves)
        }) {
            Ok((pins, order, moves)) => {
                icon_contrast::move_keys(&moves);
                remember_order(&surface, order);
                rebuild_pins(&surface, &pins);
            }
            Err(error) => eprintln!("[loof-core] pin not moved to its AUMID on {surface}: {error}"),
        }
    }
}

/// A window of `identity` is listed: every Dock settles its tentative pins of that application.
/// Called from the window publisher, whose next snapshot carries the result.
fn settle_tentative_pins(identity: &AppIdentity) {
    for surface in pin_surfaces() {
        let Ok(store) = state_store(&surface) else {
            continue;
        };
        let pending = store.snapshot().is_ok_and(|state| {
            state
                .pinned
                .iter()
                .any(|pin| settled(pin, identity).is_some())
        });
        if !pending {
            continue;
        }
        match store.mutate(|state| {
            let mut moves = Vec::new();
            settle_state_moving(state, identity, &mut moves);
            (state.pinned.clone(), state.order.clone(), moves)
        }) {
            Ok((pins, order, moves)) => {
                icon_contrast::move_keys(&moves);
                remember_order(&surface, order);
                rebuild_pins(&surface, &pins);
            }
            Err(error) => {
                eprintln!("[loof-core] tentative pin not settled on {surface}: {error}")
            }
        }
    }
}

/// A Bar that gains an `applications` Module without a restart keeps pinned applications
/// from then on, like one declared so at startup: its state is read, its pins resolved and the
/// windows published again. Nothing for a surface that already keeps them, nor for one that loses
/// the Module: its state stays for when it comes back.
pub(crate) fn ensure_bar_pins(surface: &str) {
    if is_pin_surface(surface) {
        return;
    }
    let pins = init_bar_taskbar_state(surface);
    rebuild_pins(surface, &pins);
    republish();
}

/// Brings the surfaces that keep pinned applications to a new set of surfaces, as a start of the
/// core would register them: every Dock of `docks`, standby ones included, and the
/// Bars of `bars` that list applications. One that goes is forgotten in memory, and its
/// `<surface>-taskbar.json` stays on disk for a surface of that name that comes back; one that comes
/// reads its own (a new Dock is given an empty one, as at startup). Returns the pinned applications of
/// each, for [`init_pinned_multi`].
pub(crate) fn reseat_pin_surfaces(
    docks: &[String],
    bars: &[String],
) -> Vec<(String, Vec<PinnedApp>)> {
    let kept = |name: &String| docks.contains(name) || bars.contains(name);
    if let Ok(mut registered) = DOCK_SURFACES.write() {
        registered.retain(|name| docks.contains(name));
    }
    if let Ok(mut registered) = BAR_SURFACES.write() {
        registered.retain(|name| bars.contains(name));
    }
    if let Ok(mut stores) = STATE_STORES.lock() {
        stores.retain(|name, _| kept(name));
    }
    if let Ok(mut orders) = ORDERS.write() {
        orders.retain(|name, _| kept(name));
    }
    let mut pins = Vec::new();
    for dock in docks {
        let pinned = if is_dock_surface(dock) {
            match load_state(dock) {
                Ok(state) => {
                    remember_order(dock, state.order);
                    state.pinned
                }
                Err(error) => {
                    eprintln!(
                        "[loof-core] pinned apps of the Dock {dock} unreadable, kept ({error})"
                    );
                    Vec::new()
                }
            }
        } else {
            // A Dock that `gloof.toml` gives pins to has them moved at the next start, which also
            // rewrites the file: here it starts from its own state.
            init_taskbar_state(dock, Vec::new(), false).0
        };
        pins.push((dock.clone(), pinned));
    }
    for bar in bars {
        pins.push((bar.clone(), init_bar_taskbar_state(bar)));
    }
    pins
}

/// A surface a Save renames keeps its pinned applications and their order: its
/// `<surface>-taskbar.json`, in `dir`, takes the new name. Never over a state the new name already
/// has (a surface of that name that went earlier comes back with its own), and nothing when the old
/// name has none. The stores of both names are forgotten, so that the next registration reads the
/// file where it now is. Returns whether the file moved.
pub(crate) fn carry_taskbar_state(dir: &Path, from: &str, to: &str) -> bool {
    let (old, new) = (
        dir.join(format!("{from}-taskbar.json")),
        dir.join(format!("{to}-taskbar.json")),
    );
    if !old.is_file() {
        return false;
    }
    if new.exists() {
        eprintln!(
            "[loof-core] {to} already has pinned applications: those of {from} stay in {}",
            old.display()
        );
        return false;
    }
    if let Err(error) = std::fs::rename(&old, &new) {
        eprintln!(
            "[loof-core] pinned applications of {from} not carried to {to} ({error}); they stay in {}",
            old.display()
        );
        return false;
    }
    if let Ok(mut stores) = STATE_STORES.lock() {
        stores.remove(from);
        stores.remove(to);
    }
    eprintln!("[loof-core] pinned applications of {from} carried to {to}");
    true
}

/// Rebuilds the pinned entries of `surface` **and** the launch map.
///
/// The map is the **union of the pinned apps of all docks** (and of the Bars that list
/// applications), re-read from disk: unpinning an app on one surface must not remove its launch
/// target as long as another one still carries it. The display entries, for their part, only
/// concern the touched surface.
///
/// Icon extraction requires COM → dedicated STA thread (pattern of [`init_pinned_multi`]).
fn rebuild_pins(surface: &str, pins: &[PinnedApp]) {
    let pins = pins.to_vec();
    let surface = surface.to_string();
    let cache_dir = icon_cache_dir();
    let known = KNOWN_APPS.read().map(|k| k.clone()).unwrap_or_default();
    // State of the OTHER docks, re-read from disk (that of `surface` has just been written →
    // `pins`).
    let others: Vec<Vec<PinnedApp>> = pin_surfaces()
        .into_iter()
        .filter(|s| *s != surface)
        .filter_map(|s| load_state(&s).ok().map(|state| state.pinned))
        .collect();

    let (map, entries, aliases) = std::thread::spawn(move || {
        // SAFETY: COM (STA) init at the head of the thread; required by icon extraction through the
        // shell.
        let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED).ok();
        let mut map = HashMap::new();
        let aliases = own_aumid_aliases(pins.iter().chain(others.iter().flatten()));
        let entries: Vec<PinnedEntry> = pins
            .iter()
            .filter_map(|p| pinned_entry(p, &known, &cache_dir, &mut map))
            .collect();
        // The pinned apps of the other docks do not need an icon: only their target counts here.
        for pins in &others {
            for p in pin_groups::leaves(pins) {
                if let Some(pin) = resolve_pin(p) {
                    map.insert(pin.identity.group_key(), pin.target);
                }
            }
        }
        (map, entries, aliases)
    })
    .join()
    .unwrap_or_else(|_| (HashMap::new(), Vec::new(), HashMap::new()));

    if let Ok(mut m) = PINNED_LAUNCH.write() {
        *m = map;
    }
    if let Ok(mut a) = AUMID_ALIASES.write() {
        *a = aliases;
    }
    if let Ok(mut e) = PINNED_ENTRIES.write() {
        e.insert(surface, entries);
    }
    publish_display_keys();
}

/// Executes a dock command (UI → core) and returns the JSON `result`, or a [`RpcError`].
///
/// `surface` = the **emitting** surface (deduced from the WS connection). The commands that touch
/// the state of a dock (`pin`, `reorder`) act on that dock, not on a "main" dock; those that act on
/// a window (`focus`, `close`…) ignore it.
///
/// Note: `focus` can block ~600 ms (bounded wait for the foreground) → called from the reader
/// thread, it delays the reading by as much (heartbeats included); without consequence at the 5 s
/// threshold. To be moved to a worker if needed.
pub fn handle_command(method: &str, params: &Value, surface: &str) -> Result<Value, RpcError> {
    use loof_ipc::dock::method as m;
    match method {
        m::FOCUS => {
            let target = window_target(params, surface)?;
            // A minimized window clicked from its icon comes out of it; the focus then
            // waits for the flight, and so does any focus asked behind it, to keep their order.
            let (sender, result) = std::sync::mpsc::channel();
            let at_once = loof_winsys::flight::restore(target, window_icon(params), move || {
                let result = commands::focus(target);
                if result == commands::FocusResult::Failed {
                    eprintln!("[loof-core] focus refused by Windows for window {target:#x}");
                }
                let _ = sender.send(result);
            });
            Ok(match result.try_recv() {
                Ok(res) if at_once => json!({ "focus": format!("{res:?}") }),
                _ => json!({ "focus": "Deferred" }),
            })
        }
        m::MINIMIZE => {
            // From an icon of the Applications module, the window flies into it.
            loof_winsys::flight::minimize(window_target(params, surface)?, window_icon(params));
            Ok(json!("ok"))
        }
        m::RESTORE => {
            commands::restore(window_target(params, surface)?);
            Ok(json!("ok"))
        }
        m::ICONS => {
            let icons: dock::IconsRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            set_surface_icons(surface, icons.icons);
            Ok(json!("ok"))
        }
        m::MAXIMIZE => {
            let action = commands::toggle_maximize(window_target(params, surface)?);
            Ok(json!({ "maximize": format!("{action:?}") }))
        }
        m::CLOSE => {
            commands::close(window_target(params, surface)?);
            Ok(json!("ok"))
        }
        m::LAUNCH => {
            let r: dock::LaunchRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            let target = PINNED_LAUNCH
                .read()
                .ok()
                .and_then(|m| m.get(&r.app_key).cloned());
            match target {
                Some(target) => launch::launch(&target)
                    .map(|()| json!("ok"))
                    .map_err(|message| RpcError {
                        code: -32000,
                        message,
                    }),
                None => Err(RpcError {
                    code: -32602,
                    message: format!("app_key is not pinned: {}", r.app_key),
                }),
            }
        }
        m::PIN => {
            let r: dock::PinRef = serde_json::from_value(params.clone()).map_err(|e| RpcError {
                code: -32602,
                message: format!("invalid params: {e}"),
            })?;
            set_pinned(surface, &r.app_key, r.pinned)
                .map(|()| json!("ok"))
                .map_err(|message| RpcError {
                    code: -32000,
                    message,
                })
        }
        m::REORDER => {
            let r: dock::ReorderRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            if let Some(group) = &r.group {
                return reorder_group(surface, group, &r.order)
                    .map(|()| json!("ok"))
                    .map_err(|message| RpcError {
                        code: -32000,
                        message,
                    });
            }
            save_order(surface, &r.order).map_err(|error| RpcError {
                code: -32000,
                message: format!("could not write the state: {error}"),
            })?;
            remember_order(surface, r.order.clone());
            republish();
            Ok(json!("ok"))
        }
        m::GROUP => {
            let r: dock::GroupRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            dock_only(surface, "groups")?;
            group_pins(surface, &r.app_key, &r.onto)
                .map(|()| json!("ok"))
                .map_err(|message| RpcError {
                    code: -32000,
                    message,
                })
        }
        m::UNGROUP => {
            let r: dock::UngroupRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            dock_only(surface, "groups")?;
            let place = ungroup_place(&r)?;
            ungroup_pin_at(surface, &r.app_key, place)
                .map(|()| json!("ok"))
                .map_err(|message| RpcError {
                    code: -32000,
                    message,
                })
        }
        m::RENAME => {
            let r: dock::RenameRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            dock_only(surface, "groups")?;
            if r.label.chars().count() > MAX_GROUP_LABEL {
                return Err(RpcError {
                    code: -32602,
                    message: format!("a label has {MAX_GROUP_LABEL} characters at most"),
                });
            }
            rename_group(surface, &r.app_key, &r.label)
                .map(|()| json!("ok"))
                .map_err(|message| RpcError {
                    code: -32000,
                    message,
                })
        }
        m::ICON_CONTRAST => {
            let r: dock::IconContrastRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            set_icon_contrast(&r.app_key, r.contrast)
                .map(|()| json!("ok"))
                .map_err(|(code, message)| RpcError { code, message })
        }
        m::JUMPLIST => {
            // Jump list tasks for the context menu: the core resolves the exe then
            // delegates the READING to the isolated helper — it never reads the jump
            // list itself.
            let r: dock::LaunchRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            let tasks = exe_for_app_key(&r.app_key)
                .map(|exe| issue_jump_tasks(surface, &r.app_key, crate::jumplist::read_tasks(&exe)))
                .unwrap_or_default();
            Ok(json!({ "tasks": tasks }))
        }
        m::JUMPLIST_EXEC => {
            let r: dock::JumpExecRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            let (path, args) = consume_action(surface, &r.action_id, ActionScope::JumpList)?;
            launch::launch_path_args(&path, &args)
                .map(|()| json!("ok"))
                .map_err(|message| RpcError {
                    code: -32000,
                    message,
                })
        }
        m::PIN_PATH => {
            let r: dock::PinPathRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            pin_path(surface, &r.path, r.onto.as_deref())
                .map(|()| json!("ok"))
                .map_err(PinPathError::into_rpc)
        }
        m::FOLDER => {
            // Read now, kept nowhere: no watcher, no cache after the answer.
            let r: dock::FolderRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            dock_only(surface, "folders")?;
            let dir = pinned_folder(surface, &r.app_key)?;
            let listing = folder_listing(surface, &r.app_key, &dir)?;
            Ok(serde_json::to_value(listing).expect("a listing always serializes"))
        }
        m::FOLDER_ICONS => {
            let r: dock::FolderIconsRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            dock_only(surface, "folders")?;
            Ok(serde_json::to_value(folder_icons(surface, &r.action_ids))
                .expect("icons always serialize"))
        }
        m::FOLDER_OPEN => {
            let r: dock::FolderOpenRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            let (path, args) = consume_action(surface, &r.action_id, ActionScope::Folder)?;
            launch::launch_path_args(&path, &args)
                .map(|()| json!("ok"))
                .map_err(|message| RpcError {
                    code: -32000,
                    message,
                })
        }
        m::PREVIEW_SHOW | m::PREVIEW_MOVE | m::PREVIEW_HIDE => Err(RpcError {
            code: -32601,
            message: format!("'{method}' is not implemented yet"),
        }),
        other => Err(RpcError {
            code: -32601,
            message: format!("unknown method '{other}'"),
        }),
    }
}

/// Does the core know an item of this key: a listed window, or a pin of any surface?
fn knows_app_key(app_key: &str) -> bool {
    KNOWN_APPS
        .read()
        .is_ok_and(|known| known.contains_key(app_key))
        || PINNED_LAUNCH
            .read()
            .is_ok_and(|pinned| pinned.contains_key(app_key))
        || PINNED_ENTRIES.read().is_ok_and(|entries| {
            entries
                .values()
                .any(|list| entry_applications(list).any(|entry| entry.app_key == app_key))
        })
}

/// Chooses the contrast of the icon of `app_key` (`dock.icon_contrast`): refused for the key
/// of unidentified windows, which all share it, for a group (it has no icon of its own) and for a
/// key the core knows neither from a window nor from a pin. `Auto` removes the choice. Written
/// atomically, then every surface is told by a new snapshot.
fn set_icon_contrast(app_key: &str, contrast: dock::IconContrast) -> Result<(), (i32, String)> {
    let invalid = |message: &str| (-32602, message.to_owned());
    if app_key == AppIdentity::Unknown.group_key() {
        return Err(invalid("windows of unknown identity share no icon choice"));
    }
    if pin_groups::is_group_key(app_key) {
        return Err(invalid("a group has no icon of its own"));
    }
    if !knows_app_key(app_key) {
        return Err(invalid("app_key is unknown to the dock"));
    }
    let changed = icon_contrast::set(app_key, contrast).map_err(|message| (-32000, message))?;
    if changed {
        republish();
    }
    Ok(())
}

/// Refuses a command that only a Dock supports (groups) when it reaches a Status bar through the
/// Popup link: a Bar pins plain applications and nothing else.
fn dock_only(surface: &str, what: &str) -> Result<(), RpcError> {
    if is_dock_surface(surface) {
        Ok(())
    } else {
        Err(RpcError {
            code: -32602,
            message: format!("`{surface}` is not a Dock: {what} are a Dock feature"),
        })
    }
}

fn apply_minimized(window: &mut DockWindow, minimized: bool) {
    window.minimized = minimized;
    if minimized {
        // Windows can keep returning the minimized HWND as foreground without focusing another
        // eligible taskbar window, so no later `Focused` event necessarily clears this bit. A
        // minimized dock item must be treated as unfocused; otherwise its next click asks to
        // minimize it again instead of restoring/focusing it.
        window.focused = false;
    }
}

/// Parses the params of a command targeting a window.
fn window_target(params: &Value, surface: &str) -> Result<i64, RpcError> {
    let reference: dock::WindowRef =
        serde_json::from_value(params.clone()).map_err(|e| RpcError {
            code: -32602,
            message: format!("invalid params: {e}"),
        })?;
    resolve_window_target(surface, reference.id)
}

/// Where each surface shows the icons of its windows (native ids, physical pixels), as it last
/// told.
static SURFACE_ICONS: LazyLock<Mutex<HashMap<String, Vec<WindowIcon>>>> =
    LazyLock::new(Mutex::default);

/// A window (native id) and one of its icons, physical pixels.
type WindowIcon = (i64, loof_winsys::flight::Rect);

/// The icons `surface` shows, replacing what it told before; the flights get those of every
/// surface. An id outside the surface's snapshot is ignored.
fn set_surface_icons(surface: &str, icons: Vec<dock::WindowIcons>) {
    let resolved: Vec<(i64, loof_winsys::flight::Rect)> = {
        let Ok(targets) = WINDOW_TARGETS.read() else {
            return;
        };
        let targets = &*targets;
        icons
            .iter()
            .flat_map(|shown| {
                let icon = shown.icon;
                let rect =
                    loof_winsys::flight::Rect::new(icon.left, icon.top, icon.right, icon.bottom);
                shown.windows.iter().filter_map(move |id| {
                    targets
                        .get(id)
                        .filter(|target| target.surfaces.contains(surface))
                        .map(|target| (target.native_id, rect))
                })
            })
            .collect()
    };
    let merged = {
        let mut all = SURFACE_ICONS.lock().unwrap_or_else(|e| e.into_inner());
        if all.get(surface) == Some(&resolved) {
            return;
        }
        if resolved.is_empty() {
            all.remove(surface);
        } else {
            all.insert(surface.to_owned(), resolved);
        }
        merge_icons(&all)
    };
    // A candidate session leaves the windows of the session in place alone.
    if crate::candidate::owns_system_effects() {
        loof_winsys::flight::set_icons(merged);
    }
}

/// The icons of every surface by window, the surfaces in the order of their names.
fn merge_icons(
    all: &HashMap<String, Vec<(i64, loof_winsys::flight::Rect)>>,
) -> HashMap<i64, Vec<loof_winsys::flight::Rect>> {
    let mut surfaces: Vec<_> = all.iter().collect();
    surfaces.sort_by(|a, b| a.0.cmp(b.0));
    let mut merged: HashMap<i64, Vec<loof_winsys::flight::Rect>> = HashMap::new();
    for (_, icons) in surfaces {
        for (window, rect) in icons {
            merged.entry(*window).or_default().push(*rect);
        }
    }
    merged
}

/// A surface went away: its icons no longer receive windows.
pub fn forget_icons(surface: &str) {
    set_surface_icons(surface, Vec::new());
}

/// The icon a window command was given from, if any.
fn window_icon(params: &Value) -> Option<loof_winsys::flight::Rect> {
    let reference: dock::WindowRef = serde_json::from_value(params.clone()).ok()?;
    reference
        .icon
        .map(|icon| loof_winsys::flight::Rect::new(icon.left, icon.top, icon.right, icon.bottom))
}

/// Builds the `ToUi` response of a command (success or error).
pub fn command_response(id: u64, outcome: Result<Value, RpcError>) -> ToUi {
    match outcome {
        Ok(result) => ToUi::ok(id, result),
        Err(e) => ToUi::err(id, e.code, e.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PinnedApp;

    #[test]
    fn the_icons_of_every_surface_reach_the_flights() {
        use loof_winsys::flight::Rect;
        let dock = Rect::new(1200, 1380, 1248, 1428);
        let main_dock = Rect::new(-1000, 1030, -952, 1078);
        let bar = Rect::new(300, 4, 324, 28);
        let all = HashMap::from([
            ("main_dock".to_owned(), vec![(7, main_dock), (9, main_dock)]),
            ("dock".to_owned(), vec![(7, dock)]),
            ("bar".to_owned(), vec![(7, bar)]),
        ]);
        let merged = merge_icons(&all);
        // A window shown by several surfaces has all their icons, in a stable order.
        assert_eq!(merged[&7], vec![bar, dock, main_dock]);
        assert_eq!(merged[&9], vec![main_dock]);
        assert_eq!(merged.len(), 2);
    }

    fn outcome(source: &'static str, file: &str) -> icons::IconOutcome {
        icons::IconOutcome {
            source,
            size: (256, 256),
            png: Some(PathBuf::from(format!("C:/cache/{file}"))),
        }
    }

    #[test]
    fn a_second_window_of_the_same_application_reuses_its_icon() {
        let mut memo = HashMap::new();
        let key = ("app".to_owned(), Some("C:/app.exe".to_owned()));
        let first = memoized_icon(&mut memo, key.clone(), || outcome("shell-exe", "app.png"));
        assert_eq!(first.as_deref(), Some("https://loof.icons/app.png"));
        let second = memoized_icon(&mut memo, key, || panic!("extracted again"));
        assert_eq!(second, first);
    }

    #[test]
    fn a_window_s_own_icon_is_extracted_for_each_window() {
        let mut memo = HashMap::new();
        let key = ("app".to_owned(), None);
        memoized_icon(&mut memo, key.clone(), || outcome("wm-geticon", "a.png"));
        let second = memoized_icon(&mut memo, key, || outcome("wm-geticon", "b.png"));
        assert_eq!(second.as_deref(), Some("https://loof.icons/b.png"));
    }

    #[test]
    fn another_exe_under_the_same_key_gets_its_own_icon() {
        let mut memo = HashMap::new();
        memoized_icon(&mut memo, ("app".into(), Some("a.exe".into())), || {
            outcome("uwp", "a.png")
        });
        let other = memoized_icon(&mut memo, ("app".into(), Some("b.exe".into())), || {
            outcome("uwp", "b.png")
        });
        assert_eq!(other.as_deref(), Some("https://loof.icons/b.png"));
    }

    #[test]
    fn minimizing_clears_stale_focus_so_the_next_click_restores() {
        let mut window = DockWindow {
            id: 1,
            app_key: "example".into(),
            title: "Example".into(),
            icon: None,
            minimized: false,
            maximized: false,
            focused: true,
            on_monitor: None,
        };

        apply_minimized(&mut window, true);
        assert!(window.minimized);
        assert!(!window.focused);

        apply_minimized(&mut window, false);
        assert!(!window.minimized);
        assert!(!window.focused);
    }

    #[test]
    fn window_state_clears_ineligible_focus_and_tracks_maximize_changes() {
        let window = DockWindow {
            id: 1,
            app_key: "example".into(),
            title: "Example".into(),
            icon: None,
            minimized: false,
            maximized: false,
            focused: true,
            on_monitor: None,
        };
        let mut state = DockState {
            windows: HashMap::from([(99, window)]),
            monitors: HashMap::new(),
            cache_dir: PathBuf::new(),
        };
        state.apply(WindowEvent::FocusCleared);
        assert!(!state.windows[&99].focused);
        state.apply(WindowEvent::Maximized {
            id: 99,
            maximized: true,
        });
        assert!(state.windows[&99].maximized);
    }

    /// A window listed again under the same handle takes a new id, and the former one leaves
    /// the targets, which otherwise kept one entry per relisting for as long as the core ran.
    #[test]
    fn a_window_listed_again_leaves_one_target() {
        let exe = "C:\\loof-test-714\\relisted.exe".to_owned();
        let identity = AppIdentity::Exe(exe.clone());
        let icon = format!("https://{ICON_HOST}/relisted.png");
        // The icon is known: no extraction runs.
        SESSION_ICONS
            .lock()
            .unwrap()
            .insert((identity.group_key(), Some(exe.clone())), icon);
        let info = WindowInfo {
            id: 0x7140_0001,
            pid: 7140,
            process_started: 1,
            title: "Relisted".into(),
            class: "Test".into(),
            exe: Some(exe),
            identity,
            minimized: false,
            maximized: false,
            focused: false,
            monitor: String::new(),
            decision: loof_winsys::Decision::Include,
        };
        let mut state = DockState {
            windows: HashMap::new(),
            monitors: HashMap::new(),
            cache_dir: PathBuf::new(),
        };
        let mut ids = Vec::new();
        for _ in 0..3 {
            state.apply(WindowEvent::Added(info.clone()));
            ids.push(state.windows[&info.id].id);
        }
        let targets = WINDOW_TARGETS.read().unwrap();
        assert!(targets.contains_key(&ids[2]));
        assert!(!targets.contains_key(&ids[0]) && !targets.contains_key(&ids[1]));
        drop(targets);
        state.apply(WindowEvent::Removed {
            id: info.id,
            title: info.title.clone(),
        });
        assert!(!WINDOW_TARGETS.read().unwrap().contains_key(&ids[2]));
    }

    #[test]
    fn is_lnk_detects_shortcut_extension() {
        assert!(is_lnk("C:\\x\\Foo.lnk"));
        assert!(is_lnk("C:\\x\\foo.LNK"));
        assert!(!is_lnk("C:\\x\\foo.exe"));
        assert!(!is_lnk("C:\\x\\foo"));
    }

    #[test]
    fn aumid_icon_discovery_uses_only_significant_exact_name_segments() {
        let names = aumid_name_candidates("Vendor.TaskSlinger_x64!App");
        assert!(names.contains("vendor"));
        assert!(names.contains("taskslinger"));
        assert!(!names.contains("x64"));
        assert!(!names.contains("app"));
        assert!(!names.contains("tasks"));
    }

    #[test]
    fn resolve_pin_aumid_wins_and_maps_to_aumid_target() {
        let p = PinnedApp::Detailed {
            exe: Some("C:\\Tools\\app.exe".into()),
            aumid: Some("App_x!App".into()),
            label: Some("A".into()),
            tentative: false,
        };
        let pin = resolve_pin(&p).unwrap();
        assert_eq!(pin.identity, AppIdentity::Aumid("App_x!App".into()));
        assert_eq!(pin.target, LaunchTarget::Aumid("App_x!App".into()));
        assert_eq!(pin.label.as_deref(), Some("A"));
        assert_eq!(pin.icon_exe.as_deref(), Some("C:\\Tools\\app.exe"));
    }

    #[test]
    fn resolve_pin_plain_exe_identity_equals_launch_path() {
        let p = PinnedApp::Path("C:\\Tools\\zed.exe".into());
        let pin = resolve_pin(&p).unwrap();
        assert_eq!(pin.identity, AppIdentity::Exe("C:\\Tools\\zed.exe".into()));
        assert_eq!(pin.target, LaunchTarget::Path("C:\\Tools\\zed.exe".into()));
    }

    #[test]
    fn pinned_aumid_keeps_observed_exe_as_cold_icon_source() {
        let known = KnownApp {
            identity: AppIdentity::Aumid("Vendor.Product!App".into()),
            icon: Some("https://loof.icons/app.png".into()),
            exe: Some("C:\\Tools\\product.exe".into()),
        };
        assert_eq!(
            pinned_app_of(&known),
            Some(PinnedApp::Detailed {
                exe: Some("C:\\Tools\\product.exe".into()),
                aumid: Some("Vendor.Product!App".into()),
                label: None,
                tentative: false,
            })
        );
    }

    #[test]
    fn legacy_aumid_pin_is_enriched_without_changing_identity() {
        let mut pin = PinnedApp::Detailed {
            exe: None,
            aumid: Some("Vendor.Product!App".into()),
            label: Some("Product".into()),
            tentative: false,
        };
        assert!(enrich_pin_descriptor(
            &mut pin,
            "vendor.product!app",
            "C:\\Tools\\product.exe",
        ));
        assert_eq!(
            pin,
            PinnedApp::Detailed {
                exe: Some("C:\\Tools\\product.exe".into()),
                aumid: Some("Vendor.Product!App".into()),
                label: Some("Product".into()),
                tentative: false,
            }
        );
    }

    fn tentative_pin(exe: &str, aumid: &str) -> PinnedApp {
        PinnedApp::Detailed {
            exe: Some(exe.into()),
            aumid: Some(aumid.into()),
            label: Some("Editor".into()),
            tentative: true,
        }
    }

    #[test]
    fn a_tentative_pin_follows_the_first_window_of_its_application() {
        let exe = "C:\\Tools\\Editor\\editor.exe";
        let pin = tentative_pin(exe, "Vendor.Editor");
        // Its windows carry the AUMID the shortcut declares: confirmed as is.
        let by_aumid = settled(&pin, &AppIdentity::Aumid("vendor.editor".into())).unwrap();
        assert_eq!(
            resolve_pin(&by_aumid).unwrap().identity,
            AppIdentity::Aumid("Vendor.Editor".into())
        );
        // Its windows group under the executable: the pin joins them, and launches that executable.
        let by_exe = settled(&pin, &AppIdentity::Exe(exe.to_uppercase())).unwrap();
        let resolved = resolve_pin(&by_exe).unwrap();
        assert_eq!(resolved.identity, AppIdentity::Exe(exe.into()));
        assert_eq!(resolved.target, LaunchTarget::Path(exe.into()));
        assert_eq!(resolved.label.as_deref(), Some("Editor"));
        for settled_pin in [&by_aumid, &by_exe] {
            assert!(matches!(
                settled_pin,
                PinnedApp::Detailed {
                    tentative: false,
                    ..
                }
            ));
        }
        // Another application, or a pin that is not tentative: untouched.
        assert_eq!(
            settled(&pin, &AppIdentity::Exe("C:\\Tools\\other.exe".into())),
            None
        );
        assert_eq!(settled(&by_aumid, &AppIdentity::Exe(exe.into())), None);
        assert_eq!(
            settled(&PinnedApp::Path(exe.into()), &AppIdentity::Exe(exe.into())),
            None
        );
    }

    #[test]
    fn a_pin_by_executable_takes_the_aumid_its_windows_show() {
        let exe = r"C:\Users\me\AppData\Local\Programs\Arke\arke.exe";
        let mut state = TaskbarState {
            pinned: vec![
                PinnedApp::Path(r"C:\Tools\first.exe".into()),
                PinnedApp::Path(exe.into()),
            ],
            order: vec![r"c:\tools\first.exe".into(), exe.to_lowercase()],
        };
        let mut moves = Vec::new();
        assert!(rekey_state(
            &mut state,
            |pin| adopted(pin, &exe.to_uppercase(), "Koimsurai.Arke"),
            &mut moves
        ));
        // The pin keeps its rank and its executable, and groups with the windows under the AUMID;
        // it launches through the AUMID, as the Start menu does.
        assert_eq!(
            state.order,
            [
                r"c:\tools\first.exe".to_owned(),
                "koimsurai.arke".to_owned()
            ]
        );
        let resolved = resolve_pin(&state.pinned[1]).unwrap();
        assert_eq!(
            resolved.identity,
            AppIdentity::Aumid("Koimsurai.Arke".into())
        );
        assert_eq!(resolved.icon_exe.as_deref(), Some(exe));
        assert_eq!(moves, [(exe.to_lowercase(), "koimsurai.arke".to_owned())]);
        // Done once: a pin that has its AUMID, another executable, a shortcut, a group: untouched.
        assert_eq!(adopted(&state.pinned[1], exe, "Other.Id"), None);
        assert_eq!(adopted(&state.pinned[0], exe, "Koimsurai.Arke"), None);
        assert_eq!(
            adopted(
                &PinnedApp::Path(r"C:\x\arke.lnk".into()),
                exe,
                "Koimsurai.Arke"
            ),
            None
        );
    }

    #[test]
    fn an_aumid_is_the_application_s_own_when_its_shortcut_passes_no_argument() {
        // The executable itself (Arke) or a launcher of its own (Argus).
        assert!(own_shortcut(Some((
            r"C:\Programs\Arke\arke.exe".into(),
            false
        ))));
        assert!(own_shortcut(Some((
            r"C:\Program Files\Argus\argus.exe".into(),
            false
        ))));
        // A browser profile or a web application, or no shortcut at all.
        assert!(!own_shortcut(Some((
            r"C:\Chrome\chrome_proxy.exe".into(),
            true
        ))));
        assert!(!own_shortcut(None));
    }

    #[test]
    fn a_pin_holding_an_executable_and_its_aumid_names_the_alias() {
        let exe = r"C:\Programs\Arke\arke.exe";
        let pin = PinnedApp::Detailed {
            exe: Some(exe.into()),
            aumid: Some("Koimsurai.Arke".into()),
            label: None,
            tentative: false,
        };
        assert_eq!(
            aumid_alias(&pin),
            Some((exe.to_lowercase(), "Koimsurai.Arke".to_owned()))
        );
        // A pin by one of the two, a tentative pin, a shortcut: no alias.
        assert_eq!(aumid_alias(&PinnedApp::Path(exe.into())), None);
        assert_eq!(aumid_alias(&tentative_pin(exe, "Koimsurai.Arke")), None);
        let shortcut = PinnedApp::Detailed {
            exe: Some(r"C:\x\arke.lnk".into()),
            aumid: Some("Koimsurai.Arke".into()),
            label: None,
            tentative: false,
        };
        assert_eq!(aumid_alias(&shortcut), None);
        // Without an alias, a window keeps the identity it shows.
        let shown = AppIdentity::Exe(r"C:\Nowhere\none.exe".into());
        assert_eq!(grouping_identity(&shown), shown);
    }

    #[test]
    fn a_settled_pin_keeps_its_rank_and_yields_to_an_existing_one() {
        let exe = "C:\\Tools\\Editor\\editor.exe";
        let mut state = TaskbarState {
            pinned: vec![
                PinnedApp::Path("C:\\Tools\\first.exe".into()),
                tentative_pin(exe, "Vendor.Editor"),
                PinnedApp::Path(exe.into()),
            ],
            order: vec![
                "vendor.editor".into(),
                "c:\\tools\\first.exe".into(),
                exe.to_lowercase(),
            ],
        };
        assert!(!settle_state(
            &mut state,
            &AppIdentity::Exe("C:\\Tools\\first.exe".into())
        ));
        assert!(settle_state(&mut state, &AppIdentity::Exe(exe.into())));
        // The tentative pin took the executable's key, at its own rank; the older pin of the same
        // executable is dropped rather than shown twice.
        assert_eq!(
            state.order,
            [exe.to_lowercase(), "c:\\tools\\first.exe".to_owned()]
        );
        assert_eq!(state.pinned.len(), 2);
        assert_eq!(
            pin_key(&state.pinned[1]).as_deref(),
            Some(exe.to_lowercase().as_str())
        );
        assert!(!settle_state(&mut state, &AppIdentity::Exe(exe.into())));
    }

    #[test]
    fn a_tentative_pin_is_written_with_its_flag_and_others_keep_their_shape() {
        let tentative = tentative_pin("C:\\a.exe", "Vendor.A");
        let text = serde_json::to_string(&tentative).unwrap();
        assert!(text.contains("\"tentative\":true"));
        assert_eq!(serde_json::from_str::<PinnedApp>(&text).unwrap(), tentative);
        let plain = PinnedApp::Detailed {
            exe: None,
            aumid: Some("Vendor.A".into()),
            label: None,
            tentative: false,
        };
        assert!(!serde_json::to_string(&plain).unwrap().contains("tentative"));
        assert_eq!(
            serde_json::from_str::<PinnedApp>(r#"{"aumid":"Vendor.A"}"#).unwrap(),
            plain
        );
    }

    #[test]
    fn a_group_is_read_before_the_detailed_form_and_keys_as_a_group() {
        let text = r#"["C:\\a.exe", {"group":"1","label":"Work","items":[{"aumid":"Vendor.A"},"C:\\b.exe"]}, {"aumid":"Vendor.C"}]"#;
        let pins: Vec<PinnedApp> = serde_json::from_str(text).unwrap();
        assert!(matches!(pins[0], PinnedApp::Path(_)));
        let PinnedApp::Group {
            group,
            label,
            items,
        } = &pins[1]
        else {
            panic!("a group: {:?}", pins[1]);
        };
        assert_eq!(
            (group.as_str(), label.as_deref(), items.len()),
            ("1", Some("Work"), 2)
        );
        assert!(matches!(pins[2], PinnedApp::Detailed { .. }));
        assert_eq!(pin_key(&pins[1]).as_deref(), Some("group:1"));
        assert!(
            resolve_pin(&pins[1]).is_none(),
            "a group launches nothing itself"
        );
        // Written back in the same shape.
        assert_eq!(
            serde_json::from_str::<Vec<PinnedApp>>(&serde_json::to_string(&pins).unwrap()).unwrap(),
            pins
        );
    }

    #[test]
    fn a_tentative_pin_settles_inside_its_group_too() {
        let exe = "C:\\Tools\\Editor\\editor.exe";
        let mut state = TaskbarState {
            pinned: vec![PinnedApp::Group {
                group: "1".into(),
                label: None,
                items: vec![
                    tentative_pin(exe, "Vendor.Editor"),
                    PinnedApp::Path("C:\\Tools\\other.exe".into()),
                ],
            }],
            order: vec!["group:1".into()],
        };
        assert!(settle_state(&mut state, &AppIdentity::Exe(exe.into())));
        let PinnedApp::Group { items, .. } = &state.pinned[0] else {
            panic!("still a group");
        };
        assert_eq!(
            pin_key(&items[0]).as_deref(),
            Some(exe.to_lowercase().as_str())
        );
        assert_eq!(state.order, ["group:1"]);
    }

    /// A **nonexistent** `.lnk` does not resolve → identity = `.lnk` path (fallback: launches but
    /// does not merge), launch = the `.lnk`. (The resolved case is covered by winsys's round-trip.)
    #[test]
    fn resolve_pin_unresolvable_lnk_falls_back_to_lnk_path() {
        let lnk = "C:\\nope\\does-not-exist.lnk";
        let pin = resolve_pin(&PinnedApp::Path(lnk.into())).unwrap();
        assert_eq!(pin.identity, AppIdentity::Exe(lnk.into()));
        assert_eq!(pin.target, LaunchTarget::Path(lnk.into()));
    }

    #[test]
    fn resolve_pin_empty_is_none() {
        let p = PinnedApp::Detailed {
            exe: None,
            aumid: None,
            label: None,
            tentative: false,
        };
        assert!(resolve_pin(&p).is_none());
    }

    #[test]
    fn jump_actions_are_opaque_surface_bound_and_one_shot() {
        let tasks = issue_jump_tasks(
            "dock-test-a",
            "app-test-a",
            vec![dock::RawJumpTask {
                label: Some("Open".into()),
                path: Some("C:\\Program Files\\App\\app.exe".into()),
                args: "--new-window".into(),
                icon: None,
                separator: false,
            }],
        );
        let action_id = tasks[0].action_id.as_deref().unwrap();
        assert!(!action_id.contains("app.exe"));
        assert_eq!(
            consume_action("dock-test-b", action_id, ActionScope::JumpList)
                .unwrap_err()
                .code,
            -32003
        );
        assert_eq!(
            consume_action("dock-test-a", action_id, ActionScope::JumpList).unwrap(),
            (
                "C:\\Program Files\\App\\app.exe".into(),
                "--new-window".into()
            )
        );
        assert_eq!(
            consume_action("dock-test-a", action_id, ActionScope::JumpList)
                .unwrap_err()
                .code,
            -32004
        );
    }

    #[test]
    fn window_targets_are_surface_scoped_before_native_revalidation() {
        let id = allocate_window_id();
        WINDOW_TARGETS.write().unwrap().insert(
            id,
            WindowTarget {
                native_id: 123,
                pid: 456,
                process_started: 789,
                surfaces: HashSet::from(["dock-test-owner".into()]),
            },
        );
        assert_eq!(
            resolve_window_target("dock-test-other", id)
                .unwrap_err()
                .code,
            -32003
        );
        unregister_window_target(id);
        assert_eq!(
            resolve_window_target("dock-test-owner", id)
                .unwrap_err()
                .code,
            -32004
        );
    }

    #[test]
    fn preview_resolver_rejects_bad_bearers_and_oversized_batches_before_native_lookup() {
        let bad_bearer = serde_json::to_vec(&serde_json::json!({
            "token": "wrong",
            "surface": "dock-test",
            "ids": [1]
        }))
        .unwrap();
        let response = resolve_preview_request(&bad_bearer, "expected");
        assert!(response.ids.is_none());
        assert_eq!(response.error, Some("denied"));

        let oversized = serde_json::to_vec(&serde_json::json!({
            "token": "expected",
            "surface": "dock-test",
            "ids": vec![1; MAX_PREVIEW_IDS + 1]
        }))
        .unwrap();
        let response = resolve_preview_request(&oversized, "expected");
        assert!(response.ids.is_none());
        assert_eq!(response.error, Some("denied"));
    }

    #[test]
    fn preview_resolver_connection_permits_are_bounded_and_released() {
        let active = Arc::new(AtomicUsize::new(0));
        let permits: Vec<_> = (0..MAX_PREVIEW_RESOLVER_CONNECTIONS)
            .map(|_| acquire_preview_resolver(&active).unwrap())
            .collect();
        assert!(acquire_preview_resolver(&active).is_none());
        drop(permits);
        assert!(acquire_preview_resolver(&active).is_some());
    }
}

#[cfg(test)]
mod icon_recovery_tests {
    use super::*;

    #[test]
    fn icon_url_is_invalid_once_its_file_is_gone() {
        let dir = std::env::temp_dir().join(format!("loof-icon-url-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp cache dir");
        let png = dir.join("abcdef.png");
        std::fs::write(&png, b"not really a png").expect("write");

        let url = format!("https://{ICON_HOST}/abcdef.png");
        assert!(icon_file_exists(&url, &dir));
        std::fs::remove_file(&png).expect("remove");
        assert!(
            !icon_file_exists(&url, &dir),
            "a URL whose PNG was pruned must be reported invalid so the caller re-extracts"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versioned_exe_path_is_repaired_to_the_newest_sibling() {
        let root = std::env::temp_dir().join(format!("loof-versioned-{}", std::process::id()));
        let old = root.join("app-1.0.9244");
        let new = root.join("app-1.0.9248");
        for dir in [&old, &new] {
            std::fs::create_dir_all(dir).expect("version dir");
            std::fs::write(dir.join("Discord.exe"), b"stub").expect("stub exe");
        }
        // The pinned entry still points at a version folder that the app replaced on update.
        let stale = old.join("Discord.exe");
        std::fs::remove_dir_all(&old).expect("simulate the removed version folder");

        let repaired =
            repair_versioned_exe(&stale.to_string_lossy()).expect("a sibling carries it");
        assert_eq!(std::path::Path::new(&repaired), new.join("Discord.exe"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_existing_exe_path_is_left_alone() {
        let root = std::env::temp_dir().join(format!("loof-untouched-{}", std::process::id()));
        let dir = root.join("app-1.0.0");
        std::fs::create_dir_all(&dir).expect("version dir");
        let exe = dir.join("Thing.exe");
        std::fs::write(&exe, b"stub").expect("stub exe");

        assert_eq!(repair_versioned_exe(&exe.to_string_lossy()), None);

        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod path_pin_tests {
    use super::*;

    /// A scratch directory, removed when it goes out of scope.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("loof-path-pin-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch directory");
            Self(dir)
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }

        fn folder(&self, name: &str) -> String {
            std::fs::create_dir_all(self.0.join(name)).expect("folder");
            self.path(name)
        }

        fn file(&self, name: &str) -> String {
            std::fs::write(self.0.join(name), b"x").expect("file");
            self.path(name)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn hide(path: &str, flags: &[&str]) {
        let status = std::process::Command::new("attrib")
            .args(flags)
            .arg(path)
            .status()
            .expect("attrib runs");
        assert!(status.success());
    }

    fn state(pinned: Vec<PinnedApp>) -> TaskbarState {
        TaskbarState {
            pinned,
            order: Vec::new(),
        }
    }

    #[test]
    fn a_folder_a_document_and_an_application_are_told_apart() {
        let scratch = Scratch::new("kind");
        assert_eq!(
            path_kind(&scratch.folder("My.Folder")),
            Some(dock::KIND_FOLDER)
        );
        assert_eq!(path_kind(&scratch.file("notes.txt")), Some(dock::KIND_FILE));
        assert_eq!(path_kind(&scratch.file("Makefile")), Some(dock::KIND_FILE));
        // Executables and shortcuts are applications, whatever the case of the extension.
        for application in ["tool.exe", "Tool.EXE", "link.lnk", "run.cmd", "site.url"] {
            assert_eq!(path_kind(&scratch.file(application)), None, "{application}");
        }
        // A document that is gone (an unplugged drive) is still a document.
        assert_eq!(path_kind(&scratch.path("gone.pdf")), Some(dock::KIND_FILE));
        // A bare name, a relative path or an AppsFolder item is no path to pin.
        assert_eq!(path_kind("notes.txt"), None);
        assert_eq!(path_kind("shell:AppsFolder\\Vendor.App!App"), None);
        assert_eq!(path_kind(&scratch.path("missing")), None);
    }

    #[test]
    fn a_folder_is_labelled_by_its_name_and_a_document_by_its_name_and_extension() {
        assert_eq!(path_label("C:\\Users\\me\\My.Folder"), "My.Folder");
        assert_eq!(path_label("C:\\Users\\me\\Projects\\"), "Projects");
        assert_eq!(
            path_label("C:\\Users\\me\\report.final.pdf"),
            "report.final.pdf"
        );
        assert_eq!(path_label("C:\\"), "C:\\");
        // An executable keeps the rule it had: its name without the extension.
        assert_eq!(
            default_label(&AppIdentity::Exe("C:\\Tools\\zed.exe".into())),
            "zed"
        );
    }

    #[test]
    fn only_an_absolute_path_that_exists_can_be_pinned() {
        let scratch = Scratch::new("refuse");
        let folder = scratch.folder("kept");
        for refused in [
            "",
            "   ",
            "kept",
            ".\\kept",
            "\\kept",
            "C:kept",
            "shell:AppsFolder\\Vendor.App!App",
            "\\\\?\\C:\\Windows",
            "\\\\.\\C:",
            "C:\\Windows\0",
        ] {
            assert!(
                matches!(path_pin(refused), Err(PinPathError::Invalid(_))),
                "{refused:?}"
            );
        }
        assert_eq!(
            path_pin(&scratch.path("missing")),
            Err(PinPathError::Invalid("the path does not exist".into()))
        );
        assert_eq!(path_pin(&folder), Ok(PinnedApp::Path(folder.clone())));
        // The error maps to an "invalid params" answer, a failed pin to a server error.
        assert_eq!(PinPathError::Invalid("x".into()).into_rpc().code, -32602);
        assert_eq!(PinPathError::Failed("x".into()).into_rpc().code, -32000);
    }

    #[test]
    fn one_path_written_in_several_ways_is_one_pin() {
        let scratch = Scratch::new("spelling");
        let folder = scratch.folder("Projects");
        let key = |text: &str| pin_key(&path_pin(text).expect("a pin")).expect("a key");
        let canonical = key(&folder);
        assert_eq!(canonical, folder.to_lowercase());
        for spelling in [
            format!("{folder}\\"),
            format!("\"{folder}\""),
            format!("  {folder}  "),
            folder.replace('\\', "/"),
            folder.to_uppercase(),
            scratch.path("Projects\\..\\Projects"),
            scratch.path(".\\Projects"),
        ] {
            assert_eq!(key(&spelling), canonical, "{spelling}");
        }
        // The pin is a plain path: the previous core reads it as it reads any pin.
        assert_eq!(
            serde_json::to_string(&path_pin(&folder).unwrap()).unwrap(),
            serde_json::to_string(&folder).unwrap()
        );
    }

    #[test]
    fn a_path_already_pinned_is_a_no_op_and_a_new_one_goes_last() {
        let scratch = Scratch::new("duplicate");
        let (folder, document) = (scratch.folder("Projects"), scratch.file("notes.txt"));
        let app = PinnedApp::Path("C:\\Tools\\a.exe".into());
        let mut pins = state(vec![app.clone()]);
        let folder_pin = path_pin(&folder).unwrap();
        let key = pin_key(&folder_pin).unwrap();
        assert!(append_pin(&mut pins, &key, folder_pin));
        let again = path_pin(&format!("{}\\", folder.to_uppercase())).unwrap();
        assert!(!append_pin(&mut pins, &key, again));
        let document_pin = path_pin(&document).unwrap();
        let key = pin_key(&document_pin).unwrap();
        assert!(append_pin(&mut pins, &key, document_pin));
        assert_eq!(pins.pinned.len(), 3);
        assert_eq!(pins.pinned[0], app);
        assert_eq!(pins.pinned[2], PinnedApp::Path(document));
        // Inside a group counts too.
        let mut grouped = state(vec![PinnedApp::Group {
            group: "1".into(),
            label: None,
            items: vec![PinnedApp::Path(folder.clone()), app],
        }]);
        assert!(!append_pin(
            &mut grouped,
            &folder.to_lowercase(),
            PinnedApp::Path(folder)
        ));
    }

    #[test]
    fn onto_an_application_forms_a_group_and_onto_a_group_joins_it() {
        let scratch = Scratch::new("onto");
        let (folder, document) = (scratch.folder("Projects"), scratch.file("notes.txt"));
        let app = PinnedApp::Path("C:\\Tools\\a.exe".into());
        let other = PinnedApp::Path("C:\\Tools\\b.exe".into());
        let mut pins = state(vec![app.clone(), other.clone()]);
        pins.order = vec!["c:\\tools\\a.exe".into(), "c:\\tools\\b.exe".into()];

        // Around an application: a group takes its place, the application first.
        join_pin(
            &mut pins,
            path_pin(&folder).unwrap(),
            "c:\\tools\\a.exe",
            None,
        )
        .unwrap();
        let PinnedApp::Group { group, items, .. } = &pins.pinned[0] else {
            panic!("a group: {:?}", pins.pinned[0]);
        };
        assert_eq!(group, "1");
        assert_eq!(items, &[app.clone(), PinnedApp::Path(folder.clone())]);
        assert_eq!(pins.pinned[1], other);
        assert_eq!(pins.order[0], "group:1");

        // Into a group.
        join_pin(&mut pins, path_pin(&document).unwrap(), "group:1", None).unwrap();
        let PinnedApp::Group { items, .. } = &pins.pinned[0] else {
            panic!("still a group");
        };
        assert_eq!(items.len(), 3);
        assert_eq!(items[2], PinnedApp::Path(document.clone()));

        // A path the list holds already moves rather than doubling: out of a group, into another.
        pins.pinned.push(PinnedApp::Group {
            group: "2".into(),
            label: None,
            items: vec![
                PinnedApp::Path("C:\\Tools\\c.exe".into()),
                PinnedApp::Path("C:\\Tools\\d.exe".into()),
            ],
        });
        join_pin(&mut pins, path_pin(&document).unwrap(), "group:2", None).unwrap();
        let PinnedApp::Group { items, .. } = &pins.pinned[0] else {
            panic!("still a group");
        };
        assert_eq!(items.len(), 2);
        let held = pin_groups::leaves(&pins.pinned)
            .filter(|pin| **pin == PinnedApp::Path(document.clone()))
            .count();
        assert_eq!(held, 1);

        // Refusals: an unknown target, or the item itself.
        let pin = |text: &str| path_pin(text).unwrap();
        assert!(join_pin(&mut pins.clone(), pin(&folder), "group:9", None).is_err());
        assert!(join_pin(&mut pins.clone(), pin(&folder), "nothing", None).is_err());
        assert!(
            join_pin(
                &mut pins.clone(),
                pin(&folder),
                &folder.to_lowercase(),
                None
            )
            .is_err()
        );
    }

    /// A command reaches the core on the thread of its connection, which has no COM of its own:
    /// the edit still finds a shortcut by the key of its target, the one the Dock published.
    #[test]
    fn an_edit_finds_a_shortcut_by_its_published_key_on_any_thread() {
        let scratch = Scratch::new("thread");
        let surface = "dock-test-shortcuts";
        let directory = scratch.folder("Desktop");
        let shortcut = |name: &str| {
            let target = scratch.file(&format!("{name}.exe"));
            let lnk = scratch.path(&format!(r"Desktop\{name}.lnk"));
            let created = on_shell_thread(|| {
                loof_winsys::launch::create_shortcut(&lnk, &target, &directory, name, &target)
            });
            created.expect("a shortcut");
            lnk
        };
        let pins = vec![
            PinnedApp::Path(shortcut("AFFiNE")),
            PinnedApp::Path(shortcut("Notion")),
        ];
        let file = scratch.path("state.json");
        let store = Arc::new(StateStore::open(PathBuf::from(&file)).expect("state store"));
        store.replace(state(pins.clone())).expect("state");
        STATE_STORES
            .lock()
            .expect("store registry")
            .insert(surface.to_owned(), store);
        let keys: Vec<String> = on_shell_thread(|| {
            pins.iter()
                .map(|pin| resolve_pin(pin).expect("a pin").identity.group_key())
                .collect()
        });
        // This thread never initialized COM.
        let (kept, _) = edit_state(surface, |state| {
            group_in(state, &keys[0], &keys[1], None, None)
        })
        .expect("the shortcut is found by its published key");
        assert!(matches!(kept.as_slice(), [PinnedApp::Group { items, .. }] if items.len() == 2));
    }

    /// The pins of a lateral Dock that lists only what is pinned: a tentative pin, shortcuts and
    /// folders. The keys are what the Dock publishes for them.
    #[test]
    fn a_dock_of_shortcuts_folders_and_a_tentative_pin_groups_what_it_lists() {
        let scratch = Scratch::new("owner");
        let directory = scratch.folder("Desktop");
        // Each shortcut points at an application of its own.
        let shortcut = |name: &str| {
            let target = scratch.file(&format!("{name}.exe"));
            let lnk = scratch.path(&format!(r"Desktop\{name}.lnk"));
            let created = on_shell_thread(|| {
                loof_winsys::launch::create_shortcut(&lnk, &target, &directory, name, &target)
            });
            created.expect("a shortcut");
            lnk
        };
        let (affine, discord) = (shortcut("AFFiNE"), shortcut("Discord"));
        let (downloads, pictures) = (scratch.folder("Downloads"), scratch.folder("Pictures"));
        let tentative = PinnedApp::Detailed {
            exe: Some(r"C:\gloof\gloof-core.exe".into()),
            aumid: Some("velopack.gloof".into()),
            label: Some("gloof".into()),
            tentative: true,
        };
        let pins = vec![
            tentative.clone(),
            PinnedApp::Path(affine),
            PinnedApp::Path(discord),
            PinnedApp::Path(downloads.clone()),
            PinnedApp::Path(pictures),
        ];
        // The keys the Dock publishes, read on the shell thread that lists the pins.
        let keys: Vec<String> = on_shell_thread(|| {
            pins.iter()
                .map(|pin| resolve_pin(pin).expect("a pin").identity.group_key())
                .collect()
        });
        // Grouping finds each item by the key the Dock published, shortcuts included.
        let (pins, keys) = (&pins, &keys);
        let groups = |state: &TaskbarState| -> Vec<usize> {
            state
                .pinned
                .iter()
                .filter_map(|pin| match pin {
                    PinnedApp::Group { items, .. } => Some(items.len()),
                    _ => None,
                })
                .collect()
        };
        on_shell_thread(|| {
            // A shortcut onto a shortcut, a folder onto a shortcut, a shortcut onto a folder, the
            // tentative pin onto a folder and a folder onto the tentative pin.
            for (from, onto) in [(1, 2), (3, 1), (1, 3), (0, 3), (3, 0), (4, 3)] {
                let mut state = state(pins.clone());
                group_in(&mut state, &keys[from], &keys[onto], None, None)
                    .unwrap_or_else(|error| panic!("{from} onto {onto}: {error}"));
                assert_eq!(state.pinned.len(), pins.len() - 1, "{from} onto {onto}");
                assert_eq!(groups(&state), [2], "{from} onto {onto}");
            }
            // Into a group the first two formed, then out of it by the same key.
            let mut state = state(pins.clone());
            group_in(&mut state, &keys[1], &keys[2], None, None).unwrap();
            group_in(&mut state, &keys[3], "group:1", None, None).unwrap();
            assert_eq!((state.pinned.len(), groups(&state)), (3, vec![3]));
            pin_groups::leave(&mut state.pinned, &mut state.order, &keys[2], &pin_key).unwrap();
            assert_eq!((state.pinned.len(), groups(&state)), (4, vec![2]));
        });
    }

    /// Extracts real icons through the shell on a transient COM apartment: it relies on
    /// `ComApartment` keeping COM loaded for the whole process.
    #[test]
    fn a_pinned_folder_and_document_show_their_kind_label_and_icon_and_launch_by_path() {
        let scratch = Scratch::new("entry");
        let (folder, document) = (scratch.folder("My.Folder"), scratch.file("notes.txt"));
        let cache = scratch.0.join("icons");
        std::fs::create_dir_all(&cache).unwrap();
        let (entries, launch_map) = on_shell_thread(|| {
            let mut launch_map = HashMap::new();
            let entries: Vec<PinnedEntry> = [&folder, &document]
                .into_iter()
                .filter_map(|path| {
                    pinned_entry(
                        &PinnedApp::Path(path.clone()),
                        &HashMap::new(),
                        &cache,
                        &mut launch_map,
                    )
                })
                .collect();
            (entries, launch_map)
        });
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].label, "My.Folder");
        assert_eq!(entries[0].kind.as_deref(), Some(dock::KIND_FOLDER));
        assert_eq!(entries[1].label, "notes.txt");
        assert_eq!(entries[1].kind.as_deref(), Some(dock::KIND_FILE));
        for entry in &entries {
            assert!(entry.icon.is_some(), "an icon for {}", entry.label);
            assert!(entry.items.is_empty());
            // Keyed by the path alone: no window carries that key, so it never merges.
            assert!(launch_map.contains_key(&entry.app_key));
        }
        assert!(entries[0].app_key.ends_with("my.folder"));
        assert_eq!(
            launch_map[&entries[0].app_key],
            LaunchTarget::Path(folder.clone())
        );
        // The handshake payload carries the kind, never the path.
        let wire = pin_entry_json(&entries[0]);
        assert_eq!(wire["kind"], "folder");
        assert_eq!(wire["label"], "My.Folder");
        // An application states none.
        let application = PinnedEntry {
            kind: None,
            ..entries[0].clone()
        };
        assert!(pin_entry_json(&application).get("kind").is_none());
    }

    #[test]
    fn pinning_a_path_is_for_a_dock_only() {
        let scratch = Scratch::new("dock-only");
        let error = pin_path("no-such-dock", &scratch.folder("kept"), None).unwrap_err();
        assert!(matches!(error, PinPathError::Invalid(_)));
        let params = json!({ "path": scratch.path("kept") });
        let answer = handle_command("dock.pin_path", &params, "no-such-dock").unwrap_err();
        assert_eq!(answer.code, -32602);
        let malformed = handle_command("dock.pin_path", &json!({ "onto": "x" }), "no-such-dock");
        assert_eq!(malformed.unwrap_err().code, -32602);
    }

    fn names(listing: &dock::FolderListing) -> Vec<&str> {
        listing
            .entries
            .iter()
            .map(|entry| entry.label.as_str())
            .collect()
    }

    #[test]
    fn a_folder_lists_sub_folders_first_by_name_without_hidden_or_system_entries() {
        let scratch = Scratch::new("listing");
        scratch.folder("beta");
        scratch.folder("Alpha");
        scratch.folder(".git-like");
        for file in ["zed.txt", "apple.txt", "Banana.txt", "Cherry.TXT"] {
            scratch.file(file);
        }
        hide(&scratch.file("secret.txt"), &["+h"]);
        hide(&scratch.file("desktop.ini"), &["+s", "+h"]);
        hide(&scratch.folder("hidden-dir"), &["+h"]);
        let (entries, truncated) = list_folder(&scratch.0).unwrap();
        let labels: Vec<&str> = entries.iter().map(|entry| entry.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                ".git-like",
                "Alpha",
                "beta",
                "apple.txt",
                "Banana.txt",
                "Cherry.TXT",
                "zed.txt"
            ]
        );
        assert!(!truncated);
        assert!(entries[..3].iter().all(|entry| entry.folder));
        assert!(entries[3..].iter().all(|entry| !entry.folder));
        assert_eq!(entries[1].path, scratch.0.join("Alpha"));
        // Unreadable: an error, not an empty listing.
        assert!(list_folder(&scratch.0.join("missing")).is_err());
    }

    /// A shortcut is named and sorted without its extension, as in the Explorer; it
    /// still opens through its own path.
    #[test]
    fn a_shortcut_is_listed_without_its_extension() {
        let scratch = Scratch::new("shortcuts");
        for file in [
            "Notepad.LNK",
            "Example.url",
            "b.txt",
            "Zeta.lnk",
            ".lnk",
            "old.pif",
        ] {
            scratch.file(file);
        }
        scratch.folder("Tools.lnk");
        let (entries, _) = list_folder(&scratch.0).unwrap();
        let labels: Vec<&str> = entries.iter().map(|entry| entry.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Tools.lnk",
                ".lnk",
                "b.txt",
                "Example",
                "Notepad",
                "old",
                "Zeta"
            ],
            "a folder keeps its name, and so does a name that is only an extension"
        );
        let notepad = entries
            .iter()
            .find(|entry| entry.label == "Notepad")
            .unwrap();
        assert_eq!(notepad.path, scratch.0.join("Notepad.LNK"));
    }

    #[test]
    fn a_listing_is_bounded_and_keeps_the_first_entries_in_order() {
        let scratch = Scratch::new("bound");
        for index in 0..MAX_FOLDER_ENTRIES + 5 {
            scratch.file(&format!("f{index:03}.txt"));
        }
        scratch.folder("z-last-folder");
        let (entries, truncated) = list_folder(&scratch.0).unwrap();
        assert_eq!(entries.len(), MAX_FOLDER_ENTRIES);
        assert!(truncated);
        // The folder ranks before every file; the files follow by name.
        assert_eq!(entries[0].label, "z-last-folder");
        assert_eq!(entries[1].label, "f000.txt");
        assert_eq!(
            entries[MAX_FOLDER_ENTRIES - 1].label,
            format!("f{:03}.txt", MAX_FOLDER_ENTRIES - 2)
        );
        // Exactly at the bound is not truncated.
        let exact = Scratch::new("exact");
        for index in 0..MAX_FOLDER_ENTRIES {
            exact.file(&format!("f{index:03}.txt"));
        }
        let (entries, truncated) = list_folder(&exact.0).unwrap();
        assert_eq!((entries.len(), truncated), (MAX_FOLDER_ENTRIES, false));
    }

    #[test]
    fn folder_tokens_are_opaque_one_shot_and_bound_to_the_surface() {
        let scratch = Scratch::new("tokens");
        scratch.folder("sub");
        scratch.file("a.txt");
        let (surface, other) = ("dock-test-folder-a", "dock-test-folder-b");
        let listing = folder_listing(surface, "folder-key", &scratch.0).unwrap();
        assert_eq!(names(&listing), ["sub", "a.txt"]);
        // Nothing of the file system crosses: labels and tokens only.
        let wire = serde_json::to_string(&listing).unwrap();
        assert!(!wire.contains("loof-path-pin"));
        assert!(!wire.contains('\\'));
        for token in listing
            .entries
            .iter()
            .map(|entry| entry.action_id.as_str())
            .chain([listing.open_action_id.as_str()])
        {
            assert_eq!(token.len(), 32);
            assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
        }

        // Another surface is refused and does not spend the token.
        let sub = &listing.entries[0].action_id;
        assert_eq!(
            consume_action(other, sub, ActionScope::Folder)
                .unwrap_err()
                .code,
            -32003
        );
        // A jump-list command cannot spend a folder token, which stays valid.
        assert_eq!(
            consume_action(surface, sub, ActionScope::JumpList)
                .unwrap_err()
                .code,
            -32004
        );
        assert_eq!(
            consume_action(surface, sub, ActionScope::Folder).unwrap(),
            (scratch.path("sub"), String::new())
        );
        assert_eq!(
            consume_action(surface, sub, ActionScope::Folder)
                .unwrap_err()
                .code,
            -32004
        );
        // The extra token opens the folder itself.
        assert_eq!(
            consume_action(surface, &listing.open_action_id, ActionScope::Folder).unwrap(),
            (scratch.0.to_string_lossy().into_owned(), String::new())
        );

        // Listing again supersedes the earlier tokens of that folder and Dock...
        let first = folder_listing(surface, "folder-key", &scratch.0).unwrap();
        let second = folder_listing(surface, "folder-key", &scratch.0).unwrap();
        let stale = &first.entries[1].action_id;
        assert_eq!(
            consume_action(surface, stale, ActionScope::Folder)
                .unwrap_err()
                .code,
            -32004
        );
        assert!(consume_action(surface, &second.entries[1].action_id, ActionScope::Folder).is_ok());
        // ...but not those of another Dock.
        let elsewhere = folder_listing(other, "folder-key", &scratch.0).unwrap();
        folder_listing(surface, "folder-key", &scratch.0).unwrap();
        assert!(consume_action(other, &elsewhere.open_action_id, ActionScope::Folder).is_ok());
    }

    /// The icons come by token, from the shell, without spending the token; a token of
    /// another Dock gets none.
    #[test]
    fn the_icons_of_a_listing_come_by_token_without_spending_it() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: STA init for this test thread; ignored if already initialized.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let scratch = Scratch::new("icons");
        scratch.folder("sub");
        scratch.file("a.txt");
        scratch.file("b.txt");
        let (surface, other) = ("dock-test-icons-a", "dock-test-icons-b");
        let listing = folder_listing(surface, "folder-key", &scratch.0).unwrap();
        let tokens: Vec<String> = listing
            .entries
            .iter()
            .map(|entry| entry.action_id.clone())
            .collect();
        let deadline = Instant::now() + Duration::from_secs(10);
        let icons = loop {
            let answer = folder_icons(surface, &tokens);
            if !answer.pending || Instant::now() > deadline {
                break answer.icons;
            }
        };
        assert_eq!(icons.len(), 3, "{icons:?}");
        // Two text files share the icon of their type.
        assert_eq!(icons[&tokens[1]], icons[&tokens[2]]);
        assert!(
            icons
                .values()
                .all(|url| url.starts_with("https://loof.icons/"))
        );
        // Another Dock learns nothing from these tokens.
        assert!(folder_icons(other, &tokens).icons.is_empty());
        // The tokens still open their entries.
        assert!(consume_action(surface, &tokens[1], ActionScope::Folder).is_ok());
        // Listed again, the icons come at once.
        let again = folder_listing(surface, "folder-key", &scratch.0).unwrap();
        assert!(!again.icons_pending);
        assert!(again.entries.iter().all(|entry| entry.icon.is_some()));
    }

    #[test]
    fn only_a_pinned_folder_of_the_asking_dock_can_be_read() {
        // Nothing is pinned on this Dock: whatever the key, it is refused before the disk.
        let refused = pinned_folder("dock-test-nothing-pinned", "c:\\windows").unwrap_err();
        assert_eq!(refused.code, -32602);
        let answer = handle_command(
            "dock.folder",
            &json!({ "app_key": "c:\\windows" }),
            "dock-test-nothing-pinned",
        );
        assert_eq!(answer.unwrap_err().code, -32602);
        let malformed = handle_command("dock.folder", &json!({}), "dock-test-nothing-pinned");
        assert_eq!(malformed.unwrap_err().code, -32602);
        let unknown = handle_command(
            "dock.folder.open",
            &json!({ "action_id": "deadbeef" }),
            "dock-test-nothing-pinned",
        );
        assert_eq!(unknown.unwrap_err().code, -32004);
    }
}

/// Pinned applications of a Status bar that lists applications.
#[cfg(test)]
mod bar_pin_tests {
    use super::*;

    /// A scratch directory, removed when it goes out of scope.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("loof-bar-pin-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch directory");
            Self(dir)
        }

        /// An executable stub, so that the pin resolves on disk.
        fn exe(&self, name: &str) -> String {
            let path = self.0.join(name);
            std::fs::write(&path, b"stub").expect("stub executable");
            path.to_string_lossy().into_owned()
        }

        /// Opens the state of `surface` on a file of this directory instead of the profile's, with
        /// `body` as its content when given.
        fn state_of(&self, surface: &str, body: Option<&str>) -> PathBuf {
            let file = self.0.join(format!("{surface}-taskbar.json"));
            if let Some(body) = body {
                std::fs::write(&file, body).expect("state file");
            }
            let store = Arc::new(StateStore::open(file.clone()).expect("state store"));
            STATE_STORES
                .lock()
                .expect("store registry")
                .insert(surface.to_owned(), store);
            file
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn on_disk(file: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(file).expect("state on disk"))
            .expect("state is JSON")
    }

    #[test]
    fn a_bar_that_lists_applications_reads_its_own_pinned_state() {
        let scratch = Scratch::new("register");
        let surface = "bar-test-registers";
        scratch.state_of(
            surface,
            Some(r#"{ "pinned": ["C:\\gloof\\one.exe", "C:\\gloof\\two.exe"], "order": ["b", "a"] }"#),
        );
        let pins = init_bar_taskbar_state(surface);
        assert_eq!(
            pins,
            [
                PinnedApp::Path("C:\\gloof\\one.exe".into()),
                PinnedApp::Path("C:\\gloof\\two.exe".into()),
            ]
        );
        assert_eq!(order_of(surface), ["b", "a"]);
        // It keeps pinned applications, as a Dock does, without being a Dock.
        assert!(is_pin_surface(surface));
        assert!(!is_dock_surface(surface));
        assert!(pin_surfaces().iter().any(|name| name == surface));
        // Registering twice does not list it twice.
        init_bar_taskbar_state(surface);
        assert_eq!(
            pin_surfaces()
                .iter()
                .filter(|name| *name == surface)
                .count(),
            1
        );
    }

    /// A surface a Save renames keeps its pins and their order under its new name, never over
    /// a state that name already has, and nothing moves when it had none.
    #[test]
    fn a_renamed_surface_carries_its_pinned_state() {
        let scratch = Scratch::new("carry");
        let (from, to) = ("dock-test-carry-old", "dock-test-carry-new");
        let body = r#"{ "pinned": ["C:\\gloof\\one.exe"], "order": ["a"] }"#;
        let old = scratch.state_of(from, Some(body));
        let new = scratch.0.join(format!("{to}-taskbar.json"));
        assert!(carry_taskbar_state(&scratch.0, from, to));
        assert!(!old.exists());
        assert_eq!(std::fs::read_to_string(&new).unwrap(), body);
        assert!(
            !STATE_STORES.lock().unwrap().contains_key(from),
            "the next registration reads the file where it now is"
        );
        // Nothing left under the old name: nothing to carry.
        assert!(!carry_taskbar_state(&scratch.0, from, to));
        // A state the new name has already stays, and so does the old one.
        std::fs::write(&old, "{}").unwrap();
        assert!(!carry_taskbar_state(&scratch.0, from, to));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), body);
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "{}");
    }

    #[test]
    fn a_bar_without_a_state_starts_empty_and_an_unreadable_state_is_kept() {
        let scratch = Scratch::new("empty");
        let fresh = "bar-test-fresh";
        let file = scratch.state_of(fresh, None);
        assert!(init_bar_taskbar_state(fresh).is_empty());
        assert!(is_pin_surface(fresh));
        // Nothing is written until something is pinned.
        assert!(!file.exists());

        // A state that cannot be parsed is neither used nor replaced: opening it fails.
        let broken = scratch.0.join("bar-test-broken-taskbar.json");
        std::fs::write(&broken, "{ not json").unwrap();
        assert!(StateStore::<TaskbarState>::open(broken.clone()).is_err());
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), "{ not json");
    }

    #[test]
    fn an_application_unpinned_then_pinned_and_moved_first_stays_first() {
        let scratch = Scratch::new("repin");
        let surface = "bar-test-repin";
        let exes: Vec<String> = ["a", "b", "c", "x"]
            .iter()
            .map(|name| scratch.exe(&format!("{name}.exe")))
            .collect();
        let keys: Vec<String> = exes
            .iter()
            .map(|exe| pin_key(&PinnedApp::Path(exe.clone())).unwrap())
            .collect();
        scratch.state_of(
            surface,
            Some(&json!({ "pinned": exes, "order": keys }).to_string()),
        );
        init_bar_taskbar_state(surface);
        if let Ok(mut known) = KNOWN_APPS.write() {
            known.insert(
                keys[3].clone(),
                KnownApp {
                    identity: AppIdentity::Exe(exes[3].clone()),
                    icon: None,
                    exe: Some(exes[3].clone()),
                },
            );
        }
        let pin = |pinned: bool| {
            handle_command(
                "dock.pin",
                &json!({ "app_key": keys[3], "pinned": pinned }),
                surface,
            )
            .unwrap()
        };
        pin(false);
        pin(true);
        let wanted = [&keys[3], &keys[0], &keys[1], &keys[2]];
        handle_command("dock.reorder", &json!({ "order": wanted }), surface).unwrap();
        assert_eq!(order_of(surface), wanted.map(String::clone));
        let listed: Vec<String> = pinned_tree(surface)
            .into_iter()
            .map(|entry| entry.app_key)
            .collect();
        assert_eq!(
            listed,
            wanted.map(String::clone),
            "the pins in the new order"
        );
    }

    #[test]
    fn a_bar_that_lists_nothing_keeps_no_pin_and_refuses_the_pin_commands() {
        let surface = "bar-test-silent";
        assert!(!is_pin_surface(surface));
        assert!(pin_surfaces().iter().all(|name| name != surface));
        let refused = set_pinned(surface, "key", true).unwrap_err();
        assert!(refused.contains(surface));
        let answer = handle_command(
            "dock.pin",
            &json!({ "app_key": "key", "pinned": true }),
            surface,
        );
        assert_eq!(answer.unwrap_err().code, -32000);
    }

    #[test]
    fn a_bar_pins_applications_only_not_groups_or_folders() {
        let scratch = Scratch::new("groups");
        let surface = "bar-test-no-groups";
        scratch.state_of(surface, None);
        init_bar_taskbar_state(surface);
        for (method, params) in [
            ("dock.group", json!({ "app_key": "a", "onto": "b" })),
            ("dock.ungroup", json!({ "app_key": "a" })),
            ("dock.folder", json!({ "app_key": "a" })),
            (
                "dock.pin_path",
                json!({ "path": scratch.0.to_string_lossy() }),
            ),
        ] {
            let answer = handle_command(method, &params, surface);
            assert_eq!(answer.unwrap_err().code, -32602, "{method}");
        }
    }

    #[test]
    fn leaving_a_group_next_to_an_entry_takes_one_neighbour_at_most() {
        let request = |before: Option<&str>, after: Option<&str>| dock::UngroupRef {
            app_key: "a".into(),
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
        };
        assert_eq!(ungroup_place(&request(None, None)).unwrap(), None);
        assert_eq!(
            ungroup_place(&request(Some("b"), None)).unwrap(),
            Some(pin_groups::Place::Before("b"))
        );
        assert_eq!(
            ungroup_place(&request(None, Some("c"))).unwrap(),
            Some(pin_groups::Place::After("c"))
        );
        let both = ungroup_place(&request(Some("b"), Some("c"))).unwrap_err();
        assert_eq!(both.code, -32602);
        // The wire shape of the older command still parses.
        let plain: dock::UngroupRef = serde_json::from_value(json!({ "app_key": "a" })).unwrap();
        assert_eq!(ungroup_place(&plain).unwrap(), None);
    }

    #[test]
    fn pinning_and_unpinning_on_a_bar_write_its_own_file_only() {
        let scratch = Scratch::new("pin");
        let (bar, other) = ("bar-test-pins", "bar-test-pins-other");
        let file = scratch.state_of(bar, None);
        let untouched = scratch.state_of(other, None);
        let (one, two) = (scratch.exe("one.exe"), scratch.exe("two.exe"));
        let key = |path: &str| pin_key(&PinnedApp::Path(path.to_owned())).expect("a key");
        let store = state_store(bar).unwrap();

        let (changed, pins, _) =
            apply_pin(&store, &key(&one), Some(PinnedApp::Path(one.clone()))).unwrap();
        assert!(changed);
        assert_eq!(pins, [PinnedApp::Path(one.clone())]);
        let (changed, pins, _) =
            apply_pin(&store, &key(&two), Some(PinnedApp::Path(two.clone()))).unwrap();
        assert!(changed);
        // The order of pinning is the order of the list.
        assert_eq!(
            pins,
            [PinnedApp::Path(one.clone()), PinnedApp::Path(two.clone())]
        );
        // Pinning again changes nothing.
        let (changed, pins, _) =
            apply_pin(&store, &key(&one), Some(PinnedApp::Path(one.clone()))).unwrap();
        assert!(!changed);
        assert_eq!(pins.len(), 2);
        assert_eq!(on_disk(&file)["pinned"].as_array().unwrap().len(), 2);

        let (changed, pins, _) = apply_pin(&store, &key(&one), None).unwrap();
        assert!(changed);
        assert_eq!(pins, [PinnedApp::Path(two.clone())]);
        assert_eq!(on_disk(&file)["pinned"], json!([two]));
        // Unpinning what is not pinned changes nothing.
        let (changed, _, _) = apply_pin(&store, &key(&one), None).unwrap();
        assert!(!changed);

        // Another Bar has its own list: nothing was written for it.
        assert!(!untouched.exists());
        assert!(
            state_store(other)
                .unwrap()
                .snapshot()
                .unwrap()
                .pinned
                .is_empty()
        );
    }

    #[test]
    fn the_snapshot_of_a_bar_carries_its_pinned_entries_and_a_silent_bar_has_none() {
        let (bar, silent) = ("bar-test-snapshot", "bar-test-snapshot-silent");
        // What `init_pinned_multi` leaves for a Bar listed with the Docks: its entries under its
        // name and, globally, the launch target of its application.
        let entry = PinnedEntry {
            app_key: "c:\\gloof\\snap.exe".into(),
            label: "snap".into(),
            icon: None,
            items: Vec::new(),
            kind: None,
        };
        PINNED_ENTRIES
            .write()
            .unwrap()
            .insert(bar.to_owned(), vec![entry.clone()]);
        PINNED_LAUNCH.write().unwrap().insert(
            entry.app_key.clone(),
            LaunchTarget::Path("C:\\gloof\\snap.exe".into()),
        );

        let state = DockState {
            windows: HashMap::new(),
            monitors: HashMap::new(),
            cache_dir: PathBuf::new(),
        };
        let pinned_of =
            |surface: &str| match WindowsEvent::from_payload(&state.snapshot_payload(surface)) {
                Ok(WindowsEvent::Snapshot { pinned, .. }) => pinned,
                other => panic!("a snapshot was expected, got {other:?}"),
            };
        assert_eq!(pinned_of(bar), std::slice::from_ref(&entry));
        assert!(pinned_of(silent).is_empty());
        // The launch map is shared: whichever surface asks, the application launches.
        assert!(PINNED_LAUNCH.read().unwrap().contains_key(&entry.app_key));
    }

    /// The starts ride in the snapshot of every surface, once, until the first window of the
    /// application is listed. The keys are this test's own: the registry is shared.
    #[test]
    fn the_snapshot_tells_the_applications_that_start_until_their_window_is_listed() {
        let state = DockState {
            windows: HashMap::new(),
            monitors: HashMap::new(),
            cache_dir: PathBuf::new(),
        };
        let starting = |state: &DockState| match WindowsEvent::from_payload(
            &state.snapshot_payload("dock-test-starting"),
        ) {
            Ok(WindowsEvent::Snapshot { starting, .. }) => starting
                .into_iter()
                .filter(|start| start.app_key.starts_with("test-starting-"))
                .collect::<Vec<_>>(),
            other => panic!("a snapshot was expected, got {other:?}"),
        };
        assert!(starting(&state).is_empty());

        announce_start("test-starting-a".into(), dock::StartSource::Launcher);
        announce_start("test-starting-a".into(), dock::StartSource::FirstWindow);
        announce_start("test-starting-b".into(), dock::StartSource::FirstWindow);
        let told = starting(&state);
        let told: Vec<(&str, dock::StartSource)> = told
            .iter()
            .map(|start| (start.app_key.as_str(), start.source))
            .collect();
        assert_eq!(
            told,
            [
                ("test-starting-a", dock::StartSource::Launcher),
                ("test-starting-b", dock::StartSource::FirstWindow)
            ],
            "told once each, in the order they started"
        );

        // The first window of « b » is listed: it started. « a » goes on.
        starts().opened("test-starting-b", Instant::now());
        let told = starting(&state);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].app_key, "test-starting-a");
        starts().opened("test-starting-a", Instant::now());
        assert!(starting(&state).is_empty());
        starts().closed("test-starting-a");
        starts().closed("test-starting-b");
    }
}

/// Groups of a Dock: renaming one (`dock.rename`) and reading a folder that sits in one.
#[cfg(test)]
mod group_command_tests {
    use super::*;

    /// A scratch directory, removed when it goes out of scope.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("loof-group-cmd-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch directory");
            Self(dir)
        }

        /// Opens the state of `surface` on a file of this directory instead of the profile's.
        fn state_of(&self, surface: &str, body: &str) -> (PathBuf, Arc<StateStore<TaskbarState>>) {
            let file = self.0.join(format!("{surface}-taskbar.json"));
            std::fs::write(&file, body).expect("state file");
            let store = Arc::new(StateStore::open(file.clone()).expect("state store"));
            STATE_STORES
                .lock()
                .expect("store registry")
                .insert(surface.to_owned(), store.clone());
            (file, store)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Declares `surface` as a Dock, once.
    fn declare_dock(surface: &str) {
        let mut docks = DOCK_SURFACES.write().unwrap();
        if !docks.iter().any(|name| name == surface) {
            docks.push(surface.to_owned());
        }
    }

    const ONE_GROUP: &str =
        r#"{ "pinned": [{ "group": "1", "items": ["C:\\gloof\\a.exe"] }, "C:\\gloof\\b.exe"] }"#;

    fn label_of(pins: &[PinnedApp], id: &str) -> Option<String> {
        pins.iter().find_map(|pin| match pin {
            PinnedApp::Group { group, label, .. } if group == id => Some(label.clone()),
            _ => None,
        })?
    }

    #[test]
    fn a_group_is_renamed_in_its_state_and_a_blank_label_restores_the_default() {
        let scratch = Scratch::new("rename");
        let (file, store) = scratch.state_of("dock-test-rename", ONE_GROUP);
        let rename = |group: &str, label: &str| {
            edit_store(&store, |state| rename_in(state, group, label)).map(|(pins, _)| pins)
        };

        let pins = rename("group:1", "  Work  ").unwrap();
        assert_eq!(label_of(&pins, "1").as_deref(), Some("Work"));
        // Persisted, not only returned.
        let on_disk = std::fs::read_to_string(&file).unwrap();
        assert!(on_disk.contains("Work"), "{on_disk}");
        assert_eq!(
            label_of(&store.snapshot().unwrap().pinned, "1").as_deref(),
            Some("Work")
        );
        // The application next to the group is untouched.
        assert_eq!(pins[1], PinnedApp::Path("C:\\gloof\\b.exe".into()));

        let pins = rename("group:1", "   ").unwrap();
        assert_eq!(label_of(&pins, "1"), None, "back to the default name");

        // A group that does not exist is refused and changes nothing.
        let before = store.snapshot().unwrap().pinned;
        let refused = rename("group:9", "Nope").unwrap_err();
        assert!(refused.contains("group:9"), "{refused}");
        assert_eq!(store.snapshot().unwrap().pinned, before);
        // So is an application key: only a group has a label to give.
        assert!(rename("c:\\gloof\\b.exe", "Nope").is_err());
    }

    #[test]
    fn renaming_is_for_a_dock_and_checks_its_params() {
        let scratch = Scratch::new("refusals");
        let params = json!({ "app_key": "group:1", "label": "Work" });
        // A Status bar has no groups: refused before the state is touched.
        let bar = "bar-test-rename";
        scratch.state_of(bar, ONE_GROUP);
        init_bar_taskbar_state(bar);
        let refused = handle_command("dock.rename", &params, bar).unwrap_err();
        assert_eq!(refused.code, -32602);
        assert!(
            refused.message.contains("not a Dock"),
            "{}",
            refused.message
        );
        let nowhere = handle_command("dock.rename", &params, "nowhere").unwrap_err();
        assert_eq!(nowhere.code, -32602);

        let dock = "dock-test-rename-params";
        declare_dock(dock);
        let (_, store) = scratch.state_of(dock, ONE_GROUP);
        // Missing label, then a label that is too long.
        let malformed = handle_command("dock.rename", &json!({ "app_key": "group:1" }), dock);
        assert_eq!(malformed.unwrap_err().code, -32602);
        let long = "x".repeat(MAX_GROUP_LABEL + 1);
        let too_long = handle_command(
            "dock.rename",
            &json!({ "app_key": "group:1", "label": long }),
            dock,
        );
        assert_eq!(too_long.unwrap_err().code, -32602);
        // An unknown group is a failed command, not a malformed one.
        let unknown = handle_command(
            "dock.rename",
            &json!({ "app_key": "group:9", "label": "Work" }),
            dock,
        );
        let unknown = unknown.unwrap_err();
        assert_eq!(unknown.code, -32000);
        assert!(unknown.message.contains("group:9"), "{}", unknown.message);
        // None of them touched the group.
        assert_eq!(label_of(&store.snapshot().unwrap().pinned, "1"), None);
    }

    #[test]
    fn a_folder_inside_a_group_is_listed_like_one_on_the_dock() {
        let scratch = Scratch::new("folder-in-group");
        let docs = scratch.0.join("Docs");
        std::fs::create_dir_all(docs.join("sub")).unwrap();
        std::fs::write(docs.join("a.txt"), b"x").unwrap();
        let docs_path = docs.to_string_lossy().into_owned();
        let (surface, other) = ("dock-test-folder-in-group", "dock-test-folder-elsewhere");
        let key = "c:\\loof-test\\docs-in-group";
        let top_key = "c:\\loof-test\\docs-on-top";
        declare_dock(surface);
        declare_dock(other);

        let entry = |app_key: &str, label: &str, kind: Option<&str>| PinnedEntry {
            app_key: app_key.into(),
            label: label.into(),
            icon: None,
            items: Vec::new(),
            kind: kind.map(str::to_owned),
        };
        PINNED_ENTRIES.write().unwrap().insert(
            surface.to_owned(),
            vec![
                PinnedEntry {
                    items: vec![
                        entry("c:\\loof-test\\app.exe", "App", None),
                        entry(key, "Docs", Some(dock::KIND_FOLDER)),
                        entry(
                            "c:\\loof-test\\notes.txt",
                            "notes.txt",
                            Some(dock::KIND_FILE),
                        ),
                    ],
                    ..entry("group:1", "Work", None)
                },
                // The same folder pinned at the top of the list: the way that always worked.
                entry(top_key, "Docs", Some(dock::KIND_FOLDER)),
            ],
        );
        for pinned in [key, top_key] {
            PINNED_LAUNCH
                .write()
                .unwrap()
                .insert(pinned.to_owned(), LaunchTarget::Path(docs_path.clone()));
        }

        // The folder the group holds is a pinned folder of that Dock, flattened out of the group.
        let listing = handle_command("dock.folder", &json!({ "app_key": key }), surface).unwrap();
        let listing: dock::FolderListing = serde_json::from_value(listing).unwrap();
        let names: Vec<&str> = listing.entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(names, ["sub", "a.txt"]);
        assert!(listing.entries[0].folder && !listing.entries[1].folder);
        let on_top = handle_command("dock.folder", &json!({ "app_key": top_key }), surface);
        let on_top: dock::FolderListing = serde_json::from_value(on_top.unwrap()).unwrap();
        assert_eq!(on_top.entries.len(), 2, "the same content from the top");
        // Its tokens are bound to the Dock that asked.
        let stolen = handle_command(
            "dock.folder.open",
            &json!({ "action_id": listing.open_action_id }),
            other,
        );
        assert!(stolen.is_err());
        // What is in the group but is not a folder, or is not a pin at all, is refused.
        for refused in [
            "c:\\loof-test\\notes.txt",
            "c:\\loof-test\\app.exe",
            "group:1",
        ] {
            let answer = handle_command("dock.folder", &json!({ "app_key": refused }), surface);
            assert_eq!(answer.unwrap_err().code, -32602, "{refused}");
        }
        // Another Dock does not list it.
        let elsewhere = handle_command("dock.folder", &json!({ "app_key": key }), other);
        assert_eq!(elsewhere.unwrap_err().code, -32602);
    }
}

/// The icon contrast of an application: the command, and the keys that follow a pin.
#[cfg(test)]
mod icon_contrast_tests {
    use super::*;
    use loof_ipc::dock::IconContrast;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("loof-icon-cmd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch directory");
        dir
    }

    fn ask(app_key: &str, contrast: &str) -> Result<Value, RpcError> {
        handle_command(
            "dock.icon_contrast",
            &json!({ "app_key": app_key, "contrast": contrast }),
            "dock-test-contrast",
        )
    }

    #[test]
    fn the_command_refuses_keys_it_cannot_honour_and_writes_the_others() {
        let dir = scratch("command");
        let file = dir.join("icon-contrast.json");
        icon_contrast::install_for_test(file.clone());

        for key in ["<unknown>", "group:7", r"c:\nobody\knows-me.exe"] {
            assert_eq!(ask(key, "inverted").unwrap_err().code, -32602, "{key}");
        }
        assert!(!file.exists(), "a refused key writes nothing");
        let malformed = handle_command("dock.icon_contrast", &json!({ "app_key": "a" }), "d");
        assert_eq!(malformed.unwrap_err().code, -32602);

        // A key a window made known is accepted; a later version's value is Auto.
        let key = r"c:\icon-contrast-test\known.exe";
        KNOWN_APPS.write().unwrap().insert(
            key.to_owned(),
            KnownApp {
                identity: AppIdentity::Exe(key.to_owned()),
                icon: None,
                exe: None,
            },
        );
        ask(key, "inverted").unwrap();
        assert_eq!(icon_contrast::choices()[key], IconContrast::Inverted);
        ask(key, "original").unwrap();
        assert_eq!(icon_contrast::choices()[key], IconContrast::Original);
        ask(key, "sepia").unwrap();
        assert!(
            icon_contrast::choices().is_empty(),
            "unknown is Auto: the key goes"
        );
        ask(key, "inverted").unwrap();
        ask(key, "auto").unwrap();
        assert!(icon_contrast::choices().is_empty());
        let body = std::fs::read_to_string(&file).unwrap();
        assert!(!body.contains(key), "{body}");

        KNOWN_APPS.write().unwrap().remove(key);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pin_that_settles_to_a_new_key_reports_the_move() {
        let pin = PinnedApp::Detailed {
            exe: Some(r"C:\gloof\tentative.exe".into()),
            aumid: Some("Vendor.Tentative".into()),
            label: None,
            tentative: true,
        };
        let mut state = TaskbarState {
            pinned: vec![pin.clone()],
            order: vec![pin_key(&pin).unwrap()],
        };
        let before = pin_key(&pin).unwrap();
        // A window seen by its exe settles the pin to the exe's own identity (no AUMID).
        let identity = AppIdentity::Exe(r"C:\gloof\tentative.exe".into());
        let mut moves = Vec::new();
        assert!(settle_state_moving(&mut state, &identity, &mut moves));
        assert_eq!(before, "vendor.tentative");
        assert_eq!(
            moves,
            [(before, r"c:\gloof\tentative.exe".to_owned())],
            "the choice follows the key"
        );
        // A settle that keeps the key moves nothing.
        let mut state = TaskbarState {
            pinned: vec![pin],
            order: Vec::new(),
        };
        let mut moves = Vec::new();
        let same = AppIdentity::Aumid("Vendor.Tentative".into());
        assert!(settle_state_moving(&mut state, &same, &mut moves));
        assert!(moves.is_empty());
    }

    #[test]
    fn a_pin_to_a_missing_versioned_exe_is_resolved_as_repaired() {
        let dir = scratch("repaired");
        let (old, new) = (dir.join("app-1"), dir.join("app-2"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("tool.exe"), b"stub").unwrap();
        let missing = old.join("tool.exe").to_string_lossy().into_owned();
        let pin = resolve_pin(&PinnedApp::Path(missing.clone())).expect("resolves");
        assert!(pin.repaired);
        assert_eq!(
            pin.identity.group_key(),
            new.join("tool.exe").to_string_lossy().to_lowercase()
        );
        let present = new.join("tool.exe").to_string_lossy().into_owned();
        assert!(!resolve_pin(&PinnedApp::Path(present)).unwrap().repaired);
        let aumid = PinnedApp::Detailed {
            exe: Some(missing),
            aumid: Some("Vendor.Tool".into()),
            label: None,
            tentative: false,
        };
        assert!(
            !resolve_pin(&aumid).unwrap().repaired,
            "an AUMID key is stable"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
