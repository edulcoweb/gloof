//! Setups: a whole desktop, shared as one `.gloof-setup` file.
//!
//! The core is the only reader and writer of the archives: Settings hands it the bytes (base64) and
//! gets back typed answers ([`loof_ipc::setup`]). Four commands (`settings.setup.*`):
//!
//! - **inspect** says what an archive (or a Setup of the library) holds and what importing it would
//!   do. It writes nothing.
//! - **import** keeps the archive in the library (`<config dir>\setups\<id>\`) and installs the
//!   Themes and Effects it embeds, labelled `setup:<id>`. It does not change the desktop: trying a
//!   Setup on is a draft of Settings.
//! - **export** captures the **saved** configuration (never a draft) as an archive.
//! - **delete** removes a Setup of the library.
//!
//! What a Setup carries, and what it never does: the Theme and its layers, the Effects
//! with their scope, the layout (Surfaces and defaults, in the configuration's own grammar, migrated
//! to the current schema). Never: pinned items, a path of the machine (drive, share, `%VAR%`,
//! `file:`), a Module that is not built into gloof, a screen identity (EDID, GDI name) which becomes
//! a **role**, a preference of the machine (`hide_taskbar`, `fullscreen_saving`, `developer_mode`).
//! The wallpaper is a typed reference; its file is read, and embedded, only when the author ticked
//! the box.
//!
//! Archives are hardened like the Effect ones (`effects.rs`): a flat ZIP, known names only, no
//! directory, link, duplicate, encryption or path trick, and a limit per file and for the whole.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Read, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use loof_ipc::SurfaceId;
use loof_ipc::setup::{
    self as ipc, Compatibility, Conflict, DeleteParams, DeleteResult, Desktop, Dropped,
    DroppedKind, EmbeddedWallpaper, ExportParams, ExportResult, ImportParams, ImportResult,
    InspectParams, InspectResult, InstalledSetup, Orientation, PackageKind, PackageSource,
    PackageStatus, Screen, ScreenHint, ScreenMatch, ScreenRole, SetupAnalysis, SetupEffect,
    SetupEntry, SetupManifest, SetupTheme, ThemeFallback, ThemeRef, Wallpaper,
};
use loof_winsys::wallpaper::{ImageKind, WallpaperError, WallpaperFile};
use serde_json::{Map, Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::config::{self, CURRENT_CONFIG_VERSION, Config, SurfaceConfig};
use crate::effects::{EffectArchiveImport, EffectAssignment, EffectRuntime};
use crate::layer_writes;
use crate::registry_config;
use crate::themes::{ThemeLibrary, ThemeProfile, ThemeProfileKind, ThemeProvenance};

/// Most files an archive may list: the manifest, the preview, a wallpaper and one file per package.
const MAX_ENTRIES: usize = 128;
/// What all the files of an archive may weigh once unpacked.
const MAX_UNPACKED_BYTES: usize = 24 * 1024 * 1024;
/// An embedded `.gloof-theme` or `.gloof-effect`, as for those libraries.
const MAX_PACKAGE_BYTES: usize = 1024 * 1024;
/// Where displaced and automatic snapshots go, under the library root.
const SNAPSHOTS: &str = "_snapshots";
/// How many snapshots are kept.
const MAX_SNAPSHOTS: usize = 10;
const THEME_SUFFIX: &str = ".gloof-theme";
const EFFECT_SUFFIX: &str = ".gloof-effect";
/// The module options that name pinned items, whatever the registry says of them.
const PIN_OPTION: &str = "pinned";
/// The `[[surface]]` keys a Setup never carries.
const SURFACE_KEYS_LEFT_OUT: [&str; 4] = ["pinned", "hide_taskbar", "css", "css_external"];
/// The four zones of a Surface (`left` and `right` are the names before schema 12).
/// The highest `index` of an ordinal screen ([`ipc::SetupManifest::validate`]).
const MAX_ORDINAL: usize = 15;
const ZONES: [&str; 5] = ["start", "center", "end", "left", "right"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------------------------
// Failures
// ---------------------------------------------------------------------------------------------

/// Why a command did not run.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The parameters are malformed (`-32602`).
    Params(String),
    /// The archive or the library refuses (`-32020`, [`ipc::ERROR_CODE`]).
    Setup(String),
}

impl Failure {
    pub(crate) fn into_rpc(self) -> loof_ipc::RpcError {
        match self {
            Self::Params(message) => loof_ipc::RpcError {
                code: -32602,
                message,
            },
            Self::Setup(message) => loof_ipc::RpcError {
                code: ipc::ERROR_CODE as i32,
                message,
            },
        }
    }
}

type Outcome<T> = Result<T, Failure>;

fn refuse<T>(message: impl Into<String>) -> Outcome<T> {
    Err(Failure::Setup(message.into()))
}

fn setup_error(message: impl Into<String>) -> Failure {
    Failure::Setup(message.into())
}

/// The files of an archive besides `setup.toml`, by name.
type Files = BTreeMap<String, Vec<u8>>;

// ---------------------------------------------------------------------------------------------
// Screens of this machine
// ---------------------------------------------------------------------------------------------

/// One screen of this machine, as far as a Setup needs it.
#[derive(Clone, Debug)]
pub(crate) struct MachineScreen {
    pub primary: bool,
    /// What a Surface's `monitor` may call it: the `edid:` identity and the GDI name.
    pub targets: Vec<String>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The screens of this machine. Roles are found from it: `primary`, and the n-th screen that is
/// not the primary one, from left to right then from top to bottom.
#[derive(Clone, Debug, Default)]
pub(crate) struct MachineScreens {
    screens: Vec<MachineScreen>,
}

/// Where a screen sits among the roles.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Placement {
    Primary,
    /// The n-th other screen, from 1, and whether this machine has it.
    Ordinal {
        rank: usize,
        present: bool,
    },
}

impl MachineScreens {
    pub(crate) fn new(screens: Vec<MachineScreen>) -> Self {
        Self { screens }
    }

    pub(crate) fn detect() -> Self {
        Self::new(
            loof_monitor::list()
                .into_iter()
                .map(|monitor| MachineScreen {
                    primary: monitor.primary,
                    targets: monitor
                        .physical_id
                        .into_iter()
                        .chain(std::iter::once(monitor.device))
                        .collect(),
                    x: monitor.bounds.x,
                    y: monitor.bounds.y,
                    width: monitor.bounds.width,
                    height: monitor.bounds.height,
                })
                .collect(),
        )
    }

    fn primary(&self) -> Option<&MachineScreen> {
        self.screens.iter().find(|screen| screen.primary)
    }

    /// The screens that are not the primary one, in the order of the ordinal roles.
    fn others(&self) -> Vec<&MachineScreen> {
        let mut others: Vec<_> = self.screens.iter().filter(|s| !s.primary).collect();
        others.sort_by_key(|screen| (screen.x, screen.y));
        others
    }

    /// The role of the screen a Surface's `monitor` names, if this machine has it.
    fn placement_of(&self, target: &str) -> Option<Placement> {
        let found = self.screens.iter().find(|screen| {
            screen
                .targets
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(target))
        })?;
        if found.primary {
            return Some(Placement::Primary);
        }
        let rank = self
            .others()
            .iter()
            .position(|screen| std::ptr::eq(*screen, found))?;
        Some(Placement::Ordinal {
            rank: rank + 1,
            present: true,
        })
    }

    /// What a Surface's `monitor` is for the n-th other screen: the stable identity when it has
    /// one, the GDI name otherwise (the `target` of the snapshot's `monitors`).
    fn target_of_rank(&self, rank: usize) -> Option<String> {
        let screen = *self.others().get(rank.checked_sub(1)?)?;
        screen.targets.first().cloned()
    }

    fn hint_of(screen: &MachineScreen) -> ScreenHint {
        ScreenHint {
            orientation: Some(if screen.width >= screen.height {
                Orientation::Landscape
            } else {
                Orientation::Portrait
            }),
            min_width: u32::try_from(screen.width).ok().filter(|width| *width > 0),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// What the commands need from the running core
// ---------------------------------------------------------------------------------------------

/// Reads the wallpaper file of this machine, at most the given number of bytes.
pub(crate) type WallpaperReader<'a> = &'a dyn Fn(usize) -> Result<WallpaperFile, WallpaperError>;

/// The state the commands read. Built by Settings under its lock; tests build their own.
pub(crate) struct Env<'a> {
    pub library: &'a SetupLibrary,
    /// The **saved** configuration.
    pub config: &'a Config,
    pub registry: &'a Value,
    pub themes: Option<&'a ThemeLibrary>,
    pub effects: Option<&'a EffectRuntime>,
    pub screens: &'a MachineScreens,
    /// This gloof's version, to compare with `requires.gloof`.
    pub app_version: &'a str,
    pub wallpaper: WallpaperReader<'a>,
    /// The Windows user name, to warn when a text of the Setup holds it.
    pub user_name: Option<&'a str>,
}

// ---------------------------------------------------------------------------------------------
// Texts
// ---------------------------------------------------------------------------------------------

fn toml_to_json(value: &toml::Value) -> Result<Value, String> {
    Ok(match value {
        toml::Value::String(text) => Value::String(text.clone()),
        toml::Value::Integer(number) => Value::from(*number),
        toml::Value::Float(number) => serde_json::Number::from_f64(*number)
            .map(Value::Number)
            .ok_or_else(|| "a number is not finite".to_owned())?,
        toml::Value::Boolean(flag) => Value::Bool(*flag),
        toml::Value::Datetime(_) => return Err("dates have no place in a Setup".to_owned()),
        toml::Value::Array(items) => Value::Array(
            items
                .iter()
                .map(toml_to_json)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        toml::Value::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, item)| Ok((key.clone(), toml_to_json(item)?)))
                .collect::<Result<Map<_, _>, String>>()?,
        ),
    })
}

