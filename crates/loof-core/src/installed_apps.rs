//! Installed applications offered for pinning: the Settings role lists them, asks for
//! their icons and pins one on a Dock, including an application the Dock never listed. It also
//! reads the pinned applications of a Dock and unpins one: they are runtime state of the Dock,
//! which Settings edits at once, outside the configuration draft.
//!
//! - **On demand**: each listing reads `shell:AppsFolder` again ([`loof_winsys::apps`]); nothing
//!   is indexed nor watched while no one asks.
//! - **Opaque identifiers**: the list carries an `id` and a label, never a path. A pin
//!   request names an `id` of the last listing; the launch descriptor never leaves the core.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use loof_ipc::RpcError;
use loof_ipc::dock::PinnedEntry;
use loof_ipc::settings::method;
use loof_winsys::AppIdentity;
use loof_winsys::apps::InstalledApp;
use serde::Deserialize;
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;

use crate::config::PinnedApp;
use crate::dock;
use crate::pin_groups;
use crate::service_supervisor::ComApartment;

/// Icons resolved by one request: a screenful of rows, not the whole list. A cold extraction
/// costs about a tenth of a second, and the request holds its connection meanwhile.
const MAX_ICONS: usize = 32;

/// One application of the last listing, kept to resolve the `id` a later request names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    /// The item's name inside `shell:AppsFolder`, which launches it.
    pub(crate) app_id: String,
    pub(crate) name: String,
    /// Executable its windows may group under: the target of a Start menu shortcut that passes
    /// no argument. `None` for a packaged application and for a shortcut with arguments, whose
    /// windows are not those of the bare executable.
    pub(crate) exe: Option<String>,
}

/// Shell threads extracting the icons of one request.
const ICON_THREADS: usize = 4;

/// `id → icon URL` of every icon extracted since the core started: asking again for a row already
/// seen costs a file check instead of a new extraction.
static ICON_URLS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `id → candidate` of the last listing, replaced by the next one.
static CATALOG: LazyLock<Mutex<HashMap<String, Candidate>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

impl Candidate {
    /// `None` for an item that is not an application: a document, a link, an uninstaller.
    fn from_item(item: InstalledApp) -> Option<Self> {
        let exe = match item.target {
            None => None,
            Some(target) => {
                let path = Path::new(&target);
                if !path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
                {
                    return None;
                }
                let stem = path.file_stem()?.to_string_lossy().to_lowercase();
                if stem.starts_with("unins") {
                    return None;
                }
                (!item.arguments).then_some(target)
            }
        };
        Some(Self {
            app_id: item.app_id,
            name: item.name,
            exe,
        })
    }

    /// Opaque identifier of the application: a digest of its AppsFolder name, which may be a
    /// path. The same application keeps its `id` from one listing to the next.
    pub(crate) fn id(&self) -> String {
        digest(&self.app_id.to_lowercase())
    }

    /// Is this application pinned, given the `app_key`s of a Dock's pins? A pin made from it
    /// groups under its AppsFolder name or under its executable.
    fn pinned_among(&self, keys: &HashSet<String>) -> bool {
        keys.contains(&self.app_id.to_lowercase())
            || self
                .exe
                .as_ref()
                .is_some_and(|exe| keys.contains(&exe.to_lowercase()))
    }

    /// Windows derived the AppsFolder name from the shortcut's target path: no window carries it
    /// as its AUMID, they group under the executable.
    fn derived(&self) -> bool {
        self.app_id.contains('\\')
    }

    /// Identity the pin starts with, and the key of its icon in the cache.
    pub(crate) fn identity(&self) -> AppIdentity {
        match &self.exe {
            Some(exe) if self.derived() => AppIdentity::Exe(exe.clone()),
            _ => AppIdentity::Aumid(self.app_id.clone()),
        }
    }

