//! Installed module packages shared by Settings and the surface runtimes.
//!
//! A module package is trusted local code. The core still validates its archive, manifest,
//! declared provider topics and option schema before installing it transactionally. Renderers
//! receive source text, never filesystem paths.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Formatter};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::config::{self, Config, SurfaceKind};

const FORMAT_VERSION: u32 = 2;
const MANIFEST_FILE: &str = "module.toml";
const ARCHIVE_EXTENSION: &str = ".gloof-module";
const MAX_ARCHIVE_BYTES: usize = 1024 * 1024;
const MAX_ARCHIVE_BASE64_BYTES: usize = MAX_ARCHIVE_BYTES.div_ceil(3) * 4;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_SOURCE_BYTES: u64 = 512 * 1024;
const MAX_ILLUSTRATION_BYTES: u64 = 64 * 1024;
static TRANSACTION_COUNTER: AtomicU64 = AtomicU64::new(0);

const BAR_TOPICS: &[&str] = &[
    "cpu",
    "ram",
    "disk",
    "net",
    "bat",
    "vol",
    "systray",
    "notifications",
];
const DOCK_TOPICS: &[&str] = &["windows", "attention"];

#[derive(Debug)]
pub(crate) enum ModuleError {
    Io(std::io::Error),
    Decode(toml::de::Error),
    Invalid(String),
}