/// `setup.toml` as the manifest it is, strictly.
fn parse_manifest(text: &str) -> Outcome<SetupManifest> {
    let table: toml::Table = text.parse().map_err(|error: toml::de::Error| {
        setup_error(format!("setup.toml is not valid: {error}"))
    })?;
    let value = toml_to_json(&toml::Value::Table(table)).map_err(setup_error)?;
    SetupManifest::from_value(&value).map_err(|error| setup_error(error.to_string()))
}

fn manifest_text(manifest: &SetupManifest) -> Outcome<String> {
    toml::to_string_pretty(manifest)
        .map_err(|error| setup_error(format!("setup.toml cannot be written: {error}")))
}

/// A short name for a sentence (`weather, notes`): plain words only, so that nothing private is
/// ever said through a name.
fn sentence_name(name: &str) -> Option<&str> {
    let plain = !name.is_empty()
        && name.chars().count() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        && !is_machine_text(name);
    plain.then_some(name)
}

fn is_machine_text(text: &str) -> bool {
    ipc::is_local_path_text(text) || ipc::is_screen_identity_text(text)
}

/// Whether `text` holds a path of a machine anywhere in it (not only at its start): a drive path
/// after a word or a `url(`, a share, a variable, a `file:` address.
fn holds_machine_path(text: &str) -> bool {
    if is_machine_text(text) || text.contains("\\\\") {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("file:") {
        return true;
    }
    let bytes = text.as_bytes();
    bytes.windows(3).enumerate().any(|(index, window)| {
        window[0].is_ascii_alphabetic()
            && window[1] == b':'
            && matches!(window[2], b'\\' | b'/')
            && (index == 0 || !bytes[index - 1].is_ascii_alphanumeric())
    }) || text.find('%').is_some_and(|start| {
        text[start + 1..]
            .find('%')
            .is_some_and(|length| length > 0 && !text[start + 1..start + 1 + length].contains(' '))
    })
}

/// Whether any string of `value` (keys included) is a path or a screen identity of a machine.
fn value_leaks(value: &Value) -> bool {
    match value {
        Value::String(text) => holds_machine_path(text) || is_machine_text(text),
        Value::Array(items) => items.iter().any(value_leaks),
        Value::Object(fields) => fields.iter().any(|(key, item)| {
            holds_machine_path(key) || is_machine_text(key) || value_leaks(item)
        }),
        _ => false,
    }
}

fn count_items(value: &Value) -> u32 {
    match value {
        Value::Array(items) => u32::try_from(items.len()).unwrap_or(u32::MAX).max(1),
        _ => 1,
    }
}

// ---------------------------------------------------------------------------------------------
// What was left out
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Tally(Vec<Dropped>);

impl Tally {
    fn add(&mut self, kind: DroppedKind, count: u32, name: Option<&str>) {
        if count == 0 {
            return;
        }
        let at = match self.0.iter().position(|dropped| dropped.kind == kind) {
            Some(at) => at,
            None => {
                self.0.push(Dropped {
                    kind,
                    count: 0,
                    names: Vec::new(),
                });
                self.0.len() - 1
            }
        };
        let dropped = &mut self.0[at];
        dropped.count = dropped.count.saturating_add(count);
        if let Some(name) = name.and_then(sentence_name)
            && dropped.names.len() < 5
            && !dropped.names.iter().any(|known| known == name)
        {
            dropped.names.push(name.to_owned());
        }
    }

    fn into_vec(self) -> Vec<Dropped> {
        self.0
    }
}

// ---------------------------------------------------------------------------------------------
// The archive
// ---------------------------------------------------------------------------------------------

/// The size an archive entry may have, by its name; `None` for a name that has no place.
fn entry_limit(name: &str) -> Option<usize> {
    match name {
        ipc::MANIFEST_FILE => Some(ipc::MAX_MANIFEST_BYTES),
        ipc::PREVIEW_FILE => Some(ipc::MAX_PREVIEW_BYTES),
        name if ipc::WALLPAPER_FILES.contains(&name) => Some(ipc::MAX_WALLPAPER_BYTES),
        name => {
            let stem = name
                .strip_suffix(THEME_SUFFIX)
                .or_else(|| name.strip_suffix(EFFECT_SUFFIX))?;
            ipc::is_valid_id(stem).then_some(MAX_PACKAGE_BYTES)
        }
    }
}

fn check_magic(name: &str, bytes: &[u8]) -> Outcome<()> {
    let expected = match name {
        ipc::PREVIEW_FILE | "wallpaper.png" => Some(ImageKind::Png),
        "wallpaper.jpg" => Some(ImageKind::Jpeg),
        "wallpaper.webp" => Some(ImageKind::Webp),
        _ => None,
    };
    match expected {
        Some(kind) if ImageKind::sniff(bytes) != Some(kind) => {
            refuse(format!("`{name}` is not the image its name says"))
        }
        _ => Ok(()),
    }
}

/// How many entries the end-of-directory record of a ZIP file declares.
fn declared_entries(bytes: &[u8]) -> Option<usize> {
    const SIGNATURE: [u8; 4] = *b"PK\x05\x06";
    let from = bytes.len().saturating_sub(22 + 65_535);
    let at = from
        + bytes[from..]
            .windows(4)
            .rposition(|window| window == SIGNATURE)?;
    let count = bytes.get(at + 10..at + 12)?;
    Some(usize::from(u16::from_le_bytes([count[0], count[1]])))
}

/// Reads an archive into its manifest text and its other files. The rules of `effects.rs
/// read_archive`, for a flat archive of several known files: nothing is written, nothing outside
/// the list is read.
pub(crate) fn read_archive(bytes: &[u8]) -> Outcome<(String, Files)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| setup_error(format!("this Setup is not a valid ZIP file: {error}")))?;
    if archive.is_empty() || archive.len() > MAX_ENTRIES {
        return refuse("this Setup holds no file or too many");
    }
    // The reader folds entries of one name into one: the directory's own count tells.
    if declared_entries(bytes).is_none_or(|declared| declared != archive.len()) {
        return refuse("this Setup lists a file more than once, or its directory is not sound");
    }
    let mut manifest = None;
    let mut files = Files::new();
    let mut seen = BTreeSet::new();
    let mut unpacked = 0usize;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| setup_error(format!("a file of this Setup is invalid: {error}")))?;
        if entry.encrypted() {
            return refuse("a Setup cannot hold encrypted files");
        }
        if entry.is_dir()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return refuse("a Setup cannot hold folders or links");
        }
        let path = entry
            .enclosed_name()
            .ok_or_else(|| setup_error("a Setup cannot hold a file with an unsafe path"))?;
        if path.components().count() != 1
            || !matches!(path.components().next(), Some(Component::Normal(_)))
        {
            return refuse("the files of a Setup must be at its root");
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| setup_error("the file names of a Setup must be UTF-8"))?
            .to_owned();
        let limit = entry_limit(&name)
            .ok_or_else(|| setup_error(format!("this Setup holds an unexpected file `{name}`")))?;
        if !seen.insert(name.clone()) {
            return refuse(format!("this Setup holds `{name}` more than once"));
        }
        if entry.size() > limit as u64 {
            return refuse(format!("`{name}` is larger than {limit} bytes"));
        }
        let mut body = Vec::with_capacity(entry.size() as usize);
        entry
            .by_ref()
            .take(limit as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|error| setup_error(format!("`{name}` cannot be read: {error}")))?;
        if body.len() > limit {
            return refuse(format!("`{name}` is larger than {limit} bytes"));
        }
        unpacked += body.len();
        if unpacked > MAX_UNPACKED_BYTES {
            return refuse("this Setup is too large once unpacked");
        }
        if name == ipc::MANIFEST_FILE {
            let text = String::from_utf8(body)
                .map_err(|_| setup_error("setup.toml must be valid UTF-8"))?;
            manifest = Some(text);
        } else {
            check_magic(&name, &body)?;
            files.insert(name, body);
        }
    }
    let manifest = manifest.ok_or_else(|| setup_error("this Setup has no setup.toml"))?;
    Ok((manifest, files))
}

/// The archive of a manifest and its files. Deterministic: same input, same bytes.
fn write_archive(manifest: &str, files: &[(String, Vec<u8>)]) -> Outcome<Vec<u8>> {
    let unwritable = |error: &dyn std::fmt::Display| {
        setup_error(format!("the Setup file cannot be written: {error}"))
    };
    let base = SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        ipc::MANIFEST_FILE,
        base.compression_method(CompressionMethod::Deflated),
    )
    .map_err(|error| unwritable(&error))?;
    zip.write_all(manifest.as_bytes())
        .map_err(|error| unwritable(&error))?;
    let mut sorted: Vec<_> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, body) in sorted {
        // Themes are text; images and nested archives are compressed already.
        let method = if name.ends_with(THEME_SUFFIX) {
            CompressionMethod::Deflated
        } else {
            CompressionMethod::Stored
        };
        zip.start_file(name, base.compression_method(method))
            .map_err(|error| unwritable(&error))?;
        zip.write_all(body).map_err(|error| unwritable(&error))?;
    }
    zip.finish()
        .map(Cursor::into_inner)
        .map_err(|error| unwritable(&error))
}

