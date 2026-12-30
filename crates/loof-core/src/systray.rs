//! Systray adapter: plugs [`loof_winsys::systray`] (spy host) into the
//! [`loof_ipc::systray`] protocol.
//!
//! - **Publisher**: a thread runs [`loof_winsys::systray::run`], maintains the icons' state,
//!   **extracts their `hIcon` as PNG** (same cache/URL as the windows — [`icons`]) and
//!   **republishes a complete `Snapshot`** on the [`ipc::TOPIC_SYSTRAY`] topic on every change
//!   (replayed on subscription by the [`Publisher`]).
//! - **Command handler**: `systray.activate` → sends the click back to the owner app through
//!   [`loof_winsys::systray::activate`], finding `(owner, uid, callback, version)` by the key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use loof_ipc::RpcError;
use loof_ipc::systray::{self as ipc, SystrayEvent, SystrayIcon};
use loof_winsys::icons;
use loof_winsys::systray::{self as sys, Button, SystrayEvent as WsEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;

use crate::dock::icon_cache_dir;
use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};
use crate::state_store::StateStore;
use crate::state_store::write_atomic;

/// Virtual host that serves the icon cache (mapped on the UI host side).
const ICON_HOST: &str = "loof.icons";
const HANDOFF_CACHE_SCHEMA: u32 = 1;
const HANDOFF_CACHE_MAX_AGE: Duration = Duration::from_secs(30);
const HANDOFF_CACHE_REFRESH_INTERVAL: Duration = Duration::from_secs(5);

/// Per-icon data (interaction + inspection), shared between the publisher thread (which
/// feeds it) and the command handler (which reads it). A `Mutex` is enough (stable icon config).
#[derive(Clone)]
struct Interact {
    owner: i64,
    uid: u32,
    callback: u32,
    version: u32,
    exe: Option<String>,
}
static ITEMS: OnceLock<Mutex<HashMap<String, Interact>>> = OnceLock::new();

fn items() -> &'static Mutex<HashMap<String, Interact>> {
    ITEMS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn contains_item(owner: i64, uid: u32) -> bool {
    let id = id_of(owner, uid);
    items()
        .lock()
        .map(|items| items.contains_key(&id))
        .unwrap_or(false)
}

#[derive(Debug, Serialize, Deserialize)]
struct SystrayHandoffCache {
    schema: u32,
    saved_unix_ms: u64,
    items: Vec<CachedTrayItem>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CachedTrayItem {
    owner: i64,
    uid: u32,
    callback: u32,
    version: u32,
    tooltip: String,
    exe: Option<String>,
    pid: u32,
    process_started: u64,
}

fn handoff_cache_path() -> Option<PathBuf> {
    loof_profile::Profile::current()
        .ok()?
        .local_dir()
        .map(|directory| directory.join("systray-handoff.json"))
}

fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn same_executable(expected: Option<&str>, current: Option<&str>) -> bool {
    match (expected, current) {
        (Some(expected), Some(current)) => expected.eq_ignore_ascii_case(current),
        (None, _) => true,
        (Some(_), None) => false,
    }
}

fn handoff_is_fresh(schema: u32, saved_unix_ms: u64, now: u64) -> bool {
    let max_age_ms = HANDOFF_CACHE_MAX_AGE.as_millis() as u64;
    schema == HANDOFF_CACHE_SCHEMA && now >= saved_unix_ms && now - saved_unix_ms <= max_age_ms
}

fn handoff_cache_refresh_due(last_refresh: &mut Instant, now: Instant) -> bool {
    if now.duration_since(*last_refresh) < HANDOFF_CACHE_REFRESH_INTERVAL {
        return false;
    }
    *last_refresh = now;
    true
}

fn restore_cached_item(
    cached: CachedTrayItem,
    identity: sys::TrayOwnerIdentity,
) -> Option<sys::TrayItem> {
    if identity.pid != cached.pid
        || identity.started != cached.process_started
        || !same_executable(cached.exe.as_deref(), identity.exe.as_deref())
    {
        return None;
    }
    Some(sys::TrayItem {
        owner: cached.owner,
        uid: cached.uid,
        callback: cached.callback,
        // An HICON can be destroyed by the application as soon as Shell_NotifyIcon returns.
        // The restore therefore goes through the AUMID/exe fallback instead of reusing a handle.
        icon: 0,
        version: cached.version,
        tooltip: cached.tooltip,
        exe: identity.exe.or(cached.exe),
    })
}

fn load_handoff_items() -> Vec<sys::TrayItem> {
    let Some(path) = handoff_cache_path() else {
        return Vec::new();
    };
    let body = match std::fs::read_to_string(&path) {
        Ok(body) => body,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            eprintln!(
                "[systray] handoff cache unreadable, ignored ({}): {error}",
                path.display()
            );
            return Vec::new();
        }
    };
    let cache: SystrayHandoffCache = match serde_json::from_str(&body) {
        Ok(cache) => cache,
        Err(error) => {
            eprintln!(
                "[systray] handoff cache invalid, ignored ({}): {error}",
                path.display()
            );
            return Vec::new();
        }
    };
    let now = unix_ms_now();
    if !handoff_is_fresh(cache.schema, cache.saved_unix_ms, now) {
        return Vec::new();
    }