    /// The pin to persist. `observed` is the identity of the application's windows when it is
    /// running; without it, a shortcut that declares its own AUMID yields a tentative pin, settled
    /// by the first window seen.
    fn descriptor(&self, observed: Option<&AppIdentity>) -> PinnedApp {
        let label = Some(self.name.clone());
        let Some(exe) = &self.exe else {
            return PinnedApp::Detailed {
                exe: None,
                aumid: Some(self.app_id.clone()),
                label,
                tentative: false,
            };
        };
        let (aumid, tentative) = match observed {
            _ if self.derived() => (None, false),
            Some(AppIdentity::Exe(_)) => (None, false),
            Some(AppIdentity::Aumid(_)) => (Some(self.app_id.clone()), false),
            _ => (Some(self.app_id.clone()), true),
        };
        PinnedApp::Detailed {
            exe: Some(exe.clone()),
            aumid,
            label,
            tentative,
        }
    }
}

/// Opaque identifier standing for `text`, which may be a path.
fn digest(text: &str) -> String {
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Runs `work` on a thread of its own with COM initialized (STA), as the shell requires.
fn on_shell_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || {
        let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED).ok();
        work()
    })
    .join()
    .ok()
}

fn invalid(error: impl std::fmt::Display) -> RpcError {
    RpcError {
        code: -32602,
        message: format!("invalid params: {error}"),
    }
}

fn failed(message: impl Into<String>) -> RpcError {
    RpcError {
        code: -32000,
        message: message.into(),
    }
}

fn candidate(id: &str) -> Option<Candidate> {
    CATALOG.lock().ok()?.get(id).cloned()
}

#[derive(Deserialize)]
struct ListRef {
    /// The Dock whose pins flag the applications already pinned.
    #[serde(default)]
    surface: Option<String>,
}

/// Reads `shell:AppsFolder` and returns the applications sorted by name, without touching the
/// catalog of the last Settings listing. `None` when the shell thread could not run. Also the
/// source of the Launcher's snapshot.
pub(crate) fn read_catalog() -> Option<Vec<Candidate>> {
    let items = on_shell_thread(loof_winsys::apps::installed)?;
    let mut candidates: Vec<Candidate> =
        items.into_iter().filter_map(Candidate::from_item).collect();
    candidates.sort_by_cached_key(|candidate| candidate.name.to_lowercase());
    Some(candidates)
}

/// Reads the installed applications, replaces the catalog and returns them sorted by name, each
/// flagged `pinned` when the Dock `surface` already holds it.
fn list(params: &Value) -> Result<Value, RpcError> {
    let request: ListRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    let pinned: HashSet<String> = request
        .surface
        .iter()
        .flat_map(|surface| dock::pinned_entries(surface))
        .map(|entry| entry.app_key)
        .collect();
    let candidates = read_catalog().ok_or_else(|| failed("installed applications unavailable"))?;
    let applications: Vec<Value> = candidates
        .iter()
        .map(|candidate| {
            json!({
                "id": candidate.id(),
                "label": candidate.name,
                "pinned": candidate.pinned_among(&pinned),
            })
        })
        .collect();
    if let Ok(mut catalog) = CATALOG.lock() {
        *catalog = candidates
            .into_iter()
            .map(|candidate| (candidate.id(), candidate))
            .collect();
    }
    Ok(json!({ "applications": applications }))
}

#[derive(Deserialize)]
struct IconsRef {
    ids: Vec<String>,
}

/// Icon URL of each requested `id` of the last listing, `null` when the shell has none.
fn icons(params: &Value) -> Result<Value, RpcError> {
    let request: IconsRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    if request.ids.len() > MAX_ICONS {
        return Err(invalid(format!("at most {MAX_ICONS} ids per request")));
    }
    let candidates: Vec<Candidate> = request.ids.iter().filter_map(|id| candidate(id)).collect();
    let mut icons = serde_json::Map::new();
    for (candidate, url) in candidates.iter().zip(icon_urls(&candidates)) {
        icons.insert(candidate.id(), json!(url));
    }
    Ok(json!({ "icons": icons }))
}