/// The bytes of an archive Settings sent. `filename` is shown in messages and checked, never used
/// as a path.
fn decode_archive(filename: &str, archive_base64: &str) -> Outcome<Vec<u8>> {
    let path = Path::new(filename);
    let plain = path.components().count() == 1
        && matches!(path.components().next(), Some(Component::Normal(_)));
    let extension = format!(".{}", ipc::EXTENSION);
    if !(plain && filename.len() <= 128 && filename.to_ascii_lowercase().ends_with(&extension)) {
        return Err(Failure::Params(format!(
            "`filename` must be a local {extension} file name"
        )));
    }
    if archive_base64.len() > ipc::MAX_ARCHIVE_BASE64_LEN {
        return refuse(format!(
            "this Setup is larger than {} bytes",
            ipc::MAX_ARCHIVE_BYTES
        ));
    }
    let bytes = BASE64_STANDARD
        .decode(archive_base64.as_bytes())
        .map_err(|_| Failure::Params("`archive_base64` is not valid base64".to_owned()))?;
    if bytes.len() > ipc::MAX_ARCHIVE_BYTES {
        return refuse(format!(
            "this Setup is larger than {} bytes",
            ipc::MAX_ARCHIVE_BYTES
        ));
    }
    Ok(bytes)
}

// ---------------------------------------------------------------------------------------------
// The library
// ---------------------------------------------------------------------------------------------

/// A Setup of the library.
struct Stored {
    manifest: SetupManifest,
    bundled: bool,
    has_preview: bool,
    /// The files of a bundled Setup's archive (its embedded Themes and Effects); none for a Setup
    /// of the user, whose packages were installed when it was imported.
    files: Files,
}

struct BundledSetup {
    manifest: SetupManifest,
    files: Files,
}

/// The Setups gloof ships (`assets/setups`). Provisional: the final choice is the owner's.
const BUNDLED_ARCHIVES: &[&[u8]] = &[
    include_bytes!("../assets/setups/daylight-studio.gloof-setup"),
    include_bytes!("../assets/setups/nord-compact.gloof-setup"),
];

fn bundled() -> &'static [BundledSetup] {
    static BUNDLED: OnceLock<Vec<BundledSetup>> = OnceLock::new();
    BUNDLED.get_or_init(|| {
        BUNDLED_ARCHIVES
            .iter()
            .filter_map(|bytes| {
                let loaded = read_archive(bytes).and_then(|(text, files)| {
                    parse_manifest(&text).map(|manifest| BundledSetup { manifest, files })
                });
                match loaded {
                    Ok(setup) => Some(setup),
                    Err(error) => {
                        eprintln!("[loof-core] a bundled Setup cannot be read: {error:?}");
                        None
                    }
                }
            })
            .collect()
    })
}

fn entry_of(manifest: &SetupManifest, bundled: bool, has_preview: bool) -> SetupEntry {
    SetupEntry {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        author: manifest.author.clone(),
        version: manifest.version.clone(),
        description: manifest.description.clone(),
        remix_of: manifest.remix_of.clone(),
        bundled,
        has_preview,
        has_desktop: manifest.desktop.is_some(),
        has_wallpaper: manifest.wallpaper.is_some(),
    }
}

/// The Setups of the user, in `<config dir>\setups\<id>\` (`setup.toml`, `preview.png`, an embedded
/// wallpaper), and the ones gloof ships.
pub(crate) struct SetupLibrary {
    root: PathBuf,
}

impl SetupLibrary {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn user_ids(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut ids: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| ipc::is_valid_id(name))
            .collect();
        ids.sort();
        ids
    }

    fn read_user(&self, id: &str) -> Result<Stored, String> {
        let directory = self.root.join(id);
        let path = directory.join(ipc::MANIFEST_FILE);
        let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
        if !metadata.is_file() || metadata.len() > ipc::MAX_MANIFEST_BYTES as u64 {
            return Err("setup.toml is not a plain file of a fair size".to_owned());
        }
        let text = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        let manifest = parse_manifest(&text).map_err(|failure| format!("{failure:?}"))?;
        if manifest.id != id {
            return Err(format!("its manifest says `{}`", manifest.id));
        }
        Ok(Stored {
            manifest,
            bundled: false,
            has_preview: directory.join(ipc::PREVIEW_FILE).is_file(),
            files: Files::new(),
        })
    }

    fn find(&self, id: &str) -> Option<Stored> {
        if !ipc::is_valid_id(id) {
            return None;
        }
        if let Some(found) = bundled().iter().find(|setup| setup.manifest.id == id) {
            return Some(Stored {
                manifest: found.manifest.clone(),
                bundled: true,
                has_preview: found.files.contains_key(ipc::PREVIEW_FILE),
                files: found.files.clone(),
            });
        }
        self.read_user(id).ok()
    }

    /// The library as the snapshot lists it: the Setups of the user by name, then the ones gloof
    /// ships. A folder that does not hold a readable Setup is left out and logged.
    pub(crate) fn entries(&self) -> Vec<SetupEntry> {
        let mut user = Vec::new();
        for id in self.user_ids() {
            match self.read_user(&id) {
                Ok(stored) => user.push(entry_of(&stored.manifest, false, stored.has_preview)),
                Err(error) => eprintln!("[loof-core] Setup `{id}` is not readable: {error}"),
            }
        }
        user.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        user.extend(bundled().iter().map(|setup| {
            entry_of(
                &setup.manifest,
                true,
                setup.files.contains_key(ipc::PREVIEW_FILE),
            )
        }));
        user
    }

    /// An id free in the library, derived from `base`: itself, then `-2`, `-3`…
    fn free_id(&self, base: &str) -> String {
        let taken = |id: &str| {
            bundled().iter().any(|setup| setup.manifest.id == id) || self.root.join(id).exists()
        };
        if !taken(base) {
            return base.to_owned();
        }
        (2..)
            .map(|suffix| {
                let tail = format!("-{suffix}");
                let head: String = base.chars().take(ipc::MAX_ID_LEN - tail.len()).collect();
                format!("{}{tail}", head.trim_end_matches('-'))
            })
            .find(|candidate| !taken(candidate))
            .expect("an unbounded suffix always finds a free id")
    }

    /// Writes a Setup: staged in a hidden folder, then renamed into place. With `replace`, the
    /// previous version moves to the snapshots first.
    fn store(
        &self,
        manifest: &SetupManifest,
        text: &str,
        preview: Option<&[u8]>,
        wallpaper: Option<(&str, &[u8])>,
        replace: bool,
    ) -> Result<(), String> {
        fs::create_dir_all(&self.root).map_err(|error| error.to_string())?;
        let destination = self.root.join(&manifest.id);
        if destination.exists() && !replace {
            return Err(format!("Setup `{}` is already in the library", manifest.id));
        }
        let stage = self.root.join(format!(
            ".{}.stage-{}-{}",
            manifest.id,
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&stage).map_err(|error| error.to_string())?;
        let written = (|| {
            fs::write(stage.join(ipc::MANIFEST_FILE), text)?;
            if let Some(preview) = preview {
                fs::write(stage.join(ipc::PREVIEW_FILE), preview)?;
            }
            if let Some((name, bytes)) = wallpaper {
                fs::write(stage.join(name), bytes)?;
            }
            Ok::<(), std::io::Error>(())
        })();
        if let Err(error) = written {
            let _ = fs::remove_dir_all(&stage);
            return Err(error.to_string());
        }
        let displaced = if destination.exists() {
            match self.move_to_snapshots(&destination, &format!("replaced-{}", manifest.id)) {
                Ok(path) => Some(path),
                Err(error) => {
                    let _ = fs::remove_dir_all(&stage);
                    return Err(error);
                }
            }
        } else {
            None
        };
        if let Err(error) = loof_winsys::fs::rename(&stage, &destination) {
            let _ = fs::remove_dir_all(&stage);
            if let Some(displaced) = displaced {
                let _ = loof_winsys::fs::rename(displaced, &destination);
            }
            return Err(error.to_string());
        }
        self.prune_snapshots();
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        let directory = self.root.join(id);
        fs::remove_dir_all(&directory).map_err(|error| error.to_string())
    }

    fn snapshot_dir(&self, label: &str) -> PathBuf {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        // Oldest first when sorted by name.
        self.root.join(SNAPSHOTS).join(format!(
            "{seconds:012}-{:04}-{label}",
            COUNTER.fetch_add(1, Ordering::Relaxed) % 10_000
        ))
    }

    fn move_to_snapshots(&self, from: &Path, label: &str) -> Result<PathBuf, String> {
        let to = self.snapshot_dir(label);
        fs::create_dir_all(self.root.join(SNAPSHOTS)).map_err(|error| error.to_string())?;
        loof_winsys::fs::rename(from, &to).map_err(|error| error.to_string())?;
        Ok(to)
    }

    fn snapshots(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.root.join(SNAPSHOTS)) else {
            return Vec::new();
        };
        let mut found: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        found.sort();
        found
    }

    fn prune_snapshots(&self) {
        let found = self.snapshots();
        for old in found.iter().take(found.len().saturating_sub(MAX_SNAPSHOTS)) {
            let _ = fs::remove_dir_all(old);
        }
    }

    /// The safety net before a `Keep` (`Save` in Settings): copies the files that say
    /// what the desktop is (the configuration, the Theme composition, the Effect assignments) into
    /// a new snapshot, unless the newest snapshot already holds exactly these bytes. Bounded to
    /// the last ten. `sources` are `(name in the snapshot, file)`; a missing file is skipped.
    /// Returns whether a snapshot was taken.
    pub(crate) fn snapshot_state(&self, sources: &[(&str, PathBuf)]) -> Result<bool, String> {
        let mut state = Vec::new();
        for (name, path) in sources {
            if let Ok(bytes) = fs::read(path) {
                state.push((*name, bytes));
            }
        }
        if state.is_empty() {
            return Ok(false);
        }
        let newest = self
            .snapshots()
            .into_iter()
            .rev()
            .find(|path| path.to_string_lossy().ends_with("-state"));
        if let Some(newest) = newest {
            let same = state
                .iter()
                .all(|(name, bytes)| fs::read(newest.join(name)).is_ok_and(|held| &held == bytes))
                && fs::read_dir(&newest).map_or(0, Iterator::count) == state.len();
            if same {
                return Ok(false);
            }
        }
        let directory = self.snapshot_dir("state");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        for (name, bytes) in &state {
            if let Err(error) = fs::write(directory.join(name), bytes) {
                let _ = fs::remove_dir_all(&directory);
                return Err(error.to_string());
            }
        }
        self.prune_snapshots();
        Ok(true)
    }
}

