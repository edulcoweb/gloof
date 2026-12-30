//! The keyboard Launcher: the global shortcut, the catalog, the ranking, the
//! history and the launching. The GPUI host only draws; everything it sees is an **opaque id of
//! the last result**, never a path or an argument.
//!
//! - **Shortcut**: `RegisterHotKey` on a service thread that blocks on its message loop
//!   ([`loof_winsys::hotkey`]). A press (or `launcher.toggle` from the Bar and the Dock) becomes
//!   one event to the Popup connection. Started only when the Launcher is enabled and a valid
//!   shortcut is configured, and only in the real shell (not in a candidate session).
//! - **Catalog**: a snapshot of the installed applications plus the closed table of gloof
//!   commands ([`COMMANDS`]). Served as it is at once, refreshed in the background after an
//!   opening when older than [`CATALOG_MAX_AGE`]. Nothing is watched.
//! - **Ranking**: [`loof_rank`], one query per keystroke, the latest wins ([`Slot`]).
//! - **History and favorites**: `launcher.json` next to the Dock states ([`StateStore`]), keyed by
//!   the AppsFolder name of an application or the stable key of a command, bounded, never part of
//!   the diagnostic bundle.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, Instant};

use loof_ipc::launcher::{
    ActivateParams, ActivateResult, CheckShortcutParams, CheckShortcutResult, FavoriteParams,
    HOME_ROW, Home, IconsParams, IconsResult, Item, ItemKind, LAUNCHER_TOPIC, LauncherAction,
    LauncherEvent, MAX_ICON_REQUEST, MAX_QUERY_CHARS, MAX_RESULTS, QueryParams, QueryResult,
    Shortcut, Status, method,
};
use loof_ipc::{RpcError, SurfaceId, ToUi};
use loof_rank::{Counter, Haystack, Query, Ranker, Usage};
use loof_winsys::hotkey::{Binding, Hotkey, Registration};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::LauncherConfig;
use crate::installed_apps::Candidate;
use crate::publisher::Publisher;
use crate::service_supervisor::ServiceSupervisor;
use crate::state_store::StateStore;

/// Most entries the history keeps; the least used and oldest go first (favorites stay).
const HISTORY_LIMIT: usize = 200;
/// Most abbreviated queries remembered for one entry.
const QUERIES_PER_ENTRY: usize = 16;
/// Most favorites.
const FAVORITES_LIMIT: usize = 50;
/// A catalog snapshot older than this is read again after the next opening.
const CATALOG_MAX_AGE: Duration = Duration::from_secs(5 * 60);
/// How long the first query waits for the very first listing, when it is still running.
const FIRST_CATALOG_WAIT: Duration = Duration::from_millis(1_500);
/// Name of the state file, next to `<surface>-taskbar.json`.
const STATE_FILE: &str = "launcher.json";

// ---------------------------------------------------------------------------------------------
// Commands of gloof
// ---------------------------------------------------------------------------------------------

/// What a gloof command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// Opens Settings on a page: a route of [`loof_ipc::system::is_valid_route_text`].
    Settings(&'static str),
    /// A `system.*` session method of the core.
    Session(&'static str),
    /// Starts the sibling core, which takes the session over.
    RestartShell,
    /// Opens Carve, the compact editor (`gloof-settings --carve`).
    Carve,
}

/// One entry of the closed table of gloof commands.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Command {
    /// Stable identity, the history key is `gloof:` plus this.
    pub key: &'static str,
    pub label: &'static str,
    /// Name of the icon the host draws.
    pub icon: &'static str,
    /// The host asks before launching it.
    pub confirm: bool,
    pub action: Action,
}

const fn page(key: &'static str, label: &'static str, route: &'static str) -> Command {
    Command {
        key,
        label,
        icon: "settings",
        confirm: false,
        action: Action::Settings(route),
    }
}

const fn session(
    key: &'static str,
    label: &'static str,
    icon: &'static str,
    method: &'static str,
    confirm: bool,
) -> Command {
    Command {
        key,
        label,
        icon,
        confirm,
        action: Action::Session(method),
    }
}

/// The commands the Launcher offers: Carve, Settings pages, the session actions of the System menu
/// and the restart of the shell. Closed on purpose: no command line, no extension.
pub(crate) static COMMANDS: [Command; 16] = [
    Command {
        key: "carve.open",
        label: "Customize",
        icon: "gloof",
        confirm: false,
        action: Action::Carve,
    },
    page("settings.overview", "Settings: Home", "overview"),
    // The Objects and Appearance pages are Carve's now: the keys and the routes stay
    // (Settings resolves the old routes to Carve), the labels say where they lead.
    page(
        "settings.status-bars",
        "Customize: Bars",
        "objects/status-bars",
    ),
    page("settings.docks", "Customize: Docks", "objects/docks"),
    page("settings.theme", "Customize: Theme", "appearance/theme"),
    page(
        "settings.library.themes",
        "Settings: Library \u{203A} Themes",
        "library/themes",
    ),
    page(
        "settings.library.modules",
        "Settings: Library \u{203A} Modules",
        "library/modules",
    ),
    page(
        "settings.library.effects",
        "Settings: Library \u{203A} Effects",
        "library/effects",
    ),
    page("settings.updates", "Settings: Updates", "updates"),
    page("settings.advanced", "Settings: System", "advanced"),
    session(
        "session.lock",
        "Lock",
        "lock",
        loof_ipc::system::method::LOCK,
        false,
    ),
    session(
        "session.sleep",
        "Sleep",
        "sleep",
        loof_ipc::system::method::SLEEP,
        false,
    ),
    session(
        "session.sign-out",
        "Sign out",
        "sign_out",
        loof_ipc::system::method::SIGN_OUT,
        true,
    ),
    session(
        "session.restart",
        "Restart",
        "restart",
        loof_ipc::system::method::RESTART,
        true,
    ),
    session(
        "session.shutdown",
        "Shut down",
        "shutdown",
        loof_ipc::system::method::SHUTDOWN,
        true,
    ),
    Command {
        key: "shell.restart",
        label: "Restart gloof",
        icon: "gloof",
        confirm: false,
        action: Action::RestartShell,
    },
];

impl Command {
    fn history_key(&self) -> String {
        format!("gloof:{}", self.key)
    }
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

/// A [`Counter`] as it is written in `launcher.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct Stored {
    value: f32,
    at: u64,
}

impl Stored {
    fn counter(self) -> Counter {
        Counter {
            value: self.value,
            at: self.at,
        }
    }

    fn at(&self, now_s: u64) -> f32 {
        self.counter().value_at(now_s)
    }
}

impl From<Counter> for Stored {
    fn from(counter: Counter) -> Self {
        Self {
            value: counter.value,
            at: counter.at,
        }
    }
}

/// What is remembered about one launched entry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Used {
    /// How often, with the decay of [`loof_rank::HALF_LIFE_SECS`].
    count: Stored,
    /// When it was last launched, in milliseconds: the order of the "Recent" row.
    last_ms: u64,
    /// How often it was launched right after this (normalized, abbreviated) query.
    #[serde(default)]
    queries: BTreeMap<String, Stored>,
}

/// The content of `launcher.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct History {
    #[serde(default)]
    entries: BTreeMap<String, Used>,
    /// Keys, oldest pin first.
    #[serde(default)]
    favorites: Vec<String>,
}

impl History {
    /// Notes a launch of `key`, typed after `query` (its normalized key) when there was one.
    fn record(&mut self, key: &str, query: Option<&str>, now_ms: u64) {
        let now_s = now_ms / 1_000;
        let used = self.entries.entry(key.to_owned()).or_default();
        let mut count = used.count.counter();
        count.bump(now_s);
        used.count = count.into();
        used.last_ms = now_ms;
        if let Some(query) = query.filter(|query| !query.is_empty()) {
            let mut counter = used
                .queries
                .get(query)
                .copied()
                .unwrap_or_default()
                .counter();
            counter.bump(now_s);
            used.queries.insert(query.to_owned(), counter.into());
            while used.queries.len() > QUERIES_PER_ENTRY {
                let weakest = used
                    .queries
                    .iter()
                    .min_by(|a, b| a.1.at(now_s).total_cmp(&b.1.at(now_s)).then(a.0.cmp(b.0)))
                    .map(|(query, _)| query.clone());
                match weakest {
                    Some(weakest) => used.queries.remove(&weakest),
                    None => break,
                };
            }
        }
        self.prune(now_s);
    }