/// Icon URL of each candidate, in the order given, `None` where the shell has none. An icon
/// already extracted is served from the cache while its file is still there; the others are
/// extracted on a few shell threads at once. Shared by Settings and the Launcher.
pub(crate) fn icon_urls(candidates: &[Candidate]) -> Vec<Option<String>> {
    let cache_dir = dock::icon_cache_dir();
    let mut cold = Vec::new();
    let mut urls: Vec<Option<String>> = candidates
        .iter()
        .map(|candidate| {
            let known = ICON_URLS
                .lock()
                .ok()
                .and_then(|urls| urls.get(&candidate.id()).cloned())
                .filter(|url| dock::icon_file_exists(url, &cache_dir));
            if known.is_none() {
                cold.push(candidate.clone());
            }
            known
        })
        .collect();
    if cold.is_empty() {
        return urls;
    }
    let extracted: HashMap<String, Option<String>> =
        extract_icons(cold, &cache_dir).into_iter().collect();
    for (candidate, url) in candidates.iter().zip(&mut urls) {
        if url.is_none()
            && let Some(found) = extracted.get(&candidate.id()).cloned()
        {
            if let (Some(found), Ok(mut cache)) = (&found, ICON_URLS.lock()) {
                cache.insert(candidate.id(), found.clone());
            }
            *url = found;
        }
    }
    urls
}