// ---------------------------------------------------------------------------------------------
// Sanitizing a layout
// ---------------------------------------------------------------------------------------------

struct Rules<'a> {
    registry: &'a Value,
    builtin: BTreeSet<String>,
}

impl<'a> Rules<'a> {
    fn new(registry: &'a Value) -> Self {
        Self {
            registry,
            builtin: registry_config::built_in_module_ids(registry),
        }
    }

    /// Whether the registry says a module option holds pinned items.
    fn is_pin_option(&self, kind: &str, key: &str) -> bool {
        key == PIN_OPTION
            || registry_config::option_lookup(self.registry, kind, key)
                .is_some_and(|lookup| lookup.kind == "pinned_list")
    }

    /// Whether a module option may stay. A value that names a path or a screen of the machine, or
    /// pinned items, leaves with its option.
    fn keep_option(&self, kind: &str, key: &str, value: &Value, tally: &mut Tally) -> bool {
        if self.is_pin_option(kind, key) {
            tally.add(DroppedKind::PinnedItems, count_items(value), None);
            return false;
        }
        if value_leaks(value) || holds_machine_path(key) || is_machine_text(key) {
            tally.add(DroppedKind::LocalPaths, 1, Some(key));
            return false;
        }
        true
    }

    fn options(&self, kind: &str, options: &mut Map<String, Value>, tally: &mut Tally) {
        options.retain(|key, value| key == "type" || self.keep_option(kind, key, value, tally));
    }

    /// Keeps the Modules of a zone that are built into gloof; the others are code, a Setup never
    /// carries them.
    fn zone(&self, items: &mut Vec<Value>, tally: &mut Tally) {
        items.retain_mut(|item| {
            let kind = match item {
                Value::String(kind) => kind.clone(),
                Value::Object(fields) => fields
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                _ => String::new(),
            };
            if !self.builtin.contains(&kind) {
                tally.add(DroppedKind::ThirdPartyModules, 1, Some(&kind));
                return false;
            }
            if let Value::Object(fields) = item {
                self.options(&kind, fields, tally);
            }
            true
        });
    }

    /// The layout of a Setup, cleaned: no pinned items, no path or screen of a machine, no Module
    /// that is not built in, none of the keys of a Surface that belong to the machine.
    fn desktop(&self, desktop: &mut Desktop, tally: &mut Tally) {
        for surface in &mut desktop.surfaces {
            for key in SURFACE_KEYS_LEFT_OUT {
                if let Some(value) = surface.remove(key)
                    && key == "pinned"
                {
                    tally.add(DroppedKind::PinnedItems, count_items(&value), None);
                }
            }
            surface.retain(|key, value| {
                if ZONES.contains(&key.as_str()) || key == "screen" {
                    return true;
                }
                if value_leaks(value) || holds_machine_path(key) {
                    tally.add(DroppedKind::LocalPaths, 1, Some(key));
                    return false;
                }
                true
            });
            for zone in ZONES {
                if let Some(Value::Array(items)) = surface.get_mut(zone) {
                    self.zone(items, tally);
                }
            }
        }
        if let Some(Value::Object(modules)) = desktop.defaults.get_mut("modules") {
            modules.retain(|kind, options| {
                if !self.builtin.contains(kind) {
                    tally.add(DroppedKind::ThirdPartyModules, 1, Some(kind));
                    return false;
                }
                if let Value::Object(options) = options {
                    self.options(kind, options, tally);
                }
                true
            });
        }
        for kind in ["bar", "dock"] {
            if let Some(Value::Object(defaults)) = desktop.defaults.get_mut(kind) {
                defaults.retain(|key, value| {
                    if value_leaks(value) || holds_machine_path(key) {
                        tally.add(DroppedKind::LocalPaths, 1, Some(key));
                        return false;
                    }
                    true
                });
            }
        }
    }
}

/// The key a Surface is known by in a layout: its name as the configuration normalizes it.
fn surface_key(surface: &Map<String, Value>) -> Result<String, String> {
    let name = surface
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "every Surface of the layout needs a name".to_owned())?;
    SurfaceId::new_public(name)
        .map(|id| id.as_str().to_owned())
        .map_err(|error| format!("Surface name `{name}` is not valid: {error}"))
}

/// Brings the layout from the schema `version` it is written in to the current one: through the
/// configuration's own reader (a value it rejects is set aside alone) and migrator, so
/// that a Setup made years ago still opens. The `screen` of each Surface travels aside.
fn migrate_desktop(desktop: &mut Desktop, version: u32, tally: &mut Tally) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let mut screens = BTreeMap::new();
    for surface in &mut desktop.surfaces {
        let key = surface_key(surface)?;
        if !seen.insert(key.clone()) {
            return Err(format!("two Surfaces of the layout are named `{key}`"));
        }
        if let Some(screen) = surface.remove("screen") {
            screens.insert(key, screen);
        }
    }
    let mut root = Map::new();
    root.insert("version".to_owned(), Value::from(version));
    if !desktop.defaults.is_empty() {
        root.insert(
            "defaults".to_owned(),
            Value::Object(desktop.defaults.clone()),
        );
    }
    root.insert(
        "surface".to_owned(),
        Value::Array(
            desktop
                .surfaces
                .iter()
                .cloned()
                .map(Value::Object)
                .collect(),
        ),
    );
    let document = toml::Value::try_from(Value::Object(root))
        .map_err(|error| format!("the layout cannot be read: {error}"))?;
    let text = toml::to_string(&document).map_err(|error| error.to_string())?;
    let (mut cfg, set_aside) = config::read_tolerant(&text)?;
    if !cfg.migrate_to_current_in_memory() {
        return Err("the layout is written in a newer schema than this gloof reads".to_owned());
    }
    cfg.effective_surfaces()
        .map_err(|error| format!("the layout holds a Surface that is not valid: {error}"))?;
    for entry in &set_aside {
        let path = entry.split(':').next().unwrap_or_default();
        tally.add(DroppedKind::InvalidValues, 1, Some(path));
    }
    desktop.surfaces = cfg
        .surfaces
        .iter()
        .map(|surface| surface_json(surface, screens.get(&name_key(&surface.name))))
        .collect::<Result<_, _>>()?;
    desktop.defaults = match serde_json::to_value(&cfg.defaults).map_err(|e| e.to_string())? {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    Ok(())
}

fn name_key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

/// A Surface as a layout writes it: the configuration's own fields, `screen` in place of `monitor`.
fn surface_json(
    surface: &SurfaceConfig,
    screen: Option<&Value>,
) -> Result<Map<String, Value>, String> {
    let Value::Object(mut fields) = serde_json::to_value(surface).map_err(|e| e.to_string())?
    else {
        return Err("a Surface is not a table".to_owned());
    };
    fields.remove("monitor");
    if let Some(screen) = screen {
        fields.insert("screen".to_owned(), screen.clone());
    }
    Ok(fields)
}

// ---------------------------------------------------------------------------------------------
// Analysis
// ---------------------------------------------------------------------------------------------

/// `1`, `1.2`, `1.2.3` as the three numbers.
fn version_numbers(version: &str) -> [u64; 3] {
    let mut numbers = [0u64; 3];
    for (slot, part) in numbers.iter_mut().zip(
        version
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .split('.'),
    ) {
        *slot = part.parse().unwrap_or(0);
    }
    numbers
}

/// A development build (`0.1.0-dev`) stands for no released version: it is never told to update.
fn is_development(version: &str) -> bool {
    version.ends_with("-dev")
}

fn version_at_least(current: &str, required: &str) -> bool {
    version_numbers(current) >= version_numbers(required)
}