    let mut restored = Vec::new();
    for cached in cache.items {
        let Some(identity) = sys::owner_identity(cached.owner) else {
            continue;
        };
        if let Some(item) = restore_cached_item(cached, identity) {
            restored.push(item);
        }
    }
    if !restored.is_empty() {
        eprintln!(
            "[systray] {} icon(s) restored from the previous handoff",
            restored.len()
        );
    }
    restored
}

fn persist_handoff_items(items: impl IntoIterator<Item = sys::TrayItem>) {
    let Some(path) = handoff_cache_path() else {
        return;
    };
    let cached = items
        .into_iter()
        .filter_map(|item| {
            let identity = sys::owner_identity(item.owner)?;
            Some(CachedTrayItem {
                owner: item.owner,
                uid: item.uid,
                callback: item.callback,
                version: item.version,
                tooltip: item.tooltip,
                exe: identity.exe.or(item.exe),
                pid: identity.pid,
                process_started: identity.started,
            })
        })
        .collect();
    let cache = SystrayHandoffCache {
        schema: HANDOFF_CACHE_SCHEMA,
        saved_unix_ms: unix_ms_now(),
        items: cached,
    };
    let result = serde_json::to_vec_pretty(&cache)
        .map_err(std::io::Error::other)
        .and_then(|body| write_atomic(&path, &body));
    if let Err(error) = result {
        eprintln!(
            "[systray] handoff cache could not be written ({}): {error}",
            path.display()
        );
    }
}

// ---- Global state of the systray module, stored under the name of an owner surface ----
// The order (drag-reorder) AND the pinned apps live in `%APPDATA%\loof\<surface>-systray.json`
// (`{ pinned, order }`). The document is created even when empty: the renderer no longer has a
// config seed to keep. On migration, a valid consolidated JSON always wins; otherwise the old files
// win over the old `pinned` option, which is only removed from the TOML after a successful write.

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, Default)]
struct SystrayPersist {
    #[serde(default)]
    pinned: Vec<String>,
    #[serde(default)]
    order: Vec<String>,
    /// Product applications already pinned once by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    seeded: Vec<String>,
}

#[derive(serde::Deserialize)]
struct LegacySystrayPersist {
    #[serde(default)]
    pinned: Option<Vec<String>>,
    #[serde(default)]
    order: Vec<String>,
}

/// Owner surface of the storage: first historical carrier Bar, otherwise first Dock.
/// All the projections share this document; compatibility default `bar`.
static SYSTRAY_STATE_NAME: OnceLock<String> = OnceLock::new();
static STATE_STORE: LazyLock<Mutex<Option<Arc<StateStore<SystrayPersist>>>>> =
    LazyLock::new(|| Mutex::new(None));

fn systray_surface() -> String {
    SYSTRAY_STATE_NAME
        .get()
        .cloned()
        .unwrap_or_else(|| "bar".to_string())
}

/// The surface whose `<surface>-systray.json` holds the state: the file that held it so
/// far, the most recently written `*-systray.json`, stays the authority. Moving the Module, adding
/// it to an earlier surface or removing it never abandons its pins and order, and a file left
/// from an earlier composition, older, never comes back. The composition's surface, `preferred`,
/// names a new file only when there is none (an existing document stays the authority,
/// without migration).
pub fn state_owner(preferred: &str) -> String {
    crate::config::config_path()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .map_or_else(
            || preferred.to_owned(),
            |dir| state_owner_in(&dir, preferred),
        )
}

fn state_owner_in(dir: &Path, preferred: &str) -> String {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let surface = name.strip_suffix("-systray.json")?;
            let modified = entry.metadata().ok()?.modified().ok()?;
            (!surface.is_empty()).then(|| (modified, surface.to_owned()))
        })
        .max()
        .map_or_else(|| preferred.to_owned(), |(_, surface)| surface)
}

/// State file: `%APPDATA%\gloof\<surface>-systray.json`.
fn state_file() -> Option<PathBuf> {
    crate::config::config_path().and_then(|p| {
        p.parent()
            .map(|d| d.join(format!("{}-systray.json", systray_surface())))
    })
}