impl Display for ModuleError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Decode(error) => write!(formatter, "{error}"),
            Self::Invalid(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ModuleError {}

impl From<std::io::Error> for ModuleError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<toml::de::Error> for ModuleError {
    fn from(value: toml::de::Error) -> Self {
        Self::Decode(value)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModuleOptionKind {
    Boolean,
    Integer,
    Number,
    String,
    Enum,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModuleOptionSpec {
    pub kind: ModuleOptionKind,
    pub label: String,
    pub description: String,
    pub default: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModuleManifest {
    pub format: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub surfaces: BTreeSet<SurfaceKind>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub topics: BTreeSet<String>,
    pub view: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub illustration: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, ModuleOptionSpec>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModuleArchiveImport {
    pub filename: String,
    pub archive_base64: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(crate) struct ModuleSnapshot {
    pub revision: String,
    pub modules: Vec<ModuleSnapshotEntry>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(crate) struct ModuleSnapshotEntry {
    #[serde(flatten)]
    pub manifest: ModuleManifest,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub illustration_data_uri: Option<String>,
    pub deletable: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct ModuleRuntimeEntry {
    pub id: String,
    pub topics: Vec<String>,
    pub view_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct InstalledModule {
    manifest_text: String,
    manifest: ModuleManifest,
    view_source: String,
    worker_source: Option<String>,
    styles_source: Option<String>,
    illustration_source: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct ModuleCatalog {
    installed: BTreeMap<String, InstalledModule>,
}

#[derive(Clone, Debug)]
struct DecodedModuleArchive {
    files: BTreeMap<String, String>,
    module: InstalledModule,
}

/// Thread-safe catalog of installed, trusted module packages.
pub(crate) struct ModuleLibrary {
    root: PathBuf,
    built_in_ids: BTreeSet<String>,
    mutation: Mutex<()>,
    catalog: RwLock<ModuleCatalog>,
}

impl ModuleLibrary {
    pub(crate) fn open_or_create(
        root: PathBuf,
        built_in_ids: impl IntoIterator<Item = String>,
    ) -> Result<Self, ModuleError> {
        fs::create_dir_all(&root)?;
        validate_directory(&root, "Module library root")?;
        cleanup_transactions(&root)?;
        let built_in_ids = built_in_ids.into_iter().collect::<BTreeSet<_>>();
        let catalog = load_catalog(&root, &built_in_ids)?;
        Ok(Self {
            root,
            built_in_ids,
            mutation: Mutex::new(()),
            catalog: RwLock::new(catalog),
        })
    }

    pub(crate) fn snapshot(&self) -> Result<ModuleSnapshot, ModuleError> {
        let catalog = self
            .catalog
            .read()
            .map_err(|_| ModuleError::Invalid("Module catalog lock poisoned".to_owned()))?;
        Ok(snapshot_for(&catalog))
    }

    pub(crate) fn runtime_for(
        &self,
        surface: SurfaceKind,
    ) -> Result<Vec<ModuleRuntimeEntry>, ModuleError> {
        let catalog = self
            .catalog
            .read()
            .map_err(|_| ModuleError::Invalid("Module catalog lock poisoned".to_owned()))?;
        Ok(catalog
            .installed
            .values()
            .filter(|module| module.manifest.surfaces.contains(&surface))
            .map(|module| ModuleRuntimeEntry {
                id: module.manifest.id.clone(),
                topics: module
                    .manifest
                    .topics
                    .iter()
                    .filter(|topic| topic_available_on(topic, surface))
                    .cloned()
                    .collect(),
                view_source: module.view_source.clone(),
                worker_source: module.worker_source.clone(),
                css: module.styles_source.as_ref().map(|css| {
                    format!(
                        "@scope ([data-module-package=\"{}\"]) {{\n{}\n}}",
                        module.manifest.id, css
                    )
                }),
            })
            .collect())
    }

    pub(crate) fn import(
        &self,
        import: &ModuleArchiveImport,
        config: &Config,
    ) -> Result<ModuleSnapshot, ModuleError> {
        let decoded = decode_archive(import, &self.built_in_ids)?;
        validate_config_compatibility(&decoded.module.manifest, config)?;
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| ModuleError::Invalid("Module mutation lock poisoned".to_owned()))?;
        install_package(&self.root, &decoded)?;
        let candidate = load_catalog(&self.root, &self.built_in_ids)?;
        let snapshot = snapshot_for(&candidate);
        *self
            .catalog
            .write()
            .map_err(|_| ModuleError::Invalid("Module catalog lock poisoned".to_owned()))? =
            candidate;
        Ok(snapshot)
    }

    pub(crate) fn delete(&self, id: &str, config: &Config) -> Result<ModuleSnapshot, ModuleError> {
        validate_identifier(id, "Module id")?;
        if self.built_in_ids.contains(id) {
            return Err(ModuleError::Invalid(format!(
                "built-in Module `{id}` cannot be deleted"
            )));
        }
        if let Some(location) = module_usage(config, id) {
            return Err(ModuleError::Invalid(format!(
                "Module `{id}` is still used at {location}"
            )));
        }
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| ModuleError::Invalid("Module mutation lock poisoned".to_owned()))?;
        let destination = self.root.join(id);
        if !destination.exists() {
            return Err(ModuleError::Invalid(format!(
                "Module `{id}` is not installed"
            )));
        }
        validate_directory(&destination, "Installed Module")?;
        let trash = transaction_path(&self.root, id, "delete");
        loof_winsys::fs::rename(&destination, &trash)?;
        if let Err(error) = fs::remove_dir_all(&trash) {
            let rollback = loof_winsys::fs::rename(&trash, &destination);
            return match rollback {
                Ok(()) => Err(ModuleError::Io(error)),
                Err(rollback) => Err(ModuleError::Invalid(format!(
                    "Module deletion failed ({error}); rollback also failed ({rollback})"
                ))),
            };
        }
        let candidate = load_catalog(&self.root, &self.built_in_ids)?;
        let snapshot = snapshot_for(&candidate);
        *self
            .catalog
            .write()
            .map_err(|_| ModuleError::Invalid("Module catalog lock poisoned".to_owned()))? =
            candidate;
        Ok(snapshot)
    }
}

fn snapshot_for(catalog: &ModuleCatalog) -> ModuleSnapshot {
    ModuleSnapshot {
        revision: catalog_revision(catalog),
        modules: catalog
            .installed
            .values()
            .map(|module| ModuleSnapshotEntry {
                manifest: module.manifest.clone(),
                illustration_data_uri: module.illustration_source.as_ref().map(|source| {
                    format!(
                        "data:image/svg+xml;base64,{}",
                        BASE64_STANDARD.encode(source.as_bytes())
                    )
                }),
                deletable: true,
            })
            .collect(),
    }
}

fn catalog_revision(catalog: &ModuleCatalog) -> String {
    let mut digest = Sha256::new();
    for module in catalog.installed.values() {
        digest.update(module.manifest.id.as_bytes());
        digest.update([0]);
        digest.update(module.manifest_text.as_bytes());
        digest.update([0]);
        digest.update(module.view_source.as_bytes());
        digest.update([0]);
        if let Some(source) = &module.worker_source {
            digest.update(source.as_bytes());
        }
        digest.update([0]);
        if let Some(source) = &module.styles_source {
            digest.update(source.as_bytes());
        }
        digest.update([0]);
        if let Some(source) = &module.illustration_source {
            digest.update(source.as_bytes());
        }
        digest.update([0]);
    }
    format!("sha256:{}", loof_update::lower_hex(&digest.finalize()))
}

fn decode_archive(
    import: &ModuleArchiveImport,
    built_in_ids: &BTreeSet<String>,
) -> Result<DecodedModuleArchive, ModuleError> {
    validate_archive_filename(&import.filename)?;
    if import.archive_base64.len() > MAX_ARCHIVE_BASE64_BYTES {
        return Err(ModuleError::Invalid(format!(
            "Module archive exceeds {MAX_ARCHIVE_BYTES} bytes"
        )));
    }
    let bytes = BASE64_STANDARD
        .decode(import.archive_base64.as_bytes())
        .map_err(|_| ModuleError::Invalid("Module archive is not valid base64".to_owned()))?;
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(ModuleError::Invalid(format!(
            "Module archive exceeds {MAX_ARCHIVE_BYTES} bytes"
        )));
    }
    let files = read_archive(&bytes)?;
    let manifest_text = files.get(MANIFEST_FILE).cloned().ok_or_else(|| {
        ModuleError::Invalid("Module archive does not contain module.toml".to_owned())
    })?;
    let manifest: ModuleManifest = toml::from_str(&manifest_text)?;
    validate_manifest(&manifest, built_in_ids)?;

    let mut expected = BTreeSet::from([MANIFEST_FILE.to_owned(), manifest.view.clone()]);
    if let Some(file) = &manifest.worker {
        expected.insert(file.clone());
    }
    if let Some(file) = &manifest.styles {
        expected.insert(file.clone());
    }
    if let Some(file) = &manifest.illustration {
        expected.insert(file.clone());
    }
    let actual = files.keys().cloned().collect::<BTreeSet<_>>();
    if actual != expected {
        return Err(ModuleError::Invalid(format!(
            "Module archive files do not match module.toml (expected: {})",
            expected.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    let view_source = files[&manifest.view].clone();
    validate_javascript(&view_source, "Module view")?;
    let worker_source = manifest.worker.as_ref().map(|file| files[file].clone());
    if let Some(source) = &worker_source {
        validate_javascript(source, "Module worker")?;
    }
    let styles_source = manifest.styles.as_ref().map(|file| files[file].clone());
    if let Some(source) = &styles_source {
        validate_css(source)?;
    }
    let illustration_source = manifest
        .illustration
        .as_ref()
        .map(|file| files[file].clone());
    if let Some(source) = &illustration_source {
        validate_svg(source)?;
    }
    Ok(DecodedModuleArchive {
        files,
        module: InstalledModule {
            manifest_text,
            manifest,
            view_source,
            worker_source,
            styles_source,
            illustration_source,
        },
    })
}

pub(crate) fn read_archive(bytes: &[u8]) -> Result<BTreeMap<String, String>, ModuleError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|error| {
        ModuleError::Invalid(format!("Module archive is not a valid ZIP: {error}"))
    })?;
    if !(2..=5).contains(&archive.len()) {
        return Err(ModuleError::Invalid(
            "Module archive must contain two to five root files".to_owned(),
        ));
    }
    let mut files = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| {
            ModuleError::Invalid(format!("Module archive entry is invalid: {error}"))
        })?;
        if entry.encrypted() {
            return Err(ModuleError::Invalid(
                "Module archive entries cannot be encrypted".to_owned(),
            ));
        }
        if entry.is_dir()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(ModuleError::Invalid(
                "Module archive cannot contain directories or links".to_owned(),
            ));
        }
        let path = entry.enclosed_name().ok_or_else(|| {
            ModuleError::Invalid("Module archive contains an unsafe path".to_owned())
        })?;
        if path.components().count() != 1
            || !matches!(path.components().next(), Some(Component::Normal(_)))
        {
            return Err(ModuleError::Invalid(
                "Module archive files must live at the archive root".to_owned(),
            ));
        }
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                ModuleError::Invalid("Module archive filenames must be UTF-8".to_owned())
            })?
            .to_owned();
        let limit = if filename == MANIFEST_FILE {
            MAX_MANIFEST_BYTES
        } else if filename.ends_with(".js") || filename.ends_with(".css") {
            MAX_SOURCE_BYTES
        } else if filename.ends_with(".svg") {
            MAX_ILLUSTRATION_BYTES
        } else {
            return Err(ModuleError::Invalid(format!(
                "Module archive contains unexpected file `{filename}`"
            )));
        };
        if entry.size() > limit {
            return Err(ModuleError::Invalid(format!(
                "Module archive entry `{filename}` exceeds {limit} bytes"
            )));
        }
        let mut body = Vec::with_capacity(entry.size() as usize);
        entry
            .by_ref()
            .take(limit + 1)
            .read_to_end(&mut body)
            .map_err(|error| {
                ModuleError::Invalid(format!(
                    "Module archive entry `{filename}` cannot be read: {error}"
                ))
            })?;
        if body.len() as u64 > limit {
            return Err(ModuleError::Invalid(format!(
                "Module archive entry `{filename}` exceeds {limit} bytes"
            )));
        }
        let body = String::from_utf8(body).map_err(|_| {
            ModuleError::Invalid(format!(
                "Module archive entry `{filename}` must be valid UTF-8"
            ))
        })?;
        if files.insert(filename.clone(), body).is_some() {
            return Err(ModuleError::Invalid(format!(
                "Module archive contains `{filename}` more than once"
            )));
        }
    }
    Ok(files)
}

fn validate_manifest(
    manifest: &ModuleManifest,
    built_in_ids: &BTreeSet<String>,
) -> Result<(), ModuleError> {
    if !(1..=FORMAT_VERSION).contains(&manifest.format) {
        return Err(ModuleError::Invalid(format!(
            "unsupported Module package format {}",
            manifest.format
        )));
    }
    validate_identifier(&manifest.id, "Module id")?;
    if built_in_ids.contains(&manifest.id) {
        return Err(ModuleError::Invalid(format!(
            "Module id `{}` is reserved by a built-in Module",
            manifest.id
        )));
    }
    validate_text(&manifest.name, 80, "Module name")?;
    validate_text(&manifest.version, 40, "Module version")?;
    if let Some(author) = &manifest.author {
        validate_text(author, 120, "Module author")?;
    }
    if let Some(description) = &manifest.description {
        validate_text(description, 400, "Module description")?;
    }
    if manifest.surfaces.is_empty() {
        return Err(ModuleError::Invalid(
            "Module must target at least one surface type".to_owned(),
        ));
    }
    for topic in &manifest.topics {
        if !BAR_TOPICS.contains(&topic.as_str()) && !DOCK_TOPICS.contains(&topic.as_str()) {
            return Err(ModuleError::Invalid(format!(
                "Module topic `{topic}` is not provided by gloof"
            )));
        }
        if !manifest
            .surfaces
            .iter()
            .all(|surface| topic_available_on(topic, *surface))
        {
            return Err(ModuleError::Invalid(format!(
                "Module topic `{topic}` is unavailable on one or more target surfaces"
            )));
        }
    }
    validate_source_filename(&manifest.view, ".js", "Module view")?;
    if let Some(file) = &manifest.worker {
        validate_source_filename(file, ".js", "Module worker")?;
        if file == &manifest.view {
            return Err(ModuleError::Invalid(
                "Module view and worker must use different files".to_owned(),
            ));
        }
    }
    if let Some(file) = &manifest.styles {
        validate_source_filename(file, ".css", "Module styles")?;
        if file == &manifest.view || manifest.worker.as_ref() == Some(file) {
            return Err(ModuleError::Invalid(
                "Module source files must have distinct names".to_owned(),
            ));
        }
    }
    if manifest.format == 1 && manifest.illustration.is_some() {
        return Err(ModuleError::Invalid(
            "Module illustrations require package format 2".to_owned(),
        ));
    }
    if let Some(file) = &manifest.illustration {
        validate_source_filename(file, ".svg", "Module illustration")?;
    }
    for (key, option) in &manifest.options {
        validate_option(key, option)?;
    }
    Ok(())
}

fn validate_option(key: &str, option: &ModuleOptionSpec) -> Result<(), ModuleError> {
    validate_identifier(key, "Module option key")?;
    validate_text(&option.label, 80, "Module option label")?;
    validate_text(&option.description, 240, "Module option description")?;
    match option.kind {
        ModuleOptionKind::Boolean if !option.default.is_boolean() => {
            return Err(option_error(key, "default must be a boolean"));
        }
        ModuleOptionKind::Integer
            if option.default.as_i64().is_none() && option.default.as_u64().is_none() =>
        {
            return Err(option_error(key, "default must be an integer"));
        }
        ModuleOptionKind::Number if option.default.as_f64().is_none() => {
            return Err(option_error(key, "default must be a number"));
        }
        ModuleOptionKind::String if option.default.as_str().is_none() => {
            return Err(option_error(key, "default must be a string"));
        }
        ModuleOptionKind::Enum => {
            let Some(default) = option.default.as_str() else {
                return Err(option_error(key, "enum default must be a string"));
            };
            if option.values.is_empty() || !option.values.iter().any(|value| value == default) {
                return Err(option_error(
                    key,
                    "enum values must be non-empty and contain the default",
                ));
            }
            let unique = option.values.iter().collect::<BTreeSet<_>>();
            if unique.len() != option.values.len()
                || option
                    .values
                    .iter()
                    .any(|value| value.is_empty() || value.chars().any(char::is_control))
            {
                return Err(option_error(
                    key,
                    "enum values must be unique printable strings",
                ));
            }
        }
        _ => {}
    }
    if !matches!(
        option.kind,
        ModuleOptionKind::Integer | ModuleOptionKind::Number
    ) && (option.minimum.is_some() || option.maximum.is_some() || option.step.is_some())
    {
        return Err(option_error(
            key,
            "minimum, maximum and step apply only to numeric options",
        ));
    }
    if let (Some(minimum), Some(maximum)) = (option.minimum, option.maximum)
        && minimum > maximum
    {
        return Err(option_error(key, "numeric range is invalid"));
    }
    if option.minimum.is_some_and(|minimum| !minimum.is_finite())
        || option.maximum.is_some_and(|maximum| !maximum.is_finite())
    {
        return Err(option_error(key, "numeric range must be finite"));
    }
    if option
        .step
        .is_some_and(|step| !step.is_finite() || step <= 0.0)
    {
        return Err(option_error(key, "numeric step must be greater than zero"));
    }
    if let Some(default) = option.default.as_f64()
        && (option.minimum.is_some_and(|minimum| default < minimum)
            || option.maximum.is_some_and(|maximum| default > maximum))
    {
        return Err(option_error(key, "numeric default is outside its range"));
    }
    Ok(())
}

fn option_error(key: &str, message: &str) -> ModuleError {
    ModuleError::Invalid(format!("Module option `{key}` {message}"))
}

fn validate_archive_filename(filename: &str) -> Result<(), ModuleError> {
    let path = Path::new(filename);
    let plain = path.components().count() == 1
        && matches!(path.components().next(), Some(Component::Normal(_)));
    if plain && filename.len() <= 128 && filename.to_ascii_lowercase().ends_with(ARCHIVE_EXTENSION)
    {
        Ok(())
    } else {
        Err(ModuleError::Invalid(format!(
            "Module archive `{filename}` must be a local {ARCHIVE_EXTENSION} file"
        )))
    }
}

fn validate_source_filename(file: &str, extension: &str, label: &str) -> Result<(), ModuleError> {
    let path = Path::new(file);
    if path.components().count() == 1
        && matches!(path.components().next(), Some(Component::Normal(_)))
        && file.len() <= 128
        && file.to_ascii_lowercase().ends_with(extension)
    {
        Ok(())
    } else {
        Err(ModuleError::Invalid(format!(
            "{label} must be a root {extension} filename"
        )))
    }
}

fn validate_identifier(value: &str, label: &str) -> Result<(), ModuleError> {
    let mut characters = value.chars();
    let starts_with_letter = characters
        .next()
        .is_some_and(|value| value.is_ascii_lowercase());
    if value.len() <= 64
        && starts_with_letter
        && value
            .chars()
            .all(|value| value.is_ascii_lowercase() || value.is_ascii_digit() || value == '-')
    {
        Ok(())
    } else {
        Err(ModuleError::Invalid(format!(
            "{label} `{value}` must start with a lowercase letter and contain only a-z, 0-9 or -"
        )))
    }
}

fn validate_text(value: &str, maximum: usize, label: &str) -> Result<(), ModuleError> {
    if !value.trim().is_empty()
        && value.chars().count() <= maximum
        && !value.chars().any(char::is_control)
    {
        Ok(())
    } else {
        Err(ModuleError::Invalid(format!(
            "{label} must contain 1 to {maximum} printable characters"
        )))
    }
}

fn validate_javascript(source: &str, label: &str) -> Result<(), ModuleError> {
    if source.trim().is_empty() || source.contains('\0') {
        Err(ModuleError::Invalid(format!(
            "{label} must contain non-empty UTF-8 JavaScript"
        )))
    } else {
        Ok(())
    }
}

fn validate_css(source: &str) -> Result<(), ModuleError> {
    let normalized = source.to_ascii_lowercase();
    if source.trim().is_empty()
        || source.contains('\0')
        || normalized.contains("@import")
        || normalized.contains("@charset")
        || normalized.contains("url(")
    {
        Err(ModuleError::Invalid(
            "Module CSS must be non-empty and cannot use @import, @charset or url()".to_owned(),
        ))
    } else {
        Ok(())
    }
}

fn validate_svg(source: &str) -> Result<(), ModuleError> {
    let trimmed = source.trim_start_matches('\u{feff}').trim();
    let normalized = trimmed.to_ascii_lowercase();
    let forbidden = [
        "<!doctype",
        "<!entity",
        "<?xml-stylesheet",
        "<script",
        "<style",
        "<animate",
        "<set",
        "<foreignobject",
        "<iframe",
        "<object",
        "<embed",
        "<image",
        "<use",
        "href",
        "style=",
        "url(",
        "@import",
    ];
    if source.contains('\0')
        || !normalized.starts_with("<svg")
        || !normalized
            .as_bytes()
            .get(4)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'>')
        || !normalized.ends_with("</svg>")
        || forbidden.iter().any(|pattern| normalized.contains(pattern))
        || contains_svg_event_attribute(&normalized)
    {
        Err(ModuleError::Invalid(
            "Module illustration must be a self-contained static SVG without scripts, embedded documents, event handlers or external references".to_owned(),
        ))
    } else {
        Ok(())
    }
}

fn contains_svg_event_attribute(source: &str) -> bool {
    let bytes = source.as_bytes();
    for index in 0..bytes.len().saturating_sub(2) {
        if index > 0 && !bytes[index - 1].is_ascii_whitespace() {
            continue;
        }
        if bytes[index] != b'o' || bytes[index + 1] != b'n' {
            continue;
        }
        let mut cursor = index + 2;
        while cursor < bytes.len()
            && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'-')
        {
            cursor += 1;
        }
        if cursor == index + 2 {
            continue;
        }
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'=') {
            return true;
        }
    }
    false
}

fn topic_available_on(topic: &str, surface: SurfaceKind) -> bool {
    match surface {
        SurfaceKind::Bar => BAR_TOPICS.contains(&topic),
        SurfaceKind::Dock => DOCK_TOPICS.contains(&topic),
    }
}

fn load_catalog(
    root: &Path,
    built_in_ids: &BTreeSet<String>,
) -> Result<ModuleCatalog, ModuleError> {
    validate_directory(root, "Module library root")?;
    let mut installed = BTreeMap::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(ModuleError::Invalid(
                "Module library entries must have UTF-8 names".to_owned(),
            ));
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        validate_directory(&path, "Installed Module")?;
        let module = read_installed_module(&path, built_in_ids)?;
        if module.manifest.id != name {
            return Err(ModuleError::Invalid(format!(
                "Module directory `{name}` does not match id `{}`",
                module.manifest.id
            )));
        }
        if installed.insert(name.to_owned(), module).is_some() {
            return Err(ModuleError::Invalid(format!(
                "duplicate installed Module `{name}`"
            )));
        }
    }
    Ok(ModuleCatalog { installed })
}

fn read_installed_module(
    directory: &Path,
    built_in_ids: &BTreeSet<String>,
) -> Result<InstalledModule, ModuleError> {
    let manifest_text = read_plain_utf8(
        &directory.join(MANIFEST_FILE),
        MAX_MANIFEST_BYTES,
        "Module manifest",
    )?;
    let manifest: ModuleManifest = toml::from_str(&manifest_text)?;
    validate_manifest(&manifest, built_in_ids)?;
    let expected = BTreeSet::from_iter(
        [
            Some(MANIFEST_FILE),
            Some(manifest.view.as_str()),
            manifest.worker.as_deref(),
            manifest.styles.as_deref(),
            manifest.illustration.as_deref(),
        ]
        .into_iter()
        .flatten(),
    );
    let mut actual = BTreeSet::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .to_str()
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                ModuleError::Invalid("Installed Module filenames must be UTF-8".to_owned())
            })?;
        let metadata = fs::symlink_metadata(entry.path())?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || has_reparse_attribute(&metadata)
        {
            return Err(ModuleError::Invalid(format!(
                "Installed Module entry `{name}` must be a plain file"
            )));
        }
        actual.insert(name);
    }
    if actual.iter().map(String::as_str).collect::<BTreeSet<_>>() != expected {
        return Err(ModuleError::Invalid(format!(
            "Installed Module `{}` contains undeclared files",
            manifest.id
        )));
    }
    let view_source = read_plain_utf8(
        &directory.join(&manifest.view),
        MAX_SOURCE_BYTES,
        "Module view",
    )?;
    validate_javascript(&view_source, "Module view")?;
    let worker_source = manifest
        .worker
        .as_ref()
        .map(|file| read_plain_utf8(&directory.join(file), MAX_SOURCE_BYTES, "Module worker"))
        .transpose()?;
    if let Some(source) = &worker_source {
        validate_javascript(source, "Module worker")?;
    }
    let styles_source = manifest
        .styles
        .as_ref()
        .map(|file| read_plain_utf8(&directory.join(file), MAX_SOURCE_BYTES, "Module styles"))
        .transpose()?;
    if let Some(source) = &styles_source {
        validate_css(source)?;
    }
    let illustration_source = manifest
        .illustration
        .as_ref()
        .map(|file| {
            read_plain_utf8(
                &directory.join(file),
                MAX_ILLUSTRATION_BYTES,
                "Module illustration",
            )
        })
        .transpose()?;
    if let Some(source) = &illustration_source {
        validate_svg(source)?;
    }
    Ok(InstalledModule {
        manifest_text,
        manifest,
        view_source,
        worker_source,
        styles_source,
        illustration_source,
    })
}