/// What the libraries hold, by id, for the status of the packages a Setup names.
struct Installed<'a> {
    themes: Option<&'a ThemeLibrary>,
    /// Effect id → (version, shipped with gloof).
    effects: BTreeMap<String, (String, bool)>,
}

impl<'a> Installed<'a> {
    fn of(env: &Env<'a>) -> Self {
        let effects = env
            .effects
            .and_then(|runtime| runtime.snapshot_in(&runtime.running_surfaces()).ok())
            .map(|snapshot| {
                snapshot
                    .effects
                    .into_iter()
                    .map(|entry| (entry.manifest.id, (entry.manifest.version, entry.protected)))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            themes: env.themes,
            effects,
        }
    }

    /// (version, shipped with gloof)
    fn theme(&self, id: &str) -> Option<(String, bool)> {
        let themes = self.themes?;
        let profile = themes.profile(id)?;
        Some((
            profile.version.clone(),
            themes.bundled_original(id).is_some(),
        ))
    }
}

fn status_of(
    kind: PackageKind,
    id: &str,
    version: Option<&String>,
    installed: Option<(String, bool)>,
    embedded: bool,
    in_archive: bool,
) -> PackageStatus {
    let (source, installed_version) = match installed {
        Some((found, shipped)) => (
            if shipped {
                PackageSource::Bundled
            } else {
                PackageSource::Installed
            },
            version.filter(|named| **named != found).map(|_| found),
        ),
        None if embedded && in_archive => (PackageSource::Embedded, None),
        None => (PackageSource::Missing, None),
    };
    PackageStatus {
        kind,
        id: id.to_owned(),
        version: version.cloned(),
        source,
        installed_version,
    }
}

/// The assignment an Effect of a manifest stands for, as the Effect library reads it.
fn assignment_json(effect: &SetupEffect) -> Value {
    json!({
        "effect": effect.id,
        "enabled": effect.enabled,
        "scope": effect.scope,
        "parameters": effect.params,
        "overrides": effect.overrides,
    })
}

/// Everything an import or an inspection derives from one Setup.
struct Prepared {
    analysis: SetupAnalysis,
    /// The embedded Themes that are not installed yet.
    themes: Vec<ThemeProfile>,
    /// The embedded Effects that are not installed yet.
    effects: Vec<EffectArchiveImport>,
    wallpaper: Option<(String, Vec<u8>)>,
    preview: Option<Vec<u8>>,
}

/// Looks at a Setup: checks its files against its manifest, brings its layout to the current
/// schema, finds its packages, matches its screens. `files` is `None` for a Setup of the library
/// (its packages were installed with it). Writes nothing.
fn prepare(env: &Env, mut manifest: SetupManifest, files: Option<&Files>) -> Outcome<Prepared> {
    if let Some(files) = files {
        let expected: BTreeSet<String> = manifest.expected_files().into_iter().collect();
        for name in files.keys() {
            if !expected.contains(name) && name != ipc::PREVIEW_FILE {
                return refuse(format!("this Setup holds an unexpected file `{name}`"));
            }
        }
        for name in &expected {
            if !files.contains_key(name) {
                return refuse(format!(
                    "this Setup lacks `{name}`, which its manifest names"
                ));
            }
        }
    }
    let in_archive = |name: &str| files.is_some_and(|files| files.contains_key(name));

    let mut tally = Tally::default();
    let mut warnings = Vec::new();
    let rules = Rules::new(env.registry);

    // Compatibility, then the layout.
    let config_version = manifest.requires.config;
    let gloof_ok = manifest.requires.gloof.as_deref().is_none_or(|required| {
        is_development(env.app_version) || version_at_least(env.app_version, required)
    });
    let compatibility = Compatibility {
        config_version,
        current_config_version: CURRENT_CONFIG_VERSION,
        requires_gloof: manifest.requires.gloof.clone(),
        gloof_ok,
    };
    if let (Some(desktop), Some(version)) = (manifest.desktop.as_mut(), config_version)
        && version <= CURRENT_CONFIG_VERSION
    {
        rules.desktop(desktop, &mut tally);
        migrate_desktop(desktop, version, &mut tally).map_err(setup_error)?;
        manifest.requires.config = Some(CURRENT_CONFIG_VERSION);
        manifest
            .validate()
            .map_err(|error| setup_error(error.to_string()))?;
    }
    check_looks(&manifest)?;
    if !compatibility.importable() {
        if !compatibility.gloof_ok {
            warnings.push("It needs a newer gloof: update gloof to use it.".to_owned());
        }
        if config_version.is_some_and(|version| version > CURRENT_CONFIG_VERSION) {
            warnings.push(
                "Its layout is written for a newer gloof: update gloof to use it.".to_owned(),
            );
        }
    }

    // Packages.
    let installed = Installed::of(env);
    let mut packages = Vec::new();
    let mut themes = Vec::new();
    let mut effects = Vec::new();
    let theme_refs = manifest
        .theme
        .base
        .iter()
        .map(|theme| (PackageKind::Theme, theme))
        .chain(
            manifest
                .theme
                .layers
                .iter()
                .map(|theme| (PackageKind::Layer, theme)),
        );
    for (kind, theme) in theme_refs {
        let status = status_of(
            kind,
            &theme.id,
            theme.version.as_ref(),
            installed.theme(&theme.id),
            theme.embedded,
            in_archive(&ipc::theme_file(&theme.id)),
        );
        match status.source {
            PackageSource::Embedded => {
                let file = ipc::theme_file(&theme.id);
                let body = files.and_then(|files| files.get(&file)).expect("checked");
                themes.push(read_embedded_theme(&theme.id, kind, body)?);
            }
            PackageSource::Missing if kind == PackageKind::Theme => {
                warnings.push(match theme.fallback {
                    ThemeFallback::Keep => format!(
                        "Theme `{}` is not installed: your current Theme stays.",
                        theme.id
                    ),
                    ThemeFallback::Bundled => format!(
                        "Theme `{}` is not installed: the Theme gloof ships is used instead.",
                        theme.id
                    ),
                })
            }
            PackageSource::Missing => warnings.push(format!(
                "Layer `{}` is not installed: it is left out.",
                theme.id
            )),
            _ => {}
        }
        packages.push(status);
    }
    let mut kept_effects = Vec::new();
    for mut effect in std::mem::take(&mut manifest.effects) {
        // A Setup written for Popup motion 1.0.0 names an entrance the Effect no longer has: it
        // reads as the components that replaced it.
        crate::effects::upgrade_setup_surface_motion(&mut effect);
        // An assignment the Effect library would not read is set aside alone.
        if serde_json::from_value::<EffectAssignment>(assignment_json(&effect)).is_err() {
            tally.add(DroppedKind::InvalidValues, 1, Some(&effect.id));
            continue;
        }
        let status = status_of(
            PackageKind::Effect,
            &effect.id,
            effect.version.as_ref(),
            installed.effects.get(&effect.id).cloned(),
            effect.embedded,
            in_archive(&ipc::effect_file(&effect.id)),
        );
        match status.source {
            PackageSource::Embedded => {
                let file = ipc::effect_file(&effect.id);
                let body = files.and_then(|files| files.get(&file)).expect("checked");
                effects.push(read_embedded_effect(env, &effect.id, body)?);
            }
            PackageSource::Missing => tally.add(DroppedKind::MissingEffects, 1, Some(&effect.id)),
            _ => {}
        }
        packages.push(status);
        kept_effects.push(effect);
    }
    manifest.effects = kept_effects;

    // Screens.
    let surface_names = |screen: &str, primary: bool| -> Vec<String> {
        manifest.desktop.as_ref().map_or_else(Vec::new, |desktop| {
            desktop
                .surfaces
                .iter()
                .filter(
                    |surface| match surface.get("screen").and_then(Value::as_str) {
                        Some(named) => named == screen,
                        None => primary,
                    },
                )
                .filter_map(|surface| surface.get("name").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
    };
    let mut screens = Vec::new();
    for screen in &manifest.screens {
        let monitor = match (screen.role, screen.index) {
            (ScreenRole::Primary, _) => Some("primary".to_owned()),
            (ScreenRole::Ordinal, Some(index)) => env.screens.target_of_rank(usize::from(index)),
            (ScreenRole::Ordinal, None) => None,
        };
        let surfaces = surface_names(&screen.id, screen.role == ScreenRole::Primary);
        if monitor.is_none() && !surfaces.is_empty() {
            warnings.push(format!(
                "This machine has no counterpart for screen `{}`: its {} Surface{} will sit on the primary screen.",
                screen.id,
                surfaces.len(),
                if surfaces.len() == 1 { "" } else { "s" }
            ));
        }
        screens.push(ScreenMatch {
            screen: screen.id.clone(),
            role: screen.role,
            index: screen.index,
            monitor,
            surfaces,
        });
    }

    // The wallpaper and the preview.
    let wallpaper = manifest
        .wallpaper
        .as_ref()
        .and_then(|wallpaper| wallpaper.embedded_file.clone())
        .and_then(|name| {
            files
                .and_then(|files| files.get(&name))
                .map(|bytes| (name, bytes.clone()))
        });
    let embedded_wallpaper = wallpaper.as_ref().map(|(file, bytes)| EmbeddedWallpaper {
        file: file.clone(),
        bytes: bytes.len() as u64,
    });
    let preview = files.and_then(|files| files.get(ipc::PREVIEW_FILE).cloned());

    // The same Setup already in the library.
    let installed_setup = files
        .and_then(|_| env.library.find(&manifest.id))
        .map(|stored| InstalledSetup {
            version: stored.manifest.version.clone(),
            identical: stored.manifest == manifest,
        });

    let analysis = SetupAnalysis {
        manifest,
        packages,
        dropped: tally.into_vec(),
        compatibility,
        screens,
        embedded_wallpaper,
        has_preview: preview.is_some(),
        installed: installed_setup,
        warnings,
    };
    Ok(Prepared {
        analysis,
        themes,
        effects,
        wallpaper,
        preview,
    })
}

/// The styles of the instances an older Setup carries (`looks`, format 2), against the registry: any
/// key of the Theme, like a layer (the manifest checks the prefix of its own type).
fn check_looks(manifest: &SetupManifest) -> Outcome<()> {
    for (name, values) in instance_drafts(manifest) {
        layer_writes::check_values(&values).map_err(|reason| {
            setup_error(format!(
                "the style of `{name}` in this Setup is not valid: {reason}"
            ))
        })?;
    }
    Ok(())
}

/// The styles of an older Setup (format 2) by the name of the instance they belong to: what Try on
/// writes with the layout, where each becomes a layer that targets the instance alone
/// (`settings.save`, `layers`). The identifiers of the archive are left behind on purpose: the
/// client
/// gives each layer an identifier of its own, so the Setup installed twice, or beside the desktop it
/// came from, never shares a layer. A Setup written since carries such a layer as a layer of its
/// Theme, with its targets, and has no `looks`.
pub(crate) fn instance_drafts(
    manifest: &SetupManifest,
) -> BTreeMap<String, BTreeMap<String, String>> {
    let Some(desktop) = &manifest.desktop else {
        return BTreeMap::new();
    };
    desktop
        .surfaces
        .iter()
        .filter_map(|surface| {
            let name = surface.get("name")?.as_str()?.to_owned();
            let look = surface.get("look")?.as_str()?;
            let values = manifest
                .looks
                .iter()
                .find(|candidate| candidate.id == look)?;
            Some((name, values.values.clone()))
        })
        .collect()
}

/// An embedded Theme, read the way an imported one is: through the Theme library's own decoder and
/// the registry's check, and for the id and kind the manifest promised.
fn read_embedded_theme(id: &str, kind: PackageKind, body: &[u8]) -> Outcome<ThemeProfile> {
    let named = |reason: String| {
        setup_error(format!(
            "the Theme `{id}` of this Setup is not valid: {reason}"
        ))
    };
    let text = std::str::from_utf8(body).map_err(|_| named("it is not UTF-8".to_owned()))?;
    let profile = ThemeLibrary::decode_import(text).map_err(named)?;
    if profile.id != id {
        return Err(named(format!("its file says `{}`", profile.id)));
    }
    let wanted = if kind == PackageKind::Layer {
        ThemeProfileKind::Layer
    } else {
        ThemeProfileKind::Base
    };
    if profile.kind != wanted {
        return Err(named("it is not the kind the Setup names".to_owned()));
    }
    crate::settings::validate_theme_ids_against_registry(&profile.values).map_err(named)?;
    if profile
        .values
        .values()
        .any(|value| holds_machine_path(value))
    {
        return Err(named("it holds a path of a machine".to_owned()));
    }
    Ok(profile)
}

fn read_embedded_effect(env: &Env, id: &str, body: &[u8]) -> Outcome<EffectArchiveImport> {
    let named = |reason: String| {
        setup_error(format!(
            "the Effect `{id}` of this Setup is not valid: {reason}"
        ))
    };
    let runtime = env
        .effects
        .ok_or_else(|| setup_error("the Effect library is unavailable"))?;
    let import = EffectArchiveImport {
        filename: ipc::effect_file(id),
        archive_base64: BASE64_STANDARD.encode(body),
    };
    let (manifest, _) = runtime
        .inspect_archive(&import)
        .map_err(|error| named(error.to_string()))?;
    if manifest.id != id {
        return Err(named(format!("its file says `{}`", manifest.id)));
    }
    Ok(import)
}

// ---------------------------------------------------------------------------------------------
// inspect
// ---------------------------------------------------------------------------------------------

pub(crate) fn inspect(env: &Env, params: InspectParams) -> Outcome<InspectResult> {
    let prepared = match params {
        InspectParams::Archive {
            filename,
            archive_base64,
        } => {
            let bytes = decode_archive(&filename, &archive_base64)?;
            let (text, files) = read_archive(&bytes)?;
            prepare(env, parse_manifest(&text)?, Some(&files))?
        }
        InspectParams::Library { id } => {
            let stored = env
                .library
                .find(&id)
                .ok_or_else(|| setup_error(format!("there is no Setup `{id}` in the library")))?;
            let files = stored.bundled.then_some(&stored.files);
            let mut prepared = prepare(env, stored.manifest.clone(), files)?;
            prepared.analysis.has_preview = stored.has_preview;
            prepared.analysis.installed = None;
            prepared
        }
    };
    Ok(InspectResult {
        status: ipc::status::VALID.to_owned(),
        analysis: prepared.analysis,
    })
}

// ---------------------------------------------------------------------------------------------
// import
// ---------------------------------------------------------------------------------------------

/// What an import will do, decided without writing anything.
pub(crate) struct ImportPlan {
    prepared: Prepared,
    manifest_text: String,
    /// Whether the Setup goes into the library (it does not when the very same one is there).
    store: bool,
    replace: bool,
}

pub(crate) fn plan_import(env: &Env, params: ImportParams) -> Outcome<ImportPlan> {
    let bytes = decode_archive(&params.filename, &params.archive_base64)?;
    let (text, files) = read_archive(&bytes)?;
    let mut prepared = prepare(env, parse_manifest(&text)?, Some(&files))?;
    if !prepared.analysis.compatibility.importable() {
        return refuse(
            prepared
                .analysis
                .warnings
                .first()
                .cloned()
                .unwrap_or_else(|| "this gloof cannot open this Setup".to_owned()),
        );
    }
    let mut store = true;
    let mut replace = false;
    if let Some(stored) = env.library.find(&prepared.analysis.manifest.id) {
        let name = &prepared.analysis.manifest.name;
        let identical = prepared
            .analysis
            .installed
            .as_ref()
            .is_some_and(|installed| installed.identical);
        if identical && !stored.bundled && params.conflict != Conflict::Copy {
            store = false;
        } else {
            match params.conflict {
                Conflict::Ask => {
                    return refuse(format!(
                        "`{name}` is already in your library: update it or keep both"
                    ));
                }
                Conflict::Update if stored.bundled => {
                    return refuse(format!("`{name}` ships with gloof and cannot be replaced"));
                }
                Conflict::Update => replace = true,
                Conflict::Copy => {
                    let id = env.library.free_id(&prepared.analysis.manifest.id);
                    prepared.analysis.manifest.id = id;
                }
            }
        }
    }
    let manifest_text = manifest_text(&prepared.analysis.manifest)?;
    Ok(ImportPlan {
        prepared,
        manifest_text,
        store,
        replace,
    })
}

/// Writes what [`plan_import`] decided: the embedded Themes and Effects first, then the Setup. All
/// or nothing: a failure removes what this call wrote. The Themes are published in the library
/// last, when nothing can fail any more.
pub(crate) fn apply_import(
    library: &SetupLibrary,
    themes: Option<&mut ThemeLibrary>,
    effects: Option<&EffectRuntime>,
    plan: ImportPlan,
) -> Outcome<ImportResult> {
    let ImportPlan {
        prepared,
        manifest_text,
        store,
        replace,
    } = plan;
    let manifest = &prepared.analysis.manifest;
    let item = format!("setup:{}", manifest.id);
    let mut installed = Vec::new();

    // 1. The Themes, prepared then written.
    let mut staged = Vec::new();
    if !prepared.themes.is_empty() {
        let library_of_themes = themes
            .as_deref()
            .ok_or_else(|| setup_error("the Theme library is unavailable"))?;
        for profile in &prepared.themes {
            let mut profile = profile.clone();
            profile.provenance = Some(ThemeProvenance {
                source: "import".to_owned(),
                item: Some(item.clone()),
            });
            let values = profile.values.clone();
            let theme = library_of_themes
                .prepare_import(profile, values)
                .map_err(setup_error)?;
            staged.push(theme);
        }
    }
    let mut written: Vec<&_> = Vec::new();
    if let Some(library_of_themes) = themes.as_deref() {
        for theme in &staged {
            if let Err(error) = library_of_themes.write_profile(theme) {
                for undone in &written {
                    let _ = library_of_themes.rollback_profile(undone);
                }
                return refuse(error);
            }
            written.push(theme);
        }
    }
    let undo_themes = |themes: Option<&ThemeLibrary>| {
        if let Some(themes) = themes {
            for theme in &staged {
                let _ = themes.rollback_profile(theme);
            }
        }
    };

    // 2. The Setup.
    let preview = prepared.preview.as_deref();
    let wallpaper = prepared
        .wallpaper
        .as_ref()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()));
    if store
        && let Err(error) = library.store(manifest, &manifest_text, preview, wallpaper, replace)
    {
        undo_themes(themes.as_deref());
        return refuse(format!("the Setup cannot be kept: {error}"));
    }

    // 3. The Effects.
    if !prepared.effects.is_empty() {
        let outcome = effects
            .ok_or_else(|| setup_error("the Effect library is unavailable"))
            .and_then(|runtime| {
                runtime
                    .install_embedded(&prepared.effects, &item)
                    .map_err(|error| setup_error(error.to_string()))
            });
        if let Err(error) = outcome {
            if store && !replace {
                let _ = library.delete(&manifest.id);
            }
            undo_themes(themes.as_deref());
            return Err(error);
        }
    }

    // 4. Nothing can fail now.
    for theme in &staged {
        installed.push(PackageStatus {
            kind: if theme.id()
                == manifest
                    .theme
                    .base
                    .as_ref()
                    .map_or("", |base| base.id.as_str())
            {
                PackageKind::Theme
            } else {
                PackageKind::Layer
            },
            id: theme.id().to_owned(),
            version: None,
            source: PackageSource::Embedded,
            installed_version: None,
        });
    }
    if let Some(themes) = themes {
        for theme in staged {
            themes.publish_profile(theme);
        }
    }
    for import in &prepared.effects {
        installed.push(PackageStatus {
            kind: PackageKind::Effect,
            id: import.filename.trim_end_matches(EFFECT_SUFFIX).to_owned(),
            version: None,
            source: PackageSource::Embedded,
            installed_version: None,
        });
    }
    Ok(ImportResult {
        status: ipc::status::IMPORTED.to_owned(),
        setup_id: manifest.id.clone(),
        installed,
        dropped: prepared.analysis.dropped.clone(),
        setups: library.entries(),
        appearance: None,
        effects: None,
    })
}

// ---------------------------------------------------------------------------------------------
// delete
// ---------------------------------------------------------------------------------------------

pub(crate) fn delete(library: &SetupLibrary, params: DeleteParams) -> Outcome<DeleteResult> {
    let id = params.id;
    if !ipc::is_valid_id(&id) {
        return Err(Failure::Params("`id` must be a Setup id".to_owned()));
    }
    match library.find(&id) {
        None => return refuse(format!("there is no Setup `{id}` in the library")),
        Some(stored) if stored.bundled => {
            return refuse(format!(
                "`{}` ships with gloof and cannot be deleted",
                stored.manifest.name
            ));
        }
        Some(_) => {}
    }
    library
        .delete(&id)
        .map_err(|error| setup_error(format!("the Setup cannot be deleted: {error}")))?;
    Ok(DeleteResult {
        status: ipc::status::DELETED.to_owned(),
        setup_id: id,
        setups: library.entries(),
    })
}

// ---------------------------------------------------------------------------------------------
// export
// ---------------------------------------------------------------------------------------------

/// A slug of `name` that is a Setup id.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.trim().to_ascii_lowercase().chars() {
        let mapped = if character.is_ascii_alphanumeric() {
            character
        } else {
            '-'
        };
        if mapped == '-' && slug.ends_with('-') {
            continue;
        }
        slug.push(mapped);
    }
    let slug = slug.trim_matches('-');
    let mut slug = if slug.is_empty() {
        "setup".to_owned()
    } else if slug.starts_with(|first: char| first.is_ascii_lowercase()) {
        slug.to_owned()
    } else {
        format!("setup-{slug}")
    };
    slug.truncate(56);
    slug.trim_end_matches('-').to_owned()
}