fn state_store() -> std::io::Result<Arc<StateStore<SystrayPersist>>> {
    let mut slot = STATE_STORE
        .lock()
        .map_err(|_| std::io::Error::other("systray state store registry poisoned"))?;
    if let Some(store) = slot.as_ref() {
        return Ok(store.clone());
    }
    let path = state_file().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "config folder not found")
    })?;
    let store = Arc::new(StateStore::open(path)?);
    if store
        .snapshot()
        .is_ok_and(|state| names_legacy_core(&state))
    {
        store.mutate(rename_legacy_core)?;
    }
    *slot = Some(store.clone());
    Ok(store)
}

/// The state still names the core's icon by the executable of the `loof` era.
fn names_legacy_core(state: &SystrayPersist) -> bool {
    state
        .pinned
        .iter()
        .chain(&state.order)
        .chain(&state.seeded)
        .any(|key| legacy_core_key(key).is_some())
}

/// Gives the core's icon its gloof identity in pins, order and seeds, so that it keeps its place
/// and is not seeded a second time.
fn rename_legacy_core(state: &mut SystrayPersist) {
    for key in state
        .pinned
        .iter_mut()
        .chain(&mut state.order)
        .chain(&mut state.seeded)
    {
        if let Some(renamed) = legacy_core_key(key) {
            *key = renamed;
        }
    }
    for keys in [&mut state.pinned, &mut state.order, &mut state.seeded] {
        let mut seen = std::collections::HashSet::new();
        keys.retain(|key| seen.insert(key.clone()));
    }
}

/// `loof-core` or `loof-core:<uid>` under the gloof stem, else `None`.
fn legacy_core_key(key: &str) -> Option<String> {
    let rest = key.strip_prefix(loof_profile::install::LEGACY_CORE_STEM)?;
    (rest.is_empty() || rest.starts_with(':'))
        .then(|| format!("{}{rest}", loof_profile::install::CORE_STEM))
}

fn load_state() -> std::io::Result<SystrayPersist> {
    state_store()?.snapshot()
}

/// Persists the order while preserving the pinned apps of the same document (read-modify-write).
fn save_order(order: &[String]) -> std::io::Result<()> {
    state_store()?.mutate(|state| state.order = order.to_vec())
}

/// Persists the pinned apps while preserving the order of the same document.
fn save_pins(pins: &[String]) -> std::io::Result<()> {
    state_store()?.mutate(|state| state.pinned = pins.to_vec())
}

/// Pins `app`, the product's control icon, at the head and only once: visible by
/// default, it then stays where the user puts it, collapsed included.
fn seed_product_pin(state: &mut SystrayPersist, app: &str) {
    if state.seeded.iter().any(|seeded| seeded == app) {
        return;
    }
    state.seeded.push(app.to_owned());
    if !state.pinned.iter().any(|pinned| pinned == app) {
        state.pinned.insert(0, app.to_owned());
    }
}

fn pin_product_icon_once(app: &str) {
    if load_state().is_ok_and(|state| state.seeded.iter().any(|seeded| seeded == app)) {
        return;
    }
    let seeded = state_store().and_then(|store| store.mutate(|state| seed_product_pin(state, app)));
    if let Err(error) = seeded {
        eprintln!("[loof-core] product systray icon not pinned by default ({error})");
    }
}

fn initialize_state_file(file: &Path, config_seed: Option<&[String]>) -> std::io::Result<bool> {
    if file.exists() {
        // An explicit persisted list wins. A legacy order-only document still needs to absorb the
        // config seed before that seed can be removed. Malformed state is preserved for a later retry.
        let body = std::fs::read_to_string(file)?;
        let legacy: LegacySystrayPersist = serde_json::from_str(&body).map_err(|error| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid state file {}: {error}", file.display()),
            )
        })?;
        if legacy.pinned.is_some() {
            return Ok(config_seed.is_some());
        }
        let state = SystrayPersist {
            pinned: config_seed.unwrap_or_default().to_vec(),
            order: legacy.order,
            seeded: Vec::new(),
        };
        let body = serde_json::to_vec_pretty(&state).map_err(std::io::Error::other)?;
        write_atomic(file, &body)?;
        return Ok(config_seed.is_some());
    }
    let dir = file.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "systray state directory missing",
        )
    })?;
    let read_vec = |name: &str| -> Option<Vec<String>> {
        std::fs::read_to_string(dir.join(name))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
    };
    let old_order = read_vec("systray-order.json");
    let old_pins = read_vec("systray-pins.json");
    let state = SystrayPersist {
        pinned: old_pins.unwrap_or_else(|| config_seed.unwrap_or_default().to_vec()),
        order: old_order.unwrap_or_default(),
        seeded: Vec::new(),
    };
    let body = serde_json::to_vec_pretty(&state).map_err(std::io::Error::other)?;
    write_atomic(file, &body)?;

    // Only switches the old files to `.bak` IF the consolidated JSON was actually written:
    // otherwise we would lose the sources without having persisted the target (systray pinned apps
    // lost). Failed write → the originals stay in place, the migration is retried at the next
    // launch.
    for name in ["systray-order.json", "systray-pins.json"] {
        let old = dir.join(name);
        if old.exists() {
            let bak = dir.join(format!("{name}.bak"));
            let _ = std::fs::remove_file(&bak); // `rename` fails if the target exists (Windows)
            let _ = std::fs::rename(&old, &bak);
        }
    }
    Ok(config_seed.is_some())
}

