//! IPC contract of Setups: a whole desktop (Theme, layers, Effects, layout) that can be tried on,
//! shared as a `.gloof-setup` file and remixed. This is its format,
//! which supersedes the `.gloof-layout` and keeps its good parts: screens as roles and
//! never as hardware identities, packages as references with a fallback, one migrator for the
//! configuration fragment, and a core that is the only reader of archives.
//!
//! **Additive** (four Settings methods, no topic) → **no bump** of
//! [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION).
//!
//! The archive is a bounded ZIP with root files only (no directory, no path); Settings never
//! opens one, it hands the bytes to the core (base64, like the Effect archives) and gets back
//! typed results. The types below are the `setup.toml` manifest ([`SetupManifest`]), what the core
//! says about an archive before anything is written ([`SetupAnalysis`]) and the parameters and
//! answers of the four methods ([`method`]). The core reads the TOML with its own parser, turns it
//! into a [`Value`] and calls [`SetupManifest::from_value`], so that the `format` is checked
//! before the shape.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The format of `setup.toml`: what a Setup without the style of an instance is written in. A
/// higher one than [`LATEST_FORMAT`] is refused, with nothing written.
pub const FORMAT: u32 = 1;
/// The format of a Setup that carries the style of an instance ([`SetupManifest::looks`]).
/// An older gloof reads the format first and says "update gloof", instead of refusing a field it does
/// not know. Written only when a Setup has such a style: every other Setup stays in [`FORMAT`] and
/// opens everywhere.
pub const FORMAT_WITH_LOOKS: u32 = 2;
/// The format of a Setup whose layers say where they apply ([`ThemeRef::targets`]): the
/// instances and types a layer is limited to. Written only when a layer has targets, for the same
/// reason as [`FORMAT_WITH_LOOKS`]. A Setup of format 2 (`looks`, the style of an instance written
/// before layers could target one) is still read, and Try on turns it into such a layer.
pub const FORMAT_WITH_TARGETS: u32 = 3;
/// The highest format this build reads.
pub const LATEST_FORMAT: u32 = FORMAT_WITH_TARGETS;

/// Error code of the four methods: the Setup library is unavailable, or an archive is invalid,
/// too new or refused. Malformed params answer `-32602`, like every method.
pub const ERROR_CODE: i64 = -32020;

/// Extension of a Setup file, without the dot.
pub const EXTENSION: &str = "gloof-setup";
/// The manifest, at the root of the archive.
pub const MANIFEST_FILE: &str = "setup.toml";
/// The optional preview image, at the root of the archive.
pub const PREVIEW_FILE: &str = "preview.png";
/// The names an embedded wallpaper can have, at the root of the archive.
pub const WALLPAPER_FILES: [&str; 3] = ["wallpaper.png", "wallpaper.jpg", "wallpaper.webp"];

/// The archive as a whole, in bytes.
pub const MAX_ARCHIVE_BYTES: usize = 8 * 1024 * 1024;
/// `setup.toml`, in bytes.
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// An embedded wallpaper, in bytes.
pub const MAX_WALLPAPER_BYTES: usize = 6 * 1024 * 1024;
/// The preview image, in bytes.
pub const MAX_PREVIEW_BYTES: usize = 512 * 1024;
/// The longest `archive_base64` a call may carry: the archive, 4/3 of it, plus the padding.
pub const MAX_ARCHIVE_BASE64_LEN: usize = MAX_ARCHIVE_BYTES.div_ceil(3) * 4;

/// Longest id (a Setup, a Theme, an Effect, a screen), like every package id of gloof.
pub const MAX_ID_LEN: usize = 64;
/// Longest name, author, title or credit, in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// Longest description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 400;
/// Longest version text.
pub const MAX_VERSION_LEN: usize = 32;
/// Longest wallpaper address.
pub const MAX_URL_LEN: usize = 2048;
/// Most layers, Effects, screens, surfaces and instance styles a manifest declares.
pub const MAX_LAYERS: usize = 32;
/// Most targets a layer of a manifest names.
pub const MAX_TARGETS: usize = 16;
pub const MAX_EFFECTS: usize = 64;
pub const MAX_SCREENS: usize = 16;
pub const MAX_SURFACES: usize = 16;
/// The serialized size of the JSON parts of one Effect or of the desktop fragment, in bytes.
pub const MAX_EFFECT_BYTES: usize = 16 * 1024;
pub const MAX_DESKTOP_BYTES: usize = 192 * 1024;

/// The `.gloof-theme` file of an embedded Theme, at the root of the archive.
pub fn theme_file(id: &str) -> String {
    format!("{id}.gloof-theme")
}

/// The `.gloof-effect` file of an embedded Effect, at the root of the archive.
pub fn effect_file(id: &str) -> String {
    format!("{id}.gloof-effect")
}

/// UI-to-core commands, Settings role only. The names are also in
/// [`settings::method`](crate::settings::method) with the others.
pub mod method {
    /// What an archive holds, and what importing it would do. Writes nothing:
    /// [`InspectParams`](super::InspectParams) gives [`InspectResult`](super::InspectResult).
    pub const INSPECT: &str = crate::settings::method::SETUP_INSPECT;
    /// Keeps an archive in the library and installs the Themes and Effects it embeds:
    /// [`ImportParams`](super::ImportParams) gives [`ImportResult`](super::ImportResult). It does
    /// not change the desktop: that is Try on, a draft.
    pub const IMPORT: &str = crate::settings::method::SETUP_IMPORT;
    /// The saved desktop (or a Setup of the library) as a `.gloof-setup` archive:
    /// [`ExportParams`](super::ExportParams) gives [`ExportResult`](super::ExportResult).
    pub const EXPORT: &str = crate::settings::method::SETUP_EXPORT;
    /// Removes a Setup from the library: [`DeleteParams`](super::DeleteParams) gives
    /// [`DeleteResult`](super::DeleteResult). Themes and Effects it installed stay.
    pub const DELETE: &str = crate::settings::method::SETUP_DELETE;
}

// ---------------------------------------------------------------------------------------------
// The manifest
// ---------------------------------------------------------------------------------------------

/// Why a manifest was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupError {
    /// `format` is missing or not a whole number, or the manifest is not a table.
    Malformed(String),
    /// `format` is a number this build does not read. A newer one comes from a newer gloof.
    UnsupportedFormat { found: u64 },
    /// A field breaks a rule: `field` is its path in the manifest.
    Invalid { field: String, reason: String },
}

impl fmt::Display for SetupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(reason) => write!(formatter, "this Setup cannot be read: {reason}"),
            Self::UnsupportedFormat { found } if *found > u64::from(LATEST_FORMAT) => write!(
                formatter,
                "this Setup uses format {found}, which this gloof does not read (it reads {LATEST_FORMAT}); \
                 update gloof to open it"
            ),
            Self::UnsupportedFormat { found } => {
                write!(formatter, "this Setup uses an unknown format ({found})")
            }
            Self::Invalid { field, reason } => {
                write!(formatter, "this Setup is not valid: {field} {reason}")
            }
        }
    }
}

impl std::error::Error for SetupError {}

fn invalid(field: &str, reason: &str) -> SetupError {
    SetupError::Invalid {
        field: field.to_owned(),
        reason: reason.to_owned(),
    }
}

/// `setup.toml`: the envelope of a Setup. It is **strict**: a field this build does not know is
/// refused, like in `module.toml`. The pieces that come from elsewhere (`desktop`, the Effect
/// scopes and parameters) are opaque JSON here and are validated by their own authority in the
/// core: the configuration migrator and validator, the Effect library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupManifest {
    /// [`FORMAT`], or [`FORMAT_WITH_LOOKS`] when `looks` is not empty.
    pub format: u32,
    /// The identity in the library: `[a-z][a-z0-9-]{0,63}`.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The version of this Setup: dot-separated numbers, such as `1.2.0`.
    pub version: String,
    /// The Setup this one was made from, kept so that `Remix of … by …` can be said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remix_of: Option<RemixOf>,
    #[serde(default, skip_serializing_if = "Requires::is_empty")]
    pub requires: Requires,
    #[serde(default, skip_serializing_if = "SetupTheme::is_empty")]
    pub theme: SetupTheme,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<SetupEffect>,
    /// The layout. Without it a Setup changes the look only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<Desktop>,
    /// The logical screens `desktop` refers to; never a hardware identity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screens: Vec<Screen>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<Wallpaper>,
    /// The style of the instances the layout names: a Surface of `desktop` points at one
    /// by `look = "<id>"`. Without the layout a style means nothing, and Try on without it applies
    /// none. Format [`FORMAT_WITH_LOOKS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<SetupLook>,
}