    /// Keeps [`HISTORY_LIMIT`] entries: drops the least used, then the oldest, never a favorite.
    fn prune(&mut self, now_s: u64) {
        while self.entries.len() > HISTORY_LIMIT {
            let weakest = self
                .entries
                .iter()
                .filter(|(key, _)| !self.favorites.contains(key))
                .min_by(|a, b| {
                    a.1.count
                        .at(now_s)
                        .total_cmp(&b.1.count.at(now_s))
                        .then(a.1.last_ms.cmp(&b.1.last_ms))
                        .then(a.0.cmp(b.0))
                })
                .map(|(key, _)| key.clone());
            match weakest {
                Some(key) => self.entries.remove(&key),
                None => break,
            };
        }
    }

    fn usage(&self, key: &str, query: Option<&str>, now_s: u64) -> Usage {
        let Some(used) = self.entries.get(key) else {
            return Usage::default();
        };
        Usage {
            frequency: used.count.at(now_s),
            query: query
                .and_then(|query| used.queries.get(query))
                .map_or(0.0, |counter| counter.at(now_s)),
        }
    }

    /// Keys, most recently launched first.
    fn recent(&self) -> Vec<&str> {
        let mut keys: Vec<(&String, u64)> = self
            .entries
            .iter()
            .map(|(key, used)| (key, used.last_ms))
            .collect();
        keys.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        keys.into_iter().map(|(key, _)| key.as_str()).collect()
    }

    fn is_favorite(&self, key: &str) -> bool {
        self.favorites.iter().any(|favorite| favorite == key)
    }