/// Sets the host surface, creates the explicit state and migrates the old sources if needed.
/// Returns `true` only when a config seed can be removed without loss.
pub fn init_systray_state(surface: &str, config_seed: Option<&[String]>) -> bool {
    let _ = SYSTRAY_STATE_NAME.set(surface.to_string());
    let Some(file) = state_file() else {
        return false;
    };
    match initialize_state_file(&file, config_seed) {
        Ok(seed_can_be_removed) => seed_can_be_removed,
        Err(error) => {
            eprintln!("[loof-core] systray state not initialized, config seed kept ({error})");
            false
        }
    }
}

/// Republishes the current snapshot on the topic (installed by [`register_systray_publisher`]):
/// commands that change the presentation (`reorder`, `pins`) thus refresh the `latest`
/// replayed on subscription — without this, a relaunched bar would start from the pre-drag state.
type Republish = Arc<dyn Fn() + Send + Sync>;
static REPUBLISH: LazyLock<RwLock<Option<Republish>>> = LazyLock::new(|| RwLock::new(None));

fn republish() {
    let callback = REPUBLISH.read().ok().and_then(|value| value.clone());
    if let Some(f) = callback {
        f();
    }
}

/// Stable, readable key of an icon (`owner` in hex + `uid`).
fn id_of(owner: i64, uid: u32) -> String {
    format!("{owner:x}:{uid}")
}

