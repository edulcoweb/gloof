//! Installed Effects and their per-surface runtime resolution.
//!
//! Effects are deliberately separate from Themes: a Theme is a structured, id-keyed document
//! (`crate::themes`), while an Effect is an additional, declarative package for a dynamic
//! transformation or visual state, applied after the Theme layer. An Effect is a format 3
//! manifest (`effect.toml`) whose `[values]` map writes registry tokens from its own parameters;
//! it carries no CSS file. The core owns discovery, validation, assignments, conflicts and
//! resolution; a renderer receives only the final typed style.
//!
//! The package formats that shipped CSS (format 1 and 2, `css`/`css_variable`) are gone:
//! such a package on disk is set aside as invalid, and a `.gloof-effect` archive carrying one is
//! refused, both with the same explicit message.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Formatter};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use loof_ipc::{SurfaceId, ToUi};
use loof_style::popup_motion::PresentationKind;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::config::{self, SurfaceKind};
use crate::publisher::Publisher;
use crate::service_supervisor::{ServiceContext, ServiceSupervisor};

const LIBRARY_FORMAT_VERSION: u32 = 1;
/// The Effect that animates how the popup surfaces enter and leave.
const SURFACE_MOTION: &str = "gloof-surface-motion";
/// Format 3 is the only manifest format: `[values]` is a flat
/// `"<registry id>" = "<expression>"` map, no CSS at all — `{effects.<this effect>.<param>}`
/// substitutes that parameter's own resolved value, `{<other id>}` substitutes a live `var(...)`
/// reference to another registry token. Anything older shipped CSS and is refused.
const MIN_MANIFEST_FORMAT_VERSION: u32 = 3;
const MAX_MANIFEST_FORMAT_VERSION: u32 = 3;
/// Why a format 1 or 2 manifest, a `css` key or a `css_variable` parameter is refused.
const LEGACY_CSS_EFFECT_MESSAGE: &str =
    "legacy CSS Effects are no longer supported; this package needs format 3 `[values]`";
const STATE_FILE: &str = "library.toml";
const MANIFEST_FILE: &str = "effect.toml";
const ARCHIVE_EXTENSION: &str = ".gloof-effect";
const MAX_ARCHIVE_BYTES: usize = 1024 * 1024;
const MAX_ARCHIVE_BASE64_BYTES: usize = MAX_ARCHIVE_BYTES.div_ceil(3) * 4;
const MAX_STATE_BYTES: u64 = 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const DEBOUNCE: Duration = Duration::from_millis(120);
static TRANSACTION_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
const BUNDLED_DOCK_ORGANIC_MOTION_ID: &str = "gloof-dock-organic-motion";
#[cfg(test)]
const BUNDLED_SYSTRAY_ORGANIC_DRAG_ID: &str = "gloof-systray-organic-drag";
#[cfg(test)]
const BUNDLED_DOCK_APP_RESPONSE_ID: &str = "gloof-dock-app-response";
#[cfg(test)]
const BUNDLED_SURFACE_MOTION_ID: &str = "gloof-surface-motion";
#[cfg(test)]
const BUNDLED_LIQUID_ID: &str = "gloof-liquid";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EffectTarget {
    Bar,
    Dock,
    NotificationPanel,
    /// The popup surfaces Flyout, Panel and Overlay, all served by the PopupHost, which is
    /// the one surface of kind [`EffectTarget::NotificationPanel`]: an Effect that targets
    /// `surfaces` applies there, and its scope ([`AssignmentScope::Presentations`]) says to which of
    /// the three.
    Surfaces,
}

impl From<SurfaceKind> for EffectTarget {
    fn from(kind: SurfaceKind) -> Self {
        match kind {
            SurfaceKind::Bar => Self::Bar,
            SurfaceKind::Dock => Self::Dock,
        }
    }
}

#[derive(Clone, Copy)]
struct BundledEffectSource {
    manifest: &'static str,
}

const BUNDLED_EFFECTS: &[BundledEffectSource] = &[
    BundledEffectSource {
        manifest: include_str!("../assets/effects/gloof-dock-organic-motion/effect.toml"),
    },
    BundledEffectSource {
        manifest: include_str!("../assets/effects/gloof-systray-organic-drag/effect.toml"),
    },
    BundledEffectSource {
        manifest: include_str!("../assets/effects/gloof-dock-app-response/effect.toml"),
    },
    BundledEffectSource {
        manifest: include_str!("../assets/effects/gloof-surface-motion/effect.toml"),
    },
    BundledEffectSource {
        manifest: include_str!("../assets/effects/gloof-liquid/effect.toml"),
    },
    BundledEffectSource {
        manifest: include_str!("../assets/effects/gloof-weather/effect.toml"),
    },
];

#[derive(Debug)]
pub(crate) enum EffectError {
    Io(std::io::Error),
    Decode(toml::de::Error),
    Encode(toml::ser::Error),
    Invalid(String),
    Conflict(Vec<EffectConflict>),
    Stale { current_revision: String },
}

impl Display for EffectError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Decode(error) => write!(formatter, "{error}"),
            Self::Encode(error) => write!(formatter, "{error}"),
            Self::Invalid(message) => formatter.write_str(message),
            Self::Conflict(conflicts) => {
                write!(formatter, "{} Effect conflict(s)", conflicts.len())?;
                if let Some(first) = conflicts.first() {
                    write!(
                        formatter,
                        "; `{}` and `{}` both own `{}` on {}",
                        first.first_effect,
                        first.second_effect,
                        first.zone,
                        first.place()
                    )?;
                }
                Ok(())
            }
            Self::Stale { current_revision } => {
                write!(formatter, "Effect library changed ({current_revision})")
            }
        }
    }
}

impl std::error::Error for EffectError {}

impl From<std::io::Error> for EffectError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<toml::de::Error> for EffectError {
    fn from(value: toml::de::Error) -> Self {
        Self::Decode(value)
    }
}

impl From<toml::ser::Error> for EffectError {
    fn from(value: toml::ser::Error) -> Self {
        Self::Encode(value)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct EffectProvenance {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub(crate) enum ParameterValue {
    Boolean(bool),
    Number(f64),
    Text(String),
    Theme(ThemeTokenReference),
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ThemeTokenReference {
    pub theme: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ParameterKind {
    Boolean,
    Number,
    Color,
    Length,
    Radius,
    Blur,
    BorderWidth,
    MaterialOpacity,
    BorderOpacity,
    ShadowOpacity,
    /// A closed choice among the manifest's own `values` (lowercase keywords): the chosen keyword
    /// is written as is, a bare CSS identifier, into the Effect's `[values]`.
    Choice,
}

impl ParameterKind {
    /// The registry `effect_kind` string (`KNOWN_EFFECT_KINDS` in `loof-registry/build.rs`) this
    /// variant corresponds to — the inverse mapping `theme_token_registry` needs to read a Theme
    /// param's declared `effect_kind` back into a `ParameterKind` (replaces
    /// the pre-registry schema's per-token `effect_kind` field).
    fn from_effect_kind(value: &str) -> Option<Self> {
        match value {
            "number" => Some(Self::Number),
            "color" => Some(Self::Color),
            "length" => Some(Self::Length),
            "radius" => Some(Self::Radius),
            "blur" => Some(Self::Blur),
            "border_width" => Some(Self::BorderWidth),
            "material_opacity" => Some(Self::MaterialOpacity),
            "border_opacity" => Some(Self::BorderOpacity),
            "shadow_opacity" => Some(Self::ShadowOpacity),
            _ => None,
        }
    }

    fn is_numeric(self) -> bool {
        matches!(
            self,
            Self::Number | Self::MaterialOpacity | Self::BorderOpacity | Self::ShadowOpacity
        )
    }

    fn is_length(self) -> bool {
        matches!(
            self,
            Self::Length | Self::Radius | Self::Blur | Self::BorderWidth
        )
    }

    fn supports_theme(self) -> bool {
        matches!(
            self,
            Self::Color
                | Self::Radius
                | Self::Blur
                | Self::BorderWidth
                | Self::MaterialOpacity
                | Self::BorderOpacity
                | Self::ShadowOpacity
        )
    }
}

#[derive(Clone, Debug)]
struct ThemeTokenSpec {
    kind: ParameterKind,
    default: String,
    minimum: Option<f64>,
    maximum: Option<f64>,
}

static THEME_TOKEN_REGISTRY: OnceLock<BTreeMap<String, ThemeTokenSpec>> = OnceLock::new();

/// Every Theme foundation an Effect parameter may reference: the registry's
/// own `reference = true` params (replaces the pre-registry schema's `reference_sources` name list
/// and per-token `editable`/`references.is_empty()` filtering), keyed by CSS custom-property name
/// — the Effects protocol stays CSS-named (only the Theme protocol moves to ids in this step).
fn theme_token_registry() -> &'static BTreeMap<String, ThemeTokenSpec> {
    THEME_TOKEN_REGISTRY.get_or_init(|| {
        loof_registry::Registry
            .params()
            .iter()
            .filter(|param| param.reference)
            .filter_map(|param| {
                let kind = param
                    .effect_kind
                    .and_then(ParameterKind::from_effect_kind)
                    .or_else(|| {
                        matches!(param.kind, loof_registry::Kind::Color)
                            .then_some(ParameterKind::Color)
                    })
                    .filter(|kind| kind.supports_theme())?;
                let name = (*param.aliases.first()?).to_owned();
                Some((
                    name,
                    ThemeTokenSpec {
                        kind,
                        default: param.default.to_owned(),
                        minimum: param.min,
                        maximum: param.max,
                    },
                ))
            })
            .collect()
    })
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ParameterSpec {
    pub kind: ParameterKind,
    pub default: ParameterValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// `kind = "choice"` only: the closed list of keywords (`[a-z][a-z0-9-]*`) the parameter may
    /// take, in display order. `default` and every assigned value must be one of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    /// `kind = "choice"` only, optional: the display label of some or all `values`
    /// (`{ poof = "Poof" }`); a value without one is shown as the keyword itself.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct EffectManifest {
    pub format: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<EffectProvenance>,
    pub targets: BTreeSet<EffectTarget>,
    pub zones: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub related_modules: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub module_hooks: BTreeSet<String>,
    #[serde(default)]
    pub parameters: BTreeMap<String, ParameterSpec>,
    /// Flat `"<registry id>" = "<expression>"` map. Each expression may use
    /// `{effects.<this effect's own short id>.<param>}` to substitute that parameter's live
    /// resolved value, or `{<other registry id>}` for a live `var(...)` reference to any other
    /// token. `EffectRuntime::effect_css` writes each key's own CSS alias directly, no
    /// `--gloof-effect-*` intermediate.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum AssignmentScope {
    AllBars,
    AllDocks,
    /// All the Bars and all the Docks that the Effect targets.
    AllSurfaces,
    AllNotificationPanels,
    Surfaces {
        ids: BTreeSet<SurfaceId>,
    },
    /// The popup surfaces of the kinds listed, for an Effect that targets
    /// [`EffectTarget::Surfaces`]. An empty list applies to none of them. They share one surface,
    /// the PopupHost, so there is no per-surface override.
    Presentations {
        kinds: BTreeSet<PresentationKind>,
    },
    /// The Bars and the Docks chosen apart, for an Effect that targets both: every surface
    /// of the kinds in `all` (Bars, Docks), plus the instances in `ids`. It says what the other
    /// scopes cannot: all the Docks and one Bar, say. Settings writes it only then; the plainer
    /// scopes keep saying the rest, so a profile that never chose a Bar reads as it always did.
    PerKind {
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        all: BTreeSet<EffectTarget>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        ids: BTreeSet<SurfaceId>,
    },
}

impl AssignmentScope {
    /// The instances the scope names one by one, if it names some that way.
    fn named_ids(&self) -> Option<&BTreeSet<SurfaceId>> {
        match self {
            Self::Surfaces { ids } | Self::PerKind { ids, .. } => Some(ids),
            _ => None,
        }
    }

    /// Every Presentation: the scope a new Effect on the popup surfaces starts with.
    fn all_presentations() -> Self {
        Self::Presentations {
            kinds: PresentationKind::ALL.into_iter().collect(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct SurfaceOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, ParameterValue>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct EffectAssignment {
    pub effect: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    pub scope: AssignmentScope,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, ParameterValue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<SurfaceId, SurfaceOverride>,
    /// The popup surfaces (Flyouts, Panels, Overlays) the Effect also applies to, for an Effect
    /// that targets both `surfaces` and a Bar or a Dock (the bundled Liquid): a second axis
    /// beside `scope`, which keeps saying which Bars and Docks. Empty: none of them. An Effect that
    /// only targets `surfaces` says it with [`AssignmentScope::Presentations`] instead.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub presentations: BTreeSet<PresentationKind>,
}

impl EffectAssignment {
    /// The popup surfaces the assignment names, whichever way it says so: its `presentations`
    /// scope, or its `presentations` beside a scope of Bars and Docks. `None` when it names none
    /// and so does not reach the PopupHost through them.
    pub(crate) fn popup_kinds(&self) -> Option<&BTreeSet<PresentationKind>> {
        match &self.scope {
            AssignmentScope::Presentations { kinds } => Some(kinds),
            _ if !self.presentations.is_empty() => Some(&self.presentations),
            _ => None,
        }
    }
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct EffectLibraryState {
    format: u32,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    bundled_effects: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    effects: Vec<EffectAssignment>,
}

impl Default for EffectLibraryState {
    fn default() -> Self {
        Self {
            format: LIBRARY_FORMAT_VERSION,
            bundled_effects: BTreeSet::new(),
            effects: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct EffectConflict {
    pub surface: SurfaceId,
    /// The popup surface the zone is disputed for, when the two Effects share the PopupHost and
    /// are arbitrated Presentation by Presentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<PresentationKind>,
    pub zone: String,
    pub first_effect: String,
    pub second_effect: String,
}

impl EffectConflict {
    /// Where the zone is disputed, for a message: the surface, or the kind of popup.
    fn place(&self) -> String {
        match self.presentation {
            Some(kind) => format!("{}s", title(kind.name())),
            None => format!("`{}`", self.surface),
        }
    }
}

/// `flyout` as `Flyout`.
fn title(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

#[derive(Clone, Debug, PartialEq)]
struct EffectImport {
    /// The text of `effect.toml`: a `.gloof-effect` archive or an installed package directory
    /// carries nothing else.
    manifest: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EffectArchiveImport {
    pub filename: String,
    pub archive_base64: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EffectDraft {
    pub expected_revision: String,
    #[serde(default)]
    pub assignments: Vec<EffectAssignment>,
    #[serde(default)]
    pub imports: Vec<EffectArchiveImport>,
    #[serde(default)]
    pub deletions: Vec<String>,
}

/// Draft of the live preview of Effects (`settings.effects.preview`): the same content
/// as the `settings.save` draft without the expected revision, a preview writing nothing. The
/// assignments are the complete wanted set (empty list: no active Effect); they are
/// mandatory so that an omission does not switch off all the Effects.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EffectPreviewDraft {
    pub assignments: Vec<EffectAssignment>,
    #[serde(default)]
    pub imports: Vec<EffectArchiveImport>,
    #[serde(default)]
    pub deletions: Vec<String>,
}

/// Why an Effects preview did not start.
#[derive(Debug)]
pub(crate) enum EffectPreviewError {
    /// Another Settings connection already owns the session.
    Owned,
    /// The draft does not form a valid catalog (missing Effect, zone conflict…).
    Invalid(EffectError),
}

/// Candidate catalog of a preview, specific to the connection that opened it.
struct EffectPreviewSession {
    owner: u64,
    catalog: EffectCatalog,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct EffectSurface {
    pub id: SurfaceId,
    pub kind: EffectTarget,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(crate) struct EffectSnapshot {
    pub revision: String,
    pub effects: Vec<EffectSnapshotEntry>,
    pub assignments: Vec<EffectAssignment>,
    pub surfaces: Vec<EffectSurface>,
    /// What an import could not translate. Always empty since legacy CSS Effect import was
    /// removed; the field stays on the wire until Settings drops it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_warnings: Vec<String>,
    /// Assignments of the stored library that name a surface the configuration no longer
    /// declares (or no longer of a kind the Effect targets). They stay inert instead of making the
    /// whole library unavailable; listed here so the problem is visible, never silent. Empty when
    /// every reference resolves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
    /// Installed packages that failed to load (unreadable manifest, `[values]` naming a
    /// registry token that no longer exists…). Each is set aside, inert, with its reason; the other
    /// Effects keep applying. Empty when every package loads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invalid_effects: Vec<InvalidEffectEntry>,
    /// The same problems as `diagnostics`, one per assignment and place, for Settings to
    /// show them on their Effect. Empty when every stored assignment is valid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignment_issues: Vec<AssignmentIssue>,
}

/// One problem of a stored assignment. It only degrades what applies: a refused value
/// falls back to the default, an unusable scope or a missing package applies nowhere, the second
/// Effect of a disputed zone is left out on that surface.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct AssignmentIssue {
    pub effect: String,
    /// `surface`, `parameter`, `scope`, `override`, `missing` or `conflict`.
    pub kind: &'static str,
    /// The surface concerned: a reference, an override, or where a zone is disputed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
    pub message: String,
}

impl From<Unresolved> for AssignmentIssue {
    fn from(unresolved: Unresolved) -> Self {
        let (kind, surface, parameter) = match unresolved.problem {
            Problem::Surface { surface, .. } => ("surface", Some(surface), None),
            Problem::Parameter { surface, name } => ("parameter", surface, Some(name)),
            Problem::Scope => ("scope", None, None),
            Problem::Override { surface } => ("override", Some(surface), None),
            Problem::Missing => ("missing", None, None),
            Problem::Conflict(conflict) => ("conflict", Some(conflict.surface), None),
        };
        Self {
            effect: unresolved.effect,
            kind,
            surface,
            parameter,
            message: unresolved.message,
        }
    }
}

/// One package of the library set aside at load time.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct InvalidEffectEntry {
    /// The package directory name, which is the Effect id when the package is well formed.
    pub id: String,
    pub reason: String,
    pub deletable: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(crate) struct EffectSnapshotEntry {
    #[serde(flatten)]
    pub manifest: EffectManifest,
    pub protected: bool,
    pub deletable: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct InstalledEffect {
    manifest: EffectManifest,
}

#[derive(Clone, Debug, PartialEq)]
struct DecodedEffectArchive {
    import: EffectImport,
    effect: InstalledEffect,
}

#[derive(Clone, Debug, PartialEq)]
struct EffectCatalog {
    state: EffectLibraryState,
    installed: BTreeMap<String, InstalledEffect>,
    /// Packages that failed to load, by directory name, with the reason. They resolve to
    /// nothing, their stored assignment stays inert, and a draft may delete them.
    invalid: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct ResolvedEffect<'a> {
    effect: &'a InstalledEffect,
    parameters: BTreeMap<String, ParameterValue>,
    /// The Presentations the assignment applies to on the PopupHost, when it names some (less the
    /// ones an earlier Effect already animates there).
    presentations: Option<BTreeSet<PresentationKind>>,
}

/// Surfaces an Effect assignment can reference, with their kind.
pub(crate) type SurfaceSet = BTreeMap<SurfaceId, EffectTarget>;

/// The Effect surfaces a configuration declares: every public Bar/Dock plus the shared notification
/// panel. This is the set the next start of the core runs on (`main.rs`), and the one a Settings
/// save must validate its Effects against — not the set the running core was started with.
pub(crate) fn configured_surfaces(surfaces: &[config::SurfaceConfig]) -> SurfaceSet {
    surfaces
        .iter()
        .map(|surface| (surface.surface_id(), EffectTarget::from(surface.kind)))
        .chain(std::iter::once((
            SurfaceId::internal_popup(),
            EffectTarget::NotificationPanel,
        )))
        .collect()
}

/// Thread-safe runtime view of the installed Effect library.
///
/// A reload is transactional in memory: a malformed edit never replaces the last valid catalog.
pub(crate) struct EffectRuntime {
    root: PathBuf,
    /// The surfaces the shell runs, which a Save that changes the set of surfaces moves without a
    /// restart of the core ([`Self::set_surfaces`]).
    surfaces: RwLock<SurfaceSet>,
    mutation: Mutex<()>,
    catalog: RwLock<EffectCatalog>,
    /// In-memory live preview: when it exists, `effect_css` reads this candidate
    /// catalog instead of the persisted catalog, for all surfaces. Never written.
    preview: RwLock<Option<EffectPreviewSession>>,
}

impl EffectRuntime {
    pub(crate) fn open_or_create(
        root: PathBuf,
        surfaces: impl IntoIterator<Item = (SurfaceId, EffectTarget)>,
    ) -> Result<Self, EffectError> {
        Self::open(root, surfaces, true)
    }

    #[cfg(test)]
    fn open_without_bundled(
        root: PathBuf,
        surfaces: impl IntoIterator<Item = (SurfaceId, EffectTarget)>,
    ) -> Result<Self, EffectError> {
        Self::open(root, surfaces, false)
    }

    fn open(
        root: PathBuf,
        surfaces: impl IntoIterator<Item = (SurfaceId, EffectTarget)>,
        seed_bundled: bool,
    ) -> Result<Self, EffectError> {
        let surfaces = surfaces.into_iter().collect::<BTreeMap<_, _>>();
        fs::create_dir_all(&root)?;
        validate_directory(&root, "Effect library root")?;
        let state_path = root.join(STATE_FILE);
        if !state_path.exists() {
            write_state(&state_path, &EffectLibraryState::default())?;
        }
        if seed_bundled {
            seed_bundled_effects(&root, &surfaces)?;
        }
        let catalog = load_catalog(&root, &surfaces)?;
        for diagnostic in catalog_diagnostics(&catalog, &surfaces) {
            eprintln!("[loof-core] Effect assignment degraded ({diagnostic})");
        }
        for (id, reason) in &catalog.invalid {
            eprintln!("[loof-core] Effect `{id}` set aside ({reason})");
        }
        Ok(Self {
            root,
            surfaces: RwLock::new(surfaces),
            mutation: Mutex::new(()),
            catalog: RwLock::new(catalog),
            preview: RwLock::new(None),
        })
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The surfaces the shell runs: those the core was started with, or the last set a Save gave
    /// it. The configured ones may differ until then.
    pub(crate) fn running_surfaces(&self) -> SurfaceSet {
        self.surfaces()
    }

    fn surfaces(&self) -> SurfaceSet {
        self.surfaces
            .read()
            .map(|surfaces| surfaces.clone())
            .unwrap_or_default()
    }

    fn surface_kind(&self, surface: &SurfaceId) -> Option<EffectTarget> {
        self.surfaces.read().ok()?.get(surface).copied()
    }

    /// The set of surfaces changed without a restart of the core: the host is relaunched with
    /// the surfaces of `surfaces`, which the Effects resolve against from now on. The library itself
    /// does not depend on it. Returns whether the set changed.
    pub(crate) fn set_surfaces(&self, surfaces: SurfaceSet) -> bool {
        let Ok(mut current) = self.surfaces.write() else {
            return false;
        };
        if *current == surfaces {
            return false;
        }
        *current = surfaces;
        true
    }

    pub(crate) fn surface_ids(&self) -> Vec<SurfaceId> {
        self.surfaces().into_keys().collect()
    }

    /// Slice of the typed registry of a surface known to the Effects.
    pub(crate) fn slice(&self, surface: &SurfaceId) -> Option<crate::style::Slice> {
        match self.surface_kind(surface)? {
            EffectTarget::Dock => Some(crate::style::Slice::Dock),
            EffectTarget::Bar => Some(crate::style::Slice::Bar),
            // The PopupHost: the one surface of the popups, which the Effects of `surfaces` style.
            EffectTarget::NotificationPanel => Some(crate::style::Slice::Popup),
            EffectTarget::Surfaces => None,
        }
    }

    /// Effect layer of a surface for the typed registry: resolved parameters then CSS of each
    /// active Effect, without the user layers. `theme` is the Theme the surface is drawn with, its
    /// layers included: it carries the settings of the bundled Effects; `None` reads them
    /// at the registry's defaults.
    pub(crate) fn effect_css(
        &self,
        surface: &SurfaceId,
        theme: Option<&BTreeMap<String, String>>,
    ) -> Option<String> {
        let kind = self.surface_kind(surface)?;
        if let Ok(preview) = self.preview.read()
            && let Some(session) = preview.as_ref()
        {
            return effect_css_in(&session.catalog, surface, kind, theme);
        }
        let catalog = self.catalog.read().ok()?;
        effect_css_in(&catalog, surface, kind, theme)
    }

    /// Opens or replaces the preview of `owner`: validates the draft against the current catalog
    /// (in memory, without re-reading the disk or requiring a revision) then keeps it as the
    /// candidate catalog. Returns the warnings of the imported archives (always empty since the
    /// removal of the CSS Effects import). An invalid draft leaves the previous preview
    /// intact.
    pub(crate) fn begin_preview(
        &self,
        owner: u64,
        draft: &EffectPreviewDraft,
    ) -> Result<Vec<String>, EffectPreviewError> {
        let owned_elsewhere = |preview: &Option<EffectPreviewSession>| {
            preview
                .as_ref()
                .is_some_and(|session| session.owner != owner)
        };
        let held = self.preview.read().map_err(|_| poisoned_preview())?;
        if owned_elsewhere(&held) {
            return Err(EffectPreviewError::Owned);
        }
        drop(held);
        let current = self
            .catalog
            .read()
            .map_err(|_| {
                EffectPreviewError::Invalid(EffectError::Invalid(
                    "Effect catalog lock poisoned".to_owned(),
                ))
            })?
            .clone();
        let candidate_draft = EffectDraft {
            expected_revision: String::new(),
            assignments: draft.assignments.clone(),
            imports: draft.imports.clone(),
            deletions: draft.deletions.clone(),
        };
        let catalog = candidate_for(&current, &candidate_draft, &self.surfaces())
            .map_err(EffectPreviewError::Invalid)?;
        let mut preview = self.preview.write().map_err(|_| poisoned_preview())?;
        if owned_elsewhere(&preview) {
            return Err(EffectPreviewError::Owned);
        }
        *preview = Some(EffectPreviewSession { owner, catalog });
        Ok(Vec::new())
    }

    /// Ends the preview of `owner`. `false` if this connection owned none.
    pub(crate) fn end_preview(&self, owner: u64) -> bool {
        let Ok(mut preview) = self.preview.write() else {
            return false;
        };
        if preview
            .as_ref()
            .is_some_and(|session| session.owner == owner)
        {
            *preview = None;
            true
        } else {
            false
        }
    }

    /// The stored library as Settings shows it, resolved against `surfaces` (the configured ones, see
    /// [`configured_surfaces`]).
    pub(crate) fn snapshot_in(&self, surfaces: &SurfaceSet) -> Result<EffectSnapshot, EffectError> {
        let catalog = self
            .catalog
            .read()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))?;
        Ok(snapshot_for(&catalog, surfaces))
    }

    /// The stored library resolved against the surfaces the core runs on.
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> Result<EffectSnapshot, EffectError> {
        self.snapshot_in(&self.surfaces())
    }

    /// Returns the decoded manifest and the import warnings (always empty since legacy CSS
    /// Effect import was removed).
    pub(crate) fn inspect_archive(
        &self,
        import: &EffectArchiveImport,
    ) -> Result<(EffectManifest, Vec<String>), EffectError> {
        let decoded = decode_archive(import)?;
        Ok((decoded.effect.manifest, Vec::new()))
    }

    /// Preflight of one Settings draft against `candidate_surfaces`: the surfaces of the
    /// configuration the same `settings.save` writes, which is what the next start of the core runs
    /// on. The running core's own surfaces are not the reference: a save that renames an instance
    /// and migrates the Effects naming it must pass before that restart.
    pub(crate) fn validate_draft_in(
        &self,
        draft: &EffectDraft,
        candidate_surfaces: &SurfaceSet,
    ) -> Result<(), EffectError> {
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| EffectError::Invalid("Effect mutation lock poisoned".to_owned()))?;
        let catalog = load_catalog(&self.root, &self.surfaces())?;
        ensure_revision(&catalog, &draft.expected_revision)?;
        let _ = candidate_for(&catalog, draft, candidate_surfaces)?;
        Ok(())
    }

    /// Reload the complete library, retaining the last valid catalog if the library itself (its
    /// state file or an assignment) is invalid. An invalid package is only set aside.
    pub(crate) fn reload(&self) -> Result<bool, EffectError> {
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| EffectError::Invalid("Effect mutation lock poisoned".to_owned()))?;
        let candidate = load_catalog(&self.root, &self.surfaces())?;
        let mut current = self
            .catalog
            .write()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))?;
        let changed = *current != candidate;
        if changed {
            *current = candidate;
        }
        Ok(changed)
    }

    /// Carries over to the assignment of Popup motion what a Theme had customised about how the
    /// popups enter and leave (Theme format 14): the values that differ from the
    /// Effect's defaults, and the Presentations that stay animated. Only an assignment still as
    /// seeded takes it (every Presentation, no value of its own; made so when there is none): one the
    /// user already set stays as it is. Returns whether the assignment changed.
    pub(crate) fn adopt_surface_motion(
        &self,
        carry: &crate::surface_motion::Carry,
    ) -> Result<bool, EffectError> {
        if carry.is_default() {
            return Ok(false);
        }
        let mut assignments = self
            .catalog
            .read()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))?
            .state
            .effects
            .clone();
        // The bundled Effects have no assignment of their own any more: the one this
        // carries over is made as it was seeded, and the migration of the profile moves it into the
        // Theme.
        if !assignments
            .iter()
            .any(|assignment| assignment.effect == SURFACE_MOTION)
        {
            assignments.push(EffectAssignment {
                effect: SURFACE_MOTION.to_owned(),
                enabled: true,
                scope: AssignmentScope::all_presentations(),
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            });
        }
        let Some(assignment) = assignments
            .iter_mut()
            .find(|assignment| assignment.effect == SURFACE_MOTION)
        else {
            return Ok(false);
        };
        let AssignmentScope::Presentations { kinds } = &mut assignment.scope else {
            return Ok(false);
        };
        if !assignment.parameters.is_empty() || kinds.len() != PresentationKind::ALL.len() {
            return Ok(false);
        }
        kinds.clone_from(&carry.kinds);
        assignment.parameters.clone_from(&carry.parameters);
        self.replace_assignments(assignments)?;
        Ok(true)
    }

    /// Validate and atomically persist the complete assignment set.
    pub(crate) fn replace_assignments(
        &self,
        assignments: Vec<EffectAssignment>,
    ) -> Result<(), EffectError> {
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| EffectError::Invalid("Effect mutation lock poisoned".to_owned()))?;
        let mut candidate = self
            .catalog
            .read()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))?
            .clone();
        candidate.state.effects = assignments;
        validate_catalog(&candidate, &self.surfaces())?;
        write_state(&self.root.join(STATE_FILE), &candidate.state)?;
        *self
            .catalog
            .write()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))? =
            candidate;
        Ok(())
    }

    /// The assignments of the bundled Effects whose settings the Theme carries: what the
    /// migration of the profile moves into the Theme, then takes out of the library.
    pub(crate) fn theme_driven_assignments(&self) -> Vec<ThemeDrivenAssignment> {
        let Ok(catalog) = self.catalog.read() else {
            return Vec::new();
        };
        catalog
            .state
            .effects
            .iter()
            .filter(|assignment| catalog.state.bundled_effects.contains(&assignment.effect))
            .filter_map(|assignment| {
                let node = theme_node(&assignment.effect)?;
                let manifest = catalog.installed.get(&assignment.effect)?.manifest.clone();
                Some(ThemeDrivenAssignment {
                    node: node.to_owned(),
                    manifest,
                    assignment: assignment.clone(),
                })
            })
            .collect()
    }

    /// Takes the assignments of [`Self::theme_driven_assignments`] out of the library, after a copy
    /// of `library.toml` at `backup` (kept when it exists: the first copy is the one before the
    /// move). The Theme says from now on how those Effects run.
    pub(crate) fn release_theme_driven_assignments(
        &self,
        backup: &Path,
    ) -> Result<(), EffectError> {
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| EffectError::Invalid("Effect mutation lock poisoned".to_owned()))?;
        let mut candidate = self
            .catalog
            .read()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))?
            .clone();
        let bundled = candidate.state.bundled_effects.clone();
        let before = candidate.state.effects.len();
        candidate.state.effects.retain(|assignment| {
            !bundled.contains(&assignment.effect) || theme_node(&assignment.effect).is_none()
        });
        if candidate.state.effects.len() == before {
            return Ok(());
        }
        let state_path = self.root.join(STATE_FILE);
        if state_path.exists() && !backup.exists() {
            fs::copy(&state_path, backup)?;
        }
        write_state(&state_path, &candidate.state)?;
        *self
            .catalog
            .write()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))? =
            candidate;
        Ok(())
    }

    /// Commit one Settings draft: package installation/removal and the complete assignment set are
    /// preflighted together, then published as one valid catalog or rolled back.
    ///
    /// The draft is validated and verified against `candidate_surfaces` (see
    /// [`Self::validate_draft_in`]); the returned snapshot lists those surfaces.
    pub(crate) fn save_draft_in(
        &self,
        draft: &EffectDraft,
        candidate_surfaces: &SurfaceSet,
    ) -> Result<EffectSnapshot, EffectError> {
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| EffectError::Invalid("Effect mutation lock poisoned".to_owned()))?;
        let current = load_catalog(&self.root, &self.surfaces())?;
        ensure_revision(&current, &draft.expected_revision)?;
        let candidate = candidate_for(&current, draft, candidate_surfaces)?;
        let committed = persist_draft(&self.root, &candidate, draft, candidate_surfaces)?;
        let snapshot = snapshot_for(&committed, candidate_surfaces);
        *self
            .catalog
            .write()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))? =
            committed;
        Ok(snapshot)
    }

    /// [`Self::save_draft_in`] against the surfaces the core runs on.
    #[cfg(test)]
    pub(crate) fn save_draft(&self, draft: &EffectDraft) -> Result<EffectSnapshot, EffectError> {
        self.save_draft_in(draft, &self.surfaces())
    }

    /// `settings.effect.export`: one installed package as a `.gloof-effect` archive, the
    /// file name and its bytes. The archive carries the `effect.toml` stored on disk, unchanged, and
    /// nothing else: `settings.effect.inspect` reads it back. A package set aside or a
    /// manifest edited on disk into something invalid is refused rather than exported broken.
    pub(crate) fn export_archive(&self, id: &str) -> Result<(String, Vec<u8>), EffectError> {
        validate_id(id)?;
        let installed = self
            .catalog
            .read()
            .map_err(|_| EffectError::Invalid("Effect catalog lock poisoned".to_owned()))?
            .installed
            .contains_key(id);
        if !installed {
            return Err(EffectError::Invalid(format!("unknown Effect `{id}`")));
        }
        let manifest = read_plain_utf8(
            &self.root.join(id).join(MANIFEST_FILE),
            MAX_MANIFEST_BYTES,
            "Effect manifest",
        )?;
        let import = EffectImport { manifest };
        let decoded = decode_import(&import)?;
        if decoded.manifest.id != id {
            return Err(EffectError::Invalid(format!(
                "Effect directory `{id}` contains manifest for another Effect"
            )));
        }
        Ok((
            crate::share_name::shared_file_name(&decoded.manifest.name, id, ARCHIVE_EXTENSION),
            write_archive(&import.manifest)?,
        ))
    }

    /// `settings.effect.duplicate`: a new package copied from the installed `source`,
    /// named `name`, with a fresh id derived from that name (`Soft shadow copy` gives
    /// `soft-shadow-copy`, then `-2`, `-3`…). The copy is the user's own (no author, version 1.0.0,
    /// provenance `duplicate` of `source`, like a duplicated Theme), assigned nowhere, and its
    /// `{effects.<own id>.<param>}` placeholders follow its new id. It is written like any other
    /// package (staged, then renamed into place) and must load, or it is removed again. Returns
    /// the new id.
    pub(crate) fn duplicate(&self, source: &str, name: &str) -> Result<String, EffectError> {
        validate_name(name)?;
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| EffectError::Invalid("Effect mutation lock poisoned".to_owned()))?;
        let current = load_catalog(&self.root, &self.surfaces())?;
        let original = current
            .installed
            .get(source)
            .ok_or_else(|| EffectError::Invalid(format!("unknown Effect `{source}`")))?;
        let id = unique_effect_id(&current, &self.root, name);
        let import = EffectImport {
            manifest: toml::to_string_pretty(&duplicate_manifest(
                &original.manifest,
                &id,
                name.trim(),
            ))?,
        };
        let copy = decode_import(&import)?;
        let destination = install_package(&self.root, &copy, &import, "duplicate")?;
        let committed = match load_catalog(&self.root, &self.surfaces()) {
            Ok(catalog) if catalog.installed.contains_key(&id) => Ok(catalog),
            Ok(catalog) => Err(EffectError::Invalid(format!(
                "duplicated Effect `{id}` does not load: {}",
                catalog
                    .invalid
                    .get(&id)
                    .map_or("it is missing", String::as_str)
            ))),
            Err(error) => Err(error),
        };
        match committed {
            Ok(catalog) => {
                *self.catalog.write().map_err(|_| {
                    EffectError::Invalid("Effect catalog lock poisoned".to_owned())
                })? = catalog;
                Ok(id)
            }
            Err(error) => {
                let _ = fs::remove_dir_all(&destination);
                Err(error)
            }
        }
    }
}

impl EffectRuntime {
    /// Installs the Effects a Setup embeds (`.gloof-effect` archives read out of the `.gloof-setup`
    /// one): each goes through [`decode_archive`] like any archive, gets the provenance `import` of
    /// `item` (`setup:<id>`, so that the library can say `from Setup <name>`), and is written like
    /// any package (staged, then renamed into place). Nothing is assigned. All or nothing: an id
    /// already installed refuses the whole call, and a package that does not load afterwards is
    /// removed again with the others. Returns the installed ids.
    pub(crate) fn install_embedded(
        &self,
        archives: &[EffectArchiveImport],
        item: &str,
    ) -> Result<Vec<String>, EffectError> {
        let _mutation = self
            .mutation
            .lock()
            .map_err(|_| EffectError::Invalid("Effect mutation lock poisoned".to_owned()))?;
        let current = load_catalog(&self.root, &self.surfaces())?;
        let mut staged = Vec::new();
        let mut ids = BTreeSet::new();
        for archive in archives {
            let mut effect = decode_archive(archive)?.effect;
            let id = effect.manifest.id.clone();
            if current.installed.contains_key(&id)
                || current.invalid.contains_key(&id)
                || !ids.insert(id.clone())
            {
                return Err(EffectError::Invalid(format!(
                    "Effect `{id}` is already installed"
                )));
            }
            effect.manifest.provenance = Some(EffectProvenance {
                source: "import".to_owned(),
                item: Some(item.to_owned()),
            });
            let import = EffectImport {
                manifest: toml::to_string_pretty(&effect.manifest)?,
            };
            decode_import(&import)?;
            staged.push((effect, import));
        }
        let mut written = Vec::new();
        let outcome = (|| {
            for (effect, import) in &staged {
                written.push(install_package(&self.root, effect, import, "setup")?);
            }
            let catalog = load_catalog(&self.root, &self.surfaces())?;
            for (effect, _) in &staged {
                if !catalog.installed.contains_key(&effect.manifest.id) {
                    return Err(EffectError::Invalid(format!(
                        "installed Effect `{}` does not load",
                        effect.manifest.id
                    )));
                }
            }
            Ok(catalog)
        })();
        match outcome {
            Ok(catalog) => {
                *self.catalog.write().map_err(|_| {
                    EffectError::Invalid("Effect catalog lock poisoned".to_owned())
                })? = catalog;
                Ok(staged
                    .into_iter()
                    .map(|(effect, _)| effect.manifest.id)
                    .collect())
            }
            Err(error) => {
                for directory in written {
                    let _ = fs::remove_dir_all(directory);
                }
                Err(error)
            }
        }
    }
}

/// The manifest of a duplicate of `source` (see [`EffectRuntime::duplicate`]).
fn duplicate_manifest(source: &EffectManifest, id: &str, name: &str) -> EffectManifest {
    let from = format!("{{effects.{}.", effect_short_id(&source.id));
    let to = format!("{{effects.{}.", effect_short_id(id));
    let mut manifest = source.clone();
    manifest.id = id.to_owned();
    manifest.name = name.to_owned();
    manifest.version = "1.0.0".to_owned();
    manifest.author = None;
    manifest.provenance = Some(EffectProvenance {
        source: "duplicate".to_owned(),
        item: Some(source.id.clone()),
    });
    for expression in manifest.values.values_mut() {
        *expression = expression.replace(&from, &to);
    }
    manifest
}

/// A package id derived from `name`, free in the catalog and on disk: the name in lowercase,
/// every other character a hyphen, prefixed with `effect-` when it does not start with a letter,
/// then `-2`, `-3`… on a collision. Same rule as a duplicated Theme's id.
fn unique_effect_id(catalog: &EffectCatalog, root: &Path, name: &str) -> String {
    let mut base = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    while base.contains("--") {
        base = base.replace("--", "-");
    }
    base = base.trim_matches('-').to_owned();
    if base.is_empty() || !base.as_bytes()[0].is_ascii_lowercase() {
        base = format!("effect-{base}");
    }
    // 56 characters at most, prefix included, leave room for a suffix within the 64 of an id.
    base = base
        .chars()
        .take(56)
        .collect::<String>()
        .trim_end_matches('-')
        .to_owned();
    // A Windows device name (`con`, `nul`, `com1`…) is never a usable directory.
    let device = |candidate: &str| {
        matches!(candidate, "con" | "prn" | "aux" | "nul")
            || (candidate.len() == 4
                && (candidate.starts_with("com") || candidate.starts_with("lpt"))
                && matches!(candidate.as_bytes()[3], b'1'..=b'9'))
    };
    let free = |candidate: &str| {
        !device(candidate)
            && !catalog.installed.contains_key(candidate)
            && !catalog.invalid.contains_key(candidate)
            && !root.join(candidate).exists()
    };
    if free(&base) {
        return base;
    }
    (2..)
        .map(|suffix| format!("{base}-{suffix}"))
        .find(|candidate| free(candidate))
        .expect("an unbounded suffix always finds a free id")
}

/// Writes one validated package into the library: staged in a hidden directory, then renamed into
/// place. Returns its directory.
fn install_package(
    root: &Path,
    effect: &InstalledEffect,
    import: &EffectImport,
    kind: &str,
) -> Result<PathBuf, EffectError> {
    let destination = root.join(&effect.manifest.id);
    if destination.exists() {
        return Err(EffectError::Invalid(format!(
            "Effect `{}` is already installed",
            effect.manifest.id
        )));
    }
    let stage = root.join(format!(
        ".{}.{kind}-{}-{}.stage",
        effect.manifest.id,
        std::process::id(),
        TRANSACTION_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&stage)?;
    let result = (|| {
        config::write_atomic(&stage.join(MANIFEST_FILE), &import.manifest)?;
        loof_winsys::fs::rename(&stage, &destination)?;
        Ok::<(), EffectError>(())
    })();
    if let Err(error) = result {
        if stage.exists() {
            let _ = fs::remove_dir_all(&stage);
        }
        return Err(error);
    }
    Ok(destination)
}

/// A `.gloof-effect` archive: `effect.toml` alone, at the root.
fn write_archive(manifest: &str) -> Result<Vec<u8>, EffectError> {
    use std::io::Write;

    let unwritable =
        |error: zip::result::ZipError| EffectError::Invalid(format!("Effect archive: {error}"));
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file(MANIFEST_FILE, zip::write::SimpleFileOptions::default())
        .map_err(unwritable)?;
    archive.write_all(manifest.as_bytes())?;
    Ok(archive.finish().map_err(unwritable)?.into_inner())
}

fn poisoned_preview() -> EffectPreviewError {
    EffectPreviewError::Invalid(EffectError::Invalid(
        "Effect preview lock poisoned".to_owned(),
    ))
}

/// CSS layer of the active Effects of a surface in `catalog` (persisted or preview candidate).
fn effect_css_in(
    catalog: &EffectCatalog,
    surface: &SurfaceId,
    kind: EffectTarget,
    theme: Option<&BTreeMap<String, String>>,
) -> Option<String> {
    let resolved = resolve_effects(catalog, surface, kind, theme);
    if resolved.is_empty() {
        return None;
    }
    let mut css = String::new();
    for resolved in resolved {
        push_resolved_effect_css(&mut css, &resolved);
    }
    Some(css)
}

fn snapshot_for(catalog: &EffectCatalog, surfaces: &SurfaceSet) -> EffectSnapshot {
    let problems = catalog_problems(catalog, surfaces);
    EffectSnapshot {
        revision: catalog_revision(catalog),
        effects: catalog
            .installed
            .iter()
            .map(|(id, effect)| {
                let protected = catalog.state.bundled_effects.contains(id);
                EffectSnapshotEntry {
                    manifest: effect.manifest.clone(),
                    protected,
                    deletable: !protected,
                }
            })
            .collect(),
        assignments: catalog.state.effects.clone(),
        surfaces: surfaces
            .iter()
            .filter(|(_, kind)| **kind != EffectTarget::NotificationPanel)
            .map(|(id, kind)| EffectSurface {
                id: id.clone(),
                kind: *kind,
            })
            .collect(),
        import_warnings: Vec::new(),
        diagnostics: problems
            .iter()
            .map(|problem| problem.message.clone())
            .collect(),
        assignment_issues: problems.into_iter().map(AssignmentIssue::from).collect(),
        invalid_effects: catalog
            .invalid
            .iter()
            .map(|(id, reason)| InvalidEffectEntry {
                id: id.clone(),
                reason: reason.clone(),
                deletable: !catalog.state.bundled_effects.contains(id) && validate_id(id).is_ok(),
            })
            .collect(),
    }
}

fn catalog_revision(catalog: &EffectCatalog) -> String {
    let mut digest = Sha256::new();
    digest.update(b"gloof-effects-v1\0");
    digest.update(toml::to_string(&catalog.state).unwrap_or_default());
    for (id, effect) in &catalog.installed {
        digest.update(id.as_bytes());
        digest.update([0]);
        digest.update(toml::to_string(&effect.manifest).unwrap_or_default());
        digest.update([0]);
    }
    for (id, reason) in &catalog.invalid {
        digest.update(b"invalid\0");
        digest.update(id.as_bytes());
        digest.update([0]);
        digest.update(reason.as_bytes());
        digest.update([0]);
    }
    format!("sha256:{}", loof_update::lower_hex(&digest.finalize()))
}

fn ensure_revision(catalog: &EffectCatalog, expected: &str) -> Result<(), EffectError> {
    let current_revision = catalog_revision(catalog);
    if expected == current_revision {
        Ok(())
    } else {
        Err(EffectError::Stale { current_revision })
    }
}

/// Decodes one `.gloof-effect` archive. This is the single point every user-submitted archive
/// passes through, whether previewed (`inspect_archive`) or actually committed (`candidate_for`).
fn decode_archive(import: &EffectArchiveImport) -> Result<DecodedEffectArchive, EffectError> {
    validate_archive_filename(&import.filename)?;
    if import.archive_base64.len() > MAX_ARCHIVE_BASE64_BYTES {
        return Err(EffectError::Invalid(format!(
            "Effect archive exceeds {MAX_ARCHIVE_BYTES} bytes"
        )));
    }
    let bytes = BASE64_STANDARD
        .decode(import.archive_base64.as_bytes())
        .map_err(|_| EffectError::Invalid("Effect archive is not valid base64".to_owned()))?;
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(EffectError::Invalid(format!(
            "Effect archive exceeds {MAX_ARCHIVE_BYTES} bytes"
        )));
    }
    let package = read_archive(&bytes)?;
    let effect = decode_import(&package)?;
    Ok(DecodedEffectArchive {
        import: package,
        effect,
    })
}

fn validate_archive_filename(filename: &str) -> Result<(), EffectError> {
    let path = Path::new(filename);
    let is_plain_filename = path.components().count() == 1
        && matches!(path.components().next(), Some(Component::Normal(_)));
    if is_plain_filename
        && filename.len() <= 128
        && filename.to_ascii_lowercase().ends_with(ARCHIVE_EXTENSION)
    {
        Ok(())
    } else {
        Err(EffectError::Invalid(format!(
            "Effect archive `{filename}` must be a local {ARCHIVE_EXTENSION} file"
        )))
    }
}

/// [`read_archive`] for the damaged-input tests, which only need its verdict.
#[cfg(test)]
pub(crate) fn archive_verdict(bytes: &[u8]) -> Result<(), String> {
    read_archive(bytes)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn read_archive(bytes: &[u8]) -> Result<EffectImport, EffectError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|error| {
        EffectError::Invalid(format!("Effect archive is not a valid ZIP: {error}"))
    })?;
    // A name that does not decode is not a CSS file: the entry checks below refuse it.
    if archive
        .file_names()
        .any(|name| name.is_ok_and(|name| name.ends_with(".css")))
    {
        return Err(EffectError::Invalid(LEGACY_CSS_EFFECT_MESSAGE.to_owned()));
    }
    if archive.is_empty() || archive.len() > 1 {
        return Err(EffectError::Invalid(
            "Effect archive must contain effect.toml and nothing else".to_owned(),
        ));
    }

    let mut manifest = None;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| {
            EffectError::Invalid(format!("Effect archive entry is invalid: {error}"))
        })?;
        if entry.encrypted() {
            return Err(EffectError::Invalid(
                "Effect archive entries cannot be encrypted".to_owned(),
            ));
        }
        if entry.is_dir()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(EffectError::Invalid(
                "Effect archive cannot contain directories or links".to_owned(),
            ));
        }
        let path = entry.enclosed_name().ok_or_else(|| {
            EffectError::Invalid("Effect archive contains an unsafe path".to_owned())
        })?;
        if path.components().count() != 1
            || !matches!(path.components().next(), Some(Component::Normal(_)))
        {
            return Err(EffectError::Invalid(
                "Effect archive files must live at the archive root".to_owned(),
            ));
        }
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                EffectError::Invalid("Effect archive filenames must be UTF-8".to_owned())
            })?
            .to_owned();
        if filename != MANIFEST_FILE {
            return Err(EffectError::Invalid(format!(
                "Effect archive contains unexpected file `{filename}`"
            )));
        }
        let limit = MAX_MANIFEST_BYTES;
        if entry.size() > limit {
            return Err(EffectError::Invalid(format!(
                "Effect archive entry `{filename}` exceeds {limit} bytes"
            )));
        }
        let mut body = Vec::with_capacity(entry.size() as usize);
        entry
            .by_ref()
            .take(limit + 1)
            .read_to_end(&mut body)
            .map_err(|error| {
                EffectError::Invalid(format!(
                    "Effect archive entry `{filename}` cannot be read: {error}"
                ))
            })?;
        if body.len() as u64 > limit {
            return Err(EffectError::Invalid(format!(
                "Effect archive entry `{filename}` exceeds {limit} bytes"
            )));
        }
        let body = String::from_utf8(body).map_err(|_| {
            EffectError::Invalid(format!(
                "Effect archive entry `{filename}` must be valid UTF-8"
            ))
        })?;
        if manifest.replace(body).is_some() {
            return Err(EffectError::Invalid(
                "Effect archive contains effect.toml more than once".to_owned(),
            ));
        }
    }

    let manifest = manifest.ok_or_else(|| {
        EffectError::Invalid("Effect archive does not contain effect.toml".to_owned())
    })?;
    Ok(EffectImport { manifest })
}

fn decode_import(import: &EffectImport) -> Result<InstalledEffect, EffectError> {
    if import.manifest.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(EffectError::Invalid(format!(
            "Effect manifest exceeds {MAX_MANIFEST_BYTES} bytes"
        )));
    }
    let manifest = parse_manifest(&import.manifest, "Effect manifest")?;
    validate_manifest(&manifest)?;
    Ok(InstalledEffect { manifest })
}

/// Reads `effect.toml`. A package that shipped CSS (a format below 3, a `css` key, a parameter's
/// `css_variable`) is refused with [`LEGACY_CSS_EFFECT_MESSAGE`] before the typed read, so the
/// reason is that explicit one rather than a bare "unknown field".
fn parse_manifest(body: &str, label: &str) -> Result<EffectManifest, EffectError> {
    let invalid =
        |error: toml::de::Error| EffectError::Invalid(format!("{label} is invalid: {error}"));
    let table = toml::from_str::<toml::Table>(body).map_err(invalid)?;
    let old_format = table
        .get("format")
        .and_then(toml::Value::as_integer)
        .is_some_and(|format| format < i64::from(MIN_MANIFEST_FORMAT_VERSION));
    let css_variable = table
        .get("parameters")
        .and_then(toml::Value::as_table)
        .is_some_and(|parameters| {
            parameters.values().any(|parameter| {
                parameter
                    .as_table()
                    .is_some_and(|parameter| parameter.contains_key("css_variable"))
            })
        });
    if old_format || table.contains_key("css") || css_variable {
        return Err(EffectError::Invalid(LEGACY_CSS_EFFECT_MESSAGE.to_owned()));
    }
    toml::from_str(body).map_err(invalid)
}

fn candidate_for(
    current: &EffectCatalog,
    draft: &EffectDraft,
    surfaces: &SurfaceSet,
) -> Result<EffectCatalog, EffectError> {
    let mut candidate = current.clone();
    let mut deletions = BTreeSet::new();
    for id in &draft.deletions {
        validate_id(id)?;
        if !deletions.insert(id.clone()) {
            return Err(EffectError::Invalid(format!(
                "Effect `{id}` is deleted more than once"
            )));
        }
        if candidate.state.bundled_effects.contains(id) {
            return Err(EffectError::Invalid(format!(
                "bundled Effect `{id}` cannot be deleted; disable its assignment instead"
            )));
        }
        if candidate.installed.remove(id).is_none() && candidate.invalid.remove(id).is_none() {
            return Err(EffectError::Invalid(format!(
                "cannot delete unknown Effect `{id}`"
            )));
        }
    }
    for import in &draft.imports {
        let effect = decode_archive(import)?.effect;
        let id = effect.manifest.id.clone();
        if candidate.invalid.contains_key(&id)
            || candidate.installed.insert(id.clone(), effect).is_some()
        {
            return Err(EffectError::Invalid(format!(
                "Effect `{id}` is already installed; delete it in the same draft to replace it"
            )));
        }
    }
    candidate.state.effects.clone_from(&draft.assignments);
    // An invalid package keeps the assignment it had (inert), but never gains a new one.
    if let Some(assignment) = candidate.state.effects.iter().find(|assignment| {
        candidate.invalid.contains_key(&assignment.effect)
            && !current
                .state
                .effects
                .iter()
                .any(|stored| stored.effect == assignment.effect)
    }) {
        return Err(EffectError::Invalid(format!(
            "Effect `{}` is invalid and cannot be assigned",
            assignment.effect
        )));
    }
    validate_candidate(&candidate, surfaces, current)?;
    Ok(candidate)
}

fn bundled_import(source: BundledEffectSource) -> EffectImport {
    EffectImport {
        manifest: source.manifest.to_owned(),
    }
}

fn seed_bundled_effects(root: &Path, surfaces: &SurfaceSet) -> Result<(), EffectError> {
    let state_path = root.join(STATE_FILE);
    let state_body = read_plain_utf8(&state_path, MAX_STATE_BYTES, "Effect state")?;
    let mut state: EffectLibraryState = toml::from_str(&state_body)?;
    if state.format != LIBRARY_FORMAT_VERSION {
        return Err(EffectError::Invalid(format!(
            "Effect library format {} is newer than supported format {LIBRARY_FORMAT_VERSION}",
            state.format
        )));
    }

    let mut created = Vec::new();
    let result = (|| {
        let mut state_changed = migrate_renamed_bundled_effects(root, &mut state)?;
        state_changed |= migrate_merged_bundled_effects(root, &mut state, surfaces)?;
        // Popup motion 2.0.0: the entrance became components. The assignment converts once,
        // here, while the installed package is still the version it was written for (the loop below
        // replaces it); one that still names `enter` is version 1's whatever the package says.
        let motion_directory = root.join(SURFACE_MOTION);
        let v1_package = state.bundled_effects.contains(SURFACE_MOTION)
            && motion_directory.is_dir()
            && installed_package_is_before_v2(&motion_directory);
        // Popup motion 3.0.0: every component on its own range and curve, the exit mirrored
        // or of its own. Version 1's converts to version 2, then on to version 3.
        let v2_package = v1_package
            || (state.bundled_effects.contains(SURFACE_MOTION)
                && motion_directory.is_dir()
                && installed_package_is_before_v3(&motion_directory));
        state_changed |= migrate_surface_motion(&mut state, v1_package, v2_package);
        for source in BUNDLED_EFFECTS {
            let import = bundled_import(*source);
            let installed = decode_import(&import)?;
            let id = installed.manifest.id.clone();
            let directory = root.join(&id);
            let already_bundled = state.bundled_effects.contains(&id);

            if !directory.exists() {
                install_bundled_effect(root, &installed, &import, &mut created)?;
            } else {
                validate_directory(&directory, "Effect package directory")?;
                if !already_bundled && !package_matches_source(&directory, &import) {
                    // A local package claimed the future bundled id first. Preserve it and never
                    // activate or protect it implicitly.
                    continue;
                }
                if already_bundled && !package_matches_source(&directory, &import) {
                    replace_bundled_effect(root, &installed, &import)?;
                    // A parameter the new package no longer declares is no longer anyone's to
                    // keep: an assignment that still names it would be refused at its next save.
                    state_changed |= prune_undeclared_parameters(&mut state, &installed.manifest);
                }
            }

            if already_bundled {
                continue;
            }
            state.bundled_effects.insert(id.clone());
            state_changed = true;
            // No assignment: the Theme carries the settings of a bundled Effect, and the
            // registry says whether it runs (`effects.<id>.enabled`; Liquid starts off).
        }
        if state_changed {
            write_state(&state_path, &state)?;
        }
        Ok::<(), EffectError>(())
    })();

    if let Err(error) = result {
        let mut rollback_failures = Vec::new();
        for directory in created.iter().rev() {
            if let Err(rollback) = fs::remove_dir_all(directory) {
                rollback_failures.push(format!("{}: {rollback}", directory.display()));
            }
        }
        return if rollback_failures.is_empty() {
            Err(error)
        } else {
            Err(EffectError::Invalid(format!(
                "bundled Effect seeding failed ({error}); rollback also failed ({})",
                rollback_failures.join("; ")
            )))
        };
    }
    Ok(())
}

/// Drops, from the assignments of the Effect of `manifest` (and their per-surface overrides), the
/// parameters it does not declare. Applied to a bundled Effect whose package was just refreshed:
/// `gloof-dock-app-response` lost its `height` (the intensity, common to its three cases, replaced
/// it; the value of a launch height is not an intensity and is not converted). Returns whether
/// anything was dropped.
fn prune_undeclared_parameters(state: &mut EffectLibraryState, manifest: &EffectManifest) -> bool {
    let mut changed = false;
    let declared = |name: &String| manifest.parameters.contains_key(name);
    for assignment in state
        .effects
        .iter_mut()
        .filter(|assignment| assignment.effect == manifest.id)
    {
        let before = assignment.parameters.len();
        assignment.parameters.retain(|name, _| declared(name));
        changed |= assignment.parameters.len() != before;
        for surface in assignment.overrides.values_mut() {
            let before = surface.parameters.len();
            surface.parameters.retain(|name, _| declared(name));
            changed |= surface.parameters.len() != before;
        }
    }
    changed
}

// ---------------------------------------------------------------------------------------------
// Popup motion 2.0.0: the entrance is made of components
// ---------------------------------------------------------------------------------------------

/// The version the entrance of Popup motion was one animation to choose (`enter`): `none`, `fade`,
/// `zoom`, `grow`, `spring`, `slide`. From 2.0.0 it is a zoom (`enter-scale`), a slide (`distance`), a
/// fade (`enter-fade`) and a bounce (`enter-bounce`) that combine, in the `origin` of the zoom.
/// Whether the package installed in `directory` is a version older than that.
fn installed_package_is_before_v2(directory: &Path) -> bool {
    installed_package_major(directory).is_some_and(|major| major < 2)
}

/// The major version of the package installed in `directory`, if it can be read.
fn installed_package_major(directory: &Path) -> Option<u64> {
    let body = read_plain_utf8(
        &directory.join(MANIFEST_FILE),
        MAX_MANIFEST_BYTES,
        "Effect manifest",
    )
    .ok()?;
    let manifest = parse_manifest(&body, "installed Popup motion").ok()?;
    major_of(&manifest.version)
}

/// The major number of a version (`2.1.0` is 2).
fn major_of(version: &str) -> Option<u64> {
    version
        .split('.')
        .next()
        .and_then(|major| major.trim().parse::<u64>().ok())
}

/// What an entrance of version 1 stood for, as the components of version 2.
#[derive(Clone, Debug, PartialEq)]
struct EntranceV2 {
    scale: f64,
    distance: f64,
    fade: bool,
    bounce: f64,
    origin: String,
}

/// The defaults of version 1 (a missing value means these, not the defaults of version 2), and the
/// defaults of version 2 (a converted value equal to one is not written).
const V1_ENTER: &str = "zoom";
const V1_SCALE: f64 = 0.92;
const V1_DISTANCE: f64 = 32.;
const V1_ORIGIN: &str = "auto";
const V2_SCALE: f64 = 0.92;
const V2_DISTANCE: f64 = 0.;
const V2_ORIGIN: &str = "center";
/// A spring is a bounce of 3.5 %: the old keyframes overshot to 1.035 and undershot to 0.992.
const V1_SPRING_BOUNCE: f64 = 3.5;
/// The parameters of version 1 that version 2 does not have, or reads differently.
const V1_ENTRANCE_PARAMETERS: [&str; 4] = ["enter", "enter-scale", "distance", "origin"];

/// A length written as text (`32px`), in pixels.
fn pixels_of(value: &ParameterValue) -> Option<f64> {
    match value {
        ParameterValue::Number(number) => Some(*number),
        ParameterValue::Text(text) => text.trim().strip_suffix("px")?.trim().parse().ok(),
        _ => None,
    }
}

/// The entrance `old` (the parameters of an assignment of version 1, a missing one being the default
/// of version 1) plays, as the components of version 2.
///
/// - `none`: no zoom, no slide, no fade; `fade`: a fade alone;
/// - `zoom`: the stored scale, from the center (the zoom ignored the origin), with a fade;
/// - `grow`: the stored scale from the stored origin, with a fade;
/// - `spring`: the stored scale and travel, with a fade and a bounce of 3.5 %;
/// - `slide`: the stored travel from the stored origin, with a fade, no zoom.
fn entrance_of_v1(old: &BTreeMap<String, ParameterValue>) -> EntranceV2 {
    let word = |name: &str| match old.get(name) {
        Some(ParameterValue::Text(text)) => Some(text.clone()),
        _ => None,
    };
    let scale = match old.get("enter-scale") {
        Some(ParameterValue::Number(number)) => *number,
        _ => V1_SCALE,
    };
    let distance = old
        .get("distance")
        .and_then(pixels_of)
        .unwrap_or(V1_DISTANCE);
    let stored_origin = word("origin");
    // The origin of an animation that has no zoom and no slide to place is kept if it was written.
    let kept = || {
        stored_origin
            .clone()
            .unwrap_or_else(|| V2_ORIGIN.to_owned())
    };
    let placed = || {
        stored_origin
            .clone()
            .unwrap_or_else(|| V1_ORIGIN.to_owned())
    };
    let enter = word("enter").unwrap_or_else(|| V1_ENTER.to_owned());
    let (scale, distance, fade, bounce, origin) = match enter.as_str() {
        "none" => (1., 0., false, 0., kept()),
        "fade" => (1., 0., true, 0., kept()),
        "grow" => (scale, 0., true, 0., placed()),
        "spring" => (scale, distance, true, V1_SPRING_BOUNCE, placed()),
        "slide" => (1., distance, true, 0., placed()),
        _ => (scale, 0., true, 0., V2_ORIGIN.to_owned()),
    };
    EntranceV2 {
        scale,
        distance,
        fade,
        bounce,
        origin,
    }
}

/// Converts the parameters `parameters` of an assignment of Popup motion version 1 into those of
/// version 2, in place: `enter`, `enter-scale`, `distance` and `origin` become `enter-scale`,
/// `distance`, `enter-fade`, `enter-bounce` and `origin`, each written only where it differs from the
/// default of version 2. The rest (durations, curves, the exit) keeps its name and its meaning.
///
/// It reads its input as version 1 whatever it holds (a parameter version 2 shares by name, `distance`
/// or `origin`, would be taken for the old one), so it runs once, keyed on the version of the package
/// or of the Setup it comes from, never on parameters that are already converted.
pub(crate) fn upgrade_surface_motion_parameters(parameters: &mut BTreeMap<String, ParameterValue>) {
    let entrance = entrance_of_v1(parameters);
    for name in V1_ENTRANCE_PARAMETERS {
        parameters.remove(name);
    }
    let close = |value: f64, default: f64| (value - default).abs() < 1e-9;
    if !close(entrance.scale, V2_SCALE) {
        parameters.insert(
            "enter-scale".to_owned(),
            ParameterValue::Number(entrance.scale),
        );
    }
    if !close(entrance.distance, V2_DISTANCE) {
        parameters.insert(
            "distance".to_owned(),
            ParameterValue::Text(format!("{}px", entrance.distance)),
        );
    }
    if !entrance.fade {
        parameters.insert("enter-fade".to_owned(), ParameterValue::Boolean(false));
    }
    if entrance.bounce > 0. {
        parameters.insert(
            "enter-bounce".to_owned(),
            ParameterValue::Number(entrance.bounce),
        );
    }
    if entrance.origin != V2_ORIGIN {
        parameters.insert("origin".to_owned(), ParameterValue::Text(entrance.origin));
    }
}

/// A Setup written for Popup motion version 1 (its Effect version, or the `enter` it still names)
/// converts the same way when it is read, so that applying it gives the entrance it had.
pub(crate) fn upgrade_setup_surface_motion(effect: &mut loof_ipc::setup::SetupEffect) {
    if effect.id != SURFACE_MOTION {
        return;
    }
    let major = effect.version.as_deref().and_then(major_of);
    let before_v2 = major.is_some_and(|major| major < 2) || effect.params.contains_key("enter");
    let before_v3 = before_v2
        || major.is_some_and(|major| major < 3)
        || V2_ONLY_PARAMETERS
            .iter()
            .any(|name| effect.params.contains_key(*name));
    if !before_v3 {
        return;
    }
    let mut parameters: BTreeMap<String, ParameterValue> = BTreeMap::new();
    for (name, value) in &effect.params {
        match serde_json::from_value::<ParameterValue>(value.clone()) {
            Ok(value) => {
                parameters.insert(name.clone(), value);
            }
            // A value this core cannot read is left for the library to refuse as it would.
            Err(_) => return,
        }
    }
    if before_v2 {
        upgrade_surface_motion_parameters(&mut parameters);
    }
    upgrade_surface_motion_v2_parameters(&mut parameters);
    effect.params = parameters
        .into_iter()
        .filter_map(|(name, value)| Some((name, serde_json::to_value(value).ok()?)))
        .collect();
    // The Setup now says what it holds.
    effect.version = Some("3.0.0".to_owned());
}

// ---------------------------------------------------------------------------------------------
// Popup motion 3.0.0: the score
// ---------------------------------------------------------------------------------------------

/// From 3.0.0 every component of an entrance (zoom, slide, fade, bounce, funnel, rotation, tilt,
/// waves, folds) is switched on or off and plays on its own range and curve, and the exit mirrors
/// the entrance or has the same components of its own. Whether the package installed in
/// `directory` is a version older than that.
fn installed_package_is_before_v3(directory: &Path) -> bool {
    installed_package_major(directory).is_some_and(|major| major < 3)
}

/// The parameters of version 2 that version 3 does not have: an assignment that names one is
/// version 2's whatever its package says.
const V2_ONLY_PARAMETERS: [&str; 27] = [
    "enter-scale",
    "distance",
    "enter-fade",
    "enter-bounce",
    "enter-easing",
    "enter-curve-x1",
    "enter-curve-y1",
    "enter-curve-x2",
    "enter-curve-y2",
    "exit",
    "exit-scale",
    "exit-easing",
    "exit-curve-x1",
    "exit-curve-y1",
    "exit-curve-x2",
    "exit-curve-y2",
    "funnel-curve-x1",
    "funnel-curve-y1",
    "funnel-curve-x2",
    "funnel-curve-y2",
    "turns",
    "perspective",
    "wave-amplitude",
    "wave-count",
    "wave-speed",
    "fold-count",
    "fold-depth",
];

/// The parameters of version 2 that version 3 has too, under the same name but not the same
/// meaning (a value of a component that may be off, a boolean where there was an angle).
const V2_SHARED_PARAMETERS: [&str; 11] = [
    "origin",
    "enter-duration",
    "exit-duration",
    "exit-fade",
    "funnel-neck",
    "funnel-travel",
    "funnel-bend-end",
    "funnel-slide-start",
    "rotation",
    "tilt-x",
    "tilt-y",
];

/// The components of version 3 that have a curve of their own (the bounce and the waves have
/// their own rhythm).
const V3_CURVED: [&str; 7] = [
    "zoom", "slide", "fade", "funnel", "rotation", "tilt", "folds",
];
/// Every component of version 3.
const V3_COMPONENTS: [&str; 9] = [
    "zoom", "slide", "fade", "bounce", "funnel", "rotation", "tilt", "waves", "folds",
];
/// Where the main motion of a bouncing entrance of version 2 ended: the rest was its bounce.
const V2_BOUNCE_MAIN: f64 = 0.6;

/// The values of one component of an act of version 3: on or off, its range, its curve.
/// Values of an exit of its own, by the name of their parameter without `exit-`.
type ExitValues = Vec<(&'static str, ParameterValue)>;

#[derive(Clone, Copy, Debug, PartialEq)]
struct SpanV3 {
    on: bool,
    start: f64,
    end: f64,
    curve: [f64; 4],
}

impl SpanV3 {
    fn whole(on: bool, curve: [f64; 4]) -> Self {
        Self {
            on,
            start: 0.,
            end: 1.,
            curve,
        }
    }

    /// The same movement played backwards (`loof_style::popup_score::Span::mirrored`).
    fn mirrored(self) -> Self {
        let [x1, y1, x2, y2] = self.curve;
        Self {
            on: self.on,
            start: 1. - self.end,
            end: 1. - self.start,
            curve: [1. - x2, 1. - y2, 1. - x1, 1. - y1],
        }
    }
}

/// A number written in the parameters of version 2: a missing or unreadable one is its default.
fn v2_number(old: &BTreeMap<String, ParameterValue>, name: &str, default: f64) -> f64 {
    match old.get(name) {
        Some(ParameterValue::Number(number)) if number.is_finite() => *number,
        _ => default,
    }
}

fn v2_switch(old: &BTreeMap<String, ParameterValue>, name: &str, default: bool) -> bool {
    match old.get(name) {
        Some(ParameterValue::Boolean(on)) => *on,
        Some(ParameterValue::Number(number)) => *number >= 0.5,
        _ => default,
    }
}

fn v2_word<'a>(old: &'a BTreeMap<String, ParameterValue>, name: &str, default: &'a str) -> &'a str {
    match old.get(name) {
        Some(ParameterValue::Text(text)) => text.trim(),
        _ => default,
    }
}

fn v2_pixels(old: &BTreeMap<String, ParameterValue>, name: &str, default: f64) -> f64 {
    old.get(name).and_then(pixels_of).unwrap_or(default)
}

/// The curve of version 2's `{phase}-easing` (a named curve, its four numbers) or of its custom
/// `{phase}-curve-*`.
fn v2_curve(
    old: &BTreeMap<String, ParameterValue>,
    phase: &str,
    easing: &str,
    custom: [f64; 4],
) -> [f64; 4] {
    let word = v2_word(old, &format!("{phase}-easing"), easing);
    let named = loof_style::PopupEasing::from_word(word)
        .or_else(|| loof_style::PopupEasing::from_word(easing))
        .unwrap_or(loof_style::PopupEasing::Emphasized);
    if named == loof_style::PopupEasing::Custom {
        let [x1, y1, x2, y2] = custom;
        [
            v2_number(old, &format!("{phase}-curve-x1"), x1),
            v2_number(old, &format!("{phase}-curve-y1"), y1),
            v2_number(old, &format!("{phase}-curve-x2"), x2),
            v2_number(old, &format!("{phase}-curve-y2"), y2),
        ]
    } else {
        let curve = named.curve();
        [curve.0, curve.1, curve.2, curve.3].map(|value| tidy(f64::from(value)))
    }
}

/// A number brought back from the noise of `f32` or of a subtraction (`0.2f32` is not `0.2`).
fn tidy(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

/// The parameters of version 3 an assignment of version 2 converts into, every one of them; the
/// caller keeps those that differ from the manifest's defaults.
fn surface_motion_v3_of(old: &BTreeMap<String, ParameterValue>) -> Vec<(String, ParameterValue)> {
    let mut out: Vec<(String, ParameterValue)> = Vec::new();
    let number = |value: f64| ParameterValue::Number(tidy(value));
    let length = |value: f64| ParameterValue::Text(format!("{}px", tidy(value)));
    let put_span =
        |out: &mut Vec<(String, ParameterValue)>, name: &str, span: SpanV3, curved: bool| {
            out.push((name.to_owned(), ParameterValue::Boolean(span.on)));
            out.push((format!("{name}-start"), number(span.start)));
            out.push((format!("{name}-end"), number(span.end)));
            if curved {
                for (end, value) in ["x1", "y1", "x2", "y2"].iter().zip(span.curve) {
                    out.push((format!("{name}-curve-{end}"), number(value)));
                }
            }
        };

    // The entrance: its main motion (a zoom, a slide, a fade) on its curve, over the whole of it
    // or, when it bounced, up to where the bounce took over; the warp over the whole of it.
    let enter_curve = v2_curve(old, "enter", "emphasized", [0.2, 0.8, 0.2, 1.]);
    let scale = v2_number(old, "enter-scale", 0.92).clamp(0., 1.);
    let distance = v2_pixels(old, "distance", 0.).clamp(0., 240.);
    let fade = v2_switch(old, "enter-fade", true);
    let bounce = v2_number(old, "enter-bounce", 0.).clamp(0., 10.);
    let main_end = if bounce > 0. { V2_BOUNCE_MAIN } else { 1. };
    let main = |on: bool| SpanV3 {
        end: if on { main_end } else { 1. },
        ..SpanV3::whole(on, enter_curve)
    };
    let neck = v2_number(old, "funnel-neck", 100.).clamp(0., 100.);
    let travel = v2_number(old, "funnel-travel", 0.).clamp(0., 100.);
    let angle = v2_number(old, "rotation", 0.);
    let turns = v2_number(old, "turns", 0.);
    let tilt_x = v2_number(old, "tilt-x", 0.);
    let tilt_y = v2_number(old, "tilt-y", 0.);
    let amplitude = v2_pixels(old, "wave-amplitude", 0.);
    let folds = v2_number(old, "fold-count", 0.);
    let mut enter: Vec<(&str, SpanV3)> = vec![
        ("zoom", main(scale < 1.)),
        ("slide", main(distance > 0.)),
        ("fade", main(fade)),
        (
            "bounce",
            SpanV3 {
                start: V2_BOUNCE_MAIN,
                ..SpanV3::whole(bounce > 0., enter_curve)
            },
        ),
        (
            "funnel",
            SpanV3::whole(neck < 100. || travel > 0., enter_curve),
        ),
        (
            "rotation",
            SpanV3::whole(angle != 0. || turns != 0., enter_curve),
        ),
        (
            "tilt",
            SpanV3::whole(tilt_x != 0. || tilt_y != 0., enter_curve),
        ),
        ("waves", SpanV3::whole(amplitude > 0., enter_curve)),
        ("folds", SpanV3::whole(folds >= 1., enter_curve)),
    ];
    let on = |spans: &[(&str, SpanV3)], name: &str| {
        spans
            .iter()
            .any(|(component, span)| *component == name && span.on)
    };
    let enter_on = |name: &str| on(enter.as_slice(), name);
    // The values of a component that is on; the others take the defaults of version 3.
    let mut values: Vec<(&str, ParameterValue)> = Vec::new();
    if enter_on("zoom") {
        values.push(("zoom-from", number(scale)));
    }
    if enter_on("slide") {
        values.push(("slide-distance", length(distance)));
    }
    if enter_on("bounce") {
        values.push(("bounce-overshoot", number(bounce)));
    }
    if enter_on("funnel") {
        values.push(("funnel-neck", number(neck)));
        values.push(("funnel-travel", number(travel)));
        for (end, default) in ["x1", "y1", "x2", "y2"].iter().zip([0.45, 0., 0.55, 1.]) {
            values.push((
                match *end {
                    "x1" => "funnel-sides-x1",
                    "y1" => "funnel-sides-y1",
                    "x2" => "funnel-sides-x2",
                    _ => "funnel-sides-y2",
                },
                number(v2_number(old, &format!("funnel-curve-{end}"), default)),
            ));
        }
        values.push((
            "funnel-bend-end",
            number(v2_number(old, "funnel-bend-end", 0.5)),
        ));
        values.push((
            "funnel-slide-start",
            number(v2_number(old, "funnel-slide-start", 0.4)),
        ));
    }
    if enter_on("rotation") {
        values.push(("rotation-angle", number(angle)));
        values.push(("rotation-turns", number(turns)));
    }
    if enter_on("tilt") {
        values.push(("tilt-x", number(tilt_x)));
        values.push(("tilt-y", number(tilt_y)));
        values.push((
            "tilt-perspective",
            length(v2_pixels(old, "perspective", 800.)),
        ));
    }
    if enter_on("waves") {
        values.push(("waves-amplitude", length(amplitude)));
        values.push(("waves-count", number(v2_number(old, "wave-count", 2.))));
        values.push(("waves-speed", number(v2_number(old, "wave-speed", 1.))));
    }
    if enter_on("folds") {
        values.push(("folds-count", number(folds)));
        values.push(("folds-depth", number(v2_number(old, "fold-depth", 0.3))));
    }
    for (name, span) in &enter {
        put_span(&mut out, name, *span, V3_CURVED.contains(name));
    }
    for (name, value) in &values {
        out.push(((*name).to_owned(), value.clone()));
    }

    // Where it starts from: the two origins version 3 no longer has are the trigger.
    let origin = match v2_word(old, "origin", "center") {
        "auto" | "nearest-edge" | "trigger" => "trigger",
        "cursor" => "cursor",
        _ => "center",
    };
    out.push(("origin".to_owned(), ParameterValue::Text(origin.to_owned())));
    for (name, default) in [("enter-duration", 180.), ("exit-duration", 140.)] {
        out.push((
            name.to_owned(),
            number(v2_number(old, name, default).clamp(0., 1_200.)),
        ));
    }

    // The exit: the entrance backwards, or components of its own on the exit's curve.
    let exit_curve = v2_curve(old, "exit", "accelerate", [0.4, 0., 1., 1.]);
    let exit_fade = v2_switch(old, "exit-fade", true);
    // The components an exit of its own has on; the others are written off.
    let own = |zoom: bool, fade: bool| -> Vec<(&str, SpanV3)> {
        [("zoom", zoom), ("fade", fade)]
            .into_iter()
            .filter(|(_, on)| *on)
            .map(|(name, on)| (name, SpanV3::whole(on, exit_curve)))
            .collect()
    };
    let (mirror, exit, exit_values): (bool, Vec<(&str, SpanV3)>, ExitValues) =
        match v2_word(old, "exit", "fade") {
            "none" => (false, own(false, false), Vec::new()),
            "zoom" => (
                false,
                own(true, exit_fade),
                vec![(
                    "zoom-from",
                    number(v2_number(old, "exit-scale", 0.96).clamp(0., 1.)),
                )],
            ),
            // The entrance backwards, with a fade where it said so: the mirror itself when the
            // entrance fades as the exit did.
            "reverse" if exit_fade == fade => (true, Vec::new(), Vec::new()),
            "reverse" => {
                for (name, span) in &mut enter {
                    *span = span.mirrored();
                    if *name == "fade" {
                        *span = SpanV3::whole(exit_fade, exit_curve);
                    }
                }
                let spans: Vec<(&str, SpanV3)> =
                    enter.iter().filter(|(_, span)| span.on).copied().collect();
                (false, spans, values.clone())
            }
            _ => (false, own(false, true), Vec::new()),
        };
    out.push(("exit-mirror".to_owned(), ParameterValue::Boolean(mirror)));
    if !mirror {
        // The exit's components not named are off.
        for name in V3_COMPONENTS {
            if !exit.iter().any(|(component, _)| *component == name) {
                out.push((format!("exit-{name}"), ParameterValue::Boolean(false)));
            }
        }
        for (name, span) in &exit {
            put_span(
                &mut out,
                &format!("exit-{name}"),
                *span,
                V3_CURVED.contains(name),
            );
        }
        for (name, value) in exit_values {
            out.push((format!("exit-{name}"), value));
        }
    }
    out
}

/// Do two values of a parameter say the same (a length in text or in number, numbers within
/// noise)?
fn same_value(a: &ParameterValue, b: &ParameterValue) -> bool {
    match (a, b) {
        (ParameterValue::Number(a), ParameterValue::Number(b)) => (a - b).abs() < 1e-9,
        (ParameterValue::Text(a), ParameterValue::Text(b)) if a == b => true,
        (ParameterValue::Text(_), _) | (_, ParameterValue::Text(_)) => {
            match (pixels_of(a), pixels_of(b)) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-9,
                _ => false,
            }
        }
        (a, b) => a == b,
    }
}

/// Converts the parameters `parameters` of an assignment of Popup motion version 2 into those of
/// version 3, in place: every parameter of version 2 goes, and the score it played is written,
/// each value only where it differs from the default of version 3.
///
/// - the entrance: a zoom from `enter-scale` below 1, a slide from `distance`, the fade, the bounce
///   of `enter-bounce` (after 60 % of the time, where the main motion then ended), on the
///   entrance's curve (named or custom), which every component of the entrance that has a curve
///   takes; the funnel where it narrows or travels, the rotation, the tilt, the waves and the folds
///   where they move, over the whole entrance, with their values;
/// - the origin: `auto`, `nearest-edge` and `trigger` are the trigger;
/// - the exit: `reverse` mirrors the entrance (with its own components, the entrance mirrored,
///   where it faded differently), `fade` is a fade alone, `zoom` a zoom to `exit-scale` with a fade
///   if `exit-fade`, `none` has nothing on, all on the exit's curve.
///
/// Like [`upgrade_surface_motion_parameters`], it reads its input as version 2 whatever it holds,
/// so it runs once, keyed on the version of the package or of the Setup, or on a parameter only
/// version 2 had.
pub(crate) fn upgrade_surface_motion_v2_parameters(
    parameters: &mut BTreeMap<String, ParameterValue>,
) {
    let converted = surface_motion_v3_of(parameters);
    for name in V2_ONLY_PARAMETERS.iter().chain(V2_SHARED_PARAMETERS.iter()) {
        parameters.remove(*name);
    }
    let manifest = bundled_manifest(SURFACE_MOTION).ok();
    for (name, value) in converted {
        let default = manifest
            .as_ref()
            .and_then(|manifest| manifest.parameters.get(&name))
            .map(|spec| &spec.default);
        if default.is_none_or(|default| !same_value(default, &value)) {
            parameters.insert(name, value);
        }
    }
}

/// Converts what a Theme document (`values`, by registry id) holds of Popup motion version 2 into
/// version 3, in place, as [`upgrade_surface_motion_v2_parameters`] does for an assignment: the keys
/// of version 2 go, and the score they played is written where it differs from the defaults of
/// version 3. A Theme that names none of them (its switches alone) is left as it is: it follows the
/// defaults. Reads its input as version 2, so it runs once, keyed on the format of the document
/// (21, `crate::themes::FORMAT_VERSION`). Returns how many keys of version 2 it converted.
pub(crate) fn upgrade_theme_surface_motion_v2(values: &mut BTreeMap<String, String>) -> usize {
    const PREFIX: &str = "effects.surface-motion.";
    let names: Vec<String> = values
        .keys()
        .filter_map(|key| key.strip_prefix(PREFIX))
        .filter(|name| {
            *name == "enter"
                || V2_ONLY_PARAMETERS.contains(name)
                || V2_SHARED_PARAMETERS.contains(name)
        })
        .map(str::to_owned)
        .collect();
    if names.is_empty() {
        return 0;
    }
    // A Theme holds text: a number is read as one (a switch of version 2 is `1` or `0`, which
    // its readers take as numbers too), the rest as text (`16px`, `nearest-edge`).
    let mut parameters = BTreeMap::new();
    for name in &names {
        let Some(raw) = values.remove(&format!("{PREFIX}{name}")) else {
            continue;
        };
        let raw = raw.trim();
        let value = match raw.parse::<f64>() {
            Ok(number) if number.is_finite() => ParameterValue::Number(number),
            _ => ParameterValue::Text(raw.to_owned()),
        };
        parameters.insert(name.clone(), value);
    }
    if parameters.contains_key("enter") {
        upgrade_surface_motion_parameters(&mut parameters);
    }
    upgrade_surface_motion_v2_parameters(&mut parameters);
    for (name, value) in parameters {
        if let Some(text) = parameter_to_theme(&value) {
            values.insert(format!("{PREFIX}{name}"), text);
        }
    }
    names.len()
}

/// Converts the assignments of Popup motion to the current version, each once: to version 2 (see
/// [`upgrade_surface_motion_parameters`]) all of them when the installed package is of version 1
/// (`v1_package`), else the ones that still name `enter`, which only version 1 had; then to version
/// 3 (see [`upgrade_surface_motion_v2_parameters`]) the ones just converted, all of them when the
/// installed package is older than 3 (`v2_package`), else the ones that still name a parameter only
/// version 2 had (a library whose package was replaced but whose state could not be written). The
/// popups are one surface: Popup motion takes no override of them, so there is none to carry.
/// Returns whether anything changed.
fn migrate_surface_motion(
    state: &mut EffectLibraryState,
    v1_package: bool,
    v2_package: bool,
) -> bool {
    let mut changed = false;
    for assignment in state
        .effects
        .iter_mut()
        .filter(|assignment| assignment.effect == SURFACE_MOTION)
    {
        let names = |list: &[&str]| {
            list.iter()
                .any(|name| assignment.parameters.contains_key(*name))
        };
        let v1 = v1_package || assignment.parameters.contains_key("enter");
        let v2 = v1 || v2_package || names(&V2_ONLY_PARAMETERS);
        if !v2 {
            continue;
        }
        let before = assignment.parameters.clone();
        if v1 {
            upgrade_surface_motion_parameters(&mut assignment.parameters);
        }
        upgrade_surface_motion_v2_parameters(&mut assignment.parameters);
        changed |= before != assignment.parameters;
    }
    changed
}

/// A bundled Effect that changed id: the old id, the new one, how parameters were renamed, and the
/// switch of the new Effect that stands for the old one when several were merged into it.
type RenamedEffect = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    Option<&'static str>,
);

/// Bundled Effects that changed id. The Dock app response Effect first shipped as
/// `gloof-dock-launch`, when it only answered the launch: its parameters all keep their
/// names. (The Dock unpin Effect, once `gloof-dock-poof`, was merged into it, see
/// [`migrate_merged_bundled_effects`].)
///
/// Liquid first shipped as `gloof-dock-liquid`, when it only moved the icons of a Dock; it
/// now also opens and closes the popup surfaces. Its parameters keep their names, and the
/// assignment its scope of Docks: the popup surfaces are a second axis that starts empty.
const RENAMED_BUNDLED_EFFECTS: &[RenamedEffect] = &[
    ("gloof-dock-launch", "gloof-dock-app-response", &[], None),
    ("gloof-dock-liquid", "gloof-liquid", &[], None),
    // Windy, Rainy and Lightning are the three parts of Weather. Their settings live in the
    // Theme, which migrates through the former registry ids; an assignment carries its own over.
    (
        "gloof-windy",
        "gloof-weather",
        &[
            ("intensity", "wind_intensity"),
            ("frequency", "wind_frequency"),
            ("variability", "wind_variability"),
        ],
        Some("wind"),
    ),
    (
        "gloof-rainy",
        "gloof-weather",
        &[
            ("intensity", "rain_intensity"),
            ("size", "rain_size"),
            ("speed", "rain_speed"),
        ],
        Some("rain"),
    ),
    (
        "gloof-lightning",
        "gloof-weather",
        &[
            ("intensity", "lightning_flash"),
            ("frequency", "lightning_frequency"),
        ],
        Some("lightning"),
    ),
];

/// Retires a bundled Effect that changed id: its package goes, and its assignment carries over to
/// the new id (on or off, scope, overrides, and the parameters that still exist, renamed), so the
/// seeding that follows installs the new package without assigning it a second time. An old
/// package left in the library would make the whole library unreadable: its `[values]` name
/// tokens that no longer exist.
fn migrate_renamed_bundled_effects(
    root: &Path,
    state: &mut EffectLibraryState,
) -> Result<bool, EffectError> {
    let mut changed = false;
    for (old, new, renamed, switch) in RENAMED_BUNDLED_EFFECTS {
        if !state.bundled_effects.remove(*old) {
            continue;
        }
        changed = true;
        let new_manifest = BUNDLED_EFFECTS
            .iter()
            .map(|source| decode_import(&bundled_import(*source)))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .find(|effect| effect.manifest.id == *new)
            .map(|effect| effect.manifest);
        let rename = |name: &String| {
            renamed
                .iter()
                .find(|(from, _)| *from == name.as_str())
                .map_or_else(|| name.clone(), |(_, to)| (*to).to_owned())
        };
        let keep = |parameters: &BTreeMap<String, ParameterValue>| {
            parameters
                .iter()
                .map(|(name, value)| (rename(name), value.clone()))
                .filter(|(name, _)| {
                    new_manifest
                        .as_ref()
                        .is_some_and(|manifest| manifest.parameters.contains_key(name))
                })
                .collect::<BTreeMap<_, _>>()
        };
        // The first old assignment becomes the new one, unless the new id already has one (carried
        // over earlier, or merged from another old id): then what the old one set joins it, without
        // overriding it, and the old one on turns it on. The switch of its part says whether it was.
        let olds = state
            .effects
            .iter()
            .filter(|assignment| assignment.effect == *old)
            .cloned()
            .collect::<Vec<_>>();
        for mut assignment in olds {
            let parameters = keep(&assignment.parameters);
            let on = assignment.enabled;
            match state
                .effects
                .iter_mut()
                .find(|existing| existing.effect == *new)
            {
                Some(existing) => {
                    for (name, value) in parameters {
                        existing.parameters.entry(name).or_insert(value);
                    }
                    existing.enabled |= on;
                    if let Some(switch) = switch {
                        existing
                            .parameters
                            .insert((*switch).to_owned(), ParameterValue::Boolean(on));
                    }
                }
                None => {
                    assignment.effect = (*new).to_owned();
                    assignment.parameters = parameters;
                    for surface in assignment.overrides.values_mut() {
                        surface.parameters = keep(&surface.parameters);
                    }
                    if let Some(switch) = switch {
                        assignment
                            .parameters
                            .insert((*switch).to_owned(), ParameterValue::Boolean(on));
                    }
                    if let Some(slot) = state
                        .effects
                        .iter_mut()
                        .find(|existing| existing.effect == *old)
                    {
                        *slot = assignment;
                    }
                }
            }
        }
        state.effects.retain(|assignment| assignment.effect != *old);
        let directory = root.join(old);
        if directory.exists() {
            fs::remove_dir_all(&directory)?;
        }
    }
    Ok(changed)
}

/// The Effect that Dock app response took the Unpin and Ungroup situations over from, and the id it
/// first shipped as to development profiles.
const MERGED_DOCK_UNPIN: &str = "gloof-dock-unpin";
const MERGED_DOCK_POOF: &str = "gloof-dock-poof";
/// The Effect that took the Attention situation over from: the pulsed halo of an application
/// that asks for attention.
const MERGED_DOCK_ATTENTION: &str = "gloof-dock-attention";
/// The Effect that took the Follow situation over from: the glide of the focus indicator to
/// the application that takes the focus.
const MERGED_DOCK_FOCUS_FOLLOW: &str = "gloof-dock-focus-follow";
/// The Effect that absorbed them.
const DOCK_APP_RESPONSE: &str = "gloof-dock-app-response";
/// The two Effects that Dock organic motion took over, as one: the wave under the pointer, and
/// the way the icons move while they are dragged.
const MERGED_DOCK_MAGNIFICATION: &str = "gloof-dock-magnification";
const MERGED_DOCK_ORGANIC_DRAG: &str = "gloof-dock-organic-drag";
/// The Effect that took them over.
const DOCK_ORGANIC_MOTION: &str = "gloof-dock-organic-motion";
/// Its two choices, which turn the wave and the drag on or off, and the two settings of the wave
/// (the scale of which was the `magnification` of Dock magnification); every other setting is the
/// drag's, under the name it had.
const MAGNIFICATION_CHOICE: &str = "magnification";
const DRAG_CHOICE: &str = "drag";
const MAGNIFICATION_SETTINGS: [&str; 5] = [
    "magnification_scale",
    "influence",
    "edge_follow",
    "edge_margin",
    "edge_smoothness",
];
/// The parameters of the situations the retired Effects took with them, and the ones Dock app response had.
const UNPIN_SITUATIONS: [&str; 2] = ["unpin", "ungroup"];
const RESPONSE_SITUATIONS: [&str; 3] = ["launch", "focus", "close"];
/// The choice of animation Attention added, and the Effect's own settings it came with.
const ATTENTION_SITUATION: &str = "attention";
/// The choice Follow added, which turns the glide of the focus indicator on or off; the seven
/// settings of the Effect it was keep their names under the `follow_` prefix.
const FOLLOW_SITUATION: &str = "follow";
const FOLLOW_PREFIX: &str = "follow_";
/// Dock attention glow's pulse period, in seconds (a step of 0.1), and Dock app response's, in
/// milliseconds (a step of 50).
const ATTENTION_PERIOD_STEP: f64 = 50.;
/// Its default duration, which Dock app response expresses as a share (520/600) of its common one.
const MERGED_UNPIN_DURATION: f64 = 520.;
const RESPONSE_DURATION: f64 = 600.;

/// Is `assignment` applied on `surface`, a `kind` surface, whatever the Effect it names?
fn applies_on(
    assignment: Option<&EffectAssignment>,
    surface: &SurfaceId,
    kind: EffectTarget,
) -> bool {
    assignment.is_some_and(|assignment| {
        assignment_matches(assignment, surface, kind)
            && assignment
                .overrides
                .get(surface)
                .and_then(|value| value.enabled)
                .unwrap_or(assignment.enabled)
    })
}

/// What `assignment` sets for `surface`: its own parameters, then the override of that surface.
fn stored_on(
    assignment: Option<&EffectAssignment>,
    surface: Option<&SurfaceId>,
) -> BTreeMap<String, ParameterValue> {
    let Some(assignment) = assignment else {
        return BTreeMap::new();
    };
    let mut stored = assignment.parameters.clone();
    if let Some(value) = surface.and_then(|surface| assignment.overrides.get(surface)) {
        stored.extend(value.parameters.clone());
    }
    stored
}

/// A length parameter written as `12px` (or a bare number), in pixels.
fn pixels(value: &ParameterValue) -> Option<f64> {
    match value {
        ParameterValue::Number(number) => Some(*number),
        ParameterValue::Text(text) => text.trim().trim_end_matches("px").trim().parse().ok(),
        _ => None,
    }
}

/// A length in pixels written the way a length parameter is (`22.5px`).
fn pixel_text(value: f64) -> ParameterValue {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    ParameterValue::Text(format!("{text}px"))
}

/// What Dock app response resolves to for one surface (or for the assignment itself), every parameter by
/// name, given what the retired Effects stored there (`response`: Dock app response's own, `unpin`: Dock
/// unpin's) and whether each of the two still applies.
///
/// - A situation of an Effect that did not apply there is `none`: merging two Effects must not start
///   an animation the user never had.
/// - The three common parameters have one value: the `intensity` is Dock app response's. The `color` and
///   the `duration` are Dock app response's when it set one, else the one Dock unpin set (its duration,
///   520 ms by default, becomes the same share of the common one that an Unpin takes of it:
///   520/600).
/// - `spread` is the spread Dock unpin showed, now multiplied by the intensity: it is divided by it
///   (to the nearest pixel, the step of the parameter), so that the particles travel as far as they
///   did.
fn merged_parameters(
    manifest: &EffectManifest,
    response: &BTreeMap<String, ParameterValue>,
    unpin: &BTreeMap<String, ParameterValue>,
    response_applies: bool,
    unpin_applies: bool,
) -> BTreeMap<String, ParameterValue> {
    let default_of = |name: &str| {
        manifest
            .parameters
            .get(name)
            .map(|spec| spec.default.clone())
    };
    let mut merged: BTreeMap<String, ParameterValue> = manifest
        .parameters
        .iter()
        .map(|(name, spec)| (name.clone(), spec.default.clone()))
        .collect();
    let none = || ParameterValue::Text("none".to_owned());
    for (names, stored, applies) in [
        (&RESPONSE_SITUATIONS[..], response, response_applies),
        (&UNPIN_SITUATIONS[..], unpin, unpin_applies),
    ] {
        for name in names {
            if !applies {
                merged.insert((*name).to_owned(), none());
            } else if let Some(value) = stored.get(*name) {
                merged.insert((*name).to_owned(), value.clone());
            }
        }
    }
    for name in ["intensity", "timeout"] {
        if let Some(value) = response.get(name) {
            merged.insert(name.to_owned(), value.clone());
        }
    }
    if let Some(value) = unpin.get("particles") {
        merged.insert("particles".to_owned(), value.clone());
    }
    // The colour: Dock app response's own choice first, else Dock unpin's.
    let customised = |stored: &BTreeMap<String, ParameterValue>, name: &str| {
        stored
            .get(name)
            .filter(|value| Some(*value) != default_of(name).as_ref())
            .cloned()
    };
    if let Some(color) = customised(response, "color").or_else(|| customised(unpin, "color")) {
        merged.insert("color".to_owned(), color);
    }
    // The duration, the same way; Dock unpin's own one is rescaled to the common reference.
    let duration = customised(response, "duration").or_else(|| match unpin.get("duration") {
        Some(ParameterValue::Number(ms)) if (*ms - MERGED_UNPIN_DURATION).abs() > 1e-6 => {
            // On the 10 ms step of the parameter.
            let rescaled = ms * RESPONSE_DURATION / MERGED_UNPIN_DURATION;
            Some(ParameterValue::Number(
                ((rescaled / 10.).round() * 10.).clamp(300., 1_500.),
            ))
        }
        _ => None,
    });
    if let Some(duration) = duration {
        merged.insert("duration".to_owned(), duration);
    }
    // The spread: what Dock unpin showed, over the intensity that now multiplies it.
    let intensity = match merged.get("intensity") {
        Some(ParameterValue::Number(intensity)) if *intensity > 0. => *intensity,
        _ => 1.,
    };
    if let Some(spread) = unpin.get("spread").and_then(pixels) {
        merged.insert(
            "spread".to_owned(),
            pixel_text((spread / intensity).round().clamp(8., 96.)),
        );
    } else if (intensity - 1.).abs() > 1e-6 {
        merged.insert(
            "spread".to_owned(),
            pixel_text((30. / intensity).round().clamp(8., 96.)),
        );
    }
    merged
        .into_iter()
        .filter(|(name, value)| validate_parameter(manifest, name, value).is_ok())
        .collect()
}

/// What Dock app response resolves to for one surface, given what it stored there, what a retired Effect
/// stored there, and whether each of the two still applies: [`merged_parameters`] for Dock unpin,
/// [`merged_attention_parameters`] for Dock attention glow, [`merged_follow_parameters`] for Dock
/// focus follow.
type MergedParameters = fn(
    &EffectManifest,
    &BTreeMap<String, ParameterValue>,
    &BTreeMap<String, ParameterValue>,
    bool,
    bool,
) -> BTreeMap<String, ParameterValue>;

/// What Dock app response resolves to for one surface when the retired Effect is Dock attention glow.
///
/// - What Dock app response stored stays; its situations are `none` where it did not apply (merging two
///   Effects must not start an animation the user never had), and the Attention situation is `none`
///   where the Effect it was did not apply: an icon that was not told by a glow stays untold.
/// - The three settings of the glow carry over to the ones Attention has: `color` to
///   `attention-color`, `duration` (seconds, step 0.1) to `attention-period` (milliseconds, step 50)
///   and `glow` to `attention-glow`. They keep their values, so that the halo looks and pulses as it
///   did: the default one, the Glow, is the animation Attention starts with.
fn merged_attention_parameters(
    manifest: &EffectManifest,
    response: &BTreeMap<String, ParameterValue>,
    attention: &BTreeMap<String, ParameterValue>,
    response_applies: bool,
    attention_applies: bool,
) -> BTreeMap<String, ParameterValue> {
    let mut merged: BTreeMap<String, ParameterValue> = manifest
        .parameters
        .iter()
        .map(|(name, spec)| (name.clone(), spec.default.clone()))
        .collect();
    for (name, value) in response {
        if manifest.parameters.contains_key(name) {
            merged.insert(name.clone(), value.clone());
        }
    }
    let none = || ParameterValue::Text("none".to_owned());
    if !response_applies {
        for name in RESPONSE_SITUATIONS.iter().chain(&UNPIN_SITUATIONS) {
            merged.insert((*name).to_owned(), none());
        }
    }
    if !attention_applies {
        merged.insert(ATTENTION_SITUATION.to_owned(), none());
    }
    if let Some(color) = attention.get("color") {
        merged.insert("attention-color".to_owned(), color.clone());
    }
    if let Some(ParameterValue::Number(seconds)) = attention.get("duration") {
        let milliseconds =
            (seconds * 1_000. / ATTENTION_PERIOD_STEP).round() * ATTENTION_PERIOD_STEP;
        merged.insert(
            "attention-period".to_owned(),
            ParameterValue::Number(milliseconds.clamp(200., 5_000.)),
        );
    }
    if let Some(glow) = attention.get("glow") {
        merged.insert("attention-glow".to_owned(), glow.clone());
    }
    merged
        .into_iter()
        .filter(|(name, value)| validate_parameter(manifest, name, value).is_ok())
        .collect()
}

/// What Dock app response resolves to for one surface when the retired Effect is Dock focus follow.
///
/// - What Dock app response stored stays; all its other situations are `none` where it did not apply
///   (merging two Effects must not start an animation the user never had).
/// - Follow is `none` where Dock focus follow did not apply: the focus indicator then jumps, as it
///   did. Where it applied, Follow is `slide` (the default) and its seven settings are the ones the
///   retired Effect stored (`retired` is renamed beforehand: `duration_ms` is `follow_duration_ms`),
///   so that the indicator glides, stretches and lands as it did.
fn merged_follow_parameters(
    manifest: &EffectManifest,
    response: &BTreeMap<String, ParameterValue>,
    follow: &BTreeMap<String, ParameterValue>,
    response_applies: bool,
    follow_applies: bool,
) -> BTreeMap<String, ParameterValue> {
    let mut merged: BTreeMap<String, ParameterValue> = manifest
        .parameters
        .iter()
        .map(|(name, spec)| (name.clone(), spec.default.clone()))
        .collect();
    for (name, value) in response {
        if manifest.parameters.contains_key(name) {
            merged.insert(name.clone(), value.clone());
        }
    }
    let none = || ParameterValue::Text("none".to_owned());
    if !response_applies {
        for name in RESPONSE_SITUATIONS
            .iter()
            .chain(&UNPIN_SITUATIONS)
            .chain(&[ATTENTION_SITUATION])
        {
            merged.insert((*name).to_owned(), none());
        }
    }
    if !follow_applies {
        merged.insert(FOLLOW_SITUATION.to_owned(), none());
    }
    for (name, value) in follow {
        if name.starts_with(FOLLOW_PREFIX) {
            merged.insert(name.clone(), value.clone());
        }
    }
    merged
        .into_iter()
        .filter(|(name, value)| validate_parameter(manifest, name, value).is_ok())
        .collect()
}

/// What Dock organic motion resolves to for one surface, given what each of the two Effects it took
/// over stored there (`magnification`: Dock magnification's, its `magnification` renamed
/// `magnification_scale` beforehand; `drag`: Dock organic drag's) and whether each still applies.
///
/// - The settings of each Effect carry over under the name they had, so that the wave and the drag
///   look and move as they did.
/// - Magnification is `none` where Dock magnification did not apply and Drag is `none` where Dock
///   organic drag did not: the host then gives the icons the size, and the drag the movement, they
///   have without that Effect. Where one applied, the choice is the default one.
fn merged_organic_motion_parameters(
    manifest: &EffectManifest,
    magnification: &BTreeMap<String, ParameterValue>,
    drag: &BTreeMap<String, ParameterValue>,
    magnification_applies: bool,
    drag_applies: bool,
) -> BTreeMap<String, ParameterValue> {
    let mut merged: BTreeMap<String, ParameterValue> = manifest
        .parameters
        .iter()
        .map(|(name, spec)| (name.clone(), spec.default.clone()))
        .collect();
    let is_wave = |name: &str| MAGNIFICATION_SETTINGS.contains(&name);
    for (name, value) in magnification {
        if is_wave(name) && manifest.parameters.contains_key(name) {
            merged.insert(name.clone(), value.clone());
        }
    }
    for (name, value) in drag {
        if !is_wave(name)
            && name != MAGNIFICATION_CHOICE
            && name != DRAG_CHOICE
            && manifest.parameters.contains_key(name)
        {
            merged.insert(name.clone(), value.clone());
        }
    }
    let none = || ParameterValue::Text("none".to_owned());
    if !magnification_applies {
        merged.insert(MAGNIFICATION_CHOICE.to_owned(), none());
    }
    if !drag_applies {
        merged.insert(DRAG_CHOICE.to_owned(), none());
    }
    merged
        .into_iter()
        .filter(|(name, value)| validate_parameter(manifest, name, value).is_ok())
        .collect()
}

/// Merges what two Effects assigned (`response`: the assignment of the Effect `target`, or the first
/// of the two Effects it takes over; `retired`: a retired Effect, Dock unpin, Dock attention glow or
/// Dock focus follow when `target` is Dock app response, Dock organic drag when it is Dock organic
/// motion, `merged_of` telling how each surface resolves) into
/// the one assignment of `target`, so that every surface looks and animates exactly as it did:
///
/// - the scope is the union of the two scopes (`all_docks` when either was);
/// - the assignment is on if either was; each situation that its former Effect did not apply on a
///   surface is `none` there (in the assignment, or in the override of that surface);
/// - the surface overrides of both carry over, the parameters of Dock unpin renamed to App
///   response's; the situations of an Effect that is off are `none`, but kept as they were when both
///   are off, so that turning the Effect back on gives the user their choices back.
///
/// `None` when neither exists.
fn merge_into_effect(
    target: &str,
    response: Option<&EffectAssignment>,
    retired: Option<&EffectAssignment>,
    manifest: &EffectManifest,
    surfaces: &SurfaceSet,
    merged_of: MergedParameters,
) -> Option<EffectAssignment> {
    if response.is_none() && retired.is_none() {
        return None;
    }
    let scope = match (response.map(|a| &a.scope), retired.map(|a| &a.scope)) {
        (Some(left), Some(right)) if left == right => left.clone(),
        (Some(left @ (AssignmentScope::AllDocks | AssignmentScope::AllSurfaces)), _) => {
            left.clone()
        }
        (_, Some(right @ (AssignmentScope::AllDocks | AssignmentScope::AllSurfaces))) => {
            right.clone()
        }
        (
            Some(AssignmentScope::Surfaces { ids: left }),
            Some(AssignmentScope::Surfaces { ids: right }),
        ) => AssignmentScope::Surfaces {
            ids: left.union(right).cloned().collect(),
        },
        (Some(only), None) | (None, Some(only)) => only.clone(),
        (Some(left), Some(_)) => left.clone(),
        (None, None) => return None,
    };
    let response_on = response.is_some_and(|a| a.enabled);
    let retired_on = retired.is_some_and(|a| a.enabled);
    let anything_on = response_on || retired_on;
    // Both off: nothing runs, so nothing is silenced; the choices wait for the Effect to be turned on.
    let keep = |applies: bool| applies || !anything_on;
    let baseline = merged_of(
        manifest,
        &stored_on(response, None),
        &stored_on(retired, None),
        keep(response_on),
        keep(retired_on),
    );
    let default_of = |name: &str| manifest.parameters.get(name).map(|spec| &spec.default);
    let mut merged = EffectAssignment {
        effect: target.to_owned(),
        enabled: anything_on,
        scope,
        parameters: baseline
            .iter()
            .filter(|(name, value)| Some(*value) != default_of(name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        overrides: BTreeMap::new(),
        presentations: BTreeSet::new(),
    };
    // The surfaces: every one a scope or an override names.
    let mut named: BTreeSet<SurfaceId> = surfaces
        .iter()
        .filter(|(_, kind)| **kind == EffectTarget::Dock)
        .map(|(id, _)| id.clone())
        .collect();
    for assignment in [response, retired].into_iter().flatten() {
        named.extend(assignment.overrides.keys().cloned());
    }
    for surface in named {
        let kind = surfaces
            .get(&surface)
            .copied()
            .unwrap_or(EffectTarget::Dock);
        if kind != EffectTarget::Dock {
            continue;
        }
        let (response_here, retired_here) = (
            applies_on(response, &surface, kind),
            applies_on(retired, &surface, kind),
        );
        let here = response_here || retired_here;
        let desired = merged_of(
            manifest,
            &stored_on(response, Some(&surface)),
            &stored_on(retired, Some(&surface)),
            response_here || !here,
            retired_here || !here,
        );
        let in_scope = scope_matches(&merged.scope, &surface, kind);
        if !in_scope {
            continue;
        }
        let parameters: BTreeMap<String, ParameterValue> = desired
            .into_iter()
            .filter(|(name, value)| baseline.get(name) != Some(value))
            .collect();
        let enabled = (here != merged.enabled).then_some(here);
        if enabled.is_some() || !parameters.is_empty() {
            merged.overrides.insert(
                surface,
                SurfaceOverride {
                    enabled,
                    parameters,
                },
            );
        }
    }
    Some(merged)
}

/// Retires the Effects Dock app response took situations over from: Dock unpin (`gloof-dock-unpin`, and
/// `gloof-dock-poof`, its first id), merged into it, then Dock attention glow
/// (`gloof-dock-attention`), merged into it, then Dock focus follow (`gloof-dock-focus-follow`)
/// merged into it. Each one's package goes, and its assignment
/// merges with Dock app response's so that nothing visible changes (see [`merge_into_effect`]).
///
/// - A situation of a retired Effect that was off (on a Dock, or altogether) becomes `none` there:
///   the Unpin and the Ungroup of a Dock where Dock unpin was off, the Attention of one where Dock
///   attention glow was off, the Follow of one where Dock focus follow was off (the focus indicator
///   then jumps).
/// - An Dock app response that was off stays off for its other situations where the retired Effect was on:
///   they are `none`, and only what the retired Effect did plays.
/// - A profile that never had Dock app response gets it as any new Effect (on, on every Dock) with the
///   choices of the Effect it merges.
///
/// An old package left in the library would make the whole library unreadable: its `[values]` name
/// registry ids that no longer exist. Once a retired id has gone from the list of the Effects the
/// library has seeded, there is nothing left to merge: opening again changes nothing.
fn migrate_merged_bundled_effects(
    root: &Path,
    state: &mut EffectLibraryState,
    surfaces: &SurfaceSet,
) -> Result<bool, EffectError> {
    let mut changed = migrate_merged_effect(
        root,
        state,
        surfaces,
        &[MERGED_DOCK_UNPIN, MERGED_DOCK_POOF],
        // The first package's `puffs` is today's `particles`.
        |id, name| {
            if id == MERGED_DOCK_POOF && name == "puffs" {
                "particles".to_owned()
            } else {
                name.to_owned()
            }
        },
        merged_parameters,
    )?;
    changed |= migrate_merged_effect(
        root,
        state,
        surfaces,
        &[MERGED_DOCK_ATTENTION],
        |_, name| name.to_owned(),
        merged_attention_parameters,
    )?;
    changed |= migrate_merged_effect(
        root,
        state,
        surfaces,
        &[MERGED_DOCK_FOCUS_FOLLOW],
        // Its seven settings keep their names under the prefix of the situation.
        |_, name| format!("{FOLLOW_PREFIX}{name}"),
        merged_follow_parameters,
    )?;
    changed |= migrate_merged_organic_motion(root, state, surfaces)?;
    Ok(changed)
}

/// The manifest of the bundled Effect `id`.
fn bundled_manifest(id: &str) -> Result<EffectManifest, EffectError> {
    BUNDLED_EFFECTS
        .iter()
        .map(|source| decode_import(&bundled_import(*source)))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find(|effect| effect.manifest.id == id)
        .map(|effect| effect.manifest)
        .ok_or_else(|| EffectError::Invalid(format!("Effect `{id}` is not bundled")))
}

/// Takes the assignment of the retired Effect `id` out of the library (its parameters renamed with
/// `rename`, which is given the id and the name) and removes its package.
fn take_retired_assignment(
    root: &Path,
    state: &mut EffectLibraryState,
    id: &str,
    rename: fn(&str, &str) -> String,
) -> Result<Option<EffectAssignment>, EffectError> {
    let (taken, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut state.effects)
        .into_iter()
        .partition(|assignment| assignment.effect == id);
    state.effects = kept;
    let assignment = taken.into_iter().next().map(|mut assignment| {
        let renamed = |parameters: &BTreeMap<String, ParameterValue>| {
            parameters
                .iter()
                .map(|(name, value)| (rename(id, name), value.clone()))
                .collect::<BTreeMap<_, _>>()
        };
        assignment.parameters = renamed(&assignment.parameters);
        for value in assignment.overrides.values_mut() {
            value.parameters = renamed(&value.parameters);
        }
        assignment
    });
    let directory = root.join(id);
    if directory.exists() {
        fs::remove_dir_all(&directory)?;
    }
    Ok(assignment)
}

/// Retires Dock magnification (`gloof-dock-magnification`) and Dock organic drag
/// (`gloof-dock-organic-drag`), merged into Dock organic motion (`gloof-dock-organic-motion`).
/// Their two packages go, and their two assignments merge into the one of the new Effect, so
/// that nothing visible changes (see [`merge_into_effect`], [`merged_organic_motion_parameters`]):
///
/// - the scope is the union of the two; the assignment is on if either was;
/// - Magnification is `none` where Dock magnification was off or did not apply (altogether, or on one
///   Dock by its overrides), and Drag is `none` where Dock organic drag was;
/// - the settings and the overrides of both carry over, the scale of the wave under
///   `magnification_scale`;
/// - an Effect that the library had never seeded (a profile of an older release) counts as a new
///   bundled Effect: on, on every Dock; one it had seeded without an assignment was turned off.
///
/// Nothing happens unless the library seeded one of the two; once they have left the list of the
/// Effects it has seeded, opening again changes nothing.
fn migrate_merged_organic_motion(
    root: &Path,
    state: &mut EffectLibraryState,
    surfaces: &SurfaceSet,
) -> Result<bool, EffectError> {
    let seeded = [MERGED_DOCK_MAGNIFICATION, MERGED_DOCK_ORGANIC_DRAG]
        .map(|id| state.bundled_effects.remove(id));
    if !seeded.contains(&true) {
        return Ok(false);
    }
    let manifest = bundled_manifest(DOCK_ORGANIC_MOTION)?;
    let first = state
        .effects
        .iter()
        .position(|assignment| {
            assignment.effect == MERGED_DOCK_MAGNIFICATION
                || assignment.effect == MERGED_DOCK_ORGANIC_DRAG
        })
        .unwrap_or(state.effects.len());
    let mut assignments = Vec::new();
    for (id, was_seeded, rename) in [
        (
            MERGED_DOCK_MAGNIFICATION,
            seeded[0],
            (|_, name| match name {
                MAGNIFICATION_CHOICE => "magnification_scale".to_owned(),
                // The edge of the background over the magnified icons, named apart from
                // the Follow of Dock app response.
                "follow" => "edge_follow".to_owned(),
                "margin" => "edge_margin".to_owned(),
                "smoothness" => "edge_smoothness".to_owned(),
                _ => name.to_owned(),
            }) as fn(&str, &str) -> String,
        ),
        (MERGED_DOCK_ORGANIC_DRAG, seeded[1], |_, name| {
            name.to_owned()
        }),
    ] {
        let taken = take_retired_assignment(root, state, id, rename)?;
        // Seeded and not assigned: turned off. Never seeded: new, so on.
        assignments.push(taken.or_else(|| {
            default_bundled_scope(&manifest, surfaces).map(|scope| EffectAssignment {
                effect: id.to_owned(),
                enabled: !was_seeded,
                scope,
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            })
        }));
    }
    if let Some(merged) = merge_into_effect(
        DOCK_ORGANIC_MOTION,
        assignments[0].as_ref(),
        assignments[1].as_ref(),
        &manifest,
        surfaces,
        merged_organic_motion_parameters,
    ) && !state
        .effects
        .iter()
        .any(|assignment| assignment.effect == DOCK_ORGANIC_MOTION)
    {
        state.effects.insert(first.min(state.effects.len()), merged);
    }
    Ok(true)
}

/// Retires the bundled Effects `retired` (the ids one Effect went by), merged into Dock app response:
/// see [`migrate_merged_bundled_effects`]. `rename` says what a parameter of the retired Effect is
/// called, given its id, before `merged_of` merges what it stored.
fn migrate_merged_effect(
    root: &Path,
    state: &mut EffectLibraryState,
    surfaces: &SurfaceSet,
    retired: &[&str],
    rename: fn(&str, &str) -> String,
    merged_of: MergedParameters,
) -> Result<bool, EffectError> {
    let retired: Vec<&str> = retired
        .iter()
        .copied()
        .filter(|id| state.bundled_effects.remove(*id))
        .collect();
    if retired.is_empty() {
        return Ok(false);
    }
    let manifest = bundled_manifest(DOCK_APP_RESPONSE)?;
    // The retired Effect's assignment: the first of its ids that has one.
    let mut taken_over: Option<EffectAssignment> = None;
    for id in &retired {
        let taken = take_retired_assignment(root, state, id, rename)?;
        if taken_over.is_none() {
            taken_over = taken;
        }
    }
    let position = state
        .effects
        .iter()
        .position(|assignment| assignment.effect == DOCK_APP_RESPONSE);
    let existing = position.map(|position| state.effects.remove(position));
    // Dock app response was never assigned in a profile that never had it: it comes on, as any new Effect.
    let adopted = existing.is_none()
        && !state.bundled_effects.contains(DOCK_APP_RESPONSE)
        && default_bundled_scope(&manifest, surfaces).is_some();
    let response = existing.or_else(|| {
        adopted
            .then(|| default_bundled_scope(&manifest, surfaces))
            .flatten()
            .map(|scope| EffectAssignment {
                effect: DOCK_APP_RESPONSE.to_owned(),
                enabled: true,
                scope,
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            })
    });
    if let Some(merged) = merge_into_effect(
        DOCK_APP_RESPONSE,
        response.as_ref(),
        taken_over.as_ref(),
        &manifest,
        surfaces,
        merged_of,
    ) {
        let at = position
            .unwrap_or(state.effects.len())
            .min(state.effects.len());
        state.effects.insert(at, merged);
    }
    Ok(true)
}

/// The assignments a library seeded for the bundled Effects before the Theme carried them:
/// what a profile of that time still holds, for the tests of its migration and of the
/// Effects section of a save. Liquid was seeded off.
#[cfg(test)]
pub(crate) fn legacy_seeded_assignments(surfaces: &SurfaceSet) -> Vec<EffectAssignment> {
    BUNDLED_EFFECTS
        .iter()
        .filter_map(|source| {
            let manifest = parse_manifest(source.manifest, "bundled effect.toml").ok()?;
            let scope = default_bundled_scope(&manifest, surfaces)?;
            Some(EffectAssignment {
                enabled: manifest.id != BUNDLED_LIQUID_ID,
                effect: manifest.id,
                scope,
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            })
        })
        .collect()
}

fn default_bundled_scope(
    manifest: &EffectManifest,
    surfaces: &SurfaceSet,
) -> Option<AssignmentScope> {
    // An Effect with several targets is first activated on the first one; Settings then extends it
    // to the chosen surfaces. An Effect that also has the popups (Liquid) starts on its Docks: it
    // reaches a Bar only once the user chooses one.
    let pairs = manifest.targets.contains(&EffectTarget::Surfaces)
        && manifest.targets.contains(&EffectTarget::Dock);
    let target = if pairs {
        EffectTarget::Dock
    } else {
        *manifest.targets.first()?
    };
    if !surfaces.values().any(|kind| targets_kind(target, *kind)) {
        return None;
    }
    match target {
        EffectTarget::Bar => Some(AssignmentScope::AllBars),
        EffectTarget::Dock => Some(AssignmentScope::AllDocks),
        EffectTarget::NotificationPanel => Some(AssignmentScope::AllNotificationPanels),
        EffectTarget::Surfaces => Some(AssignmentScope::all_presentations()),
    }
}

fn install_bundled_effect(
    root: &Path,
    effect: &InstalledEffect,
    import: &EffectImport,
    created: &mut Vec<PathBuf>,
) -> Result<(), EffectError> {
    created.push(install_package(root, effect, import, "seed")?);
    Ok(())
}

fn replace_bundled_effect(
    root: &Path,
    effect: &InstalledEffect,
    import: &EffectImport,
) -> Result<(), EffectError> {
    let destination = root.join(&effect.manifest.id);
    let transaction = format!(
        "update-{}-{}",
        std::process::id(),
        TRANSACTION_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let stage = root.join(format!(".{}.{}.stage", effect.manifest.id, transaction));
    let backup = root.join(format!(".{}.{}.backup", effect.manifest.id, transaction));
    fs::create_dir(&stage)?;
    let result = (|| {
        config::write_atomic(&stage.join(MANIFEST_FILE), &import.manifest)?;
        loof_winsys::fs::rename(&destination, &backup)?;
        if let Err(error) = loof_winsys::fs::rename(&stage, &destination) {
            let _ = loof_winsys::fs::rename(&backup, &destination);
            return Err(error.into());
        }
        // A locked backup must not invalidate the package that has already been published. Hidden
        // transaction directories are ignored by catalog loading and can be cleaned on a later run.
        let _ = fs::remove_dir_all(&backup);
        Ok::<(), EffectError>(())
    })();
    if result.is_err() && stage.exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

fn package_matches_source(directory: &Path, import: &EffectImport) -> bool {
    fs::read_to_string(directory.join(MANIFEST_FILE)).is_ok_and(|body| body == import.manifest)
}

fn load_catalog(root: &Path, surfaces: &SurfaceSet) -> Result<EffectCatalog, EffectError> {
    validate_directory(root, "Effect library root")?;
    let state_body = read_plain_utf8(&root.join(STATE_FILE), MAX_STATE_BYTES, "Effect state")?;
    let state: EffectLibraryState = toml::from_str(&state_body)?;
    if state.format != LIBRARY_FORMAT_VERSION {
        return Err(EffectError::Invalid(format!(
            "Effect library format {} is newer than supported format {LIBRARY_FORMAT_VERSION}",
            state.format
        )));
    }

    // Each package loads on its own. One that fails is set aside with its reason instead of
    // making the whole library unavailable; the others keep applying.
    let mut installed = BTreeMap::new();
    let mut invalid = BTreeMap::new();
    let mut entries = fs::read_dir(root)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        match load_package(&entry) {
            Ok(Some(effect)) => {
                installed.insert(name, effect);
            }
            Ok(None) => {}
            Err(error) => {
                invalid.insert(name, error.to_string());
            }
        }
    }
    let catalog = EffectCatalog {
        state,
        installed,
        invalid,
    };
    validate_stored_catalog(&catalog, surfaces)?;
    Ok(catalog)
}

/// One entry of the library root: `None` for a plain file (not a package), the package once it
/// passes every check, or why it cannot be used. The installed id is the directory name.
fn load_package(entry: &fs::DirEntry) -> Result<Option<InstalledEffect>, EffectError> {
    let file_type = entry.file_type()?;
    if file_type.is_symlink() {
        return Err(EffectError::Invalid(format!(
            "Effect library entry `{}` cannot be a link",
            entry.path().display()
        )));
    }
    if !file_type.is_dir() {
        return Ok(None);
    }
    let directory = entry.path();
    validate_directory(&directory, "Effect package directory")?;
    let manifest_body = read_plain_utf8(
        &directory.join(MANIFEST_FILE),
        MAX_MANIFEST_BYTES,
        "Effect manifest",
    )?;
    let manifest = parse_manifest(
        &manifest_body,
        &format!(
            "Effect manifest `{}`",
            directory.join(MANIFEST_FILE).display()
        ),
    )?;
    validate_manifest(&manifest)?;
    let directory_name = entry.file_name().to_string_lossy().into_owned();
    if manifest.id != directory_name {
        return Err(EffectError::Invalid(format!(
            "Effect directory `{directory_name}` contains manifest for `{}`",
            manifest.id
        )));
    }
    Ok(Some(InstalledEffect { manifest }))
}

/// What an assignment carries that the runtime tolerates — it applies what still makes sense —
/// but a draft may not introduce (as for surfaces).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
    /// A `surfaces` scope id or an `overrides` key that does not resolve: that reference is inert.
    Surface {
        surface: SurfaceId,
        /// The reference is an `overrides` key rather than a `surfaces` scope id.
        in_override: bool,
    },
    /// A parameter value the Effect refuses: the assignment-level value (or the default) applies.
    Parameter {
        /// The override that carries it, `None` for the assignment itself.
        surface: Option<SurfaceId>,
        name: String,
    },
    /// A scope the Effect cannot use: the assignment applies nowhere.
    Scope,
    /// An override of a surface outside the scope: it is ignored.
    Override { surface: SurfaceId },
    /// The assigned Effect is not installed: the assignment applies nowhere.
    Missing,
    /// Two Effects own the same zone on a surface: the second (by id) is left out there.
    Conflict(EffectConflict),
}

/// One [`Problem`] of one assignment, with its readable message.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Unresolved {
    effect: String,
    problem: Problem,
    message: String,
}

impl Unresolved {
    fn new(effect: &str, problem: Problem, message: String) -> Self {
        Self {
            effect: effect.to_owned(),
            problem,
            message,
        }
    }
}

/// Turns the problems a write may not carry into its error: a structural flaw first, then zone
/// conflicts (all of them), then unresolved surfaces.
fn refuse(problems: Vec<Unresolved>) -> Result<(), EffectError> {
    if let Some(problem) = problems.iter().find(|problem| {
        !matches!(
            problem.problem,
            Problem::Surface { .. } | Problem::Conflict(_)
        )
    }) {
        return Err(EffectError::Invalid(problem.message.clone()));
    }
    let conflicts = problems
        .iter()
        .filter_map(|problem| match &problem.problem {
            Problem::Conflict(conflict) => Some(conflict.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    if !conflicts.is_empty() {
        return Err(EffectError::Conflict(conflicts));
    }
    match problems.into_iter().next() {
        Some(problem) => Err(EffectError::Invalid(problem.message)),
        None => Ok(()),
    }
}

/// Strict validation, for anything that is about to be written: every reference must resolve
/// against `surfaces`, every value and scope must be valid, and no zone may be disputed.
fn validate_catalog(catalog: &EffectCatalog, surfaces: &SurfaceSet) -> Result<(), EffectError> {
    refuse(check_catalog(catalog, surfaces)?)
}

/// Validation of a candidate about to be written over `current`: strict, except for a problem
/// `current` already stores (same Effect, same place, same value — see [`stored_problem`]). A
/// stale reference, value, scope or zone conflict already on disk stays as it is and only degrades
/// what applies, so it never blocks an unrelated edit; only a new one is refused.
fn validate_candidate(
    candidate: &EffectCatalog,
    surfaces: &SurfaceSet,
    current: &EffectCatalog,
) -> Result<(), EffectError> {
    let current_conflicts = conflicts_for(current, surfaces);
    let new = check_catalog(candidate, surfaces)?
        .into_iter()
        .filter(|problem| !stored_problem(candidate, current, &current_conflicts, problem))
        .collect();
    refuse(new)
}

/// `current` already carries `problem` of `candidate`.
fn stored_problem(
    candidate: &EffectCatalog,
    current: &EffectCatalog,
    current_conflicts: &[EffectConflict],
    problem: &Unresolved,
) -> bool {
    let stored = current
        .state
        .effects
        .iter()
        .find(|assignment| assignment.effect == problem.effect);
    let drafted = candidate
        .state
        .effects
        .iter()
        .find(|assignment| assignment.effect == problem.effect);
    let (Some(stored), Some(drafted)) = (stored, drafted) else {
        return false;
    };
    match &problem.problem {
        Problem::Surface {
            surface,
            in_override: false,
        } => stored
            .scope
            .named_ids()
            .is_some_and(|ids| ids.contains(surface)),
        Problem::Surface {
            surface,
            in_override: true,
        } => stored.overrides.contains_key(surface),
        Problem::Parameter { surface, name } => {
            let value = |assignment: &EffectAssignment| match surface {
                None => assignment.parameters.get(name).cloned(),
                Some(surface) => assignment
                    .overrides
                    .get(surface)
                    .and_then(|value| value.parameters.get(name).cloned()),
            };
            value(stored).is_some() && value(stored) == value(drafted)
        }
        Problem::Scope => {
            stored.scope == drafted.scope && stored.presentations == drafted.presentations
        }
        Problem::Override { surface } => {
            stored.scope == drafted.scope && stored.overrides.contains_key(surface)
        }
        Problem::Missing => true,
        Problem::Conflict(conflict) => current_conflicts.contains(conflict),
    }
}

/// Tolerant validation, for a library already on disk: only a duplicated assignment is an error.
/// Everything else a stored assignment can get wrong only degrades what applies and is reported
/// by [`catalog_diagnostics`]. One stale assignment must not make the whole library unavailable.
fn validate_stored_catalog(
    catalog: &EffectCatalog,
    surfaces: &SurfaceSet,
) -> Result<(), EffectError> {
    check_catalog(catalog, surfaces).map(drop)
}

/// The problems [`validate_stored_catalog`] tolerates.
fn catalog_problems(catalog: &EffectCatalog, surfaces: &SurfaceSet) -> Vec<Unresolved> {
    check_catalog(catalog, surfaces).unwrap_or_default()
}

/// The problems [`validate_stored_catalog`] tolerates, as readable messages.
fn catalog_diagnostics(catalog: &EffectCatalog, surfaces: &SurfaceSet) -> Vec<String> {
    catalog_problems(catalog, surfaces)
        .into_iter()
        .map(|unresolved| unresolved.message)
        .collect()
}

/// Checks every assignment and the zone ownership. Only a duplicated assignment is an error; returns
/// every other problem (see [`check_assignment`] and [`conflicts_for`]).
fn check_catalog(
    catalog: &EffectCatalog,
    surfaces: &SurfaceSet,
) -> Result<Vec<Unresolved>, EffectError> {
    let mut seen = BTreeSet::new();
    let mut unresolved = Vec::new();
    for assignment in &catalog.state.effects {
        if !seen.insert(assignment.effect.as_str()) {
            return Err(EffectError::Invalid(format!(
                "Effect `{}` is assigned more than once",
                assignment.effect
            )));
        }
        // The assignment of a package set aside stays inert: its package is reported on its own.
        if catalog.invalid.contains_key(&assignment.effect) {
            continue;
        }
        let Some(effect) = catalog.installed.get(&assignment.effect) else {
            unresolved.push(Unresolved::new(
                &assignment.effect,
                Problem::Missing,
                format!(
                    "assigned Effect `{}` is not installed; its assignment applies nowhere",
                    assignment.effect
                ),
            ));
            continue;
        };
        unresolved.extend(check_assignment(assignment, &effect.manifest, surfaces));
    }
    unresolved.extend(
        conflicts_for(catalog, surfaces)
            .into_iter()
            .map(|conflict| {
                Unresolved::new(
                    &conflict.second_effect.clone(),
                    Problem::Conflict(conflict.clone()),
                    format!(
                        "Effects `{}` and `{}` both own `{}` on {}; `{}` is left out there",
                        conflict.first_effect,
                        conflict.second_effect,
                        conflict.zone,
                        conflict.place(),
                        conflict.second_effect
                    ),
                )
            }),
    );
    Ok(unresolved)
}

fn conflicts_for(catalog: &EffectCatalog, surfaces: &SurfaceSet) -> Vec<EffectConflict> {
    surfaces
        .iter()
        .flat_map(|(surface, kind)| surface_effects(catalog, surface, *kind, None).1)
        .collect()
}

/// The Effects that apply to one surface.
fn resolve_effects<'a>(
    catalog: &'a EffectCatalog,
    surface: &SurfaceId,
    kind: EffectTarget,
    theme: Option<&BTreeMap<String, String>>,
) -> Vec<ResolvedEffect<'a>> {
    surface_effects(catalog, surface, kind, theme).0
}

/// The Effects assigned and enabled on one surface, by id, arbitrated by zone: an Effect that
/// claims a zone an earlier one already owns is left out on this surface, and each zone it
/// disputes is returned as a conflict. Parameter values the Effect refuses are left out too, so
/// the assignment-level value, or the default, applies.
fn surface_effects<'a>(
    catalog: &'a EffectCatalog,
    surface: &SurfaceId,
    kind: EffectTarget,
    theme: Option<&BTreeMap<String, String>>,
) -> (Vec<ResolvedEffect<'a>>, Vec<EffectConflict>) {
    let mut candidates = Vec::new();
    for assignment in &catalog.state.effects {
        let Some(effect) = catalog.installed.get(&assignment.effect) else {
            continue;
        };
        if !manifest_targets_kind(&effect.manifest, kind)
            || !assignment_matches(assignment, surface, kind)
        {
            continue;
        }
        let surface_override = assignment.overrides.get(surface);
        let enabled = surface_override
            .and_then(|value| value.enabled)
            .unwrap_or(assignment.enabled);
        if !enabled {
            continue;
        }
        let mut parameters = effect
            .manifest
            .parameters
            .iter()
            .map(|(name, spec)| (name.clone(), spec.default.clone()))
            .collect::<BTreeMap<_, _>>();
        let valid = |(name, value): (&String, &ParameterValue)| {
            validate_parameter(&effect.manifest, name, value)
                .is_ok()
                .then(|| (name.clone(), value.clone()))
        };
        parameters.extend(assignment.parameters.iter().filter_map(valid));
        if let Some(value) = surface_override {
            parameters.extend(value.parameters.iter().filter_map(valid));
        }
        // Only the PopupHost has Presentations: on a Dock the same assignment says nothing of them.
        let presentations = (kind == EffectTarget::NotificationPanel)
            .then(|| assignment.popup_kinds().cloned())
            .flatten();
        candidates.push(ResolvedEffect {
            effect,
            parameters,
            presentations,
        });
    }
    candidates.sort_by(|left, right| left.effect.manifest.id.cmp(&right.effect.manifest.id));
    // The Effects of the Theme come after the assigned ones: an assignment is
    // a choice made over the Theme, so a Theme's Effect yields it the zones they share, without a
    // conflict, as a layer wins over the Theme.
    let assigned = candidates.len();
    let mut from_theme = theme_effects(catalog, kind, theme);
    from_theme.sort_by(|left, right| left.effect.manifest.id.cmp(&right.effect.manifest.id));
    candidates.extend(from_theme);

    // On the PopupHost an Effect that names its Presentations owns its zones for those alone, so
    // that two Effects that own the same zone on disjoint kinds of popup both apply (say two
    // Effects of motion, one on Flyouts, one on Panels). One that overlaps an earlier Effect keeps
    // the kinds it does not dispute.
    // Anywhere else, and for an Effect that takes the PopupHost whole, a zone has one owner.
    let mut owners = BTreeMap::<(&str, Option<PresentationKind>), &str>::new();
    let mut resolved = Vec::new();
    let mut conflicts = Vec::new();
    for (index, mut candidate) in candidates.into_iter().enumerate() {
        let yields = index >= assigned;
        let effect: &'a InstalledEffect = candidate.effect;
        let manifest = &effect.manifest;
        let claimed: Vec<Option<PresentationKind>> = match &candidate.presentations {
            Some(kinds) => kinds.iter().copied().map(Some).collect(),
            None if kind == EffectTarget::NotificationPanel => {
                PresentationKind::ALL.into_iter().map(Some).collect()
            }
            None => vec![None],
        };
        let mut disputed = Vec::new();
        for zone in &manifest.zones {
            for presentation in &claimed {
                if let Some(first_effect) = owners.get(&(zone.as_str(), *presentation)) {
                    disputed.push(EffectConflict {
                        surface: surface.clone(),
                        presentation: *presentation,
                        zone: zone.clone(),
                        first_effect: (*first_effect).to_owned(),
                        second_effect: manifest.id.clone(),
                    });
                }
            }
        }
        let kept = match &mut candidate.presentations {
            Some(kinds) => {
                kinds.retain(|kind| {
                    !disputed
                        .iter()
                        .any(|conflict| conflict.presentation == Some(*kind))
                });
                true
            }
            None => disputed.is_empty(),
        };
        if !yields {
            conflicts.extend(disputed);
        }
        if !kept {
            continue;
        }
        let owned: Vec<Option<PresentationKind>> = match &candidate.presentations {
            Some(kinds) => kinds.iter().copied().map(Some).collect(),
            None => claimed,
        };
        for zone in &manifest.zones {
            for presentation in &owned {
                owners.insert((zone.as_str(), *presentation), &manifest.id);
            }
        }
        resolved.push(candidate);
    }
    (resolved, conflicts)
}

fn validate_manifest(manifest: &EffectManifest) -> Result<(), EffectError> {
    if manifest.format < MIN_MANIFEST_FORMAT_VERSION {
        return Err(EffectError::Invalid(LEGACY_CSS_EFFECT_MESSAGE.to_owned()));
    }
    if manifest.format > MAX_MANIFEST_FORMAT_VERSION {
        return Err(EffectError::Invalid(format!(
            "Effect `{}` uses unsupported format {}",
            manifest.id, manifest.format
        )));
    }
    validate_id(&manifest.id)?;
    validate_name(&manifest.name)?;
    validate_version(&manifest.version)?;
    if manifest.targets.is_empty() {
        return Err(EffectError::Invalid(format!(
            "Effect `{}` has no target surface kind",
            manifest.id
        )));
    }
    if manifest.zones.is_empty() {
        return Err(EffectError::Invalid(format!(
            "Effect `{}` owns no zone",
            manifest.id
        )));
    }
    for zone in &manifest.zones {
        validate_dotted_name(zone, "zone")?;
    }
    for module in &manifest.related_modules {
        validate_id(module).map_err(|_| {
            EffectError::Invalid(format!(
                "Effect `{}` has invalid related Module id `{module}`",
                manifest.id
            ))
        })?;
    }
    for hook in &manifest.module_hooks {
        validate_dotted_name(hook, "module hook")?;
        if hook.split('.').count() < 2 {
            return Err(EffectError::Invalid(format!(
                "module hook `{hook}` must use <module>.<hook>"
            )));
        }
        let owned_zone = format!("module.{hook}");
        if !manifest.zones.contains(&owned_zone) {
            return Err(EffectError::Invalid(format!(
                "module hook `{hook}` must own zone `{owned_zone}`"
            )));
        }
    }
    for (name, spec) in &manifest.parameters {
        validate_dotted_name(name, "parameter")?;
        validate_choice_spec(name, spec)?;
        validate_parameter(manifest, name, &spec.default)?;
        if spec.min.is_some_and(|value| !value.is_finite())
            || spec.max.is_some_and(|value| !value.is_finite())
        {
            return Err(EffectError::Invalid(format!(
                "parameter `{name}` has non-finite bounds"
            )));
        }
        if let (Some(min), Some(max)) = (spec.min, spec.max)
            && min > max
        {
            return Err(EffectError::Invalid(format!(
                "parameter `{name}` has min greater than max"
            )));
        }
        if spec
            .step
            .is_some_and(|step| !step.is_finite() || step <= 0.0)
        {
            return Err(EffectError::Invalid(format!(
                "parameter `{name}` has an invalid step"
            )));
        }
    }
    if !manifest.values.is_empty() {
        validate_values(manifest)?;
    }
    Ok(())
}

/// Checks one assignment against its manifest and `surfaces`, one problem each (see [`Problem`]):
/// a refused parameter value, a scope the Effect cannot use (scope kind, empty `surfaces` scope,
/// popup surfaces named beside the scope of an Effect that does not target both),
/// a surface that does not resolve (unknown, of a kind the Effect does not target, the notification
/// panel named as a surface), an override on one of those or outside the scope. The caller refuses
/// them (a save) or tolerates them (a load), and the runtime applies what still makes sense.
fn check_assignment(
    assignment: &EffectAssignment,
    manifest: &EffectManifest,
    surfaces: &SurfaceSet,
) -> Vec<Unresolved> {
    let effect = manifest.id.as_str();
    let mut unresolved = Vec::new();
    let parameters = |surface: Option<&SurfaceId>,
                      values: &BTreeMap<String, ParameterValue>,
                      unresolved: &mut Vec<Unresolved>| {
        for (name, value) in values {
            if let Err(error) = validate_parameter(manifest, name, value) {
                unresolved.push(Unresolved::new(
                    effect,
                    Problem::Parameter {
                        surface: surface.cloned(),
                        name: name.clone(),
                    },
                    error.to_string(),
                ));
            }
        }
    };
    parameters(None, &assignment.parameters, &mut unresolved);
    let mut scope_error = None;
    // Surfaces named by a `surfaces` scope that cannot receive this Effect.
    let mut unresolved_ids = BTreeSet::new();
    let scoped = match &assignment.scope {
        AssignmentScope::AllBars => {
            scope_error = target_kind_error(manifest, EffectTarget::Bar, "all Bars");
            surfaces_of_kind(surfaces, |kind| kind == EffectTarget::Bar)
        }
        AssignmentScope::AllDocks => {
            scope_error = target_kind_error(manifest, EffectTarget::Dock, "all Docks");
            surfaces_of_kind(surfaces, |kind| kind == EffectTarget::Dock)
        }
        AssignmentScope::AllSurfaces => {
            if !manifest
                .targets
                .iter()
                .any(|kind| matches!(kind, EffectTarget::Bar | EffectTarget::Dock))
            {
                scope_error = Some(format!("Effect `{effect}` cannot target all surfaces"));
            }
            surfaces_of_kind(surfaces, |kind| {
                matches!(kind, EffectTarget::Bar | EffectTarget::Dock)
                    && manifest.targets.contains(&kind)
            })
        }
        AssignmentScope::AllNotificationPanels => {
            scope_error = target_kind_error(
                manifest,
                EffectTarget::NotificationPanel,
                "all notification panels",
            );
            surfaces_of_kind(surfaces, |kind| kind == EffectTarget::NotificationPanel)
        }
        // The popup surfaces share the one surface of the PopupHost, which an override would name:
        // there is none to scope, and so no override that is not outside the scope.
        AssignmentScope::Presentations { .. } => {
            scope_error = target_kind_error(
                manifest,
                EffectTarget::Surfaces,
                "Flyouts, Panels and Overlays",
            );
            BTreeSet::new()
        }
        AssignmentScope::Surfaces { ids } | AssignmentScope::PerKind { ids, .. } => {
            let all = match &assignment.scope {
                AssignmentScope::PerKind { all, .. } => all.clone(),
                _ => BTreeSet::new(),
            };
            // No Bar and no Dock is a choice when the Effect is given popup surfaces instead.
            if ids.is_empty() && all.is_empty() && assignment.presentations.is_empty() {
                scope_error = Some(format!("Effect `{effect}` has an empty effective scope"));
            }
            // Every Bar or every Dock: only for those kinds, and only if the Effect targets them.
            for kind in &all {
                if !matches!(kind, EffectTarget::Bar | EffectTarget::Dock) {
                    scope_error = Some(format!(
                        "Effect `{effect}` can only take every Bar or every Dock beside its surfaces"
                    ));
                } else if scope_error.is_none() {
                    scope_error = target_kind_error(
                        manifest,
                        *kind,
                        if *kind == EffectTarget::Bar {
                            "all Bars"
                        } else {
                            "all Docks"
                        },
                    );
                }
            }
            let mut scoped = surfaces_of_kind(surfaces, |kind| {
                all.contains(&kind) && matches!(kind, EffectTarget::Bar | EffectTarget::Dock)
            });
            for id in ids {
                let message = match surfaces.get(id).copied() {
                    None => format!("Effect `{effect}` targets unknown surface `{id}`"),
                    Some(EffectTarget::NotificationPanel) => {
                        format!("Effect `{effect}` must use the shared notification-panel scope")
                    }
                    Some(kind) if !manifest_targets_kind(manifest, kind) => {
                        format!("Effect `{effect}` cannot target {id}")
                    }
                    Some(_) => {
                        scoped.insert(id.clone());
                        continue;
                    }
                };
                unresolved.push(Unresolved::new(
                    effect,
                    Problem::Surface {
                        surface: id.clone(),
                        in_override: false,
                    },
                    message,
                ));
                unresolved_ids.insert(id.clone());
            }
            scoped
        }
    };
    // The popup surfaces beside the scope: only for an Effect that targets them and a Bar or a
    // Dock, and never twice (the `presentations` scope already names them).
    if !assignment.presentations.is_empty() && scope_error.is_none() {
        let both = manifest.targets.contains(&EffectTarget::Surfaces)
            && manifest
                .targets
                .iter()
                .any(|kind| matches!(kind, EffectTarget::Bar | EffectTarget::Dock));
        if !both {
            scope_error = Some(format!(
                "Effect `{effect}` cannot target Flyouts, Panels and Overlays beside its scope"
            ));
        } else if matches!(assignment.scope, AssignmentScope::Presentations { .. }) {
            scope_error = Some(format!(
                "Effect `{effect}` names its Flyouts, Panels and Overlays twice"
            ));
        }
    }
    let scope_is_valid = scope_error.is_none();
    if let Some(message) = scope_error {
        unresolved.push(Unresolved::new(effect, Problem::Scope, message));
    }
    // An `all_*` scope that currently matches no surface (a configuration without any Dock, say) is
    // valid: it applies to whatever surfaces of that kind exist.
    for (surface, value) in &assignment.overrides {
        let surface_problem = |message: String| {
            Unresolved::new(
                effect,
                Problem::Surface {
                    surface: surface.clone(),
                    in_override: true,
                },
                message,
            )
        };
        if !surfaces.contains_key(surface) {
            unresolved.push(surface_problem(format!(
                "Effect `{effect}` overrides unknown surface `{surface}`"
            )));
            continue;
        }
        if unresolved_ids.contains(surface) {
            unresolved.push(surface_problem(format!(
                "Effect `{effect}` overrides `{surface}`, which it cannot target"
            )));
            continue;
        }
        // An invalid scope already says the assignment applies nowhere.
        if !scoped.contains(surface) {
            if scope_is_valid {
                unresolved.push(Unresolved::new(
                    effect,
                    Problem::Override {
                        surface: surface.clone(),
                    },
                    format!("Effect `{effect}` overrides `{surface}` outside its scope"),
                ));
            }
            continue;
        }
        parameters(Some(surface), &value.parameters, &mut unresolved);
    }
    unresolved
}

fn surfaces_of_kind(
    surfaces: &SurfaceSet,
    matches_kind: impl Fn(EffectTarget) -> bool,
) -> BTreeSet<SurfaceId> {
    surfaces
        .iter()
        .filter(|(_, kind)| matches_kind(**kind))
        .map(|(id, _)| id.clone())
        .collect()
}

/// Why an `all_*` scope of `kind` does not fit this Effect, if it does not.
fn target_kind_error(
    manifest: &EffectManifest,
    kind: EffectTarget,
    target: &str,
) -> Option<String> {
    (!manifest.targets.contains(&kind))
        .then(|| format!("Effect `{}` cannot target {target}", manifest.id))
}

/// Does an Effect that targets `target` apply to a surface of `kind`? A surface of kind
/// `NotificationPanel`, the PopupHost, is also the one the `surfaces` target stands for.
fn targets_kind(target: EffectTarget, kind: EffectTarget) -> bool {
    target == kind || (kind == EffectTarget::NotificationPanel && target == EffectTarget::Surfaces)
}

/// Does `manifest` target a surface of `kind`? See [`targets_kind`].
fn manifest_targets_kind(manifest: &EffectManifest, kind: EffectTarget) -> bool {
    manifest
        .targets
        .iter()
        .any(|target| targets_kind(*target, kind))
}

fn validate_parameter(
    manifest: &EffectManifest,
    name: &str,
    value: &ParameterValue,
) -> Result<(), EffectError> {
    let spec = manifest.parameters.get(name).ok_or_else(|| {
        EffectError::Invalid(format!(
            "Effect `{}` has no parameter `{name}`",
            manifest.id
        ))
    })?;
    if let ParameterValue::Theme(reference) = value {
        if !spec.kind.supports_theme() {
            return Err(EffectError::Invalid(format!(
                "parameter `{name}` does not support Theme values"
            )));
        }
        let token = theme_token_registry()
            .get(&reference.theme)
            .ok_or_else(|| {
                EffectError::Invalid(format!(
                    "parameter `{name}` references unknown Theme token `{}`",
                    reference.theme
                ))
            })?;
        if token.kind != spec.kind {
            return Err(EffectError::Invalid(format!(
                "parameter `{name}` cannot use Theme token `{}` of kind {:?}",
                reference.theme, token.kind
            )));
        }
        if spec.min.is_some_and(|minimum| {
            token
                .minimum
                .is_some_and(|token_minimum| token_minimum < minimum)
        }) || spec.max.is_some_and(|maximum| {
            token
                .maximum
                .is_some_and(|token_maximum| token_maximum > maximum)
        }) {
            return Err(EffectError::Invalid(format!(
                "parameter `{name}` cannot use Theme token `{}` outside its bounds",
                reference.theme
            )));
        }
        return Ok(());
    }
    match (spec.kind, value) {
        (ParameterKind::Boolean, ParameterValue::Boolean(_)) => Ok(()),
        (kind, ParameterValue::Number(number)) if kind.is_numeric() => {
            validate_number(name, *number, spec)
        }
        (ParameterKind::Color, ParameterValue::Text(text)) => validate_safe_css_token(name, text),
        (ParameterKind::Choice, ParameterValue::Text(text)) => {
            if spec.values.iter().any(|value| value == text) {
                Ok(())
            } else {
                Err(EffectError::Invalid(format!(
                    "parameter `{name}` must be one of {}",
                    spec.values.join(", ")
                )))
            }
        }
        (kind, ParameterValue::Text(text)) if kind.is_length() => {
            validate_safe_css_token(name, text)?;
            let number = text
                .strip_suffix("px")
                .ok_or_else(|| EffectError::Invalid(format!("parameter `{name}` must use px")))?;
            let number = number.parse::<f64>().map_err(|_| {
                EffectError::Invalid(format!("parameter `{name}` is not a valid length"))
            })?;
            validate_number(name, number, spec)
        }
        _ => Err(EffectError::Invalid(format!(
            "parameter `{name}` has the wrong value type"
        ))),
    }
}

/// The shape of a `kind = "choice"` parameter: a non-empty list of distinct keywords, labels only
/// for those keywords, and no numeric bounds. Any other kind declares neither `values` nor `labels`.
fn validate_choice_spec(name: &str, spec: &ParameterSpec) -> Result<(), EffectError> {
    if spec.kind != ParameterKind::Choice {
        if !spec.values.is_empty() || !spec.labels.is_empty() {
            return Err(EffectError::Invalid(format!(
                "parameter `{name}` declares `values` or `labels` but is not a choice"
            )));
        }
        return Ok(());
    }
    if spec.values.is_empty() {
        return Err(EffectError::Invalid(format!(
            "choice parameter `{name}` must declare a non-empty `values` list"
        )));
    }
    if spec.min.is_some() || spec.max.is_some() || spec.step.is_some() {
        return Err(EffectError::Invalid(format!(
            "choice parameter `{name}` must not declare min, max or step"
        )));
    }
    let mut seen = BTreeSet::new();
    for value in &spec.values {
        if !is_choice_keyword(value) {
            return Err(EffectError::Invalid(format!(
                "choice parameter `{name}` value `{value}` must match [a-z][a-z0-9-]{{0,63}}"
            )));
        }
        if !seen.insert(value.as_str()) {
            return Err(EffectError::Invalid(format!(
                "choice parameter `{name}` lists `{value}` more than once"
            )));
        }
    }
    for (value, label) in &spec.labels {
        if !seen.contains(value.as_str()) {
            return Err(EffectError::Invalid(format!(
                "choice parameter `{name}` labels unknown value `{value}`"
            )));
        }
        let trimmed = label.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 64 || label.chars().any(char::is_control)
        {
            return Err(EffectError::Invalid(format!(
                "choice parameter `{name}` has an invalid label for `{value}`"
            )));
        }
    }
    Ok(())
}

/// A choice keyword: a bare CSS identifier, `[a-z][a-z0-9-]{0,63}` (like an Effect id).
fn is_choice_keyword(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn validate_number(name: &str, value: f64, spec: &ParameterSpec) -> Result<(), EffectError> {
    if !value.is_finite()
        || spec.min.is_some_and(|min| value < min)
        || spec.max.is_some_and(|max| value > max)
    {
        return Err(EffectError::Invalid(format!(
            "parameter `{name}` is outside its bounds"
        )));
    }
    if let Some(step) = spec.step {
        let origin = spec.min.unwrap_or(0.0);
        let units = (value - origin) / step;
        if (units - units.round()).abs() > 1e-8 {
            return Err(EffectError::Invalid(format!(
                "parameter `{name}` does not respect step {step}"
            )));
        }
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<(), EffectError> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if valid {
        Ok(())
    } else {
        Err(EffectError::Invalid(format!(
            "Effect id `{id}` must match [a-z][a-z0-9-]{{0,63}}"
        )))
    }
}

fn validate_name(name: &str) -> Result<(), EffectError> {
    if !name.trim().is_empty() && name.chars().count() <= 80 {
        Ok(())
    } else {
        Err(EffectError::Invalid(
            "Effect name must contain 1 to 80 characters".to_owned(),
        ))
    }
}

fn validate_version(version: &str) -> Result<(), EffectError> {
    let parts = version.split('.').collect::<Vec<_>>();
    if parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        Ok(())
    } else {
        Err(EffectError::Invalid(format!(
            "version `{version}` must use major.minor.patch"
        )))
    }
}

fn validate_dotted_name(value: &str, kind: &str) -> Result<(), EffectError> {
    let valid = !value.is_empty()
        && value.len() <= 96
        && value.split('.').all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || byte == b'-'
                        || byte == b'_'
                })
        });
    if valid {
        Ok(())
    } else {
        Err(EffectError::Invalid(format!(
            "invalid {kind} name `{value}`"
        )))
    }
}

fn validate_safe_css_token(name: &str, value: &str) -> Result<(), EffectError> {
    if !value.trim().is_empty()
        && value.len() <= 128
        && !value.contains([';', '{', '}', '\n', '\r'])
    {
        Ok(())
    } else {
        Err(EffectError::Invalid(format!(
            "parameter `{name}` is not a safe CSS token"
        )))
    }
}

fn validate_directory(path: &Path, label: &str) -> Result<(), EffectError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        EffectError::Invalid(format!(
            "{label} `{}` is unavailable: {error}",
            path.display()
        ))
    })?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || has_reparse_attribute(&metadata) {
        return Err(EffectError::Invalid(format!(
            "{label} `{}` must be a real directory, not a link or reparse point",
            path.display()
        )));
    }
    Ok(())
}

fn read_plain_utf8(path: &Path, maximum: u64, label: &str) -> Result<String, EffectError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        EffectError::Invalid(format!(
            "{label} `{}` is unavailable: {error}",
            path.display()
        ))
    })?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || has_reparse_attribute(&metadata)
        || metadata.len() > maximum
    {
        return Err(EffectError::Invalid(format!(
            "{label} `{}` must be a real file of at most {maximum} bytes",
            path.display()
        )));
    }
    fs::read_to_string(path).map_err(|error| {
        EffectError::Invalid(format!(
            "{label} `{}` is unavailable: {error}",
            path.display()
        ))
    })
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

fn write_state(path: &Path, state: &EffectLibraryState) -> Result<(), EffectError> {
    let body = toml::to_string_pretty(state)?;
    config::write_atomic(path, &body)?;
    Ok(())
}

fn persist_draft(
    root: &Path,
    candidate: &EffectCatalog,
    draft: &EffectDraft,
    surfaces: &SurfaceSet,
) -> Result<EffectCatalog, EffectError> {
    let previous_state = read_plain_utf8(&root.join(STATE_FILE), MAX_STATE_BYTES, "Effect state")?;
    let transaction = format!(
        "{}-{}",
        std::process::id(),
        TRANSACTION_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let mut staged = Vec::<(PathBuf, PathBuf)>::new();
    let mut backups = Vec::<(PathBuf, PathBuf)>::new();
    let mut installed = Vec::<PathBuf>::new();

    let prepare_result = (|| {
        for import in &draft.imports {
            let decoded = decode_archive(import)?;
            let destination = root.join(&decoded.effect.manifest.id);
            let stage = root.join(format!(
                ".{}.{}.stage",
                decoded.effect.manifest.id, transaction
            ));
            fs::create_dir(&stage)?;
            staged.push((stage.clone(), destination));
            config::write_atomic(&stage.join(MANIFEST_FILE), &decoded.import.manifest)?;
        }

        for id in &draft.deletions {
            let destination = root.join(id);
            let backup = root.join(format!(".{id}.{transaction}.backup"));
            loof_winsys::fs::rename(&destination, &backup)?;
            backups.push((backup, destination));
        }

        for (stage, destination) in &staged {
            loof_winsys::fs::rename(stage, destination)?;
            installed.push(destination.clone());
        }
        write_state(&root.join(STATE_FILE), &candidate.state)?;
        Ok::<(), EffectError>(())
    })();

    if let Err(error) = prepare_result {
        let rollback = rollback_packages(root, &previous_state, &staged, &installed, &backups);
        return match rollback {
            Ok(()) => Err(error),
            Err(rollback) => Err(EffectError::Invalid(format!(
                "Effect transaction failed ({error}); rollback also failed ({rollback})"
            ))),
        };
    }

    // A package this draft installs must load: the library tolerates an invalid package already on
    // disk, never a new one.
    let verified = load_catalog(root, surfaces).and_then(|catalog| {
        match staged.iter().find_map(|(_, destination)| {
            let id = destination.file_name()?.to_string_lossy().into_owned();
            let reason = catalog.invalid.get(&id)?;
            Some(format!("installed Effect `{id}` does not load: {reason}"))
        }) {
            Some(message) => Err(EffectError::Invalid(message)),
            None => Ok(catalog),
        }
    });
    let committed = match verified {
        Ok(catalog) => catalog,
        Err(error) => {
            let rollback = rollback_packages(root, &previous_state, &staged, &installed, &backups);
            return match rollback {
                Ok(()) => Err(error),
                Err(rollback) => Err(EffectError::Invalid(format!(
                    "Effect commit verification failed ({error}); rollback also failed ({rollback})"
                ))),
            };
        }
    };

    for (backup, _) in &backups {
        if let Err(error) = fs::remove_dir_all(backup) {
            eprintln!(
                "[loof-core] committed Effect backup retained at {} ({error})",
                backup.display()
            );
        }
    }
    Ok(committed)
}

fn rollback_packages(
    root: &Path,
    previous_state: &str,
    staged: &[(PathBuf, PathBuf)],
    installed: &[PathBuf],
    backups: &[(PathBuf, PathBuf)],
) -> Result<(), EffectError> {
    let mut failures = Vec::new();
    if let Err(error) = config::write_atomic(&root.join(STATE_FILE), previous_state) {
        failures.push(format!("state: {error}"));
    }
    for destination in installed.iter().rev() {
        if destination.exists()
            && let Err(error) = fs::remove_dir_all(destination)
        {
            failures.push(format!("remove {}: {error}", destination.display()));
        }
    }
    for (stage, _) in staged.iter().rev() {
        if stage.exists()
            && let Err(error) = fs::remove_dir_all(stage)
        {
            failures.push(format!("remove {}: {error}", stage.display()));
        }
    }
    for (backup, destination) in backups.iter().rev() {
        if backup.exists()
            && let Err(error) = loof_winsys::fs::rename(backup, destination)
        {
            failures.push(format!(
                "restore {} to {}: {error}",
                backup.display(),
                destination.display()
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(EffectError::Invalid(failures.join("; ")))
    }
}

/// Does `assignment` reach `surface`, a `kind` surface? Through its scope, or, for the PopupHost,
/// through the popup surfaces it names beside a scope of Bars and Docks.
fn assignment_matches(
    assignment: &EffectAssignment,
    surface: &SurfaceId,
    kind: EffectTarget,
) -> bool {
    scope_matches(&assignment.scope, surface, kind)
        || (kind == EffectTarget::NotificationPanel && !assignment.presentations.is_empty())
}

fn scope_matches(scope: &AssignmentScope, surface: &SurfaceId, kind: EffectTarget) -> bool {
    match scope {
        AssignmentScope::AllBars => kind == EffectTarget::Bar,
        AssignmentScope::AllDocks => kind == EffectTarget::Dock,
        AssignmentScope::AllSurfaces => matches!(kind, EffectTarget::Bar | EffectTarget::Dock),
        AssignmentScope::AllNotificationPanels => kind == EffectTarget::NotificationPanel,
        // The Presentations all live on the surface of the PopupHost; which of them the Effect
        // applies to is written to its style (`resolved_effect_declarations`).
        AssignmentScope::Presentations { .. } => kind == EffectTarget::NotificationPanel,
        // The notification panel only takes the shared scope (`check_assignment`).
        AssignmentScope::Surfaces { ids } => {
            kind != EffectTarget::NotificationPanel && ids.contains(surface)
        }
        AssignmentScope::PerKind { all, ids } => {
            (matches!(kind, EffectTarget::Bar | EffectTarget::Dock) && all.contains(&kind))
                || (kind != EffectTarget::NotificationPanel && ids.contains(surface))
        }
    }
}

fn css_value(value: &ParameterValue) -> String {
    match value {
        ParameterValue::Boolean(value) => if *value { "1" } else { "0" }.to_owned(),
        ParameterValue::Number(value) => {
            let text = format!("{value:.6}");
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
        ParameterValue::Text(value) => value.clone(),
        ParameterValue::Theme(reference) => theme_token_registry()
            .get(&reference.theme)
            .map(|token| format!("var({}, {})", reference.theme, token.default))
            .unwrap_or_else(|| format!("var({})", reference.theme)),
    }
}

// ---------------------------------------------------------------------------------------------
// The settings of the bundled Effects are the Theme's
// ---------------------------------------------------------------------------------------------

/// The registry node of an Effect whose settings the Theme carries: the bundled Effects, whose
/// node declares `effects.<short id>.enabled`. `None` for any other Effect, which keeps its
/// assignment in the library.
pub(crate) fn theme_node(manifest_id: &str) -> Option<&str> {
    let node = effect_short_id(manifest_id);
    loof_registry::Registry
        .param(&format!("effects.{node}.enabled"))
        .is_some()
        .then_some(node)
}

/// The Theme key of the parameter `name` of the Effect of `node`: the registry spells with `-` what
/// a manifest spells with `_` (`pickup_scale`, `effects.systray-drag.pickup-scale`).
pub(crate) fn theme_key(node: &str, name: &str) -> String {
    format!("effects.{node}.{}", name.replace('_', "-"))
}

fn theme_flag(raw: &str) -> Option<bool> {
    match raw.trim() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

/// A switch of the Effect of `node` (`enabled`, `flyout`…): what `theme` says, else the registry's
/// default. A switch the registry does not declare is off.
fn theme_switch(theme: Option<&BTreeMap<String, String>>, node: &str, name: &str) -> bool {
    let key = theme_key(node, name);
    theme
        .and_then(|theme| theme.get(&key))
        .and_then(|raw| theme_flag(raw))
        .or_else(|| {
            loof_registry::Registry
                .param(&key)
                .and_then(|param| theme_flag(param.default))
        })
        .unwrap_or(false)
}

/// A Theme's text for a parameter of `spec`, as the Effect reads it; `None` when it cannot be one.
/// A reference to another Theme setting (`{palette.primary.700}`) is the reference the Effect
/// already knows, by the CSS name of that setting.
pub(crate) fn parameter_from_theme(spec: &ParameterSpec, raw: &str) -> Option<ParameterValue> {
    let raw = raw.trim();
    if let Some(id) = raw
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        let name = crate::theme_keys::css_name_for_id(id)?;
        return Some(ParameterValue::Theme(ThemeTokenReference {
            theme: name.to_owned(),
        }));
    }
    match spec.kind {
        ParameterKind::Boolean => theme_flag(raw).map(ParameterValue::Boolean),
        ParameterKind::Number => raw.parse().ok().map(ParameterValue::Number),
        _ => Some(ParameterValue::Text(raw.to_owned())),
    }
}

/// The text a Theme holds for `value`, the inverse of [`parameter_from_theme`]. `None` for a
/// reference to a CSS name the registry does not know.
pub(crate) fn parameter_to_theme(value: &ParameterValue) -> Option<String> {
    match value {
        ParameterValue::Boolean(on) => Some(if *on { "1" } else { "0" }.to_owned()),
        ParameterValue::Number(_) => Some(css_value(value)),
        ParameterValue::Text(text) => Some(text.clone()),
        ParameterValue::Theme(reference) => {
            crate::theme_keys::id_for_css_name(&reference.theme).map(|id| format!("{{{id}}}"))
        }
    }
}

/// The bundled Effects that run on a surface of `kind` by what `theme` says (the Theme the surface
/// is drawn with, its layers included): on or off, and their parameters. An Effect the library still
/// assigns is left to its assignment: the profile has not moved yet.
fn theme_effects<'a>(
    catalog: &'a EffectCatalog,
    kind: EffectTarget,
    theme: Option<&BTreeMap<String, String>>,
) -> Vec<ResolvedEffect<'a>> {
    let mut resolved = Vec::new();
    for (id, effect) in &catalog.installed {
        let Some(node) = theme_node(id) else {
            continue;
        };
        let assigned = catalog
            .state
            .effects
            .iter()
            .any(|assignment| assignment.effect == *id);
        if assigned
            || !catalog.state.bundled_effects.contains(id)
            || !manifest_targets_kind(&effect.manifest, kind)
            || !theme_switch(theme, node, "enabled")
        {
            continue;
        }
        // On a Bar or a Dock, the type of object, for an Effect that has a switch for it; on the
        // PopupHost, the popups it animates: a switch each.
        let object = match kind {
            EffectTarget::Bar => Some("bar"),
            EffectTarget::Dock => Some("dock"),
            _ => None,
        };
        if let Some(object) = object
            && loof_registry::Registry
                .param(&theme_key(node, object))
                .is_some()
            && !theme_switch(theme, node, object)
        {
            continue;
        }
        let presentations = if kind == EffectTarget::NotificationPanel {
            let kinds: BTreeSet<PresentationKind> = PresentationKind::ALL
                .into_iter()
                .filter(|presentation| theme_switch(theme, node, presentation.name()))
                .collect();
            if kinds.is_empty() {
                continue;
            }
            Some(kinds)
        } else {
            None
        };
        let mut parameters = BTreeMap::new();
        for (name, spec) in &effect.manifest.parameters {
            // The Theme's value, else the registry's default, else the manifest's (they agree).
            let key = theme_key(node, name);
            let read = |raw: &str| {
                parameter_from_theme(spec, raw)
                    .filter(|value| validate_parameter(&effect.manifest, name, value).is_ok())
            };
            let value = theme
                .and_then(|theme| theme.get(&key))
                .and_then(|raw| read(raw))
                .or_else(|| {
                    loof_registry::Registry
                        .param(&key)
                        .and_then(|param| read(param.default))
                })
                .unwrap_or_else(|| spec.default.clone());
            parameters.insert(name.clone(), value);
        }
        resolved.push(ResolvedEffect {
            effect,
            parameters,
            presentations,
        });
    }
    resolved
}

/// A bundled Effect's assignment the profile still holds, as the migration of the profile reads it
/// ([`crate::effects_in_theme`]).
#[derive(Clone, Debug)]
pub(crate) struct ThemeDrivenAssignment {
    pub node: String,
    pub manifest: EffectManifest,
    pub assignment: EffectAssignment,
}

/// This Effect's own short id, as used inside its `[values]` expressions'
/// `{effects.<short id>.<param>}` placeholders and by its own registry node in
/// `crates/loof-registry/registry/effects.toml`. The 6 bundled Effects' registry
/// short ids don't all follow the same textual rule against their package id —
/// `gloof-systray-organic-drag`'s registry home is `effects.systray-drag`, not
/// `effects.systray-organic-drag` — so they're kept explicit rather than guessed. A custom,
/// non-bundled Effect has no registry entry at all; its own id, with a `gloof-` prefix stripped if
/// it has one, is used as a harmless placeholder (self-reference resolution never consults the
/// registry for this segment, only `manifest.parameters`).
pub(crate) fn effect_short_id(manifest_id: &str) -> &str {
    match manifest_id {
        "gloof-dock-organic-motion" => "dock-organic-motion",
        "gloof-dock-app-response" => "dock-app-response",
        "gloof-systray-organic-drag" => "systray-drag",
        other => other.strip_prefix("gloof-").unwrap_or(other),
    }
}

/// `(<CSS custom property name>, <resolved CSS text>)` pairs `EffectRuntime` writes for one
/// resolved (active, parameter-overridden) Effect, at `:root`: each `[values]` entry, written to
/// its own registry token's CSS alias.
fn resolved_effect_declarations(resolved: &ResolvedEffect<'_>) -> Vec<(String, String)> {
    let manifest = &resolved.effect.manifest;
    let mut declarations: Vec<(String, String)> = manifest
        .values
        .iter()
        .map(|(target_id, expression)| {
            let css_name = crate::theme_keys::css_name_for_id(target_id)
                .unwrap_or(target_id.as_str())
                .to_owned();
            (
                css_name,
                resolve_values_expression(expression, manifest, &resolved.parameters),
            )
        })
        .collect();
    // An Effect on the popup surfaces says, apart from its values, which of them it applies to:
    // `effects.<short id>.<flyout|panel|overlay>` is `1` or `0`, for an Effect whose registry
    // declares them (the bundled Popup motion and Liquid).
    if let Some(kinds) = &resolved.presentations {
        let short_id = effect_short_id(&manifest.id);
        for kind in PresentationKind::ALL {
            let id = format!("effects.{short_id}.{}", kind.name());
            if let Some(name) = crate::theme_keys::css_name_for_id(&id) {
                declarations.push((
                    name.to_owned(),
                    if kinds.contains(&kind) { "1" } else { "0" }.to_owned(),
                ));
            }
        }
    }
    declarations
}

fn push_resolved_effect_css(css: &mut String, resolved: &ResolvedEffect<'_>) {
    css.push_str(":root {\n");
    for (name, value) in resolved_effect_declarations(resolved) {
        css.push_str(&format!("  {name}: {value};\n"));
    }
    css.push_str("}\n");
}

/// Substitutes every `{...}` placeholder in one `[values]` expression: `{effects.<this Effect's
/// own short id>.<param>}` becomes that parameter's live resolved value (`css_value`); any other
/// `{<registry id>}` becomes a live `var(<its own CSS alias>)` reference, exactly like a Theme
/// layer's own declarations (`crate::style::theme_layer`) — never a value baked in at parse time,
/// so it keeps tracking that other token (e.g. a Theme color) if it later changes. An id with no
/// known registry alias is left as literal, unresolved text — `validate_values` refuses this at
/// manifest-load time, so this only matters for a value already known to be well-formed.
fn resolve_values_expression(
    expression: &str,
    manifest: &EffectManifest,
    parameters: &BTreeMap<String, ParameterValue>,
) -> String {
    let short_id = effect_short_id(&manifest.id);
    let mut result = String::with_capacity(expression.len());
    let mut rest = expression;
    while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            result.push_str(&rest[start..]);
            return result;
        };
        let placeholder = &after[..end];
        let own_param = placeholder
            .strip_prefix("effects.")
            .and_then(|rest| rest.strip_prefix(short_id))
            .and_then(|rest| rest.strip_prefix('.'));
        let substituted = if let Some(param) = own_param {
            parameters.get(param).map(css_value).unwrap_or_default()
        } else {
            crate::theme_keys::css_name_for_id(placeholder)
                .map(|name| format!("var({name})"))
                .unwrap_or_else(|| placeholder.to_owned())
        };
        result.push_str(&substituted);
        rest = &after[end + 1..];
    }
    result.push_str(rest);
    result
}

/// Every `{...}` placeholder in a `[values]` expression, in order, braces stripped.
fn values_placeholders(expression: &str) -> Vec<&str> {
    let mut placeholders = Vec::new();
    let mut rest = expression;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else { break };
        placeholders.push(&after[..end]);
        rest = &after[end + 1..];
    }
    placeholders
}

/// Validates the `[values]` of a manifest: every target must be a real
/// registry id (the coordinator's "verify every effect.css target token exists in the registry",
/// extended to `[values]` targets), and every `{...}` placeholder must resolve — to one of this
/// Effect's own declared parameters (`{effects.<own short id>.<param>}`) or to a real registry id.
fn validate_values(manifest: &EffectManifest) -> Result<(), EffectError> {
    let short_id = effect_short_id(&manifest.id);
    for (target_id, expression) in &manifest.values {
        if crate::theme_keys::css_name_for_id(target_id).is_none() {
            return Err(EffectError::Invalid(format!(
                "Effect `{}` values target unknown registry token `{target_id}`",
                manifest.id
            )));
        }
        for placeholder in values_placeholders(expression) {
            if let Some(rest) = placeholder.strip_prefix("effects.") {
                let Some((segment, param)) = rest.split_once('.') else {
                    return Err(EffectError::Invalid(format!(
                        "Effect `{}` values expression references invalid placeholder `{{{placeholder}}}`",
                        manifest.id
                    )));
                };
                if segment != short_id {
                    return Err(EffectError::Invalid(format!(
                        "Effect `{}` values expression references another Effect's own parameter `{{{placeholder}}}`",
                        manifest.id
                    )));
                }
                if !manifest.parameters.contains_key(param) {
                    return Err(EffectError::Invalid(format!(
                        "Effect `{}` values expression references unknown parameter `{{{placeholder}}}`",
                        manifest.id
                    )));
                }
            } else if crate::theme_keys::css_name_for_id(placeholder).is_none() {
                return Err(EffectError::Invalid(format!(
                    "Effect `{}` values expression references unknown token `{{{placeholder}}}`",
                    manifest.id
                )));
            }
        }
    }
    Ok(())
}

/// Observe Effect state and package contents recursively. Invalid edits keep the last valid
/// catalog; valid changes are recomposed independently for every affected public surface.
pub(crate) fn register_watcher(
    supervisor: &mut ServiceSupervisor,
    runtime: Arc<EffectRuntime>,
    settings_state: Option<Arc<crate::settings::SettingsState>>,
    publisher: Arc<Publisher>,
) {
    supervisor.spawn("effects-watch", move |context| {
        run_watcher(
            context,
            runtime.clone(),
            settings_state.clone(),
            publisher.clone(),
        )
    });
}

/// What wakes the Effect watcher's loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchSignal {
    /// Files of the library changed.
    Changed,
    /// The shell stops.
    Stop,
}

/// Waits for a quiet [`DEBOUNCE`] after a change, absorbing the changes that follow; `false` when
/// the shell stops meanwhile.
fn settle(signals: &std::sync::mpsc::Receiver<WatchSignal>) -> bool {
    loop {
        match signals.recv_timeout(DEBOUNCE) {
            Ok(WatchSignal::Changed) => {}
            Ok(WatchSignal::Stop) => return false,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return true,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
}

fn run_watcher(
    context: ServiceContext,
    runtime: Arc<EffectRuntime>,
    settings_state: Option<Arc<crate::settings::SettingsState>>,
    publisher: Arc<Publisher>,
) -> Result<(), String> {
    // `Changed` for a batch of file changes, `Stop` when the shell stops: the loop blocks on the
    // channel with no timeout, so an untouched library costs no wake-up.
    let (tx, rx) = std::sync::mpsc::channel::<WatchSignal>();
    let changes = tx.clone();
    let _watcher = loof_winsys::dir_watch::DirWatcher::watch(
        "loof-effects-files",
        runtime.root(),
        true,
        move |_| {
            let _ = changes.send(WatchSignal::Changed);
        },
    )
    .map_err(|error| format!("Effect library watch failed: {error}"))?;
    context.on_stop(move || {
        let _ = tx.send(WatchSignal::Stop);
    });
    eprintln!(
        "[loof-core] live-reload Effects active: {}",
        runtime.root().display()
    );

    let style_sources = || {
        settings_state
            .as_ref()
            .and_then(|state| state.style_snapshot())
    };
    let mut last = typed_styles(&runtime, style_sources().as_ref());
    while !context.is_stopping() {
        // Blocked on file changes: no heartbeat is expected meanwhile.
        context.parked();
        match rx.recv() {
            Ok(WatchSignal::Changed) => {}
            Ok(WatchSignal::Stop) => break,
            Err(_) => return Err("Effect watcher channel closed".to_owned()),
        }
        context.heartbeat();
        if !settle(&rx) {
            break;
        }
        if let Err(error) = runtime.reload() {
            eprintln!(
                "[loof-core] invalid Effect library edit ignored; last valid composition retained ({error})"
            );
            continue;
        }
        let current = typed_styles(&runtime, style_sources().as_ref());
        for (surface, style) in &current {
            if last.get(surface) != Some(style) {
                eprintln!("[loof-core] Effects changed for {surface} -> typed style push");
                publisher.broadcast_to_surface(
                    surface,
                    &ToUi::Style {
                        style: style.clone(),
                        immediate: false,
                    },
                );
            }
        }
        last = current;
    }
    eprintln!("[loof-core] Effect watcher stopped.");
    Ok(())
}

/// Typed style of each Bar or Dock surface known to the Effects (the composed CSS no
/// longer goes to the host). Through [`crate::style::composed_style`], the same composition as the
/// WebSocket router's: the layer of an instance is under the Effects here too, so a restyle from an
/// Effect never pushes a style the router's would overwrite.
pub(crate) fn typed_styles(
    runtime: &EffectRuntime,
    snapshot: Option<&crate::style::StyleSnapshot>,
) -> BTreeMap<SurfaceId, loof_style::Style> {
    runtime
        .surface_ids()
        .into_iter()
        .filter_map(|surface| {
            let slice = runtime.slice(&surface)?;
            let style = crate::style::composed_style(slice, snapshot, Some(runtime), &surface);
            Some((surface, style))
        })
        .collect()
}

/// A Theme that turns off every bundled Effect whose settings the Theme carries: what an Effect the
/// library does not assign meant before the settings of Effects moved to the Themes, which the
/// tests of assignments still read.
#[cfg(test)]
pub(crate) fn theme_driven_off() -> &'static BTreeMap<String, String> {
    static OFF: std::sync::OnceLock<BTreeMap<String, String>> = std::sync::OnceLock::new();
    OFF.get_or_init(|| {
        BUNDLED_EFFECTS
            .iter()
            .filter_map(|source| {
                let manifest: toml::Table = toml::from_str(source.manifest).ok()?;
                let node = theme_node(manifest.get("id")?.as_str()?)?;
                Some((theme_key(node, "enabled"), "0".to_owned()))
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The watcher's loop absorbs a burst of changes, and a stop ends it even mid-burst.
    #[test]
    fn a_burst_settles_and_a_stop_ends_the_wait() {
        let (tx, rx) = std::sync::mpsc::channel();
        for _ in 0..3 {
            tx.send(WatchSignal::Changed).unwrap();
        }
        assert!(settle(&rx));
        assert!(rx.try_recv().is_err(), "the burst was absorbed");
        tx.send(WatchSignal::Changed).unwrap();
        tx.send(WatchSignal::Stop).unwrap();
        assert!(!settle(&rx));
        drop(tx);
        assert!(!settle(&rx));
    }

    #[test]
    fn all_surfaces_reaches_every_bar_and_dock() {
        let bar = SurfaceId::new_public("bar").unwrap();
        let dock = SurfaceId::new_public("dock").unwrap();
        let scope = AssignmentScope::AllSurfaces;
        assert!(scope_matches(&scope, &bar, EffectTarget::Bar));
        assert!(scope_matches(&scope, &dock, EffectTarget::Dock));
        assert!(!scope_matches(
            &scope,
            &SurfaceId::internal_popup(),
            EffectTarget::NotificationPanel
        ));
        let toml = toml::to_string(&EffectAssignment {
            effect: "x".into(),
            enabled: true,
            scope,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        })
        .unwrap();
        assert!(toml.contains("kind = \"all_surfaces\""), "{toml}");
    }
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn id(value: &str) -> SurfaceId {
        SurfaceId::new_public(value).unwrap()
    }

    fn surfaces() -> Vec<(SurfaceId, EffectTarget)> {
        vec![
            (id("bar-main"), EffectTarget::Bar),
            (id("dock-main"), EffectTarget::Dock),
            (id("dock-top"), EffectTarget::Dock),
            (SurfaceId::internal_popup(), EffectTarget::NotificationPanel),
        ]
    }

    /// The package `gloof-dock-launch` shipped as, before it became `gloof-dock-app-response`: its
    /// `[values]` name registry ids that were renamed with it.
    const OLD_DOCK_LAUNCH_MANIFEST: &str = r#"format = 3
id = "gloof-dock-launch"
name = "Dock launch animation"
version = "1.0.0"
author = "gloof"
description = "Answers a launch from the Dock."
targets = ["dock"]
zones = ["dock.icon.launch"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.launch]
kind = "choice"
default = "bounce"
values = ["bounce", "pulse"]
labels = { bounce = "Bounce", pulse = "Pulse" }

[parameters.height]
kind = "length"
default = "10px"
min = 2.0
max = 32.0
step = 1.0

[values]
"effects.dock-launch.launch" = "{effects.dock-launch.launch}"
"effects.dock-launch.height" = "{effects.dock-launch.height}"
"#;

    /// The package `gloof-dock-app-response` shipped as in 1.0.0, with its `height`
    /// parameter, before the intensity and the duration became the common parameters of its three
    /// cases.
    const FIRST_DOCK_APP_RESPONSE_MANIFEST: &str = r##"format = 3
id = "gloof-dock-app-response"
name = "App response"
version = "1.0.0"
author = "gloof"
description = "Answers what happens to an application on the Dock: the icon bounces or pulses on a launch, presses on a click on an open application, and deflates when a window of the application closes."
targets = ["dock"]
zones = ["dock.icon.launch", "dock.icon.focus", "dock.icon.close"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.launch]
kind = "choice"
default = "bounce"
values = ["bounce", "pulse", "none"]
labels = { bounce = "Bounce", pulse = "Pulse", none = "None" }

[parameters.focus]
kind = "choice"
default = "press"
values = ["press", "none"]
labels = { press = "Press", none = "None" }

[parameters.close]
kind = "choice"
default = "deflate"
values = ["deflate", "none"]
labels = { deflate = "Deflate", none = "None" }

[parameters.intensity]
kind = "number"
default = 1.0
min = 0.5
max = 2.0
step = 0.05

[parameters.color]
kind = "color"
default = "var(--primary-300, #c887d3)"

[parameters.duration]
kind = "number"
default = 600.0
min = 300.0
max = 1500.0
step = 10.0

[parameters.height]
kind = "length"
default = "10px"
min = 2.0
max = 32.0
step = 1.0

[parameters.timeout]
kind = "number"
default = 10.0
min = 2.0
max = 30.0
step = 1.0

# Like `gloof-dock-unpin`: no generic neutral-base token, the GPUI host reads this Effect's own
# `effects.dock-app-response.*` registry ids directly (`crates/loof-gpui-host/src/dock_theme.rs`),
# `None` while the Effect is inactive (an icon then stays still). Each `[values]` entry therefore
# targets that very same id: the Effect's own parameter *is* the rendered token.
#
# First shipped as `gloof-dock-launch` (launch only, no `focus`, `close` or `intensity`, no `none`
# launch); `crates/loof-core/src/effects.rs` carries the assignment over to this id.
[values]
"effects.dock-app-response.launch" = "{effects.dock-app-response.launch}"
"effects.dock-app-response.focus" = "{effects.dock-app-response.focus}"
"effects.dock-app-response.close" = "{effects.dock-app-response.close}"
"effects.dock-app-response.intensity" = "{effects.dock-app-response.intensity}"
"effects.dock-app-response.color" = "{effects.dock-app-response.color}"
"effects.dock-app-response.duration" = "{effects.dock-app-response.duration}"
"effects.dock-app-response.height" = "{effects.dock-app-response.height}"
"effects.dock-app-response.timeout" = "{effects.dock-app-response.timeout}"
"##;

    /// See `resolved_style_matches_the_pre_3d_golden_for_every_bundled_effect`.
    const GOLDEN_REWRITE_VARIABLE: &str = "LOOF_EFFECTS_GOLDEN_REWRITE";

    /// The 5 bundled Effects, each active alone: its target surface + `Slice`, its manifest
    /// defaults (empty override map — `resolve_effects` fills in `spec.default`), and one
    /// non-default value per parameter, all respecting that parameter's own bounds/step. Mirrors,
    /// field for field, the harness that captured
    /// `crates/loof-core/tests/fixtures/effects-golden/*.json` from a temporary worktree pinned at
    /// 59065fce (the commit right before this change) — same assignments, same
    /// parameter sets, so the two `Style`s this produces (there, format ≤2 CSS-based Effects;
    /// here, format 3 `[values]`-based ones) are directly comparable. `gloof-dock-app-response` post-dates that harness: its fixtures were captured from this very
    /// resolution when it was added, and again when it took Dock unpin and Dock attention glow
    /// in.
    #[expect(
        clippy::type_complexity,
        reason = "a straight fixture table, not worth a struct here"
    )]
    fn golden_cases() -> Vec<(
        &'static str,
        SurfaceId,
        crate::style::Slice,
        BTreeMap<String, ParameterValue>,
        BTreeMap<String, ParameterValue>,
    )> {
        vec![
            (
                BUNDLED_LIQUID_ID,
                id("dock-main"),
                crate::style::Slice::Dock,
                BTreeMap::new(),
                BTreeMap::from([
                    (
                        "character".to_owned(),
                        ParameterValue::Text("honey".to_owned()),
                    ),
                    ("amount".to_owned(), ParameterValue::Number(2.0)),
                    ("stiffness".to_owned(), ParameterValue::Number(500.0)),
                    ("wave_speed".to_owned(), ParameterValue::Number(600.0)),
                    ("damping".to_owned(), ParameterValue::Number(12.0)),
                    ("viscosity".to_owned(), ParameterValue::Number(50.0)),
                ]),
            ),
            (
                "gloof-dock-app-response",
                id("dock-main"),
                crate::style::Slice::Dock,
                BTreeMap::new(),
                BTreeMap::from([
                    (
                        "launch".to_owned(),
                        ParameterValue::Text("pulse".to_owned()),
                    ),
                    ("focus".to_owned(), ParameterValue::Text("none".to_owned())),
                    ("close".to_owned(), ParameterValue::Text("none".to_owned())),
                    ("unpin".to_owned(), ParameterValue::Text("burn".to_owned())),
                    ("ungroup".to_owned(), ParameterValue::Text("zap".to_owned())),
                    ("intensity".to_owned(), ParameterValue::Number(1.5)),
                    (
                        "color".to_owned(),
                        ParameterValue::Text("#112233".to_owned()),
                    ),
                    ("duration".to_owned(), ParameterValue::Number(900.0)),
                    ("timeout".to_owned(), ParameterValue::Number(20.0)),
                    ("particles".to_owned(), ParameterValue::Number(10.0)),
                    ("spread".to_owned(), ParameterValue::Text("50px".to_owned())),
                    (
                        "attention".to_owned(),
                        ParameterValue::Text("bounce".to_owned()),
                    ),
                    (
                        "attention-color".to_owned(),
                        ParameterValue::Text("#445566".to_owned()),
                    ),
                    (
                        "attention-period".to_owned(),
                        ParameterValue::Number(2500.0),
                    ),
                    (
                        "attention-glow".to_owned(),
                        ParameterValue::Text("20px".to_owned()),
                    ),
                    // The seven settings of the former Effect Dock focus follow, at the
                    // values its own golden used.
                    (
                        "follow_duration_ms".to_owned(),
                        ParameterValue::Number(500.0),
                    ),
                    (
                        "follow_hide_open_indicator_at_percent".to_owned(),
                        ParameterValue::Number(70.0),
                    ),
                    (
                        "follow_stretch_force".to_owned(),
                        ParameterValue::Number(0.04),
                    ),
                    (
                        "follow_stretch_limit".to_owned(),
                        ParameterValue::Number(6.5),
                    ),
                    ("follow_inertia".to_owned(), ParameterValue::Number(0.5)),
                    (
                        "follow_arrival_impact".to_owned(),
                        ParameterValue::Number(0.005),
                    ),
                    (
                        "follow_minimum_arrival_scale".to_owned(),
                        ParameterValue::Number(0.3),
                    ),
                ]),
            ),
            (
                "gloof-dock-organic-motion",
                id("dock-main"),
                crate::style::Slice::Dock,
                BTreeMap::new(),
                BTreeMap::from([
                    // The two settings of the former Effect Dock magnification, at the
                    // values its own golden used; its scale is `magnification_scale` now.
                    (
                        "magnification_scale".to_owned(),
                        ParameterValue::Number(2.7),
                    ),
                    (
                        "influence".to_owned(),
                        ParameterValue::Text("180px".to_owned()),
                    ),
                    // The background that follows the magnified icons.
                    ("edge_follow".to_owned(), ParameterValue::Boolean(false)),
                    (
                        "edge_margin".to_owned(),
                        ParameterValue::Text("12px".to_owned()),
                    ),
                    ("edge_smoothness".to_owned(), ParameterValue::Number(1.4)),
                    // And the eleven of the former Effect Dock organic drag, at the values its
                    // own golden used.
                    ("pickup_scale".to_owned(), ParameterValue::Number(2.5)),
                    ("rise".to_owned(), ParameterValue::Text("20px".to_owned())),
                    ("spring".to_owned(), ParameterValue::Number(0.25)),
                    ("momentum".to_owned(), ParameterValue::Number(0.6)),
                    ("tilt".to_owned(), ParameterValue::Number(1.0)),
                    ("tilt_limit".to_owned(), ParameterValue::Number(30.0)),
                    (
                        "relax_duration_ms".to_owned(),
                        ParameterValue::Number(200.0),
                    ),
                    (
                        "neighbor_pop_duration_ms".to_owned(),
                        ParameterValue::Number(400.0),
                    ),
                    ("group_dwell_ms".to_owned(), ParameterValue::Number(500.0)),
                    (
                        "group_container_scale".to_owned(),
                        ParameterValue::Number(1.3),
                    ),
                    (
                        "group_duration_ms".to_owned(),
                        ParameterValue::Number(300.0),
                    ),
                ]),
            ),
            (
                "gloof-systray-organic-drag",
                id("bar-main"),
                crate::style::Slice::Bar,
                BTreeMap::new(),
                BTreeMap::from([
                    ("pickup_scale".to_owned(), ParameterValue::Number(1.4)),
                    ("source_opacity".to_owned(), ParameterValue::Number(0.3)),
                    (
                        "ghost_background".to_owned(),
                        ParameterValue::Text("#ff00ff".to_owned()),
                    ),
                    (
                        "ghost_radius".to_owned(),
                        ParameterValue::Text("10px".to_owned()),
                    ),
                    ("lift_duration_ms".to_owned(), ParameterValue::Number(200.0)),
                    ("drop_duration_ms".to_owned(), ParameterValue::Number(220.0)),
                    (
                        "drop_arc".to_owned(),
                        ParameterValue::Text("10px".to_owned()),
                    ),
                    (
                        "neighbor_duration_ms".to_owned(),
                        ParameterValue::Number(180.0),
                    ),
                    (
                        "landing_duration_ms".to_owned(),
                        ParameterValue::Number(300.0),
                    ),
                    (
                        "landing_bounce_scale".to_owned(),
                        ParameterValue::Number(1.3),
                    ),
                    (
                        "landing_glow_color".to_owned(),
                        ParameterValue::Text("#00ff00".to_owned()),
                    ),
                    (
                        "landing_glow".to_owned(),
                        ParameterValue::Text("15px".to_owned()),
                    ),
                    (
                        "indicator_color".to_owned(),
                        ParameterValue::Text("#0000ff".to_owned()),
                    ),
                    (
                        "indicator_glow".to_owned(),
                        ParameterValue::Text("8px".to_owned()),
                    ),
                    (
                        "insertion_duration_ms".to_owned(),
                        ParameterValue::Number(150.0),
                    ),
                ]),
            ),
        ]
    }

    /// For each of the 6 bundled Effects, active alone (manifest defaults, then a
    /// non-default parameter set), the fully-resolved `Style` of its target slice must be byte-for-
    /// byte identical to `crates/loof-core/tests/fixtures/effects-golden/*.json`, captured at
    /// 59065fce — the commit right before this batch, when every bundled Effect still shipped
    /// `effect.css`. A literal, not analytical, "before vs after" comparison.
    ///
    /// Only an Effect younger than that capture (`gloof-dock-app-response`) may have its fixtures
    /// rewritten from the current resolution, when its parameters change shape:
    /// `LOOF_EFFECTS_GOLDEN_REWRITE=gloof-dock-app-response cargo test -p loof-core resolved_style_matches`
    /// (then review the fixture diff; the pre-3d ones stay as captured, but for the defaults the
    /// registry has changed since: the border of the Bar follows the Theme's; the dots of the
    /// window counter have a height).
    #[test]
    fn resolved_style_matches_the_pre_3d_golden_for_every_bundled_effect() {
        for (effect_id, surface, slice, default_parameters, custom_parameters) in golden_cases() {
            for (label, parameters) in [
                ("default", default_parameters),
                ("custom", custom_parameters),
            ] {
                let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/effects-golden")
                    .join(format!("{effect_id}-{label}.json"));
                let rewrite =
                    std::env::var(GOLDEN_REWRITE_VARIABLE).is_ok_and(|id| id == effect_id);
                let golden: Option<loof_style::Style> = (!rewrite).then(|| {
                    serde_json::from_str(&fs::read_to_string(&golden_path).unwrap_or_else(
                        |error| {
                            panic!(
                                "golden fixture `{}` unreadable: {error}",
                                golden_path.display()
                            )
                        },
                    ))
                    .unwrap()
                });

                let root = temp_root(&format!("golden-{effect_id}-{label}"));
                let runtime =
                    EffectRuntime::open_or_create(root.join("effects"), surfaces()).unwrap();
                let snapshot = runtime.snapshot().unwrap();
                let scope = if surface == id("bar-main") {
                    AssignmentScope::AllBars
                } else {
                    AssignmentScope::AllDocks
                };
                let draft = EffectDraft {
                    expected_revision: snapshot.revision,
                    assignments: vec![EffectAssignment {
                        effect: effect_id.to_owned(),
                        enabled: true,
                        scope,
                        parameters,
                        overrides: BTreeMap::new(),
                        presentations: BTreeSet::new(),
                    }],
                    imports: Vec::new(),
                    deletions: Vec::new(),
                };
                runtime.save_draft(&draft).unwrap();
                let sources = crate::style::Sources {
                    theme: Some(theme_driven_off()),
                    effects: Some(&runtime),
                };
                let current = crate::style::surface_style(slice, &sources, &surface);
                let Some(golden) = golden else {
                    let mut text = serde_json::to_string_pretty(&current).unwrap();
                    text.push('\n');
                    fs::write(&golden_path, text).unwrap();
                    let _ = fs::remove_dir_all(&root);
                    continue;
                };
                assert_eq!(
                    current,
                    golden,
                    "{effect_id}/{label}: resolved Style diverged from the pre-3d golden (fixture: {})",
                    golden_path.display()
                );
                let _ = fs::remove_dir_all(&root);
            }
        }
    }

    fn temp_root(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "loof-effects-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    /// A format 3 package: `extra` (parameter tables) first, then `[values]` — the caller's own
    /// when `extra` carries one, else a single entry writing a marker value.
    fn effect_manifest(id: &str, zone: &str, targets: &str, extra: &str) -> String {
        let values = if extra.contains("[values]") {
            ""
        } else {
            "\n[values]\n\"dock.motion.wave.scale\" = \"0.5\"\n"
        };
        format!(
            r#"format = 3
id = "{id}"
name = "{id}"
version = "1.0.0"
targets = [{targets}]
zones = ["{zone}"]
{extra}{values}"#
        )
    }

    fn install_effect(root: &Path, id: &str, zone: &str, targets: &str, extra: &str) {
        let directory = root.join(id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(MANIFEST_FILE),
            effect_manifest(id, zone, targets, extra),
        )
        .unwrap();
    }

    /// The ids of the Effects that apply to `surface`, in resolution order. Test oracle of Effect
    /// resolution: it says which Effects apply, `effect_css` says what they write.
    fn applied(runtime: &EffectRuntime, surface: &str) -> Vec<String> {
        let surface = id(surface);
        let Some(kind) = runtime.surface_kind(&surface) else {
            return Vec::new();
        };
        let catalog = runtime.catalog.read().unwrap();
        resolve_effects(&catalog, &surface, kind, Some(theme_driven_off()))
            .iter()
            .map(|resolved| resolved.effect.manifest.id.clone())
            .collect()
    }

    fn is_applied(runtime: &EffectRuntime, surface: &str, effect: &str) -> bool {
        applied(runtime, surface).iter().any(|id| id == effect)
    }

    fn encoded_archive(filename: &str, entries: &[(&str, &str)]) -> EffectArchiveImport {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        for (name, body) in entries {
            archive.start_file(*name, options).unwrap();
            archive.write_all(body.as_bytes()).unwrap();
        }
        let bytes = archive.finish().unwrap().into_inner();
        EffectArchiveImport {
            filename: filename.to_owned(),
            archive_base64: BASE64_STANDARD.encode(bytes),
        }
    }

    fn archive_import(import: &EffectImport) -> EffectArchiveImport {
        let id = toml::from_str::<EffectManifest>(&import.manifest)
            .unwrap()
            .id;
        encoded_archive(
            &format!("{id}{ARCHIVE_EXTENSION}"),
            &[(MANIFEST_FILE, import.manifest.as_str())],
        )
    }

    fn effect_import(id: &str, zone: &str) -> EffectArchiveImport {
        archive_import(&EffectImport {
            manifest: effect_manifest(
                id,
                zone,
                "\"dock\"",
                "\n[values]\n\"dock.motion.wave.scale\" = \"0.8\"\n",
            ),
        })
    }

    /// The Effect Liquid is off until applied, its manifest defaults are Water's, and they are
    /// the registry's own (`dock.motion.liquid.*`, `effects.liquid.*`), so that a Dock with the
    /// Effect applied and nothing set is the water the owner validated.
    #[test]
    fn the_liquid_effect_defaults_are_the_waters_in_its_manifest_and_in_the_registry() {
        use loof_style::fluid::SurfaceParams;
        let manifest = toml::from_str::<EffectManifest>(include_str!(
            "../assets/effects/gloof-liquid/effect.toml"
        ))
        .unwrap();
        validate_manifest(&manifest).unwrap();
        let water = SurfaceParams::WATER;
        let default = |name: &str| match &manifest.parameters[name].default {
            ParameterValue::Number(number) => *number as f32,
            other => panic!("{name}: {other:?}"),
        };
        assert_eq!(default("amount"), 1.);
        assert_eq!(default("stiffness"), water.stiffness);
        assert_eq!(default("wave_speed"), water.wave_speed());
        assert_eq!(default("damping"), water.damping);
        assert_eq!(default("viscosity"), water.smoothing);
        assert_eq!(
            manifest.parameters["character"].default,
            ParameterValue::Text("water".to_owned())
        );
        let registry = loof_registry::Registry;
        for (name, id) in [
            ("amount", "amount"),
            ("stiffness", "stiffness"),
            ("wave_speed", "wave-speed"),
            ("damping", "damping"),
            ("viscosity", "viscosity"),
        ] {
            for prefix in ["dock.motion.liquid", "effects.liquid"] {
                let param = registry.param(&format!("{prefix}.{id}")).unwrap();
                assert_eq!(
                    param.default.parse::<f32>().unwrap(),
                    default(name),
                    "{prefix} {id}"
                );
                let spec = &manifest.parameters[name];
                assert_eq!(
                    (param.min, param.max, param.step),
                    (spec.min, spec.max, spec.step),
                    "{prefix} {id}: the bounds of the registry and of the manifest"
                );
            }
        }
        // Off without the Effect, on with it, whatever the rest says.
        assert_eq!(
            registry
                .param("dock.motion.liquid.enabled")
                .unwrap()
                .default,
            "0"
        );
        assert_eq!(manifest.values["dock.motion.liquid.enabled"], "1");
        // A new Effect of the Dock is not switched on for an installation: the Theme's default.
        assert_eq!(
            registry.param("effects.liquid.enabled").unwrap().default,
            "0"
        );
    }

    /// An Effect reaches a surface as CSS custom properties: a `[values]` target whose registry
    /// param has no `--` alias is written under its dotted id, which the CSS reader drops, and the
    /// Effect then does nothing without a word (the liquid and the hill were so).
    #[test]
    fn every_value_a_bundled_effect_writes_has_a_css_name() {
        for source in BUNDLED_EFFECTS {
            let manifest = toml::from_str::<EffectManifest>(source.manifest).unwrap();
            for target in manifest.values.keys() {
                let name = crate::theme_keys::css_name_for_id(target);
                assert!(
                    name.is_some_and(|name| name.starts_with("--")),
                    "{}: `{target}` has no CSS alias in the registry ({name:?})",
                    manifest.id
                );
            }
        }
    }

    #[test]
    fn a_library_seeds_the_bundled_effects_with_no_assignment_and_leaves_it_so() {
        // The Theme carries their settings: installed, protected, never assigned.
        let root = temp_root("liquid-seed").join("effects");
        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        assert!(
            snapshot.assignments.is_empty(),
            "{:?}",
            snapshot.assignments
        );
        assert!(
            snapshot
                .effects
                .iter()
                .any(|effect| effect.manifest.id == BUNDLED_LIQUID_ID && effect.protected)
        );
        // A second start changes nothing.
        let again = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        assert_eq!(again.snapshot().unwrap().assignments, snapshot.assignments);
    }

    #[test]
    fn gloof_effect_archive_accepts_a_values_package_and_rejects_open_structures() {
        let manifest = include_str!("../assets/effects/gloof-dock-organic-motion/effect.toml");
        let source = EffectImport {
            manifest: manifest.to_owned(),
        };
        let decoded = decode_archive(&archive_import(&source)).unwrap();
        assert_eq!(decoded.effect.manifest.id, BUNDLED_DOCK_ORGANIC_MOTION_ID);
        assert_eq!(decoded.effect.manifest.format, 3);
        assert!(!decoded.effect.manifest.values.is_empty());

        let systray_source = BUNDLED_EFFECTS
            .iter()
            .copied()
            .find(|source| source.manifest.contains(BUNDLED_SYSTRAY_ORGANIC_DRAG_ID))
            .expect("bundled Systray drag Effect");
        let systray = decode_import(&bundled_import(systray_source)).unwrap();
        assert_eq!(systray.manifest.format, 3);
        assert_eq!(
            systray.manifest.module_hooks,
            BTreeSet::from(["systray.drag".to_owned()])
        );
        assert!(systray.manifest.zones.contains("module.systray.drag"));

        let extra = encoded_archive(
            "extra.gloof-effect",
            &[
                (MANIFEST_FILE, manifest),
                ("README.md", "not part of an Effect unit"),
            ],
        );
        assert!(matches!(
            decode_archive(&extra),
            Err(EffectError::Invalid(message)) if message.contains("nothing else")
        ));

        let nested = encoded_archive(
            "nested.gloof-effect",
            &[("gloof-dock-organic-motion/effect.toml", manifest)],
        );
        assert!(matches!(
            decode_archive(&nested),
            Err(EffectError::Invalid(message)) if message.contains("archive root")
        ));

        let wrong_extension = EffectArchiveImport {
            filename: "gloof-dock-organic-motion.zip".to_owned(),
            ..archive_import(&source)
        };
        assert!(matches!(
            decode_archive(&wrong_extension),
            Err(EffectError::Invalid(message)) if message.contains(ARCHIVE_EXTENSION)
        ));
    }

    /// A package that ships CSS is refused, from an archive or a manifest, with one explicit
    /// reason rather than a bare "unknown field".
    #[test]
    fn legacy_css_effects_are_refused_with_an_explicit_reason() {
        let legacy = "format = 1\nid = \"outline\"\nname = \"Outline\"\nversion = \"1.0.0\"\n\
                      css = \"effect.css\"\ntargets = [\"dock\"]\nzones = [\"dock.icon.outline\"]\n";
        let refused = |result: Result<_, EffectError>| match result {
            Err(EffectError::Invalid(message)) => message == LEGACY_CSS_EFFECT_MESSAGE,
            _ => false,
        };

        // An archive carrying a CSS file, whatever its manifest says.
        let with_css = encoded_archive(
            "outline.gloof-effect",
            &[
                (MANIFEST_FILE, legacy),
                ("effect.css", ".dock { opacity: .5; }"),
            ],
        );
        assert!(refused(decode_archive(&with_css).map(drop)));
        let format_3_with_css = encoded_archive(
            "outline.gloof-effect",
            &[
                (
                    MANIFEST_FILE,
                    &effect_manifest("outline", "dock.icon.outline", "\"dock\"", ""),
                ),
                ("effect.css", ".dock { opacity: .5; }"),
            ],
        );
        assert!(refused(decode_archive(&format_3_with_css).map(drop)));

        // A manifest alone: format 1 or 2, a `css` key under any format, a `css_variable`.
        let format_2 = legacy
            .replace("format = 1", "format = 2")
            .replace("css = \"effect.css\"\n", "");
        let format_3_css = legacy.replace("format = 1", "format = 3");
        let css_variable =
            "format = 3\nid = \"outline\"\nname = \"Outline\"\nversion = \"1.0.0\"\n\
                            targets = [\"dock\"]\nzones = [\"dock.icon.outline\"]\n\n\
                            [parameters.value]\nkind = \"number\"\n\
                            css_variable = \"--gloof-effect-outline-value\"\ndefault = 1.0\n"
                .to_owned();
        for manifest in [legacy.to_owned(), format_2, format_3_css, css_variable] {
            let result = decode_import(&EffectImport {
                manifest: manifest.clone(),
            });
            assert!(refused(result.map(drop)), "{manifest}");
        }
        // A genuine syntax error keeps its own message.
        assert!(matches!(
            decode_import(&EffectImport { manifest: "format = ".to_owned() }),
            Err(EffectError::Invalid(message)) if message.contains("is invalid")
        ));
    }

    /// A values-based (format 3) `.gloof-effect` archive — `effect.toml` alone, no
    /// CSS file at all, the shape every bundled magnification/focus-follow/organic-drag Effect now
    /// ships as — imports with no conversion and no warnings, and re-packaging its own decoded
    /// manifest (simulating an export, since Effects have no dedicated export command yet) and
    /// re-importing it round-trips to the exact same manifest.
    #[test]
    fn a_values_based_archive_round_trips_without_conversion_or_warnings() {
        let manifest_text = include_str!("../assets/effects/gloof-dock-organic-motion/effect.toml");
        let archive = encoded_archive(
            "gloof-dock-organic-motion.gloof-effect",
            &[(MANIFEST_FILE, manifest_text)],
        );
        let decoded = decode_archive(&archive).unwrap();
        assert_eq!(
            decoded.effect.manifest.values["dock.motion.wave.scale"],
            "{effects.dock-organic-motion.magnification_scale}"
        );

        // Round trip: re-package the decoded manifest exactly as installed, decode again.
        let reexported = encoded_archive(
            "gloof-dock-organic-motion.gloof-effect",
            &[(MANIFEST_FILE, &decoded.import.manifest)],
        );
        let redecoded = decode_archive(&reexported).unwrap();
        assert_eq!(redecoded.effect.manifest, decoded.effect.manifest);
    }

    #[test]
    fn absent_library_seeds_the_bundled_effects_with_their_default_parameters() {
        let base = temp_root("seed");
        let root = base.join("effects");
        // Legacy `dock.css` / `bar.css` next to the library are not read any more: the
        // bundled Effects start from their manifest defaults.
        fs::write(base.join("dock.css"), ".dock { --wave-scale:2.35; }").unwrap();
        fs::write(base.join("bar.css"), ":root { --drag-ins:#ff55aa; }").unwrap();
        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let state = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        assert!(state.contains("format = 1"));
        // Dock attention glow is not seeded any more: Dock app response tells attention.
        assert!(!state.contains("gloof-dock-attention"));
        // Dock focus follow is not seeded any more either: Dock app response glides the focus
        // indicator.
        assert!(!state.contains("gloof-dock-focus-follow"));
        assert!(!root.join("gloof-dock-focus-follow").exists());
        // Dock magnification and Dock organic drag are not seeded any more either: Dock organic
        // motion is both.
        for retired in ["gloof-dock-magnification", "gloof-dock-organic-drag"] {
            assert!(!state.contains(retired), "{retired}");
            assert!(!root.join(retired).exists(), "{retired}");
        }
        assert!(state.contains(BUNDLED_DOCK_ORGANIC_MOTION_ID));
        assert!(state.contains(BUNDLED_DOCK_APP_RESPONSE_ID));
        assert!(state.contains(BUNDLED_SYSTRAY_ORGANIC_DRAG_ID));
        // All 4 bundled Effects are values-based, installed with only `effect.toml`.
        assert!(!root.join("gloof-dock-attention").exists());
        for id in [
            BUNDLED_DOCK_ORGANIC_MOTION_ID,
            BUNDLED_DOCK_APP_RESPONSE_ID,
            BUNDLED_SYSTRAY_ORGANIC_DRAG_ID,
        ] {
            assert!(!root.join(id).join("effect.css").exists(), "{id}");
        }
        assert!(
            fs::read_to_string(root.join("gloof-dock-app-response/effect.toml"))
                .unwrap()
                .contains("\"dock.motion.focus-slide.duration\"")
        );
        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(snapshot.effects.len(), BUNDLED_EFFECTS.len());
        assert!(snapshot.effects.iter().all(|effect| effect.protected));
        // No assignment: the Theme carries them, here at the registry's defaults.
        assert!(snapshot.assignments.is_empty());
        let css = runtime.effect_css(&id("dock-main"), None).unwrap();
        // `dock-app-response` has no generic neutral-base hook of its own: its `[values]` target its
        // own `effects.<id>.*` registry ids, the ones the GPUI host reads.
        //
        // Its six choices go out as bare keywords (Unpin and Ungroup, once Dock unpin's, and
        // Attention, once Dock attention glow's, included), and nothing is left of the Effects it
        // absorbed: the glow keeps its colour (primary-200), its pulse (1.1 s, now 1 100 ms) and its
        // radius.
        assert!(!css.contains("--gloof-effect-dock-unpin"));
        assert!(!css.contains("--gloof-effect-dock-attention"));
        assert!(css.contains("--gloof-effect-dock-app-response-attention: glow;"));
        assert!(css.contains("--gloof-effect-dock-app-response-follow: slide;"));
        assert!(css.contains(
            "--gloof-effect-dock-app-response-attention-color: var(--primary-200, #dab9df);"
        ));
        assert!(css.contains("--gloof-effect-dock-app-response-attention-period: 1100;"));
        assert!(css.contains("--gloof-effect-dock-app-response-attention-glow: 13px;"));
        assert!(css.contains("--gloof-effect-dock-app-response-unpin: poof;"));
        assert!(css.contains("--gloof-effect-dock-app-response-ungroup: dislock;"));
        assert!(css.contains("--gloof-effect-dock-app-response-particles: 7;"));
        assert!(css.contains("--gloof-effect-dock-app-response-spread: 30px;"));
        assert!(css.contains("--gloof-effect-dock-app-response-launch: bounce;"));
        assert!(css.contains("--gloof-effect-dock-app-response-focus: press;"));
        assert!(css.contains("--gloof-effect-dock-app-response-close: deflate;"));
        assert!(css.contains("--gloof-effect-dock-app-response-intensity: 1;"));
        assert!(
            css.contains("--gloof-effect-dock-app-response-color: var(--primary-300, #c887d3);")
        );
        assert!(css.contains("--gloof-effect-dock-app-response-duration: 600;"));
        assert!(!css.contains("--gloof-effect-dock-app-response-height"));
        assert!(css.contains("--gloof-effect-dock-app-response-timeout: 10;"));
        // Dock organic motion writes its two choices to its own ids, and the rest straight into the
        // generic `dock.motion.*` runtime hooks.
        assert!(css.contains("--gloof-effect-dock-organic-motion-magnification: wave;"));
        assert!(css.contains("--gloof-effect-dock-organic-motion-drag: organic;"));
        assert!(!css.contains("--gloof-effect-dock-magnification"));
        assert!(!css.contains("--gloof-effect-dock-focus-follow"));
        assert!(!css.contains("--gloof-effect-dock-organic-drag"));
        assert!(css.contains("--wave-scale: 2;"));
        assert!(css.contains("--wave-range: 100px;"));
        assert!(css.contains("--focus-slide-duration: calc(350 * 1ms);"));
        assert!(css.contains("--focus-slide-easing: cubic-bezier(.37, 0, .63, 1);"));
        assert!(css.contains("--focus-open-indicator-hide-at-percent: 86;"));
        assert!(css.contains("--focus-stretch-force: 0.025;"));
        assert!(css.contains("--focus-stretch-max: 5.5;"));
        assert!(css.contains("--focus-stretch-inertia: 0.62;"));
        assert!(css.contains("--focus-squash-force: 0.0035;"));
        assert!(css.contains("--focus-squash-min: 0.4;"));
        assert!(css.contains("--focus-stretch-easing: ease-in-out;"));
        assert!(css.contains("--drag-organic-enabled: 1;"));
        assert!(css.contains("--drag-lift: 2;"));
        assert!(css.contains("--drag-rise: 12px;"));
        assert!(css.contains("--drag-spring: 0.18;"));
        assert!(css.contains("--drag-damp: 0.8;"));
        assert!(css.contains("--drag-tilt: 0.7;"));
        assert!(css.contains("--drag-tilt-max: 20;"));
        assert!(css.contains("--drag-relax-duration: calc(160 * 1ms);"));
        assert!(css.contains("--drag-relax-easing: ease;"));
        assert!(css.contains("--drag-pop-duration: calc(340 * 1ms);"));
        assert!(css.contains("--drag-pop-easing: cubic-bezier(.34, 1.56, .64, 1);"));
        // The only Effect on the popup surfaces is Popup motion, on every Presentation,
        // at its defaults: the switches and the Presentations it applies to as flags.
        let popup_css = runtime
            .effect_css(&SurfaceId::internal_popup(), None)
            .unwrap();
        for declaration in [
            "--gloof-effect-surface-motion-enter-duration: 180;",
            "--gloof-effect-surface-motion-exit-duration: 140;",
            "--gloof-effect-surface-motion-exit-mirror: 1;",
            "--gloof-effect-surface-motion-zoom: 1;",
            "--gloof-effect-surface-motion-zoom-from: 0.92;",
            "--gloof-effect-surface-motion-exit-zoom-from: 0.92;",
            "--gloof-effect-surface-motion-origin: center;",
            "--gloof-effect-surface-motion-slide-distance: 32px;",
            "--gloof-effect-surface-motion-fade: 1;",
            "--gloof-effect-surface-motion-bounce: 0;",
            "--gloof-effect-surface-motion-bounce-start: 0.6;",
            "--gloof-effect-surface-motion-exit-fade: 1;",
            "--gloof-effect-surface-motion-zoom-curve-x1: 0.2;",
            "--gloof-effect-surface-motion-exit-fade-curve-y2: 1;",
            "--gloof-effect-surface-motion-funnel-neck: 8;",
            "--gloof-effect-surface-motion-tilt-perspective: 800px;",
            "--gloof-effect-surface-motion-flyout: 1;",
            "--gloof-effect-surface-motion-panel: 1;",
            "--gloof-effect-surface-motion-overlay: 1;",
        ] {
            assert!(
                popup_css.contains(declaration),
                "{declaration}
{popup_css}"
            );
        }
        let bar_css = runtime.effect_css(&id("bar-main"), None).unwrap();
        // `systray-drag` is values-based too: its `effects.systray-drag.*` registry ids are exactly
        // what the GPUI host reads (`crates/loof-gpui-host/src/systray.rs`), each `[values]` entry
        // targeting its own id straight from the resolved parameter, with the manifest default.
        assert!(bar_css.contains("--gloof-effect-systray-drag-ghost-background: "));
        assert!(bar_css.contains("--gloof-effect-systray-drag-indicator-color: "));
        assert!(
            !bar_css.contains("#ff55aa"),
            "bar.css is not read: {bar_css}"
        );

        let deletion = EffectDraft {
            expected_revision: snapshot.revision,
            assignments: snapshot.assignments,
            imports: Vec::new(),
            deletions: vec![BUNDLED_DOCK_ORGANIC_MOTION_ID.to_owned()],
        };
        assert!(matches!(
            runtime.save_draft(&deletion),
            Err(EffectError::Invalid(message)) if message.contains("cannot be deleted")
        ));
        fs::remove_dir_all(base).unwrap();
    }

    /// The same for `gloof-dock-app-response`.
    #[test]
    fn existing_library_adopts_the_dock_app_response_effect_once_and_keeps_it_disabled() {
        adopts_a_new_dock_effect_once_and_keeps_it_disabled(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            "dock.icon.launch",
            &[
                "--gloof-effect-dock-app-response-launch: bounce;",
                "--gloof-effect-dock-app-response-focus: press;",
                "--gloof-effect-dock-app-response-close: deflate;",
                "--gloof-effect-dock-app-response-unpin: poof;",
                "--gloof-effect-dock-app-response-ungroup: dislock;",
                "--gloof-effect-dock-app-response-duration: 600;",
                "--gloof-effect-dock-app-response-timeout: 10;",
                "--gloof-effect-dock-app-response-particles: 7;",
                "--gloof-effect-dock-app-response-spread: 30px;",
            ],
        );
    }

    /// A library holding every bundled Effect but `effect` adopts it once, protected, owning
    /// `zone`, with no assignment: the Theme draws it with the `declarations` of its defaults, and
    /// turned off there it stays off.
    fn adopts_a_new_dock_effect_once_and_keeps_it_disabled(
        effect: &str,
        zone: &str,
        declarations: &[&str],
    ) {
        let base = temp_root(&format!("adopt-{effect}"));
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS
            .iter()
            .copied()
            .filter(|source| !source.manifest.contains(&format!("id = \"{effect}\"")))
        {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
            let scope = match installed.manifest.targets.first().copied().unwrap() {
                EffectTarget::Bar => AssignmentScope::AllBars,
                EffectTarget::Dock => AssignmentScope::AllDocks,
                EffectTarget::NotificationPanel => AssignmentScope::AllNotificationPanels,
                EffectTarget::Surfaces => AssignmentScope::all_presentations(),
            };
            state.effects.push(EffectAssignment {
                effect: installed.manifest.id,
                enabled: true,
                scope,
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            });
        }
        let bundled = BUNDLED_EFFECTS.len();
        assert_eq!(state.effects.len(), bundled - 1);
        write_state(&root.join(STATE_FILE), &state).unwrap();

        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(snapshot.effects.len(), bundled);
        assert!(snapshot.effects.iter().any(|installed| {
            installed.manifest.id == effect
                && installed.protected
                && installed.manifest.zones.contains(zone)
        }));
        // Adopted with no assignment: the Theme carries it, on at the registry's default.
        assert!(
            snapshot
                .assignments
                .iter()
                .all(|assignment| assignment.effect != effect)
        );
        let css = runtime.effect_css(&id("dock-main"), None).unwrap();
        for declaration in declarations {
            assert!(css.contains(declaration), "{declaration} in {css}");
        }
        drop(runtime);

        // The Theme turns it off: a later start does not bring it back.
        let reopened = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        assert_eq!(reopened.snapshot().unwrap().assignments.len(), bundled - 1);
        let node = theme_node(effect).expect("a node of the Theme");
        let off = BTreeMap::from([(format!("effects.{node}.enabled"), "0".to_owned())]);
        let css = reopened.effect_css(&id("dock-main"), Some(&off)).unwrap();
        let prefix = format!("--gloof-effect-{}", effect_short_id(effect));
        assert!(!css.contains(&prefix));
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile that ran the first Dock app response package (1.0.0): the package is refreshed, and the
    /// `height` its assignment (and the override of a Dock) still carries is dropped, as the Effect no
    /// longer has it; what still exists stays, and the library opens and saves as before.
    #[test]
    fn a_refreshed_dock_app_response_package_drops_the_height_its_assignments_carried() {
        let base = temp_root("refreshed-dock-app-response");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                FIRST_DOCK_APP_RESPONSE_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        state.effects.push(EffectAssignment {
            effect: BUNDLED_DOCK_APP_RESPONSE_ID.to_owned(),
            enabled: true,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::from([
                (
                    "launch".to_owned(),
                    ParameterValue::Text("pulse".to_owned()),
                ),
                ("intensity".to_owned(), ParameterValue::Number(1.5)),
                ("height".to_owned(), ParameterValue::Text("16px".to_owned())),
            ]),
            overrides: BTreeMap::from([(
                id("dock-main"),
                SurfaceOverride {
                    enabled: None,
                    parameters: BTreeMap::from([
                        ("height".to_owned(), ParameterValue::Text("8px".to_owned())),
                        ("duration".to_owned(), ParameterValue::Number(900.0)),
                    ]),
                },
            )]),
            presentations: BTreeSet::new(),
        });
        write_state(&root.join(STATE_FILE), &state).unwrap();

        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        let installed = snapshot
            .effects
            .iter()
            .find(|effect| effect.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID)
            .expect("installed");
        assert!(!installed.manifest.parameters.contains_key("height"));
        assert!(installed.manifest.parameters.contains_key("intensity"));
        assert!(installed.manifest.parameters.contains_key("duration"));
        let assignment = snapshot
            .assignments
            .iter()
            .find(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
            .expect("assigned");
        assert_eq!(
            assignment.parameters,
            BTreeMap::from([
                (
                    "launch".to_owned(),
                    ParameterValue::Text("pulse".to_owned())
                ),
                ("intensity".to_owned(), ParameterValue::Number(1.5)),
            ])
        );
        assert_eq!(
            assignment.overrides[&id("dock-main")].parameters,
            BTreeMap::from([("duration".to_owned(), ParameterValue::Number(900.0))])
        );
        assert!(
            snapshot
                .assignment_issues
                .iter()
                .all(|issue| issue.effect != BUNDLED_DOCK_APP_RESPONSE_ID),
            "nothing left unresolved: {:?}",
            snapshot.assignment_issues
        );
        drop(runtime);

        // Persisted: reopened, the state is the same and nothing is pruned again.
        let state: EffectLibraryState =
            toml::from_str(&fs::read_to_string(root.join(STATE_FILE)).unwrap()).unwrap();
        let stored = state
            .effects
            .iter()
            .find(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap();
        assert!(!stored.parameters.contains_key("height"));
        assert!(
            !stored.overrides[&id("dock-main")]
                .parameters
                .contains_key("height")
        );
        let _ = fs::remove_dir_all(&base);
    }

    /// A profile seeded with the Effect under its first id, `gloof-dock-launch` (it only answered the
    /// launch then), whose `[values]` name tokens that no longer exist: the library opens, the old
    /// package is gone, and its assignment (scope, state, parameters, a Dock's own override) carries
    /// over to the Dock app response Effect, which is not assigned a second time.
    #[test]
    fn the_first_dock_launch_package_becomes_dock_app_response_and_keeps_its_settings() {
        let base = temp_root("renamed-dock-launch");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied().filter(|source| {
            !source
                .manifest
                .contains(&format!("id = \"{BUNDLED_DOCK_APP_RESPONSE_ID}\""))
        }) {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let old = root.join("gloof-dock-launch");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST_FILE), OLD_DOCK_LAUNCH_MANIFEST).unwrap();
        state.bundled_effects.insert("gloof-dock-launch".to_owned());
        state.effects.push(EffectAssignment {
            effect: "gloof-dock-launch".to_owned(),
            enabled: true,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::from([
                (
                    "launch".to_owned(),
                    ParameterValue::Text("pulse".to_owned()),
                ),
                ("height".to_owned(), ParameterValue::Text("16px".to_owned())),
                ("gone".to_owned(), ParameterValue::Number(1.0)),
            ]),
            overrides: BTreeMap::from([(
                id("dock-main"),
                SurfaceOverride {
                    enabled: Some(false),
                    parameters: BTreeMap::from([(
                        "timeout".to_owned(),
                        ParameterValue::Number(20.0),
                    )]),
                },
            )]),
            presentations: BTreeSet::new(),
        });
        write_state(&root.join(STATE_FILE), &state).unwrap();

        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        assert!(!old.exists(), "the old package is removed");
        assert!(
            snapshot
                .effects
                .iter()
                .all(|effect| effect.manifest.id != "gloof-dock-launch")
        );
        let response: Vec<_> = snapshot
            .assignments
            .iter()
            .filter(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
            .collect();
        assert_eq!(response.len(), 1, "assigned once, not seeded a second time");
        assert!(response[0].enabled);
        assert_eq!(response[0].scope, AssignmentScope::AllDocks);
        // `height` no longer exists on the new Effect: the intensity replaced it.
        assert_eq!(
            response[0].parameters,
            BTreeMap::from([(
                "launch".to_owned(),
                ParameterValue::Text("pulse".to_owned())
            )])
        );
        assert_eq!(
            response[0].overrides[&id("dock-main")],
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::from([("timeout".to_owned(), ParameterValue::Number(20.0))]),
            }
        );
        // The new package is installed, and its choices keep the user's launch preset.
        assert!(
            root.join(BUNDLED_DOCK_APP_RESPONSE_ID)
                .join(MANIFEST_FILE)
                .is_file()
        );
        drop(runtime);

        // Reopened, nothing moves again and the old id is not brought back.
        let reopened = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = reopened.snapshot().unwrap();
        assert_eq!(
            snapshot
                .assignments
                .iter()
                .filter(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
                .count(),
            1
        );
        assert!(
            snapshot
                .assignments
                .iter()
                .all(|assignment| assignment.effect != "gloof-dock-launch")
        );
        drop(reopened);
        fs::remove_dir_all(base).unwrap();
    }

    /// The package of the Effect `gloof-dock-unpin` as it shipped (1.0.0) before Dock app response took
    /// its Unpin and Ungroup in.
    const OLD_DOCK_UNPIN_MANIFEST: &str = r####"format = 3
id = "gloof-dock-unpin"
name = "Dock unpin"
version = "1.0.0"
author = "gloof"
description = "Animates an icon dragged off the Dock: it vanishes in a puff of smoke, flames or sparks when it is unpinned, and a group snaps apart when it is ungrouped."
targets = ["dock"]
zones = ["dock.icon.unpin"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.unpin]
kind = "choice"
default = "poof"
values = ["fade", "poof", "burn", "zap", "pop", "swirl", "shatter"]
labels = { fade = "Fade", poof = "Poof", burn = "Burn", zap = "Zap", pop = "Pop", swirl = "Swirl", shatter = "Shatter" }

[parameters.ungroup]
kind = "choice"
default = "dislock"
values = ["dislock", "burst", "fade", "zap"]
labels = { dislock = "Dislock", burst = "Burst", fade = "Fade", zap = "Zap" }

[parameters.color]
kind = "color"
default = "var(--primary-300, #c887d3)"

[parameters.duration]
kind = "number"
default = 520.0
min = 150.0
max = 1500.0
step = 10.0

[parameters.particles]
kind = "number"
default = 7.0
min = 3.0
max = 14.0
step = 1.0

[parameters.spread]
kind = "length"
default = "30px"
min = 8.0
max = 96.0
step = 1.0

# Like `gloof-dock-attention`: no generic neutral-base token, the GPUI host reads this Effect's own
# `effects.dock-unpin.*` registry ids directly (`crates/loof-gpui-host/src/dock_theme.rs`), `None`
# while the Effect is inactive (an icon dragged off the Dock then only fades). Each `[values]`
# entry therefore targets that very same id: the Effect's own parameter *is* the rendered token.
[values]
"effects.dock-unpin.unpin" = "{effects.dock-unpin.unpin}"
"effects.dock-unpin.ungroup" = "{effects.dock-unpin.ungroup}"
"effects.dock-unpin.color" = "{effects.dock-unpin.color}"
"effects.dock-unpin.duration" = "{effects.dock-unpin.duration}"
"effects.dock-unpin.particles" = "{effects.dock-unpin.particles}"
"effects.dock-unpin.spread" = "{effects.dock-unpin.spread}"
"####;

    /// The package of Dock app response as it shipped (1.2.0) before it took Dock unpin in.
    const OLD_DOCK_APP_RESPONSE_MANIFEST: &str = r####"format = 3
id = "gloof-dock-app-response"
name = "App response"
version = "1.2.0"
author = "gloof"
description = "Answers what happens to an application on the Dock: the icon bounces, pulses, rises, ripples or orbits on a launch, presses on a click on an open application, and deflates when a window of the application closes."
targets = ["dock"]
zones = ["dock.icon.launch", "dock.icon.focus", "dock.icon.close"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.launch]
kind = "choice"
default = "bounce"
values = ["bounce", "pulse", "rise", "ripple", "orbit", "none"]
labels = { bounce = "Bounce", pulse = "Pulse", rise = "Rise & settle", ripple = "Ripple", orbit = "Orbit", none = "None" }

[parameters.focus]
kind = "choice"
default = "press"
values = ["press", "none"]
labels = { press = "Press", none = "None" }

[parameters.close]
kind = "choice"
default = "deflate"
values = ["deflate", "none"]
labels = { deflate = "Deflate", none = "None" }

[parameters.intensity]
kind = "number"
default = 1.0
min = 0.5
max = 2.0
step = 0.05

[parameters.color]
kind = "color"
default = "var(--primary-300, #c887d3)"

[parameters.duration]
kind = "number"
default = 600.0
min = 300.0
max = 1500.0
step = 10.0

[parameters.timeout]
kind = "number"
default = 10.0
min = 2.0
max = 30.0
step = 1.0

# Like `gloof-dock-unpin`: no generic neutral-base token, the GPUI host reads this Effect's own
# `effects.dock-app-response.*` registry ids directly (`crates/loof-gpui-host/src/dock_theme.rs`),
# `None` while the Effect is inactive (an icon then stays still). Each `[values]` entry therefore
# targets that very same id: the Effect's own parameter *is* the rendered token.
#
# First shipped as `gloof-dock-launch` (launch only, no `focus`, `close` or `intensity`, no `none`
# launch); `crates/loof-core/src/effects.rs` carries the assignment over to this id.
#
# Only the choice of animation belongs to each case. `intensity` (a multiplier of every travel and
# size: the hop of a Bounce, the swell of a Pulse, the rise of a Rise, the spread of a Ripple, the arc
# of an Orbit, the sinking of a Press, the shrinking of a Deflate) and `duration` (the length of one
# launch hop or pulse, from which the cycles of a Rise, a Ripple and an Orbit and the durations of a
# Press, a quarter of it, and a Deflate, three fifths of it, follow) are common to the three. The
# pure curves of every case live in `crates/loof-style/src/motion.rs`. `color` tints the halo of a
# Pulse and the ring of a Ripple or an Orbit. Whatever the launch, the icon settles to rest in
# 120 ms when the window appears or the timeout runs out. The former
# `height` parameter is gone: it was the intensity of the launch alone; an assignment that still
# carries it loses it when the package is refreshed.
[values]
"effects.dock-app-response.launch" = "{effects.dock-app-response.launch}"
"effects.dock-app-response.focus" = "{effects.dock-app-response.focus}"
"effects.dock-app-response.close" = "{effects.dock-app-response.close}"
"effects.dock-app-response.intensity" = "{effects.dock-app-response.intensity}"
"effects.dock-app-response.color" = "{effects.dock-app-response.color}"
"effects.dock-app-response.duration" = "{effects.dock-app-response.duration}"
"effects.dock-app-response.timeout" = "{effects.dock-app-response.timeout}"
"####;

    /// A library as the previous version left it: every current bundled Effect installed, but App
    /// response as its 1.2.0 package and the Effect `gloof-dock-unpin` with its own, both assigned as
    /// given. Opened, it migrates; the runtime and the folder to remove come back.
    fn open_after_the_merge(
        name: &str,
        response: Option<EffectAssignment>,
        unpin: Option<EffectAssignment>,
    ) -> (PathBuf, EffectRuntime) {
        let base = temp_root(name);
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                OLD_DOCK_APP_RESPONSE_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let old = root.join("gloof-dock-unpin");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST_FILE), OLD_DOCK_UNPIN_MANIFEST).unwrap();
        state.bundled_effects.insert("gloof-dock-unpin".to_owned());
        state.effects.extend(response);
        state.effects.extend(unpin);
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        (base, runtime)
    }

    fn former(
        effect: &str,
        enabled: bool,
        scope: AssignmentScope,
        parameters: &[(&str, ParameterValue)],
    ) -> EffectAssignment {
        EffectAssignment {
            effect: effect.to_owned(),
            enabled,
            scope,
            parameters: parameters
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        }
    }

    fn word(value: &str) -> ParameterValue {
        ParameterValue::Text(value.to_owned())
    }

    /// The five animations the Dock `surface` shows, in the order of the Effect: launch, focus,
    /// close, unpin, ungroup; `None` while the Effect does not apply there.
    fn situations(runtime: &EffectRuntime, surface: &str) -> Option<[String; 5]> {
        use loof_style::Value;
        let sources = crate::style::Sources {
            theme: Some(theme_driven_off()),
            effects: Some(runtime),
        };
        let style = crate::style::surface_style(crate::style::Slice::Dock, &sources, &id(surface));
        let name = |value: Option<Value>| -> Option<String> {
            let json = match value? {
                Value::LaunchAnimation(value) => serde_json::to_value(value),
                Value::FocusAnimation(value) => serde_json::to_value(value),
                Value::CloseAnimation(value) => serde_json::to_value(value),
                Value::UnpinAnimation(value) => serde_json::to_value(value),
                Value::UngroupAnimation(value) => serde_json::to_value(value),
                other => panic!("not an animation: {other:?}"),
            }
            .unwrap();
            json.as_str().map(str::to_owned)
        };
        let get =
            |parameter: &str| name(style.get(&format!("effects.dock-app-response.{parameter}")));
        Some([
            get("launch")?,
            get("focus")?,
            get("close")?,
            get("unpin")?,
            get("ungroup")?,
        ])
    }

    fn app_response_of(runtime: &EffectRuntime) -> EffectAssignment {
        let assignments: Vec<_> = runtime
            .snapshot()
            .unwrap()
            .assignments
            .into_iter()
            .filter(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
            .collect();
        assert_eq!(assignments.len(), 1, "one assignment of Dock app response");
        assignments.into_iter().next().unwrap()
    }

    /// Neither the package, the id nor an assignment of the Effect that was merged remains.
    fn nothing_is_left_of_dock_unpin(base: &Path, runtime: &EffectRuntime) {
        let snapshot = runtime.snapshot().unwrap();
        assert!(!base.join("effects/gloof-dock-unpin").exists());
        assert!(
            snapshot
                .effects
                .iter()
                .all(|effect| effect.manifest.id != "gloof-dock-unpin")
        );
        assert!(
            snapshot
                .assignments
                .iter()
                .all(|assignment| assignment.effect != "gloof-dock-unpin")
        );
        assert!(
            snapshot.assignment_issues.is_empty(),
            "{:?}",
            snapshot.assignment_issues
        );
        let state = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        assert!(!state.contains("gloof-dock-unpin"), "{state}");
        let css = runtime
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap_or_default();
        assert!(!css.contains("dock-unpin"), "{css}");
    }

    /// Both Effects on every Dock at their defaults, the case of nearly every profile: the merged
    /// Effect is on, with the defaults (no parameter stored), and every situation animates as it did.
    #[test]
    fn dock_unpin_and_app_response_both_on_merge_into_the_defaults() {
        let (base, runtime) = open_after_the_merge(
            "merge-defaults",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
            Some(former(
                "gloof-dock-unpin",
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        nothing_is_left_of_dock_unpin(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled && merged.scope == AssignmentScope::AllDocks);
        assert!(
            merged.parameters.is_empty() && merged.overrides.is_empty(),
            "{merged:?}"
        );
        for dock in ["dock-main", "dock-top"] {
            assert_eq!(
                situations(&runtime, dock).unwrap(),
                ["bounce", "press", "deflate", "poof", "dislock"],
                "{dock}"
            );
        }
        assert_eq!(situations(&runtime, "bar-main"), None);
        // The new package is installed with the new situations, and the zone is Dock app response's.
        let installed = runtime
            .snapshot()
            .unwrap()
            .effects
            .into_iter()
            .find(|effect| effect.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap();
        assert!(installed.manifest.zones.contains("dock.icon.unpin"));
        for parameter in ["unpin", "ungroup", "particles", "spread"] {
            assert!(
                installed.manifest.parameters.contains_key(parameter),
                "{parameter}"
            );
        }
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// What Dock unpin and Dock app response had customised is what the merged Effect has, its Unpin and
    /// Ungroup unchanged, its spread and its duration brought to the common parameters.
    #[test]
    fn the_customised_settings_of_both_effects_carry_over_to_the_common_parameters() {
        let (base, runtime) = open_after_the_merge(
            "merge-customised",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[
                    ("launch", word("pulse")),
                    ("close", word("none")),
                    ("intensity", ParameterValue::Number(1.5)),
                    ("timeout", ParameterValue::Number(20.0)),
                ],
            )),
            Some(former(
                "gloof-dock-unpin",
                true,
                AssignmentScope::AllDocks,
                &[
                    ("unpin", word("burn")),
                    ("ungroup", word("zap")),
                    ("color", word("#112233")),
                    ("duration", ParameterValue::Number(800.0)),
                    ("particles", ParameterValue::Number(10.0)),
                    ("spread", word("50px")),
                ],
            )),
        );
        nothing_is_left_of_dock_unpin(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(
            merged.parameters,
            BTreeMap::from([
                ("launch".to_owned(), word("pulse")),
                ("close".to_owned(), word("none")),
                ("unpin".to_owned(), word("burn")),
                ("ungroup".to_owned(), word("zap")),
                ("intensity".to_owned(), ParameterValue::Number(1.5)),
                ("timeout".to_owned(), ParameterValue::Number(20.0)),
                // Dock unpin's colour: Dock app response's was the default.
                ("color".to_owned(), word("#112233")),
                // 800 ms of 520 at the reference: 920 ms of 600 (the step of the parameter is 10).
                ("duration".to_owned(), ParameterValue::Number(920.0)),
                ("particles".to_owned(), ParameterValue::Number(10.0)),
                // 50 px over the intensity that now multiplies it: 33 px (1.5 x 33 = 49.5).
                ("spread".to_owned(), word("33px")),
            ])
        );
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["pulse", "press", "none", "burn", "zap"]
        );
        // The unpin lasts as long as it did, give or take the step of the parameter: 800 ms.
        assert!((920. * 520. / 600. - 800.0_f64).abs() < 5.);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock app response's own duration and colour win when it set them: they were the launch's.
    #[test]
    fn the_common_duration_and_colour_of_app_response_win_when_it_set_them() {
        let (base, runtime) = open_after_the_merge(
            "merge-common-wins",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[
                    ("color", word("#445566")),
                    ("duration", ParameterValue::Number(900.0)),
                ],
            )),
            Some(former(
                "gloof-dock-unpin",
                true,
                AssignmentScope::AllDocks,
                &[
                    ("color", word("#112233")),
                    ("duration", ParameterValue::Number(800.0)),
                ],
            )),
        );
        let merged = app_response_of(&runtime);
        assert_eq!(merged.parameters["color"], word("#445566"));
        assert_eq!(merged.parameters["duration"], ParameterValue::Number(900.0));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock unpin on, Dock app response off: nothing but the unpin and the ungroup may start to animate,
    /// so the merged Effect is on with its launch, focus and close at none.
    #[test]
    fn an_app_response_that_was_off_does_not_start_when_dock_unpin_was_on() {
        let (base, runtime) = open_after_the_merge(
            "merge-response-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                false,
                AssignmentScope::AllDocks,
                &[("launch", word("orbit"))],
            )),
            Some(former(
                "gloof-dock-unpin",
                true,
                AssignmentScope::AllDocks,
                &[("unpin", word("shatter"))],
            )),
        );
        nothing_is_left_of_dock_unpin(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["none", "none", "none", "shatter", "dislock"]
        );
        assert_eq!(merged.parameters["launch"], word("none"));
        assert_eq!(merged.parameters["unpin"], word("shatter"));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock app response on, Dock unpin off: the icons only fade when they leave, as they did, so the
    /// merged Effect is on with its unpin and ungroup at none.
    #[test]
    fn a_dock_unpin_that_was_off_does_not_start_when_app_response_was_on() {
        let (base, runtime) = open_after_the_merge(
            "merge-unpin-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[("focus", word("lift"))],
            )),
            Some(former(
                "gloof-dock-unpin",
                false,
                AssignmentScope::AllDocks,
                &[("unpin", word("burn"))],
            )),
        );
        nothing_is_left_of_dock_unpin(&base, &runtime);
        assert!(app_response_of(&runtime).enabled);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["bounce", "lift", "deflate", "none", "none"]
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Both off: still off, and the choices of both wait for the day it is turned on.
    #[test]
    fn the_two_motion_effects_off_stay_off_and_keep_their_choices() {
        let (base, runtime) = open_after_the_merge(
            "merge-both-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                false,
                AssignmentScope::AllDocks,
                &[("launch", word("pulse"))],
            )),
            Some(former(
                "gloof-dock-unpin",
                false,
                AssignmentScope::AllDocks,
                &[("unpin", word("burn"))],
            )),
        );
        let merged = app_response_of(&runtime);
        assert!(!merged.enabled);
        assert_eq!(merged.parameters["launch"], word("pulse"));
        assert_eq!(merged.parameters["unpin"], word("burn"));
        assert_eq!(situations(&runtime, "dock-main"), None, "nothing animates");
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Two scopes: a Dock where only one of the two Effects applied keeps only that one's situations.
    #[test]
    fn a_dock_where_only_one_of_the_two_effects_applied_keeps_only_its_situations() {
        // Dock unpin on one Dock only.
        let (base, runtime) = open_after_the_merge(
            "merge-scope-unpin-narrow",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
            Some(former(
                "gloof-dock-unpin",
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                &[],
            )),
        );
        nothing_is_left_of_dock_unpin(&base, &runtime);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["bounce", "press", "deflate", "poof", "dislock"]
        );
        assert_eq!(
            situations(&runtime, "dock-top").unwrap(),
            ["bounce", "press", "deflate", "none", "none"]
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();

        // Dock app response on one Dock only: the other still unpins.
        let (base, runtime) = open_after_the_merge(
            "merge-scope-response-narrow",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-top")]),
                },
                &[],
            )),
            Some(former(
                "gloof-dock-unpin",
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        nothing_is_left_of_dock_unpin(&base, &runtime);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["none", "none", "none", "poof", "dislock"]
        );
        assert_eq!(
            situations(&runtime, "dock-top").unwrap(),
            ["bounce", "press", "deflate", "poof", "dislock"]
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();

        // Two disjoint scopes: the union, each Dock with its own Effect's situations.
        let (base, runtime) = open_after_the_merge(
            "merge-scope-disjoint",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-top")]),
                },
                &[],
            )),
            Some(former(
                "gloof-dock-unpin",
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                &[],
            )),
        );
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["none", "none", "none", "poof", "dislock"]
        );
        assert_eq!(
            situations(&runtime, "dock-top").unwrap(),
            ["bounce", "press", "deflate", "none", "none"]
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The overrides of a Dock carry over to the merged Effect: Dock app response's and Dock unpin's.
    #[test]
    fn the_overrides_of_a_dock_carry_over_to_the_merged_motion_effect() {
        let mut response = former(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            true,
            AssignmentScope::AllDocks,
            &[],
        );
        response.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("launch".to_owned(), word("rise"))]),
            },
        );
        let mut unpin = former(
            "gloof-dock-unpin",
            true,
            AssignmentScope::AllDocks,
            &[("unpin", word("fade"))],
        );
        unpin.overrides.insert(
            id("dock-main"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("unpin".to_owned(), word("pop"))]),
            },
        );
        unpin.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        let (base, runtime) = open_after_the_merge("merge-overrides", Some(response), Some(unpin));
        nothing_is_left_of_dock_unpin(&base, &runtime);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["bounce", "press", "deflate", "pop", "dislock"]
        );
        // Dock unpin was off on this Dock, Dock app response had its own launch there.
        assert_eq!(
            situations(&runtime, "dock-top").unwrap(),
            ["rise", "press", "deflate", "none", "none"]
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The intensity now multiplies the spread: the spread Dock unpin showed is divided by it, so
    /// that the particles travel as far as they did.
    #[test]
    fn the_spread_is_divided_by_the_intensity_that_now_multiplies_it() {
        let (base, runtime) = open_after_the_merge(
            "merge-spread",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[("intensity", ParameterValue::Number(2.0))],
            )),
            Some(former(
                "gloof-dock-unpin",
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        let merged = app_response_of(&runtime);
        // 30 px at the default: 15 px times an intensity of 2.
        assert_eq!(merged.parameters["spread"], word("15px"));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile whose Dock unpin was seeded before Dock app response existed adopts Dock app response as any
    /// new Effect, on, with the choices of Dock unpin.
    #[test]
    fn a_profile_that_never_had_app_response_adopts_it_with_the_choices_of_dock_unpin() {
        let base = temp_root("merge-adopts");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied().filter(|source| {
            !source
                .manifest
                .contains(&format!("id = \"{BUNDLED_DOCK_APP_RESPONSE_ID}\""))
        }) {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let old = root.join("gloof-dock-unpin");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST_FILE), OLD_DOCK_UNPIN_MANIFEST).unwrap();
        state.bundled_effects.insert("gloof-dock-unpin".to_owned());
        state.effects.push(former(
            "gloof-dock-unpin",
            true,
            AssignmentScope::AllDocks,
            &[("unpin", word("swirl"))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        nothing_is_left_of_dock_unpin(&base, &runtime);
        assert!(app_response_of(&runtime).enabled);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["bounce", "press", "deflate", "swirl", "dislock"]
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The merge happens once: opened again, the library does not move, and the old id is not back.
    #[test]
    fn the_merge_is_done_once_and_a_second_start_changes_nothing() {
        let (base, runtime) = open_after_the_merge(
            "merge-once",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[("launch", word("ripple"))],
            )),
            Some(former(
                "gloof-dock-unpin",
                false,
                AssignmentScope::AllDocks,
                &[("unpin", word("burn"))],
            )),
        );
        let first = app_response_of(&runtime);
        let state = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        drop(runtime);
        let reopened = EffectRuntime::open_or_create(base.join("effects"), surfaces()).unwrap();
        assert_eq!(app_response_of(&reopened), first);
        assert_eq!(
            fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap(),
            state
        );
        nothing_is_left_of_dock_unpin(&base, &reopened);
        // The user turns Unpin back on from the merged Effect: it is a choice like the others.
        let snapshot = reopened.snapshot().unwrap();
        let mut assignments = snapshot.assignments.clone();
        assignments
            .iter_mut()
            .find(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap()
            .parameters
            .insert("unpin".to_owned(), word("zap"));
        reopened
            .save_draft(&EffectDraft {
                expected_revision: snapshot.revision,
                assignments,
                imports: Vec::new(),
                deletions: Vec::new(),
            })
            .unwrap();
        assert_eq!(situations(&reopened, "dock-main").unwrap()[3], "zap");
        drop(reopened);
        fs::remove_dir_all(base).unwrap();
    }

    /// A development profile seeded with the Effect under its first id, `gloof-dock-poof`, whose
    /// `[values]` name tokens that no longer exist: the library opens, the old package is gone, and
    /// its assignment (off, with a colour and a number of puffs) lands in Dock app response, off.
    #[test]
    fn the_first_dock_poof_package_lands_in_app_response_and_keeps_its_settings() {
        let base = temp_root("renamed-dock-poof");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let old = root.join("gloof-dock-poof");
        fs::create_dir_all(&old).unwrap();
        fs::write(
            old.join(MANIFEST_FILE),
            "format = 3\nid = \"gloof-dock-poof\"\nname = \"Dock unpin poof\"\nversion = \"1.0.0\"\n\
             author = \"gloof\"\ntargets = [\"dock\"]\n\n[parameters.puffs]\nkind = \"number\"\n\
             default = 7.0\n\n[values]\n\"effects.dock-poof.puffs\" = \"{effects.dock-poof.puffs}\"\n",
        )
        .unwrap();
        state.bundled_effects.insert("gloof-dock-poof".to_owned());
        state.effects.push(EffectAssignment {
            effect: BUNDLED_DOCK_APP_RESPONSE_ID.to_owned(),
            enabled: false,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        });
        state.effects.push(EffectAssignment {
            effect: "gloof-dock-poof".to_owned(),
            enabled: false,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::from([
                ("puffs".to_owned(), ParameterValue::Number(9.0)),
                (
                    "color".to_owned(),
                    ParameterValue::Text("#112233".to_owned()),
                ),
                ("gone".to_owned(), ParameterValue::Number(1.0)),
            ]),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        });
        write_state(&root.join(STATE_FILE), &state).unwrap();

        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        assert!(!old.exists(), "the old package is removed");
        let snapshot = runtime.snapshot().unwrap();
        assert!(
            snapshot
                .effects
                .iter()
                .all(|effect| effect.manifest.id != "gloof-dock-poof")
        );
        let merged = app_response_of(&runtime);
        assert!(!merged.enabled, "still off");
        assert_eq!(
            merged.parameters,
            BTreeMap::from([
                (
                    "color".to_owned(),
                    ParameterValue::Text("#112233".to_owned())
                ),
                ("particles".to_owned(), ParameterValue::Number(9.0)),
            ])
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// An Dock app response package at 1.2.0 (before it took Dock unpin in) is refreshed to 1.3.0 by the
    /// seeding, and what its assignment holds still applies.
    #[test]
    fn app_response_at_1_2_0_is_refreshed_and_keeps_its_assignment() {
        let base = temp_root("refresh-1-2-0");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                OLD_DOCK_APP_RESPONSE_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        // The merge of Dock unpin already happened in this profile.
        state.effects.push(former(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            true,
            AssignmentScope::AllDocks,
            &[("launch", word("orbit")), ("unpin", word("burn"))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let merged = app_response_of(&runtime);
        assert_eq!(merged.parameters["launch"], word("orbit"));
        assert_eq!(
            merged.parameters["unpin"],
            word("burn"),
            "no merge, no change"
        );
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["orbit", "press", "deflate", "burn", "dislock"]
        );
        let package = fs::read_to_string(root.join("gloof-dock-app-response/effect.toml")).unwrap();
        assert!(package.contains("version = \"1.5.0\""));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn bundled_effect_updates_preserve_assignment_values() {
        let base = temp_root("update-bundled");
        let root = base.join("effects");
        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        drop(runtime);

        let state_path = root.join(STATE_FILE);
        let mut state: EffectLibraryState =
            toml::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        // An assignment a profile kept from before the settings of Effects moved to the Themes (the
        // migration moves it later).
        state.effects.push(EffectAssignment {
            effect: BUNDLED_DOCK_APP_RESPONSE_ID.to_owned(),
            enabled: true,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::from([(
                "follow_duration_ms".to_owned(),
                ParameterValue::Number(610.0),
            )]),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        });
        write_state(&state_path, &state).unwrap();

        let manifest_path = root.join(BUNDLED_DOCK_APP_RESPONSE_ID).join(MANIFEST_FILE);
        let stale = fs::read_to_string(&manifest_path).unwrap().replacen(
            "version = \"1.5.0\"",
            "version = \"0.9.0\"",
            1,
        );
        fs::write(&manifest_path, stale).unwrap();

        let reopened = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = reopened.snapshot().unwrap();
        let effect = snapshot
            .effects
            .iter()
            .find(|effect| effect.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap();
        assert_eq!(effect.manifest.version, "1.5.0");
        let assignment = snapshot
            .assignments
            .iter()
            .find(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap();
        assert_eq!(
            assignment.parameters["follow_duration_ms"],
            ParameterValue::Number(610.0)
        );
        let css = reopened
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap();
        assert!(css.contains("--focus-slide-duration: calc(610 * 1ms);"));
        assert!(css.contains("--focus-open-indicator-hide-at-percent: 86;"));
        fs::remove_dir_all(base).unwrap();
    }

    /// A library that had seeded Dock magnification alone adopts the Effects it never had: Dock
    /// organic motion takes the place of the wave and of the drag (on, the wave as it was), and
    /// Systray drag is new.
    #[test]
    fn existing_magnification_only_library_adopts_dock_organic_motion_and_systray_drag_once() {
        let base = temp_root("adopt-frame-organic");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        // Legacy CSS next to the library no longer seeds the adopted Effects' parameters.
        fs::write(
            base.join("dock.css"),
            ".dock { --drag-lift:1.2; --drag-rise:12; }",
        )
        .unwrap();
        fs::write(base.join("bar.css"), ":root { --drag-ghost-bg:#334455; }").unwrap();
        let mut state = EffectLibraryState::default();
        let old = root.join(DOCK_MAGNIFICATION);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST_FILE), OLD_DOCK_MAGNIFICATION_MANIFEST).unwrap();
        state.bundled_effects.insert(DOCK_MAGNIFICATION.to_owned());
        state.effects.push(former(
            DOCK_MAGNIFICATION,
            true,
            AssignmentScope::AllDocks,
            &[("magnification", ParameterValue::Number(1.8))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();

        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(snapshot.effects.len(), BUNDLED_EFFECTS.len());
        // The merge keeps what the user had; the rest has no assignment.
        assert_eq!(snapshot.assignments.len(), 1);
        for id in [
            BUNDLED_DOCK_ORGANIC_MOTION_ID,
            BUNDLED_SYSTRAY_ORGANIC_DRAG_ID,
        ] {
            assert!(
                snapshot
                    .effects
                    .iter()
                    .any(|effect| effect.manifest.id == id && effect.protected)
            );
        }
        // The wave keeps the scale it had, and the drag never had a choice: it is on.
        let motion = organic_motion_of(&runtime);
        assert_eq!(motion.scope, AssignmentScope::AllDocks);
        assert!(motion.enabled);
        assert_eq!(
            motion.parameters,
            BTreeMap::from([(
                "magnification_scale".to_owned(),
                ParameterValue::Number(1.8)
            )])
        );
        drop(runtime);

        let reopened = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        assert_eq!(reopened.snapshot().unwrap().assignments.len(), 1);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn effects_are_sorted_and_resolve_surface_overrides() {
        let root = temp_root("resolve");
        install_effect(
            &root,
            "zoom",
            "dock.icon.transform",
            "\"dock\"",
            r#"
[parameters.value]
kind = "number"
default = 1.25
min = 1.0
max = 2.0
step = 0.05

[values]
"dock.motion.wave.range" = "{effects.zoom.value}"
"#,
        );
        install_effect(&root, "breath", "dock.icon.attention", "\"dock\"", "");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "zoom"
scope = { kind = "all_docks" }

[effects.parameters]
value = 1.5

[effects.overrides.dock-main.parameters]
value = 1.75

[effects.overrides.dock-top]
enabled = false

[[effects]]
effect = "breath"
scope = { kind = "surfaces", ids = ["dock-main"] }
"#,
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        assert_eq!(applied(&runtime, "dock-main"), ["breath", "zoom"]);
        let css = runtime
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap();
        assert!(css.starts_with(":root {\n"), "{css}");
        assert!(css.contains("--wave-range: 1.75;"), "{css}");
        assert!(css.contains("--wave-scale: 0.5;"), "{css}");
        // `breath` comes first, `zoom` after it.
        assert!(css.find("--wave-scale").unwrap() < css.find("--wave-range").unwrap());
        // `dock-top` has `zoom` switched off by its override and `breath` is not scoped there.
        assert!(applied(&runtime, "dock-top").is_empty());
        assert_eq!(
            runtime.effect_css(&id("dock-top"), Some(theme_driven_off())),
            None
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// `zoom`, a package whose `[values]` read its own parameter, assigned to every Dock.
    fn zoom_library(label: &str) -> (PathBuf, EffectRuntime) {
        let root = temp_root(label);
        install_effect(
            &root,
            "zoom",
            "dock.icon.transform",
            "\"dock\"",
            "author = \"Lina\"\n\n[parameters.value]\nkind = \"number\"\ndefault = 1.25\nmin = 1.0\nmax = 2.0\n\n[values]\n\"dock.motion.wave.range\" = \"{effects.zoom.value}\"\n",
        );
        fs::write(
            root.join(STATE_FILE),
            "format = 1\n\n[[effects]]\neffect = \"zoom\"\nscope = { kind = \"all_docks\" }\n",
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        (root, runtime)
    }

    #[test]
    fn an_exported_package_is_an_archive_the_core_reads_back() {
        let (root, runtime) = zoom_library("export");
        let stored = fs::read_to_string(root.join("zoom").join(MANIFEST_FILE)).unwrap();
        let (filename, bytes) = runtime.export_archive("zoom").unwrap();
        assert_eq!(filename, "zoom.gloof-effect");
        // The archive is `effect.toml` alone, the stored text unchanged.
        assert_eq!(read_archive(&bytes).unwrap().manifest, stored);
        let decoded = decode_archive(&EffectArchiveImport {
            filename,
            archive_base64: BASE64_STANDARD.encode(&bytes),
        })
        .unwrap();
        assert_eq!(decoded.effect.manifest.id, "zoom");
        // Exporting changes nothing in the library.
        assert_eq!(runtime.snapshot().unwrap().effects.len(), 1);

        let unknown = runtime.export_archive("absent").unwrap_err().to_string();
        assert!(unknown.contains("unknown Effect `absent`"), "{unknown}");
        assert!(runtime.export_archive("../zoom").is_err());
        // A package set aside at load time is not exported broken.
        install_effect(&root, "broken", "dock.icon.glow", "\"dock\"", "");
        fs::write(root.join("broken").join(MANIFEST_FILE), "format = 3\n").unwrap();
        runtime.reload().unwrap();
        assert!(runtime.export_archive("broken").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_duplicate_is_a_new_unassigned_package_of_its_own() {
        let (root, runtime) = zoom_library("duplicate");
        let before = runtime.snapshot().unwrap();
        let id = runtime.duplicate("zoom", "  Zoom copy ").unwrap();
        assert_eq!(id, "zoom-copy");

        let after = runtime.snapshot().unwrap();
        assert_ne!(after.revision, before.revision, "the catalog changed");
        assert_eq!(after.assignments, before.assignments, "assigned nowhere");
        let copy = after
            .effects
            .iter()
            .find(|entry| entry.manifest.id == "zoom-copy")
            .expect("the copy is installed");
        assert_eq!(copy.manifest.name, "Zoom copy");
        assert_eq!(copy.manifest.version, "1.0.0");
        assert_eq!(copy.manifest.author, None);
        assert_eq!(
            copy.manifest.provenance,
            Some(EffectProvenance {
                source: "duplicate".to_owned(),
                item: Some("zoom".to_owned()),
            })
        );
        assert!(!copy.protected && copy.deletable);
        // Its own parameter follows the new id: the copy resolves as the source does.
        assert_eq!(
            copy.manifest.values["dock.motion.wave.range"],
            "{effects.zoom-copy.value}"
        );
        assert_eq!(copy.manifest.parameters.len(), 1);
        assert!(root.join("zoom-copy").join(MANIFEST_FILE).is_file());
        // The source is untouched, and a reopened library loads both.
        let reopened = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let ids: Vec<String> = reopened
            .snapshot()
            .unwrap()
            .effects
            .into_iter()
            .map(|entry| entry.manifest.id)
            .collect();
        assert_eq!(ids, ["zoom", "zoom-copy"]);
        assert!(reopened.snapshot().unwrap().invalid_effects.is_empty());

        // Same name again: a free id, never a replaced package.
        assert_eq!(
            runtime.duplicate("zoom", "Zoom copy").unwrap(),
            "zoom-copy-2"
        );
        // A name with no letter first still gives a valid id.
        assert_eq!(
            runtime.duplicate("zoom", "3 waves").unwrap(),
            "effect-3-waves"
        );
        // A long name keeps room for its suffix within the 64 characters of an id.
        let long = format!("9{}", "w".repeat(79));
        assert_eq!(runtime.duplicate("zoom", &long).unwrap().len(), 56);
        assert_eq!(runtime.duplicate("zoom", &long).unwrap().len(), 58);
        // A Windows device name is never a package directory.
        assert_eq!(runtime.duplicate("zoom", "Con").unwrap(), "con-2");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_duplicate_of_an_unknown_package_or_under_an_empty_name_is_refused() {
        let (root, runtime) = zoom_library("duplicate-refused");
        let revision = runtime.snapshot().unwrap().revision;
        let unknown = runtime.duplicate("absent", "Copy").unwrap_err().to_string();
        assert!(unknown.contains("unknown Effect `absent`"), "{unknown}");
        assert!(runtime.duplicate("zoom", "   ").is_err());
        assert!(runtime.duplicate("zoom", &"x".repeat(81)).is_err());
        assert_eq!(runtime.snapshot().unwrap().revision, revision);
        // Nothing is left behind, not even a staging directory.
        let entries: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries.len(), 2, "{entries:?}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_bundled_effect_duplicates_under_its_short_id() {
        let manifest = EffectManifest {
            format: 3,
            id: "gloof-dock-poof".to_owned(),
            name: "Dock poof".to_owned(),
            version: "2.0.0".to_owned(),
            author: Some("gloof".to_owned()),
            description: None,
            provenance: None,
            targets: BTreeSet::from([EffectTarget::Dock]),
            zones: BTreeSet::from(["dock.icon.poof".to_owned()]),
            related_modules: BTreeSet::new(),
            module_hooks: BTreeSet::new(),
            parameters: BTreeMap::new(),
            values: BTreeMap::from([(
                "dock.motion.wave.range".to_owned(),
                "calc({effects.dock-poof.puffs} * 2)".to_owned(),
            )]),
        };
        let copy = duplicate_manifest(&manifest, "dock-poof-copy", "Dock poof copy");
        assert_eq!(
            copy.values["dock.motion.wave.range"],
            "calc({effects.dock-poof-copy.puffs} * 2)"
        );
        assert_eq!(copy.author, None);
        assert_eq!(copy.zones, manifest.zones);
    }

    #[test]
    fn valid_assignment_replacement_is_persisted_and_reloaded() {
        let root = temp_root("persist");
        install_effect(&root, "outline", "dock.icon.attention", "\"dock\"", "");
        fs::write(root.join(STATE_FILE), "format = 1\n").unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        runtime
            .replace_assignments(vec![EffectAssignment {
                effect: "outline".to_owned(),
                enabled: true,
                scope: AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            }])
            .unwrap();
        let stored = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        assert!(stored.contains("[[effects]]"));
        assert!(stored.contains("ids = [\"dock-main\"]"));

        let reopened = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        assert!(is_applied(&reopened, "dock-main", "outline"));
        assert_eq!(
            reopened.effect_css(&id("dock-top"), Some(theme_driven_off())),
            None
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_draft_installs_assigns_and_deletes_as_one_catalog() {
        let root = temp_root("settings-transaction");
        fs::write(root.join(STATE_FILE), "format = 1\n").unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let revision = runtime.snapshot().unwrap().revision;
        let installed = runtime
            .save_draft(&EffectDraft {
                expected_revision: revision,
                assignments: vec![EffectAssignment {
                    effect: "glow".to_owned(),
                    enabled: true,
                    scope: AssignmentScope::Surfaces {
                        ids: BTreeSet::from([id("dock-main")]),
                    },
                    parameters: BTreeMap::new(),
                    overrides: BTreeMap::new(),
                    presentations: BTreeSet::new(),
                }],
                imports: vec![effect_import("glow", "dock.icon.glow")],
                deletions: Vec::new(),
            })
            .unwrap();
        assert_eq!(installed.effects[0].manifest.id, "glow");
        assert!(root.join("glow").join(MANIFEST_FILE).is_file());
        assert!(is_applied(&runtime, "dock-main", "glow"));

        let deleted = runtime
            .save_draft(&EffectDraft {
                expected_revision: installed.revision,
                assignments: Vec::new(),
                imports: Vec::new(),
                deletions: vec!["glow".to_owned()],
            })
            .unwrap();
        assert!(deleted.effects.is_empty());
        assert!(!root.join("glow").exists());
        assert_eq!(
            runtime.effect_css(&id("dock-main"), Some(theme_driven_off())),
            None
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_draft_rejects_stale_revision_and_conflict_without_writes() {
        let root = temp_root("settings-preflight");
        install_effect(&root, "first", "dock.icon.attention", "\"dock\"", "");
        fs::write(root.join(STATE_FILE), "format = 1\n").unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let before = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        let stale = EffectDraft {
            expected_revision: "sha256:stale".to_owned(),
            assignments: Vec::new(),
            imports: Vec::new(),
            deletions: Vec::new(),
        };
        assert!(matches!(
            runtime.save_draft(&stale),
            Err(EffectError::Stale { .. })
        ));

        let conflict = EffectDraft {
            expected_revision: runtime.snapshot().unwrap().revision,
            assignments: vec![
                EffectAssignment {
                    effect: "first".to_owned(),
                    enabled: true,
                    scope: AssignmentScope::AllDocks,
                    parameters: BTreeMap::new(),
                    overrides: BTreeMap::new(),
                    presentations: BTreeSet::new(),
                },
                EffectAssignment {
                    effect: "second".to_owned(),
                    enabled: true,
                    scope: AssignmentScope::AllDocks,
                    parameters: BTreeMap::new(),
                    overrides: BTreeMap::new(),
                    presentations: BTreeSet::new(),
                },
            ],
            imports: vec![effect_import("second", "dock.icon.attention")],
            deletions: Vec::new(),
        };
        assert!(matches!(
            runtime.save_draft(&conflict),
            Err(EffectError::Conflict(_))
        ));
        assert_eq!(fs::read_to_string(root.join(STATE_FILE)).unwrap(), before);
        assert!(!root.join("second").exists());
        fs::remove_dir_all(root).unwrap();
    }

    /// `surfaces()` once the Dock `dock-main` is renamed `dock-renamed`: the surfaces of the
    /// configuration a save is about to write, while the core still runs on `surfaces()`.
    fn renamed_dock_surfaces() -> SurfaceSet {
        surfaces()
            .into_iter()
            .map(|(surface, kind)| {
                if surface == id("dock-main") {
                    (id("dock-renamed"), kind)
                } else {
                    (surface, kind)
                }
            })
            .collect()
    }

    fn glow_on(dock: &str) -> EffectAssignment {
        EffectAssignment {
            effect: "glow".to_owned(),
            enabled: true,
            scope: AssignmentScope::Surfaces {
                ids: BTreeSet::from([id(dock)]),
            },
            parameters: BTreeMap::new(),
            overrides: BTreeMap::from([(
                id(dock),
                SurfaceOverride {
                    enabled: Some(true),
                    parameters: BTreeMap::new(),
                },
            )]),
            presentations: BTreeSet::new(),
        }
    }

    /// A Settings save that renames an instance and migrates the Effects naming it is
    /// validated against the surfaces of the candidate configuration, not the running ones.
    #[test]
    fn settings_draft_is_validated_and_committed_against_the_candidate_surfaces() {
        let root = temp_root("candidate-surfaces");
        install_effect(&root, "glow", "dock.icon.attention", "\"dock\"", "");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "glow"
scope = { kind = "surfaces", ids = ["dock-main"] }
overrides = { dock-main = { enabled = true } }
"#,
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let candidate = renamed_dock_surfaces();
        let migrated = EffectDraft {
            expected_revision: runtime.snapshot().unwrap().revision,
            assignments: vec![glow_on("dock-renamed")],
            imports: Vec::new(),
            deletions: Vec::new(),
        };

        // Against the running surfaces the migrated draft is refused...
        assert!(matches!(
            runtime.save_draft(&migrated),
            Err(EffectError::Invalid(message)) if message.contains("unknown surface `dock-renamed`")
        ));
        // ...against the candidate surfaces it is valid, and so is the commit.
        runtime.validate_draft_in(&migrated, &candidate).unwrap();
        let before = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        let saved = runtime.save_draft_in(&migrated, &candidate).unwrap();
        assert_ne!(fs::read_to_string(root.join(STATE_FILE)).unwrap(), before);
        assert!(saved.diagnostics.is_empty());
        assert!(
            saved
                .surfaces
                .iter()
                .any(|surface| surface.id == id("dock-renamed"))
                && !saved
                    .surfaces
                    .iter()
                    .any(|surface| surface.id == id("dock-main")),
            "the saved snapshot lists the candidate surfaces"
        );
        assert_eq!(saved.assignments, vec![glow_on("dock-renamed")]);

        // The next start runs on the candidate surfaces: the library loads and applies the Effect.
        let restarted = EffectRuntime::open_without_bundled(root.clone(), candidate).unwrap();
        assert!(is_applied(&restarted, "dock-renamed", "glow"));
        // Meanwhile the running core keeps its library: the reference to the not yet running
        // surface is inert until the restart.
        assert!(runtime.reload().is_ok());
        assert!(!is_applied(&runtime, "dock-main", "glow"));
        fs::remove_dir_all(root).unwrap();
    }

    /// Validation against the candidate surfaces is exactly as strict as before for what
    /// a save is about to write.
    #[test]
    fn settings_draft_is_still_refused_when_a_reference_misses_the_candidate_surfaces() {
        let root = temp_root("candidate-strict");
        install_effect(&root, "glow", "dock.icon.attention", "\"dock\"", "");
        fs::write(root.join(STATE_FILE), "format = 1\n").unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let candidate = renamed_dock_surfaces();
        let revision = runtime.snapshot().unwrap().revision;
        let draft = |assignment| EffectDraft {
            expected_revision: revision.clone(),
            assignments: vec![assignment],
            imports: Vec::new(),
            deletions: Vec::new(),
        };

        // `dock-main` runs today, but the candidate configuration drops that name.
        let error = runtime
            .validate_draft_in(&draft(glow_on("dock-main")), &candidate)
            .unwrap_err();
        assert!(
            matches!(&error, EffectError::Invalid(message) if message.contains("unknown surface `dock-main`")),
            "{error}"
        );
        // Same for an override naming a missing surface, and for a surface of the wrong kind.
        let mut stray_override = glow_on("dock-renamed");
        stray_override.overrides.insert(
            id("dock-main"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        assert!(
            runtime
                .validate_draft_in(&draft(stray_override), &candidate)
                .is_err()
        );
        assert!(
            runtime
                .validate_draft_in(&draft(glow_on("bar-main")), &candidate)
                .is_err()
        );
        let before = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        assert!(
            runtime
                .save_draft_in(&draft(glow_on("dock-main")), &candidate)
                .is_err()
        );
        assert_eq!(fs::read_to_string(root.join(STATE_FILE)).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }

    /// A reference to a surface the configuration no longer declares leaves the
    /// assignment inert and reported, instead of making the whole library unavailable.
    #[test]
    fn stale_surface_references_leave_the_library_available_with_diagnostics() {
        let root = temp_root("stale-references");
        install_effect(&root, "alive", "dock.icon.attention", "\"dock\"", "");
        install_effect(&root, "stale", "dock.icon.transform", "\"dock\"", "");
        install_effect(&root, "wrong-kind", "dock.icon.drag", "\"dock\"", "");
        install_effect(&root, "bar-effect", "bar.layout", "\"bar\"", "");
        let state = r#"format = 1

[[effects]]
effect = "alive"
scope = { kind = "surfaces", ids = ["dock-main"] }

[[effects]]
effect = "stale"
scope = { kind = "surfaces", ids = ["gone-dock", "dock-top"] }
overrides = { gone-dock = { enabled = false } }

[[effects]]
effect = "wrong-kind"
scope = { kind = "surfaces", ids = ["bar-main"] }

[[effects]]
effect = "bar-effect"
scope = { kind = "all_bars" }
"#;
        fs::write(root.join(STATE_FILE), state).unwrap();

        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces())
            .expect("stale references must not disable the library");
        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(snapshot.assignments.len(), 4, "nothing is dropped");
        assert_eq!(snapshot.diagnostics.len(), 3, "{:?}", snapshot.diagnostics);
        for (fragment, effect) in [
            ("targets unknown surface `gone-dock`", "stale"),
            ("overrides unknown surface `gone-dock`", "stale"),
            ("cannot target bar-main", "wrong-kind"),
        ] {
            assert!(
                snapshot
                    .diagnostics
                    .iter()
                    .any(|line| line.contains(fragment) && line.contains(effect)),
                "missing `{fragment}` in {:?}",
                snapshot.diagnostics
            );
        }
        // What still resolves keeps applying, the valid part of a partly stale scope included.
        let applies = |surface: &str, effect: &str| is_applied(&runtime, surface, effect);
        assert!(applies("dock-main", "alive"));
        assert!(applies("dock-top", "stale"));
        assert!(applies("bar-main", "bar-effect"));
        assert!(!applies("bar-main", "wrong-kind"));
        // The stored state is left as it was.
        assert_eq!(fs::read_to_string(root.join(STATE_FILE)).unwrap(), state);

        // A duplicated assignment (a hand edit) is still fatal (everything else is tolerated).
        fs::write(
            root.join(STATE_FILE),
            "format = 1\n\n[[effects]]\neffect = \"alive\"\nscope = { kind = \"all_docks\" }\n\n\
             [[effects]]\neffect = \"alive\"\nscope = { kind = \"all_docks\" }\n",
        )
        .unwrap();
        assert!(EffectRuntime::open_without_bundled(root.clone(), surfaces()).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    /// `all_*` scopes apply to whatever surfaces of that kind exist; a configuration with
    /// none of them (every Dock deleted) is not an error.
    #[test]
    fn an_all_scope_without_a_matching_surface_is_valid() {
        let root = temp_root("empty-all-scope");
        install_effect(&root, "glow", "dock.icon.attention", "\"dock\"", "");
        fs::write(
            root.join(STATE_FILE),
            "format = 1\n\n[[effects]]\neffect = \"glow\"\nscope = { kind = \"all_docks\" }\n",
        )
        .unwrap();
        let without_docks = surfaces()
            .into_iter()
            .filter(|(_, kind)| *kind != EffectTarget::Dock)
            .collect::<SurfaceSet>();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), without_docks.clone())
            .expect("an `all_docks` Effect survives a configuration without any Dock");
        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(snapshot.assignments.len(), 1);
        assert!(snapshot.diagnostics.is_empty());
        runtime
            .validate_draft_in(
                &EffectDraft {
                    expected_revision: snapshot.revision,
                    assignments: snapshot.assignments,
                    imports: Vec::new(),
                    deletions: Vec::new(),
                },
                &without_docks,
            )
            .unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    /// A stale reference already stored on disk never blocks an unrelated edit: it stays
    /// inert, is kept as it is and keeps being reported. Only a new reference is refused.
    #[test]
    fn a_stale_reference_already_stored_is_kept_and_only_a_new_one_is_refused() {
        let root = temp_root("stale-kept");
        install_effect(&root, "glow", "dock.icon.attention", "\"dock\"", "");
        install_effect(&root, "other", "dock.icon.transform", "\"dock\"", "");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "glow"
scope = { kind = "surfaces", ids = ["dock-main", "gone-dock"] }
overrides = { gone-dock = { enabled = false } }
"#,
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let running = surfaces().into_iter().collect::<SurfaceSet>();
        let stored = runtime.snapshot().unwrap();
        assert_eq!(stored.diagnostics.len(), 2, "{:?}", stored.diagnostics);
        let draft = |assignments| EffectDraft {
            expected_revision: stored.revision.clone(),
            assignments,
            imports: Vec::new(),
            deletions: Vec::new(),
        };

        // Another Effect changes; the stale references travel unchanged: the Save passes.
        let other = EffectAssignment {
            effect: "other".to_owned(),
            enabled: true,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        };
        let mut assignments = stored.assignments.clone();
        assignments.push(other);
        let saved = runtime
            .save_draft_in(&draft(assignments), &running)
            .expect("a stored stale reference must not block an unrelated edit");
        assert_eq!(saved.diagnostics.len(), 2, "still reported");
        let kept = saved
            .assignments
            .iter()
            .find(|assignment| assignment.effect == "glow")
            .unwrap();
        assert_eq!(kept, &stored.assignments[0], "kept as it was");

        // A reference that is not already stored is refused, even for the same Effect: another
        // surface...
        let mut with_new_surface = saved.assignments.clone();
        if let AssignmentScope::Surfaces { ids } = &mut with_new_surface[0].scope {
            ids.insert(id("another-ghost"));
        }
        let revision = saved.revision.clone();
        let refused = |assignments| {
            runtime.validate_draft_in(
                &EffectDraft {
                    expected_revision: revision.clone(),
                    assignments,
                    imports: Vec::new(),
                    deletions: Vec::new(),
                },
                &running,
            )
        };
        assert!(matches!(
            refused(with_new_surface),
            Err(EffectError::Invalid(message)) if message.contains("another-ghost")
        ));
        // ...or the stale surface in a place where it was not stored (an override on another Effect).
        let mut with_new_place = saved.assignments.clone();
        with_new_place[1].scope = AssignmentScope::Surfaces {
            ids: BTreeSet::from([id("dock-main")]),
        };
        with_new_place[1].overrides.insert(
            id("gone-dock"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        assert!(refused(with_new_place).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn same_zone_conflicts_only_on_the_same_surface_and_failed_write_is_atomic() {
        let root = temp_root("conflict");
        install_effect(&root, "first", "dock.icon.attention", "\"dock\"", "");
        install_effect(&root, "second", "dock.icon.attention", "\"dock\"", "");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "first"
scope = { kind = "surfaces", ids = ["dock-main"] }

[[effects]]
effect = "second"
scope = { kind = "surfaces", ids = ["dock-top"] }
"#,
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let before = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        let conflicting = vec![
            EffectAssignment {
                effect: "first".to_owned(),
                enabled: true,
                scope: AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            },
            EffectAssignment {
                effect: "second".to_owned(),
                enabled: true,
                scope: AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            },
        ];
        let error = runtime.replace_assignments(conflicting).unwrap_err();
        let EffectError::Conflict(conflicts) = error else {
            panic!("expected a structured conflict")
        };
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].surface, id("dock-main"));
        assert_eq!(conflicts[0].zone, "dock.icon.attention");
        assert_eq!(fs::read_to_string(root.join(STATE_FILE)).unwrap(), before);
        assert!(is_applied(&runtime, "dock-main", "first"));
        assert!(!is_applied(&runtime, "dock-main", "second"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_manifests_scopes_and_parameter_values_are_rejected() {
        let root = temp_root("invalid");
        let parameters = r#"
[parameters.value]
kind = "number"
default = 1.0
min = 1.0
max = 2.0
step = 0.25
"#;
        install_effect(&root, "zoom", "dock.icon.transform", "\"dock\"", parameters);
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "zoom"
scope = { kind = "surfaces", ids = ["bar-main"] }

[effects.parameters]
value = 3.0
"#,
        )
        .unwrap();
        // A stored assignment with a refused value and a surface the Effect cannot target no
        // longer closes the library; both are reported and the assignment applies nowhere.
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let issues = runtime.snapshot().unwrap().assignment_issues;
        assert_eq!(
            issues.iter().map(|issue| issue.kind).collect::<Vec<_>>(),
            ["parameter", "surface"],
            "{issues:?}"
        );
        // …but a draft that writes such an assignment anew is refused.
        let root_fresh = temp_root("invalid-fresh");
        install_effect(
            &root_fresh,
            "zoom",
            "dock.icon.transform",
            "\"dock\"",
            parameters,
        );
        fs::write(root_fresh.join(STATE_FILE), "format = 1\n").unwrap();
        let fresh = EffectRuntime::open_without_bundled(root_fresh.clone(), surfaces()).unwrap();
        let revision = fresh.snapshot().unwrap().revision;
        let assignments = runtime.snapshot().unwrap().assignments;
        assert!(
            fresh
                .save_draft(&EffectDraft {
                    expected_revision: revision,
                    assignments,
                    imports: Vec::new(),
                    deletions: Vec::new(),
                })
                .is_err()
        );
        fs::remove_dir_all(root_fresh).unwrap();

        let manifest = root.join("zoom").join(MANIFEST_FILE);
        fs::write(
            &manifest,
            r#"format = 3
id = "zoom"
name = "Zoom"
version = "1.0.0"
targets = ["dock"]
zones = ["dock.icon.transform"]
unknown = true
"#,
        )
        .unwrap();
        fs::write(root.join(STATE_FILE), "format = 1\n").unwrap();
        // An invalid package no longer closes the library; it is set aside with its reason.
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        assert!(snapshot.effects.is_empty());
        assert_eq!(snapshot.invalid_effects.len(), 1);
        assert_eq!(snapshot.invalid_effects[0].id, "zoom");
        assert!(
            snapshot.invalid_effects[0].reason.contains("unknown field"),
            "{:?}",
            snapshot.invalid_effects
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// A values-based package whose `[values]` targets a registry token that no longer exists.
    fn install_stale_values_effect(root: &Path, id: &str) {
        let directory = root.join(id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(MANIFEST_FILE),
            format!(
                r#"format = 3
id = "{id}"
name = "{id}"
version = "1.0.0"
targets = ["dock"]
zones = ["dock.icon.drag"]

[values]
"effects.gone-effect.rise" = "4px"
"#
            ),
        )
        .unwrap();
    }

    #[test]
    fn an_invalid_package_is_set_aside_while_the_other_effects_keep_applying() {
        let root = temp_root("invalid-package");
        install_effect(&root, "alive", "dock.icon.attention", "\"dock\"", "");
        install_stale_values_effect(&root, "stale-values");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "alive"
scope = { kind = "all_docks" }

[[effects]]
effect = "stale-values"
scope = { kind = "all_docks" }
"#,
        )
        .unwrap();

        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces())
            .expect("one invalid package must not close the library");
        assert_eq!(applied(&runtime, "dock-main"), ["alive"]);
        let css = runtime
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap();
        assert!(css.contains("--wave-scale: 0.5;"), "{css}");

        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(
            snapshot
                .effects
                .iter()
                .map(|entry| entry.manifest.id.as_str())
                .collect::<Vec<_>>(),
            ["alive"]
        );
        assert_eq!(
            snapshot.assignments.len(),
            2,
            "the inert assignment is kept"
        );
        assert_eq!(
            snapshot.invalid_effects,
            [InvalidEffectEntry {
                id: "stale-values".to_owned(),
                reason: "Effect `stale-values` values target unknown registry token \
                         `effects.gone-effect.rise`"
                    .to_owned(),
                deletable: true,
            }]
        );
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["invalid_effects"][0]["id"], "stale-values");

        // Saving the stored assignments back (the invalid one unchanged) is accepted…
        let mut draft = EffectDraft {
            expected_revision: snapshot.revision.clone(),
            assignments: snapshot.assignments.clone(),
            imports: Vec::new(),
            deletions: Vec::new(),
        };
        let saved = runtime.save_draft(&draft).unwrap();
        assert_eq!(saved.invalid_effects.len(), 1);

        // …but a new assignment to an invalid package is refused, as is an import over it.
        let mut fresh = EffectRuntime::open_without_bundled(root.clone(), surfaces())
            .unwrap()
            .snapshot()
            .unwrap();
        fresh
            .assignments
            .retain(|assignment| assignment.effect != "stale-values");
        let without = EffectDraft {
            expected_revision: fresh.revision.clone(),
            assignments: fresh.assignments.clone(),
            imports: Vec::new(),
            deletions: Vec::new(),
        };
        let reopened = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let unassigned = reopened.save_draft(&without).unwrap();
        let mut readd = EffectDraft {
            expected_revision: unassigned.revision.clone(),
            assignments: snapshot.assignments.clone(),
            imports: Vec::new(),
            deletions: Vec::new(),
        };
        assert!(matches!(
            reopened.save_draft(&readd),
            Err(EffectError::Invalid(message)) if message.contains("cannot be assigned")
        ));
        readd.assignments = unassigned.assignments.clone();
        readd.imports = vec![effect_import("stale-values", "dock.icon.drag")];
        assert!(matches!(
            reopened.save_draft(&readd),
            Err(EffectError::Invalid(message)) if message.contains("already installed")
        ));

        // Deleting it removes the package; the valid Effect still applies.
        draft.expected_revision = unassigned.revision.clone();
        draft.assignments = unassigned.assignments.clone();
        draft.deletions = vec!["stale-values".to_owned()];
        let cleaned = reopened.save_draft(&draft).unwrap();
        assert!(cleaned.invalid_effects.is_empty());
        assert!(!root.join("stale-values").exists());
        assert_eq!(applied(&reopened, "dock-main"), ["alive"]);
        fs::remove_dir_all(root).unwrap();
    }

    /// A package left on disk by a build that still shipped CSS Effects (format 1 or 2,
    /// `css`, `css_variable`, an `effect.css` file) never closes the library: it is set aside with
    /// the explicit reason, its assignment stays inert, the other Effects keep applying, and it can
    /// be deleted from a draft.
    #[test]
    fn a_legacy_css_package_is_set_aside_while_the_other_effects_keep_applying() {
        let root = temp_root("legacy-css-package");
        install_effect(&root, "alive", "dock.icon.attention", "\"dock\"", "");
        let legacy_packages = [
            (
                "css-format-1",
                "format = 1\nid = \"css-format-1\"\nname = \"Css\"\nversion = \"1.0.0\"\n\
                 css = \"effect.css\"\ntargets = [\"dock\"]\nzones = [\"dock.icon.one\"]\n",
            ),
            (
                "css-format-2",
                "format = 2\nid = \"css-format-2\"\nname = \"Css\"\nversion = \"1.0.0\"\n\
                 css = \"effect.css\"\ntargets = [\"dock\"]\nzones = [\"dock.icon.two\"]\n\
                 \n[parameters.value]\nkind = \"number\"\ncss_variable = \"--gloof-effect-x\"\n\
                 default = 1.0\n",
            ),
            (
                "css-in-format-3",
                "format = 3\nid = \"css-in-format-3\"\nname = \"Css\"\nversion = \"1.0.0\"\n\
                 css = \"effect.css\"\ntargets = [\"dock\"]\nzones = [\"dock.icon.three\"]\n",
            ),
        ];
        for (id, manifest) in legacy_packages {
            let directory = root.join(id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            fs::write(directory.join("effect.css"), ".dock { opacity: .5; }").unwrap();
        }
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "alive"
scope = { kind = "all_docks" }

[[effects]]
effect = "css-format-1"
scope = { kind = "all_docks" }
"#,
        )
        .unwrap();

        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces())
            .expect("a legacy CSS package must not close the library");
        assert_eq!(applied(&runtime, "dock-main"), ["alive"]);
        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(
            snapshot
                .invalid_effects
                .iter()
                .map(|entry| (entry.id.as_str(), entry.reason.as_str(), entry.deletable))
                .collect::<Vec<_>>(),
            [
                ("css-format-1", LEGACY_CSS_EFFECT_MESSAGE, true),
                ("css-format-2", LEGACY_CSS_EFFECT_MESSAGE, true),
                ("css-in-format-3", LEGACY_CSS_EFFECT_MESSAGE, true),
            ]
        );
        assert_eq!(
            snapshot.assignments.len(),
            2,
            "the inert assignment is kept"
        );

        let cleaned = runtime
            .save_draft(&EffectDraft {
                expected_revision: snapshot.revision,
                assignments: vec![snapshot.assignments[0].clone()],
                imports: Vec::new(),
                deletions: vec![
                    "css-format-1".to_owned(),
                    "css-format-2".to_owned(),
                    "css-in-format-3".to_owned(),
                ],
            })
            .unwrap();
        assert!(cleaned.invalid_effects.is_empty());
        assert!(!root.join("css-format-1").exists());
        assert_eq!(applied(&runtime, "dock-main"), ["alive"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_bundled_or_misnamed_invalid_package_is_listed_but_not_deletable() {
        let root = temp_root("invalid-protected");
        install_stale_values_effect(&root, "bundled-stale");
        install_stale_values_effect(&root, "Not An Id");
        fs::write(
            root.join(STATE_FILE),
            "format = 1\nbundled_effects = [\"bundled-stale\"]\n",
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(snapshot.invalid_effects.len(), 2);
        assert!(
            snapshot
                .invalid_effects
                .iter()
                .all(|entry| !entry.deletable)
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// A draft that writes `assignments` over the library as it is now.
    fn draft_of(runtime: &EffectRuntime, assignments: Vec<EffectAssignment>) -> EffectDraft {
        EffectDraft {
            expected_revision: runtime.snapshot().unwrap().revision,
            assignments,
            imports: Vec::new(),
            deletions: Vec::new(),
        }
    }

    fn issue_kinds(runtime: &EffectRuntime) -> Vec<(String, &'static str)> {
        runtime
            .snapshot()
            .unwrap()
            .assignment_issues
            .into_iter()
            .map(|issue| (issue.effect, issue.kind))
            .collect()
    }

    const ZOOM_PARAMETERS: &str = r#"
[parameters.value]
kind = "number"
default = 1.0
min = 1.0
max = 2.0
step = 0.25

[values]
"dock.motion.wave.range" = "{effects.zoom.value}"
"#;

    #[test]
    fn a_stored_refused_value_falls_back_to_its_default_and_only_a_new_one_is_refused() {
        let root = temp_root("refused-value");
        install_effect(
            &root,
            "zoom",
            "dock.icon.transform",
            "\"dock\"",
            ZOOM_PARAMETERS,
        );
        install_effect(&root, "alive", "dock.icon.attention", "\"dock\"", "");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "alive"
scope = { kind = "all_docks" }

[[effects]]
effect = "zoom"
scope = { kind = "all_docks" }
parameters = { value = 3.0, gone = 1.0 }
overrides = { dock-top = { parameters = { value = 1.5 } } }
"#,
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces())
            .expect("a refused stored value must not close the library");
        let main = runtime
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap();
        assert!(main.contains("--wave-range: 1;"), "{main}");
        assert_eq!(applied(&runtime, "dock-main"), ["alive", "zoom"]);
        let top = runtime
            .effect_css(&id("dock-top"), Some(theme_driven_off()))
            .unwrap();
        assert!(top.contains("--wave-range: 1.5;"), "{top}");
        let snapshot = runtime.snapshot().unwrap();
        let parameters = snapshot
            .assignment_issues
            .iter()
            .map(|issue| {
                (
                    issue.kind,
                    issue.parameter.as_deref(),
                    issue.surface.clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            parameters,
            [
                ("parameter", Some("gone"), None),
                ("parameter", Some("value"), None)
            ]
        );
        assert_eq!(snapshot.diagnostics.len(), 2);

        // An unrelated edit keeps the stored value as it is.
        let mut assignments = snapshot.assignments.clone();
        assignments[0].enabled = false;
        runtime
            .save_draft(&draft_of(&runtime, assignments.clone()))
            .expect("a stored refused value never blocks an unrelated edit");
        assert_eq!(
            runtime.snapshot().unwrap().assignments[1].parameters["value"],
            ParameterValue::Number(3.0)
        );
        // Writing another refused value, here or in an override, is refused.
        assignments[1]
            .parameters
            .insert("value".to_owned(), ParameterValue::Number(4.0));
        assert!(matches!(
            runtime.save_draft(&draft_of(&runtime, assignments.clone())),
            Err(EffectError::Invalid(message)) if message.contains("value")
        ));
        assignments[1]
            .parameters
            .insert("value".to_owned(), ParameterValue::Number(3.0));
        assignments[1]
            .overrides
            .get_mut(&id("dock-top"))
            .unwrap()
            .parameters
            .insert("value".to_owned(), ParameterValue::Number(9.0));
        assert!(
            runtime
                .save_draft(&draft_of(&runtime, assignments.clone()))
                .is_err()
        );
        // Fixing it clears the problem.
        assignments[1].parameters.clear();
        assignments[1].overrides.clear();
        runtime
            .save_draft(&draft_of(&runtime, assignments))
            .unwrap();
        assert!(issue_kinds(&runtime).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_stored_scope_the_effect_cannot_use_or_a_missing_package_applies_nowhere() {
        let root = temp_root("unusable-scope");
        install_effect(&root, "bar-only", "bar.layout", "\"bar\"", "");
        install_effect(&root, "empty", "dock.icon.drag", "\"dock\"", "");
        install_effect(&root, "alive", "dock.icon.attention", "\"dock\"", "");
        install_effect(&root, "other-bar", "bar.frame", "\"bar\"", "");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "alive"
scope = { kind = "all_docks" }

[[effects]]
effect = "bar-only"
scope = { kind = "all_docks" }
overrides = { dock-main = { enabled = false } }

[[effects]]
effect = "empty"
scope = { kind = "surfaces", ids = [] }

[[effects]]
effect = "gone"
scope = { kind = "all_docks" }

[[effects]]
effect = "alive-elsewhere"
scope = { kind = "all_bars" }
"#,
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces())
            .expect("an unusable stored scope must not close the library");
        assert_eq!(
            issue_kinds(&runtime),
            [
                ("bar-only".to_owned(), "scope"),
                ("empty".to_owned(), "scope"),
                ("gone".to_owned(), "missing"),
                ("alive-elsewhere".to_owned(), "missing"),
            ]
        );
        assert_eq!(applied(&runtime, "dock-main"), ["alive"]);
        assert!(
            runtime
                .effect_css(&id("bar-main"), Some(theme_driven_off()))
                .is_none()
        );

        // Saving the stored assignments back is accepted; a new unusable scope is refused.
        let mut assignments = runtime.snapshot().unwrap().assignments;
        runtime
            .save_draft(&draft_of(&runtime, assignments.clone()))
            .unwrap();
        assignments.push(EffectAssignment {
            effect: "other-bar".to_owned(),
            enabled: true,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        });
        assert!(matches!(
            runtime.save_draft(&draft_of(&runtime, assignments.clone())),
            Err(EffectError::Invalid(message)) if message.contains("cannot target all Docks")
        ));
        assignments.pop();
        assignments.push(EffectAssignment {
            effect: "never-installed".to_owned(),
            enabled: true,
            scope: AssignmentScope::AllBars,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        });
        assert!(matches!(
            runtime.save_draft(&draft_of(&runtime, assignments)),
            Err(EffectError::Invalid(message)) if message.contains("not installed")
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_stored_zone_conflict_leaves_the_second_effect_out_on_that_surface() {
        let root = temp_root("stored-conflict");
        install_effect(&root, "first", "dock.icon.attention", "\"dock\"", "");
        install_effect(&root, "second", "dock.icon.attention", "\"dock\"", "");
        install_effect(&root, "third", "dock.icon.attention", "\"dock\"", "");
        install_effect(&root, "alone", "dock.icon.drag", "\"dock\"", "");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1

[[effects]]
effect = "first"
scope = { kind = "surfaces", ids = ["dock-main"] }

[[effects]]
effect = "second"
scope = { kind = "all_docks" }

[[effects]]
effect = "alone"
scope = { kind = "all_docks" }
"#,
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces())
            .expect("a stored zone conflict must not close the library");
        assert_eq!(applied(&runtime, "dock-main"), ["alone", "first"]);
        // Where nothing disputes its zone, the second Effect applies.
        assert!(is_applied(&runtime, "dock-top", "second"));
        let issues = runtime.snapshot().unwrap().assignment_issues;
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].effect, "second");
        assert_eq!(issues[0].kind, "conflict");
        assert_eq!(issues[0].surface, Some(id("dock-main")));

        // The stored conflict never blocks an unrelated edit; a new one is still refused.
        let mut assignments = runtime.snapshot().unwrap().assignments;
        assignments[2].enabled = false;
        runtime
            .save_draft(&draft_of(&runtime, assignments.clone()))
            .unwrap();
        assignments.push(EffectAssignment {
            effect: "third".to_owned(),
            enabled: true,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        });
        assert!(matches!(
            runtime.save_draft(&draft_of(&runtime, assignments)),
            Err(EffectError::Conflict(conflicts)) if conflicts.iter().all(|c| c.second_effect == "third")
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parameter_schema_rejects_non_finite_bounds_and_inverted_ranges() {
        let specification = ParameterSpec {
            kind: ParameterKind::Number,
            default: ParameterValue::Number(1.0),
            min: Some(0.0),
            max: Some(2.0),
            step: Some(0.5),
            values: Vec::new(),
            labels: BTreeMap::new(),
        };
        let mut manifest = EffectManifest {
            format: MIN_MANIFEST_FORMAT_VERSION,
            id: "test".to_owned(),
            name: "Test".to_owned(),
            version: "1.0.0".to_owned(),
            author: None,
            description: None,
            provenance: None,
            targets: BTreeSet::from([EffectTarget::Dock]),
            zones: BTreeSet::from(["dock.icon.transform".to_owned()]),
            related_modules: BTreeSet::new(),
            module_hooks: BTreeSet::new(),
            parameters: BTreeMap::from([("first".to_owned(), specification)]),
            values: BTreeMap::new(),
        };
        validate_manifest(&manifest).unwrap();

        manifest.parameters.get_mut("first").unwrap().min = Some(f64::NAN);
        assert!(validate_manifest(&manifest).is_err());

        manifest.parameters.get_mut("first").unwrap().min = Some(3.0);
        assert!(validate_manifest(&manifest).is_err());

        manifest.parameters.get_mut("first").unwrap().min = Some(0.0);
        manifest.format = MIN_MANIFEST_FORMAT_VERSION - 1;
        assert!(matches!(
            validate_manifest(&manifest),
            Err(EffectError::Invalid(message)) if message == LEGACY_CSS_EFFECT_MESSAGE
        ));
        manifest.format = MAX_MANIFEST_FORMAT_VERSION + 1;
        assert!(matches!(
            validate_manifest(&manifest),
            Err(EffectError::Invalid(message)) if message.contains("unsupported format")
        ));
    }

    /// `kind = "choice"`: a closed list of keywords, optional labels, a default among them; an
    /// assigned value outside the list is refused like any other invalid value, and the chosen
    /// keyword reaches the CSS untouched.
    #[test]
    fn choice_parameters_take_only_their_declared_keywords() {
        let manifest_with = |parameter: &str| {
            format!(
                r#"format = 3
id = "choosy"
name = "Choosy"
version = "1.0.0"
targets = ["dock"]
zones = ["dock.icon.unpin"]

[parameters.style]
kind = "choice"
{parameter}
"#
            )
        };
        let decode = |parameter: &str| {
            decode_import(&EffectImport {
                manifest: manifest_with(parameter),
            })
        };
        let valid = decode(
            r#"default = "poof"
values = ["fade", "poof", "burn-2"]
labels = { poof = "Poof" }"#,
        )
        .unwrap();
        let spec = &valid.manifest.parameters["style"];
        assert_eq!(spec.kind, ParameterKind::Choice);
        assert_eq!(spec.values, ["fade", "poof", "burn-2"]);
        assert_eq!(spec.labels["poof"], "Poof");
        assert_eq!(css_value(&spec.default), "poof");
        assert!(
            validate_parameter(
                &valid.manifest,
                "style",
                &ParameterValue::Text("fade".into())
            )
            .is_ok()
        );
        for refused in [
            ParameterValue::Text("zap".into()),
            ParameterValue::Text("Fade".into()),
            ParameterValue::Number(1.0),
            ParameterValue::Boolean(true),
            ParameterValue::Theme(ThemeTokenReference {
                theme: "--primary-200".into(),
            }),
        ] {
            assert!(
                validate_parameter(&valid.manifest, "style", &refused).is_err(),
                "{refused:?}"
            );
        }

        for invalid in [
            // No list, empty list, default outside the list.
            r#"default = "poof""#,
            r#"default = "poof"
values = []"#,
            r#"default = "zap"
values = ["fade", "poof"]"#,
            // Keywords: lowercase, digits and dashes, a leading letter, no duplicate.
            r#"default = "poof"
values = ["poof", "Fade"]"#,
            r#"default = "poof"
values = ["poof", "2fast"]"#,
            r#"default = "poof"
values = ["poof", "a b"]"#,
            r#"default = "poof"
values = ["poof", "poof"]"#,
            // A label for a missing value, an empty label.
            r#"default = "poof"
values = ["poof"]
labels = { zap = "Zap" }"#,
            r#"default = "poof"
values = ["poof"]
labels = { poof = " " }"#,
            // No numeric bounds on a choice.
            r#"default = "poof"
values = ["poof"]
min = 0.0"#,
        ] {
            assert!(decode(invalid).is_err(), "{invalid}");
        }

        // The other `kind`s declare neither `values` nor `labels`.
        let number = manifest_with(
            r#"default = "poof"
values = ["poof"]"#,
        )
        .replace(r#"kind = "choice""#, r#"kind = "number""#)
        .replace(r#"default = "poof""#, "default = 1.0");
        assert!(decode_import(&EffectImport { manifest: number }).is_err());
    }

    /// The bundled `Dock app response` declares five choices, one per situation; every `[values]` target
    /// resolves, in the Dock slice, to the typed animation values the GPUI host reads, `none`
    /// included, and a value out of the list is refused.
    #[test]
    fn app_response_choices_resolve_to_typed_animations() {
        let installed = decode_import(&bundled_import(
            *BUNDLED_EFFECTS
                .iter()
                .find(|source| source.manifest.contains("id = \"gloof-dock-app-response\""))
                .unwrap(),
        ))
        .unwrap();
        let parameters = &installed.manifest.parameters;
        for (name, default, values) in [
            (
                "launch",
                "bounce",
                &["bounce", "pulse", "rise", "ripple", "orbit", "none"][..],
            ),
            (
                "focus",
                "press",
                &["press", "pulse", "light-up", "lift", "ripple", "none"][..],
            ),
            (
                "close",
                "deflate",
                &[
                    "deflate",
                    "fade",
                    "shrink-to-dot",
                    "sink",
                    "dissolve",
                    "none",
                ][..],
            ),
            (
                "unpin",
                "poof",
                &[
                    "fade", "poof", "burn", "zap", "pop", "swirl", "shatter", "none",
                ][..],
            ),
            (
                "ungroup",
                "dislock",
                &["dislock", "burst", "fade", "zap", "none"][..],
            ),
        ] {
            let spec = &parameters[name];
            assert_eq!(spec.kind, ParameterKind::Choice, "{name}");
            assert_eq!(spec.values, values, "{name}");
            assert_eq!(spec.default, ParameterValue::Text(default.into()), "{name}");
            // Every value has a label.
            assert!(
                values.iter().all(|value| spec.labels.contains_key(*value)),
                "{name}"
            );
        }
        // Orbit is not a focus, and Ripple in is not a close.
        assert!(!parameters["focus"].values.contains(&"orbit".to_owned()));
        assert!(
            !parameters["close"]
                .values
                .iter()
                .any(|value| value.contains("ripple"))
        );
        // Duration, intensity and colour are common; particles and spread are Unpin and Ungroup's.
        for name in [
            "intensity",
            "duration",
            "color",
            "timeout",
            "particles",
            "spread",
        ] {
            assert!(parameters.contains_key(name), "{name}");
        }
        assert!(!parameters.contains_key("height"));

        let root = temp_root("app-response-choices");
        let runtime = EffectRuntime::open_or_create(root.join("effects"), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        let draft = EffectDraft {
            expected_revision: snapshot.revision,
            assignments: vec![EffectAssignment {
                effect: BUNDLED_DOCK_APP_RESPONSE_ID.to_owned(),
                enabled: true,
                scope: AssignmentScope::AllDocks,
                parameters: BTreeMap::from([
                    ("unpin".to_owned(), word("shatter")),
                    ("ungroup".to_owned(), word("none")),
                    ("focus".to_owned(), word("light-up")),
                    ("close".to_owned(), word("shrink-to-dot")),
                ]),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            }],
            imports: Vec::new(),
            deletions: Vec::new(),
        };
        runtime.save_draft(&draft).unwrap();
        let sources = crate::style::Sources {
            theme: Some(theme_driven_off()),
            effects: Some(&runtime),
        };
        let style =
            crate::style::surface_style(crate::style::Slice::Dock, &sources, &id("dock-main"));
        assert_eq!(
            style.get("effects.dock-app-response.unpin"),
            Some(loof_style::Value::UnpinAnimation(
                loof_style::UnpinAnimation::Shatter
            ))
        );
        assert_eq!(
            style.get("effects.dock-app-response.ungroup"),
            Some(loof_style::Value::UngroupAnimation(
                loof_style::UngroupAnimation::None
            ))
        );
        assert_eq!(
            style.get("effects.dock-app-response.focus"),
            Some(loof_style::Value::FocusAnimation(
                loof_style::FocusAnimation::LightUp
            ))
        );
        assert_eq!(
            style.get("effects.dock-app-response.close"),
            Some(loof_style::Value::CloseAnimation(
                loof_style::CloseAnimation::ShrinkToDot
            ))
        );

        // Outside the list: the draft is refused, nothing is written.
        let snapshot = runtime.snapshot().unwrap();
        let mut refused = draft.clone();
        refused.expected_revision = snapshot.revision;
        refused.assignments[0]
            .parameters
            .insert("unpin".to_owned(), word("explode"));
        assert!(runtime.save_draft(&refused).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn semantic_parameters_accept_only_matching_theme_tokens() {
        let manifest: EffectManifest = toml::from_str(
            r#"format = 3
id = "material"
name = "Material"
version = "1.0.0"
targets = ["notification_panel"]
zones = ["notification.material"]

[parameters.radius]
kind = "radius"
default = { theme = "--radius-lg" }
min = 0.0
max = 48.0
step = 1.0
"#,
        )
        .unwrap();
        validate_manifest(&manifest).unwrap();
        assert_eq!(
            css_value(&manifest.parameters["radius"].default),
            "var(--radius-lg, 20px)"
        );

        let wrong = ParameterValue::Theme(ThemeTokenReference {
            theme: "--blur".to_owned(),
        });
        assert!(matches!(
            validate_parameter(&manifest, "radius", &wrong),
            Err(EffectError::Invalid(message)) if message.contains("cannot use Theme token")
        ));

        let custom = ParameterValue::Text("17px".to_owned());
        validate_parameter(&manifest, "radius", &custom).unwrap();

        let mut bounded = manifest.clone();
        bounded.parameters.get_mut("radius").unwrap().max = Some(10.0);
        assert!(matches!(
            validate_parameter(&bounded, "radius", &manifest.parameters["radius"].default),
            Err(EffectError::Invalid(message)) if message.contains("outside its bounds")
        ));
    }

    #[test]
    fn module_hooks_require_their_owned_zone() {
        let base = r#"format = 3
id = "module-drag"
name = "Module drag"
version = "1.0.0"
targets = ["bar"]
zones = ["module.systray.drag"]
module_hooks = ["systray.drag"]
"#;
        let owned: EffectManifest = toml::from_str(base).unwrap();
        validate_manifest(&owned).unwrap();

        let wrong_zone = base.replace("module.systray.drag", "module.systray.other");
        let wrong_zone: EffectManifest = toml::from_str(&wrong_zone).unwrap();
        assert!(matches!(
            validate_manifest(&wrong_zone),
            Err(EffectError::Invalid(message)) if message.contains("must own zone")
        ));
    }

    #[test]
    fn reload_retains_the_last_valid_catalog() {
        let root = temp_root("reload");
        install_effect(&root, "breath", "dock.icon.attention", "\"dock\"", "");
        fs::write(
            root.join(STATE_FILE),
            r#"format = 1
[[effects]]
effect = "breath"
scope = { kind = "all_docks" }
"#,
        )
        .unwrap();
        let runtime = EffectRuntime::open_without_bundled(root.clone(), surfaces()).unwrap();
        let before = runtime
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap();
        fs::write(root.join(STATE_FILE), "format = 99\n").unwrap();
        assert!(runtime.reload().is_err());
        assert_eq!(
            runtime.effect_css(&id("dock-main"), Some(theme_driven_off())),
            Some(before)
        );
        fs::remove_dir_all(root).unwrap();
    }

    // -----------------------------------------------------------------------------------------
    // Dock attention glow merged into Dock app response
    // -----------------------------------------------------------------------------------------

    /// The package of the Effect `gloof-dock-attention` as it shipped (1.0.0) before Dock app response took
    /// its Attention situation over.
    const OLD_DOCK_ATTENTION_MANIFEST: &str = r####"format = 3
id = "gloof-dock-attention"
name = "Dock attention glow"
version = "1.0.0"
author = "gloof"
description = "Pulses around a Dock icon when its application requests attention."
targets = ["dock"]
zones = ["dock.icon.attention"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.color]
kind = "color"
default = "var(--primary-200, #dab9df)"

[parameters.duration]
kind = "number"
default = 1.1
min = 0.2
max = 5.0
step = 0.1

[parameters.glow]
kind = "length"
default = "13px"
min = 2.0
max = 32.0
step = 1.0

# This Effect has no generic neutral-base token of its own (unlike
# magnification/focus-follow/organic-drag's `dock.motion.*` hooks) — the GPUI host reads its own
# `effects.dock-attention.*` registry ids directly (`crates/loof-gpui-host/src/dock_theme.rs::attention`),
# `None` when the Effect is inactive. Each `[values]` entry therefore targets that very same id: the
# Effect's own parameter *is* the rendered token, with no intermediate `--gloof-effect-*` variable
# and no `effect.css` any more. The old `.item.attention .ic`/`@keyframes` rules never contributed a
# declaration in the first place (`css::extract` only reads root-scope custom properties) —
# dropped here, not translated.
[values]
"effects.dock-attention.color" = "{effects.dock-attention.color}"
"effects.dock-attention.duration" = "{effects.dock-attention.duration}"
"effects.dock-attention.glow" = "{effects.dock-attention.glow}"
"####;

    /// The package of Dock app response as it shipped (1.3.0) before it took Attention over.
    const OLD_DOCK_APP_RESPONSE_130_MANIFEST: &str = r####"format = 3
id = "gloof-dock-app-response"
name = "App response"
version = "1.3.0"
author = "gloof"
description = "Answers what happens to an application on the Dock: the icon bounces, pulses, rises, ripples or orbits on a launch, answers a focus taken with a press, a pulse, a light, a lift or a ripple, answers a closed window with a deflate, a fade, a dot, a sink or a dissolve, and vanishes in smoke, flames or sparks when it is unpinned or ungrouped."
targets = ["dock"]
zones = ["dock.icon.launch", "dock.icon.focus", "dock.icon.close", "dock.icon.unpin"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.launch]
kind = "choice"
default = "bounce"
values = ["bounce", "pulse", "rise", "ripple", "orbit", "none"]
labels = { bounce = "Bounce", pulse = "Pulse", rise = "Rise & settle", ripple = "Ripple", orbit = "Orbit", none = "None" }

[parameters.focus]
kind = "choice"
default = "press"
values = ["press", "pulse", "light-up", "lift", "ripple", "none"]
labels = { press = "Press", pulse = "Pulse", light-up = "Light up", lift = "Lift", ripple = "Ripple", none = "None" }

[parameters.close]
kind = "choice"
default = "deflate"
values = ["deflate", "fade", "shrink-to-dot", "sink", "dissolve", "none"]
labels = { deflate = "Deflate", fade = "Fade", shrink-to-dot = "Shrink to dot", sink = "Sink", dissolve = "Dissolve", none = "None" }

[parameters.unpin]
kind = "choice"
default = "poof"
values = ["fade", "poof", "burn", "zap", "pop", "swirl", "shatter", "none"]
labels = { fade = "Fade", poof = "Poof", burn = "Burn", zap = "Zap", pop = "Pop", swirl = "Swirl", shatter = "Shatter", none = "None" }

[parameters.ungroup]
kind = "choice"
default = "dislock"
values = ["dislock", "burst", "fade", "zap", "none"]
labels = { dislock = "Dislock", burst = "Burst", fade = "Fade", zap = "Zap", none = "None" }

[parameters.intensity]
kind = "number"
default = 1.0
min = 0.5
max = 2.0
step = 0.05

[parameters.color]
kind = "color"
default = "var(--primary-300, #c887d3)"

[parameters.duration]
kind = "number"
default = 600.0
min = 300.0
max = 1500.0
step = 10.0

[parameters.timeout]
kind = "number"
default = 10.0
min = 2.0
max = 30.0
step = 1.0

[parameters.particles]
kind = "number"
default = 7.0
min = 3.0
max = 14.0
step = 1.0

[parameters.spread]
kind = "length"
default = "30px"
min = 8.0
max = 96.0
step = 1.0

# Like `gloof-dock-attention`: no generic neutral-base token, the GPUI host reads this Effect's own
# `effects.dock-app-response.*` registry ids directly (`crates/loof-gpui-host/src/dock_theme.rs`),
# `None` while the Effect is inactive (an icon then stays still, and only fades when it leaves the
# Dock). Each `[values]` entry therefore targets that very same id: the Effect's own parameter *is*
# the rendered token.
#
# Five situations, each with its own choice of animation, any of them `none`: Launch, Focus, Close,
# Unpin and Ungroup. Unpin and Ungroup were the Effect `gloof-dock-unpin` until it was merged
# in; `crates/loof-core/src/effects.rs` carries its assignment over, and the former `gloof-dock-launch`
# one (launch only) before it.
#
# Three parameters are common to every situation: `intensity` (a multiplier of every travel and size:
# the hop of a Bounce, the swell of a Pulse, the rise of a Rise or a Lift, the spread of a Ripple, the
# arc of an Orbit, the sinking of a Press or a Sink, the shrinking of a Deflate, the veil of a Light up,
# and how far the particles of an Unpin or an Ungroup travel), `duration` (the length of one launch hop
# or pulse, from which every other duration follows as a fraction: a Press a quarter of it, a Deflate
# three fifths, an Unpin or an Ungroup 520/600) and `color` (the halo of a Pulse, the ring of a Ripple,
# the arc of an Orbit, the smoke, sparks and shards of an Unpin or an Ungroup). `particles` and `spread`
# belong to Unpin and Ungroup alone. The pure curves of every situation live in
# `crates/loof-style/src/motion.rs`. Whatever the launch, the icon settles to rest in 120 ms when the
# window appears or the timeout runs out.
[values]
"effects.dock-app-response.launch" = "{effects.dock-app-response.launch}"
"effects.dock-app-response.focus" = "{effects.dock-app-response.focus}"
"effects.dock-app-response.close" = "{effects.dock-app-response.close}"
"effects.dock-app-response.unpin" = "{effects.dock-app-response.unpin}"
"effects.dock-app-response.ungroup" = "{effects.dock-app-response.ungroup}"
"effects.dock-app-response.intensity" = "{effects.dock-app-response.intensity}"
"effects.dock-app-response.color" = "{effects.dock-app-response.color}"
"effects.dock-app-response.duration" = "{effects.dock-app-response.duration}"
"effects.dock-app-response.timeout" = "{effects.dock-app-response.timeout}"
"effects.dock-app-response.particles" = "{effects.dock-app-response.particles}"
"effects.dock-app-response.spread" = "{effects.dock-app-response.spread}"
"####;

    /// A library as the previous version left it: every current bundled Effect installed, but App
    /// response as its 1.3.0 package and the Effect `gloof-dock-attention` with its own, both assigned
    /// as given (Dock unpin's merge had happened already). Opened, it migrates.
    fn open_before_the_attention_merge(
        name: &str,
        response: Option<EffectAssignment>,
        attention: Option<EffectAssignment>,
    ) -> (PathBuf, EffectRuntime) {
        let base = temp_root(name);
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                OLD_DOCK_APP_RESPONSE_130_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let old = root.join("gloof-dock-attention");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST_FILE), OLD_DOCK_ATTENTION_MANIFEST).unwrap();
        state
            .bundled_effects
            .insert("gloof-dock-attention".to_owned());
        state.effects.extend(response);
        state.effects.extend(attention);
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        (base, runtime)
    }

    /// The attention the Dock `surface` shows, as the animation, the colour of its call, the period
    /// in milliseconds and the radius of its glow; `None` while the Effect does not apply there.
    fn attention_of(runtime: &EffectRuntime, surface: &str) -> Option<(String, String, f32, f32)> {
        use loof_style::Value;
        let sources = crate::style::Sources {
            theme: Some(theme_driven_off()),
            effects: Some(runtime),
        };
        let style = crate::style::surface_style(crate::style::Slice::Dock, &sources, &id(surface));
        let get = |parameter: &str| style.get(&format!("effects.dock-app-response.{parameter}"));
        let Value::AttentionAnimation(animation) = get("attention")? else {
            panic!("not an attention animation");
        };
        let Value::Color(color) = get("attention-color")? else {
            panic!("not a colour");
        };
        let (Value::Number(period), Value::Length(glow)) =
            (get("attention-period")?, get("attention-glow")?)
        else {
            panic!("not a period and a radius");
        };
        let bytes = |channel: f32| (channel * 255.).round() as u8;
        Some((
            serde_json::to_value(animation)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned(),
            format!(
                "#{:02x}{:02x}{:02x}",
                bytes(color.r),
                bytes(color.g),
                bytes(color.b)
            ),
            period,
            glow,
        ))
    }

    /// Neither the package, the id nor an assignment of Dock attention glow remains.
    fn nothing_is_left_of_dock_attention(base: &Path, runtime: &EffectRuntime) {
        let snapshot = runtime.snapshot().unwrap();
        assert!(!base.join("effects/gloof-dock-attention").exists());
        assert!(
            snapshot
                .effects
                .iter()
                .all(|effect| effect.manifest.id != "gloof-dock-attention")
        );
        assert!(
            snapshot
                .assignments
                .iter()
                .all(|assignment| assignment.effect != "gloof-dock-attention")
        );
        assert!(
            snapshot.assignment_issues.is_empty(),
            "{:?}",
            snapshot.assignment_issues
        );
        let state = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        assert!(!state.contains("gloof-dock-attention"), "{state}");
        let css = runtime
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap_or_default();
        assert!(!css.contains("dock-attention"), "{css}");
    }

    const GLOW: (&str, &str, f32, f32) = ("glow", "#dab9df", 1_100., 13.);

    /// Both on every Dock at their defaults, the case of nearly every profile: the merged Effect is on
    /// with the defaults (no parameter stored), and the glow is the one that was.
    #[test]
    fn dock_attention_and_app_response_both_on_merge_into_the_defaults() {
        let (base, runtime) = open_before_the_attention_merge(
            "attention-defaults",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
            Some(former(
                "gloof-dock-attention",
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        nothing_is_left_of_dock_attention(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled && merged.scope == AssignmentScope::AllDocks);
        assert!(
            merged.parameters.is_empty() && merged.overrides.is_empty(),
            "{merged:?}"
        );
        for dock in ["dock-main", "dock-top"] {
            assert_eq!(
                situations(&runtime, dock).unwrap(),
                ["bounce", "press", "deflate", "poof", "dislock"],
                "{dock}"
            );
            let (animation, color, period, glow) = attention_of(&runtime, dock).unwrap();
            assert_eq!((animation.as_str(), color.as_str(), period, glow), GLOW);
        }
        assert_eq!(attention_of(&runtime, "bar-main"), None);
        // The new package is installed with the Attention situation, and the zone is Dock app response's.
        let installed = runtime
            .snapshot()
            .unwrap()
            .effects
            .into_iter()
            .find(|effect| effect.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap();
        assert!(installed.manifest.zones.contains("dock.icon.attention"));
        for parameter in [
            "attention",
            "attention-color",
            "attention-period",
            "attention-glow",
        ] {
            assert!(
                installed.manifest.parameters.contains_key(parameter),
                "{parameter}"
            );
        }
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// What Dock attention glow had customised is what the glow of the merged Effect has: the same
    /// colour, the same radius, the same pulse (seconds become milliseconds, to the 50 of its step).
    #[test]
    fn the_customised_glow_carries_over_to_the_attention_parameters() {
        let (base, runtime) = open_before_the_attention_merge(
            "attention-customised",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[
                    ("launch", word("pulse")),
                    ("intensity", ParameterValue::Number(1.5)),
                ],
            )),
            Some(former(
                "gloof-dock-attention",
                true,
                AssignmentScope::AllDocks,
                &[
                    ("color", word("#112233")),
                    ("duration", ParameterValue::Number(2.5)),
                    ("glow", word("20px")),
                ],
            )),
        );
        nothing_is_left_of_dock_attention(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(
            merged.parameters,
            BTreeMap::from([
                ("launch".to_owned(), word("pulse")),
                ("intensity".to_owned(), ParameterValue::Number(1.5)),
                ("attention-color".to_owned(), word("#112233")),
                (
                    "attention-period".to_owned(),
                    ParameterValue::Number(2_500.0)
                ),
                ("attention-glow".to_owned(), word("20px")),
            ])
        );
        let (animation, color, period, glow) = attention_of(&runtime, "dock-main").unwrap();
        assert_eq!(animation, "glow");
        assert_eq!((color.as_str(), period, glow), ("#112233", 2_500., 20.));
        // The common colour is not the colour of the call: it stays where it was.
        assert!(!merged.parameters.contains_key("color"));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// A pulse of a tenth of a second becomes one of 100 ms off its step: it goes to the step, and
    /// into the bounds of the parameter. A colour that follows the Theme goes on following it.
    #[test]
    fn a_pulse_and_a_theme_colour_are_carried_over_to_the_steps_and_the_bounds_of_attention() {
        let mut attention = former(
            "gloof-dock-attention",
            true,
            AssignmentScope::AllDocks,
            &[
                ("duration", ParameterValue::Number(0.3)),
                (
                    "color",
                    ParameterValue::Theme(ThemeTokenReference {
                        theme: "--primary-400".to_owned(),
                    }),
                ),
            ],
        );
        attention.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("duration".to_owned(), ParameterValue::Number(0.2))]),
            },
        );
        let (base, runtime) = open_before_the_attention_merge(
            "attention-steps",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
            Some(attention),
        );
        let merged = app_response_of(&runtime);
        assert_eq!(
            merged.parameters["attention-period"],
            ParameterValue::Number(300.0)
        );
        assert_eq!(
            merged.parameters["attention-color"],
            ParameterValue::Theme(ThemeTokenReference {
                theme: "--primary-400".to_owned()
            })
        );
        assert_eq!(
            merged.overrides[&id("dock-top")].parameters["attention-period"],
            ParameterValue::Number(200.0)
        );
        assert_eq!(attention_of(&runtime, "dock-main").unwrap().2, 300.);
        assert_eq!(attention_of(&runtime, "dock-top").unwrap().2, 200.);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock attention glow on, Dock app response off: nothing but the glow may start to animate, so the
    /// merged Effect is on with its other situations at none.
    #[test]
    fn an_app_response_that_was_off_does_not_start_when_dock_attention_was_on() {
        let (base, runtime) = open_before_the_attention_merge(
            "attention-response-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                false,
                AssignmentScope::AllDocks,
                &[("launch", word("orbit")), ("unpin", word("burn"))],
            )),
            Some(former(
                "gloof-dock-attention",
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        nothing_is_left_of_dock_attention(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["none", "none", "none", "none", "none"]
        );
        for situation in ["launch", "focus", "close", "unpin", "ungroup"] {
            assert_eq!(merged.parameters[situation], word("none"), "{situation}");
        }
        let (animation, ..) = attention_of(&runtime, "dock-main").unwrap();
        assert_eq!(animation, "glow", "the glow plays as it did");
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock app response on, Dock attention glow off: no icon was told by a glow, so the merged Effect is on
    /// with its Attention at none: nothing starts to flash that did not.
    #[test]
    fn a_dock_attention_that_was_off_does_not_start_when_app_response_was_on() {
        let (base, runtime) = open_before_the_attention_merge(
            "attention-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[("focus", word("lift"))],
            )),
            Some(former(
                "gloof-dock-attention",
                false,
                AssignmentScope::AllDocks,
                &[("glow", word("20px"))],
            )),
        );
        nothing_is_left_of_dock_attention(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(merged.parameters["attention"], word("none"));
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["bounce", "lift", "deflate", "poof", "dislock"]
        );
        let (animation, _, _, glow) = attention_of(&runtime, "dock-main").unwrap();
        assert_eq!(animation, "none");
        assert_eq!(glow, 20., "its settings were kept for the day it is chosen");
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Both off: still off, and the choices of both wait for the day it is turned on, the glow among
    /// them.
    #[test]
    fn two_effects_that_were_off_stay_off_and_keep_the_glow() {
        let (base, runtime) = open_before_the_attention_merge(
            "attention-both-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                false,
                AssignmentScope::AllDocks,
                &[("launch", word("pulse"))],
            )),
            Some(former(
                "gloof-dock-attention",
                false,
                AssignmentScope::AllDocks,
                &[("color", word("#445566"))],
            )),
        );
        let merged = app_response_of(&runtime);
        assert!(!merged.enabled);
        assert_eq!(merged.parameters["launch"], word("pulse"));
        assert_eq!(merged.parameters["attention-color"], word("#445566"));
        assert!(
            !merged.parameters.contains_key("attention"),
            "the glow, the default, waits"
        );
        assert_eq!(
            attention_of(&runtime, "dock-main"),
            None,
            "nothing animates"
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Two scopes: a Dock where only one of the two Effects applied keeps only that one's situations.
    #[test]
    fn a_dock_where_only_one_of_the_two_effects_applied_keeps_only_its_situations_of_attention() {
        // Dock attention glow on one Dock only: the other did not flash.
        let (base, runtime) = open_before_the_attention_merge(
            "attention-scope-narrow",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
            Some(former(
                "gloof-dock-attention",
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                &[],
            )),
        );
        nothing_is_left_of_dock_attention(&base, &runtime);
        assert_eq!(attention_of(&runtime, "dock-main").unwrap().0, "glow");
        assert_eq!(attention_of(&runtime, "dock-top").unwrap().0, "none");
        assert_eq!(
            situations(&runtime, "dock-top").unwrap(),
            ["bounce", "press", "deflate", "poof", "dislock"]
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();

        // Dock app response on one Dock only: the other still flashes, and nothing else.
        let (base, runtime) = open_before_the_attention_merge(
            "attention-scope-response-narrow",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-top")]),
                },
                &[],
            )),
            Some(former(
                "gloof-dock-attention",
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["none", "none", "none", "none", "none"]
        );
        assert_eq!(attention_of(&runtime, "dock-main").unwrap().0, "glow");
        assert_eq!(
            situations(&runtime, "dock-top").unwrap(),
            ["bounce", "press", "deflate", "poof", "dislock"]
        );
        assert_eq!(attention_of(&runtime, "dock-top").unwrap().0, "glow");
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The overrides of a Dock carry over to the merged Effect: Dock attention glow's, renamed to the
    /// parameters of Attention, and Dock app response's.
    #[test]
    fn the_overrides_of_a_dock_carry_over_to_attention() {
        let mut response = former(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            true,
            AssignmentScope::AllDocks,
            &[],
        );
        response.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("launch".to_owned(), word("rise"))]),
            },
        );
        let mut attention = former(
            "gloof-dock-attention",
            true,
            AssignmentScope::AllDocks,
            &[("glow", word("8px"))],
        );
        attention.overrides.insert(
            id("dock-main"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([
                    ("color".to_owned(), word("#778899")),
                    ("duration".to_owned(), ParameterValue::Number(1.5)),
                ]),
            },
        );
        attention.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        let (base, runtime) =
            open_before_the_attention_merge("attention-overrides", Some(response), Some(attention));
        nothing_is_left_of_dock_attention(&base, &runtime);
        assert_eq!(
            attention_of(&runtime, "dock-main").unwrap(),
            ("glow".to_owned(), "#778899".to_owned(), 1_500., 8.)
        );
        // Dock attention glow was off on this Dock; Dock app response had its own launch there.
        assert_eq!(attention_of(&runtime, "dock-top").unwrap().0, "none");
        assert_eq!(
            situations(&runtime, "dock-top").unwrap(),
            ["rise", "press", "deflate", "poof", "dislock"]
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile whose Dock attention glow was seeded before Dock app response existed (and before Dock
    /// unpin did) adopts Dock app response as any new Effect, on, with the glow it had.
    #[test]
    fn a_profile_that_never_had_app_response_adopts_it_with_the_glow_of_dock_attention() {
        let base = temp_root("attention-adopts");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied().filter(|source| {
            !source
                .manifest
                .contains(&format!("id = \"{BUNDLED_DOCK_APP_RESPONSE_ID}\""))
        }) {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let old = root.join("gloof-dock-attention");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST_FILE), OLD_DOCK_ATTENTION_MANIFEST).unwrap();
        state
            .bundled_effects
            .insert("gloof-dock-attention".to_owned());
        state.effects.push(former(
            "gloof-dock-attention",
            true,
            AssignmentScope::AllDocks,
            &[("duration", ParameterValue::Number(0.8))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        nothing_is_left_of_dock_attention(&base, &runtime);
        assert!(app_response_of(&runtime).enabled);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["bounce", "press", "deflate", "poof", "dislock"]
        );
        let (animation, _, period, _) = attention_of(&runtime, "dock-main").unwrap();
        assert_eq!((animation.as_str(), period), ("glow", 800.));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile that still had both Effects (Dock unpin and Dock attention glow, on an Dock app response
    /// of an older package) merges them both in one start, each situation as it was.
    #[test]
    fn a_profile_with_both_retired_effects_merges_them_in_one_start() {
        let base = temp_root("attention-and-unpin");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                OLD_DOCK_APP_RESPONSE_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        for (id, manifest) in [
            ("gloof-dock-unpin", OLD_DOCK_UNPIN_MANIFEST),
            ("gloof-dock-attention", OLD_DOCK_ATTENTION_MANIFEST),
        ] {
            let old = root.join(id);
            fs::create_dir_all(&old).unwrap();
            fs::write(old.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(id.to_owned());
        }
        state.effects.push(former(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            true,
            AssignmentScope::AllDocks,
            &[("launch", word("ripple"))],
        ));
        // Unpin off, attention on with its own look.
        state.effects.push(former(
            "gloof-dock-unpin",
            false,
            AssignmentScope::AllDocks,
            &[("unpin", word("burn"))],
        ));
        state.effects.push(former(
            "gloof-dock-attention",
            true,
            AssignmentScope::AllDocks,
            &[("color", word("#334455"))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        nothing_is_left_of_dock_unpin(&base, &runtime);
        nothing_is_left_of_dock_attention(&base, &runtime);
        assert!(app_response_of(&runtime).enabled);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["ripple", "press", "deflate", "none", "none"]
        );
        assert_eq!(
            attention_of(&runtime, "dock-main").unwrap(),
            ("glow".to_owned(), "#334455".to_owned(), 1_100., 13.)
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The merge happens once: opened again, the library does not move, and the old id is not back.
    #[test]
    fn the_attention_merge_is_done_once_and_a_second_start_changes_nothing() {
        let (base, runtime) = open_before_the_attention_merge(
            "attention-once",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[("launch", word("ripple"))],
            )),
            Some(former(
                "gloof-dock-attention",
                false,
                AssignmentScope::AllDocks,
                &[("glow", word("24px"))],
            )),
        );
        let first = app_response_of(&runtime);
        let state = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        drop(runtime);
        let reopened = EffectRuntime::open_or_create(base.join("effects"), surfaces()).unwrap();
        assert_eq!(app_response_of(&reopened), first);
        assert_eq!(
            fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap(),
            state
        );
        nothing_is_left_of_dock_attention(&base, &reopened);
        // The user chooses an attention animation from the merged Effect: it is a choice like the
        // others.
        let snapshot = reopened.snapshot().unwrap();
        let mut assignments = snapshot.assignments.clone();
        assignments
            .iter_mut()
            .find(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap()
            .parameters
            .insert("attention".to_owned(), word("wiggle"));
        reopened
            .save_draft(&EffectDraft {
                expected_revision: snapshot.revision,
                assignments,
                imports: Vec::new(),
                deletions: Vec::new(),
            })
            .unwrap();
        assert_eq!(attention_of(&reopened, "dock-main").unwrap().0, "wiggle");
        drop(reopened);
        fs::remove_dir_all(base).unwrap();
    }

    /// An Dock app response of the previous package whose profile has no Dock attention glow to merge (it
    /// went with an earlier start) is only refreshed: its assignment stays as it is, and the glow, the
    /// default, plays.
    #[test]
    fn app_response_at_1_3_0_is_refreshed_and_keeps_its_assignment() {
        let base = temp_root("refresh-1-3-0");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                OLD_DOCK_APP_RESPONSE_130_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        state.effects.push(former(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            true,
            AssignmentScope::AllDocks,
            &[("launch", word("orbit")), ("unpin", word("burn"))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let merged = app_response_of(&runtime);
        assert_eq!(merged.parameters["launch"], word("orbit"));
        assert_eq!(merged.parameters.len(), 2, "no merge, no change");
        assert_eq!(attention_of(&runtime, "dock-main").unwrap().0, "glow");
        let package = fs::read_to_string(root.join("gloof-dock-app-response/effect.toml")).unwrap();
        assert!(package.contains("version = \"1.5.0\""));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Attention takes the zone of the Effect it was, so that the two never own it together: the
    /// manifest of Dock app response owns `dock.icon.attention`, and no bundled Effect but it does.
    #[test]
    fn app_response_owns_the_attention_zone_alone() {
        let owners: Vec<String> = BUNDLED_EFFECTS
            .iter()
            .map(|source| decode_import(&bundled_import(*source)).unwrap().manifest)
            .filter(|manifest| manifest.zones.contains("dock.icon.attention"))
            .map(|manifest| manifest.id)
            .collect();
        assert_eq!(owners, [BUNDLED_DOCK_APP_RESPONSE_ID]);
    }

    // -----------------------------------------------------------------------------------------
    // Dock focus follow merged into Dock app response
    // -----------------------------------------------------------------------------------------

    /// The package of the Effect `gloof-dock-focus-follow` as it shipped (1.0.4) before Dock app response
    /// took the glide of the focus indicator over.
    const OLD_DOCK_FOCUS_FOLLOW_MANIFEST: &str = r#####"format = 3
id = "gloof-dock-focus-follow"
name = "Dock focus follow"
version = "1.0.4"
author = "gloof"
description = "Animates the focus indicator as it follows the foreground application."
targets = ["dock"]
zones = ["dock.focus.follow"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.duration_ms]
kind = "number"
default = 350.0
min = 80.0
max = 1200.0
step = 10.0

[parameters.hide_open_indicator_at_percent]
kind = "number"
default = 86.0
min = 0.0
max = 100.0
step = 1.0

[parameters.stretch_force]
kind = "number"
default = 0.025
min = 0.0
max = 0.06
step = 0.001

[parameters.stretch_limit]
kind = "number"
default = 5.5
min = 1.0
max = 8.0
step = 0.1

[parameters.inertia]
kind = "number"
default = 0.62
min = 0.1
max = 0.78
step = 0.01

[parameters.arrival_impact]
kind = "number"
default = 0.0035
min = 0.0
max = 0.01
step = 0.0005

[parameters.minimum_arrival_scale]
kind = "number"
default = 0.4
min = 0.1
max = 1.0
step = 0.05

# Writes straight into the generic runtime hooks
# `dock.motion.focus-slide.*`/`dock.motion.focus-stretch.*`/`dock.motion.focus-squash.*`
# (loof-registry) — no more `--gloof-effect-*` intermediate variable, no more `effect.css`. The
# easing curves were always this Effect's own literal choice (never tunable), carried over as-is.
[values]
"dock.motion.focus-slide.duration" = "calc({effects.dock-focus-follow.duration_ms} * 1ms)"
"dock.motion.focus-slide.easing" = "cubic-bezier(.37, 0, .63, 1)"
"dock.motion.focus-slide.hide-open-indicator-at-percent" = "{effects.dock-focus-follow.hide_open_indicator_at_percent}"
"dock.motion.focus-stretch.force" = "{effects.dock-focus-follow.stretch_force}"
"dock.motion.focus-stretch.max" = "{effects.dock-focus-follow.stretch_limit}"
"dock.motion.focus-stretch.inertia" = "{effects.dock-focus-follow.inertia}"
"dock.motion.focus-squash.force" = "{effects.dock-focus-follow.arrival_impact}"
"dock.motion.focus-squash.min" = "{effects.dock-focus-follow.minimum_arrival_scale}"
"dock.motion.focus-stretch.easing" = "ease-in-out"
"#####;

    /// The package of Dock app response as it shipped (1.4.0, when it was still called App response)
    /// before it took Follow over.
    const OLD_DOCK_APP_RESPONSE_140_MANIFEST: &str = r#####"format = 3
id = "gloof-dock-app-response"
name = "App response"
version = "1.4.0"
author = "gloof"
description = "Answers what happens to an application on the Dock: the icon bounces, pulses, rises, ripples or orbits on a launch, answers a focus taken with a press, a pulse, a light, a lift or a ripple, answers a closed window with a deflate, a fade, a dot, a sink or a dissolve, vanishes in smoke, flames or sparks when it is unpinned or ungrouped, and tells that its application asks for attention with a halo, a swell, a hop, a ring, a shake, a breath or a dot."
targets = ["dock"]
zones = ["dock.icon.launch", "dock.icon.focus", "dock.icon.close", "dock.icon.unpin", "dock.icon.attention"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.launch]
kind = "choice"
default = "bounce"
values = ["bounce", "pulse", "rise", "ripple", "orbit", "none"]
labels = { bounce = "Bounce", pulse = "Pulse", rise = "Rise & settle", ripple = "Ripple", orbit = "Orbit", none = "None" }

[parameters.focus]
kind = "choice"
default = "press"
values = ["press", "pulse", "light-up", "lift", "ripple", "none"]
labels = { press = "Press", pulse = "Pulse", light-up = "Light up", lift = "Lift", ripple = "Ripple", none = "None" }

[parameters.close]
kind = "choice"
default = "deflate"
values = ["deflate", "fade", "shrink-to-dot", "sink", "dissolve", "none"]
labels = { deflate = "Deflate", fade = "Fade", shrink-to-dot = "Shrink to dot", sink = "Sink", dissolve = "Dissolve", none = "None" }

[parameters.unpin]
kind = "choice"
default = "poof"
values = ["fade", "poof", "burn", "zap", "pop", "swirl", "shatter", "none"]
labels = { fade = "Fade", poof = "Poof", burn = "Burn", zap = "Zap", pop = "Pop", swirl = "Swirl", shatter = "Shatter", none = "None" }

[parameters.ungroup]
kind = "choice"
default = "dislock"
values = ["dislock", "burst", "fade", "zap", "none"]
labels = { dislock = "Dislock", burst = "Burst", fade = "Fade", zap = "Zap", none = "None" }

[parameters.attention]
kind = "choice"
default = "glow"
values = ["glow", "pulse", "bounce", "ring", "wiggle", "breathe", "dot", "none"]
labels = { glow = "Glow", pulse = "Pulse", bounce = "Bounce", ring = "Ring", wiggle = "Wiggle", breathe = "Breathe", dot = "Badge dot", none = "None" }

[parameters.intensity]
kind = "number"
default = 1.0
min = 0.5
max = 2.0
step = 0.05

[parameters.color]
kind = "color"
default = "var(--primary-300, #c887d3)"

[parameters.duration]
kind = "number"
default = 600.0
min = 300.0
max = 1500.0
step = 10.0

[parameters.timeout]
kind = "number"
default = 10.0
min = 2.0
max = 30.0
step = 1.0

[parameters.particles]
kind = "number"
default = 7.0
min = 3.0
max = 14.0
step = 1.0

[parameters.spread]
kind = "length"
default = "30px"
min = 8.0
max = 96.0
step = 1.0

[parameters.attention-color]
kind = "color"
default = "var(--primary-200, #dab9df)"

[parameters.attention-period]
kind = "number"
default = 1100.0
min = 200.0
max = 5000.0
step = 50.0

[parameters.attention-glow]
kind = "length"
default = "13px"
min = 2.0
max = 32.0
step = 1.0

# No generic neutral-base token: the GPUI host reads this Effect's own `effects.dock-app-response.*`
# registry ids directly (`crates/loof-gpui-host/src/dock_theme.rs`), `None` while the Effect is
# inactive (an icon then stays still, only fades when it leaves the Dock, and shows no attention).
# Each `[values]` entry therefore targets that very same id: the Effect's own parameter *is* the
# rendered token.
#
# Six situations, each with its own choice of animation, any of them `none`: Launch, Focus, Close,
# Unpin, Ungroup and Attention. Unpin and Ungroup were the Effect `gloof-dock-unpin` until
# it was merged in, and Attention the Effect `gloof-dock-attention` (the pulsed halo of an
# application that asks for attention, `HSHELL_FLASH`) until it was merged in;
# `crates/loof-core/src/effects.rs` carries their assignments over, and the former
# `gloof-dock-launch` one (launch only) before them.
#
# Three parameters are common to every situation but Attention: `intensity` (a multiplier of every
# travel and size: the hop of a Bounce, the swell of a Pulse, the rise of a Rise or a Lift, the spread
# of a Ripple or a Ring, the arc of an Orbit, the sinking of a Press or a Sink, the shrinking of a
# Deflate, the veil of a Light up or a Breathe, the shake of a Wiggle, and how far the particles of an
# Unpin or an Ungroup travel), `duration` (the length of one launch hop or pulse, from which every
# other duration follows as a fraction: a Press a quarter of it, a Deflate three fifths, an Unpin or
# an Ungroup 520/600) and `color` (the halo of a Pulse, the ring of a Ripple, the arc of an Orbit, the
# smoke, sparks and shards of an Unpin or an Ungroup). `particles` and `spread` belong to Unpin and
# Ungroup alone. Attention has its own three: `attention-color` (primary-200, the call: design system
# section 5), `attention-period` (one beat per period, the cadence of every attention animation) and
# `attention-glow` (the blur radius of a Glow); they keep the values of the Effect it was. The pure
# curves of every situation live in `crates/loof-style/src/motion.rs`. Whatever the launch, the icon
# settles to rest in 120 ms when the window appears or the timeout runs out.
[values]
"effects.dock-app-response.launch" = "{effects.dock-app-response.launch}"
"effects.dock-app-response.focus" = "{effects.dock-app-response.focus}"
"effects.dock-app-response.close" = "{effects.dock-app-response.close}"
"effects.dock-app-response.unpin" = "{effects.dock-app-response.unpin}"
"effects.dock-app-response.ungroup" = "{effects.dock-app-response.ungroup}"
"effects.dock-app-response.attention" = "{effects.dock-app-response.attention}"
"effects.dock-app-response.intensity" = "{effects.dock-app-response.intensity}"
"effects.dock-app-response.color" = "{effects.dock-app-response.color}"
"effects.dock-app-response.duration" = "{effects.dock-app-response.duration}"
"effects.dock-app-response.timeout" = "{effects.dock-app-response.timeout}"
"effects.dock-app-response.particles" = "{effects.dock-app-response.particles}"
"effects.dock-app-response.spread" = "{effects.dock-app-response.spread}"
"effects.dock-app-response.attention-color" = "{effects.dock-app-response.attention-color}"
"effects.dock-app-response.attention-period" = "{effects.dock-app-response.attention-period}"
"effects.dock-app-response.attention-glow" = "{effects.dock-app-response.attention-glow}"
"#####;

    const FOCUS_FOLLOW: &str = "gloof-dock-focus-follow";

    /// The seven tuning settings of the focus indicator at the defaults, as the generic
    /// `dock.motion.focus-*` hooks resolve them: the duration, the share of the glide at which the
    /// open-window mark hides, the stretch force, limit and peak, the arrival impact and the
    /// shortest arrival.
    const FOLLOW_DEFAULTS: [f32; 7] = [350., 86., 0.025, 5.5, 0.62, 0.0035, 0.4];

    /// A library as the previous version left it: every current bundled Effect installed, but App
    /// response as its 1.4.0 package and the Effect `gloof-dock-focus-follow` with its own, both
    /// assigned as given. Opened, it migrates.
    fn open_before_the_follow_merge(
        name: &str,
        response: Option<EffectAssignment>,
        follow: Option<EffectAssignment>,
    ) -> (PathBuf, EffectRuntime) {
        let base = temp_root(name);
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                OLD_DOCK_APP_RESPONSE_140_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let old = root.join(FOCUS_FOLLOW);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST_FILE), OLD_DOCK_FOCUS_FOLLOW_MANIFEST).unwrap();
        state.bundled_effects.insert(FOCUS_FOLLOW.to_owned());
        state.effects.extend(response);
        state.effects.extend(follow);
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        (base, runtime)
    }

    /// The focus follow the Dock `surface` shows, as the choice and the seven tuning settings the
    /// generic hooks resolve to; `None` while the Effect does not apply there.
    fn follow_of(runtime: &EffectRuntime, surface: &str) -> Option<(String, [f32; 7])> {
        use loof_style::Value;
        let sources = crate::style::Sources {
            theme: Some(theme_driven_off()),
            effects: Some(runtime),
        };
        let style = crate::style::surface_style(crate::style::Slice::Dock, &sources, &id(surface));
        let Value::FollowAnimation(follow) = style.get("effects.dock-app-response.follow")? else {
            panic!("not a follow animation");
        };
        let number = |id: &str| match style.get(id) {
            Some(Value::Number(value) | Value::Duration(value) | Value::Length(value)) => value,
            other => panic!("{id}: not a number: {other:?}"),
        };
        Some((
            serde_json::to_value(follow)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned(),
            [
                number("dock.motion.focus-slide.duration"),
                number("dock.motion.focus-slide.hide-open-indicator-at-percent"),
                number("dock.motion.focus-stretch.force"),
                number("dock.motion.focus-stretch.max"),
                number("dock.motion.focus-stretch.inertia"),
                number("dock.motion.focus-squash.force"),
                number("dock.motion.focus-squash.min"),
            ],
        ))
    }

    /// Neither the package, the id nor an assignment of Dock focus follow remains.
    fn nothing_is_left_of_dock_focus_follow(base: &Path, runtime: &EffectRuntime) {
        let snapshot = runtime.snapshot().unwrap();
        assert!(!base.join("effects").join(FOCUS_FOLLOW).exists());
        assert!(
            snapshot
                .effects
                .iter()
                .all(|effect| effect.manifest.id != FOCUS_FOLLOW)
        );
        assert!(
            snapshot
                .assignments
                .iter()
                .all(|assignment| assignment.effect != FOCUS_FOLLOW)
        );
        assert!(
            snapshot.assignment_issues.is_empty(),
            "{:?}",
            snapshot.assignment_issues
        );
        let state = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        assert!(!state.contains(FOCUS_FOLLOW), "{state}");
        let css = runtime
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap_or_default();
        assert!(!css.contains("dock-focus-follow"), "{css}");
    }

    /// The five situations of Dock app response at their defaults.
    const ALL_AT_DEFAULTS: [&str; 5] = ["bounce", "press", "deflate", "poof", "dislock"];

    /// Both on every Dock at their defaults, the case of nearly every profile: the merged Effect is
    /// on with the defaults (no parameter stored), and the indicator glides as it did.
    #[test]
    fn dock_focus_follow_and_app_response_both_on_merge_into_the_defaults() {
        let (base, runtime) = open_before_the_follow_merge(
            "follow-defaults",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
            Some(former(FOCUS_FOLLOW, true, AssignmentScope::AllDocks, &[])),
        );
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled && merged.scope == AssignmentScope::AllDocks);
        assert!(
            merged.parameters.is_empty() && merged.overrides.is_empty(),
            "{merged:?}"
        );
        for dock in ["dock-main", "dock-top"] {
            assert_eq!(
                situations(&runtime, dock).unwrap(),
                ALL_AT_DEFAULTS,
                "{dock}"
            );
            assert_eq!(
                follow_of(&runtime, dock).unwrap(),
                ("slide".to_owned(), FOLLOW_DEFAULTS),
                "{dock}"
            );
        }
        assert_eq!(follow_of(&runtime, "bar-main"), None);
        // The new package is installed with the Follow situation, and the zone is Dock app
        // response's.
        let installed = runtime
            .snapshot()
            .unwrap()
            .effects
            .into_iter()
            .find(|effect| effect.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap();
        assert_eq!(installed.manifest.version, "1.5.0");
        assert!(installed.manifest.zones.contains("dock.focus.follow"));
        assert!(installed.manifest.parameters.contains_key("follow"));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// What Dock focus follow had customised is what the merged Effect has: the same seven values,
    /// under the `follow_` names, and only those stored.
    #[test]
    fn the_customised_settings_of_focus_follow_carry_over_to_the_follow_parameters() {
        let (base, runtime) = open_before_the_follow_merge(
            "follow-customised",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[("launch", word("pulse"))],
            )),
            Some(former(
                FOCUS_FOLLOW,
                true,
                AssignmentScope::AllDocks,
                &[
                    ("duration_ms", ParameterValue::Number(500.)),
                    (
                        "hide_open_indicator_at_percent",
                        ParameterValue::Number(70.),
                    ),
                    ("stretch_force", ParameterValue::Number(0.04)),
                    ("stretch_limit", ParameterValue::Number(6.5)),
                    ("inertia", ParameterValue::Number(0.5)),
                    ("arrival_impact", ParameterValue::Number(0.005)),
                    ("minimum_arrival_scale", ParameterValue::Number(0.3)),
                ],
            )),
        );
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(merged.parameters.len(), 8, "{merged:?}");
        assert_eq!(merged.parameters["launch"], word("pulse"));
        assert_eq!(
            merged.parameters["follow_duration_ms"],
            ParameterValue::Number(500.)
        );
        assert_eq!(
            merged.parameters["follow_minimum_arrival_scale"],
            ParameterValue::Number(0.3)
        );
        for dock in ["dock-main", "dock-top"] {
            assert_eq!(
                follow_of(&runtime, dock).unwrap(),
                ("slide".to_owned(), [500., 70., 0.04, 6.5, 0.5, 0.005, 0.3]),
                "{dock}"
            );
        }
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock app response off and Dock focus follow on: the merged Effect is on, but only the
    /// indicator moves; every other situation is `none`, as nothing else played.
    #[test]
    fn an_app_response_that_was_off_does_not_start_when_dock_focus_follow_was_on() {
        let (base, runtime) = open_before_the_follow_merge(
            "follow-response-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                false,
                AssignmentScope::AllDocks,
                &[("launch", word("orbit")), ("unpin", word("burn"))],
            )),
            Some(former(
                FOCUS_FOLLOW,
                true,
                AssignmentScope::AllDocks,
                &[("duration_ms", ParameterValue::Number(420.))],
            )),
        );
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["none", "none", "none", "none", "none"]
        );
        for situation in ["launch", "focus", "close", "unpin", "ungroup", "attention"] {
            assert_eq!(merged.parameters[situation], word("none"), "{situation}");
        }
        assert_eq!(attention_of(&runtime, "dock-main").unwrap().0, "none");
        let (animation, settings) = follow_of(&runtime, "dock-main").unwrap();
        assert_eq!((animation.as_str(), settings[0]), ("slide", 420.));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock app response on, Dock focus follow off: the indicator jumps as it did, so Follow is
    /// `none`; its settings are kept for the day it is chosen.
    #[test]
    fn a_dock_focus_follow_that_was_off_leaves_the_indicator_jumping_when_app_response_was_on() {
        let (base, runtime) = open_before_the_follow_merge(
            "follow-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[("focus", word("lift"))],
            )),
            Some(former(
                FOCUS_FOLLOW,
                false,
                AssignmentScope::AllDocks,
                &[("duration_ms", ParameterValue::Number(900.))],
            )),
        );
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(merged.parameters["follow"], word("none"));
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["bounce", "lift", "deflate", "poof", "dislock"]
        );
        let (animation, settings) = follow_of(&runtime, "dock-main").unwrap();
        assert_eq!(animation, "none");
        assert_eq!(settings[0], 900., "its settings were kept");
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Both off: still off, and the choices of both wait for the day it is turned on, the glide
    /// among them.
    #[test]
    fn two_effects_that_were_off_stay_off_and_keep_the_follow() {
        let (base, runtime) = open_before_the_follow_merge(
            "follow-both-off",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                false,
                AssignmentScope::AllDocks,
                &[("launch", word("ripple"))],
            )),
            Some(former(
                FOCUS_FOLLOW,
                false,
                AssignmentScope::AllDocks,
                &[("inertia", ParameterValue::Number(0.3))],
            )),
        );
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        let merged = app_response_of(&runtime);
        assert!(!merged.enabled);
        assert_eq!(merged.parameters["launch"], word("ripple"));
        assert_eq!(
            merged.parameters["follow_inertia"],
            ParameterValue::Number(0.3)
        );
        assert!(!merged.parameters.contains_key("follow"), "{merged:?}");
        assert!(!merged.parameters.contains_key("focus"), "{merged:?}");
        assert_eq!(follow_of(&runtime, "dock-main"), None);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Two scopes: a Dock where only one of the two Effects applied keeps only that one's situations.
    #[test]
    fn a_dock_where_only_one_of_the_two_effects_applied_keeps_only_its_situations_of_follow() {
        // Dock focus follow on one Dock only: the indicator jumps on the other.
        let (base, runtime) = open_before_the_follow_merge(
            "follow-scope-narrow",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
            Some(former(
                FOCUS_FOLLOW,
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                &[],
            )),
        );
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        assert_eq!(follow_of(&runtime, "dock-main").unwrap().0, "slide");
        assert_eq!(follow_of(&runtime, "dock-top").unwrap().0, "none");
        assert_eq!(situations(&runtime, "dock-top").unwrap(), ALL_AT_DEFAULTS);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();

        // Dock app response on one Dock only: the other still glides its indicator, and nothing else.
        let (base, runtime) = open_before_the_follow_merge(
            "follow-scope-response-narrow",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-top")]),
                },
                &[],
            )),
            Some(former(FOCUS_FOLLOW, true, AssignmentScope::AllDocks, &[])),
        );
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["none", "none", "none", "none", "none"]
        );
        assert_eq!(attention_of(&runtime, "dock-main").unwrap().0, "none");
        assert_eq!(follow_of(&runtime, "dock-main").unwrap().0, "slide");
        assert_eq!(situations(&runtime, "dock-top").unwrap(), ALL_AT_DEFAULTS);
        assert_eq!(follow_of(&runtime, "dock-top").unwrap().0, "slide");
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The overrides of a Dock carry over to the merged Effect: Dock focus follow's, renamed to the
    /// parameters of Follow, and Dock app response's.
    #[test]
    fn the_overrides_of_a_dock_carry_over_to_follow() {
        let mut response = former(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            true,
            AssignmentScope::AllDocks,
            &[],
        );
        response.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("launch".to_owned(), word("rise"))]),
            },
        );
        let mut follow = former(
            FOCUS_FOLLOW,
            true,
            AssignmentScope::AllDocks,
            &[("stretch_limit", ParameterValue::Number(3.))],
        );
        follow.overrides.insert(
            id("dock-main"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([
                    ("duration_ms".to_owned(), ParameterValue::Number(700.)),
                    ("inertia".to_owned(), ParameterValue::Number(0.4)),
                ]),
            },
        );
        follow.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        let (base, runtime) =
            open_before_the_follow_merge("follow-overrides", Some(response), Some(follow));
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        assert_eq!(
            follow_of(&runtime, "dock-main").unwrap(),
            ("slide".to_owned(), [700., 86., 0.025, 3., 0.4, 0.0035, 0.4])
        );
        // Dock focus follow was off on this Dock; Dock app response had its own launch there.
        assert_eq!(follow_of(&runtime, "dock-top").unwrap().0, "none");
        assert_eq!(
            situations(&runtime, "dock-top").unwrap(),
            ["rise", "press", "deflate", "poof", "dislock"]
        );
        let overrides = app_response_of(&runtime).overrides;
        assert_eq!(
            overrides[&id("dock-main")].parameters["follow_duration_ms"],
            ParameterValue::Number(700.)
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile that seeded Dock focus follow before Dock app response existed adopts Dock app
    /// response as any new Effect, on, with the indicator as it was.
    #[test]
    fn a_profile_that_never_had_app_response_adopts_it_with_the_follow_of_dock_focus_follow() {
        let base = temp_root("follow-adopts");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied().filter(|source| {
            !source
                .manifest
                .contains(&format!("id = \"{BUNDLED_DOCK_APP_RESPONSE_ID}\""))
        }) {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let old = root.join(FOCUS_FOLLOW);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST_FILE), OLD_DOCK_FOCUS_FOLLOW_MANIFEST).unwrap();
        state.bundled_effects.insert(FOCUS_FOLLOW.to_owned());
        state.effects.push(former(
            FOCUS_FOLLOW,
            true,
            AssignmentScope::AllDocks,
            &[("duration_ms", ParameterValue::Number(250.))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        assert!(app_response_of(&runtime).enabled);
        assert_eq!(situations(&runtime, "dock-main").unwrap(), ALL_AT_DEFAULTS);
        let (animation, settings) = follow_of(&runtime, "dock-main").unwrap();
        assert_eq!((animation.as_str(), settings[0]), ("slide", 250.));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile that still had Dock attention glow too (on a Dock app response of an older
    /// package) merges both in one start, each situation as it was.
    #[test]
    fn a_profile_with_dock_attention_glow_and_dock_focus_follow_merges_them_in_one_start() {
        let base = temp_root("follow-and-attention");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                OLD_DOCK_APP_RESPONSE_130_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        for (id, manifest) in [
            ("gloof-dock-attention", OLD_DOCK_ATTENTION_MANIFEST),
            (FOCUS_FOLLOW, OLD_DOCK_FOCUS_FOLLOW_MANIFEST),
        ] {
            let old = root.join(id);
            fs::create_dir_all(&old).unwrap();
            fs::write(old.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(id.to_owned());
        }
        state.effects.push(former(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            true,
            AssignmentScope::AllDocks,
            &[("launch", word("ripple"))],
        ));
        // Attention off, the indicator on with its own look.
        state.effects.push(former(
            "gloof-dock-attention",
            false,
            AssignmentScope::AllDocks,
            &[],
        ));
        state.effects.push(former(
            FOCUS_FOLLOW,
            true,
            AssignmentScope::AllDocks,
            &[("stretch_force", ParameterValue::Number(0.01))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        nothing_is_left_of_dock_attention(&base, &runtime);
        nothing_is_left_of_dock_focus_follow(&base, &runtime);
        assert!(app_response_of(&runtime).enabled);
        assert_eq!(
            situations(&runtime, "dock-main").unwrap(),
            ["ripple", "press", "deflate", "poof", "dislock"]
        );
        assert_eq!(attention_of(&runtime, "dock-main").unwrap().0, "none");
        assert_eq!(
            follow_of(&runtime, "dock-main").unwrap(),
            (
                "slide".to_owned(),
                [350., 86., 0.01, 5.5, 0.62, 0.0035, 0.4]
            )
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The merge happens once: opened again, the library does not move, and the old id is not back.
    #[test]
    fn the_follow_merge_is_done_once_and_a_second_start_changes_nothing() {
        let (base, runtime) = open_before_the_follow_merge(
            "follow-once",
            Some(former(
                BUNDLED_DOCK_APP_RESPONSE_ID,
                true,
                AssignmentScope::AllDocks,
                &[("launch", word("ripple"))],
            )),
            Some(former(
                FOCUS_FOLLOW,
                false,
                AssignmentScope::AllDocks,
                &[("duration_ms", ParameterValue::Number(640.))],
            )),
        );
        let first = app_response_of(&runtime);
        let state = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        drop(runtime);
        let reopened = EffectRuntime::open_or_create(base.join("effects"), surfaces()).unwrap();
        assert_eq!(app_response_of(&reopened), first);
        assert_eq!(
            fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap(),
            state
        );
        nothing_is_left_of_dock_focus_follow(&base, &reopened);
        // The user chooses to glide the indicator again from the merged Effect: it is a choice like
        // the others.
        let snapshot = reopened.snapshot().unwrap();
        let mut assignments = snapshot.assignments.clone();
        assignments
            .iter_mut()
            .find(|assignment| assignment.effect == BUNDLED_DOCK_APP_RESPONSE_ID)
            .unwrap()
            .parameters
            .insert("follow".to_owned(), word("slide"));
        reopened
            .save_draft(&EffectDraft {
                expected_revision: snapshot.revision,
                assignments,
                imports: Vec::new(),
                deletions: Vec::new(),
            })
            .unwrap();
        let (animation, settings) = follow_of(&reopened, "dock-main").unwrap();
        assert_eq!((animation.as_str(), settings[0]), ("slide", 640.));
        drop(reopened);
        fs::remove_dir_all(base).unwrap();
    }

    /// A Dock app response of the previous package whose profile has no Dock focus follow to merge (it
    /// went with an earlier start) is only refreshed: its assignment stays as it is, and the
    /// indicator glides, the default.
    #[test]
    fn app_response_at_1_4_0_is_refreshed_and_keeps_its_assignment() {
        let base = temp_root("refresh-1-4-0");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_DOCK_APP_RESPONSE_ID {
                OLD_DOCK_APP_RESPONSE_140_MANIFEST
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        state.effects.push(former(
            BUNDLED_DOCK_APP_RESPONSE_ID,
            true,
            AssignmentScope::AllDocks,
            &[("launch", word("orbit")), ("attention", word("wiggle"))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let merged = app_response_of(&runtime);
        assert_eq!(merged.parameters["launch"], word("orbit"));
        assert_eq!(merged.parameters.len(), 2, "no merge, no change");
        assert_eq!(
            follow_of(&runtime, "dock-main").unwrap(),
            ("slide".to_owned(), FOLLOW_DEFAULTS)
        );
        let package = fs::read_to_string(root.join("gloof-dock-app-response/effect.toml")).unwrap();
        assert!(package.contains("version = \"1.5.0\""));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Follow takes the zone of the Effect it was, so that the two never own it together: the
    /// manifest of Dock app response owns `dock.focus.follow`, and no bundled Effect but it does.
    #[test]
    fn app_response_owns_the_follow_zone_alone() {
        let owners: Vec<String> = BUNDLED_EFFECTS
            .iter()
            .map(|source| decode_import(&bundled_import(*source)).unwrap().manifest)
            .filter(|manifest| manifest.zones.contains("dock.focus.follow"))
            .map(|manifest| manifest.id)
            .collect();
        assert_eq!(owners, [BUNDLED_DOCK_APP_RESPONSE_ID]);
    }

    /// Every `[values]` entry of Follow targets a registry id, and every setting of Follow has its
    /// own registry id under the Effect's namespace (the old `effects.dock-focus-follow.*` ones are
    /// gone).
    #[test]
    fn the_follow_values_and_parameters_exist_in_the_registry() {
        let manifest = decode_import(&bundled_import(
            *BUNDLED_EFFECTS
                .iter()
                .find(|source| {
                    source
                        .manifest
                        .contains(&format!("id = \"{BUNDLED_DOCK_APP_RESPONSE_ID}\""))
                })
                .unwrap(),
        ))
        .unwrap()
        .manifest;
        for target in [
            "effects.dock-app-response.follow",
            "dock.motion.focus-slide.duration",
            "dock.motion.focus-slide.easing",
            "dock.motion.focus-slide.hide-open-indicator-at-percent",
            "dock.motion.focus-stretch.force",
            "dock.motion.focus-stretch.max",
            "dock.motion.focus-stretch.inertia",
            "dock.motion.focus-stretch.easing",
            "dock.motion.focus-squash.force",
            "dock.motion.focus-squash.min",
        ] {
            assert!(manifest.values.contains_key(target), "{target}");
            assert!(
                crate::theme_keys::css_name_for_id(target).is_some(),
                "{target}"
            );
        }
        let follow_parameters: Vec<&String> = manifest
            .parameters
            .keys()
            .filter(|name| name.starts_with(FOLLOW_PREFIX) || *name == FOLLOW_SITUATION)
            .collect();
        assert_eq!(follow_parameters.len(), 8, "{follow_parameters:?}");
        for name in follow_parameters {
            let registry_id = format!("effects.dock-app-response.{}", name.replace('_', "-"));
            assert!(
                crate::theme_keys::css_name_for_id(&registry_id).is_some(),
                "{registry_id}"
            );
        }
        assert!(
            crate::theme_keys::css_name_for_id("effects.dock-focus-follow.duration-ms").is_none()
        );
        assert_eq!(manifest.parameters["follow"].default, word("slide"));
    }

    // -----------------------------------------------------------------------------------------
    // Dock magnification and Dock organic drag merged into Dock organic motion
    // -----------------------------------------------------------------------------------------

    /// The package of the Effect `gloof-dock-magnification` as it shipped (1.0.0) before Dock organic
    /// motion took the wave under the pointer over.
    const OLD_DOCK_MAGNIFICATION_MANIFEST: &str = r#####"format = 3
id = "gloof-dock-magnification"
name = "Dock magnification"
version = "1.0.0"
author = "gloof"
description = "Magnifies Dock icons around the pointer with a smooth wave."
targets = ["dock"]
zones = ["dock.icon.transform"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.magnification]
kind = "number"
default = 2.0
min = 1.0
max = 3.0
step = 0.05

[parameters.influence]
kind = "length"
default = "100px"
min = 20.0
max = 240.0
step = 5.0

# Writes straight into the generic runtime hooks
# `dock.motion.wave.*` (loof-registry) — no more `--gloof-effect-*` intermediate variable, no more
# `effect.css`.
[values]
"dock.motion.wave.scale" = "{effects.dock-magnification.magnification}"
"dock.motion.wave.range" = "{effects.dock-magnification.influence}"
"#####;

    /// The package of the Effect `gloof-dock-organic-drag` as it shipped (1.0.0) before Dock organic
    /// motion took the way the icons move while they are dragged over.
    const OLD_DOCK_ORGANIC_DRAG_MANIFEST: &str = r#####"format = 3
id = "gloof-dock-organic-drag"
name = "Dock organic drag"
version = "1.0.0"
author = "gloof"
description = "Gives icon reordering weight, lift, tilt and springy movement between slots."
targets = ["dock"]
zones = ["dock.icon.drag"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.pickup_scale]
kind = "number"
default = 2.0
min = 1.0
max = 3.0
step = 0.05

[parameters.rise]
kind = "length"
default = "12px"
min = 0.0
max = 40.0
step = 1.0

[parameters.spring]
kind = "number"
default = 0.18
min = 0.05
max = 0.5
step = 0.01

[parameters.momentum]
kind = "number"
default = 0.8
min = 0.3
max = 0.95
step = 0.01

[parameters.tilt]
kind = "number"
default = 0.7
min = 0.0
max = 2.0
step = 0.05

[parameters.tilt_limit]
kind = "number"
default = 20.0
min = 0.0
max = 45.0
step = 1.0

[parameters.relax_duration_ms]
kind = "number"
default = 160.0
min = 0.0
max = 500.0
step = 10.0

[parameters.neighbor_pop_duration_ms]
kind = "number"
default = 340.0
min = 0.0
max = 800.0
step = 10.0

# Grouping gesture: dwelling on the centre of another item while dragging forms a
# group. These three tune its animation; the easing curve is this Effect's own literal choice.
[parameters.group_dwell_ms]
kind = "number"
default = 350.0
min = 100.0
max = 1500.0
step = 10.0

[parameters.group_container_scale]
kind = "number"
default = 1.15
min = 1.0
max = 1.6
step = 0.05

[parameters.group_duration_ms]
kind = "number"
default = 260.0
min = 0.0
max = 800.0
step = 10.0

# Writes straight into the generic runtime hooks `dock.motion.drag.*`
# (loof-registry) — no more `--gloof-effect-*` intermediate variable, no more `effect.css`.
# `organic-enabled` is this Effect's own constant (1, always on while it is active); the easing
# curves were always its own literal choice (never tunable), carried over as-is. The historical
# `.item.dragging .ic { filter: drop-shadow(...) }` rule is dropped: GPUI paints that silhouette
# itself (see `dock.rs`'s own comments), the rule has not produced any declaration since the registry —
# `css::extract` only reads root-scope custom properties, and that rule has neither.
[values]
"dock.motion.drag.organic-enabled" = "1"
"dock.motion.drag.lift" = "{effects.dock-organic-drag.pickup_scale}"
"dock.motion.drag.rise" = "{effects.dock-organic-drag.rise}"
"dock.motion.drag.spring" = "{effects.dock-organic-drag.spring}"
"dock.motion.drag.damp" = "{effects.dock-organic-drag.momentum}"
"dock.motion.drag.tilt" = "{effects.dock-organic-drag.tilt}"
"dock.motion.drag.tilt-max" = "{effects.dock-organic-drag.tilt_limit}"
"dock.motion.drag.relax.duration" = "calc({effects.dock-organic-drag.relax_duration_ms} * 1ms)"
"dock.motion.drag.relax.easing" = "ease"
"dock.motion.drag.pop.duration" = "calc({effects.dock-organic-drag.neighbor_pop_duration_ms} * 1ms)"
"dock.motion.drag.pop.easing" = "cubic-bezier(.34, 1.56, .64, 1)"
"dock.motion.drag.group.dwell" = "calc({effects.dock-organic-drag.group_dwell_ms} * 1ms)"
"dock.motion.drag.group.scale" = "{effects.dock-organic-drag.group_container_scale}"
"dock.motion.drag.group.duration" = "calc({effects.dock-organic-drag.group_duration_ms} * 1ms)"
"dock.motion.drag.group.easing" = "cubic-bezier(.2, 1.1, .3, 1)"
"#####;

    const DOCK_MAGNIFICATION: &str = "gloof-dock-magnification";
    const DOCK_ORGANIC_DRAG: &str = "gloof-dock-organic-drag";

    /// The wave at its defaults, as the generic `dock.motion.wave.*` hooks resolve it: the scale and
    /// the range.
    const WAVE_DEFAULTS: [f32; 2] = [2., 100.];

    /// The drag at its defaults, as the generic `dock.motion.drag.*` hooks resolve it: the lift, the
    /// rise, the spring, the damping, the tilt and its limit, the relax and the pop durations, the
    /// dwell, the scale and the duration of the grouping.
    const DRAG_DEFAULTS: [f32; 11] = [2., 12., 0.18, 0.8, 0.7, 20., 160., 340., 350., 1.15, 260.];

    /// Installs every current bundled Effect but Dock organic motion into `root`, as the previous
    /// version left them, and lists them as seeded in `state`.
    fn install_the_bundled_effects_but_organic_motion(root: &Path, state: &mut EffectLibraryState) {
        for source in BUNDLED_EFFECTS.iter().copied().filter(|source| {
            !source
                .manifest
                .contains(&format!("id = \"{BUNDLED_DOCK_ORGANIC_MOTION_ID}\""))
        }) {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        for (id, manifest) in [
            (DOCK_MAGNIFICATION, OLD_DOCK_MAGNIFICATION_MANIFEST),
            (DOCK_ORGANIC_DRAG, OLD_DOCK_ORGANIC_DRAG_MANIFEST),
        ] {
            let old = root.join(id);
            fs::create_dir_all(&old).unwrap();
            fs::write(old.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(id.to_owned());
        }
    }

    /// A library as the previous version left it: every current bundled Effect installed but Dock
    /// organic motion, and the two Effects it took over with their own packages, assigned as given
    /// (an Effect seeded and not assigned was turned off). Opened, it migrates.
    fn open_before_the_organic_motion_merge(
        name: &str,
        magnification: Option<EffectAssignment>,
        drag: Option<EffectAssignment>,
    ) -> (PathBuf, EffectRuntime) {
        let base = temp_root(name);
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        install_the_bundled_effects_but_organic_motion(&root, &mut state);
        state.effects.extend(magnification);
        state.effects.extend(drag);
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        (base, runtime)
    }

    fn organic_motion_of(runtime: &EffectRuntime) -> EffectAssignment {
        let assignments: Vec<_> = runtime
            .snapshot()
            .unwrap()
            .assignments
            .into_iter()
            .filter(|assignment| assignment.effect == BUNDLED_DOCK_ORGANIC_MOTION_ID)
            .collect();
        assert_eq!(
            assignments.len(),
            1,
            "one assignment of Dock organic motion"
        );
        assignments.into_iter().next().unwrap()
    }

    /// What the Dock `surface` shows of Dock organic motion: its two choices, the wave and the drag as
    /// the generic hooks resolve them; `None` while the Effect does not apply there.
    fn motion_of(
        runtime: &EffectRuntime,
        surface: &str,
    ) -> Option<(String, String, [f32; 2], [f32; 11])> {
        motion_in(runtime, surface, Some(theme_driven_off()))
    }

    /// [`motion_of`] drawn with `theme`: `None` is the registry's defaults, the Theme carrying the
    /// bundled Effects.
    fn motion_in(
        runtime: &EffectRuntime,
        surface: &str,
        theme: Option<&BTreeMap<String, String>>,
    ) -> Option<(String, String, [f32; 2], [f32; 11])> {
        use loof_style::Value;
        let sources = crate::style::Sources {
            theme,
            effects: Some(runtime),
        };
        let style = crate::style::surface_style(crate::style::Slice::Dock, &sources, &id(surface));
        let Value::MagnificationAnimation(magnification) =
            style.get("effects.dock-organic-motion.magnification")?
        else {
            panic!("not a magnification animation");
        };
        let Value::DragAnimation(drag) = style.get("effects.dock-organic-motion.drag")? else {
            panic!("not a drag animation");
        };
        let number = |id: &str| match style.get(id) {
            Some(Value::Number(value) | Value::Duration(value) | Value::Length(value)) => value,
            other => panic!("{id}: not a number: {other:?}"),
        };
        let name = |json: serde_json::Value| json.as_str().unwrap().to_owned();
        Some((
            name(serde_json::to_value(magnification).unwrap()),
            name(serde_json::to_value(drag).unwrap()),
            [
                number("dock.motion.wave.scale"),
                number("dock.motion.wave.range"),
            ],
            [
                number("dock.motion.drag.lift"),
                number("dock.motion.drag.rise"),
                number("dock.motion.drag.spring"),
                number("dock.motion.drag.damp"),
                number("dock.motion.drag.tilt"),
                number("dock.motion.drag.tilt-max"),
                number("dock.motion.drag.relax.duration"),
                number("dock.motion.drag.pop.duration"),
                number("dock.motion.drag.group.dwell"),
                number("dock.motion.drag.group.scale"),
                number("dock.motion.drag.group.duration"),
            ],
        ))
    }

    /// Neither the package, the id nor an assignment of the two retired Effects remains.
    fn nothing_is_left_of_the_two_retired_effects(base: &Path, runtime: &EffectRuntime) {
        let snapshot = runtime.snapshot().unwrap();
        let state = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        let css = runtime
            .effect_css(&id("dock-main"), Some(theme_driven_off()))
            .unwrap_or_default();
        for retired in [DOCK_MAGNIFICATION, DOCK_ORGANIC_DRAG] {
            assert!(!base.join("effects").join(retired).exists(), "{retired}");
            assert!(
                snapshot
                    .effects
                    .iter()
                    .all(|effect| effect.manifest.id != retired),
                "{retired}"
            );
            assert!(
                snapshot
                    .assignments
                    .iter()
                    .all(|assignment| assignment.effect != retired),
                "{retired}"
            );
            assert!(!state.contains(retired), "{state}");
            assert!(!css.contains(&retired.replace("gloof-", "")), "{css}");
        }
        assert!(
            snapshot.assignment_issues.is_empty(),
            "{:?}",
            snapshot.assignment_issues
        );
    }

    /// Both on every Dock at their defaults, the case of nearly every profile: the merged Effect is
    /// on with the defaults (no parameter stored), and the Dock moves as it did.
    #[test]
    fn dock_magnification_and_organic_drag_both_on_merge_into_the_defaults() {
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-defaults",
            Some(former(
                DOCK_MAGNIFICATION,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
            Some(former(
                DOCK_ORGANIC_DRAG,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        let merged = organic_motion_of(&runtime);
        assert!(merged.enabled && merged.scope == AssignmentScope::AllDocks);
        assert!(
            merged.parameters.is_empty() && merged.overrides.is_empty(),
            "{merged:?}"
        );
        for dock in ["dock-main", "dock-top"] {
            assert_eq!(
                motion_of(&runtime, dock).unwrap(),
                (
                    "wave".to_owned(),
                    "organic".to_owned(),
                    WAVE_DEFAULTS,
                    DRAG_DEFAULTS
                ),
                "{dock}"
            );
        }
        assert_eq!(motion_of(&runtime, "bar-main"), None);
        // The new package is installed, with both zones.
        let installed = runtime
            .snapshot()
            .unwrap()
            .effects
            .into_iter()
            .find(|effect| effect.manifest.id == BUNDLED_DOCK_ORGANIC_MOTION_ID)
            .unwrap();
        assert_eq!(installed.manifest.version, "1.1.0");
        assert!(installed.manifest.zones.contains("dock.icon.transform"));
        assert!(installed.manifest.zones.contains("dock.icon.drag"));
        assert!(installed.protected);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// What both Effects had customised is what the merged Effect has: the same values, the scale of
    /// the wave under `magnification_scale`, and only those stored.
    #[test]
    fn the_customised_settings_of_both_effects_carry_over() {
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-customised",
            Some(former(
                DOCK_MAGNIFICATION,
                true,
                AssignmentScope::AllDocks,
                &[
                    ("magnification", ParameterValue::Number(2.7)),
                    ("influence", word("180px")),
                ],
            )),
            Some(former(
                DOCK_ORGANIC_DRAG,
                true,
                AssignmentScope::AllDocks,
                &[
                    ("pickup_scale", ParameterValue::Number(2.5)),
                    ("rise", word("20px")),
                    ("spring", ParameterValue::Number(0.25)),
                    ("momentum", ParameterValue::Number(0.6)),
                    ("tilt", ParameterValue::Number(1.)),
                    ("tilt_limit", ParameterValue::Number(30.)),
                    ("relax_duration_ms", ParameterValue::Number(200.)),
                    ("neighbor_pop_duration_ms", ParameterValue::Number(400.)),
                    ("group_dwell_ms", ParameterValue::Number(500.)),
                    ("group_container_scale", ParameterValue::Number(1.3)),
                    ("group_duration_ms", ParameterValue::Number(300.)),
                ],
            )),
        );
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        let merged = organic_motion_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(merged.parameters.len(), 13, "{merged:?}");
        assert_eq!(
            merged.parameters["magnification_scale"],
            ParameterValue::Number(2.7)
        );
        assert_eq!(merged.parameters["influence"], word("180px"));
        assert_eq!(merged.parameters["rise"], word("20px"));
        assert!(!merged.parameters.contains_key("magnification"));
        assert!(!merged.parameters.contains_key("drag"));
        for dock in ["dock-main", "dock-top"] {
            assert_eq!(
                motion_of(&runtime, dock).unwrap(),
                (
                    "wave".to_owned(),
                    "organic".to_owned(),
                    [2.7, 180.],
                    [2.5, 20., 0.25, 0.6, 1., 30., 200., 400., 500., 1.3, 300.]
                ),
                "{dock}"
            );
        }
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock magnification off and Dock organic drag on: the merged Effect is on, the icons keep their
    /// size under the pointer (Magnification is `none`, its settings kept) and the drag is organic.
    #[test]
    fn a_dock_magnification_that_was_off_leaves_the_icons_their_size() {
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-magnification-off",
            Some(former(
                DOCK_MAGNIFICATION,
                false,
                AssignmentScope::AllDocks,
                &[("magnification", ParameterValue::Number(1.6))],
            )),
            Some(former(
                DOCK_ORGANIC_DRAG,
                true,
                AssignmentScope::AllDocks,
                &[("tilt", ParameterValue::Number(0.2))],
            )),
        );
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        let merged = organic_motion_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(merged.parameters["magnification"], word("none"));
        assert!(!merged.parameters.contains_key("drag"), "{merged:?}");
        assert_eq!(
            merged.parameters["magnification_scale"],
            ParameterValue::Number(1.6),
            "its settings were kept"
        );
        let (magnification, drag, wave, settings) = motion_of(&runtime, "dock-main").unwrap();
        assert_eq!((magnification.as_str(), drag.as_str()), ("none", "organic"));
        assert_eq!(wave[0], 1.6);
        assert_eq!(settings[4], 0.2);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock organic drag off and Dock magnification on: the icons follow the pointer directly.
    #[test]
    fn a_dock_organic_drag_that_was_off_leaves_the_drag_direct() {
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-drag-off",
            Some(former(
                DOCK_MAGNIFICATION,
                true,
                AssignmentScope::AllDocks,
                &[("influence", word("60px"))],
            )),
            Some(former(
                DOCK_ORGANIC_DRAG,
                false,
                AssignmentScope::AllDocks,
                &[("spring", ParameterValue::Number(0.4))],
            )),
        );
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        let merged = organic_motion_of(&runtime);
        assert!(merged.enabled);
        assert_eq!(merged.parameters["drag"], word("none"));
        assert!(!merged.parameters.contains_key("magnification"));
        let (magnification, drag, wave, settings) = motion_of(&runtime, "dock-main").unwrap();
        assert_eq!((magnification.as_str(), drag.as_str()), ("wave", "none"));
        assert_eq!(wave, [2., 60.]);
        assert_eq!(settings[2], 0.4, "its settings were kept");
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Both off: still off, and the choices of both wait for the day it is turned on.
    #[test]
    fn two_effects_that_were_off_stay_off_and_keep_their_choices() {
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-both-off",
            Some(former(
                DOCK_MAGNIFICATION,
                false,
                AssignmentScope::AllDocks,
                &[("magnification", ParameterValue::Number(1.4))],
            )),
            Some(former(
                DOCK_ORGANIC_DRAG,
                false,
                AssignmentScope::AllDocks,
                &[("rise", word("5px"))],
            )),
        );
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        let merged = organic_motion_of(&runtime);
        assert!(!merged.enabled);
        assert_eq!(
            merged.parameters["magnification_scale"],
            ParameterValue::Number(1.4)
        );
        assert_eq!(merged.parameters["rise"], word("5px"));
        assert!(
            !merged.parameters.contains_key("magnification"),
            "{merged:?}"
        );
        assert!(!merged.parameters.contains_key("drag"), "{merged:?}");
        assert_eq!(motion_of(&runtime, "dock-main"), None);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Two Effects that were seeded and turned off without a trace (an Effect turned off at its
    /// defaults has no assignment left) stay off too: the merge does not turn them on.
    #[test]
    fn two_effects_turned_off_at_their_defaults_stay_off() {
        let (base, runtime) = open_before_the_organic_motion_merge("motion-unassigned", None, None);
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        let merged = organic_motion_of(&runtime);
        assert!(!merged.enabled);
        assert!(merged.parameters.is_empty(), "{merged:?}");
        assert_eq!(motion_of(&runtime, "dock-main"), None);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();

        // One of them on, the other turned off at its defaults: only that one plays.
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-one-unassigned",
            None,
            Some(former(
                DOCK_ORGANIC_DRAG,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        let (magnification, drag, ..) = motion_of(&runtime, "dock-main").unwrap();
        assert_eq!((magnification.as_str(), drag.as_str()), ("none", "organic"));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Two scopes: the merged scope is the union, and a Dock where only one of the two Effects
    /// applied has the choice of the other `none`.
    #[test]
    fn a_dock_where_only_one_of_the_two_effects_applied_keeps_only_its_motion() {
        // Dock magnification on one Dock only.
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-scope-narrow",
            Some(former(
                DOCK_MAGNIFICATION,
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                &[],
            )),
            Some(former(
                DOCK_ORGANIC_DRAG,
                true,
                AssignmentScope::AllDocks,
                &[],
            )),
        );
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        assert_eq!(organic_motion_of(&runtime).scope, AssignmentScope::AllDocks);
        let main = motion_of(&runtime, "dock-main").unwrap();
        assert_eq!((main.0.as_str(), main.1.as_str()), ("wave", "organic"));
        let top = motion_of(&runtime, "dock-top").unwrap();
        assert_eq!((top.0.as_str(), top.1.as_str()), ("none", "organic"));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();

        // Dock organic drag on the other Dock only: the scope is the union of the two.
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-scope-union",
            Some(former(
                DOCK_MAGNIFICATION,
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-main")]),
                },
                &[],
            )),
            Some(former(
                DOCK_ORGANIC_DRAG,
                true,
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-top")]),
                },
                &[],
            )),
        );
        assert_eq!(
            organic_motion_of(&runtime).scope,
            AssignmentScope::Surfaces {
                ids: BTreeSet::from([id("dock-main"), id("dock-top")])
            }
        );
        let main = motion_of(&runtime, "dock-main").unwrap();
        assert_eq!((main.0.as_str(), main.1.as_str()), ("wave", "none"));
        let top = motion_of(&runtime, "dock-top").unwrap();
        assert_eq!((top.0.as_str(), top.1.as_str()), ("none", "organic"));
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The overrides of a Dock carry over to the merged Effect: Dock magnification's, its scale
    /// renamed, and Dock organic drag's; an Effect turned off on one Dock is `none` there.
    #[test]
    fn the_overrides_of_a_dock_carry_over_to_the_merged_effect() {
        let mut magnification = former(
            DOCK_MAGNIFICATION,
            true,
            AssignmentScope::AllDocks,
            &[("influence", word("140px"))],
        );
        magnification.overrides.insert(
            id("dock-main"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([(
                    "magnification".to_owned(),
                    ParameterValue::Number(1.5),
                )]),
            },
        );
        magnification.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        let mut drag = former(DOCK_ORGANIC_DRAG, true, AssignmentScope::AllDocks, &[]);
        drag.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("rise".to_owned(), word("30px"))]),
            },
        );
        drag.overrides.insert(
            id("dock-main"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-overrides",
            Some(magnification),
            Some(drag),
        );
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        let main = motion_of(&runtime, "dock-main").unwrap();
        assert_eq!((main.0.as_str(), main.1.as_str()), ("wave", "none"));
        assert_eq!(main.2, [1.5, 140.]);
        let top = motion_of(&runtime, "dock-top").unwrap();
        assert_eq!((top.0.as_str(), top.1.as_str()), ("none", "organic"));
        assert_eq!(top.3[1], 30.);
        let overrides = organic_motion_of(&runtime).overrides;
        assert_eq!(
            overrides[&id("dock-main")].parameters["magnification_scale"],
            ParameterValue::Number(1.5)
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile of a release that had seeded Dock magnification but not Dock organic drag yet
    /// adopts the drag as any new Effect, on, and keeps its wave as it was.
    #[test]
    fn a_profile_that_never_had_dock_organic_drag_adopts_it_on() {
        let base = temp_root("motion-adopts");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        install_the_bundled_effects_but_organic_motion(&root, &mut state);
        // The drag was never seeded: its package and its id are not there.
        fs::remove_dir_all(root.join(DOCK_ORGANIC_DRAG)).unwrap();
        state.bundled_effects.remove(DOCK_ORGANIC_DRAG);
        state.effects.push(former(
            DOCK_MAGNIFICATION,
            true,
            AssignmentScope::AllDocks,
            &[("magnification", ParameterValue::Number(1.8))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        assert!(organic_motion_of(&runtime).enabled);
        let (magnification, drag, wave, settings) = motion_of(&runtime, "dock-main").unwrap();
        assert_eq!((magnification.as_str(), drag.as_str()), ("wave", "organic"));
        assert_eq!(wave[0], 1.8);
        assert_eq!(settings, DRAG_DEFAULTS);
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile that had neither Effect (a library that seeded neither) gets Dock organic motion
    /// as any new bundled Effect: on, on every Dock, at its defaults.
    #[test]
    fn a_profile_that_had_neither_gets_dock_organic_motion_as_any_new_effect() {
        let base = temp_root("motion-neither");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        install_the_bundled_effects_but_organic_motion(&root, &mut state);
        for retired in [DOCK_MAGNIFICATION, DOCK_ORGANIC_DRAG] {
            fs::remove_dir_all(root.join(retired)).unwrap();
            state.bundled_effects.remove(retired);
        }
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        // No assignment: the Theme carries it, on at its defaults.
        assert!(
            runtime
                .snapshot()
                .unwrap()
                .assignments
                .iter()
                .all(|assignment| assignment.effect != BUNDLED_DOCK_ORGANIC_MOTION_ID)
        );
        assert_eq!(
            motion_in(&runtime, "dock-top", None).unwrap(),
            (
                "wave".to_owned(),
                "organic".to_owned(),
                WAVE_DEFAULTS,
                DRAG_DEFAULTS
            )
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// The merge happens once: opened again, the library does not move, and the old ids are not back.
    #[test]
    fn the_organic_motion_merge_is_done_once_and_a_second_start_changes_nothing() {
        let (base, runtime) = open_before_the_organic_motion_merge(
            "motion-once",
            Some(former(
                DOCK_MAGNIFICATION,
                true,
                AssignmentScope::AllDocks,
                &[("magnification", ParameterValue::Number(2.2))],
            )),
            Some(former(
                DOCK_ORGANIC_DRAG,
                false,
                AssignmentScope::AllDocks,
                &[("spring", ParameterValue::Number(0.3))],
            )),
        );
        let first = organic_motion_of(&runtime);
        let state = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        drop(runtime);
        let reopened = EffectRuntime::open_or_create(base.join("effects"), surfaces()).unwrap();
        assert_eq!(organic_motion_of(&reopened), first);
        assert_eq!(
            fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap(),
            state
        );
        nothing_is_left_of_the_two_retired_effects(&base, &reopened);
        // The user chooses the organic drag again from the merged Effect: it is a choice like the
        // others.
        let snapshot = reopened.snapshot().unwrap();
        let mut assignments = snapshot.assignments.clone();
        assignments
            .iter_mut()
            .find(|assignment| assignment.effect == BUNDLED_DOCK_ORGANIC_MOTION_ID)
            .unwrap()
            .parameters
            .insert("drag".to_owned(), word("organic"));
        reopened
            .save_draft(&EffectDraft {
                expected_revision: snapshot.revision,
                assignments,
                imports: Vec::new(),
                deletions: Vec::new(),
            })
            .unwrap();
        let (_, drag, _, settings) = motion_of(&reopened, "dock-main").unwrap();
        assert_eq!(drag, "organic");
        assert_eq!(settings[2], 0.3);
        drop(reopened);
        fs::remove_dir_all(base).unwrap();
    }

    /// An Effect a user imported or duplicated from one of the two keeps being what it is: its package,
    /// its id and its assignment are not touched by the merge.
    #[test]
    fn a_user_duplicate_of_dock_magnification_is_left_alone() {
        let base = temp_root("motion-duplicate");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        install_the_bundled_effects_but_organic_motion(&root, &mut state);
        // A duplicate of Dock magnification: its own id, never seeded by the library.
        let duplicate = OLD_DOCK_MAGNIFICATION_MANIFEST
            .replace("id = \"gloof-dock-magnification\"", "id = \"big-zoom\"")
            .replace("name = \"Dock magnification\"", "name = \"Big Zoom\"")
            .replace("{effects.dock-magnification.", "{effects.big-zoom.");
        fs::create_dir_all(root.join("big-zoom")).unwrap();
        fs::write(root.join("big-zoom").join(MANIFEST_FILE), &duplicate).unwrap();
        let mut kept = former(
            "big-zoom",
            false,
            AssignmentScope::AllDocks,
            &[("magnification", ParameterValue::Number(2.9))],
        );
        kept.overrides.insert(
            id("dock-top"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        state.effects.push(kept.clone());
        state.effects.push(former(
            DOCK_MAGNIFICATION,
            true,
            AssignmentScope::AllDocks,
            &[],
        ));
        state.effects.push(former(
            DOCK_ORGANIC_DRAG,
            true,
            AssignmentScope::AllDocks,
            &[],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        nothing_is_left_of_the_two_retired_effects(&base, &runtime);
        let snapshot = runtime.snapshot().unwrap();
        assert!(
            snapshot
                .effects
                .iter()
                .any(|effect| effect.manifest.id == "big-zoom" && !effect.protected)
        );
        let after = snapshot
            .assignments
            .iter()
            .find(|assignment| assignment.effect == "big-zoom")
            .unwrap();
        assert_eq!(after, &kept);
        assert_eq!(
            fs::read_to_string(root.join("big-zoom").join(MANIFEST_FILE)).unwrap(),
            duplicate
        );
        drop(runtime);
        fs::remove_dir_all(base).unwrap();
    }

    /// Dock organic motion owns both zones, and no other bundled Effect does.
    #[test]
    fn dock_organic_motion_owns_the_transform_and_the_drag_zones_alone() {
        for zone in ["dock.icon.transform", "dock.icon.drag"] {
            let owners: Vec<String> = BUNDLED_EFFECTS
                .iter()
                .map(|source| decode_import(&bundled_import(*source)).unwrap().manifest)
                .filter(|manifest| manifest.zones.contains(zone))
                .map(|manifest| manifest.id)
                .collect();
            assert_eq!(owners, [BUNDLED_DOCK_ORGANIC_MOTION_ID], "{zone}");
        }
    }

    /// The background that follows the magnified icons was Dock magnification's from its
    /// 1.1.0: what a profile had set of it carries over, as the scale and the influence do.
    #[test]
    fn the_merge_keeps_the_background_that_follows_the_magnified_icons() {
        let manifest = bundled_manifest(BUNDLED_DOCK_ORGANIC_MOTION_ID).unwrap();
        let magnification = BTreeMap::from([
            (
                "magnification_scale".to_owned(),
                ParameterValue::Number(2.15),
            ),
            ("edge_follow".to_owned(), ParameterValue::Boolean(false)),
            (
                "edge_margin".to_owned(),
                ParameterValue::Text("15px".to_owned()),
            ),
            ("edge_smoothness".to_owned(), ParameterValue::Number(0.65)),
        ]);
        let merged = merged_organic_motion_parameters(
            &manifest,
            &magnification,
            &BTreeMap::new(),
            true,
            true,
        );
        assert_eq!(merged["magnification_scale"], ParameterValue::Number(2.15));
        assert_eq!(merged["edge_follow"], ParameterValue::Boolean(false));
        assert_eq!(
            merged["edge_margin"],
            ParameterValue::Text("15px".to_owned())
        );
        assert_eq!(merged["edge_smoothness"], ParameterValue::Number(0.65));
    }

    /// The merged package has everything the two shipped ones had: every parameter with its kind,
    /// default and bounds (the scale of the wave renamed), and every `[values]` entry (the placeholders
    /// of the two Effects renamed to the one that took them over).
    #[test]
    fn the_merged_package_keeps_everything_the_two_shipped_packages_had() {
        let merged = bundled_manifest(BUNDLED_DOCK_ORGANIC_MOTION_ID).unwrap();
        let old = |text: &str| toml::from_str::<EffectManifest>(text).unwrap();
        let (magnification, drag) = (
            old(OLD_DOCK_MAGNIFICATION_MANIFEST),
            old(OLD_DOCK_ORGANIC_DRAG_MANIFEST),
        );
        assert_eq!(
            (magnification.version.as_str(), drag.version.as_str()),
            ("1.0.0", "1.0.0")
        );
        assert_eq!(merged.name, "Dock organic motion");
        // 1.1.0: the background that follows the magnified icons came with it.
        assert_eq!(merged.version, "1.1.0");
        assert_eq!(merged.targets, BTreeSet::from([EffectTarget::Dock]));
        assert_eq!(
            merged.zones,
            magnification
                .zones
                .iter()
                .chain(&drag.zones)
                .cloned()
                .collect::<BTreeSet<_>>()
        );
        for (name, spec) in &magnification.parameters {
            let renamed = if name == "magnification" {
                "magnification_scale"
            } else {
                name
            };
            assert_eq!(merged.parameters[renamed], *spec, "{name}");
        }
        for (name, spec) in &drag.parameters {
            assert_eq!(merged.parameters[name], *spec, "{name}");
        }
        // The two choices, the three settings of the background that follows the magnified icons
        // (which Dock magnification 1.1.0 had under `follow`, `margin`, `smoothness`), and
        // nothing else.
        for edge in ["edge_follow", "edge_margin", "edge_smoothness"] {
            assert!(merged.parameters.contains_key(edge), "{edge}");
        }
        assert_eq!(
            merged.parameters.len(),
            magnification.parameters.len() + drag.parameters.len() + 2 + 3
        );
        assert_eq!(merged.parameters["magnification"].default, word("wave"));
        assert_eq!(
            merged.parameters["magnification"].values,
            ["wave", "none"].map(str::to_owned)
        );
        assert_eq!(merged.parameters["magnification"].labels["wave"], "Wave");
        assert_eq!(merged.parameters["drag"].default, word("organic"));
        assert_eq!(
            merged.parameters["drag"].values,
            ["organic", "none"].map(str::to_owned)
        );
        assert_eq!(merged.parameters["drag"].labels["organic"], "Organic");
        for (retired, text) in [(&magnification, "magnification"), (&drag, "drag")] {
            for (target, expression) in &retired.values {
                let expected = expression
                    .replace(
                        "{effects.dock-magnification.magnification}",
                        "{effects.dock-organic-motion.magnification_scale}",
                    )
                    .replace("dock-magnification.", "dock-organic-motion.")
                    .replace("dock-organic-drag.", "dock-organic-motion.");
                assert_eq!(
                    merged.values.get(target),
                    Some(&expected),
                    "{text}: {target}"
                );
            }
        }
        assert_eq!(
            merged.values.len(),
            magnification.values.len() + drag.values.len() + 2 + 3
        );
    }

    /// Every `[values]` entry of the merged package targets a registry id, every placeholder is one of
    /// its parameters, and every parameter has its own registry id under the Effect's namespace (the
    /// old `effects.dock-magnification.*` and `effects.dock-organic-drag.*` ones are gone).
    #[test]
    fn the_organic_motion_values_and_parameters_exist_in_the_registry() {
        let manifest = bundled_manifest(BUNDLED_DOCK_ORGANIC_MOTION_ID).unwrap();
        for (target, expression) in &manifest.values {
            assert!(
                crate::theme_keys::css_name_for_id(target).is_some(),
                "{target}"
            );
            for placeholder in values_placeholders(expression) {
                let parameter = placeholder
                    .strip_prefix("effects.dock-organic-motion.")
                    .unwrap_or_else(|| panic!("{placeholder}"));
                assert!(manifest.parameters.contains_key(parameter), "{parameter}");
            }
        }
        for target in [
            "effects.dock-organic-motion.magnification",
            "effects.dock-organic-motion.drag",
            "dock.motion.wave.scale",
            "dock.motion.wave.range",
            "dock.motion.drag.organic-enabled",
            "dock.motion.drag.lift",
            "dock.motion.drag.group.easing",
        ] {
            assert!(manifest.values.contains_key(target), "{target}");
        }
        for name in manifest.parameters.keys() {
            let registry_id = format!("effects.dock-organic-motion.{}", name.replace('_', "-"));
            assert!(
                crate::theme_keys::css_name_for_id(&registry_id).is_some(),
                "{registry_id}"
            );
        }
        for retired in [
            "effects.dock-magnification.magnification",
            "effects.dock-magnification.influence",
            "effects.dock-organic-drag.pickup-scale",
        ] {
            assert!(crate::theme_keys::css_name_for_id(retired).is_none());
        }
    }

    // --- Popup motion: how the popup surfaces enter and leave ---

    use loof_style::popup_motion::PresentationKind;
    use loof_style::popup_score::{Origin, Score, Span};

    fn motion_runtime(label: &str) -> (EffectRuntime, PathBuf) {
        let base = temp_root(label);
        let runtime = EffectRuntime::open_or_create(base.join("effects"), surfaces()).unwrap();
        (runtime, base)
    }

    fn motion_assignment(
        scope: AssignmentScope,
        parameters: &[(&str, ParameterValue)],
    ) -> EffectAssignment {
        EffectAssignment {
            effect: BUNDLED_SURFACE_MOTION_ID.to_owned(),
            enabled: true,
            scope,
            parameters: parameters
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        }
    }

    fn save_assignments(
        runtime: &EffectRuntime,
        assignments: Vec<EffectAssignment>,
    ) -> Result<EffectSnapshot, EffectError> {
        runtime.save_draft(&EffectDraft {
            expected_revision: runtime.snapshot().unwrap().revision,
            assignments,
            imports: Vec::new(),
            deletions: Vec::new(),
        })
    }

    fn presentations(kinds: &[PresentationKind]) -> AssignmentScope {
        AssignmentScope::Presentations {
            kinds: kinds.iter().copied().collect(),
        }
    }

    /// What the host reads of the popup surface for one Presentation.
    fn popup_motion(runtime: &EffectRuntime, kind: PresentationKind) -> Option<Score> {
        popup_motion_in(runtime, kind, Some(theme_driven_off()))
    }

    /// [`popup_motion`] drawn with `theme`: `None` is the registry's defaults.
    fn popup_motion_in(
        runtime: &EffectRuntime,
        kind: PresentationKind,
        theme: Option<&BTreeMap<String, String>>,
    ) -> Option<Score> {
        let sources = crate::style::Sources {
            theme,
            effects: Some(runtime),
        };
        let style = crate::style::surface_style(
            crate::style::Slice::Popup,
            &sources,
            &SurfaceId::internal_popup(),
        );
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        Score::from_style(&style, kind)
    }

    fn text(value: &str) -> ParameterValue {
        ParameterValue::Text(value.to_owned())
    }

    /// Does `effect` apply to `surface`, whatever it is (the popups' own included)?
    fn is_applied_on(runtime: &EffectRuntime, surface: &SurfaceId, effect: &str) -> bool {
        let Some(kind) = runtime.surface_kind(surface) else {
            return false;
        };
        let catalog = runtime.catalog.read().unwrap();
        resolve_effects(&catalog, surface, kind, Some(theme_driven_off()))
            .iter()
            .any(|resolved| resolved.effect.manifest.id == effect)
    }

    #[test]
    fn surface_motion_starts_on_every_presentation_at_its_defaults() {
        let (runtime, base) = motion_runtime("surface-motion-default");
        let snapshot = runtime.snapshot().unwrap();
        // No assignment: the Theme carries it, on every popup at its defaults.
        assert!(
            snapshot
                .assignments
                .iter()
                .all(|assignment| assignment.effect != BUNDLED_SURFACE_MOTION_ID)
        );
        let entry = snapshot
            .effects
            .iter()
            .find(|effect| effect.manifest.id == BUNDLED_SURFACE_MOTION_ID)
            .unwrap();
        assert!(entry.protected && !entry.deletable);
        assert_eq!(entry.manifest.name, "Popup motion");
        assert_eq!(
            entry.manifest.targets,
            BTreeSet::from([EffectTarget::Surfaces])
        );
        assert!(snapshot.assignment_issues.is_empty());
        // The popup is not a surface Settings lists.
        assert!(
            snapshot
                .surfaces
                .iter()
                .all(|surface| surface.id != SurfaceId::internal_popup())
        );
        for kind in PresentationKind::ALL {
            assert_eq!(
                popup_motion_in(&runtime, kind, None),
                Some(Score::DEFAULT),
                "{kind:?} keeps the motion the Theme gave it"
            );
        }
        // Bars and Docks are no business of an Effect on the popups.
        let applied_in = |surface: &SurfaceId| {
            let kind = runtime.surface_kind(surface).unwrap();
            let catalog = runtime.catalog.read().unwrap();
            resolve_effects(&catalog, surface, kind, None)
                .iter()
                .any(|resolved| resolved.effect.manifest.id == BUNDLED_SURFACE_MOTION_ID)
        };
        assert!(!applied_in(&id("dock-main")));
        assert!(!applied_in(&id("bar-main")));
        assert!(applied_in(&SurfaceId::internal_popup()));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn applies_to_chooses_which_presentations_move() {
        let (runtime, base) = motion_runtime("surface-motion-applies");
        save_assignments(
            &runtime,
            vec![motion_assignment(
                presentations(&[PresentationKind::Panel, PresentationKind::Overlay]),
                &[],
            )],
        )
        .unwrap();
        assert_eq!(popup_motion(&runtime, PresentationKind::Flyout), None);
        assert_eq!(
            popup_motion(&runtime, PresentationKind::Panel),
            Some(Score::DEFAULT)
        );
        assert_eq!(
            popup_motion(&runtime, PresentationKind::Overlay),
            Some(Score::DEFAULT)
        );
        // No Presentation at all is a valid choice: everything appears and leaves at once.
        let snapshot =
            save_assignments(&runtime, vec![motion_assignment(presentations(&[]), &[])]).unwrap();
        assert!(snapshot.assignment_issues.is_empty());
        for kind in PresentationKind::ALL {
            assert_eq!(popup_motion(&runtime, kind), None);
        }
        // The choice is stored as a scope of its own.
        let stored = fs::read_to_string(base.join("effects").join(STATE_FILE)).unwrap();
        assert!(stored.contains("kind = \"presentations\""), "{stored}");
        assert!(stored.contains("kinds = []"), "{stored}");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn the_settings_of_surface_motion_reach_the_popups() {
        let (runtime, base) = motion_runtime("surface-motion-values");
        save_assignments(
            &runtime,
            vec![motion_assignment(
                presentations(&[PresentationKind::Flyout]),
                &[
                    ("zoom-from", ParameterValue::Number(0.)),
                    ("slide", ParameterValue::Boolean(true)),
                    ("slide-distance", text("60px")),
                    ("slide-start", ParameterValue::Number(0.2)),
                    ("slide-curve-x1", ParameterValue::Number(0.7)),
                    ("fade", ParameterValue::Boolean(false)),
                    ("bounce", ParameterValue::Boolean(true)),
                    ("bounce-overshoot", ParameterValue::Number(4.)),
                    ("origin", text("cursor")),
                    ("enter-duration", ParameterValue::Number(250.)),
                    ("exit-mirror", ParameterValue::Boolean(false)),
                    ("exit-zoom-from", ParameterValue::Number(0.9)),
                    ("exit-fade-curve-x1", ParameterValue::Number(0.3)),
                    ("exit-fade-curve-y1", ParameterValue::Number(-0.5)),
                    ("exit-fade-curve-x2", ParameterValue::Number(0.6)),
                    ("exit-fade-curve-y2", ParameterValue::Number(1.5)),
                    ("exit-tilt", ParameterValue::Boolean(true)),
                    ("exit-tilt-x", ParameterValue::Number(-30.)),
                    ("exit-duration", ParameterValue::Number(90.)),
                ],
            )],
        )
        .unwrap();
        let score = popup_motion(&runtime, PresentationKind::Flyout).unwrap();
        let enter = score.enter;
        assert_eq!((enter.zoom.on, enter.zoom_from), (true, 0.));
        assert_eq!(enter.slide, Span::over(0.2, 1., [0.7, 0.8, 0.2, 1.]));
        assert_eq!(enter.slide_distance, 60.);
        assert!(!enter.fade.on);
        assert_eq!((enter.bounce.on, enter.bounce_overshoot), (true, 4.));
        assert_eq!(score.origin, Origin::Cursor);
        assert_eq!(score.enter_ms, 250.);
        let exit = score.exit.expect("an exit of its own");
        assert_eq!((exit.zoom.on, exit.zoom_from), (true, 0.9));
        assert_eq!(exit.fade.curve, [0.3, -0.5, 0.6, 1.5]);
        assert_eq!((exit.tilt.on, exit.deform.tilt_x), (true, -30.));
        assert_eq!(score.exit_ms, 90.);
        // A value outside the Effect's bounds, a keyword it has not or a step it does not respect
        // is refused at save, like any other parameter; so is a parameter of version 1 or 2.
        for (name, value) in [
            ("enter-duration", ParameterValue::Number(5_000.)),
            ("enter-duration", ParameterValue::Number(185.)),
            ("enter", text("slide")),
            ("exit", text("reverse")),
            ("enter-easing", text("emphasized")),
            ("origin", text("nearest-edge")),
            ("slide-distance", text("33px")),
            ("zoom-from", ParameterValue::Number(1.5)),
            ("bounce-overshoot", ParameterValue::Number(11.)),
            ("fade", text("yes")),
            ("zoom-curve-x1", ParameterValue::Number(1.5)),
            ("zoom-curve-y2", ParameterValue::Number(2.5)),
            ("enter-scale", ParameterValue::Number(0.5)),
        ] {
            assert!(
                save_assignments(
                    &runtime,
                    vec![motion_assignment(
                        AssignmentScope::all_presentations(),
                        &[(name, value.clone())]
                    )]
                )
                .is_err(),
                "{name} = {value:?}"
            );
        }
        // A scale of 0 is a value: the zoom starts from a point.
        save_assignments(
            &runtime,
            vec![motion_assignment(
                AssignmentScope::all_presentations(),
                &[("zoom-from", ParameterValue::Number(0.))],
            )],
        )
        .unwrap();
        fs::remove_dir_all(base).unwrap();
    }

    /// The live preview of Settings (`settings.effects.preview`) reaches the popups: while it lasts, the
    /// Popup slice (what the PopupHost reads) carries the draft's tokens, its Applies to included, and
    /// the saved ones come back when it ends. Nothing is written.
    #[test]
    fn the_preview_of_surface_motion_reaches_the_popup_slice_and_ends_with_the_saved_one() {
        let (runtime, base) = motion_runtime("surface-motion-preview");
        // An assignment as a profile from before the settings of Effects moved to the Themes kept it.
        save_assignments(
            &runtime,
            vec![motion_assignment(AssignmentScope::all_presentations(), &[])],
        )
        .unwrap();
        assert_eq!(
            popup_motion(&runtime, PresentationKind::Flyout),
            Some(Score::DEFAULT)
        );
        let draft = EffectPreviewDraft {
            assignments: vec![motion_assignment(
                presentations(&[PresentationKind::Flyout, PresentationKind::Overlay]),
                &[
                    ("slide-distance", text("60px")),
                    ("enter-duration", ParameterValue::Number(250.)),
                    ("exit-mirror", ParameterValue::Boolean(false)),
                    ("exit-zoom", ParameterValue::Boolean(false)),
                    ("exit-fade", ParameterValue::Boolean(false)),
                ],
            )],
            imports: Vec::new(),
            deletions: Vec::new(),
        };
        runtime.begin_preview(7, &draft).unwrap();
        let flyout = popup_motion(&runtime, PresentationKind::Flyout).expect("applies");
        assert_eq!(flyout.enter.slide_distance, 60.);
        assert_eq!(flyout.enter_ms, 250.);
        assert!(!flyout.exits());
        assert_eq!(
            popup_motion(&runtime, PresentationKind::Panel),
            None,
            "the Panels were left out of Applies to in the draft"
        );
        assert!(popup_motion(&runtime, PresentationKind::Overlay).is_some());
        // A preview that turns the Effect off stills every popup.
        let mut off = motion_assignment(AssignmentScope::all_presentations(), &[]);
        off.enabled = false;
        runtime
            .begin_preview(
                7,
                &EffectPreviewDraft {
                    assignments: vec![off],
                    imports: Vec::new(),
                    deletions: Vec::new(),
                },
            )
            .unwrap();
        for kind in PresentationKind::ALL {
            assert_eq!(popup_motion(&runtime, kind), None);
        }
        // The end brings the saved state back, written by nobody in between.
        assert!(runtime.end_preview(7));
        for kind in PresentationKind::ALL {
            assert_eq!(popup_motion(&runtime, kind), Some(Score::DEFAULT));
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn an_off_surface_motion_leaves_the_popups_still() {
        let (runtime, base) = motion_runtime("surface-motion-off");
        let mut off = motion_assignment(AssignmentScope::all_presentations(), &[]);
        off.enabled = false;
        save_assignments(&runtime, vec![off]).unwrap();
        assert_eq!(
            runtime.effect_css(&SurfaceId::internal_popup(), Some(theme_driven_off())),
            None
        );
        for kind in PresentationKind::ALL {
            assert_eq!(popup_motion(&runtime, kind), None);
        }
        // Nothing declared, and the Theme's slice never knew those ids.
        let sources = crate::style::Sources {
            theme: Some(theme_driven_off()),
            effects: Some(&runtime),
        };
        let style = crate::style::surface_style(
            crate::style::Slice::Popup,
            &sources,
            &SurfaceId::internal_popup(),
        );
        assert!(
            loof_style::popup::motion_tokens()
                .iter()
                .all(|token| style.get(token.id).is_none())
        );
        fs::remove_dir_all(base).unwrap();
    }

    /// The target and the scope go together: the popup surfaces take `presentations` and nothing
    /// else, and `presentations` takes no other Effect nor an override.
    #[test]
    fn presentations_scope_and_surfaces_target_agree() {
        let (runtime, base) = motion_runtime("surface-motion-scopes");
        for scope in [
            AssignmentScope::AllBars,
            AssignmentScope::AllDocks,
            AssignmentScope::AllSurfaces,
            AssignmentScope::AllNotificationPanels,
            AssignmentScope::Surfaces {
                ids: BTreeSet::from([id("dock-main")]),
            },
            AssignmentScope::Surfaces {
                ids: BTreeSet::from([SurfaceId::internal_popup()]),
            },
        ] {
            let error = save_assignments(&runtime, vec![motion_assignment(scope.clone(), &[])])
                .expect_err(&format!("{scope:?}"))
                .to_string();
            assert!(!error.is_empty(), "{scope:?}");
        }
        // The other way: an Effect on the Docks cannot take the Presentations.
        let magnification = EffectAssignment {
            effect: BUNDLED_DOCK_ORGANIC_MOTION_ID.to_owned(),
            enabled: true,
            scope: AssignmentScope::all_presentations(),
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        };
        let error = save_assignments(&runtime, vec![magnification])
            .unwrap_err()
            .to_string();
        assert!(error.contains("cannot target"), "{error}");
        // The popups are one surface: no override of it.
        let mut overridden = motion_assignment(AssignmentScope::all_presentations(), &[]);
        overridden.overrides.insert(
            SurfaceId::internal_popup(),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        );
        assert!(save_assignments(&runtime, vec![overridden]).is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_presentations_scope_is_read_from_and_written_to_toml() {
        let assignment: EffectAssignment = toml::from_str(
            "effect = \"gloof-surface-motion\"
scope = { kind = \"presentations\", kinds = [\"overlay\", \"flyout\"] }
",
        )
        .unwrap();
        assert_eq!(
            assignment.scope,
            presentations(&[PresentationKind::Flyout, PresentationKind::Overlay])
        );
        let written = toml::to_string(&assignment).unwrap();
        assert!(written.contains("kind = \"presentations\""), "{written}");
        assert!(
            written.contains("kinds = [\"flyout\", \"overlay\"]"),
            "{written}"
        );
        assert_eq!(
            toml::from_str::<EffectAssignment>(&written).unwrap(),
            assignment
        );
        // An older core's snapshot knows nothing else of it, and a target unknown to it is refused.
        assert!(
            toml::from_str::<EffectAssignment>(
                "effect = \"x\"\nscope = { kind = \"presentations\", kinds = [\"toast\"] }\n"
            )
            .is_err()
        );
        let target: EffectTarget = serde_json::from_str("\"surfaces\"").unwrap();
        assert_eq!(target, EffectTarget::Surfaces);
        assert_eq!(
            serde_json::to_string(&EffectTarget::NotificationPanel).unwrap(),
            "\"notification_panel\""
        );
    }

    /// Two Effects cannot own how the popups enter: the second, by id, is left out.
    #[test]
    fn two_effects_on_the_same_motion_zone_conflict() {
        let base = temp_root("surface-motion-conflict");
        let root = base.join("effects");
        install_effect(
            &root,
            "zz-other-motion",
            "surfaces.motion.enter",
            "\"surfaces\"",
            "",
        );
        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let other = EffectAssignment {
            effect: "zz-other-motion".to_owned(),
            enabled: true,
            scope: AssignmentScope::all_presentations(),
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presentations: BTreeSet::new(),
        };
        let error = save_assignments(
            &runtime,
            vec![
                motion_assignment(AssignmentScope::all_presentations(), &[]),
                other.clone(),
            ],
        )
        .unwrap_err();
        let EffectError::Conflict(conflicts) = error else {
            panic!("expected a conflict, got {error}");
        };
        // One conflict for each kind of popup the two share: the zone is owned kind by kind.
        assert_eq!(
            conflicts
                .iter()
                .map(|conflict| conflict.presentation)
                .collect::<Vec<_>>(),
            PresentationKind::ALL.map(Some)
        );
        for conflict in &conflicts {
            assert_eq!(conflict.zone, "surfaces.motion.enter");
            assert_eq!(conflict.surface, SurfaceId::internal_popup());
            assert_eq!(conflict.second_effect, "zz-other-motion");
        }
        // Alone, it takes the Presentations like any other Effect on `surfaces`; the motion of
        // the Theme yields it the zone.
        save_assignments(&runtime, vec![other]).unwrap();
        assert!(is_applied_on(
            &runtime,
            &SurfaceId::internal_popup(),
            "zz-other-motion"
        ));
        let popup = SurfaceId::internal_popup();
        let kind = runtime.surface_kind(&popup).unwrap();
        let catalog = runtime.catalog.read().unwrap();
        let (_, conflicts) = surface_effects(&catalog, &popup, kind, None);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        drop(catalog);
        fs::remove_dir_all(base).unwrap();
    }

    // ── Liquid on the popup surfaces ──

    use loof_style::popup_body::PopupLiquid;

    fn liquid_assignment(
        scope: AssignmentScope,
        popups: &[PresentationKind],
        parameters: &[(&str, ParameterValue)],
    ) -> EffectAssignment {
        EffectAssignment {
            effect: BUNDLED_LIQUID_ID.to_owned(),
            enabled: true,
            scope,
            parameters: parameters
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
            overrides: BTreeMap::new(),
            presentations: popups.iter().copied().collect(),
        }
    }

    fn no_dock() -> AssignmentScope {
        AssignmentScope::Surfaces {
            ids: BTreeSet::new(),
        }
    }

    /// What the host reads of the popup surface for one Presentation: the liquid it is made of.
    fn popup_liquid(runtime: &EffectRuntime, kind: PresentationKind) -> Option<PopupLiquid> {
        let sources = crate::style::Sources {
            theme: Some(theme_driven_off()),
            effects: Some(runtime),
        };
        let style = crate::style::surface_style(
            crate::style::Slice::Popup,
            &sources,
            &SurfaceId::internal_popup(),
        );
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        PopupLiquid::from_style(&style, kind)
    }

    /// The liquid a Dock reads: on or off.
    fn dock_liquid(runtime: &EffectRuntime, dock: &str) -> bool {
        let sources = crate::style::Sources {
            theme: Some(theme_driven_off()),
            effects: Some(runtime),
        };
        let style = crate::style::surface_style(crate::style::Slice::Dock, &sources, &id(dock));
        // A Dock is told the popup names of the Effect too and reads none of them.
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        style.get("dock.motion.liquid.enabled") == Some(loof_style::Value::Number(1.))
    }

    #[test]
    fn the_popup_surfaces_of_an_assignment_are_read_from_and_written_to_toml() {
        let assignment: EffectAssignment = toml::from_str(
            "effect = \"gloof-liquid\"
scope = { kind = \"all_docks\" }
presentations = [\"overlay\", \"flyout\"]
",
        )
        .unwrap();
        assert_eq!(assignment.scope, AssignmentScope::AllDocks);
        assert_eq!(
            assignment.presentations,
            BTreeSet::from([PresentationKind::Flyout, PresentationKind::Overlay])
        );
        let written = toml::to_string(&assignment).unwrap();
        assert!(
            written.contains("presentations = [\"flyout\", \"overlay\"]"),
            "{written}"
        );
        assert_eq!(
            toml::from_str::<EffectAssignment>(&written).unwrap(),
            assignment
        );
        // None is the default, and is not written: every other assignment reads and writes as before.
        let plain: EffectAssignment =
            toml::from_str("effect = \"gloof-liquid\"\nscope = { kind = \"all_docks\" }\n")
                .unwrap();
        assert!(plain.presentations.is_empty());
        assert!(!toml::to_string(&plain).unwrap().contains("presentations"));
        assert!(
            toml::from_str::<EffectAssignment>(
                "effect = \"x\"\nscope = { kind = \"all_docks\" }\npresentations = [\"toast\"]\n"
            )
            .is_err()
        );
    }

    #[test]
    fn liquid_on_the_docks_and_on_some_popups_reaches_both() {
        let (runtime, base) = motion_runtime("liquid-docks-and-popups");
        // Seeded off, on the Docks alone: nothing anywhere.
        assert!(!dock_liquid(&runtime, "dock-main"));
        assert_eq!(popup_liquid(&runtime, PresentationKind::Flyout), None);
        let stored = save_assignments(
            &runtime,
            vec![liquid_assignment(
                AssignmentScope::AllDocks,
                &[PresentationKind::Flyout, PresentationKind::Overlay],
                &[
                    ("character", text("honey")),
                    ("amount", ParameterValue::Number(2.)),
                    ("stiffness", ParameterValue::Number(120.)),
                    ("damping", ParameterValue::Number(30.)),
                ],
            )],
        )
        .unwrap();
        assert!(dock_liquid(&runtime, "dock-main") && dock_liquid(&runtime, "dock-top"));
        let flyout = popup_liquid(&runtime, PresentationKind::Flyout).expect("applies");
        assert_eq!(
            flyout,
            PopupLiquid {
                character: loof_style::DockLiquid::Honey,
                amount: 2.,
                // The wave speed and the viscosity left at the Effect's defaults.
                params: loof_style::body::BodyParams::from_controls(120., 380., 30., 300.),
                // Highlights left at the Effect's default.
                highlights: loof_style::liquid::HIGHLIGHTS_DEFAULT,
                impact: loof_style::popup_body::IMPACT_DEFAULT,
                // The wake left at the Effect's defaults.
                wake_strength: loof_style::liquid::WAKE_DEFAULT,
                wake_width: loof_style::liquid::WAKE_DEFAULT,
            }
        );
        assert_eq!(popup_liquid(&runtime, PresentationKind::Panel), None);
        assert!(popup_liquid(&runtime, PresentationKind::Overlay).is_some());
        assert!(is_applied_on(
            &runtime,
            &SurfaceId::internal_popup(),
            BUNDLED_LIQUID_ID
        ));
        assert!(!is_applied(&runtime, "bar-main", BUNDLED_LIQUID_ID));
        assert_eq!(
            stored.assignments[0].presentations,
            BTreeSet::from([PresentationKind::Flyout, PresentationKind::Overlay])
        );
        // The same after a restart.
        let reopened = EffectRuntime::open_or_create(base.join("effects"), surfaces()).unwrap();
        assert_eq!(
            popup_liquid(&reopened, PresentationKind::Flyout),
            Some(flyout)
        );
        // On the Docks alone it does not reach the PopupHost at all.
        save_assignments(
            &runtime,
            vec![liquid_assignment(AssignmentScope::AllDocks, &[], &[])],
        )
        .unwrap();
        assert!(!is_applied_on(
            &runtime,
            &SurfaceId::internal_popup(),
            BUNDLED_LIQUID_ID
        ));
        assert!(dock_liquid(&runtime, "dock-main"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn liquid_on_the_popups_only_leaves_the_docks_alone() {
        let (runtime, base) = motion_runtime("liquid-popups-only");
        save_assignments(
            &runtime,
            vec![liquid_assignment(
                no_dock(),
                &[PresentationKind::Panel],
                &[],
            )],
        )
        .unwrap();
        assert!(!dock_liquid(&runtime, "dock-main") && !dock_liquid(&runtime, "dock-top"));
        assert_eq!(
            popup_liquid(&runtime, PresentationKind::Panel),
            Some(PopupLiquid::preset(loof_style::DockLiquid::Water, 1.))
        );
        assert_eq!(popup_liquid(&runtime, PresentationKind::Flyout), None);
        // One Dock and the popups.
        save_assignments(
            &runtime,
            vec![liquid_assignment(
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-top")]),
                },
                &[PresentationKind::Panel],
                &[],
            )],
        )
        .unwrap();
        assert!(!dock_liquid(&runtime, "dock-main") && dock_liquid(&runtime, "dock-top"));
        assert!(popup_liquid(&runtime, PresentationKind::Panel).is_some());
        // No Dock and no popup is still an empty scope.
        let error = save_assignments(&runtime, vec![liquid_assignment(no_dock(), &[], &[])])
            .unwrap_err()
            .to_string();
        assert!(error.contains("empty effective scope"), "{error}");
        // The popups beside a scope are Liquid's: an Effect of the Docks alone cannot name them,
        // nor can one that already names them by its scope.
        let mut magnification =
            liquid_assignment(AssignmentScope::AllDocks, &[PresentationKind::Flyout], &[]);
        magnification.effect = DOCK_ORGANIC_MOTION.to_owned();
        let error = save_assignments(&runtime, vec![magnification])
            .unwrap_err()
            .to_string();
        assert!(error.contains("beside its scope"), "{error}");
        let twice = liquid_assignment(
            presentations(&[PresentationKind::Flyout]),
            &[PresentationKind::Panel],
            &[],
        );
        let error = save_assignments(&runtime, vec![twice])
            .unwrap_err()
            .to_string();
        assert!(error.contains("twice"), "{error}");
        fs::remove_dir_all(base).unwrap();
    }

    /// Liquid no longer opens or closes a popup (second take): its zone is the popup's body,
    /// which Popup motion does not own, so the two apply to the same kinds of popup at once.
    #[test]
    fn liquid_and_surface_motion_apply_to_the_same_popups_without_conflict() {
        let (runtime, base) = motion_runtime("liquid-beside-motion");
        save_assignments(
            &runtime,
            vec![
                liquid_assignment(
                    AssignmentScope::AllDocks,
                    &[PresentationKind::Flyout, PresentationKind::Panel],
                    &[],
                ),
                motion_assignment(AssignmentScope::all_presentations(), &[]),
            ],
        )
        .unwrap();
        assert!(runtime.snapshot().unwrap().assignment_issues.is_empty());
        for kind in PresentationKind::ALL {
            assert_eq!(
                popup_motion(&runtime, kind),
                Some(Score::DEFAULT),
                "{kind:?}"
            );
        }
        assert!(popup_liquid(&runtime, PresentationKind::Flyout).is_some());
        assert!(popup_liquid(&runtime, PresentationKind::Panel).is_some());
        assert_eq!(popup_liquid(&runtime, PresentationKind::Overlay), None);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile that had `gloof-dock-liquid` on, on one Dock, with its own physics and an override:
    /// it opens as `gloof-liquid` with all of it, assigned once, and no popup yet.
    #[test]
    fn the_dock_liquid_package_becomes_liquid_and_keeps_its_assignment() {
        let base = temp_root("renamed-dock-liquid");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            if installed.manifest.id == BUNDLED_LIQUID_ID {
                continue;
            }
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        // The old package, whose `[values]` read `effects.dock-liquid.*`, ids that are gone.
        let old = root.join("gloof-dock-liquid");
        fs::create_dir_all(&old).unwrap();
        let old_manifest = include_str!("../assets/effects/gloof-liquid/effect.toml")
            .replace("id = \"gloof-liquid\"", "id = \"gloof-dock-liquid\"")
            .replace("{effects.liquid.", "{effects.dock-liquid.")
            .replace("\"effects.liquid.", "\"effects.dock-liquid.");
        fs::write(old.join(MANIFEST_FILE), old_manifest).unwrap();
        state.bundled_effects.insert("gloof-dock-liquid".to_owned());
        let parameters = BTreeMap::from([
            ("character".to_owned(), text("mercury")),
            ("amount".to_owned(), ParameterValue::Number(3.5)),
            ("wave_speed".to_owned(), ParameterValue::Number(640.)),
        ]);
        let overrides = BTreeMap::from([(
            id("dock-top"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("damping".to_owned(), ParameterValue::Number(12.))]),
            },
        )]);
        let scope = AssignmentScope::Surfaces {
            ids: BTreeSet::from([id("dock-top")]),
        };
        state.effects.push(EffectAssignment {
            effect: "gloof-dock-liquid".to_owned(),
            enabled: true,
            scope: scope.clone(),
            parameters: parameters.clone(),
            overrides: overrides.clone(),
            presentations: BTreeSet::new(),
        });
        write_state(&root.join(STATE_FILE), &state).unwrap();

        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        assert!(!old.exists(), "the old package is removed");
        assert!(snapshot.invalid_effects.is_empty() && snapshot.assignment_issues.is_empty());
        let liquid: Vec<_> = snapshot
            .assignments
            .iter()
            .filter(|assignment| assignment.effect.contains("liquid"))
            .collect();
        assert_eq!(liquid.len(), 1, "assigned once, under its new id");
        assert_eq!(
            *liquid[0],
            EffectAssignment {
                effect: BUNDLED_LIQUID_ID.to_owned(),
                enabled: true,
                scope,
                parameters,
                overrides,
                presentations: BTreeSet::new(),
            }
        );
        assert!(dock_liquid(&runtime, "dock-top") && !dock_liquid(&runtime, "dock-main"));
        assert!(!is_applied_on(
            &runtime,
            &SurfaceId::internal_popup(),
            BUNDLED_LIQUID_ID
        ));
        // A second start changes nothing.
        let again = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        assert_eq!(again.snapshot().unwrap().assignments, snapshot.assignments);
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile that had Windy, Rainy and Lightning: it opens with Weather alone, assigned
    /// once where Windy was, with their settings renamed and a switch per part that says which ones
    /// were on.
    #[test]
    fn windy_rainy_and_lightning_become_one_weather() {
        let base = temp_root("merged-weather");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            if installed.manifest.id == "gloof-weather" {
                continue;
            }
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        let scope = AssignmentScope::Surfaces {
            ids: BTreeSet::from([id("dock-top")]),
        };
        let old = |effect: &str, enabled: bool, parameters: &[(&str, f64)]| {
            // The old packages read ids that are gone: they only have to be removed.
            let directory = root.join(effect);
            fs::create_dir_all(&directory).unwrap();
            fs::write(
                directory.join(MANIFEST_FILE),
                format!("id = \"{effect}\"\n"),
            )
            .unwrap();
            EffectAssignment {
                effect: effect.to_owned(),
                enabled,
                scope: scope.clone(),
                parameters: parameters
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), ParameterValue::Number(*value)))
                    .collect(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            }
        };
        state.effects = vec![
            old("gloof-windy", false, &[("intensity", 80.)]),
            old("gloof-rainy", true, &[("intensity", 30.), ("speed", 90.)]),
            old("gloof-lightning", false, &[("frequency", 20.)]),
        ];
        for effect in ["gloof-windy", "gloof-rainy", "gloof-lightning"] {
            state.bundled_effects.insert(effect.to_owned());
        }
        write_state(&root.join(STATE_FILE), &state).unwrap();

        let runtime = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        for effect in ["gloof-windy", "gloof-rainy", "gloof-lightning"] {
            assert!(!root.join(effect).exists(), "{effect} is removed");
        }
        assert!(snapshot.invalid_effects.is_empty() && snapshot.assignment_issues.is_empty());
        let weather: Vec<_> = snapshot
            .assignments
            .iter()
            .filter(|assignment| {
                ["weather", "windy", "rainy", "lightning"]
                    .iter()
                    .any(|part| assignment.effect.contains(part))
            })
            .collect();
        assert_eq!(weather.len(), 1, "assigned once, as Weather");
        let number = |value: f64| ParameterValue::Number(value);
        assert_eq!(
            *weather[0],
            EffectAssignment {
                effect: "gloof-weather".to_owned(),
                enabled: true,
                scope,
                parameters: BTreeMap::from([
                    ("wind".to_owned(), ParameterValue::Boolean(false)),
                    ("wind_intensity".to_owned(), number(80.)),
                    ("rain".to_owned(), ParameterValue::Boolean(true)),
                    ("rain_intensity".to_owned(), number(30.)),
                    ("rain_speed".to_owned(), number(90.)),
                    ("lightning".to_owned(), ParameterValue::Boolean(false)),
                    ("lightning_frequency".to_owned(), number(20.)),
                ]),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            }
        );
        // A second start changes nothing.
        let again = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        assert_eq!(again.snapshot().unwrap().assignments, snapshot.assignments);
        fs::remove_dir_all(base).unwrap();
    }

    // ── Liquid on the Bars ──

    /// Two Bars, two Docks and the popups.
    fn two_bars() -> Vec<(SurfaceId, EffectTarget)> {
        vec![
            (id("bar-top"), EffectTarget::Bar),
            (id("bar-bottom"), EffectTarget::Bar),
            (id("dock-main"), EffectTarget::Dock),
            (id("dock-top"), EffectTarget::Dock),
            (SurfaceId::internal_popup(), EffectTarget::NotificationPanel),
        ]
    }

    fn bars_runtime(label: &str) -> (EffectRuntime, PathBuf) {
        let base = temp_root(label);
        let runtime = EffectRuntime::open_or_create(base.join("effects"), two_bars()).unwrap();
        (runtime, base)
    }

    /// The Bar style of `bar`, as the host is sent it.
    fn bar_style(runtime: &EffectRuntime, bar: &str) -> loof_style::Style {
        let sources = crate::style::Sources {
            theme: Some(theme_driven_off()),
            effects: Some(runtime),
        };
        let style = crate::style::surface_style(crate::style::Slice::Bar, &sources, &id(bar));
        // A Bar is told the Dock's and the popups' names too, and reads none of them.
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        style
    }

    fn bar_liquid(runtime: &EffectRuntime, bar: &str) -> bool {
        bar_style(runtime, bar).get("bar.motion.liquid.enabled")
            == Some(loof_style::Value::Number(1.))
    }

    fn per_kind(all: &[EffectTarget], ids: &[&str]) -> AssignmentScope {
        AssignmentScope::PerKind {
            all: all.iter().copied().collect(),
            ids: ids.iter().map(|name| id(name)).collect(),
        }
    }

    /// A new profile gets Liquid off and on its Docks alone, as before Liquid could take a Bar: the
    /// Bar is first in the manifest's targets, and still no Bar is given it.
    #[test]
    fn liquid_starts_off_on_the_docks_alone() {
        let (runtime, base) = bars_runtime("liquid-seeded-docks");
        let snapshot = runtime.snapshot().unwrap();
        // No assignment: the Theme carries it, off, on the Docks alone and no popup.
        assert!(
            snapshot
                .assignments
                .iter()
                .all(|assignment| assignment.effect != BUNDLED_LIQUID_ID)
        );
        let default = |key: &str| {
            loof_registry::Registry
                .param(key)
                .map(|param| param.default.to_string())
        };
        assert_eq!(default("effects.liquid.enabled").as_deref(), Some("0"));
        assert_eq!(default("effects.liquid.dock").as_deref(), Some("1"));
        assert_eq!(default("effects.liquid.bar").as_deref(), Some("0"));
        assert!(!dock_liquid(&runtime, "dock-main"));
        let installed = snapshot
            .effects
            .iter()
            .find(|effect| effect.manifest.id == BUNDLED_LIQUID_ID)
            .unwrap();
        assert!(installed.manifest.targets.contains(&EffectTarget::Bar));
        fs::remove_dir_all(base).unwrap();
    }

    /// A profile where Liquid is on for the Docks (and some popups) reads as it did: every Dock
    /// and those popups, and no Bar.
    #[test]
    fn a_profile_with_liquid_on_the_docks_gives_no_bar_the_liquid() {
        let (runtime, base) = bars_runtime("liquid-docks-no-bar");
        let stored: EffectAssignment = toml::from_str(
            "effect = \"gloof-liquid\"\nscope = { kind = \"all_docks\" }\npresentations = [\"panel\"]\n",
        )
        .unwrap();
        save_assignments(&runtime, vec![stored.clone()]).unwrap();
        let reopened = EffectRuntime::open_or_create(base.join("effects"), two_bars()).unwrap();
        let assignment = reopened
            .snapshot()
            .unwrap()
            .assignments
            .into_iter()
            .find(|assignment| assignment.effect == BUNDLED_LIQUID_ID)
            .unwrap();
        assert_eq!(assignment, stored, "read as it was written");
        assert!(dock_liquid(&reopened, "dock-main") && dock_liquid(&reopened, "dock-top"));
        assert!(!bar_liquid(&reopened, "bar-top") && !bar_liquid(&reopened, "bar-bottom"));
        assert!(popup_liquid(&reopened, PresentationKind::Panel).is_some());
        fs::remove_dir_all(base).unwrap();
    }

    /// Every Dock and one Bar: the Bar given it reads the very values of the Docks, the other Bar
    /// none of them. `per_kind` is read from and written to TOML as it is.
    #[test]
    fn liquid_reaches_the_bar_it_is_given_and_no_other() {
        let (runtime, base) = bars_runtime("liquid-one-bar");
        let scope = per_kind(&[EffectTarget::Dock], &["bar-top"]);
        let written = toml::to_string(&liquid_assignment(scope.clone(), &[], &[])).unwrap();
        for line in [
            "kind = \"per_kind\"",
            "all = [\"dock\"]",
            "ids = [\"bar-top\"]",
        ] {
            assert!(written.contains(line), "{written}");
        }
        assert_eq!(
            toml::from_str::<EffectAssignment>(&written).unwrap().scope,
            scope
        );
        save_assignments(
            &runtime,
            vec![liquid_assignment(
                scope,
                &[],
                &[
                    ("character", text("honey")),
                    ("amount", ParameterValue::Number(2.)),
                    ("wave_speed", ParameterValue::Number(600.)),
                    ("viscosity", ParameterValue::Number(50.)),
                    ("highlights", ParameterValue::Number(0.7)),
                ],
            )],
        )
        .unwrap();
        assert!(dock_liquid(&runtime, "dock-main") && dock_liquid(&runtime, "dock-top"));
        assert!(bar_liquid(&runtime, "bar-top"));
        assert!(!bar_liquid(&runtime, "bar-bottom"));
        let top = bar_style(&runtime, "bar-top");
        assert_eq!(
            top.get("bar.motion.liquid.character"),
            Some(loof_style::Value::DockLiquid(loof_style::DockLiquid::Honey))
        );
        for (key, value) in [
            ("amount", 2.),
            ("wave-speed", 600.),
            ("viscosity", 50.),
            ("highlights", 0.7),
            // Left at the Effect's defaults, as the Dock's are.
            ("stiffness", 280.),
            ("damping", 7.),
        ] {
            assert_eq!(
                top.get(&format!("bar.motion.liquid.{key}")),
                Some(loof_style::Value::Number(value)),
                "{key}"
            );
        }
        // The popups are not given it.
        assert_eq!(popup_liquid(&runtime, PresentationKind::Flyout), None);

        // What the core writes on each Bar, for the host's own test (`bar_theme`): rewritten with
        // `LOOF_EFFECTS_GOLDEN_REWRITE=gloof-liquid-bars`.
        let declarations = |bar: &str| -> BTreeMap<String, String> {
            runtime
                .effect_css(&id(bar), Some(theme_driven_off()))
                .unwrap_or_default()
                .lines()
                .filter_map(|line| {
                    let (name, value) = line.trim().split_once(':')?;
                    name.starts_with("--bar-liquid-").then(|| {
                        (
                            name.to_owned(),
                            value.trim().trim_end_matches(';').to_owned(),
                        )
                    })
                })
                .collect()
        };
        let current = BTreeMap::from([
            ("bar-top".to_owned(), declarations("bar-top")),
            ("bar-bottom".to_owned(), declarations("bar-bottom")),
        ]);
        assert_eq!(current["bar-top"].len(), 10, "{current:?}");
        assert!(current["bar-bottom"].is_empty(), "{current:?}");
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/effects-golden/gloof-liquid-bars.json");
        if std::env::var(GOLDEN_REWRITE_VARIABLE).is_ok_and(|id| id == "gloof-liquid-bars") {
            let mut text = serde_json::to_string_pretty(&current).unwrap();
            text.push('\n');
            fs::write(&path, text).unwrap();
        } else {
            let golden: BTreeMap<String, BTreeMap<String, String>> =
                serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(current, golden, "fixture: {}", path.display());
        }

        // Every Bar and no Dock; then one Dock and one Bar, by name.
        save_assignments(
            &runtime,
            vec![liquid_assignment(AssignmentScope::AllBars, &[], &[])],
        )
        .unwrap();
        assert!(bar_liquid(&runtime, "bar-top") && bar_liquid(&runtime, "bar-bottom"));
        assert!(!dock_liquid(&runtime, "dock-main"));
        save_assignments(
            &runtime,
            vec![liquid_assignment(
                AssignmentScope::Surfaces {
                    ids: BTreeSet::from([id("dock-top"), id("bar-bottom")]),
                },
                &[],
                &[],
            )],
        )
        .unwrap();
        assert!(!bar_liquid(&runtime, "bar-top") && bar_liquid(&runtime, "bar-bottom"));
        assert!(!dock_liquid(&runtime, "dock-main") && dock_liquid(&runtime, "dock-top"));
        fs::remove_dir_all(base).unwrap();
    }

    /// `per_kind` takes every Bar or every Dock of an Effect that targets them, an override on what
    /// it reaches, and nothing else.
    #[test]
    fn a_per_kind_scope_is_checked_like_the_others() {
        let (runtime, base) = bars_runtime("liquid-per-kind-checks");
        let mut own = liquid_assignment(per_kind(&[EffectTarget::Dock], &["bar-top"]), &[], &[]);
        own.overrides.insert(
            id("bar-top"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("amount".to_owned(), ParameterValue::Number(3.))]),
            },
        );
        save_assignments(&runtime, vec![own.clone()]).unwrap();
        assert_eq!(
            bar_style(&runtime, "bar-top").get("bar.motion.liquid.amount"),
            Some(loof_style::Value::Number(3.))
        );
        // An override outside what it reaches.
        let mut outside = own.clone();
        outside
            .overrides
            .insert(id("bar-bottom"), SurfaceOverride::default());
        let error = save_assignments(&runtime, vec![outside])
            .unwrap_err()
            .to_string();
        assert!(error.contains("outside its scope"), "{error}");
        // Only Bars and Docks, and only those the Effect targets.
        let error = save_assignments(
            &runtime,
            vec![liquid_assignment(
                per_kind(&[EffectTarget::NotificationPanel], &[]),
                &[],
                &[],
            )],
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("every Bar or every Dock"), "{error}");
        let mut magnification =
            liquid_assignment(per_kind(&[EffectTarget::Bar], &["dock-main"]), &[], &[]);
        magnification.effect = DOCK_ORGANIC_MOTION.to_owned();
        let error = save_assignments(&runtime, vec![magnification])
            .unwrap_err()
            .to_string();
        assert!(error.contains("cannot target all Bars"), "{error}");
        // Nothing at all is still an empty scope.
        let error = save_assignments(
            &runtime,
            vec![liquid_assignment(per_kind(&[], &[]), &[], &[])],
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("empty effective scope"), "{error}");
        fs::remove_dir_all(base).unwrap();
    }

    /// The Theme's customised motion is carried over to the assignment, once, and an assignment the
    /// user already set is left alone (Theme format 14).
    #[test]
    fn a_themes_motion_is_adopted_by_the_seeded_assignment_once() {
        let (runtime, base) = motion_runtime("surface-motion-adopt");
        let carry = crate::surface_motion::carry_over(&BTreeMap::from([
            (
                "surfaces.common.animation.enter.preset".to_owned(),
                "popup-enter-spring".to_owned(),
            ),
            (
                "surfaces.common.animation.enter.duration".to_owned(),
                "300ms".to_owned(),
            ),
            (
                "surfaces.overlay.animation.enter.preset".to_owned(),
                "none".to_owned(),
            ),
            (
                "surfaces.overlay.animation.exit.preset".to_owned(),
                "none".to_owned(),
            ),
        ]));
        assert!(runtime.adopt_surface_motion(&carry).unwrap());
        let score = popup_motion(&runtime, PresentationKind::Flyout).unwrap();
        // A Theme's spring is a zoom with a slide and a bounce of 3.5 %, from where it came.
        let enter = score.enter;
        assert_eq!(
            (
                enter.zoom.on,
                enter.zoom_from,
                enter.slide.on,
                enter.slide_distance,
                enter.fade.on,
                enter.bounce.on,
                enter.bounce_overshoot,
                score.origin,
                score.enter_ms
            ),
            (
                true,
                0.92,
                true,
                32.,
                true,
                true,
                3.5,
                Origin::Trigger,
                300.
            )
        );
        // Its main motion ends where the bounce takes over.
        assert_eq!(enter.zoom.end, 0.6);
        assert_eq!(popup_motion(&runtime, PresentationKind::Overlay), None);
        assert!(popup_motion(&runtime, PresentationKind::Panel).is_some());
        // It was written, not only held: a restart sees it.
        drop(runtime);
        let reopened = EffectRuntime::open_or_create(base.join("effects"), surfaces()).unwrap();
        assert_eq!(
            popup_motion(&reopened, PresentationKind::Flyout).map(|motion| motion.enter_ms),
            Some(300.)
        );
        // A second hand-over finds an assignment that is no longer as seeded.
        assert!(!reopened.adopt_surface_motion(&carry).unwrap());
        // Nothing customised: nothing to change.
        let fresh = crate::surface_motion::carry_over(&BTreeMap::new());
        assert!(!reopened.adopt_surface_motion(&fresh).unwrap());
        fs::remove_dir_all(base).unwrap();
    }

    // --- Popup motion 2.0.0: the entrance is made of components ---

    /// The package of Popup motion as version 1.0.0 shipped it: the entrance is one animation to
    /// choose.
    const OLD_SURFACE_MOTION_MANIFEST: &str = r#####"format = 3
id = "gloof-surface-motion"
name = "Popup motion"
version = "1.0.0"
author = "gloof"
description = "Animates how Flyouts, Panels and Overlays open and close."
targets = ["surfaces"]
zones = ["surfaces.motion.enter", "surfaces.motion.exit"]

[provenance]
source = "bundled"
item = "gloof"

[parameters.enter]
kind = "choice"
default = "zoom"
values = ["none", "fade", "zoom", "grow", "spring", "slide"]
labels = { none = "None", fade = "Fade", zoom = "Zoom", grow = "Grow", spring = "Spring", slide = "Slide" }

[parameters.exit]
kind = "choice"
default = "fade"
values = ["none", "fade", "zoom"]
labels = { none = "None", fade = "Fade", zoom = "Zoom" }

[parameters.enter-duration]
kind = "number"
default = 180.0
min = 0.0
max = 1000.0
step = 10.0

[parameters.exit-duration]
kind = "number"
default = 140.0
min = 0.0
max = 1000.0
step = 10.0

[parameters.enter-easing]
kind = "choice"
default = "emphasized"
values = ["emphasized", "ease-out", "ease", "linear"]
labels = { emphasized = "Soft landing", ease-out = "Ease out", ease = "Ease", linear = "Linear" }

[parameters.exit-easing]
kind = "choice"
default = "accelerate"
values = ["accelerate", "ease-in", "ease", "linear"]
labels = { accelerate = "Speed up", ease-in = "Ease in", ease = "Ease", linear = "Linear" }

[parameters.enter-scale]
kind = "number"
default = 0.92
min = 0.5
max = 1.0
step = 0.01

[parameters.exit-scale]
kind = "number"
default = 0.96
min = 0.5
max = 1.0
step = 0.01

[parameters.origin]
kind = "choice"
default = "auto"
values = ["auto", "trigger", "center", "nearest-edge", "cursor"]
labels = { auto = "Automatic", trigger = "Trigger", center = "Center", nearest-edge = "Nearest edge", cursor = "Cursor" }

[parameters.distance]
kind = "length"
default = "32px"
min = 0.0
max = 240.0
step = 2.0

# No generic neutral-base token: the GPUI host reads this Effect's own `effects.surface-motion.*`
# registry ids directly (`crates/loof-style/src/popup_motion.rs`, `Motion::from_style`), `None`
# while the Effect is inactive, or does not apply to a Presentation (a popup then appears and
# disappears at once). Each `[values]` entry therefore targets that very same id: the Effect's own
# parameter *is* the rendered token. The core adds, from the assignment's `presentations` scope
# ("Applies to": Flyouts, Panels, Overlays), the three ids `effects.surface-motion.flyout|panel|
# overlay` that say which of them the Effect animates.
#
# These were 40 Theme parameters, `surfaces.{common,flyout,panel,overlay}.
# animation.*`; the Theme's migration to format 14 carries a customised common value over to this
# Effect's assignment. The entrance and the exit are each a choice of animation (any of them `none`),
# a duration and a named timing curve: `emphasized` is `cubic-bezier(.2, .8, .2, 1)` and `accelerate`
# is `cubic-bezier(.4, 0, 1, 1)`, the curves the Theme gave them, the others the CSS names (the
# conversion lives in `loof_style::PopupEasing`). `enter-scale` is where a zoom or a grow starts from,
# `exit-scale` where a zoom ends; `origin` and `distance` place a grow, a spring or a slide.
[values]
"effects.surface-motion.enter" = "{effects.surface-motion.enter}"
"effects.surface-motion.exit" = "{effects.surface-motion.exit}"
"effects.surface-motion.enter-duration" = "{effects.surface-motion.enter-duration}"
"effects.surface-motion.exit-duration" = "{effects.surface-motion.exit-duration}"
"effects.surface-motion.enter-easing" = "{effects.surface-motion.enter-easing}"
"effects.surface-motion.exit-easing" = "{effects.surface-motion.exit-easing}"
"effects.surface-motion.enter-scale" = "{effects.surface-motion.enter-scale}"
"effects.surface-motion.exit-scale" = "{effects.surface-motion.exit-scale}"
"effects.surface-motion.origin" = "{effects.surface-motion.origin}"
"effects.surface-motion.distance" = "{effects.surface-motion.distance}"
"#####;

    /// A library as version 1 left it: every current bundled Effect installed, but Popup motion as
    /// its 1.0.0 package, assigned as given (`None`: seeded and turned off). Opened, it migrates.
    fn open_with_motion_v1(
        name: &str,
        scope: AssignmentScope,
        parameters: &[(&str, ParameterValue)],
    ) -> (PathBuf, EffectRuntime) {
        open_with_motion(name, OLD_SURFACE_MOTION_MANIFEST, scope, parameters)
    }

    /// [`open_with_motion_v1`] with a package of version 2 installed: only its version is read
    /// before it is replaced.
    fn open_with_motion_v2(
        name: &str,
        scope: AssignmentScope,
        parameters: &[(&str, ParameterValue)],
    ) -> (PathBuf, EffectRuntime) {
        let manifest =
            OLD_SURFACE_MOTION_MANIFEST.replace("version = \"1.0.0\"", "version = \"2.1.0\"");
        open_with_motion(name, &manifest, scope, parameters)
    }

    fn open_with_motion(
        name: &str,
        old_manifest: &str,
        scope: AssignmentScope,
        parameters: &[(&str, ParameterValue)],
    ) -> (PathBuf, EffectRuntime) {
        let base = temp_root(name);
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            let manifest = if installed.manifest.id == BUNDLED_SURFACE_MOTION_ID {
                old_manifest
            } else {
                &import.manifest
            };
            fs::write(directory.join(MANIFEST_FILE), manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        state.effects.push(motion_assignment(scope, parameters));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        (base, runtime)
    }

    fn stored_motion(runtime: &EffectRuntime) -> EffectAssignment {
        let assignments: Vec<_> = runtime
            .snapshot()
            .unwrap()
            .assignments
            .into_iter()
            .filter(|assignment| assignment.effect == BUNDLED_SURFACE_MOTION_ID)
            .collect();
        assert_eq!(assignments.len(), 1, "one assignment of Popup motion");
        assignments.into_iter().next().unwrap()
    }

    fn number_of(value: f64) -> ParameterValue {
        ParameterValue::Number(value)
    }

    /// What an entrance of version 1 becomes, for each of the six animations, with their settings
    /// stored and not (a missing value is the default of version 1: a scale of .92, a travel of 32 px, an
    /// origin of `auto`).
    #[test]
    fn each_entrance_of_version_one_becomes_its_components() {
        let base: &[(&str, ParameterValue)] = &[
            ("enter-scale", number_of(0.8)),
            ("distance", text("40px")),
            ("origin", text("trigger")),
        ];
        // (`enter`, what is stored, scale, distance, fade, bounce, origin) as the Motion reads it.
        type Case<'a> = (
            Option<&'a str>,
            &'a [(&'a str, ParameterValue)],
            [f32; 2],
            bool,
            f32,
            &'a str,
        );
        let cases: [Case; 12] = [
            (Some("none"), &[], [1., 0.], false, 0., "center"),
            (Some("none"), base, [1., 0.], false, 0., "trigger"),
            (Some("fade"), &[], [1., 0.], true, 0., "center"),
            (Some("fade"), base, [1., 0.], true, 0., "trigger"),
            // The zoom started from the center, whatever its origin said.
            (Some("zoom"), &[], [0.92, 0.], true, 0., "center"),
            (Some("zoom"), base, [0.8, 0.], true, 0., "center"),
            (Some("grow"), &[], [0.92, 0.], true, 0., "auto"),
            (Some("grow"), base, [0.8, 0.], true, 0., "trigger"),
            (Some("spring"), &[], [0.92, 32.], true, 3.5, "auto"),
            (Some("spring"), base, [0.8, 40.], true, 3.5, "trigger"),
            (Some("slide"), &[], [1., 32.], true, 0., "auto"),
            (Some("slide"), base, [1., 40.], true, 0., "trigger"),
        ];
        for (enter, stored, [scale, distance], fade, bounce, origin) in cases {
            let mut parameters: Vec<(&str, ParameterValue)> = stored.to_vec();
            if let Some(enter) = enter {
                parameters.push(("enter", text(enter)));
            }
            let (base_dir, runtime) = open_with_motion_v1(
                &format!("motion-v1-{}-{}", enter.unwrap_or("default"), stored.len()),
                AssignmentScope::all_presentations(),
                &parameters,
            );
            let score = popup_motion(&runtime, PresentationKind::Flyout).unwrap();
            let shown = format!("{enter:?} {stored:?}");
            let enter = score.enter;
            let zoom = if enter.zoom.on { enter.zoom_from } else { 1. };
            let slide = if enter.slide.on {
                enter.slide_distance
            } else {
                0.
            };
            let overshoot = if enter.bounce.on {
                enter.bounce_overshoot
            } else {
                0.
            };
            assert_eq!((zoom, slide), (scale, distance), "{shown}");
            assert_eq!(enter.fade.on, fade, "{shown}");
            assert_eq!(overshoot, bounce, "{shown}");
            // Version 2's `auto` is the trigger.
            let origin = if origin == "auto" { "trigger" } else { origin };
            assert_eq!(score.origin, Origin::from_word(origin).unwrap(), "{shown}");
            // The rest was never touched: the durations are the defaults, the curve the default's.
            assert_eq!(
                (score.enter_ms, score.exit_ms),
                (Score::DEFAULT.enter_ms, Score::DEFAULT.exit_ms),
                "{shown}"
            );
            assert_eq!(enter.fade.curve, Span::EMPHASIZED, "{shown}");
            // The stored assignment has none of version 1's `enter`, and only what differs.
            let stored = stored_motion(&runtime);
            assert!(!stored.parameters.contains_key("enter"), "{shown}");
            fs::remove_dir_all(base_dir).unwrap();
        }
    }

    #[test]
    fn the_other_settings_of_version_one_keep_their_values_through_the_conversion() {
        let (base, runtime) = open_with_motion_v1(
            "motion-v1-others",
            presentations(&[PresentationKind::Panel]),
            &[
                ("enter", text("spring")),
                ("enter-duration", number_of(250.)),
                ("enter-easing", text("ease-out")),
                ("exit", text("zoom")),
                ("exit-duration", number_of(90.)),
                ("exit-easing", text("linear")),
                ("exit-scale", number_of(0.9)),
            ],
        );
        let score = popup_motion(&runtime, PresentationKind::Panel).unwrap();
        assert_eq!(score.enter_ms, 250.);
        assert_eq!(score.enter.zoom.curve, [0., 0., 0.58, 1.]);
        // A zoom out keeps its fade: it always faded.
        let exit = score.exit.expect("an exit of its own");
        assert!(exit.zoom.on && exit.fade.on && !exit.slide.on);
        assert_eq!(exit.zoom_from, 0.9);
        assert_eq!(
            (exit.zoom.curve, exit.fade.curve),
            (Span::LINEAR, Span::LINEAR)
        );
        assert_eq!(score.exit_ms, 90.);
        // The scope is the user's.
        let stored = stored_motion(&runtime);
        assert_eq!(stored.scope, presentations(&[PresentationKind::Panel]));
        // The fade and the none exits stay what they were.
        fs::remove_dir_all(base).unwrap();
        for (exit, fades) in [("fade", true), ("none", false)] {
            let (base, runtime) = open_with_motion_v1(
                &format!("motion-v1-exit-{exit}"),
                AssignmentScope::all_presentations(),
                &[("exit", text(exit))],
            );
            let score = popup_motion(&runtime, PresentationKind::Flyout).unwrap();
            let act = score.exit.expect("an exit of its own");
            assert!(!act.zoom.on, "{exit}");
            assert_eq!(act.fade.on, fades, "{exit}");
            assert_eq!(score.exits(), fades, "{exit}");
            fs::remove_dir_all(base).unwrap();
        }
    }

    /// An assignment as seeded (nothing stored) is the default of version 1, a zoom from the center
    /// with a fade out: the default entrance of version 3, and an exit of its own that fades out on
    /// the curve it had (version 3 mirrors the entrance by default).
    #[test]
    fn the_defaults_of_version_one_play_as_they_did() {
        let (base, runtime) = open_with_motion_v1(
            "motion-v1-defaults",
            AssignmentScope::all_presentations(),
            &[],
        );
        assert_eq!(
            stored_motion(&runtime).parameters,
            fade_out_as_version_two()
        );
        for kind in PresentationKind::ALL {
            assert_eq!(
                popup_motion(&runtime, kind),
                Some(Score {
                    exit: Some(loof_style::popup_score::Act {
                        fade: Span::whole([0.4, 0., 1., 1.]),
                        ..loof_style::popup_score::Act::STILL
                    }),
                    ..Score::DEFAULT
                })
            );
        }
        // The package is the new one.
        let entry = runtime
            .snapshot()
            .unwrap()
            .effects
            .into_iter()
            .find(|effect| effect.manifest.id == BUNDLED_SURFACE_MOTION_ID)
            .unwrap();
        assert_eq!(entry.manifest.version, "3.0.0");
        assert!(!entry.manifest.parameters.contains_key("enter"));
        fs::remove_dir_all(base).unwrap();
    }

    /// The exit of version 2's defaults, a fade out on `accelerate`, as version 3 writes it.
    fn fade_out_as_version_two() -> BTreeMap<String, ParameterValue> {
        BTreeMap::from([
            ("exit-mirror".to_owned(), ParameterValue::Boolean(false)),
            ("exit-zoom".to_owned(), ParameterValue::Boolean(false)),
            ("exit-fade-curve-x1".to_owned(), number_of(0.4)),
            ("exit-fade-curve-y1".to_owned(), number_of(0.)),
            ("exit-fade-curve-x2".to_owned(), number_of(1.)),
        ])
    }

    /// It runs once: opening again, or converting what it produced, changes nothing, and what the
    /// user sets afterwards is never read as version 1's.
    #[test]
    fn the_conversion_runs_once() {
        let (base, runtime) = open_with_motion_v1(
            "motion-v1-once",
            AssignmentScope::all_presentations(),
            &[
                ("enter", text("slide")),
                ("distance", text("40px")),
                ("origin", text("nearest-edge")),
            ],
        );
        let first = stored_motion(&runtime);
        let mut expected = fade_out_as_version_two();
        expected.extend([
            ("zoom".to_owned(), ParameterValue::Boolean(false)),
            ("slide".to_owned(), ParameterValue::Boolean(true)),
            ("slide-distance".to_owned(), text("40px")),
            ("origin".to_owned(), text("trigger")),
        ]);
        assert_eq!(first.parameters, expected);
        // The user sets a travel on a zoom afterwards: it is version 3's, it stays.
        let mut edited = first.clone();
        edited
            .parameters
            .insert("zoom".to_owned(), ParameterValue::Boolean(true));
        edited
            .parameters
            .insert("zoom-from".to_owned(), number_of(0.7));
        edited
            .parameters
            .insert("slide-distance".to_owned(), text("20px"));
        edited
            .parameters
            .insert("origin".to_owned(), text("cursor"));
        save_assignments(&runtime, vec![edited.clone()]).unwrap();
        let root = base.join("effects");
        drop(runtime);
        for _ in 0..2 {
            let reopened = EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap();
            assert_eq!(stored_motion(&reopened).parameters, edited.parameters);
        }
        // Applied on the package that was already replaced, the stored state is not converted again.
        let state_before = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        drop(EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap());
        assert_eq!(
            fs::read_to_string(root.join(STATE_FILE)).unwrap(),
            state_before
        );
        fs::remove_dir_all(base).unwrap();
    }

    /// A state that was not written after the package was replaced still names `enter`: it is
    /// version 1's, whatever the package says.
    #[test]
    fn an_assignment_that_still_names_enter_converts_even_after_the_package_was_replaced() {
        let base = temp_root("motion-v1-stale");
        let root = base.join("effects");
        fs::create_dir_all(&root).unwrap();
        let mut state = EffectLibraryState::default();
        for source in BUNDLED_EFFECTS.iter().copied() {
            let import = bundled_import(source);
            let installed = decode_import(&import).unwrap();
            let directory = root.join(&installed.manifest.id);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(MANIFEST_FILE), &import.manifest).unwrap();
            state.bundled_effects.insert(installed.manifest.id.clone());
        }
        state.effects.push(motion_assignment(
            AssignmentScope::all_presentations(),
            &[("enter", text("spring"))],
        ));
        write_state(&root.join(STATE_FILE), &state).unwrap();
        let runtime = EffectRuntime::open_or_create(root, surfaces()).unwrap();
        let score = popup_motion(&runtime, PresentationKind::Flyout).unwrap();
        assert_eq!(
            (score.enter.bounce_overshoot, score.enter.slide_distance),
            (3.5, 32.)
        );
        assert!(score.enter.bounce.on && score.enter.slide.on);
        let stored = stored_motion(&runtime).parameters;
        assert!(!stored.contains_key("enter"));
        assert!(!stored.contains_key("enter-bounce"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_setup_of_version_one_converts_when_it_is_read() {
        let params = |pairs: &[(&str, serde_json::Value)]| {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect()
        };
        let setup = |version: Option<&str>, pairs: &[(&str, serde_json::Value)]| {
            loof_ipc::setup::SetupEffect {
                id: BUNDLED_SURFACE_MOTION_ID.to_owned(),
                version: version.map(str::to_owned),
                embedded: false,
                enabled: true,
                scope: serde_json::Map::new(),
                params: params(pairs),
                overrides: serde_json::Map::new(),
            }
        };
        let mut old = setup(
            Some("1.0.0"),
            &[
                ("enter", serde_json::json!("spring")),
                ("enter-duration", serde_json::json!(260.0)),
            ],
        );
        upgrade_setup_surface_motion(&mut old);
        assert_eq!(old.version.as_deref(), Some("3.0.0"));
        assert!(!old.params.contains_key("enter"));
        assert_eq!(old.params["bounce"], serde_json::json!(true));
        // A spring's 3.5 % is the default overshoot of version 3: not written.
        assert!(!old.params.contains_key("bounce-overshoot"));
        assert_eq!(old.params["slide"], serde_json::json!(true));
        // 32 px, the default travel of version 3: not written either.
        assert!(!old.params.contains_key("slide-distance"));
        assert_eq!(old.params["origin"], serde_json::json!("trigger"));
        assert_eq!(old.params["enter-duration"], serde_json::json!(260.0));
        assert_eq!(old.params["exit-mirror"], serde_json::json!(false));
        // Without a version, it is `enter` that tells.
        let mut unversioned = setup(None, &[("enter", serde_json::json!("none"))]);
        upgrade_setup_surface_motion(&mut unversioned);
        assert_eq!(unversioned.params["fade"], serde_json::json!(false));
        assert_eq!(unversioned.params["zoom"], serde_json::json!(false));
        // One of version 2 converts too, by its version or by a parameter only version 2 had.
        for version in [Some("2.1.0"), None] {
            let mut two = setup(
                version,
                &[
                    ("distance", serde_json::json!("20px")),
                    ("exit", serde_json::json!("reverse")),
                ],
            );
            upgrade_setup_surface_motion(&mut two);
            assert_eq!(two.version.as_deref(), Some("3.0.0"));
            assert_eq!(
                two.params,
                params(&[
                    ("slide", serde_json::json!(true)),
                    ("slide-distance", serde_json::json!("20px")),
                ]),
                "{version:?}"
            );
        }
        // One written for version 3 is left alone, and so is another Effect's.
        let mut current = setup(
            Some("3.0.0"),
            &[("slide-distance", serde_json::json!("20px"))],
        );
        let before = current.clone();
        upgrade_setup_surface_motion(&mut current);
        assert_eq!(current, before);
        let mut other = setup(Some("1.0.0"), &[("enter", serde_json::json!("fade"))]);
        other.id = "gloof-other".to_owned();
        let before = other.clone();
        upgrade_setup_surface_motion(&mut other);
        assert_eq!(other, before);
    }

    // --- Popup motion 3.0.0: the score ---

    /// What [`upgrade_surface_motion_v2_parameters`] writes for the parameters `old` of version 2.
    fn converted_v2(old: &[(&str, ParameterValue)]) -> BTreeMap<String, ParameterValue> {
        let mut parameters: BTreeMap<String, ParameterValue> = old
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect();
        upgrade_surface_motion_v2_parameters(&mut parameters);
        parameters
    }

    fn parameters_of(pairs: &[(&str, ParameterValue)]) -> BTreeMap<String, ParameterValue> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect()
    }

    fn on(value: bool) -> ParameterValue {
        ParameterValue::Boolean(value)
    }

    /// The exit of version 2's defaults, which every case below keeps unless it says otherwise.
    fn with_fade_out(pairs: &[(&str, ParameterValue)]) -> BTreeMap<String, ParameterValue> {
        let mut expected = fade_out_as_version_two();
        expected.extend(parameters_of(pairs));
        expected
    }

    #[test]
    fn each_entrance_of_version_two_becomes_its_components() {
        // Nothing stored: the default entrance, and the default exit of version 2.
        assert_eq!(converted_v2(&[]), with_fade_out(&[]));
        // No zoom, a slide.
        assert_eq!(
            converted_v2(&[("enter-scale", number_of(1.)), ("distance", text("16px")),]),
            with_fade_out(&[
                ("zoom", on(false)),
                ("slide", on(true)),
                ("slide-distance", text("16px")),
            ])
        );
        // A zoom from a point, no fade.
        assert_eq!(
            converted_v2(&[("enter-scale", number_of(0.)), ("enter-fade", on(false)),]),
            with_fade_out(&[("zoom-from", number_of(0.)), ("fade", on(false))])
        );
        // A bounce takes the end of the time: the main motion ends where it did.
        assert_eq!(
            converted_v2(&[("enter-bounce", number_of(2.))]),
            with_fade_out(&[
                ("bounce", on(true)),
                ("bounce-overshoot", number_of(2.)),
                ("zoom-end", number_of(0.6)),
                ("fade-end", number_of(0.6)),
            ])
        );
        // A named curve is its four numbers, for every component of the entrance that has a
        // curve; a custom one its own.
        let eased = converted_v2(&[("enter-easing", text("ease-out"))]);
        for component in [
            "zoom", "slide", "fade", "funnel", "rotation", "tilt", "folds",
        ] {
            assert_eq!(
                eased.get(&format!("{component}-curve-x1")),
                Some(&number_of(0.)),
                "{component}"
            );
            assert_eq!(
                eased.get(&format!("{component}-curve-x2")),
                Some(&number_of(0.58)),
                "{component}"
            );
        }
        assert!(!eased.contains_key("bounce-curve-x1") && !eased.contains_key("waves-curve-x1"));
        let custom = converted_v2(&[
            ("enter-easing", text("custom")),
            ("enter-curve-x1", number_of(0.1)),
            ("enter-curve-y1", number_of(1.5)),
        ]);
        assert_eq!(custom.get("zoom-curve-x1"), Some(&number_of(0.1)));
        assert_eq!(custom.get("zoom-curve-y1"), Some(&number_of(1.5)));
        assert_eq!(custom.get("zoom-curve-x2"), None, "the default's .2");
        // The origins version 3 no longer has are the trigger; the durations are kept, bounded.
        for (old, new) in [
            ("auto", Some("trigger")),
            ("nearest-edge", Some("trigger")),
            ("trigger", Some("trigger")),
            ("cursor", Some("cursor")),
            ("center", None),
        ] {
            let converted = converted_v2(&[("origin", text(old))]);
            assert_eq!(converted.get("origin"), new.map(text).as_ref(), "{old}");
        }
        assert_eq!(
            converted_v2(&[
                ("enter-duration", number_of(1_000.)),
                ("exit-duration", number_of(140.)),
            ]),
            with_fade_out(&[("enter-duration", number_of(1_000.))])
        );
    }

    #[test]
    fn each_exit_of_version_two_becomes_its_components() {
        // `none`: nothing on.
        assert_eq!(
            converted_v2(&[("exit", text("none"))]),
            parameters_of(&[
                ("exit-mirror", on(false)),
                ("exit-zoom", on(false)),
                ("exit-fade", on(false)),
            ])
        );
        // `fade` on its curve.
        assert_eq!(
            converted_v2(&[("exit", text("fade")), ("exit-easing", text("linear"))]),
            parameters_of(&[
                ("exit-mirror", on(false)),
                ("exit-zoom", on(false)),
                ("exit-fade-curve-x1", number_of(0.)),
                ("exit-fade-curve-y1", number_of(0.)),
                ("exit-fade-curve-x2", number_of(1.)),
            ])
        );
        // `zoom` toward its scale, with or without its fade.
        assert_eq!(
            converted_v2(&[
                ("exit", text("zoom")),
                ("exit-fade", on(false)),
                ("exit-easing", text("ease-in")),
            ]),
            parameters_of(&[
                ("exit-mirror", on(false)),
                ("exit-fade", on(false)),
                ("exit-zoom-from", number_of(0.96)),
                ("exit-zoom-curve-x1", number_of(0.42)),
                ("exit-zoom-curve-y1", number_of(0.)),
                ("exit-zoom-curve-x2", number_of(1.)),
            ])
        );
        // `reverse` fading as the entrance does: the mirror, the default.
        assert_eq!(converted_v2(&[("exit", text("reverse"))]), BTreeMap::new());
        // `reverse` without a fade while the entrance fades: the entrance backwards, unfaded.
        assert_eq!(
            converted_v2(&[
                ("exit", text("reverse")),
                ("exit-fade", on(false)),
                ("distance", text("20px")),
                ("enter-easing", text("linear")),
            ]),
            {
                let mut expected = parameters_of(&[
                    ("slide", on(true)),
                    ("slide-distance", text("20px")),
                    ("exit-mirror", on(false)),
                    ("exit-fade", on(false)),
                    ("exit-slide", on(true)),
                    ("exit-slide-distance", text("20px")),
                ]);
                // Linear backwards is linear: every curve of the entrance, and the two mirrored.
                for component in [
                    "zoom", "slide", "fade", "funnel", "rotation", "tilt", "folds",
                ] {
                    expected.insert(format!("{component}-curve-x1"), number_of(0.));
                    expected.insert(format!("{component}-curve-y1"), number_of(0.));
                    expected.insert(format!("{component}-curve-x2"), number_of(1.));
                }
                for component in ["zoom", "slide"] {
                    expected.insert(format!("exit-{component}-curve-x1"), number_of(0.));
                    expected.insert(format!("exit-{component}-curve-y1"), number_of(0.));
                    expected.insert(format!("exit-{component}-curve-x2"), number_of(1.));
                }
                expected
            }
        );
        // `reverse` with a fade the entrance did not have: the entrance backwards, and a fade.
        let faded = converted_v2(&[
            ("exit", text("reverse")),
            ("enter-fade", on(false)),
            ("enter-scale", number_of(0.5)),
        ]);
        assert_eq!(faded.get("exit-mirror"), Some(&on(false)));
        assert_eq!(faded.get("exit-fade"), None, "on, the default");
        assert_eq!(faded.get("exit-fade-curve-x1"), Some(&number_of(0.4)));
        assert_eq!(faded.get("exit-zoom-from"), Some(&number_of(0.5)));
        // The emphasized curve backwards.
        assert_eq!(faded.get("exit-zoom-curve-x1"), Some(&number_of(0.8)));
        assert_eq!(faded.get("exit-zoom-curve-y2"), Some(&number_of(0.2)));
    }

    #[test]
    fn the_warp_of_version_two_becomes_its_components() {
        let converted = converted_v2(&[
            ("exit", text("reverse")),
            ("funnel-neck", number_of(0.)),
            ("funnel-travel", number_of(100.)),
            ("funnel-curve-x1", number_of(0.55)),
            ("funnel-curve-y1", number_of(0.06)),
            ("funnel-curve-x2", number_of(0.68)),
            ("funnel-curve-y2", number_of(0.19)),
            ("funnel-bend-end", number_of(0.25)),
            ("rotation", number_of(30.)),
            ("turns", number_of(1.)),
            ("tilt-y", number_of(-20.)),
            ("perspective", text("600px")),
            ("wave-amplitude", text("10px")),
            ("wave-count", number_of(3.)),
            ("fold-count", number_of(5.)),
            ("fold-depth", number_of(0.5)),
        ]);
        assert_eq!(
            converted,
            parameters_of(&[
                ("funnel", on(true)),
                ("funnel-neck", number_of(0.)),
                ("funnel-sides-x1", number_of(0.55)),
                ("funnel-sides-y1", number_of(0.06)),
                ("funnel-sides-x2", number_of(0.68)),
                ("funnel-sides-y2", number_of(0.19)),
                ("funnel-bend-end", number_of(0.25)),
                ("rotation", on(true)),
                ("rotation-angle", number_of(30.)),
                ("rotation-turns", number_of(1.)),
                ("tilt", on(true)),
                ("tilt-x", number_of(0.)),
                ("tilt-y", number_of(-20.)),
                ("tilt-perspective", text("600px")),
                ("waves", on(true)),
                ("waves-amplitude", text("10px")),
                ("waves-count", number_of(3.)),
                ("folds", on(true)),
                ("folds-count", number_of(5.)),
                ("folds-depth", number_of(0.5)),
            ])
        );
        // A warp at rest is off, and its values are not carried.
        assert_eq!(
            converted_v2(&[
                ("exit", text("reverse")),
                ("funnel-neck", number_of(100.)),
                ("funnel-travel", number_of(0.)),
                ("tilt-x", number_of(0.)),
                ("perspective", text("600px")),
                ("fold-count", number_of(0.5)),
            ]),
            BTreeMap::new()
        );
    }

    /// A library of version 2 converts once, and plays as it did: the version 2 package replaced,
    /// the assignment of version 3 with only what differs from its defaults.
    #[test]
    fn an_assignment_of_version_two_converts_once_when_the_library_opens() {
        let (base, runtime) = open_with_motion_v2(
            "motion-v2-library",
            presentations(&[PresentationKind::Panel]),
            &[
                ("enter-scale", number_of(1.)),
                ("distance", text("24px")),
                ("origin", text("nearest-edge")),
                ("enter-duration", number_of(220.)),
                ("exit", text("reverse")),
                ("rotation", number_of(-45.)),
            ],
        );
        let stored = stored_motion(&runtime);
        assert_eq!(stored.scope, presentations(&[PresentationKind::Panel]));
        assert_eq!(
            stored.parameters,
            parameters_of(&[
                ("zoom", on(false)),
                ("slide", on(true)),
                ("slide-distance", text("24px")),
                ("origin", text("trigger")),
                ("enter-duration", number_of(220.)),
                ("rotation", on(true)),
                ("rotation-angle", number_of(-45.)),
            ])
        );
        let score = popup_motion(&runtime, PresentationKind::Panel).unwrap();
        assert!(score.enter.slide.on && score.enter.rotation.on && !score.enter.zoom.on);
        assert_eq!(score.enter.deform.rotation, -45.);
        assert_eq!(score.exit, None, "the mirror");
        let entry = runtime
            .snapshot()
            .unwrap()
            .effects
            .into_iter()
            .find(|effect| effect.manifest.id == BUNDLED_SURFACE_MOTION_ID)
            .unwrap();
        assert_eq!(entry.manifest.version, "3.0.0");
        // Opened again, nothing changes: what it wrote is version 3's.
        let root = base.join("effects");
        let state_before = fs::read_to_string(root.join(STATE_FILE)).unwrap();
        drop(runtime);
        drop(EffectRuntime::open_or_create(root.clone(), surfaces()).unwrap());
        assert_eq!(
            fs::read_to_string(root.join(STATE_FILE)).unwrap(),
            state_before
        );
        fs::remove_dir_all(base).unwrap();
    }

    /// The package is installed with its non-curve settings and the four numbers of each curve: the
    /// registry and the manifest declare the same parameters.
    #[test]
    fn the_manifest_and_the_registry_declare_the_same_motion_parameters() {
        let manifest = bundled_manifest(BUNDLED_SURFACE_MOTION_ID).unwrap();
        assert_eq!(manifest.version, "3.0.0");
        let mut declared: Vec<&str> = manifest.parameters.keys().map(String::as_str).collect();
        declared.sort_unstable();
        let mut registered: Vec<String> = loof_registry::Registry
            .params()
            .iter()
            .filter_map(|param| param.id.strip_prefix("effects.surface-motion."))
            .filter(|name| !["enabled", "flyout", "panel", "overlay"].contains(name))
            .map(str::to_owned)
            .collect();
        registered.sort_unstable();
        assert_eq!(declared, registered);
        assert_eq!(declared.len(), 156);
    }
}

/// Every setting of a bundled Effect is a Theme setting of the registry.
#[cfg(test)]
mod theme_settings_tests {
    use super::BUNDLED_EFFECTS;

    /// A parameter nothing reads, kept by its manifest without a registry id.
    const UNREAD: &[(&str, &str)] = &[("gloof-systray-organic-drag", "source_opacity")];

    #[test]
    fn every_bundled_effect_parameter_is_a_theme_setting() {
        let registry = loof_registry::Registry;
        for source in BUNDLED_EFFECTS {
            let manifest: toml::Table = toml::from_str(source.manifest).unwrap();
            let id = manifest["id"].as_str().unwrap();
            let mut nodes: Vec<&str> = manifest["values"]
                .as_table()
                .unwrap()
                .keys()
                .filter_map(|key| key.strip_prefix("effects."))
                .filter_map(|rest| rest.split('.').next())
                .collect();
            nodes.sort_unstable();
            nodes.dedup();
            let [node] = nodes[..] else {
                panic!("{id}: one registry node expected, found {nodes:?}");
            };
            let parameters = manifest["parameters"].as_table().unwrap();
            assert!(!parameters.is_empty(), "{id}");
            for name in parameters.keys() {
                if UNREAD.contains(&(id, name.as_str())) {
                    continue;
                }
                let setting = format!("effects.{node}.{}", name.replace('_', "-"));
                let param = registry
                    .param(&setting)
                    .unwrap_or_else(|| panic!("{id}: `{name}` has no registry id `{setting}`"));
                assert_eq!(param.document, loof_registry::Document::Theme, "{setting}");
            }
        }
    }
}
