//! The `settings.save` requests and their responses.
//!
//! Reference format: `crates/loof-core/src/settings.rs`, `save_command`. The request has a **full**
//! form (everything that is modified) or a **live only** form (`config_changed: false`, without
//! `config`: the Theme, the composition and the Effects go out, the configuration stays a draft and
//! restarts nothing).
//!
//! A draft's baseline is only updated for what the request sent, and to the
//! value sent, not to what the draft may have become during the call.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drafts::{Composition, EffectImport, SentEffects, SentTheme, ThemeDraftIssue};
use crate::engine::Values;

/// What a save sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveScope {
    /// All the modified drafts. If the configuration is one of them, the core asks for a
    /// restart.
    All,
    /// The Theme, the composition and the Effects only: never a restart.
    LiveOnly,
    /// The modified Theme document alone: neither the composition, nor the Effects, nor the
    /// configuration ("Save and open" on document change). The other drafts remain.
    ThemeDocument,
}

/// The document targeted by a revision guard, a conflict or a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SaveTarget {
    Config,
    Theme,
    Effects,
}

impl SaveTarget {
    fn from_wire(name: &str) -> Option<Self> {
        match name {
            "config" => Some(Self::Config),
            "theme" => Some(Self::Theme),
            "effects" => Some(Self::Effects),
            _ => None,
        }
    }
}

/// What prevents saving, before any call to the core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveBlocker {
    /// Nothing is pending in the requested scope.
    NothingToSave,
    /// The core already answered `conflict` for this document: its revision is stale.
    Conflict(SaveTarget),
    /// No known revision: the core would reject the request.
    MissingRevision(SaveTarget),
    ThemeInvalid(Vec<ThemeDraftIssue>),
    /// The local Effects problems (bounds, overlapping zones).
    EffectsInvalid(Vec<String>),
    EffectsUnavailable,
    /// The configuration going out has lost these surfaces, and the recap does not tell it removes
    /// them. Refused: nothing is written.
    SurfacesLost(Vec<String>),
}

/// The blocks of a save request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveError {
    pub blockers: Vec<SaveBlocker>,
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "settings cannot be saved: {:?}", self.blockers)
    }
}

impl std::error::Error for SaveError {}

// ---------------------------------------------------------------------------------------------
// The request
// ---------------------------------------------------------------------------------------------

/// The Theme of `settings.save`: the modified document and its draft.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AppearanceParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_id: Option<String>,
    pub expected_revision: String,
    pub values: Values,
    /// Absent when the name is empty: the core then keeps the saved name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub description: String,
}

/// An imported Effect archive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EffectImportParams {
    pub filename: String,
    pub archive_base64: String,
}

/// The Effects of `settings.save`: the full set of wanted assignments, the archives to
/// import and the Effects to delete.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EffectsParams {
    pub expected_revision: String,
    pub assignments: Vec<Value>,
    pub imports: Vec<EffectImportParams>,
    pub deletions: Vec<String>,
}

/// The `composition` field of `settings.save`. Each member
/// is optional and an absent member stays unchanged on the core side; `layers` is the **complete**
/// list of active layers in application order.
///
/// Format confirmed against the
/// core's `CompositionDraft` / `ThemeComposition` (`deny_unknown_fields`): `base`, `layers` and
/// `targets` optional, an empty composition is rejected. The model only sends the members that differ from
/// the active composition. Effects do not go through `composition.effects`, which is exclusive with
/// the `effects` field of the same call: they stay in `effects` ([`EffectsParams`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CompositionParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<String>>,
    /// The **complete** table of targets: a layer id to the instances and types it is
    /// limited to; a layer with no entry applies everywhere. Absent: the targets stay as they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub targets: Option<BTreeMap<String, Vec<String>>>,
}

/// One layer in `settings.save` and in the live preview: its whole document, by registry
/// identifier, with the revision the client read. An empty `values` removes the layer. The key of the
/// map is the identifier of the layer; a layer the client started carries its name and its targets
/// and is created under that identifier.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LayerParams {
    pub values: Values,
    /// The revision of the layer the draft was made from; absent for a layer the client started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<String>,
    /// The new name of the layer; required for a layer the client started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where a started layer applies (empty: everywhere).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
    /// `Some(false)`: a started layer that is only kept in the library.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// The `settings.save` parameters.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SaveParams {
    pub config_changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appearance: Option<AppearanceParams>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<EffectsParams>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composition: Option<CompositionParams>,
    /// The layers this save writes, by identifier. The core writes them in the same transaction as
    /// the Theme, the configuration and the Effects.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub layers: BTreeMap<String, LayerParams>,
    /// The answers to the updates of the shipped Themes and layers,
    /// by identifier. The core settles them in the same transaction as the rest.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub theme_updates: BTreeMap<String, ThemeUpdateParams>,
}

/// One answer of `theme_updates`: `update`, `keep` or `back`, and for `update` the conflicts given
/// to gloof (`Use gloof's`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ThemeUpdateParams {
    pub answer: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub use_shipped: Vec<String>,
}

/// What was sent, so as to update only that on the response.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sent {
    pub config: Option<Value>,
    /// The layers that went out, by identifier, with the values and the name they carried.
    pub layers: BTreeMap<String, (Values, Option<String>)>,
    pub theme: Option<SentTheme>,
    pub effects: Option<SentEffects>,
    /// The composition that would be active if the core applies everything that is sent.
    pub composition: Option<Composition>,
    /// The request sends the baselines plus the checked changes of the recap, not every draft.
    pub partial: bool,
}