/// **Stable** app key for pinning/ordering: basename of the exe without extension, lowercase
/// (e.g. `C:\...\1Password.exe` → `1password`). Survives restarts (unlike the HWND).
fn app_key(exe: &str) -> String {
    Path::new(exe)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn icon_order_key(app: &str, uid: u32) -> String {
    if app.is_empty() {
        String::new()
    } else {
        format!("{app}:{uid}")
    }
}

fn persisted_order_position(order: &[String], icon: &SystrayIcon) -> usize {
    order
        .iter()
        .position(|key| key == &icon.order_key)
        // Compatibility with earlier states, ordered by app key.
        .or_else(|| order.iter().position(|key| key == &icon.app))
        .unwrap_or(usize::MAX)
}

/// Icon URL: the **tray's `hIcon`** first; **fallback to the app's identity** (packaged AUMID,
/// otherwise exe) through the shell if the drawing fails. Some hardened processes (1Password,
/// SteelSeries GG) do not let their `hIcon` be drawn cross-process; some packaged stubs
/// (`WhatsApp.Root`) provide no usable icon but expose their real logo through `AppsFolder`.
fn extract_icon(
    owner: i64,
    hicon: i64,
    exe: Option<&str>,
    id: &str,
    cache_dir: &Path,
) -> Option<String> {
    let png = icons::extract_hicon(hicon, id, cache_dir).or_else(|| {
        let identity = sys::app_identity(owner, exe);
        let exe = exe.map(str::to_owned);
        icons::extract(0, &identity, &exe, cache_dir).png
    })?;
    png.file_name()
        .map(|f| format!("https://{ICON_HOST}/{}", f.to_string_lossy()))
}

/// Current state of the tray icons, kept by diffing the [`WsEvent`]s.
struct SystrayState {
    icons: HashMap<String, SystrayIcon>,
    raw: HashMap<String, sys::TrayItem>,
    cache_dir: PathBuf,
}

impl SystrayState {
    /// Applies a native event: updates the presented icon, the interaction map, and
    /// (re)extracts the PNG icon.
    fn apply(&mut self, ev: WsEvent) {
        match ev {
            WsEvent::Added(it) | WsEvent::Modified(it) => {
                let id = id_of(it.owner, it.uid);
                self.raw.insert(id.clone(), it.clone());
                items().lock().unwrap().insert(
                    id.clone(),
                    Interact {
                        owner: it.owner,
                        uid: it.uid,
                        callback: it.callback,
                        version: it.version,
                        exe: it.exe.clone(),
                    },
                );
                let app = it.exe.as_deref().map(app_key).unwrap_or_default();
                let order_key = icon_order_key(&app, it.uid);
                let system = it.tooltip == "gloof" && app == loof_profile::install::CORE_STEM;
                if system {
                    pin_product_icon_once(&app);
                }
                let icon = extract_icon(it.owner, it.icon, it.exe.as_deref(), &id, &self.cache_dir);
                self.icons.insert(
                    id.clone(),
                    SystrayIcon {
                        id,
                        app,
                        order_key,
                        system,
                        tooltip: it.tooltip,
                        icon,
                    },
                );
            }
            WsEvent::Removed { owner, uid } => {
                let id = id_of(owner, uid);
                self.raw.remove(&id);
                items().lock().unwrap().remove(&id);
                self.icons.remove(&id);
                icons::release_cache_key(&self.cache_dir, &id);
            }
        }
    }

    /// Payload of a complete `Snapshot`, **sorted by the user order** (persisted icon keys)
    /// then by `id` (icons outside the order go last, deterministically). The old app keys
    /// remain understood. Also carries the persisted pinning state.
    fn snapshot_payload(&self) -> Value {
        let persisted = load_state().unwrap_or_else(|error| {
            eprintln!("[loof-core] systray state unreadable, kept without overwriting ({error})");
            SystrayPersist::default()
        });
        let mut icons: Vec<SystrayIcon> = self.icons.values().cloned().collect();
        icons.sort_by(|a, b| {
            persisted_order_position(&persisted.order, a)
                .cmp(&persisted_order_position(&persisted.order, b))
                .then_with(|| a.id.cmp(&b.id))
        });
        SystrayEvent::Snapshot {
            icons,
            pinned: persisted.pinned,
        }
        .to_payload()
    }
}

/// Starts the spy host + systray publisher (dedicated thread, independent of UI restarts).
/// Publishes on `systray`; the [`Publisher`] replays the last snapshot when a Bar or a Dock
/// subscribes.
pub fn register_systray_publisher(supervisor: &mut ServiceSupervisor, publisher: Arc<Publisher>) {
    supervisor.spawn("systray", move |context| {
        run_systray_publisher(context, publisher.clone())
    });
}

/// Diagnostic (`LOOF_TRACE_FRAMES`): every 5 s, tray events per exe and kind
/// of change (icon, tooltip, identical).
fn trace_tray_event(raw: &HashMap<String, sys::TrayItem>, ev: &WsEvent) {
    type Counts = (Option<Instant>, HashMap<String, u32>);
    static COUNTS: LazyLock<Mutex<Counts>> = LazyLock::new(|| Mutex::new((None, HashMap::new())));
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| std::env::var_os("LOOF_TRACE_FRAMES").is_some()) {
        return;
    }
    let key = match ev {
        WsEvent::Added(it) => format!("{:?} added", it.exe),
        WsEvent::Modified(it) => {
            let what = match raw.get(&id_of(it.owner, it.uid)) {
                None => "unknown change",
                Some(old) if old == it => "identical",
                Some(old) if old.icon != it.icon && old.tooltip != it.tooltip => "icon+tooltip",
                Some(old) if old.icon != it.icon => "icon",
                Some(old) if old.tooltip != it.tooltip => "tooltip",
                Some(_) => "other",
            };
            format!("{:?} {what}", it.exe)
        }
        WsEvent::Removed { .. } => "removed".to_owned(),
    };
    let Ok(mut counts) = COUNTS.lock() else {
        return;
    };
    *counts.1.entry(key).or_default() += 1;
    let since = *counts.0.get_or_insert_with(Instant::now);
    if since.elapsed() >= Duration::from_secs(5) {
        let mut top: Vec<_> = counts.1.drain().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1));
        let top: Vec<String> = top
            .iter()
            .take(6)
            .map(|(key, n)| format!("{key} {:.1}/s", *n as f32 / 5.0))
            .collect();
        eprintln!("[loof-core] systray: {}", top.join(" ; "));
        counts.0 = Some(Instant::now());
    }
}