/// What a capture of the saved desktop produced.
struct Captured {
    theme: SetupTheme,
    theme_files: Vec<(String, Vec<u8>)>,
    effects: Vec<SetupEffect>,
    effect_files: Vec<(String, Vec<u8>)>,
    desktop: Option<Desktop>,
    screens: Vec<Screen>,
    tally: Tally,
    warnings: Vec<String>,
}

fn capture(env: &Env, include_desktop: bool) -> Outcome<Captured> {
    let mut captured = Captured {
        theme: SetupTheme::default(),
        theme_files: Vec::new(),
        effects: Vec::new(),
        effect_files: Vec::new(),
        desktop: None,
        screens: Vec::new(),
        tally: Tally::default(),
        warnings: Vec::new(),
    };
    if let Some(themes) = env.themes {
        capture_themes(themes, &mut captured)?;
    }
    if let Some(effects) = env.effects {
        capture_effects(effects, &mut captured)?;
    }
    if include_desktop {
        capture_desktop(env, &mut captured)?;
    }
    Ok(captured)
}

fn capture_themes(themes: &ThemeLibrary, captured: &mut Captured) -> Outcome<()> {
    // Where a layer applies travels with it; the base Theme has no entry.
    let targets_of = |id: &str| themes.layer_targets().get(id).cloned().unwrap_or_default();
    let mut reference = |id: &str, base: bool| -> Outcome<ThemeRef> {
        let profile = themes
            .profile(id)
            .ok_or_else(|| setup_error(format!("the active Theme `{id}` is not in the library")))?;
        if let Some(original) = themes.bundled_original(id) {
            if original.values != profile.values {
                captured.warnings.push(format!(
                    "Theme `{}` was changed on this PC: the Setup refers to the one gloof ships.",
                    profile.name
                ));
            }
            return Ok(ThemeRef {
                id: id.to_owned(),
                version: Some(profile.version.clone()),
                embedded: false,
                fallback: if base {
                    ThemeFallback::Bundled
                } else {
                    ThemeFallback::Keep
                },
                targets: targets_of(id),
            });
        }
        // The author's own Theme travels in the archive, without a value that names a path.
        let values: BTreeMap<String, String> = profile
            .values
            .iter()
            .filter(|(_, value)| {
                let leaks = holds_machine_path(value);
                if leaks {
                    captured.tally.add(DroppedKind::LocalPaths, 1, None);
                }
                !leaks
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let (_, text) = themes.export_profile(id, values).map_err(setup_error)?;
        let mut shipped = ThemeLibrary::decode_import(&text).map_err(setup_error)?;
        shipped.provenance = None;
        let body = toml::to_string_pretty(&shipped)
            .map_err(|error| setup_error(format!("Theme `{id}` cannot be written: {error}")))?;
        captured
            .theme_files
            .push((ipc::theme_file(id), body.into_bytes()));
        Ok(ThemeRef {
            id: id.to_owned(),
            version: Some(profile.version.clone()),
            embedded: true,
            fallback: ThemeFallback::Keep,
            targets: targets_of(id),
        })
    };
    let base = reference(themes.active_id(), true)?;
    let mut layers = Vec::new();
    for id in themes.active_layer_ids() {
        layers.push(reference(id, false)?);
    }
    captured.theme = SetupTheme {
        base: Some(base),
        layers,
    };
    Ok(())
}

fn capture_effects(effects: &EffectRuntime, captured: &mut Captured) -> Outcome<()> {
    let snapshot = effects
        .snapshot_in(&effects.running_surfaces())
        .map_err(|error| setup_error(error.to_string()))?;
    for assignment in &snapshot.assignments {
        let Some(entry) = snapshot
            .effects
            .iter()
            .find(|entry| entry.manifest.id == assignment.effect)
        else {
            captured
                .tally
                .add(DroppedKind::MissingEffects, 1, Some(&assignment.effect));
            continue;
        };
        let embedded = !entry.protected;
        // A bundled Effect the Theme carries travels in the Theme and the layers of the Setup: no
        // entry of its own.
        if !embedded && crate::effects::theme_node(&assignment.effect).is_some() {
            continue;
        }
        if embedded {
            let text = toml::to_string(&entry.manifest).unwrap_or_default();
            if holds_machine_path(&text) {
                captured
                    .tally
                    .add(DroppedKind::LocalPaths, 1, Some(&assignment.effect));
                continue;
            }
            let (_, bytes) = effects
                .export_archive(&assignment.effect)
                .map_err(|error| setup_error(error.to_string()))?;
            captured
                .effect_files
                .push((ipc::effect_file(&assignment.effect), bytes));
        }
        let mut value =
            serde_json::to_value(assignment).map_err(|error| setup_error(error.to_string()))?;
        let take = |value: &mut Value, key: &str| match value.get_mut(key).map(Value::take) {
            Some(Value::Object(fields)) => fields,
            _ => Map::new(),
        };
        let scope = take(&mut value, "scope");
        let mut params = take(&mut value, "parameters");
        let mut overrides = take(&mut value, "overrides");
        params.retain(|key, item| {
            let leaks = value_leaks(item);
            if leaks {
                captured.tally.add(DroppedKind::LocalPaths, 1, Some(key));
            }
            !leaks
        });
        for item in overrides.values_mut() {
            if let Some(Value::Object(parameters)) = item.get_mut("parameters") {
                parameters.retain(|key, item| {
                    let leaks = value_leaks(item);
                    if leaks {
                        captured.tally.add(DroppedKind::LocalPaths, 1, Some(key));
                    }
                    !leaks
                });
            }
        }
        captured.effects.push(SetupEffect {
            id: assignment.effect.clone(),
            version: Some(entry.manifest.version.clone()),
            embedded,
            enabled: assignment.enabled,
            scope,
            params,
            overrides,
        });
    }
    Ok(())
}

fn capture_desktop(env: &Env, captured: &mut Captured) -> Outcome<()> {
    let surfaces: Vec<SurfaceConfig> = if env.config.surfaces.is_empty() {
        env.config
            .effective_surfaces()
            .map_err(|error| setup_error(format!("the layout is not valid: {error}")))?
    } else {
        env.config.surfaces.clone()
    };
    // Screens become roles: `primary`, or the n-th other screen. A screen this PC does not have
    // any more still becomes a role, after the present ones, so that the layout stays whole.
    let others = env.screens.others().len();
    let mut absent: Vec<String> = Vec::new();
    let mut too_many = false;
    let placements: Vec<Placement> = surfaces
        .iter()
        .map(|surface| {
            let target = surface
                .monitor
                .as_deref()
                .map(str::trim)
                .unwrap_or_default();
            let placement = if target.is_empty() || target.eq_ignore_ascii_case("primary") {
                Placement::Primary
            } else if let Some(found) = env.screens.placement_of(target) {
                found
            } else {
                let position = absent
                    .iter()
                    .position(|known| known.eq_ignore_ascii_case(target))
                    .unwrap_or_else(|| {
                        absent.push(target.to_owned());
                        absent.len() - 1
                    });
                Placement::Ordinal {
                    rank: others + position + 1,
                    present: false,
                }
            };
            match placement {
                Placement::Ordinal { rank, .. } if rank > MAX_ORDINAL => {
                    too_many = true;
                    Placement::Primary
                }
                other => other,
            }
        })
        .collect();
    if !absent.is_empty() {
        captured.warnings.push(format!(
            "{} screen{} of this layout {} not connected: the Setup keeps {} as {} screen{}.",
            absent.len(),
            if absent.len() == 1 { "" } else { "s" },
            if absent.len() == 1 { "is" } else { "are" },
            if absent.len() == 1 { "it" } else { "them" },
            if absent.len() == 1 {
                "another"
            } else {
                "other"
            },
            if absent.len() == 1 { "" } else { "s" },
        ));
    }
    if too_many {
        captured.warnings.push(
            "The layout uses more screens than a Setup can name: the extra ones are kept on the primary screen."
                .to_owned(),
        );
    }
    let mut screens: Vec<Screen> = Vec::new();
    let mut ids: Vec<(Placement, String)> = Vec::new();
    for placement in &placements {
        if ids.iter().any(|(known, _)| known == placement) {
            continue;
        }
        let screen = match placement {
            Placement::Primary => Screen {
                id: "main".to_owned(),
                role: ScreenRole::Primary,
                index: None,
                hint: env.screens.primary().map(MachineScreens::hint_of),
            },
            Placement::Ordinal { rank, present } => Screen {
                id: if *rank == 1 {
                    "side".to_owned()
                } else {
                    format!("side-{rank}")
                },
                role: ScreenRole::Ordinal,
                index: u8::try_from(*rank).ok(),
                hint: present
                    .then(|| {
                        env.screens
                            .others()
                            .get(rank - 1)
                            .map(|other| MachineScreens::hint_of(other))
                    })
                    .flatten(),
            },
        };
        ids.push((placement.clone(), screen.id.clone()));
        screens.push(screen);
    }
    screens.sort_by_key(|screen| screen.index.unwrap_or(0));

    let mut desktop = Desktop::default();
    for (surface, placement) in surfaces.iter().zip(&placements) {
        let screen = ids
            .iter()
            .find(|(known, _)| known == placement)
            .map(|(_, id)| Value::String(id.clone()));
        // The style of an instance is a layer of the Theme now: it travels there, with its targets.
        let fields = surface_json(surface, screen.as_ref()).map_err(setup_error)?;
        desktop.surfaces.push(fields);
    }
    if let Value::Object(defaults) = serde_json::to_value(&env.config.defaults)
        .map_err(|error| setup_error(error.to_string()))?
    {
        desktop.defaults = defaults;
    }
    Rules::new(env.registry).desktop(&mut desktop, &mut captured.tally);
    captured.desktop = Some(desktop);
    captured.screens = screens;
    Ok(())
}

/// The `Exif` marker of a JPEG: the camera, the place and the time of a photo.
fn has_exif(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(65_536)]
        .windows(6)
        .any(|window| window == b"Exif\0\0")
}

fn optional(text: &Option<String>) -> Option<String> {
    text.as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

pub(crate) fn export(env: &Env, params: ExportParams) -> Outcome<ExportResult> {
    let mut captured = capture(env, params.include_desktop)?;
    let explicit_id = params.id.is_some();
    let id = match params.id.clone() {
        Some(id) if !ipc::is_valid_id(&id) => {
            return Err(Failure::Params("`id` must be a Setup id".to_owned()));
        }
        Some(id) => id,
        None => slug(&params.name),
    };
    let id = if params.keep {
        if explicit_id && (env.library.find(&id).is_some() || env.library.root.join(&id).exists()) {
            return refuse(format!("a Setup `{id}` is already in your library"));
        }
        env.library.free_id(&id)
    } else {
        id
    };

    // The wallpaper: the typed reference, and the file only when the author asked for it.
    let mut files: Vec<(String, Vec<u8>)> = captured.theme_files.clone();
    files.extend(captured.effect_files.clone());
    let mut wallpaper = None;
    if let Some(share) = &params.wallpaper {
        let mut reference = Wallpaper {
            title: optional(&share.title),
            credit: optional(&share.credit),
            url: optional(&share.url),
            embedded_file: None,
        };
        if share.embed {
            match (env.wallpaper)(ipc::MAX_WALLPAPER_BYTES) {
                Ok(file) => {
                    let name = format!("wallpaper.{}", file.kind.extension());
                    if file.kind == ImageKind::Jpeg && has_exif(&file.bytes) {
                        captured.warnings.push(
                            "The wallpaper file may carry the metadata of its photo (camera, place, date). It is shared as it is."
                                .to_owned(),
                        );
                    }
                    reference.embedded_file = Some(name.clone());
                    files.push((name, file.bytes));
                }
                Err(WallpaperError::TooLarge { .. }) => captured
                    .warnings
                    .push("The wallpaper is larger than 6 MiB: it was not embedded.".to_owned()),
                Err(WallpaperError::Unsupported) => captured.warnings.push(
                    "The wallpaper is not a PNG, JPEG or WebP file: it was not embedded."
                        .to_owned(),
                ),
                Err(WallpaperError::None | WallpaperError::Unreadable(_)) => captured
                    .warnings
                    .push("The wallpaper file could not be read: it was not embedded.".to_owned()),
            }
        }
        if reference != Wallpaper::default() {
            wallpaper = Some(reference);
        }
    }

    let manifest = SetupManifest {
        // The oldest format that holds it: 3 only when a layer says where it applies.
        format: if captured
            .theme
            .layers
            .iter()
            .any(|layer| !layer.targets.is_empty())
        {
            ipc::FORMAT_WITH_TARGETS
        } else {
            ipc::FORMAT
        },
        id: id.clone(),
        name: params.name.trim().to_owned(),
        author: optional(&params.author),
        description: optional(&params.description),
        version: "1.0.0".to_owned(),
        remix_of: params.remix_of.clone(),
        requires: ipc::Requires {
            // Only a released gloof knows which version it is.
            gloof: Some(env.app_version.to_owned())
                .filter(|version| !is_development(version) && ipc::is_valid_version(version)),
            config: captured.desktop.is_some().then_some(CURRENT_CONFIG_VERSION),
        },
        theme: captured.theme.clone(),
        effects: captured.effects.clone(),
        desktop: captured.desktop.clone(),
        screens: captured.screens.clone(),
        wallpaper,
        looks: Vec::new(),
    };
    manifest
        .validate()
        .map_err(|error| setup_error(error.to_string()))?;
    let text = manifest_text(&manifest)?;

    // A Setup that says the Windows user name is the author's to fix: say so.
    if let Some(user) = env.user_name.filter(|user| user.chars().count() >= 3) {
        let user = user.to_lowercase();
        let mut texts = vec![text.to_lowercase()];
        texts.extend(
            files
                .iter()
                .filter(|(name, _)| name.ends_with(THEME_SUFFIX))
                .map(|(_, body)| String::from_utf8_lossy(body).to_lowercase()),
        );
        if texts.iter().any(|text| text.contains(&user)) {
            captured.warnings.push(
                "A text of this Setup holds your Windows user name: read it before you share it."
                    .to_owned(),
            );
        }
    }

    let archive = write_archive(&text, &files)?;
    if archive.len() > ipc::MAX_ARCHIVE_BYTES {
        return refuse(format!(
            "this Setup would weigh {} MiB, more than the {} MiB a Setup file may",
            archive.len() / (1024 * 1024),
            ipc::MAX_ARCHIVE_BYTES / (1024 * 1024)
        ));
    }
    // What was written must read back, or the author would share a file nobody can open.
    let (readback, _) = read_archive(&archive)?;
    parse_manifest(&readback)?;

    let setups = if params.keep {
        env.library
            .store(&manifest, &text, None, None, false)
            .map_err(|error| setup_error(format!("the Setup cannot be kept: {error}")))?;
        Some(env.library.entries())
    } else {
        None
    };
    Ok(ExportResult {
        status: ipc::status::EXPORTED.to_owned(),
        filename: format!("{id}.{}", ipc::EXTENSION),
        archive_base64: BASE64_STANDARD.encode(archive),
        left_out: captured.tally.into_vec(),
        warnings: captured.warnings,
        setups,
    })
}

#[cfg(test)]
mod tests;