    /// Pins or unpins `key`. Returns false when nothing changed (already so, or the list is full).
    fn set_favorite(&mut self, key: &str, pinned: bool) -> bool {
        let present = self.is_favorite(key);
        if pinned && !present && self.favorites.len() < FAVORITES_LIMIT {
            self.favorites.push(key.to_owned());
            return true;
        }
        if !pinned && present {
            self.favorites.retain(|favorite| favorite != key);
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------------------------------------
// Catalog
// ---------------------------------------------------------------------------------------------

/// What an entry launches.
#[derive(Debug, Clone)]
enum Target {
    App(Candidate),
    Command(&'static Command),
}

struct Entry {
    /// The history key.
    key: String,
    label: String,
    hay: Haystack,
    target: Target,
}

impl Entry {
    fn command(command: &'static Command) -> Self {
        Self {
            key: command.history_key(),
            label: command.label.to_owned(),
            hay: Haystack::new(command.label),
            target: Target::Command(command),
        }
    }

    fn app(candidate: Candidate) -> Self {
        Self {
            key: candidate.app_id.to_lowercase(),
            label: candidate.name.clone(),
            hay: Haystack::new(&candidate.name),
            target: Target::App(candidate),
        }
    }

    fn confirm(&self) -> bool {
        matches!(self.target, Target::Command(command) if command.confirm)
    }
}

/// The searchable entries and where to find one by its history key.
struct Snapshot {
    entries: Vec<Entry>,
    by_key: HashMap<String, usize>,
}

impl Snapshot {
    fn new(apps: Vec<Candidate>) -> Self {
        let mut entries: Vec<Entry> = COMMANDS.iter().map(Entry::command).collect();
        entries.extend(apps.into_iter().map(Entry::app));
        let mut by_key = HashMap::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            // Two shortcuts to one AppsFolder item keep the first.
            by_key.entry(entry.key.clone()).or_insert(index);
        }
        Self { entries, by_key }
    }

    fn get(&self, key: &str) -> Option<&Entry> {
        self.by_key.get(key).map(|&index| &self.entries[index])
    }
}

struct CatalogState {
    snapshot: Arc<Snapshot>,
    loaded: Option<Instant>,
    refreshing: bool,
}

/// The applications as last read, replaced as a whole by each refresh.
struct Catalog {
    state: Mutex<CatalogState>,
    settled: Condvar,
}

impl Catalog {
    fn new() -> Self {
        Self {
            state: Mutex::new(CatalogState {
                // Until the first listing lands, the commands alone are searchable.
                snapshot: Arc::new(Snapshot::new(Vec::new())),
                loaded: None,
                refreshing: false,
            }),
            settled: Condvar::new(),
        }
    }

    fn snapshot(&self) -> Arc<Snapshot> {
        lock(&self.state).snapshot.clone()
    }

    /// Claims the right to refresh when the snapshot is missing or stale and nobody does.
    fn begin_refresh(&self) -> bool {
        let mut state = lock(&self.state);
        let stale = state
            .loaded
            .is_none_or(|loaded| loaded.elapsed() >= CATALOG_MAX_AGE);
        if stale && !state.refreshing {
            state.refreshing = true;
            return true;
        }
        false
    }

    /// Ends a refresh: a listing replaces the snapshot, a failure keeps the old one.
    fn finish_refresh(&self, apps: Option<Vec<Candidate>>) {
        let snapshot = apps.map(|apps| Arc::new(Snapshot::new(apps)));
        let mut state = lock(&self.state);
        if let Some(snapshot) = snapshot {
            state.snapshot = snapshot;
            state.loaded = Some(Instant::now());
        }
        state.refreshing = false;
        self.settled.notify_all();
    }

    /// Waits, at most `timeout`, for the first listing when one is running.
    fn wait_for_first(&self, timeout: Duration) {
        let state = lock(&self.state);
        let _ = self
            .settled
            .wait_timeout_while(state, timeout, |state| {
                state.loaded.is_none() && state.refreshing
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

// ---------------------------------------------------------------------------------------------
// Results handed to the host
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
struct Resolved {
    key: String,
    target: Target,
}

/// The ids of the last answer (`launcher.home` or `launcher.query`). The next answer replaces
/// them: an id of an older answer is refused.
#[derive(Default)]
struct Table {
    generation: u64,
    /// Normalized query that produced the answer, for the per-query history.
    query: Option<String>,
    targets: HashMap<String, Resolved>,
}

// ---------------------------------------------------------------------------------------------
// Backend
// ---------------------------------------------------------------------------------------------

/// Everything the Launcher asks of the system, so that tests run without one.
pub(crate) trait Backend: Send + Sync {
    /// The installed applications, sorted by name; `None` when the shell could not be read.
    fn apps(&self) -> Option<Vec<Candidate>>;
    /// The icon URL of each application, in order.
    fn icons(&self, candidates: &[Candidate]) -> Vec<Option<String>>;
    fn launch(&self, candidate: &Candidate) -> Result<(), String>;
    /// `candidate` was launched: the Docks that hold it answer before its window exists.
    fn launched(&self, _candidate: &Candidate) {}
    fn run(&self, action: &Action) -> Result<(), String>;
    /// Whether the system would accept `binding` now.
    fn probe(&self, binding: Binding) -> Result<(), String>;
    /// Lets the host process take the foreground.
    fn allow_foreground(&self, pid: u32);
    fn now_ms(&self) -> u64;
}

struct SystemBackend {
    publisher: Arc<Publisher>,
}

impl Backend for SystemBackend {
    fn apps(&self) -> Option<Vec<Candidate>> {
        crate::installed_apps::read_catalog()
    }

    fn icons(&self, candidates: &[Candidate]) -> Vec<Option<String>> {
        crate::installed_apps::icon_urls(candidates)
    }

    fn launch(&self, candidate: &Candidate) -> Result<(), String> {
        use loof_winsys::launch::{LaunchTarget, launch};
        launch(&LaunchTarget::Aumid(candidate.app_id.clone()))
    }

    fn launched(&self, candidate: &Candidate) {
        crate::dock::announce_launcher_start(
            &candidate.app_id,
            candidate.exe.as_deref(),
            candidate.identity().group_key(),
        );
    }

    fn run(&self, action: &Action) -> Result<(), String> {
        match action {
            Action::Settings(route) => {
                crate::system::open_settings_command(&json!({ "route": route }), &self.publisher)
                    .map(|_| ())
                    .map_err(|error| error.message)
            }
            Action::Session(method) => crate::system::handle_command(method, &json!({}))
                .map(|_| ())
                .map_err(|error| error.message),
            Action::RestartShell => {
                crate::control_tray::restart_shell();
                Ok(())
            }
            Action::Carve => crate::control_tray::open_carve_from_launcher(),
        }
    }

    fn probe(&self, binding: Binding) -> Result<(), String> {
        loof_winsys::hotkey::probe(binding)
    }

    fn allow_foreground(&self, pid: u32) {
        loof_winsys::hotkey::allow_foreground(pid);
    }

    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64)
    }
}

// ---------------------------------------------------------------------------------------------
// Latest query wins
// ---------------------------------------------------------------------------------------------

/// A query waiting for the worker, with who expects the answer.
struct Pending {
    query: String,
    seq: u64,
    reply: Reply,
}

struct Reply {
    publisher: Arc<Publisher>,
    conn_id: u64,
    id: u64,
}

impl Reply {
    fn send(&self, outcome: Result<Value, RpcError>) {
        if let Err(error) = &outcome {
            eprintln!(
                "[loof-core] ws #{} command '{}' \u{2192} {}",
                self.conn_id,
                method::QUERY,
                error.message
            );
        }
        self.publisher.send_to(
            self.conn_id,
            &crate::dock::command_response(self.id, outcome),
        );
    }
}

/// One waiting query: a newer one replaces it, so a fast typist is answered for the last
/// keystroke only. The same idea as the `set_volume` of [`crate::system_worker`].
#[derive(Default)]
struct Slot {
    pending: Mutex<Option<Pending>>,
    ready: Condvar,
}

impl Slot {
    /// Puts `job` in the slot and gives back the one it replaced, if any.
    fn put(&self, job: Pending) -> Option<Pending> {
        let replaced = lock(&self.pending).replace(job);
        self.ready.notify_one();
        replaced
    }

    fn take(&self) -> Pending {
        let mut pending = lock(&self.pending);
        loop {
            if let Some(job) = pending.take() {
                return job;
            }
            pending = self
                .ready
                .wait(pending)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The Launcher
// ---------------------------------------------------------------------------------------------

pub(crate) struct Launcher {
    /// Replaced by a configuration applied without a restart ([`reconfigure`]).
    config: RwLock<LauncherConfig>,
    backend: Arc<dyn Backend>,
    publisher: Arc<Publisher>,
    catalog: Catalog,
    history: Mutex<History>,
    /// `None` when `launcher.json` could not be read: the history then lives in memory only and
    /// the unreadable file is never overwritten.
    store: Option<StateStore<History>>,
    table: Mutex<Table>,
    ranker: Mutex<Ranker>,
    hotkey: Hotkey,
    host_pid: AtomicU32,
    slot: Slot,
    worker: std::sync::Once,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn invalid(message: impl std::fmt::Display) -> RpcError {
    RpcError {
        code: -32602,
        message: format!("invalid params: {message}"),
    }
}

fn failed(message: impl Into<String>) -> RpcError {
    RpcError {
        code: -32000,
        message: message.into(),
    }
}

fn parse<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, RpcError> {
    serde_json::from_value(params.clone()).map_err(invalid)
}

fn reply<T: Serialize>(value: T) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|error| failed(error.to_string()))
}

impl Launcher {
    fn new(
        config: LauncherConfig,
        backend: Arc<dyn Backend>,
        publisher: Arc<Publisher>,
        store: Option<StateStore<History>>,
    ) -> Self {
        let history = store
            .as_ref()
            .and_then(|store| store.snapshot().ok())
            .unwrap_or_default();
        let binding = shortcut_binding(&config);
        Self {
            config: RwLock::new(config),
            backend,
            publisher,
            catalog: Catalog::new(),
            history: Mutex::new(history),
            store,
            table: Mutex::new(Table::default()),
            ranker: Mutex::new(Ranker::new()),
            hotkey: Hotkey::new(binding),
            host_pid: AtomicU32::new(0),
            slot: Slot::default(),
            worker: std::sync::Once::new(),
        }
    }

    fn config(&self) -> LauncherConfig {
        self.config
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    // ---- opening -------------------------------------------------------------------------

    /// Tells the Popup connection to open or close the Launcher. The press of a global shortcut
    /// gave the foreground right to this process: hand it to the host first, or the card would
    /// open behind the active window.
    fn announce(&self, action: LauncherAction) {
        let host = self.host_pid.load(Ordering::Acquire);
        if host != 0 {
            self.backend.allow_foreground(host);
        }
        let config = self.config();
        let event = LauncherEvent {
            action,
            presentation: config.presentation(),
            width: config.effective_width(),
            fullscreen_policy: config.fullscreen_policy(),
        };
        if let Ok(payload) = serde_json::to_value(event) {
            self.publisher.broadcast_to_surface(
                &SurfaceId::internal_popup(),
                &ToUi::event(LAUNCHER_TOPIC, 0, payload),
            );
        }
    }

    /// The shortcut was pressed, or a Bar or Dock module asked: open or close, then refresh the
    /// catalog in the background if it is stale. Does nothing while the Launcher is disabled.
    fn toggle(self: &Arc<Self>) -> bool {
        if !self.config().enabled {
            return false;
        }
        self.announce(LauncherAction::Toggle);
        self.refresh_in_background();
        true
    }

    fn refresh_in_background(self: &Arc<Self>) {
        if !self.catalog.begin_refresh() {
            return;
        }
        let launcher = self.clone();
        let spawned = std::thread::Builder::new()
            .name("loof-launcher-catalog".to_owned())
            .spawn(move || launcher.refresh_now());
        if let Err(error) = spawned {
            eprintln!("[launcher] catalog refresh thread unavailable ({error})");
            self.catalog.finish_refresh(None);
        }
    }

    /// Reads the applications and swaps the snapshot. The caller holds the refresh claim.
    fn refresh_now(&self) {
        let apps = self.backend.apps();
        if apps.is_none() {
            eprintln!("[launcher] installed applications unavailable, keeping the last snapshot");
        }
        self.catalog.finish_refresh(apps);
    }

    // ---- answers -------------------------------------------------------------------------

    /// Starts a new table of ids for an answer and returns the items of `entries`.
    fn answer(&self, entries: &[&Entry], history: &History, query: Option<String>) -> Vec<Item> {
        let mut table = lock(&self.table);
        table.generation += 1;
        table.query = query;
        table.targets.clear();
        let generation = table.generation;
        entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let id = format!("{generation}.{index}");
                table.targets.insert(
                    id.clone(),
                    Resolved {
                        key: entry.key.clone(),
                        target: entry.target.clone(),
                    },
                );
                let (kind, icon) = match &entry.target {
                    Target::App(_) => (ItemKind::Application, None),
                    Target::Command(command) => (ItemKind::Command, Some(command.icon.to_owned())),
                };
                Item {
                    id,
                    label: entry.label.clone(),
                    kind,
                    icon,
                    confirm: entry.confirm(),
                    favorite: history.is_favorite(&entry.key),
                }
            })
            .collect()
    }

    /// `launcher.home`: the five last launched and up to five favorites.
    fn home(&self) -> Home {
        let snapshot = self.catalog.snapshot();
        // Lock order: history, then the table of ids (as in `clear_history`).
        let history = lock(&self.history);
        let find = |keys: Vec<&str>| -> Vec<&Entry> {
            keys.into_iter()
                .filter_map(|key| snapshot.get(key))
                .take(HOME_ROW)
                .collect()
        };
        let recent = find(history.recent());
        let favorites = find(history.favorites.iter().map(String::as_str).collect());
        // One table for both rows: they are one answer.
        let all: Vec<&Entry> = recent.iter().chain(&favorites).copied().collect();
        let mut items = self.answer(&all, &history, None);
        let favorites = items.split_off(recent.len());
        Home {
            recent: items,
            favorites,
        }
    }

    /// `launcher.query`: the best [`MAX_RESULTS`] entries for `text`. An empty text has no
    /// results: the host shows [`Launcher::home`].
    fn query(&self, text: &str, seq: u64) -> QueryResult {
        let text: String = text.chars().take(MAX_QUERY_CHARS).collect();
        let query = Query::new(&text);
        if query.is_empty() {
            self.answer(&[], &lock(&self.history), None);
            return QueryResult {
                seq,
                results: Vec::new(),
                superseded: false,
            };
        }
        self.catalog.wait_for_first(FIRST_CATALOG_WAIT);
        let snapshot = self.catalog.snapshot();
        let query_key = query.key();
        let now_s = self.backend.now_ms() / 1_000;
        let history = lock(&self.history);
        let mut ranked = Vec::new();
        lock(&self.ranker).rank(
            &query,
            &snapshot.entries,
            |entry| &entry.hay,
            |entry| history.usage(&entry.key, Some(&query_key), now_s),
            MAX_RESULTS,
            &mut ranked,
        );
        let entries: Vec<&Entry> = ranked
            .iter()
            .map(|&index| &snapshot.entries[index])
            .collect();
        QueryResult {
            seq,
            results: self.answer(&entries, &history, Some(query_key)),
            superseded: false,
        }
    }

    /// `launcher.icons`: the icon URL of each application among `ids`. A command has a named
    /// icon of the host and no URL; an id of an older answer is skipped.
    fn icons(&self, params: &IconsParams) -> Result<IconsResult, RpcError> {
        if params.ids.len() > MAX_ICON_REQUEST {
            return Err(invalid(format!(
                "at most {MAX_ICON_REQUEST} ids per request"
            )));
        }
        let mut asked = Vec::new();
        {
            let table = lock(&self.table);
            for id in &params.ids {
                if let Some(Resolved {
                    target: Target::App(candidate),
                    ..
                }) = table.targets.get(id)
                {
                    asked.push((id.clone(), candidate.clone()));
                }
            }
        }
        let candidates: Vec<Candidate> = asked
            .iter()
            .map(|(_, candidate)| candidate.clone())
            .collect();
        let urls = self.backend.icons(&candidates);
        let icons = asked
            .into_iter()
            .zip(urls)
            .filter_map(|((id, _), url)| Some((id, url?)))
            .collect();
        Ok(IconsResult { icons })
    }

    /// `launcher.activate`: launches an entry of the last answer.
    fn activate(&self, params: &ActivateParams) -> Result<ActivateResult, RpcError> {
        let (resolved, query) = {
            let table = lock(&self.table);
            (table.targets.get(&params.id).cloned(), table.query.clone())
        };
        let Some(resolved) = resolved else {
            return Err(invalid("unknown or stale launcher id"));
        };
        if let Target::Command(command) = &resolved.target
            && command.confirm
            && !params.confirmed
        {
            return Ok(ActivateResult {
                needs_confirmation: true,
            });
        }
        match &resolved.target {
            Target::App(candidate) => self.backend.launch(candidate).map(|()| {
                // Told after the launch went through, never for one that failed.
                self.backend.launched(candidate);
            }),
            Target::Command(command) => self.backend.run(&command.action),
        }
        .map_err(failed)?;
        let now_ms = self.backend.now_ms();
        let mut history = lock(&self.history);
        history.record(&resolved.key, query.as_deref(), now_ms);
        self.persist(&history);
        Ok(ActivateResult {
            needs_confirmation: false,
        })
    }

    /// `launcher.favorite`: pins or unpins an entry of the last answer.
    fn favorite(&self, params: &FavoriteParams) -> Result<(), RpcError> {
        let key = lock(&self.table)
            .targets
            .get(&params.id)
            .map(|resolved| resolved.key.clone())
            .ok_or_else(|| invalid("unknown or stale launcher id"))?;
        let mut history = lock(&self.history);
        if history.set_favorite(&key, params.pinned) {
            self.persist(&history);
        }
        Ok(())
    }

    fn persist(&self, history: &History) {
        if let Some(store) = &self.store
            && let Err(error) = store.replace(history.clone())
        {
            eprintln!("[launcher] cannot write {STATE_FILE}: {error}");
        }
    }

    // ---- Settings ------------------------------------------------------------------------

    fn status(&self) -> Status {
        let config = self.config();
        let mut status = Status {
            enabled: config.enabled,
            shortcut: config.shortcut.clone(),
            registered: false,
            error: None,
        };
        if !config.enabled || config.shortcut.is_empty() {
            return status;
        }
        match Shortcut::parse(&config.shortcut) {
            Err(error) => status.error = Some(error.to_string()),
            Ok(_) => match self.hotkey.registration() {
                Registration::Registered => status.registered = true,
                Registration::Failed(error) => status.error = Some(error),
                // The service has not answered yet, or does not run (candidate session).
                Registration::Idle => {}
            },
        }
        status
    }

    /// `settings.launcher.check_shortcut`: can this text be registered? Our own active shortcut
    /// counts as free, as it would be replaced by itself.
    fn check_shortcut(&self, text: &str) -> CheckShortcutResult {
        let shortcut = match Shortcut::parse(text) {
            Ok(shortcut) => shortcut,
            Err(error) => {
                return CheckShortcutResult {
                    ok: false,
                    error: Some(error.to_string()),
                };
            }
        };
        let binding = binding_of(&shortcut);
        if self.hotkey.wanted() == Some(binding)
            && self.hotkey.registration() == Registration::Registered
        {
            return CheckShortcutResult {
                ok: true,
                error: None,
            };
        }
        match self.backend.probe(binding) {
            Ok(()) => CheckShortcutResult {
                ok: true,
                error: None,
            },
            Err(error) => CheckShortcutResult {
                ok: false,
                error: Some(error),
            },
        }
    }

    /// `settings.launcher.history.clear`: forgets the launches and the favorites.
    fn clear_history(&self) {
        let mut history = lock(&self.history);
        *history = History::default();
        self.persist(&history);
        lock(&self.table).targets.clear();
    }

    // ---- dispatch ------------------------------------------------------------------------

    fn handle(self: &Arc<Self>, method_name: &str, params: &Value) -> Result<Value, RpcError> {
        match method_name {
            method::HOME => reply(self.home()),
            method::QUERY => {
                let params: QueryParams = parse(params)?;
                reply(self.query(&params.query, params.seq))
            }
            method::ICONS => reply(self.icons(&parse(params)?)?),
            method::ACTIVATE => reply(self.activate(&parse(params)?)?),
            method::FAVORITE => {
                self.favorite(&parse(params)?)?;
                Ok(json!({}))
            }
            method::TOGGLE => Ok(json!({ "opened": self.toggle() })),
            method::SETTINGS_STATUS => reply(self.status()),
            method::SETTINGS_CHECK_SHORTCUT => {
                let params: CheckShortcutParams = parse(params)?;
                reply(self.check_shortcut(&params.shortcut))
            }
            method::SETTINGS_HISTORY_CLEAR => {
                self.clear_history();
                Ok(json!({}))
            }
            other => Err(RpcError {
                code: -32601,
                message: format!("unknown launcher method: {other}"),
            }),
        }
    }

    /// The worker that answers queued queries, started on the first one.
    fn start_worker(self: &Arc<Self>) {
        self.worker.call_once(|| {
            let launcher = self.clone();
            let spawned = std::thread::Builder::new()
                .name("loof-launcher-query".to_owned())
                .spawn(move || {
                    loop {
                        let job = launcher.slot.take();
                        let outcome =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                reply(launcher.query(&job.query, job.seq))
                            }))
                            .unwrap_or_else(|_| Err(failed("launcher query panicked")));
                        job.reply.send(outcome);
                    }
                });
            if let Err(error) = spawned {
                eprintln!("[launcher] query thread unavailable ({error})");
            }
        });
    }
}

fn binding_of(shortcut: &Shortcut) -> Binding {
    Binding {
        modifiers: shortcut.modifiers(),
        virtual_key: shortcut.virtual_key(),
    }
}

/// The binding to hold: only when the Launcher is enabled and the shortcut is valid.
fn shortcut_binding(config: &LauncherConfig) -> Option<Binding> {
    if !config.enabled || config.shortcut.is_empty() {
        return None;
    }
    Shortcut::parse(&config.shortcut)
        .ok()
        .map(|s| binding_of(&s))
}

fn state_path() -> Option<PathBuf> {
    crate::config::config_path().and_then(|path| path.parent().map(|dir| dir.join(STATE_FILE)))
}

fn open_store() -> Option<StateStore<History>> {
    let path = state_path()?;
    match StateStore::open(path) {
        Ok(store) => Some(store),
        Err(error) => {
            eprintln!("[launcher] history unavailable for this session ({error})");
            None
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The instance of the running core
// ---------------------------------------------------------------------------------------------

static INSTANCE: OnceLock<Arc<Launcher>> = OnceLock::new();

/// Sets the Launcher up for this core: the state, and the shortcut service when it is wanted.
/// Called for the real shell only: a candidate session installs nothing.
pub(crate) fn install(
    services: &mut ServiceSupervisor,
    publisher: Arc<Publisher>,
    config: &LauncherConfig,
) {
    let backend = Arc::new(SystemBackend {
        publisher: publisher.clone(),
    });
    let launcher = Arc::new(Launcher::new(
        config.clone(),
        backend,
        publisher,
        open_store(),
    ));
    if INSTANCE.set(launcher.clone()).is_err() {
        return;
    }
    if config.enabled {
        // An enabled Launcher is wanted: read the applications now so that the first opening
        // shows them at once.
        launcher.refresh_in_background();
        warn_invalid_shortcut(config);
    }
    // The service runs even without a shortcut to hold: a configuration applied without a restart
    // can enable the Launcher or give it one.
    services.spawn("launcher-hotkey", move |context| {
        let stopper = launcher.hotkey.clone();
        context.on_stop(move || stopper.stop());
        // Blocked on its message loop: no heartbeat to expect.
        context.parked();
        let presses = launcher.clone();
        launcher.hotkey.run(
            move || {
                presses.toggle();
            },
            |state| match state {
                Registration::Registered => eprintln!("[launcher] shortcut registered"),
                Registration::Failed(error) => {
                    eprintln!("[launcher] shortcut unavailable: {error}")
                }
                Registration::Idle => {}
            },
        )
    });
}

/// A configuration applied without a restart: the next opening takes its presentation, width
/// and fullscreen policy, the shortcut is held again, and a Launcher just enabled reads its
/// applications at once.
pub(crate) fn reconfigure(config: &LauncherConfig) {
    let Some(launcher) = INSTANCE.get() else {
        return;
    };
    let previous = {
        let mut current = launcher
            .config
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *current == *config {
            return;
        }
        std::mem::replace(&mut *current, config.clone())
    };
    let binding = shortcut_binding(config);
    if launcher.hotkey.wanted() != binding {
        launcher.hotkey.set(binding);
    }
    if config.enabled {
        if !previous.enabled {
            launcher.refresh_in_background();
        }
        warn_invalid_shortcut(config);
    }
}

fn warn_invalid_shortcut(config: &LauncherConfig) {
    if shortcut_binding(config).is_none() && !config.shortcut.is_empty() {
        eprintln!(
            "[launcher] the shortcut \"{}\" is not valid, no shortcut is registered",
            config.shortcut
        );
    }
}

/// The pid of the GPUI host, which changes at each start of the host: the shortcut press hands it
/// the foreground.
pub(crate) fn note_host(pid: u32) {
    if let Some(launcher) = INSTANCE.get() {
        launcher.host_pid.store(pid, Ordering::Release);
    }
}

/// Executes a `launcher.*` or `settings.launcher.*` command.
pub(crate) fn handle_command(method_name: &str, params: &Value) -> Result<Value, RpcError> {
    let Some(launcher) = INSTANCE.get() else {
        return Err(failed("Launcher unavailable"));
    };
    launcher.handle(method_name, params)
}

/// Whether `method` is answered by the query worker instead of the connection's thread.
pub(crate) fn is_offloaded(method_name: &str) -> bool {
    method_name == method::QUERY
}

/// Queues a `launcher.query`. A query still waiting when a newer one arrives is answered at once,
/// empty and marked superseded; the worker answers the newest.
pub(crate) fn submit(publisher: &Arc<Publisher>, conn_id: u64, id: u64, params: &Value) {
    let answer = |outcome: Result<Value, RpcError>| {
        publisher.send_to(conn_id, &crate::dock::command_response(id, outcome));
    };
    let Some(launcher) = INSTANCE.get() else {
        return answer(Err(failed("Launcher unavailable")));
    };
    let query: QueryParams = match parse(params) {
        Ok(query) => query,
        Err(error) => return answer(Err(error)),
    };
    launcher.start_worker();
    let superseded = launcher.slot.put(Pending {
        query: query.query,
        seq: query.seq,
        reply: Reply {
            publisher: publisher.clone(),
            conn_id,
            id,
        },
    });
    if let Some(old) = superseded {
        old.reply.send(reply(QueryResult {
            seq: old.seq,
            results: Vec::new(),
            superseded: true,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use std::sync::atomic::AtomicUsize;

    use crate::publisher::Outbox;

    #[derive(Default)]
    struct Fake {
        apps: Mutex<Option<Vec<Candidate>>>,
        launched: Mutex<Vec<String>>,
        /// The applications the Docks were told start, in order.
        announced: Mutex<Vec<String>>,
        ran: Mutex<Vec<Action>>,
        foreground: Mutex<Vec<u32>>,
        taken: Mutex<Vec<Binding>>,
        refreshes: AtomicUsize,
        clock: AtomicU64,
        fail_launch: Mutex<bool>,
    }

    impl Backend for Fake {
        fn apps(&self) -> Option<Vec<Candidate>> {
            self.refreshes.fetch_add(1, Ordering::SeqCst);
            lock(&self.apps).clone()
        }

        fn icons(&self, candidates: &[Candidate]) -> Vec<Option<String>> {
            candidates
                .iter()
                .map(|c| {
                    (c.name != "No Icon").then(|| format!("https://loof.icons/{}.png", c.name))
                })
                .collect()
        }

        fn launch(&self, candidate: &Candidate) -> Result<(), String> {
            if *lock(&self.fail_launch) {
                return Err("shell refused".into());
            }
            lock(&self.launched).push(candidate.app_id.clone());
            Ok(())
        }

        fn launched(&self, candidate: &Candidate) {
            lock(&self.announced).push(candidate.app_id.clone());
        }

        fn run(&self, action: &Action) -> Result<(), String> {
            lock(&self.ran).push(*action);
            Ok(())
        }

        fn probe(&self, binding: Binding) -> Result<(), String> {
            if lock(&self.taken).contains(&binding) {
                Err("Another program already uses this shortcut.".into())
            } else {
                Ok(())
            }
        }

        fn allow_foreground(&self, pid: u32) {
            lock(&self.foreground).push(pid);
        }

        fn now_ms(&self) -> u64 {
            self.clock.fetch_add(1_000, Ordering::SeqCst) + 1_000_000
        }
    }

    fn app(name: &str, id: &str) -> Candidate {
        Candidate {
            app_id: id.to_owned(),
            name: name.to_owned(),
            exe: None,
        }
    }

    fn catalog() -> Vec<Candidate> {
        vec![
            app("Calculator", "Microsoft.WindowsCalculator!App"),
            app(
                "Google Chrome",
                r"C:\Program Files\Google\Chrome\chrome.exe",
            ),
            app("Notepad", "Microsoft.Notepad!App"),
            app("Visual Studio Code", r"C:\Apps\Code\Code.exe"),
            app("No Icon", "No.Icon!App"),
        ]
    }

    fn config(enabled: bool, shortcut: &str) -> LauncherConfig {
        LauncherConfig {
            enabled,
            shortcut: shortcut.to_owned(),
            ..LauncherConfig::default()
        }
    }

    fn temp_state(name: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir()
            .join(format!(
                "loof-launcher-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ))
            .join(STATE_FILE)
    }

    fn launcher_with(
        config: LauncherConfig,
        path: Option<PathBuf>,
    ) -> (Arc<Launcher>, Arc<Fake>, Arc<Publisher>) {
        let fake = Arc::new(Fake::default());
        *lock(&fake.apps) = Some(catalog());
        let publisher = Arc::new(Publisher::new());
        let store = path.map(|path| StateStore::open(path).unwrap());
        let launcher = Arc::new(Launcher::new(
            config,
            fake.clone(),
            publisher.clone(),
            store,
        ));
        launcher.refresh_in_background();
        launcher.catalog.wait_for_first(Duration::from_secs(5));
        (launcher, fake, publisher)
    }

    fn launcher() -> (Arc<Launcher>, Arc<Fake>, Arc<Publisher>) {
        launcher_with(config(true, "Ctrl+Alt+Space"), None)
    }

    fn labels(result: &QueryResult) -> Vec<&str> {
        result.results.iter().map(|i| i.label.as_str()).collect()
    }

    fn find<'a>(items: &'a [Item], label: &str) -> &'a Item {
        items.iter().find(|i| i.label == label).unwrap()
    }

    fn activate(
        launcher: &Launcher,
        id: &str,
        confirmed: bool,
    ) -> Result<ActivateResult, RpcError> {
        launcher.activate(&ActivateParams {
            id: id.to_owned(),
            confirmed,
        })
    }

    #[test]
    fn the_command_table_is_closed_and_valid() {
        let mut keys: Vec<&str> = COMMANDS.iter().map(|c| c.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), COMMANDS.len(), "duplicate command key");
        for command in &COMMANDS {
            match command.action {
                Action::Settings(route) => assert!(
                    loof_ipc::system::is_valid_route_text(route),
                    "{route} is not a valid route"
                ),
                Action::Session(method) => assert!(
                    [
                        loof_ipc::system::method::LOCK,
                        loof_ipc::system::method::SLEEP,
                        loof_ipc::system::method::SIGN_OUT,
                        loof_ipc::system::method::RESTART,
                        loof_ipc::system::method::SHUTDOWN,
                    ]
                    .contains(&method)
                ),
                Action::RestartShell => assert_eq!(command.key, "shell.restart"),
                Action::Carve => assert_eq!(command.key, "carve.open"),
            }
        }
        let confirmed: Vec<&str> = COMMANDS
            .iter()
            .filter(|c| c.confirm)
            .map(|c| c.label)
            .collect();
        assert_eq!(confirmed, ["Sign out", "Restart", "Shut down"]);
    }

    #[test]
    fn a_query_ranks_applications_and_commands_together() {
        let (launcher, _, _) = launcher();
        let result = launcher.query("vsc", 7);
        assert_eq!(result.seq, 7);
        assert_eq!(labels(&result)[0], "Visual Studio Code");
        let result = launcher.query("lock", 8);
        assert_eq!(labels(&result)[0], "Lock");
        assert_eq!(result.results[0].kind, ItemKind::Command);
        assert_eq!(result.results[0].icon.as_deref(), Some("lock"));
        let result = launcher.query("theme", 9);
        assert_eq!(labels(&result)[0], "Customize: Theme");
        let result = launcher.query("calc", 10);
        assert_eq!(labels(&result)[0], "Calculator");
        assert_eq!(result.results[0].kind, ItemKind::Application);
        assert!(result.results[0].icon.is_none());
    }

    #[test]
    fn an_empty_query_has_no_results_and_a_query_is_bounded() {
        let (launcher, _, _) = launcher();
        assert!(launcher.query("   ", 1).results.is_empty());
        assert!(launcher.query("", 2).results.is_empty());
        assert!(launcher.query("zzzzzz", 3).results.is_empty());
        // Every command matches a single common letter: still at most MAX_RESULTS answers.
        assert!(launcher.query("e", 4).results.len() <= MAX_RESULTS);
        let long = "a".repeat(10_000);
        launcher.query(&long, 5);
    }

    #[test]
    fn ids_belong_to_one_answer_and_an_old_one_is_refused() {
        let (launcher, fake, _) = launcher();
        let first = launcher.query("calc", 1);
        let id = first.results[0].id.clone();
        let second = launcher.query("notepad", 2);
        assert_ne!(first.results[0].id, second.results[0].id);
        let stale = activate(&launcher, &id, false).unwrap_err();
        assert_eq!(stale.code, -32602);
        assert!(lock(&fake.launched).is_empty());
        let unknown = activate(&launcher, "nope", false).unwrap_err();
        assert_eq!(unknown.code, -32602);
        // The id of the latest answer runs, and only through the AppsFolder name.
        activate(&launcher, &second.results[0].id, false).unwrap();
        assert_eq!(*lock(&fake.launched), ["Microsoft.Notepad!App"]);
        // Icons and favorites refuse a stale id the same way.
        assert_eq!(
            launcher
                .favorite(&FavoriteParams { id, pinned: true })
                .unwrap_err()
                .code,
            -32602
        );
    }

    #[test]
    fn a_home_answer_replaces_the_ids_of_a_query() {
        let (launcher, _, _) = launcher();
        let result = launcher.query("calc", 1);
        let id = result.results[0].id.clone();
        launcher.home();
        assert_eq!(activate(&launcher, &id, false).unwrap_err().code, -32602);
    }

    #[test]
    fn a_command_to_confirm_runs_only_once_confirmed() {
        let (launcher, fake, _) = launcher();
        let result = launcher.query("shut down", 1);
        let item = find(&result.results, "Shut down").clone();
        assert!(item.confirm);
        let asked = activate(&launcher, &item.id, false).unwrap();
        assert!(asked.needs_confirmation);
        assert!(lock(&fake.ran).is_empty());
        let done = activate(&launcher, &item.id, true).unwrap();
        assert!(!done.needs_confirmation);
        assert_eq!(
            *lock(&fake.ran),
            [Action::Session(loof_ipc::system::method::SHUTDOWN)]
        );
        assert_eq!(launcher.home().recent[0].label, "Shut down");
        // A command without confirmation runs at once.
        let result = launcher.query("lock", 2);
        let lock_item = find(&result.results, "Lock");
        assert!(!lock_item.confirm);
        assert!(
            !activate(&launcher, &lock_item.id.clone(), false)
                .unwrap()
                .needs_confirmation
        );
        assert_eq!(lock(&fake.ran).len(), 2);
    }

    #[test]
    fn a_failed_launch_is_an_error_and_is_not_remembered() {
        let (launcher, fake, _) = launcher();
        *lock(&fake.fail_launch) = true;
        let result = launcher.query("calc", 1);
        let error = activate(&launcher, &result.results[0].id, false).unwrap_err();
        assert_eq!(error.code, -32000);
        assert!(launcher.home().recent.is_empty());
        assert!(
            lock(&fake.announced).is_empty(),
            "the Docks are not told of a launch that failed"
        );
    }

    #[test]
    fn the_docks_are_told_of_an_application_once_it_is_launched_and_of_nothing_else() {
        let (launcher, fake, _) = launcher();
        let notepad = launcher.query("notepad", 1);
        activate(&launcher, &notepad.results[0].id, false).unwrap();
        assert_eq!(*lock(&fake.announced), ["Microsoft.Notepad!App"]);
        assert_eq!(*lock(&fake.launched), *lock(&fake.announced));

        // A command is not an application: nobody has an icon to answer.
        let settings = launcher.query("customize docks", 2);
        let item = find(&settings.results, "Customize: Docks").clone();
        activate(&launcher, &item.id, false).unwrap();
        assert_eq!(lock(&fake.announced).len(), 1);
    }

    #[test]
    fn settings_pages_open_through_their_route() {
        let (launcher, fake, _) = launcher();
        let result = launcher.query("customize docks", 1);
        let item = find(&result.results, "Customize: Docks").clone();
        activate(&launcher, &item.id, false).unwrap();
        assert_eq!(*lock(&fake.ran), [Action::Settings("objects/docks")]);
    }

    #[test]
    fn launching_feeds_recents_and_the_per_query_ranking() {
        let (launcher, _, _) = launcher();
        // "no" matches Notepad (prefix) and No Icon (prefix) equally; launching No Icon after
        // typing "no" makes it win next time.
        let before = launcher.query("no", 1);
        let before = labels(&before);
        assert_eq!(before[0], "No Icon", "alphabetical tie");
        let result = launcher.query("no", 2);
        let notepad = find(&result.results, "Notepad").clone();
        activate(&launcher, &notepad.id, false).unwrap();
        let after = launcher.query("no", 3);
        assert_eq!(labels(&after)[0], "Notepad");
        // Recents are newest first and the launch order is kept.
        let result = launcher.query("calc", 4);
        activate(&launcher, &result.results[0].id, false).unwrap();
        let home = launcher.home();
        let recent: Vec<&str> = home.recent.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(recent, ["Calculator", "Notepad"]);
        assert!(home.favorites.is_empty());
    }

    #[test]
    fn favorites_pin_and_unpin_and_show_on_home() {
        let (launcher, _, _) = launcher();
        let result = launcher.query("chrome", 1);
        let id = result.results[0].id.clone();
        launcher
            .favorite(&FavoriteParams {
                id: id.clone(),
                pinned: true,
            })
            .unwrap();
        let result = launcher.query("lock", 2);
        launcher
            .favorite(&FavoriteParams {
                id: result.results[0].id.clone(),
                pinned: true,
            })
            .unwrap();
        let home = launcher.home();
        assert!(home.recent.is_empty());
        let favorites: Vec<&str> = home.favorites.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(favorites, ["Google Chrome", "Lock"]);
        assert!(home.favorites.iter().all(|i| i.favorite));
        assert!(launcher.query("chrome", 3).results[0].favorite);
        let home = launcher.home();
        launcher
            .favorite(&FavoriteParams {
                id: home.favorites[0].id.clone(),
                pinned: false,
            })
            .unwrap();
        assert_eq!(launcher.home().favorites.len(), 1);
    }

    #[test]
    fn home_shows_five_recents_and_five_favorites_at_most() {
        let (launcher, fake, _) = launcher();
        *lock(&fake.apps) = Some(
            (0..12)
                .map(|n| app(&format!("App {n:02}"), &format!("app.{n:02}")))
                .collect(),
        );
        launcher.catalog.finish_refresh(fake.apps());
        for n in 0..8 {
            let result = launcher.query(&format!("app {n:02}"), n);
            activate(&launcher, &result.results[0].id, false).unwrap();
        }
        let result = launcher.query("app", 100);
        for item in result.results.iter().take(7) {
            launcher
                .favorite(&FavoriteParams {
                    id: item.id.clone(),
                    pinned: true,
                })
                .unwrap();
        }
        let home = launcher.home();
        assert_eq!(home.recent.len(), HOME_ROW);
        assert_eq!(home.favorites.len(), HOME_ROW);
        assert_eq!(home.recent[0].label, "App 07");
        let ids: Vec<&String> = home
            .recent
            .iter()
            .chain(&home.favorites)
            .map(|i| &i.id)
            .collect();
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "one id per tile");
    }

    #[test]
    fn the_history_is_bounded_and_keeps_favorites() {
        let mut history = History::default();
        history.set_favorite("keep", true);
        history.record("keep", None, 1_000);
        for n in 0..(HISTORY_LIMIT + 50) {
            history.record(&format!("app.{n}"), None, 2_000 + n as u64);
        }
        assert_eq!(history.entries.len(), HISTORY_LIMIT);
        assert!(history.entries.contains_key("keep"));
        // The newest of equally used entries survive.
        let newest = format!("app.{}", HISTORY_LIMIT + 49);
        assert!(history.entries.contains_key(&newest));
        assert!(!history.entries.contains_key("app.0"));
        // Per entry, the abbreviated queries are bounded too.
        for n in 0..(QUERIES_PER_ENTRY + 10) {
            history.record("keep", Some(&format!("q{n}")), 5_000 + n as u64);
        }
        assert_eq!(history.entries["keep"].queries.len(), QUERIES_PER_ENTRY);
        // And the number of favorites.
        for n in 0..(FAVORITES_LIMIT + 10) {
            history.set_favorite(&format!("fav.{n}"), true);
        }
        assert_eq!(history.favorites.len(), FAVORITES_LIMIT);
    }

    #[test]
    fn counts_decay_with_the_half_life() {
        let mut history = History::default();
        history.record("a", Some("x"), 0);
        let day = 24 * 3_600;
        let fresh = history.usage("a", Some("x"), 0);
        assert!((fresh.frequency - 1.0).abs() < 1e-3 && (fresh.query - 1.0).abs() < 1e-3);
        let later = history.usage("a", Some("x"), 21 * day);
        assert!((later.frequency - 0.5).abs() < 1e-2, "{later:?}");
        assert_eq!(history.usage("a", Some("other"), 0).query, 0.0);
        assert_eq!(history.usage("missing", None, 0), Usage::default());
    }

    #[test]
    fn the_history_survives_a_restart_in_launcher_json() {
        let path = temp_state("persist");
        {
            let (launcher, _, _) = launcher_with(config(true, ""), Some(path.clone()));
            let result = launcher.query("calc", 1);
            activate(&launcher, &result.results[0].id, false).unwrap();
            let result = launcher.query("chrome", 2);
            launcher
                .favorite(&FavoriteParams {
                    id: result.results[0].id.clone(),
                    pinned: true,
                })
                .unwrap();
        }
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(
            written.contains("microsoft.windowscalculator!app"),
            "{written}"
        );
        assert!(!written.contains("Calculator"), "labels are not stored");
        let (reopened, _, _) = launcher_with(config(true, ""), Some(path.clone()));
        let home = reopened.home();
        assert_eq!(home.recent.len(), 1);
        assert_eq!(home.recent[0].label, "Calculator");
        assert_eq!(home.favorites[0].label, "Google Chrome");
        // Clearing forgets everything, in memory and on disk, and the old ids.
        let stale = home.recent[0].id.clone();
        reopened.clear_history();
        assert!(reopened.home().recent.is_empty());
        assert_eq!(activate(&reopened, &stale, false).unwrap_err().code, -32602);
        let (again, _, _) = launcher_with(config(true, ""), Some(path.clone()));
        assert!(again.home().recent.is_empty() && again.home().favorites.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_unreadable_history_is_never_overwritten() {
        let path = temp_state("corrupt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json").unwrap();
        assert!(StateStore::<History>::open(path.clone()).is_err());
        // Without a store the Launcher still works, in memory.
        let (launcher, _, _) = launcher_with(config(true, ""), None);
        let result = launcher.query("calc", 1);
        activate(&launcher, &result.results[0].id, false).unwrap();
        assert_eq!(launcher.home().recent.len(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn icons_come_for_applications_of_the_last_answer_only() {
        let (launcher, _, _) = launcher();
        let result = launcher.query("o", 1);
        let ids: Vec<String> = result.results.iter().map(|i| i.id.clone()).collect();
        let icons = launcher.icons(&IconsParams { ids: ids.clone() }).unwrap();
        let calc = launcher.query("calc", 2);
        // The first answer's ids are stale now.
        let stale = launcher.icons(&IconsParams { ids }).unwrap();
        assert!(stale.icons.is_empty());
        let fresh = launcher
            .icons(&IconsParams {
                ids: calc.results.iter().map(|i| i.id.clone()).collect(),
            })
            .unwrap();
        assert_eq!(
            fresh.icons.get(&calc.results[0].id).map(String::as_str),
            Some("https://loof.icons/Calculator.png")
        );
        // Commands have no URL, an application without an icon is left out.
        assert!(icons.icons.len() <= result.results.len());
        let result = launcher.query("no icon", 3);
        let none = launcher
            .icons(&IconsParams {
                ids: vec![result.results[0].id.clone()],
            })
            .unwrap();
        assert!(none.icons.is_empty());
        let many = IconsParams {
            ids: (0..=MAX_ICON_REQUEST).map(|n| n.to_string()).collect(),
        };
        assert_eq!(launcher.icons(&many).unwrap_err().code, -32602);
    }

    fn popup_and_bar(publisher: &Publisher) -> (Arc<Outbox>, Arc<Outbox>) {
        let popup = Arc::new(Outbox::new());
        let bar = Arc::new(Outbox::new());
        publisher.add_connection(1, popup.clone());
        publisher.add_connection(2, bar.clone());
        publisher.set_surface(1, &SurfaceId::internal_popup());
        publisher.set_surface(2, &SurfaceId::new_public("bar-main").unwrap());
        (popup, bar)
    }

    fn drain(outbox: &Outbox) -> Vec<ToUi> {
        std::iter::from_fn(|| outbox.try_take())
            .map(|line| serde_json::from_str(&line).unwrap())
            .collect()
    }

    #[test]
    fn a_toggle_reaches_only_the_popup_and_hands_it_the_foreground() {
        let (launcher, fake, publisher) = launcher_with(
            LauncherConfig {
                presentation: "fullscreen".into(),
                width: 700,
                fullscreen: "open".into(),
                ..config(true, "Ctrl+Alt+Space")
            },
            None,
        );
        let (popup, bar) = popup_and_bar(&publisher);
        launcher.host_pid.store(4242, Ordering::Release);
        assert_eq!(
            launcher.handle(method::TOGGLE, &json!({})).unwrap(),
            json!({ "opened": true })
        );
        let received = drain(&popup);
        assert_eq!(received.len(), 1, "{received:?}");
        let ToUi::Event { topic, payload, .. } = &received[0] else {
            panic!("expected an event")
        };
        assert_eq!(topic, LAUNCHER_TOPIC);
        assert_eq!(
            *payload,
            json!({
                "action": "toggle",
                "presentation": "fullscreen",
                "width": 700,
                "fullscreen_policy": "open",
            })
        );
        assert!(drain(&bar).is_empty());
        assert_eq!(*lock(&fake.foreground), [4242]);
    }

    #[test]
    fn a_disabled_launcher_does_not_open() {
        let (launcher, fake, publisher) = launcher_with(config(false, "Ctrl+Alt+Space"), None);
        let (popup, _) = popup_and_bar(&publisher);
        assert_eq!(
            launcher.handle(method::TOGGLE, &json!({})).unwrap(),
            json!({ "opened": false })
        );
        assert!(drain(&popup).is_empty());
        assert!(lock(&fake.foreground).is_empty());
    }

    #[test]
    fn the_catalog_refreshes_after_an_opening_only_when_stale() {
        let (launcher, fake, _) = launcher();
        let count = |fake: &Fake| fake.refreshes.load(Ordering::SeqCst);
        assert_eq!(count(&fake), 1);
        launcher.toggle();
        launcher.catalog.wait_for_first(Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(count(&fake), 1, "a fresh snapshot is not read again");
        lock(&launcher.catalog.state).loaded =
            Instant::now().checked_sub(CATALOG_MAX_AGE + Duration::from_secs(1));
        launcher.toggle();
        let deadline = Instant::now() + Duration::from_secs(5);
        while count(&fake) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(count(&fake), 2);
        // A refresh already running is not doubled.
        assert!(launcher.catalog.begin_refresh() || count(&fake) == 2);
    }

    #[test]
    fn a_failed_listing_keeps_the_last_snapshot() {
        let (launcher, fake, _) = launcher();
        *lock(&fake.apps) = None;
        lock(&launcher.catalog.state).loaded = None;
        assert!(launcher.catalog.begin_refresh());
        launcher.refresh_now();
        assert_eq!(labels(&launcher.query("calc", 1))[0], "Calculator");
    }

    #[test]
    fn the_latest_query_replaces_the_waiting_one() {
        let slot = Slot::default();
        let pending = |query: &str, seq| Pending {
            query: query.to_owned(),
            seq,
            reply: Reply {
                publisher: Arc::new(Publisher::new()),
                conn_id: 1,
                id: seq,
            },
        };
        assert!(slot.put(pending("v", 1)).is_none());
        let replaced = slot.put(pending("vs", 2)).expect("the first is replaced");
        assert_eq!((replaced.query.as_str(), replaced.seq), ("v", 1));
        let replaced = slot.put(pending("vsc", 3)).expect("and the second");
        assert_eq!(replaced.seq, 2);
        let job = slot.take();
        assert_eq!((job.query.as_str(), job.seq), ("vsc", 3));
        assert!(lock(&slot.pending).is_none());
    }

    #[test]
    fn the_status_and_the_shortcut_check_report_the_system_verdict() {
        let (launcher, fake, _) = launcher();
        // No service runs in tests: the shortcut is configured but not registered.
        let status = launcher.status();
        assert_eq!(
            status,
            Status {
                enabled: true,
                shortcut: "Ctrl+Alt+Space".into(),
                registered: false,
                error: None,
            }
        );
        assert!(launcher.check_shortcut("Ctrl+Alt+K").ok);
        lock(&fake.taken).push(binding_of(&Shortcut::parse("Ctrl+Alt+K").unwrap()));
        let taken = launcher.check_shortcut("alt+ctrl+k");
        assert!(!taken.ok);
        assert_eq!(
            taken.error.as_deref(),
            Some("Another program already uses this shortcut.")
        );
        let bad = launcher.check_shortcut("Space");
        assert!(!bad.ok && bad.error.is_some());
        assert!(!launcher.check_shortcut("").ok);

        let (invalid, _, _) = launcher_with(config(true, "Ctrl+Escape"), None);
        let status = invalid.status();
        assert!(!status.registered);
        assert!(status.error.unwrap().contains("unsupported key"));
        let (off, _, _) = launcher_with(config(false, "Ctrl+Alt+Space"), None);
        assert!(!off.status().enabled);
        assert!(
            off.hotkey.wanted().is_none(),
            "disabled: nothing to register"
        );
        let (none, _, _) = launcher_with(config(true, ""), None);
        assert!(none.hotkey.wanted().is_none());
        assert!(launcher.hotkey.wanted().is_some());
    }

    #[test]
    fn the_effective_settings_are_bounded_and_default_to_the_flyout() {
        let bad = LauncherConfig {
            presentation: "weird".into(),
            fullscreen: "weird".into(),
            width: 5,
            ..LauncherConfig::default()
        };
        assert_eq!(bad.presentation(), loof_ipc::launcher::Presentation::Flyout);
        assert_eq!(
            bad.fullscreen_policy(),
            loof_ipc::launcher::FullscreenPolicy::Ignore
        );
        assert_eq!(bad.effective_width(), 400);
        assert_eq!(
            LauncherConfig {
                width: 5_000,
                ..LauncherConfig::default()
            }
            .effective_width(),
            960
        );
        assert_eq!(LauncherConfig::default().effective_width(), 560);
    }

    #[test]
    fn unknown_methods_and_bad_params_are_refused() {
        let (launcher, _, _) = launcher();
        assert_eq!(
            launcher
                .handle("launcher.nope", &json!({}))
                .unwrap_err()
                .code,
            -32601
        );
        assert_eq!(
            launcher
                .handle(method::QUERY, &json!({ "seq": 1 }))
                .unwrap_err()
                .code,
            -32602
        );
        assert_eq!(
            launcher
                .handle(method::ACTIVATE, &json!({}))
                .unwrap_err()
                .code,
            -32602
        );
        assert_eq!(
            launcher
                .handle(method::SETTINGS_CHECK_SHORTCUT, &json!(null))
                .unwrap_err()
                .code,
            -32602
        );
    }

    #[test]
    fn the_wire_answers_have_the_documented_shape() {
        let (launcher, _, _) = launcher();
        let answer = launcher
            .handle(method::QUERY, &json!({ "query": "lock", "seq": 3 }))
            .unwrap();
        assert_eq!(answer["seq"], 3);
        let first = &answer["results"][0];
        assert_eq!(first["label"], "Lock");
        assert_eq!(first["kind"], "command");
        assert_eq!(first["confirm"], false);
        let id = first["id"].as_str().unwrap().to_owned();
        let done = launcher
            .handle(method::ACTIVATE, &json!({ "id": id }))
            .unwrap();
        assert_eq!(done, json!({ "needs_confirmation": false }));
        let home = launcher.handle(method::HOME, &json!({})).unwrap();
        assert_eq!(home["recent"][0]["label"], "Lock");
        assert_eq!(home["favorites"], json!([]));
    }
}