fn run_systray_publisher(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    // COM (STA): required by the icon **fallback** through the shell (`icons::extract` on the exe);
    // the `hIcon` (GDI) path does not need it. The systray tracking has its own message pump.
    // SAFETY: COM init at the head of the thread.
    let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED)?;
    let cache_dir = icon_cache_dir();
    let _ = std::fs::create_dir_all(&cache_dir);
    items().lock().unwrap().clear();
    let restored = load_handoff_items();
    let mut initial_state = SystrayState {
        icons: HashMap::new(),
        raw: HashMap::new(),
        cache_dir,
    };
    for item in &restored {
        initial_state.apply(WsEvent::Added(item.clone()));
    }
    let state = Arc::new(Mutex::new(initial_state));
    // Initial snapshot restored in `latest`: a bar does not flash empty during a handoff.
    publisher.publish(ipc::TOPIC_SYSTRAY, state.lock().unwrap().snapshot_payload());

    // On-demand republication (reorder/pins): refreshes the topic's `latest` from the current
    // state, without waiting for the next tray event.
    if let Ok(mut republish) = REPUBLISH.write() {
        let state = state.clone();
        let publisher = publisher.clone();
        *republish = Some(Arc::new(move || {
            let payload = state.lock().unwrap().snapshot_payload();
            publisher.publish(ipc::TOPIC_SYSTRAY, payload);
        }));
    }

    let pubc = publisher.clone();
    let event_state = state.clone();
    let refresh_state = state.clone();
    let stop_context = context.clone();
    let heartbeat_context = context.clone();
    let mut last_cache_refresh = Instant::now();
    // What the surfaces were last sent: an icon set again under a new handle, or a field the
    // snapshot does not carry, changes the raw item but not what they show.
    let mut last_published = None;
    sys::run(
        restored,
        move |ev| {
            // An icon added or removed is checkpointed immediately; a modification waits for the
            // periodic refresh below (5 s): some apps re-set their icon every second.
            let immediate = !matches!(ev, WsEvent::Modified(_));
            let (payload, checkpoint) = {
                let mut s = event_state.lock().unwrap();
                trace_tray_event(&s.raw, &ev);
                // Re-setting the same icon and tooltip changes nothing: no extraction, no publish.
                if let WsEvent::Modified(it) = &ev
                    && s.raw.get(&id_of(it.owner, it.uid)) == Some(it)
                {
                    return;
                }
                s.apply(ev);
                (
                    s.snapshot_payload(),
                    immediate.then(|| s.raw.values().cloned().collect::<Vec<_>>()),
                )
            };
            // The periodic refresh below keeps the snapshot fresh even when the tray is idle, so
            // an abrupt process kill cannot turn a valid long-lived icon into an expired cache.
            if let Some(checkpoint) = checkpoint {
                persist_handoff_items(checkpoint);
            }
            if last_published.as_ref() == Some(&payload) {
                return;
            }
            last_published = Some(payload.clone());
            pubc.publish(ipc::TOPIC_SYSTRAY, payload);
        },
        move || stop_context.is_stopping(),
        move || {
            heartbeat_context.heartbeat();
            let now = Instant::now();
            if handoff_cache_refresh_due(&mut last_cache_refresh, now) {
                let checkpoint = refresh_state
                    .lock()
                    .unwrap()
                    .raw
                    .values()
                    .cloned()
                    .collect::<Vec<_>>();
                persist_handoff_items(checkpoint);
            }
        },
    );
    let handoff_items = state
        .lock()
        .unwrap()
        .raw
        .values()
        .cloned()
        .collect::<Vec<_>>();
    persist_handoff_items(handoff_items);
    Ok(())
}