/// A built `settings.save` request, with a memory of what it sent.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveRequest {
    pub(crate) scope: SaveScope,
    pub(crate) params: SaveParams,
    pub(crate) sent: Sent,
}

impl SaveRequest {
    /// The RPC method (`settings.save`).
    pub fn method(&self) -> &'static str {
        loof_ipc::settings::method::SAVE
    }

    pub fn scope(&self) -> SaveScope {
        self.scope
    }

    pub fn params(&self) -> &SaveParams {
        &self.params
    }

    /// The parameters in JSON format, as the core reads them.
    pub fn params_value(&self) -> Value {
        // `SaveParams` only has infallibly serializable types (strings, tables, JSON).
        serde_json::to_value(&self.params).unwrap_or(Value::Null)
    }

    /// True if the request sends the configuration, hence asks the core for a restart.
    pub fn sends_config(&self) -> bool {
        self.params.config_changed
    }
}

/// The live preview of a Theme draft: `settings.theme.preview`. The `composition` field
/// is the preview of a candidate composition; without `theme_id`, the composition alone is
/// enough.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ThemePreviewParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Values>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composition: Option<CompositionParams>,
    /// The layers being edited, by identifier: what each shows during the preview (empty values:
    /// none). A layer not listed keeps its saved document.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub layers: BTreeMap<String, LayerParams>,
}

/// The live preview of Effects: `settings.effects.preview`. It is the
/// `settings.save` draft without `expected_revision`; `assignments` is the **complete** wanted
/// set and stays mandatory, even empty (an omission must not turn off all the Effects). The core
/// rejects any other field.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EffectsPreviewParams {
    pub assignments: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<EffectImportParams>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deletions: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// The response
// ---------------------------------------------------------------------------------------------

/// A problem reported by the core: a JSON path (`$.effects`), a code and a message.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Issue {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct CompositionResponse {
    pub base: Option<String>,
    pub layers: Option<Vec<String>>,
    pub composed_values: Option<Values>,
    pub targets: Option<BTreeMap<String, Vec<String>>>,
    /// The full `appearance` projection after activation.
    pub appearance: Option<Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawResponse {
    pub status: String,
    pub revision: Option<String>,
    pub appearance_revision: Option<String>,
    pub appearance_name: Option<String>,
    pub appearance_description: Option<String>,
    pub appearance_values: Option<Values>,
    pub appearance_composed_values: Option<Values>,
    pub effects: Option<Value>,
    /// The Theme library after a save that settled updates (`theme_updates`).
    pub appearance: Option<Value>,
    pub restart_required: bool,
    pub issues: Vec<Issue>,
    pub conflict_target: Option<String>,
    pub current_revision: Option<String>,
    pub current_appearance_revision: Option<String>,
    pub current_effects_revision: Option<String>,
    pub effect_conflicts: Vec<Value>,
    pub composition: Option<CompositionResponse>,
    /// The layers the save wrote, by identifier: `{ revision, name, values }`, or `{ removed }`.
    pub layers: Option<Value>,
    /// The layer that changed under the client (`conflict_target = "layer"`).
    pub conflict_layer: Option<String>,
    pub current_layer_revision: Option<String>,
}

impl RawResponse {
    pub(crate) fn conflict_target(&self) -> Option<SaveTarget> {
        self.conflict_target
            .as_deref()
            .and_then(SaveTarget::from_wire)
    }
}

/// What was saved, and what to do about it.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedReport {
    /// The core asks for a restart: to be announced by the button label, never silently.
    pub restart_required: bool,
    pub config_saved: bool,
    pub theme_saved: bool,
    pub effects_saved: bool,
    pub composition_saved: bool,
    pub issues: Vec<Issue>,
    /// What a legacy Effect import could not translate (`effects.import_warnings`).
    pub import_warnings: Vec<String>,
}

/// The outcome of a save.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveOutcome {
    /// The sent drafts are saved: their baselines advanced.
    Saved(SavedReport),
    /// The document changed outside Settings: nothing is saved, the baseline is stale.
    Conflict {
        target: Option<SaveTarget>,
        current_revision: Option<String>,
    },
    /// The core rejects the content: nothing is saved, the drafts are intact.
    Invalid {
        issues: Vec<Issue>,
        /// The Effects in zone conflict (`effect_conflicts`).
        effect_conflicts: Vec<Value>,
    },
}

impl SaveOutcome {
    /// The first message to show the user when nothing was saved
    /// (`actionErrorDetail` of the JS).
    pub fn failure_detail(&self) -> Option<String> {
        match self {
            Self::Saved(_) => None,
            Self::Conflict { .. } => Some(
                "Settings changed outside the app. Close and reopen Settings before trying again."
                    .to_owned(),
            ),
            Self::Invalid { issues, .. } => Some(
                issues
                    .first()
                    .map(|issue| issue.message.clone())
                    .filter(|message| !message.is_empty())
                    .unwrap_or_else(|| "Check the values you changed and try again.".to_owned()),
            ),
        }
    }
}

/// The content of a sent archive (utility for the view).
impl From<&EffectImport> for EffectImportParams {
    fn from(import: &EffectImport) -> Self {
        Self {
            filename: import.filename.clone(),
            archive_base64: import.archive_base64.clone(),
        }
    }
}