/// The style of one instance of a Setup: the values of its layer, by registry identifier. The `id` is
/// only a label inside the archive that the Surfaces of `desktop` point at; installing a Setup gives
/// each layer an identifier of its own, so that two installs, or a Setup and the desktop it came
/// from, never share one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupLook {
    pub id: String,
    pub values: std::collections::BTreeMap<String, String>,
}

/// The Setup a Setup was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemixOf {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

/// What the Setup needs from the application that opens it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requires {
    /// The oldest gloof that understands it, such as `0.9.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gloof: Option<String>,
    /// The version of the configuration schema `desktop` is written in. Required with `desktop`;
    /// the fragment goes through the migrator from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<u32>,
}

impl Requires {
    fn is_empty(&self) -> bool {
        self.gloof.is_none() && self.config.is_none()
    }
}

/// The Theme of a Setup: the base and the layers over it, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupTheme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<ThemeRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<ThemeRef>,
}

impl SetupTheme {
    fn is_empty(&self) -> bool {
        self.base.is_none() && self.layers.is_empty()
    }
}

/// A Theme or a layer, by identity. A built-in one is only named; one the author made is
/// `embedded`, as `<id>.gloof-theme` at the root of the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeRef {
    pub id: String,
    /// The version seen when the Setup was made. A different installed version is no failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub embedded: bool,
    /// What a base does when neither the archive nor the library has it. A missing layer is just
    /// left out.
    #[serde(default, skip_serializing_if = "ThemeFallback::is_default")]
    pub fallback: ThemeFallback,
    /// For a layer: the instances (`dock-right`) and types (`dock`, `bar`) it is limited to; none
    /// means everywhere. A name the layout does not have is simply not reached. Format
    /// [`FORMAT_WITH_TARGETS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// What a missing base Theme becomes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeFallback {
    /// The active Theme stays.
    #[default]
    Keep,
    /// The Theme gloof ships by default.
    Bundled,
}

impl ThemeFallback {
    fn is_default(&self) -> bool {
        *self == Self::Keep
    }
}

/// The assignment of an Effect, as `library.toml` keeps it: the manifest names
/// the Effect, its state, scope, parameters and per-surface overrides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupEffect {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// As `<id>.gloof-effect` at the root of the archive.
    #[serde(default, skip_serializing_if = "is_false")]
    pub embedded: bool,
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// `{ kind = "all_docks" }`, `{ kind = "surfaces", ids = [...] }`… as the library writes it;
    /// the Effect library validates it.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub scope: Map<String, Value>,
    /// The common parameters.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
    /// One entry per surface name: `{ enabled?, parameters? }`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub overrides: Map<String, Value>,
}

fn enabled() -> bool {
    true
}

/// The layout: a fragment of `gloof.toml` at the version `requires.config`, as JSON. It is
/// applied as a draft, replacing the Surfaces, never merged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Desktop {
    /// The `[[surface]]` tables. Each names its screen by `screen` (an id of
    /// [`SetupManifest::screens`]), never by `monitor`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<Map<String, Value>>,
    /// `[defaults.bar]`, `[defaults.dock]`, `[defaults.modules.<type>]`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub defaults: Map<String, Value>,
}

/// A logical screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    /// What `desktop` calls it, such as `main`, `side`.
    pub id: String,
    pub role: ScreenRole,
    /// For `ordinal` only: which non-primary screen, from `1`, left to right then top to bottom
    /// on the virtual desktop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u8>,
    /// Indicative only; it helps the match and identifies nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<ScreenHint>,
}

/// How a screen is found on the machine that opens the Setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenRole {
    /// The primary screen of Windows.
    Primary,
    /// The n-th screen that is not the primary one ([`Screen::index`]).
    Ordinal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenHint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<Orientation>,
    /// The width in physical pixels the author's screen had at least.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    Landscape,
    Portrait,
}

/// The wallpaper of the Setup, as a reference. gloof never changes the Windows wallpaper on its
/// own: Try on leaves it, and `Use its wallpaper` is a separate, explicit step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wallpaper {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
    /// Where to find it: `https://` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// One of [`WALLPAPER_FILES`], when the author chose to embed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_file: Option<String>,
}

/// Whether `target` can name an instance or a type: the slug of a Surface name.
pub fn is_valid_target(target: &str) -> bool {
    if let Some(ty) = target.strip_prefix("type:") {
        return matches!(ty, "bar" | "dock");
    }
    target.len() <= MAX_ID_LEN
        && target.starts_with(|first: char| first.is_ascii_lowercase() || first.is_ascii_digit())
        && target.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
}