/// Executes a systray command (UI → core): `systray.activate` sends the click back to the owner.
pub fn handle_command(method: &str, params: &Value) -> Result<Value, RpcError> {
    match method {
        ipc::method::ACTIVATE => {
            let r: ipc::ActivateRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            let entry = items().lock().unwrap().get(&r.id).cloned();
            let Some(it) = entry else {
                return Err(RpcError {
                    code: -32602,
                    message: format!("unknown tray icon: {}", r.id),
                });
            };
            // `double` = second click of a left double-click (the first one arrived as `left`,
            // as Windows does). Any other value → plain left click.
            let button = match r.button.as_str() {
                "right" => Button::Right,
                "double" => Button::LeftDouble,
                _ => Button::Left,
            };
            let shell_owned = it.exe.as_deref().is_some_and(|path| {
                std::path::Path::new(path)
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
            });
            if shell_owned && it.callback == 0 {
                loof_winsys::shell::open_quick_settings().map_err(|message| RpcError {
                    code: -32040,
                    message,
                })?;
            } else {
                sys::activate(
                    it.owner,
                    it.uid,
                    it.callback,
                    it.version,
                    button,
                    shell_owned,
                );
            }
            Ok(json!("ok"))
        }
        ipc::method::INFO => {
            let r: ipc::InfoRef = serde_json::from_value(params.clone()).map_err(|e| RpcError {
                code: -32602,
                message: format!("invalid params: {e}"),
            })?;
            let it = items().lock().unwrap().get(&r.id).cloned();
            let Some(it) = it else {
                return Err(RpcError {
                    code: -32602,
                    message: format!("unknown tray icon: {}", r.id),
                });
            };
            // Inspection details (Alt+right click → shared popup `tray_info` view): owner HWND,
            // executable and callback contract.
            Ok(json!({
                "hwnd": format!("0x{:x}", it.owner),
                "uid": it.uid,
                "callback": format!("0x{:x}", it.callback),
                "version": it.version,
                "exe": it.exe,
            }))
        }
        ipc::method::REORDER => {
            let r: ipc::ReorderRef =
                serde_json::from_value(params.clone()).map_err(|e| RpcError {
                    code: -32602,
                    message: format!("invalid params: {e}"),
                })?;
            save_order(&r.order).map_err(|error| RpcError {
                code: -32000,
                message: format!("could not write the state: {error}"),
            })?;
            republish();
            Ok(json!("ok"))
        }
        ipc::method::PINS => {
            let r: ipc::PinsRef = serde_json::from_value(params.clone()).map_err(|e| RpcError {
                code: -32602,
                message: format!("invalid params: {e}"),
            })?;
            save_pins(&r.pinned).map_err(|error| RpcError {
                code: -32000,
                message: format!("could not write the state: {error}"),
            })?;
            republish();
            Ok(json!("ok"))
        }
        other => Err(RpcError {
            code: -32601,
            message: format!("unknown systray method '{other}'"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cached_item() -> CachedTrayItem {
        CachedTrayItem {
            owner: 0x1234,
            uid: 7,
            callback: 0x401,
            version: 4,
            tooltip: "WhatsApp".to_owned(),
            exe: Some(r"C:\Apps\WhatsApp.Root.exe".to_owned()),
            pid: 42,
            process_started: 99,
        }
    }

    fn owner_identity() -> sys::TrayOwnerIdentity {
        sys::TrayOwnerIdentity {
            pid: 42,
            started: 99,
            exe: Some(r"c:\apps\WHATSAPP.ROOT.EXE".to_owned()),
        }
    }

    fn state_test_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "loof-systray-state-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[test]
    fn handoff_cache_is_strictly_bounded_and_versioned() {
        let ttl = HANDOFF_CACHE_MAX_AGE.as_millis() as u64;
        assert!(handoff_is_fresh(HANDOFF_CACHE_SCHEMA, 1_000, 1_000));
        assert!(handoff_is_fresh(HANDOFF_CACHE_SCHEMA, 1_000, 1_000 + ttl));
        assert!(!handoff_is_fresh(HANDOFF_CACHE_SCHEMA, 1_000, 1_001 + ttl));
        assert!(!handoff_is_fresh(HANDOFF_CACHE_SCHEMA + 1, 1_000, 1_000));
        assert!(!handoff_is_fresh(HANDOFF_CACHE_SCHEMA, 1_001, 1_000));
    }

    #[test]
    fn idle_cache_is_refreshed_well_inside_its_recovery_window() {
        assert!(HANDOFF_CACHE_REFRESH_INTERVAL * 2 < HANDOFF_CACHE_MAX_AGE);
        let start = Instant::now();
        let mut last_refresh = start;
        assert!(!handoff_cache_refresh_due(
            &mut last_refresh,
            start + HANDOFF_CACHE_REFRESH_INTERVAL - Duration::from_millis(1)
        ));
        let due = start + HANDOFF_CACHE_REFRESH_INTERVAL;
        assert!(handoff_cache_refresh_due(&mut last_refresh, due));
        assert_eq!(last_refresh, due);
        assert!(!handoff_cache_refresh_due(
            &mut last_refresh,
            due + Duration::from_millis(1)
        ));
    }

    #[test]
    fn cached_item_requires_the_exact_process_instance() {
        let restored = restore_cached_item(cached_item(), owner_identity()).unwrap();
        assert_eq!(restored.owner, 0x1234);
        assert_eq!(restored.callback, 0x401);
        assert_eq!(restored.version, 4);
        assert_eq!(restored.tooltip, "WhatsApp");
        assert_eq!(restored.icon, 0, "a cached HICON must never be reused");

        let mut reused_pid = owner_identity();
        reused_pid.started += 1;
        assert!(restore_cached_item(cached_item(), reused_pid).is_none());

        let mut other_exe = owner_identity();
        other_exe.exe = Some(r"C:\Apps\Other.exe".to_owned());
        assert!(restore_cached_item(cached_item(), other_exe).is_none());
    }

    #[test]
    fn the_product_icon_is_pinned_first_only_once() {
        let mut state = SystrayPersist {
            pinned: vec!["steam".into()],
            ..Default::default()
        };
        seed_product_pin(&mut state, "loof-core");
        assert_eq!(state.pinned, ["loof-core", "steam"]);
        // Collapsed by the user, it is not pinned again.
        state.pinned.retain(|app| app != "loof-core");
        seed_product_pin(&mut state, "loof-core");
        assert_eq!(state.pinned, ["steam"]);
        // Already placed by the user before, it keeps its position.
        let mut placed = SystrayPersist {
            pinned: vec!["steam".into(), "loof-core".into()],
            ..Default::default()
        };
        seed_product_pin(&mut placed, "loof-core");
        assert_eq!(placed.pinned, ["steam", "loof-core"]);
    }

    /// The core's icon keeps its place, and its seed, under the gloof executable.
    #[test]
    fn the_core_icon_of_the_loof_era_takes_its_gloof_identity() {
        let mut state = SystrayPersist {
            pinned: vec!["steam".into(), "loof-core".into(), "loof-coreish".into()],
            order: vec![
                "loof-core:1".into(),
                "steam:7".into(),
                "gloof-core:1".into(),
            ],
            seeded: vec!["loof-core".into()],
        };
        assert!(names_legacy_core(&state));
        rename_legacy_core(&mut state);
        assert_eq!(state.pinned, ["steam", "gloof-core", "loof-coreish"]);
        // A key already under the new name is not duplicated.
        assert_eq!(state.order, ["gloof-core:1", "steam:7"]);
        assert_eq!(state.seeded, ["gloof-core"]);
        assert!(!names_legacy_core(&state));
        // Seeded under its new name, the icon is not pinned again by default.
        state.pinned.retain(|app| app != "gloof-core");
        seed_product_pin(&mut state, loof_profile::install::CORE_STEM);
        assert_eq!(state.pinned, ["steam", "loof-coreish"]);
    }

    /// The state stays where it is when the Module moves, and a new file is only made when
    /// there is none.
    #[test]
    fn the_state_file_does_not_follow_the_module() {
        let dir = state_test_dir("sticky-owner");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Nothing yet: the composition's surface.
        assert_eq!(state_owner_in(&dir, "dock"), "dock");

        let write = |name: &str, age_s: u64| {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age_s))
                .unwrap();
        };
        write("bar-systray.json", 60);
        write("old-systray.json", 3_600);
        write("bar-systray.json.bak", 0);
        // The Module moved to a Dock: the state stays in the Bar's file, the most recent.
        assert_eq!(state_owner_in(&dir, "dock"), "bar");
        // A file the Dock kept from an earlier composition, older, does not come back.
        write("dock-systray.json", 7_200);
        assert_eq!(state_owner_in(&dir, "dock"), "bar");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_consolidated_state_wins_over_the_config_seed() {
        let dir = state_test_dir("existing-wins");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bar-systray.json");
        let original = r#"{"pinned":["state-app"],"order":["state-app"]}"#;
        std::fs::write(&file, original).unwrap();

        assert!(initialize_state_file(&file, Some(&["config-app".into()])).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_order_only_state_absorbs_the_seed_before_cleanup() {
        let dir = state_test_dir("order-only");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bar-systray.json");
        std::fs::write(&file, r#"{"order":["slack","sharex"]}"#).unwrap();

        assert!(initialize_state_file(&file, Some(&["sharex".into()])).unwrap());
        let persisted: SystrayPersist =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(persisted.pinned, ["sharex"]);
        assert_eq!(persisted.order, ["slack", "sharex"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_state_absorbs_the_config_seed_and_legacy_order_atomically() {
        let dir = state_test_dir("seed");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bar-systray.json");
        std::fs::write(dir.join("systray-order.json"), r#"["second","first"]"#).unwrap();

        assert!(initialize_state_file(&file, Some(&["first".into(), "second".into()])).unwrap());
        let persisted: SystrayPersist =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(persisted.pinned, ["first", "second"]);
        assert_eq!(persisted.order, ["second", "first"]);
        assert!(dir.join("systray-order.json.bak").exists());
        assert!(!dir.join("systray-order.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_existing_state_is_preserved_and_blocks_seed_removal() {
        let dir = state_test_dir("malformed");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bar-systray.json");
        let original = "{not-json";
        std::fs::write(&file, original).unwrap();

        assert!(initialize_state_file(&file, Some(&["config-app".into()])).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn per_icon_order_distinguishes_explorer_tray_items_and_accepts_legacy_app_keys() {
        let icon = |uid| SystrayIcon {
            id: format!("owner:{uid}"),
            app: "explorer".into(),
            order_key: icon_order_key("explorer", uid),
            system: false,
            tooltip: String::new(),
            icon: None,
        };
        let bluetooth = icon(0);
        let volume = icon(100);
        let order = vec!["explorer:100".into(), "explorer:0".into()];

        assert_eq!(persisted_order_position(&order, &volume), 0);
        assert_eq!(persisted_order_position(&order, &bluetooth), 1);
        assert_eq!(persisted_order_position(&["explorer".into()], &volume), 0);
    }
}