/// Extracts the icon of each candidate into `cache_dir`, on a few shell threads at once: an
/// extraction costs about a tenth of a second, and a request holds its connection meanwhile.
fn extract_icons(candidates: Vec<Candidate>, cache_dir: &Path) -> Vec<(String, Option<String>)> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let _ = std::fs::create_dir_all(cache_dir);
    let share = candidates.len().div_ceil(ICON_THREADS);
    let workers: Vec<_> = candidates
        .chunks(share)
        .map(|share| {
            let (share, cache_dir) = (share.to_vec(), cache_dir.to_path_buf());
            std::thread::spawn(move || {
                let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED).ok();
                share
                    .iter()
                    .map(|candidate| {
                        let url = dock::extract_icon_url(
                            &candidate.identity(),
                            candidate.exe.as_deref(),
                            &cache_dir,
                        );
                        (candidate.id(), url)
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    // A worker that panicked leaves its applications without an icon; the others still answer.
    workers
        .into_iter()
        .flat_map(|worker| worker.join().unwrap_or_default())
        .collect()
}

#[derive(Deserialize)]
struct PinRef {
    surface: String,
    id: String,
    /// A group of the pinned tree to pin straight into.
    #[serde(default)]
    group: Option<String>,
}

/// Pins an application of the last listing on a Dock, into a group of it when asked.
fn pin(params: &Value) -> Result<Value, RpcError> {
    let request: PinRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    dock_surface(&request.surface)?;
    let candidate = candidate(&request.id)
        .ok_or_else(|| invalid(format!("unknown application `{}`", request.id)))?;
    let group = request
        .group
        .as_deref()
        .map(|id| group_key_of(&request.surface, id))
        .transpose()?;
    let observed = dock::observed_identity(&candidate.app_id, candidate.exe.as_deref());
    let descriptor = candidate.descriptor(observed.as_ref());
    match group {
        Some(group) => dock::pin_into_group(&request.surface, descriptor, &group),
        None => dock::pin_descriptor(&request.surface, descriptor),
    }
    .map_err(failed)?;
    Ok(json!({ "status": "pinned" }))
}

#[derive(Deserialize)]
struct PinPathRef {
    surface: String,
    /// Absolute path the user picked in the system dialog.
    path: String,
    /// A group of the pinned tree to pin straight into.
    #[serde(default)]
    group: Option<String>,
}

/// Pins a file or a folder the user picked, on a Dock, into a group of it when asked. The path
/// comes from the user's own gesture and goes no further than the core.
fn pin_path(params: &Value) -> Result<Value, RpcError> {
    let request: PinPathRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    dock_surface(&request.surface)?;
    let group = request
        .group
        .as_deref()
        .map(|id| group_key_of(&request.surface, id))
        .transpose()?;
    dock::pin_path(&request.surface, &request.path, group.as_deref())
        .map_err(dock::PinPathError::into_rpc)?;
    Ok(json!({ "status": "pinned" }))
}

#[derive(Deserialize)]
struct SurfaceRef {
    surface: String,
}

fn dock_surface(surface: &str) -> Result<(), RpcError> {
    if dock::is_dock_surface(surface) {
        Ok(())
    } else {
        Err(invalid(format!("`{surface}` is not a Dock")))
    }
}

/// An item of the pinned tree of a Dock: its entry, and the key of the group holding it.
#[derive(Debug, Clone, PartialEq)]
struct Placed {
    entry: PinnedEntry,
    group: Option<String>,
}

impl Placed {
    fn is_group(&self) -> bool {
        pin_groups::is_group_key(&self.entry.app_key)
    }
}

/// Every item of a pinned tree by its opaque `id` (a digest of its key): the top-level ones, and
/// the applications inside groups.
fn placed_ids(tree: &[PinnedEntry]) -> HashMap<String, Placed> {
    let mut placed = HashMap::new();
    for entry in tree {
        for item in &entry.items {
            placed.insert(
                digest(&item.app_key),
                Placed {
                    entry: item.clone(),
                    group: Some(entry.app_key.clone()),
                },
            );
        }
        placed.insert(
            digest(&entry.app_key),
            Placed {
                entry: entry.clone(),
                group: None,
            },
        );
    }
    placed
}

/// The item of the Dock `surface` that `id` names.
fn placed(surface: &str, id: &str) -> Result<Placed, RpcError> {
    placed_ids(&dock::pinned_tree(surface))
        .remove(id)
        .ok_or_else(|| invalid(format!("unknown pinned item `{id}`")))
}

/// The key of the group of the Dock `surface` that `id` names.
fn group_key_of(surface: &str, id: &str) -> Result<String, RpcError> {
    let item = placed(surface, id)?;
    if item.is_group() {
        Ok(item.entry.app_key)
    } else {
        Err(invalid(format!("`{id}` is not a group")))
    }
}

/// An entry of the pinned tree as the connection carries it: opaque `id`, label and icon, the
/// `kind` of a folder or a document, and the `items` of a group.
fn node(entry: &PinnedEntry) -> Value {
    let mut node = leaf(entry);
    if !entry.items.is_empty() {
        node["items"] = entry.items.iter().map(leaf).collect();
    }
    node
}

fn leaf(entry: &PinnedEntry) -> Value {
    let mut leaf =
        json!({ "id": digest(&entry.app_key), "label": entry.label, "icon": entry.icon });
    // A folder or a document says so, for the glyph shown while it has no icon.
    if let Some(kind) = &entry.kind {
        leaf["kind"] = json!(kind);
    }
    leaf
}

/// Pinned items of a Dock, groups with their applications, in the order of its list; and the
/// applications of the last listing that it pins.
fn pinned(params: &Value) -> Result<Value, RpcError> {
    let request: SurfaceRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    dock_surface(&request.surface)?;
    let tree = dock::pinned_tree(&request.surface);
    let keys: HashSet<String> = tree
        .iter()
        .flat_map(|entry| {
            if entry.items.is_empty() {
                std::slice::from_ref(entry).iter()
            } else {
                entry.items.iter()
            }
        })
        .map(|entry| entry.app_key.clone())
        .collect();
    let held: Vec<String> = CATALOG
        .lock()
        .map(|catalog| {
            catalog
                .iter()
                .filter(|(_, candidate)| candidate.pinned_among(&keys))
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default();
    let pinned: Vec<Value> = tree.iter().map(node).collect();
    Ok(json!({ "pinned": pinned, "held": held }))
}

#[derive(Deserialize)]
struct UnpinRef {
    surface: String,
    id: String,
}

/// Unpins an item of a Dock, named by its `id` of [`pinned`]: a group goes with its applications.
fn unpin(params: &Value) -> Result<Value, RpcError> {
    let request: UnpinRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    dock_surface(&request.surface)?;
    let item = placed(&request.surface, &request.id)?;
    dock::set_pinned(&request.surface, &item.entry.app_key, false).map_err(failed)?;
    Ok(json!({ "status": "unpinned" }))
}

#[derive(Deserialize)]
struct GroupRef {
    surface: String,
    id: String,
    onto: String,
}

/// The key of the top-level item an application is dropped `onto`: an application inside a group
/// stands for its group.
fn group_target(target: Placed) -> String {
    target.group.unwrap_or(target.entry.app_key)
}

/// Puts an application in a group, or forms one around another application.
fn group(params: &Value) -> Result<Value, RpcError> {
    let request: GroupRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    dock_surface(&request.surface)?;
    let item = placed(&request.surface, &request.id)?;
    if item.is_group() {
        return Err(invalid("a group cannot join a group"));
    }
    let onto = group_target(placed(&request.surface, &request.onto)?);
    if onto == item.entry.app_key {
        return Err(invalid("an application cannot be grouped with itself"));
    }
    dock::group_pins(&request.surface, &item.entry.app_key, &onto).map_err(failed)?;
    Ok(json!({ "status": "grouped" }))
}

#[derive(Deserialize)]
struct UngroupRef {
    surface: String,
    id: String,
}

/// Moves an application out of its group, right after it.
fn ungroup(params: &Value) -> Result<Value, RpcError> {
    let request: UngroupRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    dock_surface(&request.surface)?;
    let item = placed(&request.surface, &request.id)?;
    if item.group.is_none() {
        return Err(invalid(format!("`{}` is not in a group", request.id)));
    }
    dock::ungroup_pin(&request.surface, &item.entry.app_key).map_err(failed)?;
    Ok(json!({ "status": "ungrouped" }))
}

/// Pinned items one request may reorder.
const MAX_REORDERED: usize = 512;

#[derive(Deserialize)]
struct ReorderRef {
    surface: String,
    ids: Vec<String>,
    #[serde(default)]
    group: Option<String>,
}

/// The keys `ids` name among the items of one list of a pinned tree: the top-level one when
/// `group` is `None`, else the applications of that group.
fn list_keys(
    index: &HashMap<String, Placed>,
    ids: &[String],
    group: Option<&str>,
) -> Result<Vec<String>, RpcError> {
    ids.iter()
        .map(|id| {
            index
                .get(id)
                .filter(|item| item.group.as_deref() == group)
                .map(|item| item.entry.app_key.clone())
                .ok_or_else(|| invalid(format!("`{id}` is not an item of that list")))
        })
        .collect()
}

/// Reorders the top-level items of a Dock, or the applications of one of its groups.
fn reorder(params: &Value) -> Result<Value, RpcError> {
    let request: ReorderRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    dock_surface(&request.surface)?;
    if request.ids.len() > MAX_REORDERED {
        return Err(invalid(format!("at most {MAX_REORDERED} ids per request")));
    }
    let index = placed_ids(&dock::pinned_tree(&request.surface));
    let group = request
        .group
        .as_deref()
        .map(|id| group_key_of(&request.surface, id))
        .transpose()?;
    let keys = list_keys(&index, &request.ids, group.as_deref())?;
    match &group {
        Some(group) => dock::reorder_group(&request.surface, group, &keys),
        None => dock::reorder_pinned(&request.surface, &keys),
    }
    .map_err(failed)?;
    Ok(json!({ "status": "reordered" }))
}

#[derive(Deserialize)]
struct RenameRef {
    surface: String,
    id: String,
    label: String,
}

/// Sets the label of a group.
fn rename(params: &Value) -> Result<Value, RpcError> {
    let request: RenameRef = serde_json::from_value(params.clone()).map_err(invalid)?;
    dock_surface(&request.surface)?;
    if request.label.chars().count() > dock::MAX_GROUP_LABEL {
        return Err(invalid(format!(
            "a label has {} characters at most",
            dock::MAX_GROUP_LABEL
        )));
    }
    let group = group_key_of(&request.surface, &request.id)?;
    dock::rename_group(&request.surface, &group, &request.label).map_err(failed)?;
    Ok(json!({ "status": "renamed" }))
}

/// Executes a `settings.applications.*` command.
pub fn handle_command(command: &str, params: &Value) -> Result<Value, RpcError> {
    match command {
        method::APPLICATIONS_LIST => list(params),
        method::APPLICATIONS_PINNED => pinned(params),
        method::APPLICATIONS_UNPIN => unpin(params),
        method::APPLICATIONS_ICONS => icons(params),
        method::APPLICATIONS_PIN => pin(params),
        method::APPLICATIONS_PIN_PATH => pin_path(params),
        method::APPLICATIONS_GROUP => group(params),
        method::APPLICATIONS_UNGROUP => ungroup(params),
        method::APPLICATIONS_REORDER => reorder(params),
        method::APPLICATIONS_RENAME => rename(params),
        other => Err(RpcError {
            code: -32601,
            message: format!("unknown method '{other}'"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(app_id: &str, target: Option<&str>, arguments: bool) -> InstalledApp {
        InstalledApp {
            app_id: app_id.into(),
            name: "Name".into(),
            target: target.map(str::to_owned),
            arguments,
        }
    }

    fn candidate_of(app_id: &str, target: Option<&str>, arguments: bool) -> Candidate {
        Candidate::from_item(item(app_id, target, arguments)).expect("an application")
    }

    #[test]
    fn documents_links_and_uninstallers_are_not_applications() {
        let folder = "{6D809377-6AF0-444B-8957-A3773F02200E}";
        for target in [
            "C:\\Program Files\\App\\manual.chm",
            "C:\\Program Files\\App\\readme.url",
            "C:\\Program Files\\App\\unins000.exe",
            "C:\\Program Files\\App\\Uninstall.exe",
        ] {
            let item = item(&format!("{folder}\\App\\x"), Some(target), false);
            assert_eq!(Candidate::from_item(item), None, "{target}");
        }
        assert!(Candidate::from_item(item("Vendor.App_x!App", None, false)).is_some());
    }

    #[test]
    fn a_packaged_application_pins_by_its_aumid() {
        let candidate = candidate_of("Vendor.App_x!App", None, false);
        // The id is a digest: stable for the application, whatever the case, and no path.
        assert_eq!(candidate.id().len(), 16);
        assert_eq!(
            candidate.id(),
            candidate_of("VENDOR.APP_X!APP", None, false).id()
        );
        assert_ne!(
            candidate.id(),
            candidate_of("Vendor.Other!App", None, false).id()
        );
        let path = "F:\\Games\\launcher.exe";
        assert!(
            !candidate_of(path, Some(path), false)
                .id()
                .contains("launcher")
        );
        assert_eq!(
            candidate.identity(),
            AppIdentity::Aumid("Vendor.App_x!App".into())
        );
        assert_eq!(
            candidate.descriptor(None),
            PinnedApp::Detailed {
                exe: None,
                aumid: Some("Vendor.App_x!App".into()),
                label: Some("Name".into()),
                tentative: false,
            }
        );
    }

    #[test]
    fn a_path_derived_name_pins_by_its_executable() {
        let exe = "F:\\Games\\launcher.exe";
        let candidate = candidate_of(exe, Some(exe), false);
        assert_eq!(candidate.identity(), AppIdentity::Exe(exe.into()));
        assert_eq!(
            candidate.descriptor(None),
            PinnedApp::Detailed {
                exe: Some(exe.into()),
                aumid: None,
                label: Some("Name".into()),
                tentative: false,
            }
        );
    }

    #[test]
    fn a_declared_aumid_is_tentative_until_a_window_tells() {
        let exe = "C:\\Program Files\\Editor\\editor.exe";
        let candidate = candidate_of("Vendor.Editor", Some(exe), false);
        let pin = |aumid: Option<&str>, tentative| PinnedApp::Detailed {
            exe: Some(exe.into()),
            aumid: aumid.map(str::to_owned),
            label: Some("Name".into()),
            tentative,
        };
        assert_eq!(candidate.descriptor(None), pin(Some("Vendor.Editor"), true));
        // Already running: its windows say how they group.
        assert_eq!(
            candidate.descriptor(Some(&AppIdentity::Aumid("Vendor.Editor".into()))),
            pin(Some("Vendor.Editor"), false)
        );
        assert_eq!(
            candidate.descriptor(Some(&AppIdentity::Exe(exe.into()))),
            pin(None, false)
        );
    }

    #[test]
    fn a_shortcut_with_arguments_never_groups_under_the_bare_executable() {
        let candidate = candidate_of(
            "Browser.WebApp.1234",
            Some("C:\\Program Files\\Browser\\browser.exe"),
            true,
        );
        assert_eq!(candidate.exe, None);
        assert_eq!(
            candidate.descriptor(None),
            PinnedApp::Detailed {
                exe: None,
                aumid: Some("Browser.WebApp.1234".into()),
                label: Some("Name".into()),
                tentative: false,
            }
        );
    }

    #[test]
    fn an_application_is_pinned_under_its_aumid_or_its_executable() {
        let exe = "C:\\Program Files\\Editor\\editor.exe";
        let editor = candidate_of("Vendor.Editor", Some(exe), false);
        let keys = |keys: &[&str]| keys.iter().map(|key| key.to_string()).collect();
        assert!(editor.pinned_among(&keys(&["vendor.editor"])));
        // Settled under the executable, or pinned from a running window.
        assert!(editor.pinned_among(&keys(&["c:\\program files\\editor\\editor.exe"])));
        assert!(!editor.pinned_among(&keys(&["vendor.other"])));
        assert!(!editor.pinned_among(&HashSet::new()));
        // A shortcut with arguments is not pinned because the bare executable is.
        let web = candidate_of("Browser.WebApp.1234", Some(exe), true);
        assert!(!web.pinned_among(&keys(&["c:\\program files\\editor\\editor.exe"])));
    }

    #[test]
    fn pinned_applications_are_read_and_removed_on_a_dock_only() {
        for outcome in [
            pinned(&json!({ "surface": "no-such-dock" })),
            unpin(&json!({ "surface": "no-such-dock", "id": "x" })),
            list(&json!({ "surface": 3 })),
            group(&json!({ "surface": "no-such-dock", "id": "x", "onto": "y" })),
            ungroup(&json!({ "surface": "no-such-dock", "id": "x" })),
            reorder(&json!({ "surface": "no-such-dock", "ids": [] })),
            rename(&json!({ "surface": "no-such-dock", "id": "x", "label": "Work" })),
            // A malformed request is refused before any lookup.
            group(&json!({ "surface": "no-such-dock", "id": "x" })),
            reorder(&json!({ "surface": "no-such-dock", "ids": "x" })),
        ] {
            assert_eq!(outcome.unwrap_err().code, -32602);
        }
    }

    fn entry(key: &str, items: Vec<PinnedEntry>) -> PinnedEntry {
        PinnedEntry {
            app_key: key.into(),
            label: key.to_uppercase(),
            icon: None,
            items,
            kind: None,
        }
    }

    /// `a`, then `group:1` holding `b` and `c`.
    fn tree() -> Vec<PinnedEntry> {
        vec![
            entry("a", vec![]),
            entry("group:1", vec![entry("b", vec![]), entry("c", vec![])]),
        ]
    }

    #[test]
    fn the_pinned_tree_carries_opaque_ids_and_groups_with_their_items() {
        let tree = tree();
        let value = node(&tree[1]);
        assert_eq!(value["id"], digest("group:1"));
        assert_eq!(value["label"], "GROUP:1");
        assert_eq!(value["items"][1]["id"], digest("c"));
        // An application has no `items`, and no key crosses the connection.
        let plain = node(&tree[0]);
        assert!(plain.get("items").is_none());
        assert!(!plain.to_string().contains("\"a\""));
    }

    #[test]
    fn every_item_of_the_tree_is_found_with_the_group_holding_it() {
        let index = placed_ids(&tree());
        assert_eq!(index.len(), 4);
        assert_eq!(index[&digest("a")].group, None);
        assert_eq!(index[&digest("b")].group.as_deref(), Some("group:1"));
        assert!(index[&digest("group:1")].is_group());
        assert!(!index[&digest("c")].is_group());
        // An application of a group stands for its group when something is dropped onto it.
        assert_eq!(group_target(index[&digest("b")].clone()), "group:1");
        assert_eq!(group_target(index[&digest("a")].clone()), "a");
        assert_eq!(group_target(index[&digest("group:1")].clone()), "group:1");
    }

    #[test]
    fn a_reordering_names_items_of_one_list_only() {
        let index = placed_ids(&tree());
        let ids = |keys: &[&str]| -> Vec<String> { keys.iter().map(|key| digest(key)).collect() };
        assert_eq!(
            list_keys(&index, &ids(&["group:1", "a"]), None).unwrap(),
            ["group:1", "a"]
        );
        assert_eq!(
            list_keys(&index, &ids(&["c", "b"]), Some("group:1")).unwrap(),
            ["c", "b"]
        );
        // A top-level item is no item of a group, nor the other way round; an unknown id neither.
        for refused in [
            list_keys(&index, &ids(&["b"]), None),
            list_keys(&index, &ids(&["a"]), Some("group:1")),
            list_keys(&index, &["nope".to_owned()], None),
        ] {
            assert_eq!(refused.unwrap_err().code, -32602);
        }
    }

    #[test]
    fn requests_are_checked_before_any_work() {
        let unknown = pin(&json!({ "surface": "no-such-dock", "id": "x" })).unwrap_err();
        assert_eq!(unknown.code, -32602);
        for refused in [
            pin_path(&json!({ "surface": "no-such-dock", "path": "C:\\Windows" })),
            pin_path(&json!({ "surface": "no-such-dock" })),
        ] {
            assert_eq!(refused.unwrap_err().code, -32602);
        }
        let ids: Vec<String> = (0..=MAX_ICONS).map(|index| index.to_string()).collect();
        assert_eq!(icons(&json!({ "ids": ids })).unwrap_err().code, -32602);
        assert_eq!(
            handle_command("settings.applications.nope", &json!({}))
                .unwrap_err()
                .code,
            -32601
        );
    }

    /// **Empirical probe** (ignored in CI: depends on the installed applications, and writes
    /// icons to a temporary folder). Prints the shape of the listing, never its content.
    ///
    /// `cargo test -p loof-core -- --ignored --nocapture installed_probe`
    #[test]
    #[ignore]
    fn installed_probe() {
        let (items, candidates, launchable, icons) = on_shell_thread(|| {
            let items = loof_winsys::apps::installed();
            let count = items.len();
            let candidates: Vec<Candidate> =
                items.into_iter().filter_map(Candidate::from_item).collect();
            // The shell resolves `shell:AppsFolder\<app_id>`, the path a pin by AUMID launches.
            let launchable = candidates
                .iter()
                .filter(|candidate| {
                    loof_winsys::launch::aumid_display_name(&candidate.app_id).is_some()
                })
                .count();
            let cache = std::env::temp_dir().join("loof-installed-probe");
            let _ = std::fs::remove_dir_all(&cache);
            // A screenful, one icon after the other then on the request's threads.
            let screen: Vec<Candidate> = candidates.iter().take(12).cloned().collect();
            let started = std::time::Instant::now();
            for candidate in &screen {
                dock::extract_icon_url(&candidate.identity(), candidate.exe.as_deref(), &cache);
            }
            let one_by_one = started.elapsed();
            let _ = std::fs::remove_dir_all(&cache);
            let started = std::time::Instant::now();
            extract_icons(screen, &cache);
            println!(
                "a screenful of 12 icons: {one_by_one:?} one by one, {:?} on {ICON_THREADS} threads",
                started.elapsed()
            );
            let icons = extract_icons(candidates.clone(), &cache)
                .iter()
                .filter(|(_, url)| url.is_some())
                .count();
            (count, candidates, launchable, icons)
        })
        .expect("shell thread");
        let tentative = candidates
            .iter()
            .filter(|candidate| {
                matches!(
                    candidate.descriptor(None),
                    PinnedApp::Detailed {
                        tentative: true,
                        ..
                    }
                )
            })
            .count();
        let by_exe = candidates
            .iter()
            .filter(|candidate| matches!(candidate.identity(), AppIdentity::Exe(_)))
            .count();
        println!(
            "{items} items, {} applications: {by_exe} by executable, {tentative} tentative, \
             {launchable} resolved in AppsFolder, {icons} with an icon",
            candidates.len()
        );
    }
}