fn install_package(root: &Path, decoded: &DecodedModuleArchive) -> Result<(), ModuleError> {
    let id = &decoded.module.manifest.id;
    let destination = root.join(id);
    let stage = transaction_path(root, id, "stage");
    let backup = transaction_path(root, id, "backup");
    fs::create_dir(&stage)?;
    let result = (|| {
        for (name, body) in &decoded.files {
            config::write_atomic(&stage.join(name), body)?;
        }
        if destination.exists() {
            validate_directory(&destination, "Installed Module")?;
            loof_winsys::fs::rename(&destination, &backup)?;
        }
        if let Err(error) = loof_winsys::fs::rename(&stage, &destination) {
            if backup.exists() {
                let _ = loof_winsys::fs::rename(&backup, &destination);
            }
            return Err(ModuleError::Io(error));
        }
        if backup.exists() {
            // The new package is already committed. A locked backup is harmless and will be
            // cleaned on the next startup; reporting failure here would lie about the install.
            let _ = fs::remove_dir_all(&backup);
        }
        Ok(())
    })();
    if result.is_err() && stage.exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

fn transaction_path(root: &Path, id: &str, phase: &str) -> PathBuf {
    root.join(format!(
        ".{id}.{}.{}.{}",
        std::process::id(),
        TRANSACTION_COUNTER.fetch_add(1, Ordering::Relaxed),
        phase
    ))
}

fn cleanup_transactions(root: &Path) -> Result<(), ModuleError> {
    let mut transactions = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some((id, phase)) = transaction_parts(&name) else {
            continue;
        };
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && !has_reparse_attribute(&metadata)
        {
            transactions.push((id.to_owned(), phase.to_owned(), path));
        }
    }
    // Recover the previous package if a process stopped after destination -> backup but before
    // stage -> destination. Only names emitted by transaction_path are touched.
    for (id, phase, path) in &transactions {
        if phase == "backup" {
            let destination = root.join(id);
            if !destination.exists() {
                loof_winsys::fs::rename(path, destination)?;
            }
        }
    }
    for (_, _, path) in transactions {
        if path.exists() {
            fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}

fn transaction_parts(name: &str) -> Option<(&str, &str)> {
    let mut parts = name.split('.');
    if !parts.next()?.is_empty() {
        return None;
    }
    let id = parts.next()?;
    let process = parts.next()?;
    let counter = parts.next()?;
    let phase = parts.next()?;
    if parts.next().is_some()
        || validate_identifier(id, "Module id").is_err()
        || process.parse::<u32>().is_err()
        || counter.parse::<u64>().is_err()
        || !matches!(phase, "stage" | "backup" | "delete")
    {
        return None;
    }
    Some((id, phase))
}

fn validate_config_compatibility(
    manifest: &ModuleManifest,
    config: &Config,
) -> Result<(), ModuleError> {
    for (table, path) in [
        (&config.defaults.modules, "defaults.modules"),
        (&config.defaults.bar.modules, "defaults.bar.modules"),
        (&config.defaults.dock.modules, "defaults.dock.modules"),
    ] {
        if let Some(options) = table.get(&manifest.id) {
            validate_config_options(manifest, options, &format!("{path}.{}", manifest.id))?;
        }
    }
    for (surface_index, surface) in config.surfaces.iter().enumerate() {
        for (zone, modules) in [
            ("start", &surface.start),
            ("center", &surface.center),
            ("end", &surface.end),
        ] {
            for (index, module) in modules
                .iter()
                .enumerate()
                .filter(|(_, module)| module.kind() == manifest.id)
            {
                let location = format!("surface[{surface_index}].{zone}[{index}]");
                if !manifest.surfaces.contains(&surface.kind) {
                    return Err(ModuleError::Invalid(format!(
                        "Module update is incompatible with {location}: {} is no longer supported",
                        surface.kind.as_str()
                    )));
                }
                if let Some(options) = module.options() {
                    validate_config_options(manifest, options, &location)?;
                }
            }
        }
    }
    Ok(())
}

fn validate_config_options(
    manifest: &ModuleManifest,
    options: &serde_json::Map<String, Value>,
    location: &str,
) -> Result<(), ModuleError> {
    for (key, value) in options {
        let spec = manifest.options.get(key).ok_or_else(|| {
            ModuleError::Invalid(format!(
                "Module update removes option `{key}` still used at {location}"
            ))
        })?;
        let valid_type = match spec.kind {
            ModuleOptionKind::Boolean => value.is_boolean(),
            ModuleOptionKind::Integer => value.as_i64().is_some() || value.as_u64().is_some(),
            ModuleOptionKind::Number => value.as_f64().is_some(),
            ModuleOptionKind::String | ModuleOptionKind::Enum => value.is_string(),
        };
        if !valid_type {
            return Err(ModuleError::Invalid(format!(
                "Module option `{key}` at {location} is incompatible with the update"
            )));
        }
        if matches!(spec.kind, ModuleOptionKind::Enum)
            && value
                .as_str()
                .is_some_and(|candidate| !spec.values.iter().any(|allowed| allowed == candidate))
        {
            return Err(ModuleError::Invalid(format!(
                "Module option `{key}` at {location} is no longer an allowed value"
            )));
        }
        if let Some(number) = value.as_f64()
            && (spec.minimum.is_some_and(|minimum| number < minimum)
                || spec.maximum.is_some_and(|maximum| number > maximum))
        {
            return Err(ModuleError::Invalid(format!(
                "Module option `{key}` at {location} is outside the updated range"
            )));
        }
    }
    Ok(())
}

fn module_usage(config: &Config, id: &str) -> Option<String> {
    for (table, path) in [
        (&config.defaults.modules, "defaults.modules"),
        (&config.defaults.bar.modules, "defaults.bar.modules"),
        (&config.defaults.dock.modules, "defaults.dock.modules"),
    ] {
        if table.contains_key(id) {
            return Some(format!("{path}.{id}"));
        }
    }
    for (surface_index, surface) in config.surfaces.iter().enumerate() {
        for (zone, modules) in [
            ("start", &surface.start),
            ("center", &surface.center),
            ("end", &surface.end),
        ] {
            if let Some(index) = modules.iter().position(|module| module.kind() == id) {
                return Some(format!("surface[{surface_index}].{zone}[{index}]"));
            }
        }
    }
    None
}

fn validate_directory(path: &Path, label: &str) -> Result<(), ModuleError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        ModuleError::Invalid(format!(
            "{label} `{}` is unavailable: {error}",
            path.display()
        ))
    })?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || has_reparse_attribute(&metadata) {
        return Err(ModuleError::Invalid(format!(
            "{label} `{}` must be a real directory, not a link or reparse point",
            path.display()
        )));
    }
    Ok(())
}