/// Whether `id` is an id of gloof's packages and Setups: `[a-z][a-z0-9-]{0,63}`.
pub fn is_valid_id(id: &str) -> bool {
    id.len() <= MAX_ID_LEN
        && id.starts_with(|first: char| first.is_ascii_lowercase())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Whether `version` is dot-separated numbers (`1`, `1.2`, `1.2.0`), at most
/// [`MAX_VERSION_LEN`] bytes, each part up to 9 digits.
pub fn is_valid_version(version: &str) -> bool {
    version.len() <= MAX_VERSION_LEN
        && !version.is_empty()
        && version.split('.').all(|part| {
            (1..=9).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Whether `text` is a path of this machine: a drive (`C:\`, `C:/`), a network share (`\\`),
/// an environment variable (`%NAME%`) or a `file:` address. None of it may leave the computer in
/// a Setup, and none of it may be taken from one.
pub fn is_local_path_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let variable = text.find('%').is_some_and(|start| {
        text[start + 1..]
            .find('%')
            .is_some_and(|length| length > 0 && !text[start + 1..start + 1 + length].contains(' '))
    });
    drive
        || text.starts_with("\\\\")
        || variable
        || text
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
}

/// A hardware identity of a screen: the `edid:` target, a GDI `\\.\DISPLAYn` name.
pub fn is_screen_identity_text(text: &str) -> bool {
    text.get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("edid:"))
        || text.starts_with("\\\\.\\")
}

fn text_ok(text: &str, max_chars: usize) -> bool {
    let length = text.chars().count();
    length >= 1 && length <= max_chars && !text.chars().any(char::is_control) && text.trim() == text
}

fn json_len(value: &impl Serialize) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len())
}

/// Calls `visit` on every string of `value`, keys included.
fn each_string(value: &Value, visit: &mut impl FnMut(&str)) {
    match value {
        Value::String(text) => visit(text),
        Value::Array(items) => items.iter().for_each(|item| each_string(item, visit)),
        Value::Object(fields) => {
            for (key, item) in fields {
                visit(key);
                each_string(item, visit);
            }
        }
        _ => {}
    }
}

impl SetupManifest {
    /// Reads a manifest the core parsed from `setup.toml`. The `format` is looked at first, so
    /// that a Setup of a newer gloof is told as such and not as a pile of unknown fields.
    pub fn from_value(value: &Value) -> Result<Self, SetupError> {
        let table = value
            .as_object()
            .ok_or_else(|| SetupError::Malformed("the manifest is not a table".to_owned()))?;
        match table.get("format") {
            None => return Err(SetupError::Malformed("format is missing".to_owned())),
            Some(format) => match format.as_u64() {
                Some(found) if (u64::from(FORMAT)..=u64::from(LATEST_FORMAT)).contains(&found) => {}
                Some(found) => return Err(SetupError::UnsupportedFormat { found }),
                None => {
                    return Err(SetupError::Malformed(
                        "format must be a whole number".to_owned(),
                    ));
                }
            },
        }
        let manifest: Self = serde_json::from_value(value.clone()).map_err(|error| {
            let mut reason = error.to_string();
            reason.truncate(reason.floor_char_boundary(200));
            SetupError::Malformed(reason)
        })?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// The rules the format sets, whoever built the value. Does not look at the archive (its
    /// files, their sizes, the packages) nor at what the opaque parts mean: the core does.
    pub fn validate(&self) -> Result<(), SetupError> {
        if !(FORMAT..=LATEST_FORMAT).contains(&self.format) {
            return Err(SetupError::UnsupportedFormat {
                found: u64::from(self.format),
            });
        }
        if !self.looks.is_empty() && self.format < FORMAT_WITH_LOOKS {
            return Err(invalid(
                "looks",
                "need format 2: an older gloof would not know them",
            ));
        }
        if !is_valid_id(&self.id) {
            return Err(invalid(
                "id",
                "must be 1 to 64 lowercase letters, digits or -",
            ));
        }
        let optional_text = |field: &str, text: &Option<String>, max| match text {
            Some(text) if !text_ok(text, max) => {
                Err(invalid(field, "must be one short line of text"))
            }
            _ => Ok(()),
        };
        if !text_ok(&self.name, MAX_NAME_CHARS) {
            return Err(invalid("name", "must be one short line of text"));
        }
        optional_text("author", &self.author, MAX_NAME_CHARS)?;
        if let Some(text) = &self.description {
            // The description may run over several lines.
            let ok = !text.trim().is_empty()
                && text.chars().count() <= MAX_DESCRIPTION_CHARS
                && !text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t'));
            if !ok {
                return Err(invalid("description", "must be short text"));
            }
        }
        if !is_valid_version(&self.version) {
            return Err(invalid(
                "version",
                "must be numbers separated by dots, such as 1.0.0",
            ));
        }
        if let Some(remix) = &self.remix_of {
            if !is_valid_id(&remix.id) {
                return Err(invalid("remix_of.id", "must be a Setup id"));
            }
            if !text_ok(&remix.name, MAX_NAME_CHARS) {
                return Err(invalid("remix_of.name", "must be one short line of text"));
            }
            optional_text("remix_of.author", &remix.author, MAX_NAME_CHARS)?;
        }
        if let Some(gloof) = &self.requires.gloof
            && !is_valid_version(gloof)
        {
            return Err(invalid("requires.gloof", "must be a version such as 0.9.0"));
        }
        if self.requires.config == Some(0) {
            return Err(invalid(
                "requires.config",
                "must be a configuration version",
            ));
        }
        self.validate_packages()?;
        self.validate_desktop()?;
        self.validate_looks()?;
        self.validate_wallpaper()
    }

    /// The styles of the instances: each one is used by a Surface of the layout, a Surface points at
    /// a declared one, and its keys are those of the type of the Surface (the core checks them
    /// against the registry).
    fn validate_looks(&self) -> Result<(), SetupError> {
        if self.looks.is_empty() {
            if self
                .desktop
                .iter()
                .flat_map(|desktop| &desktop.surfaces)
                .any(|surface| surface.contains_key("look"))
            {
                return Err(invalid(
                    "desktop.surfaces",
                    "points at a style the Setup does not carry",
                ));
            }
            return Ok(());
        }
        let Some(desktop) = &self.desktop else {
            return Err(invalid("looks", "need a layout to point at them"));
        };
        if self.looks.len() > MAX_SURFACES {
            return Err(invalid("looks", "has too many styles"));
        }
        let mut declared = BTreeSet::new();
        for look in &self.looks {
            if !is_valid_id(&look.id) || !declared.insert(look.id.as_str()) {
                return Err(invalid("looks", "needs a distinct id for each style"));
            }
            if look.values.is_empty() {
                return Err(invalid("looks", "has a style with no value"));
            }
            if json_len(&look.values) > MAX_EFFECT_BYTES {
                return Err(invalid("looks", "has a style that is too large"));
            }
            let mut leaks = false;
            for (key, value) in &look.values {
                leaks |= is_local_path_text(value) || is_screen_identity_text(value);
                if !(key.starts_with("bar.") || key.starts_with("dock.")) {
                    return Err(invalid(
                        "looks",
                        "styles an instance with something other than `bar.*` or `dock.*`",
                    ));
                }
            }
            if leaks {
                return Err(invalid(
                    "looks",
                    "holds a path or a screen identity of a machine",
                ));
            }
        }
        let mut used = BTreeSet::new();
        for surface in &desktop.surfaces {
            let Some(look) = surface.get("look") else {
                continue;
            };
            let Some(id) = look.as_str().filter(|id| declared.contains(id)) else {
                return Err(invalid(
                    "desktop.surfaces",
                    "points at a style the Setup does not carry",
                ));
            };
            // One layer per instance: two Surfaces never share a style.
            if !used.insert(id) {
                return Err(invalid(
                    "desktop.surfaces",
                    "shares a style between Surfaces",
                ));
            }
            let own = match surface.get("type").and_then(Value::as_str) {
                Some("bar") => "bar.",
                Some("dock") => "dock.",
                _ => return Err(invalid("desktop.surfaces", "needs a type to carry a style")),
            };
            let values = self
                .looks
                .iter()
                .find(|look| look.id == id)
                .map(|look| &look.values);
            if values.is_some_and(|values| values.keys().any(|key| !key.starts_with(own))) {
                return Err(invalid(
                    "looks",
                    "styles a Surface with the settings of the other type",
                ));
            }
        }
        if used.len() != self.looks.len() {
            return Err(invalid("looks", "carries a style that no Surface uses"));
        }
        Ok(())
    }

    fn validate_packages(&self) -> Result<(), SetupError> {
        let theme_ref = |field: &str, theme: &ThemeRef| {
            if !is_valid_id(&theme.id) {
                return Err(invalid(field, "must name a Theme by its id"));
            }
            match &theme.version {
                Some(version) if !is_valid_version(version) => {
                    Err(invalid(field, "has a version that is not a version"))
                }
                _ => Ok(()),
            }
        };
        if let Some(base) = &self.theme.base {
            theme_ref("theme.base", base)?;
            if !base.targets.is_empty() {
                return Err(invalid("theme.base", "is a base Theme: it has no targets"));
            }
        }
        if self.theme.layers.len() > MAX_LAYERS {
            return Err(invalid("theme.layers", "has too many layers"));
        }
        let mut seen = BTreeSet::new();
        for layer in &self.theme.layers {
            theme_ref("theme.layers", layer)?;
            if !seen.insert(layer.id.as_str()) {
                return Err(invalid("theme.layers", "names a layer twice"));
            }
            if !layer.targets.is_empty() {
                if self.format < FORMAT_WITH_TARGETS {
                    return Err(invalid(
                        "theme.layers",
                        "need format 3 to say where they apply: an older gloof would not know it",
                    ));
                }
                let distinct: BTreeSet<&str> = layer.targets.iter().map(String::as_str).collect();
                if layer.targets.len() > MAX_TARGETS
                    || distinct.len() != layer.targets.len()
                    || !layer.targets.iter().all(|target| is_valid_target(target))
                {
                    return Err(invalid(
                        "theme.layers",
                        "has targets that are not distinct instance or type names",
                    ));
                }
            }
        }
        if self.effects.len() > MAX_EFFECTS {
            return Err(invalid("effects", "has too many Effects"));
        }
        let mut seen = BTreeSet::new();
        for effect in &self.effects {
            if !is_valid_id(&effect.id) {
                return Err(invalid("effects", "names an Effect that is not an id"));
            }
            if !seen.insert(effect.id.as_str()) {
                return Err(invalid("effects", "assigns an Effect twice"));
            }
            if let Some(version) = &effect.version
                && !is_valid_version(version)
            {
                return Err(invalid("effects", "has a version that is not a version"));
            }
            if json_len(&(&effect.scope, &effect.params, &effect.overrides)) > MAX_EFFECT_BYTES {
                return Err(invalid("effects", "has an assignment that is too large"));
            }
            let mut leaks = false;
            for part in [&effect.scope, &effect.params, &effect.overrides] {
                each_string(&Value::Object(part.clone()), &mut |text| {
                    leaks |= is_local_path_text(text) || is_screen_identity_text(text);
                });
            }
            if leaks {
                return Err(invalid(
                    "effects",
                    "holds a path or a screen identity of a machine",
                ));
            }
        }
        Ok(())
    }

    fn validate_desktop(&self) -> Result<(), SetupError> {
        if self.screens.len() > MAX_SCREENS {
            return Err(invalid("screens", "has too many screens"));
        }
        let mut ids = BTreeSet::new();
        let mut ordinals = BTreeSet::new();
        for screen in &self.screens {
            if !is_valid_id(&screen.id) || !ids.insert(screen.id.as_str()) {
                return Err(invalid("screens", "needs a distinct id for each screen"));
            }
            match (screen.role, screen.index) {
                (ScreenRole::Primary, None) => {}
                (ScreenRole::Primary, Some(_)) => {
                    return Err(invalid("screens", "gives an index to the primary screen"));
                }
                (ScreenRole::Ordinal, Some(index)) if (1..=15).contains(&index) => {
                    if !ordinals.insert(index) {
                        return Err(invalid("screens", "names the same ordinal screen twice"));
                    }
                }
                (ScreenRole::Ordinal, _) => {
                    return Err(invalid(
                        "screens",
                        "needs an index from 1 for an ordinal screen",
                    ));
                }
            }
        }
        if self
            .screens
            .iter()
            .filter(|screen| screen.role == ScreenRole::Primary)
            .count()
            > 1
        {
            return Err(invalid("screens", "has more than one primary screen"));
        }
        let Some(desktop) = &self.desktop else {
            if !self.screens.is_empty() {
                return Err(invalid("screens", "is given without a desktop"));
            }
            return Ok(());
        };
        if self.requires.config.is_none() {
            return Err(invalid("requires.config", "is needed with a desktop"));
        }
        if desktop.surfaces.len() > MAX_SURFACES {
            return Err(invalid("desktop.surfaces", "has too many Surfaces"));
        }
        if json_len(desktop) > MAX_DESKTOP_BYTES {
            return Err(invalid("desktop", "is too large"));
        }
        for surface in &desktop.surfaces {
            if surface.contains_key("monitor") {
                return Err(invalid(
                    "desktop.surfaces",
                    "names a monitor; a Setup names a screen of its own",
                ));
            }
            match surface.get("screen") {
                None => {}
                Some(Value::String(screen)) if ids.contains(screen.as_str()) => {}
                Some(_) => {
                    return Err(invalid(
                        "desktop.surfaces",
                        "names a screen that screens does not declare",
                    ));
                }
            }
        }
        let mut leaks = false;
        each_string(
            &serde_json::to_value(desktop).unwrap_or(Value::Null),
            &mut |text| {
                leaks |= is_local_path_text(text) || is_screen_identity_text(text);
            },
        );
        if leaks {
            return Err(invalid(
                "desktop",
                "holds a path or a screen identity of a machine",
            ));
        }
        Ok(())
    }

    fn validate_wallpaper(&self) -> Result<(), SetupError> {
        let Some(wallpaper) = &self.wallpaper else {
            return Ok(());
        };
        for (field, text) in [("title", &wallpaper.title), ("credit", &wallpaper.credit)] {
            if text
                .as_deref()
                .is_some_and(|text| !text_ok(text, MAX_NAME_CHARS))
            {
                return Err(invalid(
                    &format!("wallpaper.{field}"),
                    "must be one short line of text",
                ));
            }
        }
        if let Some(url) = &wallpaper.url {
            let ok = url.len() <= MAX_URL_LEN
                && url.starts_with("https://")
                && url.len() > "https://".len()
                && !url.chars().any(|c| c.is_control() || c.is_whitespace());
            if !ok {
                return Err(invalid("wallpaper.url", "must be an https:// address"));
            }
        }
        if let Some(file) = &wallpaper.embedded_file
            && !WALLPAPER_FILES.contains(&file.as_str())
        {
            return Err(invalid(
                "wallpaper.embedded_file",
                "must be wallpaper.png, wallpaper.jpg or wallpaper.webp",
            ));
        }
        Ok(())
    }

    /// The files at the root of the archive this manifest expects besides `setup.toml`: the
    /// embedded Themes and Effects and the wallpaper. Nothing else may be there, apart from
    /// [`PREVIEW_FILE`].
    pub fn expected_files(&self) -> Vec<String> {
        let themes = self
            .theme
            .base
            .iter()
            .chain(&self.theme.layers)
            .filter(|theme| theme.embedded)
            .map(|theme| theme_file(&theme.id));
        let effects = self
            .effects
            .iter()
            .filter(|effect| effect.embedded)
            .map(|effect| effect_file(&effect.id));
        let wallpaper = self
            .wallpaper
            .iter()
            .filter_map(|wallpaper| wallpaper.embedded_file.clone());
        themes.chain(effects).chain(wallpaper).collect()
    }
}

// ---------------------------------------------------------------------------------------------
// What the core says about an archive
// ---------------------------------------------------------------------------------------------

/// The kind of a package a Setup refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    /// A base Theme.
    Theme,
    /// A Theme layer.
    Layer,
    Effect,
}

/// Where the core found a package, in the order it looks: the archive, the library, the ones
/// gloof ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageSource {
    /// Embedded in the archive; importing installs it, labelled `from Setup <name>`.
    Embedded,
    /// Already installed with that id. A different version is kept as is.
    Installed,
    /// Shipped with gloof.
    Bundled,
    /// Nowhere: the fallback applies (a base keeps the active Theme or takes the default, a layer
    /// or an Effect is left out). Nothing is ever downloaded.
    Missing,
}

/// One package of the Setup and what becomes of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageStatus {
    pub kind: PackageKind,
    pub id: String,
    /// The version the Setup names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub source: PackageSource,
    /// The version found, when it differs from the one the Setup names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_version: Option<String>,
}

/// What was left out of a Setup, or would be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DroppedKind {
    /// Modules that are not built into gloof: they are code, a Setup never carries them.
    ThirdPartyModules,
    /// Pinned items and groups of the Docks, and the taskbar state.
    PinnedItems,
    /// Values that were paths of the machine.
    LocalPaths,
    /// Values the configuration validator set aside; the rest applies.
    InvalidValues,
    /// Surfaces of a screen that has no counterpart and was not taken over.
    UnmatchedSurfaces,
    /// Effects the library does not have and the archive does not embed.
    MissingEffects,
}

/// A group of things left out, said once with a count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dropped {
    pub kind: DroppedKind,
    pub count: u32,
    /// Names for the sentence (`weather, notes`), at most a few; the count is the whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

/// How the versions compare with this gloof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compatibility {
    /// The configuration version of the Setup's `desktop`; `None` without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_version: Option<u32>,
    /// The configuration version this gloof writes.
    pub current_config_version: u32,
    /// The oldest gloof the Setup asks for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_gloof: Option<String>,
    /// Whether this gloof is at least that version.
    pub gloof_ok: bool,
}

impl Compatibility {
    /// The desktop is written in an older schema and goes through the migrator.
    pub fn migrates(&self) -> bool {
        self.config_version
            .is_some_and(|version| version < self.current_config_version)
    }

    /// The Setup can be imported: its schema is not newer and gloof is recent enough.
    pub fn importable(&self) -> bool {
        self.gloof_ok
            && self
                .config_version
                .is_none_or(|version| version <= self.current_config_version)
    }
}

/// The counterpart of a logical screen on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenMatch {
    /// The id of the logical screen of the manifest.
    pub screen: String,
    pub role: ScreenRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u8>,
    /// The proposed monitor, as a `value` of the `monitors` of the snapshot. `None`: no
    /// counterpart, the Surfaces of that screen fall back to the primary one (the Setup says so).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// The names of the Surfaces concerned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<String>,
}

/// An embedded wallpaper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddedWallpaper {
    pub file: String,
    pub bytes: u64,
}

/// The same identity already in the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledSetup {
    pub version: String,
    /// Whether it is the very same manifest: importing changes nothing.
    pub identical: bool,
}

/// What an archive holds and what importing it would do. Nothing is written to answer it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetupAnalysis {
    /// The manifest as the core understood it, normalized.
    pub manifest: SetupManifest,
    #[serde(default)]
    pub packages: Vec<PackageStatus>,
    #[serde(default)]
    pub dropped: Vec<Dropped>,
    pub compatibility: Compatibility,
    /// One entry per logical screen, with the match the core proposes.
    #[serde(default)]
    pub screens: Vec<ScreenMatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_wallpaper: Option<EmbeddedWallpaper>,
    /// Whether the archive has a `preview.png`.
    #[serde(default)]
    pub has_preview: bool,
    /// The Setup of the library with the same id, if any: the choice between updating it and
    /// keeping both ([`Conflict`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<InstalledSetup>,
    /// Sentences for the user that fit no field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl SetupAnalysis {
    /// The packages the Setup needs and nothing provides.
    pub fn missing(&self) -> impl Iterator<Item = &PackageStatus> {
        self.packages
            .iter()
            .filter(|package| package.source == PackageSource::Missing)
    }
}

/// A Setup of the library, as the snapshot (`setups`) and the answers list it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupEntry {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remix_of: Option<RemixOf>,
    /// Shipped with gloof: it cannot be deleted.
    #[serde(default)]
    pub bundled: bool,
    #[serde(default)]
    pub has_preview: bool,
    /// Whether the Setup carries a layout (`Its layout has 2 Docks · Use it too`).
    #[serde(default)]
    pub has_desktop: bool,
    /// Whether it names a wallpaper.
    #[serde(default)]
    pub has_wallpaper: bool,
}

// ---------------------------------------------------------------------------------------------
// The four methods
// ---------------------------------------------------------------------------------------------

/// What to read: an archive Settings holds, or a Setup of the library (bundled ones included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum InspectParams {
    Archive {
        /// Shown in messages only; never a path.
        filename: String,
        archive_base64: String,
    },
    Library {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InspectResult {
    /// `"valid"`.
    pub status: String,
    pub analysis: SetupAnalysis,
}

/// What to do when the library already has that id.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    /// Refuse (`-32020`): the user has not chosen yet.
    #[default]
    Ask,
    /// Replace it; the previous version is kept in the snapshots.
    Update,
    /// Keep both: the import takes a new id (`-2`, `-3`…).
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportParams {
    pub filename: String,
    pub archive_base64: String,
    #[serde(default)]
    pub conflict: Conflict,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportResult {
    /// `"imported"`.
    pub status: String,
    /// The id the Setup has in the library (not the manifest's when `Conflict::Copy` renamed it).
    pub setup_id: String,
    /// The Themes and Effects this import installed, each labelled `from Setup <name>`.
    #[serde(default)]
    pub installed: Vec<PackageStatus>,
    /// What the Setup lacks, so that the sentence can be said again after the import.
    #[serde(default)]
    pub dropped: Vec<Dropped>,
    /// The library after the import.
    pub setups: Vec<SetupEntry>,
    /// The refreshed projections, when the import installed Themes or Effects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Value>,
}

/// The wallpaper part of a share. The core never writes a path of this machine: it writes what
/// the author typed, and reads the file only when `embed` is true.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperShare {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Embed the current Windows wallpaper. Off unless the author ticked it.
    #[serde(default)]
    pub embed: bool,
}

/// Captures the **saved** configuration (the drafts of Settings are not part of it; Settings
/// warns about them) as a Setup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportParams {
    /// The id the new Setup takes in the library, if it is kept; defaults to a slug of `name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The Setup this one is a remix of, if the user made it from an imported Setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remix_of: Option<RemixOf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<WallpaperShare>,
    /// Whether the layout is part of it (the Surfaces and what they hold).
    #[serde(default = "enabled")]
    pub include_desktop: bool,
    /// Also keep the Setup in the library (`Save current as Setup`).
    #[serde(default)]
    pub keep: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportResult {
    /// `"exported"`.
    pub status: String,
    /// A suggestion for the save dialog: `<id>.gloof-setup`, never a path.
    pub filename: String,
    pub archive_base64: String,
    /// What the capture left out, for the sentences of the share sheet.
    #[serde(default)]
    pub left_out: Vec<Dropped>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The library after the export, when `keep` was set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setups: Option<Vec<SetupEntry>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteParams {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteResult {
    /// `"deleted"`.
    pub status: String,
    pub setup_id: String,
    pub setups: Vec<SetupEntry>,
}

/// The `status` of each answer.
pub mod status {
    pub const VALID: &str = "valid";
    pub const IMPORTED: &str = "imported";
    pub const EXPORTED: &str = "exported";
    pub const DELETED: &str = "deleted";
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn full() -> Value {
        json!({
            "format": 1,
            "id": "night-harbor",
            "name": "Night Harbor",
            "author": "Mira",
            "description": "A dark, quiet desktop.\nBar on top.",
            "version": "1.2.0",
            "remix_of": { "id": "harbor", "name": "Harbor", "author": "Joe" },
            "requires": { "gloof": "0.9.0", "config": 12 },
            "theme": {
                "base": { "id": "midnight", "version": "1.4.0", "fallback": "bundled" },
                "layers": [
                    { "id": "glass" },
                    { "id": "harbor-accent", "embedded": true }
                ]
            },
            "effects": [{
                "id": "outline",
                "version": "1.0.0",
                "enabled": true,
                "scope": { "kind": "all_docks" },
                "params": { "width": "3px" },
                "overrides": { "dock-top": { "enabled": false } }
            }],
            "desktop": {
                "surfaces": [
                    { "type": "bar", "name": "top", "screen": "main", "edge": "top" },
                    { "type": "dock", "name": "side-dock", "screen": "side", "edge": "bottom" }
                ],
                "defaults": { "bar": { "thickness": 36 } }
            },
            "screens": [
                { "id": "main", "role": "primary" },
                { "id": "side", "role": "ordinal", "index": 1,
                  "hint": { "orientation": "landscape", "min_width": 1920 } }
            ],
            "wallpaper": {
                "title": "Harbor at dusk",
                "credit": "Photo by Sam",
                "url": "https://example.com/harbor.jpg",
                "embedded_file": "wallpaper.jpg"
            }
        })
    }

    fn minimal() -> Value {
        json!({ "format": 1, "id": "tiny", "name": "Tiny", "version": "1" })
    }

    fn refused(value: &Value) -> SetupError {
        SetupManifest::from_value(value).unwrap_err()
    }

    #[test]
    fn a_full_manifest_round_trips_through_json() {
        let manifest = SetupManifest::from_value(&full()).unwrap();
        assert_eq!(manifest.id, "night-harbor");
        assert_eq!(manifest.theme.layers.len(), 2);
        assert!(manifest.theme.layers[1].embedded);
        assert_eq!(
            manifest.theme.base.as_ref().unwrap().fallback,
            ThemeFallback::Bundled
        );
        assert_eq!(manifest.screens[1].role, ScreenRole::Ordinal);
        let back: Value = serde_json::to_value(&manifest).unwrap();
        assert_eq!(back, full(), "nothing is added, nothing is lost");
        assert_eq!(SetupManifest::from_value(&back).unwrap(), manifest);
        assert_eq!(
            manifest.expected_files(),
            vec!["harbor-accent.gloof-theme", "wallpaper.jpg"]
        );
    }

    #[test]
    fn a_minimal_manifest_reads_and_writes_back_without_noise() {
        let manifest = SetupManifest::from_value(&minimal()).unwrap();
        assert_eq!(serde_json::to_value(&manifest).unwrap(), minimal());
        assert!(manifest.expected_files().is_empty());
    }

    /// A Setup with the layout of two instances and the style of one of them.
    fn with_looks() -> Value {
        let mut value = minimal();
        value["format"] = json!(FORMAT_WITH_LOOKS);
        value["requires"] = json!({ "config": 12 });
        value["desktop"] = json!({ "surfaces": [
            { "type": "dock", "name": "main", "look": "look-aaaaaaaaaaaa" },
            { "type": "bar", "name": "top" }
        ] });
        value["looks"] = json!([
            { "id": "look-aaaaaaaaaaaa", "values": { "dock.background.grain.opacity": "0.5" } }
        ]);
        value
    }

    #[test]
    fn the_style_of_an_instance_travels_with_the_layout_that_points_at_it() {
        let manifest = SetupManifest::from_value(&with_looks()).unwrap();
        assert_eq!(manifest.looks.len(), 1);
        assert_eq!(serde_json::to_value(&manifest).unwrap(), with_looks());
        // A Setup without a style stays in format 1 and has no `looks` key: older builds open it.
        let plain = SetupManifest::from_value(&minimal()).unwrap();
        assert_eq!(plain.format, FORMAT);
        assert!(serde_json::to_value(&plain).unwrap().get("looks").is_none());
    }

    /// A Setup whose second layer is limited to a Dock and a Status bar.
    fn with_targets() -> Value {
        let mut value = minimal();
        value["format"] = json!(FORMAT_WITH_TARGETS);
        value["theme"] = json!({
            "base": { "id": "gloof" },
            "layers": [
                { "id": "glass" },
                { "id": "dock-right", "embedded": true, "targets": ["dock-right", "bar"] }
            ]
        });
        value
    }

    #[test]
    fn a_layer_says_where_it_applies_in_format_three_and_older_formats_still_read() {
        let manifest = SetupManifest::from_value(&with_targets()).unwrap();
        assert!(manifest.theme.layers[0].targets.is_empty());
        assert_eq!(manifest.theme.layers[1].targets, ["dock-right", "bar"]);
        assert_eq!(serde_json::to_value(&manifest).unwrap(), with_targets());
        // Format 2 (`looks`) is read as it was.
        let older = SetupManifest::from_value(&with_looks()).unwrap();
        assert_eq!(older.format, FORMAT_WITH_LOOKS);
        assert_eq!(older.looks.len(), 1);
        // A layer without targets writes no key: a Setup that has none stays readable by older builds.
        let plain = SetupManifest::from_value(&minimal()).unwrap();
        assert!(serde_json::to_value(&plain).unwrap().get("theme").is_none());

        let refused_with = |edit: &dyn Fn(&mut Value)| {
            let mut value = with_targets();
            edit(&mut value);
            refused(&value).to_string()
        };
        // An older format would refuse the field: the format must make it say "update gloof".
        assert!(
            refused_with(&|value| value["format"] = json!(FORMAT_WITH_LOOKS))
                .contains("need format 3")
        );
        assert!(
            refused_with(&|value| value["format"] = json!(LATEST_FORMAT + 1)).contains("format")
        );
        // A base has no targets; a target is a name, once, and not too many of them.
        assert!(
            refused_with(&|value| value["theme"]["base"]["targets"] = json!(["dock"]))
                .contains("no targets")
        );
        for bad in [
            json!(["Dock"]),
            json!(["dock", "dock"]),
            json!(["C:/dock"]),
            json!([""]),
            json!(
                (0..=MAX_TARGETS)
                    .map(|n| format!("dock-{n}"))
                    .collect::<Vec<_>>()
            ),
        ] {
            let reason =
                refused_with(&|value| value["theme"]["layers"][1]["targets"] = bad.clone());
            assert!(reason.contains("targets"), "{bad}: {reason}");
        }
    }

    #[test]
    fn a_style_needs_format_two_a_layout_that_uses_it_and_the_keys_of_its_type() {
        let refused_with = |edit: &dyn Fn(&mut Value)| {
            let mut value = with_looks();
            edit(&mut value);
            refused(&value).to_string()
        };
        // Format 1 says nothing of styles: an older gloof would refuse the field, so the format must
        // be the one that makes it say "update gloof".
        assert!(refused_with(&|value| value["format"] = json!(1)).contains("need format 2"));
        // A style no Surface points at, and a Surface that points at none.
        assert!(
            refused_with(
                &|value| value["desktop"]["surfaces"][0]["look"] = json!("look-bbbbbbbbbbbb")
            )
            .contains("does not carry")
        );
        assert!(
            refused_with(&|value| {
                value["desktop"]["surfaces"][1]["look"] = json!("look-aaaaaaaaaaaa");
            })
            .contains("shares a style")
        );
        assert!(
            refused_with(&|value| {
                value["desktop"]["surfaces"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("look");
            })
            .contains("no Surface uses")
        );
        // The keys of the other type, and of nothing a Surface owns.
        assert!(
            refused_with(&|value| {
                value["looks"][0]["values"] = json!({ "bar.background.grain.opacity": "0.5" });
            })
            .contains("other type")
        );
        assert!(
            refused_with(&|value| {
                value["looks"][0]["values"] = json!({ "palette.primary.500": "#fff" });
            })
            .contains("`bar.*` or `dock.*`")
        );
        // A path of a machine never leaves in a style.
        assert!(
            refused_with(&|value| {
                value["looks"][0]["values"] =
                    json!({ "dock.background.image": "C:/Users/me/a.png" });
            })
            .contains("path")
        );
        // Without a layout a style points at nothing.
        assert!(
            refused_with(&|value| {
                value.as_object_mut().unwrap().remove("desktop");
            })
            .contains("layout")
        );
    }

    #[test]
    fn an_unknown_format_is_refused_before_the_shape_is_looked_at() {
        for found in [0, 4, 7, 4_000_000_000_u64] {
            let mut newer = full();
            newer["format"] = json!(found);
            // Even a manifest of a newer shape is told by its format, not by its fields.
            newer["something_new"] = json!({ "a": 1 });
            assert_eq!(refused(&newer), SetupError::UnsupportedFormat { found });
        }
        let mut newer = minimal();
        newer["format"] = json!(LATEST_FORMAT + 1);
        assert!(refused(&newer).to_string().contains("update gloof"));
        // Missing or of the wrong type.
        for value in [
            json!({ "id": "x", "name": "X", "version": "1" }),
            json!({ "format": "1", "id": "x", "name": "X", "version": "1" }),
            json!({ "format": 1.5, "id": "x", "name": "X", "version": "1" }),
            json!({ "format": -1, "id": "x", "name": "X", "version": "1" }),
            json!([]),
            json!("setup"),
        ] {
            assert!(
                matches!(refused(&value), SetupError::Malformed(_)),
                "{value}"
            );
        }
        // Built by hand with a bad format: the validation says so too.
        let mut manifest = SetupManifest::from_value(&minimal()).unwrap();
        manifest.format = LATEST_FORMAT + 1;
        assert_eq!(
            manifest.validate(),
            Err(SetupError::UnsupportedFormat {
                found: u64::from(LATEST_FORMAT) + 1
            })
        );
    }

    #[test]
    fn the_envelope_is_strict() {
        for (path, extra) in [
            ("", json!({ "mystery": 1 })),
            ("requires", json!({ "mystery": 1 })),
            ("remix_of", json!({ "mystery": 1 })),
            ("wallpaper", json!({ "mystery": 1 })),
        ] {
            let mut value = full();
            let target = if path.is_empty() {
                &mut value
            } else {
                &mut value[path]
            };
            for (key, item) in extra.as_object().unwrap() {
                target[key] = item.clone();
            }
            assert!(
                matches!(refused(&value), SetupError::Malformed(_)),
                "{path}"
            );
        }
        // A reason never runs long.
        let mut value = minimal();
        value["x".repeat(500)] = json!(1);
        let SetupError::Malformed(reason) = refused(&value) else {
            panic!("expected malformed");
        };
        assert!(reason.len() <= 200);
    }

    #[test]
    fn identities_versions_and_texts_are_bounded() {
        let with = |field: &str, value: Value| {
            let mut manifest = full();
            manifest[field] = value;
            manifest
        };
        for (field, value) in [
            ("id", json!("Night")),
            ("id", json!("-night")),
            ("id", json!("night_harbor")),
            ("id", json!("a".repeat(65))),
            ("id", json!("")),
            ("name", json!("")),
            ("name", json!("two\nlines")),
            ("name", json!(" padded ")),
            ("name", json!("n".repeat(81))),
            ("author", json!("tab\there")),
            ("version", json!("1.2.x")),
            ("version", json!("1..2")),
            ("version", json!("")),
            ("version", json!("1.2.3-beta")),
            ("version", json!("1234567890")),
            ("description", json!("d".repeat(401))),
            ("description", json!("   ")),
            ("requires", json!({ "gloof": "latest" })),
            ("requires", json!({ "config": 0 })),
        ] {
            assert!(
                matches!(
                    SetupManifest::from_value(&with(field, value.clone())),
                    Err(SetupError::Invalid { .. })
                ),
                "{field} {value}"
            );
        }
        assert!(is_valid_id(&"a".repeat(64)) && is_valid_id("a1-b"));
        assert!(is_valid_version("1") && is_valid_version("0.10.200"));
    }

    #[test]
    fn packages_are_referenced_by_id_and_listed_once() {
        let edit = |change: &dyn Fn(&mut Value)| {
            let mut manifest = full();
            change(&mut manifest);
            refused(&manifest)
        };
        assert!(matches!(
            edit(&|m| m["theme"]["base"]["id"] = json!("Midnight")),
            SetupError::Invalid { .. }
        ));
        assert!(matches!(
            edit(&|m| m["theme"]["layers"] = json!([{ "id": "glass" }, { "id": "glass" }])),
            SetupError::Invalid { .. }
        ));
        assert!(matches!(
            edit(&|m| m["theme"]["base"]["fallback"] = json!("anything")),
            SetupError::Malformed(_)
        ));
        assert!(matches!(
            edit(&|m| m["effects"] = json!([{ "id": "outline" }, { "id": "outline" }])),
            SetupError::Invalid { .. }
        ));
        let many: Vec<Value> = (0..=MAX_LAYERS)
            .map(|index| json!({ "id": format!("layer-{index}") }))
            .collect();
        assert!(matches!(
            edit(&|m| m["theme"]["layers"] = json!(many)),
            SetupError::Invalid { .. }
        ));
        let big = "p".repeat(MAX_EFFECT_BYTES);
        assert!(matches!(
            edit(&|m| m["effects"][0]["params"] = json!({ "text": big })),
            SetupError::Invalid { .. }
        ));
    }

    #[test]
    fn no_hardware_identity_and_no_local_path_travels() {
        let edit = |change: &dyn Fn(&mut Value)| {
            let mut manifest = full();
            change(&mut manifest);
            refused(&manifest)
        };
        // A Surface names a screen of the Setup, never a monitor.
        assert!(matches!(
            edit(&|m| m["desktop"]["surfaces"][0]["monitor"] = json!("edid:FAB:1:2")),
            SetupError::Invalid { .. }
        ));
        assert!(matches!(
            edit(&|m| m["desktop"]["surfaces"][0]["screen"] = json!("elsewhere")),
            SetupError::Invalid { .. }
        ));
        assert!(matches!(
            edit(&|m| m["desktop"]["surfaces"][0]["note"] = json!("\\\\.\\DISPLAY2")),
            SetupError::Invalid { .. }
        ));
        for path in [
            "C:\\Users\\mira\\x.exe",
            "d:/tools",
            "\\\\server\\share",
            "%APPDATA%\\gloof",
            "file:///C:/x",
            "FILE:x",
        ] {
            assert!(is_local_path_text(path), "{path}");
            assert!(matches!(
                edit(&|m| m["desktop"]["defaults"]["bar"]["icon"] = json!(path)),
                SetupError::Invalid { .. }
            ));
            assert!(matches!(
                edit(&|m| m["effects"][0]["params"]["image"] = json!(path)),
                SetupError::Invalid { .. }
            ));
        }
        for fine in [
            "50% off",
            "100%",
            "a:b",
            "C:",
            "https://example.com/a",
            "dock-main",
            "%",
        ] {
            assert!(!is_local_path_text(fine), "{fine}");
        }
        assert!(
            is_screen_identity_text("EDID:AAA:1:2") && is_screen_identity_text("\\\\.\\DISPLAY1")
        );
        assert!(!is_screen_identity_text("primary"));
    }

    #[test]
    fn screens_are_roles_and_the_desktop_needs_its_schema() {
        let edit = |change: &dyn Fn(&mut Value)| {
            let mut manifest = full();
            change(&mut manifest);
            refused(&manifest)
        };
        type Edit = Box<dyn Fn(&mut Value)>;
        let cases: Vec<Edit> = vec![
            Box::new(|m| m["screens"][0]["index"] = json!(1)),
            Box::new(|m| {
                m["screens"][1].as_object_mut().unwrap().remove("index");
            }),
            Box::new(|m| m["screens"][1]["index"] = json!(0)),
            Box::new(|m| m["screens"][1]["index"] = json!(16)),
            Box::new(|m| m["screens"][1]["id"] = json!("main")),
            Box::new(|m| m["screens"][1]["role"] = json!("primary")),
            Box::new(|m| m["screens"][1]["role"] = json!("above")),
            Box::new(|m| m["requires"] = json!({ "gloof": "0.9.0" })),
            Box::new(|m| m["desktop"]["surfaces"] = json!(vec![json!({}); MAX_SURFACES + 1])),
        ];
        for change in &cases {
            let error = edit(change.as_ref());
            assert!(
                matches!(error, SetupError::Invalid { .. } | SetupError::Malformed(_)),
                "{error}"
            );
        }
        // Screens without a desktop say nothing.
        let mut value = full();
        value.as_object_mut().unwrap().remove("desktop");
        assert!(matches!(refused(&value), SetupError::Invalid { .. }));
        value.as_object_mut().unwrap().remove("screens");
        assert!(SetupManifest::from_value(&value).is_ok());
        // A Surface with no screen is on the primary one.
        let mut value = full();
        value["desktop"]["surfaces"][0]
            .as_object_mut()
            .unwrap()
            .remove("screen");
        assert!(SetupManifest::from_value(&value).is_ok());
    }

    #[test]
    fn the_wallpaper_is_a_reference() {
        let edit = |change: &dyn Fn(&mut Value)| {
            let mut manifest = full();
            change(&mut manifest);
            refused(&manifest)
        };
        for url in [
            "http://example.com/a.jpg",
            "https://",
            "ftp://example.com/a",
            "https://exa mple.com",
            "javascript:alert(1)",
            "file:///C:/a.jpg",
            "C:\\a.jpg",
        ] {
            assert!(matches!(
                edit(&|m| m["wallpaper"]["url"] = json!(url)),
                SetupError::Invalid { .. }
            ));
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL_LEN));
        assert!(matches!(
            edit(&|m| m["wallpaper"]["url"] = json!(long)),
            SetupError::Invalid { .. }
        ));
        for file in [
            "wallpaper.gif",
            "../wallpaper.png",
            "dir/wallpaper.png",
            "x.png",
        ] {
            assert!(matches!(
                edit(&|m| m["wallpaper"]["embedded_file"] = json!(file)),
                SetupError::Invalid { .. }
            ));
        }
        assert!(matches!(
            edit(&|m| m["wallpaper"]["credit"] = json!("two\nlines")),
            SetupError::Invalid { .. }
        ));
        // Any part may be left out.
        let mut value = minimal();
        value["wallpaper"] = json!({ "title": "Only a title" });
        assert!(SetupManifest::from_value(&value).is_ok());
        value["wallpaper"] = json!({});
        assert!(SetupManifest::from_value(&value).is_ok());
    }

    #[test]
    fn the_limits_fit_one_another() {
        const {
            assert!(
                MAX_MANIFEST_BYTES + MAX_WALLPAPER_BYTES + MAX_PREVIEW_BYTES < MAX_ARCHIVE_BYTES
            );
            assert!(MAX_ARCHIVE_BASE64_LEN.is_multiple_of(4));
            assert!(MAX_ARCHIVE_BASE64_LEN >= MAX_ARCHIVE_BYTES / 3 * 4);
            assert!(MAX_DESKTOP_BYTES < MAX_MANIFEST_BYTES);
        }
        assert_eq!(theme_file("midnight"), "midnight.gloof-theme");
        assert_eq!(effect_file("outline"), "outline.gloof-effect");
        for name in [
            method::INSPECT,
            method::IMPORT,
            method::EXPORT,
            method::DELETE,
        ] {
            assert!(name.starts_with("settings.setup."), "{name}");
        }
    }

    fn analysis() -> SetupAnalysis {
        SetupAnalysis {
            manifest: SetupManifest::from_value(&full()).unwrap(),
            packages: vec![
                PackageStatus {
                    kind: PackageKind::Theme,
                    id: "midnight".into(),
                    version: Some("1.4.0".into()),
                    source: PackageSource::Installed,
                    installed_version: Some("1.5.0".into()),
                },
                PackageStatus {
                    kind: PackageKind::Layer,
                    id: "harbor-accent".into(),
                    version: None,
                    source: PackageSource::Embedded,
                    installed_version: None,
                },
                PackageStatus {
                    kind: PackageKind::Effect,
                    id: "outline".into(),
                    version: Some("1.0.0".into()),
                    source: PackageSource::Missing,
                    installed_version: None,
                },
            ],
            dropped: vec![Dropped {
                kind: DroppedKind::ThirdPartyModules,
                count: 2,
                names: vec!["weather".into(), "notes".into()],
            }],
            compatibility: Compatibility {
                config_version: Some(12),
                current_config_version: 13,
                requires_gloof: Some("0.9.0".into()),
                gloof_ok: true,
            },
            screens: vec![ScreenMatch {
                screen: "side".into(),
                role: ScreenRole::Ordinal,
                index: Some(1),
                monitor: None,
                surfaces: vec!["side-dock".into()],
            }],
            embedded_wallpaper: Some(EmbeddedWallpaper {
                file: "wallpaper.jpg".into(),
                bytes: 1_200_000,
            }),
            has_preview: true,
            installed: Some(InstalledSetup {
                version: "1.0.0".into(),
                identical: false,
            }),
            warnings: vec!["A wallpaper is embedded".into()],
        }
    }

    #[test]
    fn an_analysis_round_trips_and_answers_its_questions() {
        let analysis = analysis();
        let json = serde_json::to_value(&analysis).unwrap();
        assert_eq!(json["packages"][2]["source"], "missing");
        assert_eq!(json["dropped"][0]["kind"], "third_party_modules");
        assert_eq!(json["screens"][0]["role"], "ordinal");
        assert!(
            json["screens"][0].get("monitor").is_none(),
            "no counterpart, no field"
        );
        let back: SetupAnalysis = serde_json::from_value(json).unwrap();
        assert_eq!(back, analysis);
        assert_eq!(
            analysis
                .missing()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["outline"]
        );
        assert!(analysis.compatibility.migrates() && analysis.compatibility.importable());
        let newer = Compatibility {
            config_version: Some(14),
            ..analysis.compatibility.clone()
        };
        assert!(!newer.importable() && !newer.migrates());
        let old_gloof = Compatibility {
            gloof_ok: false,
            ..analysis.compatibility.clone()
        };
        assert!(!old_gloof.importable());
        let look_only = Compatibility {
            config_version: None,
            ..analysis.compatibility
        };
        assert!(look_only.importable() && !look_only.migrates());
    }

    #[test]
    fn the_calls_round_trip_and_older_shapes_still_parse() {
        let archive = InspectParams::Archive {
            filename: "night-harbor.gloof-setup".into(),
            archive_base64: "UEsDBA==".into(),
        };
        let wire = serde_json::to_value(&archive).unwrap();
        assert_eq!(
            wire,
            json!({ "filename": "night-harbor.gloof-setup", "archive_base64": "UEsDBA==" })
        );
        assert_eq!(
            serde_json::from_value::<InspectParams>(wire).unwrap(),
            archive
        );
        let library =
            serde_json::from_value::<InspectParams>(json!({ "id": "night-harbor" })).unwrap();
        assert_eq!(
            library,
            InspectParams::Library {
                id: "night-harbor".into()
            }
        );
        assert!(serde_json::from_value::<InspectParams>(json!({})).is_err());
        assert!(serde_json::from_value::<InspectParams>(json!({ "filename": "x" })).is_err());

        // `conflict` is optional and defaults to asking.
        let import: ImportParams = serde_json::from_value(
            json!({ "filename": "a.gloof-setup", "archive_base64": "UEsDBA==" }),
        )
        .unwrap();
        assert_eq!(import.conflict, Conflict::Ask);
        let import: ImportParams = serde_json::from_value(
            json!({ "filename": "a", "archive_base64": "", "conflict": "copy" }),
        )
        .unwrap();
        assert_eq!(import.conflict, Conflict::Copy);
        assert!(
            serde_json::from_value::<ImportParams>(
                json!({ "filename": "a", "archive_base64": "", "conflict": "overwrite" })
            )
            .is_err()
        );

        // An export asks for little: a name. The layout is part of it unless said otherwise,
        // the wallpaper is not embedded unless ticked, and nothing is kept unless asked.
        let export: ExportParams = serde_json::from_value(json!({ "name": "Mine" })).unwrap();
        assert!(export.include_desktop && !export.keep);
        assert_eq!(export.wallpaper, None);
        let share: WallpaperShare = serde_json::from_value(json!({ "credit": "Sam" })).unwrap();
        assert!(!share.embed);
        let export = ExportParams {
            id: Some("mine".into()),
            name: "Mine".into(),
            author: Some("Mira".into()),
            description: None,
            remix_of: Some(RemixOf {
                id: "harbor".into(),
                name: "Harbor".into(),
                author: Some("Joe".into()),
            }),
            wallpaper: Some(WallpaperShare {
                title: Some("Dusk".into()),
                credit: None,
                url: Some("https://example.com/a.jpg".into()),
                embed: true,
            }),
            include_desktop: false,
            keep: true,
        };
        let wire = serde_json::to_value(&export).unwrap();
        assert_eq!(
            serde_json::from_value::<ExportParams>(wire).unwrap(),
            export
        );

        let entry = SetupEntry {
            id: "night-harbor".into(),
            name: "Night Harbor".into(),
            author: Some("Mira".into()),
            version: "1.2.0".into(),
            description: None,
            remix_of: None,
            bundled: true,
            has_preview: true,
            has_desktop: true,
            has_wallpaper: false,
        };
        let results = [
            serde_json::to_value(InspectResult {
                status: status::VALID.into(),
                analysis: analysis(),
            })
            .unwrap(),
            serde_json::to_value(ImportResult {
                status: status::IMPORTED.into(),
                setup_id: "night-harbor-2".into(),
                installed: analysis().packages[..2].to_vec(),
                dropped: Vec::new(),
                setups: vec![entry.clone()],
                appearance: Some(json!({ "available": true })),
                effects: None,
            })
            .unwrap(),
            serde_json::to_value(ExportResult {
                status: status::EXPORTED.into(),
                filename: "mine.gloof-setup".into(),
                archive_base64: "UEsDBA==".into(),
                left_out: analysis().dropped,
                warnings: Vec::new(),
                setups: None,
            })
            .unwrap(),
            serde_json::to_value(DeleteResult {
                status: status::DELETED.into(),
                setup_id: "night-harbor".into(),
                setups: vec![entry],
            })
            .unwrap(),
        ];
        for (result, status) in results
            .iter()
            .zip(["valid", "imported", "exported", "deleted"])
        {
            assert_eq!(result["status"], status);
        }
        assert!(serde_json::from_value::<InspectResult>(results[0].clone()).is_ok());
        assert!(serde_json::from_value::<ImportResult>(results[1].clone()).is_ok());
        assert!(serde_json::from_value::<ExportResult>(results[2].clone()).is_ok());
        assert!(serde_json::from_value::<DeleteResult>(results[3].clone()).is_ok());
        // A newer core may add fields to an answer: they are ignored, not refused.
        let mut newer = results[3].clone();
        newer["later"] = json!(true);
        assert!(serde_json::from_value::<DeleteResult>(newer).is_ok());
        // An old snapshot entry without the later flags still reads.
        let old: SetupEntry =
            serde_json::from_value(json!({ "id": "a", "name": "A", "version": "1" })).unwrap();
        assert!(!old.bundled && !old.has_preview && !old.has_desktop);
    }
}