fn read_plain_utf8(path: &Path, maximum: u64, label: &str) -> Result<String, ModuleError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        ModuleError::Invalid(format!(
            "{label} `{}` is unavailable: {error}",
            path.display()
        ))
    })?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || has_reparse_attribute(&metadata)
        || metadata.len() > maximum
    {
        return Err(ModuleError::Invalid(format!(
            "{label} `{}` must be a real file of at most {maximum} bytes",
            path.display()
        )));
    }
    fs::read_to_string(path).map_err(ModuleError::Io)
}

#[cfg(windows)]
fn has_reparse_attribute(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn has_reparse_attribute(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "loof-modules-{label}-{}-{}",
            std::process::id(),
            TRANSACTION_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        root
    }

    fn archive(id: &str, extra: &[(&str, &str)]) -> ModuleArchiveImport {
        let manifest = format!(
            "format = 1\nid = \"{id}\"\nname = \"Tides\"\nversion = \"1.0.0\"\nsurfaces = [\"bar\"]\ntopics = [\"net\"]\nview = \"view.js\"\nstyles = \"module.css\"\n\n[options.compact]\nkind = \"boolean\"\nlabel = \"Compact\"\ndescription = \"Use a compact layout.\"\ndefault = false\n"
        );
        let mut bytes = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut bytes);
            let options = SimpleFileOptions::default();
            for (name, body) in [
                (MANIFEST_FILE, manifest.as_str()),
                ("view.js", "({ mount(root, options) { root.textContent = options.compact ? 'W' : 'Tides'; } })"),
                ("module.css", ".chip { color: red; }"),
            ]
            .into_iter()
            .chain(extra.iter().copied())
            {
                zip.start_file(name, options).unwrap();
                zip.write_all(body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        ModuleArchiveImport {
            filename: format!("{id}.gloof-module"),
            archive_base64: BASE64_STANDARD.encode(bytes.into_inner()),
        }
    }

    fn illustrated_archive(id: &str, illustration: &str) -> ModuleArchiveImport {
        let manifest = format!(
            "format = 2\nid = \"{id}\"\nname = \"Tides\"\nversion = \"2.0.0\"\nsurfaces = [\"bar\"]\ntopics = [\"net\"]\nview = \"view.js\"\nillustration = \"illustration.svg\"\n"
        );
        let mut bytes = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut bytes);
            let options = SimpleFileOptions::default();
            for (name, body) in [
                (MANIFEST_FILE, manifest.as_str()),
                (
                    "view.js",
                    "({ mount(root) { root.textContent = 'Tides'; } })",
                ),
                ("illustration.svg", illustration),
            ] {
                zip.start_file(name, options).unwrap();
                zip.write_all(body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        ModuleArchiveImport {
            filename: format!("{id}.gloof-module"),
            archive_base64: BASE64_STANDARD.encode(bytes.into_inner()),
        }
    }

    #[test]
    fn imports_reopens_and_exposes_runtime_and_schema() {
        let root = temp_root("import");
        let library = ModuleLibrary::open_or_create(root.clone(), ["cpu".to_owned()]).unwrap();
        let snapshot = library
            .import(&archive("tides", &[]), &Config::default())
            .unwrap();
        assert_eq!(snapshot.modules[0].manifest.id, "tides");
        assert!(root.join("tides").join(MANIFEST_FILE).is_file());
        let runtime = library.runtime_for(SurfaceKind::Bar).unwrap();
        assert_eq!(runtime[0].topics, ["net"]);
        assert!(runtime[0].css.as_deref().unwrap().contains("@scope"));

        let reopened = ModuleLibrary::open_or_create(root.clone(), ["cpu".to_owned()]).unwrap();
        assert_eq!(reopened.snapshot().unwrap(), snapshot);
        // A fake manifest's fragment merges into the REGISTRY JSON
        // now, not a separate config schema — `crate::registry_config::extend_registry_json`
        // replaces `extend_config_schema` at this exact seam.
        let registry = json!({ "nodes": [], "params": [] });
        let extended = crate::registry_config::extend_registry_json(&registry, &snapshot).unwrap();
        let node = extended["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["id"] == "modules.tides")
            .expect("tides node merged");
        assert_eq!(node["label"], "Tides");
        assert_eq!(node["applies_to"], "bar");
        let param = extended["params"]
            .as_array()
            .unwrap()
            .iter()
            .find(|param| param["id"] == "modules.tides.compact")
            .expect("compact param merged");
        assert_eq!(param["key"], "compact");
        assert_eq!(param["document"], "config");
        assert_eq!(param["kind"], "bool");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn repository_system_health_compact_package_is_importable() {
        let root = temp_root("system-health-compact");
        let library = ModuleLibrary::open_or_create(
            root.clone(),
            ["cpu".to_owned(), "ram".to_owned(), "net".to_owned()],
        )
        .unwrap();
        let package = ModuleArchiveImport {
            filename: "system-health-compact.gloof-module".to_owned(),
            archive_base64: BASE64_STANDARD.encode(include_bytes!(
                "../../../mods/system-health-compact/system-health-compact.gloof-module"
            )),
        };

        let snapshot = library.import(&package, &Config::default()).unwrap();
        let module = &snapshot.modules[0].manifest;
        assert_eq!(module.id, "system-health-compact");
        assert_eq!(module.surfaces, [SurfaceKind::Bar].into_iter().collect());
        assert_eq!(
            module.topics,
            ["cpu".to_owned(), "ram".to_owned(), "net".to_owned()]
                .into_iter()
                .collect()
        );
        assert_eq!(module.options["warning-threshold"].minimum, Some(50.0));
        assert_eq!(module.options["warning-threshold"].maximum, Some(100.0));
        assert_eq!(module.options["warning-threshold"].step, Some(5.0));
        assert_eq!(module.format, 2);
        assert_eq!(module.illustration.as_deref(), Some("illustration.svg"));
        assert!(
            snapshot.modules[0]
                .illustration_data_uri
                .as_deref()
                .is_some_and(|uri| uri.starts_with("data:image/svg+xml;base64,"))
        );

        let runtime = library.runtime_for(SurfaceKind::Bar).unwrap();
        assert_eq!(runtime[0].id, "system-health-compact");
        assert!(runtime[0].worker_source.is_some());
        assert!(
            runtime[0]
                .css
                .as_deref()
                .unwrap()
                .contains("@scope ([data-module-package=\"system-health-compact\"])")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn format_two_exposes_a_bounded_static_svg_without_paths() {
        let root = temp_root("illustration");
        let library = ModuleLibrary::open_or_create(root.clone(), Vec::<String>::new()).unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>"#;
        let snapshot = library
            .import(&illustrated_archive("tides-art", svg), &Config::default())
            .unwrap();
        let entry = &snapshot.modules[0];
        assert_eq!(
            entry.manifest.illustration.as_deref(),
            Some("illustration.svg")
        );
        let expected_data_uri = format!(
            "data:image/svg+xml;base64,{}",
            BASE64_STANDARD.encode(svg.as_bytes())
        );
        assert_eq!(
            entry.illustration_data_uri.as_deref(),
            Some(expected_data_uri.as_str())
        );
        assert!(
            !serde_json::to_string(entry)
                .unwrap()
                .contains(root.to_string_lossy().as_ref())
        );
        assert_eq!(library.snapshot().unwrap(), snapshot);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_active_svg_and_format_one_illustration() {
        let root = temp_root("unsafe-illustration");
        let library = ModuleLibrary::open_or_create(root.clone(), Vec::<String>::new()).unwrap();
        assert!(
            library
                .import(
                    &illustrated_archive(
                        "scripted-art",
                        r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#,
                    ),
                    &Config::default(),
                )
                .is_err()
        );
        let legacy: ModuleManifest = toml::from_str(
            "format = 1\nid = \"legacy-art\"\nname = \"Legacy art\"\nversion = \"1\"\nsurfaces = [\"bar\"]\nview = \"view.js\"\nillustration = \"illustration.svg\"\n",
        )
        .unwrap();
        assert!(validate_manifest(&legacy, &BTreeSet::new()).is_err());
        assert!(library.snapshot().unwrap().modules.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_reserved_ids_extra_files_and_unsafe_css() {
        let root = temp_root("reject");
        fs::create_dir_all(root.join(".keep")).unwrap();
        let library = ModuleLibrary::open_or_create(root.clone(), ["cpu".to_owned()]).unwrap();
        assert!(root.join(".keep").is_dir());
        assert!(
            library
                .import(&archive("cpu", &[]), &Config::default())
                .is_err()
        );
        assert!(
            library
                .import(
                    &archive("tides", &[("extra.js", "() => {}")]),
                    &Config::default()
                )
                .is_err()
        );
        let mut unsafe_archive = archive("remote-tides", &[]);
        let decoded = BASE64_STANDARD
            .decode(&unsafe_archive.archive_base64)
            .unwrap();
        let mut source = ZipArchive::new(Cursor::new(decoded)).unwrap();
        let mut files = Vec::new();
        for index in 0..source.len() {
            let mut entry = source.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut body = String::new();
            entry.read_to_string(&mut body).unwrap();
            if name == "module.css" {
                body = "@import 'https://example.test/module.css';".to_owned();
            }
            files.push((name, body));
        }
        let mut bytes = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut bytes);
            for (name, body) in files {
                zip.start_file(name, SimpleFileOptions::default()).unwrap();
                zip.write_all(body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        unsafe_archive.archive_base64 = BASE64_STANDARD.encode(bytes.into_inner());
        assert!(library.import(&unsafe_archive, &Config::default()).is_err());
        let cross_surface: ModuleManifest = toml::from_str(
            "format = 1\nid = \"cross-surface\"\nname = \"Cross surface\"\nversion = \"1\"\nsurfaces = [\"bar\", \"dock\"]\ntopics = [\"net\"]\nview = \"view.js\"\n",
        )
        .unwrap();
        assert!(validate_manifest(&cross_surface, &BTreeSet::new()).is_err());
        assert!(library.snapshot().unwrap().modules.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn update_replaces_atomically_and_delete_is_usage_guarded() {
        let root = temp_root("update-delete");
        let library = ModuleLibrary::open_or_create(root.clone(), Vec::<String>::new()).unwrap();
        library
            .import(&archive("tides", &[]), &Config::default())
            .unwrap();
        library
            .import(&archive("tides", &[]), &Config::default())
            .unwrap();
        let mut config = Config::default();
        config
            .defaults
            .modules
            .insert("tides".to_owned(), serde_json::Map::new());
        assert!(library.delete("tides", &config).is_err());
        config.defaults.modules.clear();
        assert!(library.delete("tides", &config).unwrap().modules.is_empty());
        assert!(!root.join("tides").exists());
        let _ = fs::remove_dir_all(root);
    }
}
