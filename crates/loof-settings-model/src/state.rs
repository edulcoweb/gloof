//! The Settings state: the drafts, the composition, the cost, the `settings.save` requests and the
//! current route, gathered in a single model with no view or network.
//!
//! The model consumes the core snapshot ([`Snapshot`], mirror of `ToUi::SettingsSnapshot`),
//! exposes pure mutations to the views, produces requests ([`SaveRequest`],
//! [`ThemePreviewParams`]) and consumes their responses. Mapping to `settings.js`: global
//! state l.136-191, `adoptSnapshot`/`adoptAppearance`/`adoptEffects`, `markDraftChanged`,
//! `discardDraft`, `saveDraft`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

// The installed packages and the Library's immediate actions: a child module, which
// sees the model's private fields.
mod packages;
// A Setup being tried on, and what leaving it takes off.
mod try_on;
// The drafts discarded by an adoption, replayable on the new state.
mod dropped;
// The name and the description of a Theme, written from its sheet in the Library.
mod details;

pub use details::{ThemeDetails, ThemeDetailsError};
pub use dropped::{DroppedSummary, RestoreError, RestoredDrafts};

use crate::config_diff::{self, ConfigChange};
use crate::config_schema::ConfigSchema;
use crate::cost::{Cost, Entry, PendingChange, SaveLabel};
use crate::drafts::{
    Composition, CompositionDraft, ConfigDraft, Conflict, EffectsDraft, SavedTheme, SentEffects,
    SentTheme, ThemeDocument, ThemeDraft,
};
use crate::engine::Values;
use crate::layer_drafts::{LayerDrafts, Saved};
use crate::library::{AppearanceSnapshot, ThemeEntry, ThemeLibrary};
use crate::nav::ObjectKind;
use crate::objects::NameError;
use crate::overview::{Edge, MonitorInfo};
use crate::recap::{Partial, SaveView};
use crate::registry::Registry;
use crate::route::Router;
use crate::save::{
    AppearanceParams, CompositionParams, EffectImportParams, EffectsParams, EffectsPreviewParams,
    RawResponse, SaveBlocker, SaveError, SaveOutcome, SaveParams, SaveRequest, SaveScope,
    SaveTarget, SavedReport, Sent, ThemePreviewParams,
};

/// The content of the `SettingsSnapshot` that the model uses. The monitors and installed Modules
/// concern specific pages (Objects, Library), not the common state.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub revision: String,
    pub config: Value,
    pub registry: Value,
    pub appearance: Value,
    pub effects: Value,
}

/// The snapshot cannot be read.
#[derive(Debug)]
pub enum AdoptError {
    Registry(serde_json::Error),
    Appearance(serde_json::Error),
}

impl std::fmt::Display for AdoptError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Registry(error) => write!(formatter, "invalid registry in snapshot: {error}"),
            Self::Appearance(error) => write!(formatter, "invalid appearance in snapshot: {error}"),
        }
    }
}

impl std::error::Error for AdoptError {}

/// The core's response does not have the shape of a `settings.save` response.
#[derive(Debug)]
pub struct ResponseError(pub serde_json::Error);

impl std::fmt::Display for ResponseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "invalid settings.save response: {}", self.0)
    }
}

impl std::error::Error for ResponseError {}

/// Why a Theme document does not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenDocumentError {
    /// The Theme draft covers one document at a time: the modified one must
    /// first be saved or abandoned. The view offers Save, Discard or Cancel, then calls
    /// [`SettingsModel::open_document_discarding`] or saves first.
    UnsavedDraft,
    UnknownDocument(String),
}

/// Where the modified document stands relative to the draft composition (R2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentActivity {
    /// It is the composition's base Theme.
    ActiveBase,
    /// It is an active layer; `order` counts from 0 (the last wins).
    ActiveLayer { order: usize },
    /// Neither base nor active layer: the "this Theme is not active" banner.
    Inactive,
}

/// The modified document and its situation in the composition.
#[derive(Clone, Copy, Debug)]
pub struct EditedDocument<'a> {
    pub entry: &'a ThemeEntry,
    pub activity: DocumentActivity,
}

/// The Settings state.
#[derive(Clone, Debug, Default)]
pub struct SettingsModel {
    registry: Registry,
    config_schema: ConfigSchema,
    config: ConfigDraft,
    appearance_available: bool,
    appearance_reason: String,
    material_support: Option<crate::material_support::MaterialSupport>,
    library: Option<ThemeLibrary>,
    library_error: String,
    theme: ThemeDraft,
    /// The layers being edited, beside the Theme draft.
    layers: LayerDrafts,
    /// The renames of instances not yet told to the history of the Look face, oldest first.
    instance_renames: Vec<(String, String)>,
    composition: CompositionDraft,
    effects: EffectsDraft,
    router: Router,
    /// The installed Modules (`modules` projection, Library).
    modules: crate::catalog::ModuleLibrary,
    /// The Setups of the library (`setups` projection, Library).
    setups: crate::catalog::SetupLibrary,
    /// The Setup being tried on and what was written for it; `None` when none is.
    try_on: Option<crate::setup::TryOn>,
    /// The configuration draft's instance renames and deletions, in order.
    /// Each migrated or removed its instance's references in the Effects draft
    /// ([`SettingsModel::rename_instance`], [`SettingsModel::delete_instance`]); a Discard of the
    /// section undoes them, a Save of the configuration makes them final.
    surface_edits: Vec<SurfaceEdit>,
    /// The drafts that the last snapshot adoption discarded, replayable as long as nothing
    /// is modified ([`SettingsModel::restore_dropped_drafts`]).
    dropped: Option<dropped::DroppedDrafts>,
    dropped_serial: u64,
    /// How the core read `gloof.toml`, from the last snapshot.
    config_load: loof_ipc::settings::ConfigLoad,
    /// The answers the draft holds to the updates of the shipped Themes and layers, by identifier:
    /// the Save sends them as `theme_updates`.
    pub(crate) update_answers: BTreeMap<String, crate::updates::UpdateAnswer>,
    /// The conflicts given to gloof (`Use gloof's`), by Theme, while its update waits.
    pub(crate) use_shipped: BTreeMap<String, BTreeSet<String>>,
    /// Counts the registries adopted: the key of what was read from the one in place.
    registry_serial: u64,
    /// The Effects catalog last read, and what it was read from ([`SettingsModel::effects_catalog`]).
    pub(crate) catalog_memo: crate::effects::CatalogMemo,
}

/// A rename or deletion of an instance in the configuration draft, with what it changed
/// in the Effects draft.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
enum SurfaceEdit {
    Renamed {
        kind: ObjectKind,
        from: String,
        to: String,
    },
    Deleted {
        kind: ObjectKind,
        name: String,
        /// The references the Effects draft lost, if it held any.
        purged: Option<crate::effects::PurgedReferences>,
        /// What the layers of the draft lost.
        layers: crate::drafts::TargetRemoval,
    },
}

/// What a drop of an object on an edge of Home did, for the toast to say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placed {
    /// It was in standby and is back on the desktop (`main-dock back on Screen 2 · Bottom`).
    Back,
    /// It was on the desktop, or without its screen, and is somewhere else (`moved to`).
    Moved,
}

/// What `Undo` of a gesture of Home on an object takes back besides the configuration draft
/// ([`SettingsModel::undo_instance_gesture`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceUndo {
    /// Nothing else: a standby, a way back, a move.
    Draft,
    /// The copy of a `Duplicate`, which the layers that targeted the original target too.
    Duplicated(String),
    /// The instance a `Remove` took, whose references the layers and the Effects lost.
    Deleted(String),
}

impl SurfaceEdit {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Renamed { kind, .. } | Self::Deleted { kind, .. } => *kind,
        }
    }
}

/// The drafts a save reads: the model's own, or the baselines plus the checked changes of a
/// recap (a partial save).
struct Source<'a> {
    config: &'a ConfigDraft,
    theme: &'a ThemeDraft,
    layers: &'a LayerDrafts,
    effects: &'a EffectsDraft,
    change: crate::drafts::CompositionChange,
    composition_dirty: bool,
    /// The Themes whose answer to an update goes out: `None`, every answer the draft holds.
    updates: Option<&'a BTreeSet<String>>,
}

impl<'a> Source<'a> {
    fn of(model: &'a SettingsModel, partial: Option<&'a Partial>) -> Self {
        match partial {
            Some(partial) => Self {
                config: &partial.config,
                theme: &partial.theme,
                layers: &partial.layers,
                effects: &partial.effects,
                change: partial.change.clone(),
                composition_dirty: !partial.change.is_empty(),
                updates: Some(&partial.updates),
            },
            None => Self {
                config: &model.config,
                theme: &model.theme,
                layers: &model.layers,
                effects: &model.effects,
                change: model.composition.change(),
                composition_dirty: model.composition.is_dirty(),
                updates: None,
            },
        }
    }
}

impl SettingsModel {
    /// Changes each time a registry is adopted.
    pub(crate) fn registry_serial(&self) -> u64 {
        self.registry_serial
    }

    /// The answers to updates a save sends: those the recap keeps checked.
    fn sent_update_params(
        &self,
        source: &Source<'_>,
    ) -> BTreeMap<String, crate::save::ThemeUpdateParams> {
        let mut params = self.theme_update_params();
        if let Some(kept) = source.updates {
            params.retain(|id, _| kept.contains(id));
        }
        params
    }

    pub fn new() -> Self {
        Self::default()
    }

    // -----------------------------------------------------------------------------------------
    // Snapshot adoption
    // -----------------------------------------------------------------------------------------

    /// Adopts a core snapshot: the three baselines and drafts restart from what the core
    /// says. The modified Theme document is kept if it still exists. The current route is not
    /// touched: a restarted core is picked up in the current view. The discarded drafts stay
    /// replayable on the new state as long as nothing is modified
    /// ([`SettingsModel::dropped_drafts`], [`SettingsModel::restore_dropped_drafts`]).
    pub fn adopt_snapshot(&mut self, snapshot: &Snapshot) -> Result<(), AdoptError> {
        // What the adoption discards stays replayable (`restore_dropped_drafts`); a Try on is among
        // it: the drafts it wrote are gone, there is nothing left to go back from.
        let captured = self.capture_drafts();
        self.try_on = None;
        let registry = Registry::from_value(&snapshot.registry).map_err(AdoptError::Registry)?;
        let preferred = self.theme.document_id().map(str::to_owned);
        self.config_schema = ConfigSchema::from_registry(&registry);
        self.registry = registry;
        self.registry_serial += 1;
        self.config = ConfigDraft::new(snapshot.config.clone(), Some(snapshot.revision.clone()));
        self.surface_edits.clear();
        self.layers = LayerDrafts::default();
        // The answers to updates are drafts too: set aside with the rest, they come back with it.
        self.update_answers.clear();
        self.adopt_appearance(&snapshot.appearance, preferred.as_deref())
            .map_err(AdoptError::Appearance)?;
        self.adopt_effects(&snapshot.effects);
        self.keep_dropped(captured);
        Ok(())
    }

    /// Adopts how the core read `gloof.toml`, told with the snapshot.
    pub fn adopt_config_load(&mut self, load: loof_ipc::settings::ConfigLoad) {
        self.config_load = load;
    }

    /// The banner telling how the core read `gloof.toml`; `None` when the file loaded whole.
    pub fn config_load_notice(&self) -> Option<crate::config_load::ConfigLoadNotice> {
        crate::config_load::notice(&self.config_load)
    }

    /// Adopts the `appearance` projection (`adoptAppearance`): the library, the active composition
    /// and the modified document, `preferred` if it exists, otherwise the active base Theme.
    pub fn adopt_appearance(
        &mut self,
        appearance: &Value,
        preferred: Option<&str>,
    ) -> Result<(), serde_json::Error> {
        let snapshot: AppearanceSnapshot = serde_json::from_value(appearance.clone())?;
        self.appearance_available = snapshot.available;
        self.appearance_reason = snapshot.reason.unwrap_or_default();
        self.material_support = snapshot.material_support;
        self.library_error = snapshot.library_error.unwrap_or_default();
        self.library = snapshot.library;
        self.composition = CompositionDraft::new(match &self.library {
            Some(library) => Composition {
                base: library.active_theme.clone(),
                layers: library.active_layers.clone(),
                targets: library.layer_targets.clone(),
            },
            None => Composition::default(),
        });
        let chosen = self.library.as_ref().and_then(|library| {
            preferred
                .filter(|id| library.theme(id).is_some())
                .or(library.active_theme.as_deref())
                .and_then(|id| library.theme(id))
        });
        self.theme = match chosen {
            Some(entry) => ThemeDraft::load(document_of(entry)),
            None => ThemeDraft::load(ThemeDocument {
                id: None,
                revision: snapshot.revision,
                values: snapshot.values,
                name: String::new(),
                description: String::new(),
            }),
        };
        Ok(())
    }

    /// Adopts the Effects state received from the core (`adoptEffects`).
    pub fn adopt_effects(&mut self, effects: &Value) {
        self.effects = EffectsDraft::adopt(effects);
        self.effects
            .set_theme_tokens(crate::effect_tokens::theme_tokens_of_registry(
                &self.registry,
            ));
    }

    // -----------------------------------------------------------------------------------------
    // Access
    // -----------------------------------------------------------------------------------------

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn config_schema(&self) -> &ConfigSchema {
        &self.config_schema
    }

    pub fn config(&self) -> &ConfigDraft {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut ConfigDraft {
        &mut self.config
    }

    pub fn theme(&self) -> &ThemeDraft {
        &self.theme
    }

    pub fn theme_mut(&mut self) -> &mut ThemeDraft {
        &mut self.theme
    }

    /// The layers being edited.
    pub fn layers(&self) -> &LayerDrafts {
        &self.layers
    }

    pub fn layers_mut(&mut self) -> &mut LayerDrafts {
        &mut self.layers
    }

    /// The names of the instances of the configuration draft.
    pub fn instance_names(&self) -> Vec<&str> {
        surface_names(self.config.draft())
    }

    /// The renames of instances (and their undoing) since the last call, oldest first: the history of
    /// the Look face follows them.
    pub fn take_instance_renames(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.instance_renames)
    }

    /// The names of the instances of the type in the configuration draft.
    pub fn instance_names_of(&self, kind: crate::nav::ObjectKind) -> Vec<String> {
        self.config()
            .draft()
            .get("surface")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|surface| surface.get("type").and_then(Value::as_str) == Some(kind.type_key()))
            .filter_map(|surface| surface.get("name").and_then(Value::as_str))
            .map(str::to_owned)
            .collect()
    }

    /// How many instances of the type there are in the configuration draft.
    pub fn instance_count(&self, kind: crate::nav::ObjectKind) -> usize {
        self.instance_names_of(kind).len()
    }

    /// A layer was written, started or removed since the last Save (a started layer with no setting
    /// is nothing).
    pub fn layers_dirty(&self) -> bool {
        self.layers.is_dirty()
    }

    /// How many settings of the layers differ from what the library has.
    fn layer_change_count(&self) -> usize {
        self.layers
            .dirty_ids()
            .map(|id| {
                let (draft, saved) = (self.layer_values(id), self.layer_saved_values(id));
                let changed = draft
                    .keys()
                    .chain(saved.keys())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .filter(|key| draft.get(*key) != saved.get(*key))
                    .count();
                let renamed = usize::from(self.layers.name(id) != self.layers.baseline_name(id));
                changed + renamed.min(1)
            })
            .sum()
    }

    pub fn composition(&self) -> &CompositionDraft {
        &self.composition
    }

    pub fn composition_mut(&mut self) -> &mut CompositionDraft {
        &mut self.composition
    }

    pub fn effects(&self) -> &EffectsDraft {
        &self.effects
    }

    pub fn effects_mut(&mut self) -> &mut EffectsDraft {
        &mut self.effects
    }

    pub fn router(&self) -> &Router {
        &self.router
    }

    pub fn router_mut(&mut self) -> &mut Router {
        &mut self.router
    }

    pub fn library(&self) -> Option<&ThemeLibrary> {
        self.library.as_ref()
    }

    pub fn library_error(&self) -> &str {
        &self.library_error
    }

    pub fn appearance_available(&self) -> bool {
        self.appearance_available
    }

    pub fn appearance_unavailable_reason(&self) -> &str {
        &self.appearance_reason
    }

    /// Settings' notice about a background material, based on the core's verdict.
    pub fn material_availability(&self, material: &str) -> crate::material_support::Availability {
        crate::material_support::availability(self.material_support.as_ref(), material)
    }

    // -----------------------------------------------------------------------------------------
    // Modified Theme document and composition (R2)
    // -----------------------------------------------------------------------------------------

    /// The document being modified and its situation in the draft composition. The
    /// composition is another state: [`SettingsModel::composition`].
    pub fn edited_document(&self) -> Option<EditedDocument<'_>> {
        let id = self.theme.document_id()?;
        let entry = self.library.as_ref()?.theme(id)?;
        let draft = self.composition.draft();
        let activity = if entry.is_layer() {
            draft
                .layers
                .iter()
                .position(|layer| layer == id)
                .map_or(DocumentActivity::Inactive, |order| {
                    DocumentActivity::ActiveLayer { order }
                })
        } else if draft.base.as_deref() == Some(id) {
            DocumentActivity::ActiveBase
        } else {
            DocumentActivity::Inactive
        };
        Some(EditedDocument { entry, activity })
    }

    /// The Theme document Carve's `Look` edits: the base of the draft composition. A layer is not
    /// "the active Theme" here, it has its own sheet in the Library. `None` before the library
    /// is known.
    pub fn active_theme_id(&self) -> Option<&str> {
        self.composition.draft().base.as_deref()
    }

    /// [`SettingsModel::resolve_path`] for a route already read.
    ///
    /// A Library page lands on the tab its item lives in: `library/themes/<layer>`, the route of a
    /// layer before the `Layers` tab existed, lands on `Layers`, the page of the column.
    pub fn resolve_route(&self, route: &crate::route::Route) -> crate::route::legacy::Landing {
        use crate::route::legacy::{Landing, resolve};
        match resolve(route, self.active_theme_id()) {
            Landing::Page(page) => {
                let page = crate::catalog::canonical_route(self, page);
                if page != *route
                    && matches!(
                        page.element(),
                        crate::route::Element::Library {
                            tab: crate::route::LibraryTab::Layers,
                            ..
                        }
                    )
                {
                    return resolve(&page, self.active_theme_id());
                }
                Landing::Page(page)
            }
            carve => carve,
        }
    }

    /// Opens another Theme document. Refused as long as the current document is modified: the view
    /// then offers Save, Discard or Cancel. Reopening the current document
    /// is always allowed and loses nothing.
    pub fn open_document(&mut self, theme_id: &str) -> Result<(), OpenDocumentError> {
        let entry = self.document_entry(theme_id)?;
        if self.theme.document_id() == Some(theme_id) {
            return Ok(());
        }
        if self.theme.is_dirty() {
            return Err(OpenDocumentError::UnsavedDraft);
        }
        self.theme = ThemeDraft::load(entry);
        Ok(())
    }

    fn document_entry(&self, theme_id: &str) -> Result<ThemeDocument, OpenDocumentError> {
        self.library
            .as_ref()
            .and_then(|library| library.theme(theme_id))
            .map(document_of)
            .ok_or_else(|| OpenDocumentError::UnknownDocument(theme_id.to_owned()))
    }

    // -----------------------------------------------------------------------------------------
    // Pending changes and cost
    // -----------------------------------------------------------------------------------------

    /// The modified configuration paths, each attributed to its entry.
    pub fn config_changes(&self) -> Vec<ConfigChange> {
        config_diff::diff(self.config.baseline(), self.config.draft())
    }

    fn theme_change_count(&self) -> usize {
        let baseline = self.theme.baseline_values();
        let values = self.theme.values();
        let keys: BTreeSet<&String> = baseline.keys().chain(values.keys()).collect();
        let changed_values = keys
            .into_iter()
            .filter(|key| baseline.get(*key) != values.get(*key))
            .count();
        let change = self.composition.change();
        changed_values
            + self.layer_change_count()
            + usize::from(self.theme.name().trim() != self.theme.baseline_name())
            + usize::from(self.theme.description().trim() != self.theme.baseline_description())
            + usize::from(change.base.is_some())
            + usize::from(change.layers.is_some())
            + usize::from(change.targets.is_some())
            + self.update_answer_count()
    }

    /// The answers to updates that are a change of their own: a `Keep mine`, and any answer for a
    /// Theme that is not on the desktop. On the desktop, `Update` and `Go back` are counted by the
    /// values they change in the draft.
    fn update_answer_count(&self) -> usize {
        self.update_answers
            .iter()
            .filter(|(id, answer)| {
                **answer == crate::updates::UpdateAnswer::Keep || !self.update_is_on_desktop(id)
            })
            .count()
    }

    fn effects_change_count(&self) -> usize {
        // Assignments are compared by Effect, not by position.
        fn keyed(list: &[Value]) -> Vec<(String, &Value)> {
            list.iter()
                .enumerate()
                .map(|(index, assignment)| {
                    let name = assignment
                        .get("effect")
                        .and_then(Value::as_str)
                        .map_or_else(|| format!("#{index}"), str::to_owned);
                    (name, assignment)
                })
                .collect()
        }
        fn find<'a>(list: &[(String, &'a Value)], name: &str) -> Option<&'a Value> {
            list.iter()
                .find(|(candidate, _)| candidate == name)
                .map(|(_, value)| *value)
        }
        let before = keyed(&self.effects.baseline().assignments);
        let after = keyed(&self.effects.draft().assignments);
        let names: BTreeSet<&str> = before
            .iter()
            .chain(after.iter())
            .map(|(name, _)| name.as_str())
            .collect();
        let changed_assignments = names
            .into_iter()
            .filter(|name| find(&before, name) != find(&after, name))
            .count();
        changed_assignments + self.effects.imports().len() + self.effects.deletions().len()
    }

    /// The modified sections, in sidebar order, each with its cost and its number of
    /// changes (`pendingChanges()`). The Library never appears there: its actions
    /// are immediate, outside the draft.
    pub fn pending_changes(&self) -> Vec<PendingChange> {
        let mut counts: std::collections::BTreeMap<Entry, usize> =
            std::collections::BTreeMap::new();
        for change in self.config_changes() {
            *counts.entry(change.entry).or_default() += 1;
        }
        if self.theme.is_dirty()
            || self.composition.is_dirty()
            || self.layers_dirty()
            || !self.update_answers.is_empty()
        {
            counts.insert(Entry::Theme, self.theme_change_count().max(1));
        }
        if self.effects.is_dirty() {
            counts.insert(Entry::Effects, self.effects_change_count().max(1));
        }
        counts
            .into_iter()
            .map(|(entry, count)| PendingChange {
                entry,
                cost: if entry.is_config() && self.config_applies_live() {
                    Cost::Live
                } else {
                    entry.cost()
                },
                label: entry.label(),
                count,
            })
            .collect()
    }

    /// Is anything at all pending: the confirmation on close.
    pub fn has_pending_changes(&self) -> bool {
        self.config.is_dirty()
            || self.theme.is_dirty()
            || self.layers_dirty()
            || self.composition.is_dirty()
            || self.effects.is_dirty()
            || !self.update_answers.is_empty()
    }

    /// Live changes are pending (Theme, composition, Effects, or answers to Theme updates).
    pub fn has_live_changes(&self) -> bool {
        self.theme.is_dirty()
            || self.layers_dirty()
            || self.composition.is_dirty()
            || self.effects.is_dirty()
            || !self.update_answers.is_empty()
    }

    /// The configuration draft only changes Module options the running shell applies without a
    /// restart: the core then pushes them to the surfaces instead of restarting.
    pub fn config_applies_live(&self) -> bool {
        loof_ipc::live_config::differs_only_by_live_options(
            self.config.baseline(),
            self.config.draft(),
            &self.config_schema().live_options(),
        )
    }

    /// The page shows options that apply without a restart: the Module defaults of a type
    /// that has some, or an instance, whose Modules come and go without one and may hold
    /// live options. Its ↻ marker then gains a ◐.
    pub fn page_holds_live_options(&self, element: &crate::route::Element) -> bool {
        use crate::route::{Element, ObjectTarget};
        let live = self.config_schema.live_options();
        let is_live = |kind: &str| live.modules.iter().any(|(module, _)| module == kind);
        let name = match element {
            Element::ModuleDefaults(Some(module)) => return is_live(module),
            Element::Docks(Some(ObjectTarget::Instance { name, .. }))
            | Element::StatusBars(Some(ObjectTarget::Instance { name, .. })) => name,
            _ => return false,
        };
        let draft = self.config.draft();
        let surfaces = draft.get("surface").and_then(Value::as_array);
        let Some(surface) = surfaces
            .into_iter()
            .flatten()
            .find(|surface| surface.get("name").and_then(Value::as_str) == Some(name.as_str()))
        else {
            return false;
        };
        live.composition
            || ["start", "center", "end"]
                .iter()
                .filter_map(|zone| surface.get(*zone)?.as_array())
                .flatten()
                .filter_map(|module| module.as_str().or_else(|| module.get("type")?.as_str()))
                .any(is_live)
    }

    /// The cost of what is pending: `Restart` if the configuration is, unless all its changes
    /// apply live; `Live` if only live changes are; `None` otherwise.
    pub fn pending_cost(&self) -> Option<Cost> {
        if self.config.is_dirty() && !self.config_applies_live() {
            Some(Cost::Restart)
        } else if self.config.is_dirty() || self.has_live_changes() {
            Some(Cost::Live)
        } else {
            None
        }
    }

    /// The label of the adaptive button: **Save and restart** as soon as the
    /// configuration is modified, **Save** if only live changes are, nothing if there is nothing to
    /// save.
    pub fn save_label(&self) -> Option<SaveLabel> {
        match self.pending_cost()? {
            Cost::Restart => Some(SaveLabel::SaveAndRestart),
            _ => Some(SaveLabel::Save),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Discard
    // -----------------------------------------------------------------------------------------

    /// Abandons the changes of an entry and leaves the others intact. For Theme: the
    /// modified document and the composition. For a configuration entry: its subtree
    /// from the baseline.
    pub fn discard_entry(&mut self, entry: Entry) {
        self.note_discard(&format!("{entry:?}").to_lowercase());
        match entry {
            Entry::Theme => {
                self.theme.discard();
                self.layers.discard();
                self.composition.discard();
            }
            Entry::Effects => self.effects.discard(),
            config_entry => {
                match config_entry {
                    Entry::StatusBars => self.undo_surface_edits(Some(ObjectKind::StatusBar)),
                    Entry::Docks => self.undo_surface_edits(Some(ObjectKind::Dock)),
                    _ => {}
                }
                let baseline = self.config.baseline().clone();
                self.config.edit_quietly(|draft| {
                    config_diff::restore_entry(&baseline, draft, config_entry);
                });
            }
        }
    }

    /// Renames an instance of the configuration draft and migrates its references in the Effects
    /// draft (`scope.ids` of a "surfaces" scope, key `overrides.<name>`), so that the assignments
    /// follow the instance. Returns the canonical name, or the reason for the refusal (the draft
    /// does not change). The core validates these references against the candidate configuration of
    /// the same Save; see [`crate::effects::rename_surface_references`].
    pub fn rename_instance(
        &mut self,
        kind: ObjectKind,
        from: &str,
        to_raw: &str,
    ) -> Result<String, NameError> {
        let mut outcome = Ok(from.to_owned());
        self.config.edit_quietly(|config| {
            outcome = crate::objects::rename_instance(config, kind, from, to_raw)
        });
        let renamed = outcome?;
        if renamed != from {
            self.config.note_activity(loof_ipc::activity::Event::new(
                "object_renamed",
                serde_json::json!({
                    "kind": if kind == ObjectKind::Dock { "dock" } else { "bar" },
                    "from": from,
                    "to": renamed,
                }),
            ));
            // The layers that target it follow.
            self.composition.rename_target(from, &renamed);
            self.instance_renames
                .push((from.to_owned(), renamed.clone()));
            self.surface_edits.push(SurfaceEdit::Renamed {
                kind,
                from: from.to_owned(),
                to: renamed.clone(),
            });
            if self.effects.is_available() {
                self.effects.edit(|content| {
                    crate::effects::rename_surface_references(content, from, &renamed)
                });
            }
        }
        Ok(renamed)
    }

    /// Duplicates an instance of the configuration draft right after it, under a free name. The copy
    /// keeps the style of the original: every layer that targets the original by its name targets the
    /// copy too, in the same draft. Returns the name of the copy.
    pub fn duplicate_instance(&mut self, kind: ObjectKind, name: &str) -> Option<String> {
        let mut copy = None;
        self.config
            .edit(|config| copy = crate::objects::duplicate_instance(config, kind, name));
        let copy = copy?;
        self.composition.copy_target(name, &copy);
        Some(copy)
    }

    /// The instances on the desktop whose screen is missing among the core's `monitors`, those Home
    /// sets apart under `Display not available`: they have no window. Nothing while the screens
    /// are not known (none has a rectangle): then nothing says one is missing.
    pub fn unseen_instances(&self, monitors: &[MonitorInfo]) -> Vec<String> {
        if !monitors.iter().any(|monitor| monitor.bounds.is_some()) {
            return Vec::new();
        }
        self.screen_map(monitors)
            .offscreen
            .into_iter()
            .map(|object| object.name)
            .collect()
    }

    /// `Put in standby` is offered on an instance on the desktop when another one stays there, on a
    /// screen that is there (one without its screen does not keep Settings within reach).
    pub fn can_put_in_standby(
        &self,
        kind: ObjectKind,
        name: &str,
        monitors: &[MonitorInfo],
    ) -> bool {
        crate::objects::can_put_in_standby(
            self.config.draft(),
            kind,
            name,
            &self.unseen_instances(monitors),
        )
    }

    /// `Remove` may take this instance: another surface remains, and one stays on the desktop on a
    /// screen that is there.
    pub fn can_delete_this_instance(
        &self,
        kind: ObjectKind,
        name: &str,
        monitors: &[MonitorInfo],
    ) -> bool {
        crate::objects::can_delete_this_instance(
            self.config.draft(),
            kind,
            name,
            &self.unseen_instances(monitors),
        )
    }

    /// `Put in standby` (`standby`) or `Back on the desktop` an instance of the configuration
    /// draft. It keeps everything it holds: its Effects, its layers and its pinned applications
    /// stay
    /// where they are. Returns false (nothing changes) for an unknown instance, one already there,
    /// or the last one on the desktop that can be seen among the core's `monitors`.
    pub fn set_instance_standby(
        &mut self,
        kind: ObjectKind,
        name: &str,
        standby: bool,
        monitors: &[MonitorInfo],
    ) -> bool {
        let unseen = self.unseen_instances(monitors);
        let mut changed = false;
        self.config.edit(|config| {
            changed = crate::objects::set_instance_standby(config, kind, name, standby, &unseen);
        });
        changed
    }

    /// Puts an instance on `edge` of the screen `target` (the `monitor` value of a screen of the map:
    /// `primary` or the core's target), from Home: out of standby, and on another screen or
    /// edge. Only what changes is written: `monitor` when the screen it resolves to among the core's
    /// `monitors` is another one (or is missing), `edge` when its effective edge is another one;
    /// nothing else of the instance moves. `None` when nothing changes (an unknown instance, or one
    /// let go where it already is).
    pub fn place_instance(
        &mut self,
        kind: ObjectKind,
        name: &str,
        monitors: &[MonitorInfo],
        target: &str,
        edge: Edge,
    ) -> Option<Placed> {
        let config = self.config.draft();
        crate::objects::find_instance(config, kind, name)?;
        let back = crate::objects::instance_in_standby(config, kind, name);
        let fields = crate::objects::instance_fields(self.registry(), config, kind, name);
        let effective = |key: &str| {
            fields
                .iter()
                .find(|field| field.key == key)
                .map(|field| field.effective_text())
                .unwrap_or_default()
        };
        let screens = crate::overview::map_screens(monitors);
        let (now, missing) = crate::overview::resolve_monitor(&screens, &effective("monitor"));
        let (to, _) = crate::overview::resolve_monitor(&screens, target);
        let monitor = (missing || now != to).then_some(target);
        let edge = (Edge::parse(&effective("edge"), kind) != edge).then_some(edge.key());
        let mut changed = false;
        self.config.edit(|config| {
            changed = crate::objects::place_instance(config, kind, name, monitor, edge);
        });
        changed.then_some(if back { Placed::Back } else { Placed::Moved })
    }

    /// Deletes an instance of the configuration draft and removes its references from the Effects
    /// draft (`scope.ids` of a "surfaces" scope, key `overrides.<name>`; an assignment that no
    /// longer targets anything is removed), so that the Save stores a library without a stale
    /// reference. The layers of the draft stop targeting it too: one that targeted it alone is
    /// switched off. Returns false (nothing changes) if the instance does not exist, if it is
    /// the last surface, or the last one on the desktop that can be seen among the core's
    /// `monitors`. A Discard of the section restores the references.
    pub fn delete_instance(
        &mut self,
        kind: ObjectKind,
        name: &str,
        monitors: &[MonitorInfo],
    ) -> bool {
        let unseen = self.unseen_instances(monitors);
        let mut deleted = false;
        self.config.edit(|config| {
            deleted = crate::objects::delete_instance(config, kind, name, &unseen);
        });
        if !deleted {
            return false;
        }
        let layers = self.composition.remove_target(name);
        let purged = if self.effects.is_available() {
            self.effects
                .edit(|content| crate::effects::purge_surface_references(content, name))
        } else {
            None
        };
        if purged.is_some() || !layers.is_empty() {
            self.surface_edits.push(SurfaceEdit::Deleted {
                kind,
                name: name.to_owned(),
                purged,
                layers,
            });
        }
        true
    }

    /// `Undo` on the toast of a gesture of Home on an object: the configuration draft
    /// goes back to `before`, as long as it is still `after`, what the gesture left; a copy takes its
    /// place in the layers with it, and a removed instance gets back the references the layers and
    /// the Effects draft lost. False (nothing changes) when the draft changed since.
    pub fn undo_instance_gesture(
        &mut self,
        before: &Value,
        after: &Value,
        undo: &InstanceUndo,
    ) -> bool {
        if self.config.draft() != after {
            return false;
        }
        match undo {
            InstanceUndo::Draft => {}
            InstanceUndo::Duplicated(copy) => {
                self.composition.remove_target(copy);
            }
            InstanceUndo::Deleted(name) => {
                let at = self.surface_edits.iter().rposition(
                    |edit| matches!(edit, SurfaceEdit::Deleted { name: gone, .. } if gone == name),
                );
                if let Some(at) = at {
                    let edit = self.surface_edits.remove(at);
                    self.undo_surface_edit(edit);
                }
            }
        }
        self.note_undo("object");
        self.config.set_draft(before.clone());
        true
    }

    /// Undoes the renames and deletions of the given type (all if `None`), from last to first:
    /// the references migrated in the Effects go back to the old name, the removed ones come back.
    fn undo_surface_edits(&mut self, kind: Option<ObjectKind>) {
        let mut kept = Vec::new();
        let edits = std::mem::take(&mut self.surface_edits);
        for edit in edits.into_iter().rev() {
            if kind.is_some_and(|kind| kind != edit.kind()) {
                kept.push(edit);
                continue;
            }
            self.undo_surface_edit(edit);
        }
        kept.reverse();
        self.surface_edits = kept;
    }

    /// Undoes one rename or deletion: what the layers and the Effects draft followed goes back.
    fn undo_surface_edit(&mut self, edit: SurfaceEdit) {
        // The layers that followed a renamed instance go back to its name first: they do not
        // depend on the Effects.
        if let SurfaceEdit::Renamed { from, to, .. } = &edit {
            self.composition.rename_target(to, from);
            self.instance_renames.push((to.clone(), from.clone()));
        }
        if let SurfaceEdit::Deleted { name, layers, .. } = &edit {
            self.composition.restore_target(name, layers);
        }
        if !self.effects.is_available() {
            return;
        }
        match edit {
            SurfaceEdit::Renamed { from, to, .. } => {
                self.effects
                    .edit(|content| crate::effects::rename_surface_references(content, &to, &from));
            }
            SurfaceEdit::Deleted {
                name,
                purged: Some(purged),
                ..
            } => {
                self.effects.edit(|content| {
                    crate::effects::restore_surface_references(content, &name, &purged);
                });
            }
            SurfaceEdit::Deleted { purged: None, .. } => {}
        }
    }

    /// After a partial save: keeps the renames and deletions the new baseline does not hold yet.
    fn retain_pending_surface_edits(&mut self) {
        let baseline = self.config.baseline();
        let has = |name: &str| {
            baseline
                .get("surface")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|surface| surface.get("name").and_then(Value::as_str) == Some(name))
        };
        self.surface_edits.retain(|edit| match edit {
            SurfaceEdit::Renamed { to, .. } => !has(to),
            SurfaceEdit::Deleted { name, .. } => has(name),
        });
    }

    // -----------------------------------------------------------------------------------------
    // Activity log
    // -----------------------------------------------------------------------------------------

    /// The gestures on the desktop, the Discards, the Undos and the refused Saves since the last
    /// call, oldest first. The application empties it after each change and sends the batch to the
    /// core, which keeps the log: nothing here writes or waits.
    pub fn take_activity(&mut self) -> Vec<loof_ipc::activity::Event> {
        self.config.take_activity()
    }

    /// A Discard of `scope` (`all`, or an entry). A Discard with nothing pending is not a gesture.
    fn note_discard(&mut self, scope: &str) {
        if self.has_pending_changes() {
            self.config.note_activity(loof_ipc::activity::Event::new(
                "discard",
                serde_json::json!({ "scope": scope }),
            ));
        }
    }

    /// An Undo of a gesture, named by its kind (`module`, `object`): the structural change it makes
    /// is queued apart, by the comparison, as any other.
    pub fn note_undo(&mut self, what: &str) {
        self.config.note_activity(loof_ipc::activity::Event::new(
            "undo",
            serde_json::json!({ "what": what }),
        ));
    }

    /// A Save that did not go to the core, and why: the words of [`SaveBlocker`], not its content.
    pub fn note_save_blocked(&mut self, blockers: &[SaveBlocker]) {
        let reasons: Vec<&str> = blockers
            .iter()
            .map(|blocker| match blocker {
                SaveBlocker::NothingToSave => "nothing_to_save",
                SaveBlocker::Conflict(_) => "conflict",
                SaveBlocker::MissingRevision(_) => "missing_revision",
                SaveBlocker::ThemeInvalid(_) => "theme_invalid",
                SaveBlocker::EffectsInvalid(_) => "effects_invalid",
                SaveBlocker::EffectsUnavailable => "effects_unavailable",
                SaveBlocker::SurfacesLost(_) => "surfaces_lost",
            })
            .collect();
        let lost: Vec<&String> = blockers
            .iter()
            .filter_map(|blocker| match blocker {
                SaveBlocker::SurfacesLost(names) => Some(names),
                _ => None,
            })
            .flatten()
            .collect();
        self.config.note_activity(loof_ipc::activity::Event::new(
            "save_blocked",
            serde_json::json!({ "reasons": reasons, "surfaces": lost }),
        ));
    }

    /// Abandons everything (`discardDraft`).
    pub fn discard_all(&mut self) {
        self.note_discard("all");
        self.undo_surface_edits(None);
        self.config.discard();
        self.theme.discard();
        self.layers.discard();
        self.composition.discard();
        self.effects.discard();
        self.update_answers.clear();
        self.use_shipped.clear();
    }

    // -----------------------------------------------------------------------------------------
    // Requests
    // -----------------------------------------------------------------------------------------

    /// What prevents saving this scope. Empty: the Save button is enabled.
    pub fn save_blockers(&self, scope: SaveScope) -> Vec<SaveBlocker> {
        self.save_blockers_with(scope, &SaveView::full())
    }

    /// What prevents saving this scope with this view: what the view leaves out is not checked.
    pub fn save_blockers_with(&self, scope: SaveScope, view: &SaveView<'_>) -> Vec<SaveBlocker> {
        let partial = view.partial(self);
        self.blockers_with(scope, view, &Source::of(self, partial.as_ref()))
    }

    /// [`Self::blockers_of`], and the surfaces the configuration going out would lose without the
    /// recap telling it.
    fn blockers_with(
        &self,
        scope: SaveScope,
        view: &SaveView<'_>,
        source: &Source<'_>,
    ) -> Vec<SaveBlocker> {
        let mut blockers = self.blockers_of(scope, source);
        if scope == SaveScope::All && source.config.is_dirty() {
            let lost = view.lost_surfaces(self, source.config.draft());
            if !lost.is_empty() {
                blockers.push(SaveBlocker::SurfacesLost(lost));
            }
        }
        blockers
    }

    fn blockers_of(&self, scope: SaveScope, source: &Source<'_>) -> Vec<SaveBlocker> {
        let send_config = scope == SaveScope::All && source.config.is_dirty();
        let send_theme = source.theme.is_dirty();
        let live_rest = scope != SaveScope::ThemeDocument;
        let send_effects = live_rest && source.effects.is_dirty();
        let send_composition = live_rest && source.composition_dirty;
        let sent_layers = if live_rest {
            layer_params(source.layers, &self.composition)
        } else {
            BTreeMap::new()
        };
        let send_updates = live_rest && !self.sent_update_params(source).is_empty();
        let mut blockers = Vec::new();
        if !(send_config
            || send_theme
            || send_effects
            || send_composition
            || send_updates
            || !sent_layers.is_empty())
        {
            return vec![SaveBlocker::NothingToSave];
        }
        if sent_layers
            .keys()
            .any(|id| source.layers.conflict(id).is_some())
        {
            blockers.push(SaveBlocker::Conflict(SaveTarget::Theme));
        }
        let mut check = |sent: bool,
                         target: SaveTarget,
                         conflict: Option<&Conflict>,
                         revision: Option<&str>| {
            if !sent {
                return;
            }
            if conflict.is_some() {
                blockers.push(SaveBlocker::Conflict(target));
            } else if revision.is_none() {
                blockers.push(SaveBlocker::MissingRevision(target));
            }
        };
        check(
            send_config,
            SaveTarget::Config,
            source.config.conflict(),
            source.config.revision(),
        );
        check(
            send_theme,
            SaveTarget::Theme,
            source.theme.conflict(),
            source.theme.revision(),
        );
        check(
            send_effects,
            SaveTarget::Effects,
            source.effects.conflict(),
            source.effects.revision(),
        );
        if send_theme {
            let issues = source.theme.issues();
            if !issues.is_empty() {
                blockers.push(SaveBlocker::ThemeInvalid(issues));
            }
        }
        if send_effects {
            if !source.effects.is_available() {
                blockers.push(SaveBlocker::EffectsUnavailable);
            }
            let issues = source.effects.local_issues();
            if !issues.is_empty() {
                blockers.push(SaveBlocker::EffectsInvalid(issues));
            }
        }
        blockers
    }

    /// Builds the `settings.save` request: full (everything that is modified) or live only
    /// (`config_changed: false`, without `config`).
    pub fn build_save(&self, scope: SaveScope) -> Result<SaveRequest, SaveError> {
        self.build_save_with(scope, &SaveView::full())
    }

    /// Builds the `settings.save` request for what `view` keeps: [`SaveView::full`] is
    /// [`SettingsModel::build_save`]; [`SaveView::kept`] sends the baselines plus the checked
    /// changes of the recap, and the others stay in their drafts, modified.
    pub fn build_save_with(
        &self,
        scope: SaveScope,
        view: &SaveView<'_>,
    ) -> Result<SaveRequest, SaveError> {
        let partial = view.partial(self);
        let source = Source::of(self, partial.as_ref());
        let blockers = self.blockers_with(scope, view, &source);
        if !blockers.is_empty() {
            return Err(SaveError { blockers });
        }
        let (config, theme, effects) = (source.config, source.theme, source.effects);
        let send_config = scope == SaveScope::All && config.is_dirty();
        let send_theme = theme.is_dirty();
        let live_rest = scope != SaveScope::ThemeDocument;
        let send_effects = live_rest && effects.is_dirty();
        let sent_layers = if live_rest {
            layer_params(source.layers, &self.composition)
        } else {
            BTreeMap::new()
        };
        let change = if live_rest {
            source.change.clone()
        } else {
            crate::drafts::CompositionChange::default()
        };

        let mut params = SaveParams {
            config_changed: send_config,
            expected_revision: None,
            config: None,
            appearance: None,
            effects: None,
            composition: None,
            layers: BTreeMap::new(),
            theme_updates: BTreeMap::new(),
        };
        let mut sent = Sent {
            layers: BTreeMap::new(),
            config: None,
            theme: None,
            effects: None,
            composition: None,
            partial: partial.is_some(),
        };
        if send_config {
            params.expected_revision = config.revision().map(str::to_owned);
            params.config = Some(config.draft().clone());
            sent.config = Some(config.draft().clone());
        }
        if send_theme {
            params.appearance = Some(AppearanceParams {
                theme_id: theme.document_id().map(str::to_owned),
                expected_revision: theme.revision().unwrap_or_default().to_owned(),
                values: theme.values().clone(),
                name: Some(theme.name().to_owned()).filter(|name| !name.is_empty()),
                description: theme.description().to_owned(),
            });
            sent.theme = Some(SentTheme {
                theme_id: theme.document_id().map(str::to_owned),
                values: theme.values().clone(),
                name: theme.name().to_owned(),
                description: theme.description().to_owned(),
            });
        }
        for (id, layer) in sent_layers {
            sent.layers
                .insert(id.clone(), (layer.values.clone(), layer.name.clone()));
            params.layers.insert(id, layer);
        }
        // The answers to the updates go with every save of the live drafts. A document of the desktop
        // that took an answer goes out with it; the core settles the others itself.
        if live_rest {
            params.theme_updates = self.sent_update_params(&source);
        }
        if send_effects {
            let draft = effects.draft();
            params.effects = Some(EffectsParams {
                expected_revision: effects.revision().unwrap_or_default().to_owned(),
                assignments: draft.assignments.clone(),
                imports: effects
                    .imports()
                    .iter()
                    .map(EffectImportParams::from)
                    .collect(),
                deletions: effects.deletions().to_vec(),
            });
            sent.effects = Some(SentEffects {
                content: draft.clone(),
                imports: effects.imports().to_vec(),
                deletions: effects.deletions().to_vec(),
            });
        }
        if !change.is_empty() {
            let active = self.composition.active();
            sent.composition = Some(Composition {
                base: change.base.clone().or_else(|| active.base.clone()),
                layers: change
                    .layers
                    .clone()
                    .unwrap_or_else(|| active.layers.clone()),
                targets: change
                    .targets
                    .clone()
                    .unwrap_or_else(|| active.targets.clone()),
            });
            params.composition = Some(CompositionParams {
                base: change.base,
                layers: change.layers,
                targets: change.targets,
            });
        }
        Ok(SaveRequest {
            scope,
            params,
            sent,
        })
    }

    /// The live preview of the Theme draft and the candidate composition
    /// (`settings.theme.preview`), or `None` when neither is modified.
    ///
    /// A document that is not in the draft composition is **not** previewed
    /// (mockup 2, decision 7): the core would apply it as the base. Its draft stays modified,
    /// counted and savable; the preview starts when "Use as base" brings it in.
    pub fn theme_preview_params(&self) -> Option<ThemePreviewParams> {
        let in_composition = self
            .edited_document()
            .is_some_and(|document| document.activity != DocumentActivity::Inactive);
        let theme_dirty = self.theme.is_dirty() && in_composition;
        let change = self.composition.change();
        // The layers being edited are part of what the surfaces show.
        let layers = layer_params(&self.layers, &self.composition);
        if !theme_dirty && change.is_empty() && layers.is_empty() {
            return None;
        }
        let theme_id = if theme_dirty {
            self.theme.document_id().map(str::to_owned)
        } else {
            None
        };
        Some(ThemePreviewParams {
            values: theme_id.is_some().then(|| self.theme.values().clone()),
            theme_id,
            composition: (!change.is_empty()).then_some(CompositionParams {
                base: change.base,
                layers: change.layers,
                targets: change.targets,
            }),
            layers,
        })
    }

    /// The three previews of what a Save of `kept` would send: while the sheet of Save is
    /// open, the desktop shows the checked changes alone, so that unchecking one is seen at once.
    /// With every change checked they are the previews of the drafts.
    pub fn preview_params_kept(
        &self,
        kept: &crate::recap::Kept,
    ) -> (
        Option<ThemePreviewParams>,
        Option<EffectsPreviewParams>,
        Option<Value>,
    ) {
        let Some(partial) = crate::recap::SaveView::kept(kept).partial(self) else {
            return (
                self.theme_preview_params(),
                self.effects_preview_params(),
                self.config_preview_params(),
            );
        };
        let in_composition = self
            .edited_document()
            .is_some_and(|document| document.activity != DocumentActivity::Inactive);
        let theme_dirty = partial.theme.is_dirty() && in_composition;
        let layers = layer_params(&partial.layers, &partial.composition);
        let change = partial.change;
        let theme = (theme_dirty || !change.is_empty() || !layers.is_empty()).then(|| {
            let theme_id = if theme_dirty {
                self.theme.document_id().map(str::to_owned)
            } else {
                None
            };
            ThemePreviewParams {
                values: theme_id.is_some().then(|| partial.theme.values().clone()),
                theme_id,
                composition: (!change.is_empty()).then_some(CompositionParams {
                    base: change.base,
                    layers: change.layers,
                    targets: change.targets,
                }),
                layers,
            }
        });
        let effects = (partial.effects.is_dirty()
            && self.effects.is_available()
            && self.effects.local_issues().is_empty())
        .then(|| EffectsPreviewParams {
            assignments: partial.effects.draft().assignments.clone(),
            imports: partial
                .effects
                .imports()
                .iter()
                .map(EffectImportParams::from)
                .collect(),
            deletions: partial.effects.deletions().to_vec(),
        });
        let config = partial
            .config
            .is_dirty()
            .then(|| serde_json::json!({ "config": partial.config.draft() }));
        (theme, effects, config)
    }

    /// The preview of the configuration draft on the surfaces (`settings.config.preview`):
    /// `{ config }` while the draft is modified, `None` otherwise. Of a draft that also needs a
    /// restart, the core shows the live part alone: each option a restart applies says so
    /// on its line.
    pub fn config_preview_params(&self) -> Option<Value> {
        self.config
            .is_dirty()
            .then(|| serde_json::json!({ "config": self.config.draft() }))
    }

    /// The live preview of the Effects draft (`settings.effects.preview`), or `None` when it is
    /// clean, unavailable, or its local parameters are invalid (the core would answer
    /// `invalid`: the previous preview would stay in place, without showing anything more).
    pub fn effects_preview_params(&self) -> Option<EffectsPreviewParams> {
        if !self.effects.is_dirty()
            || !self.effects.is_available()
            || !self.effects.local_issues().is_empty()
        {
            return None;
        }
        Some(EffectsPreviewParams {
            assignments: self.effects.draft().assignments.clone(),
            imports: self
                .effects
                .imports()
                .iter()
                .map(EffectImportParams::from)
                .collect(),
            deletions: self.effects.deletions().to_vec(),
        })
    }

    // -----------------------------------------------------------------------------------------
    // Responses
    // -----------------------------------------------------------------------------------------

    /// Applies the core's response to `request`. Baselines only advance for what the request
    /// sent, to the value sent; a live-only save therefore touches neither the
    /// baseline nor the configuration revision.
    pub fn apply_save_response(
        &mut self,
        request: &SaveRequest,
        response: &Value,
    ) -> Result<SaveOutcome, ResponseError> {
        let raw: RawResponse = serde_json::from_value(response.clone()).map_err(ResponseError)?;
        match raw.status.as_str() {
            "saved" => Ok(SaveOutcome::Saved(self.apply_saved(request, raw))),
            "conflict" if raw.conflict_target.as_deref() == Some("layer") => {
                // A layer changed under the client: its draft is stale, nothing else is.
                let conflict = Conflict {
                    current_revision: raw.current_layer_revision.clone(),
                };
                if let Some(id) = raw.conflict_layer.as_deref() {
                    self.layers.set_conflict(id, conflict);
                }
                Ok(SaveOutcome::Conflict {
                    target: Some(SaveTarget::Theme),
                    current_revision: raw.current_layer_revision,
                })
            }
            "conflict" => {
                let target = raw.conflict_target();
                let current_revision = match target {
                    Some(SaveTarget::Config) => raw.current_revision.clone(),
                    Some(SaveTarget::Theme) => raw.current_appearance_revision.clone(),
                    Some(SaveTarget::Effects) => raw.current_effects_revision.clone(),
                    None => None,
                };
                let conflict = Conflict {
                    current_revision: current_revision.clone(),
                };
                let sent = &request.sent;
                // Without a precise target, everything that went out is suspect, like the JS global
                // flag.
                if sent.config.is_some() && target.is_none_or(|t| t == SaveTarget::Config) {
                    self.config.set_conflict(conflict.clone());
                }
                if sent.theme.is_some() && target.is_none_or(|t| t == SaveTarget::Theme) {
                    self.theme.set_conflict(conflict.clone());
                }
                if sent.effects.is_some() && target.is_none_or(|t| t == SaveTarget::Effects) {
                    self.effects.set_conflict(conflict);
                }
                Ok(SaveOutcome::Conflict {
                    target,
                    current_revision,
                })
            }
            _ => Ok(SaveOutcome::Invalid {
                issues: raw.issues,
                effect_conflicts: raw.effect_conflicts,
            }),
        }
    }

    fn apply_saved(&mut self, request: &SaveRequest, raw: RawResponse) -> SavedReport {
        let sent = &request.sent;
        if let Some(config) = &sent.config {
            self.config.mark_saved(config.clone(), raw.revision.clone());
            // The core has the new configuration: the renames are final. A partial save only made
            // final what it sent; the other renames and deletions stay to be undone.
            if sent.partial {
                self.retain_pending_surface_edits();
            } else {
                self.surface_edits.clear();
            }
            // The file now holds what Settings sent: no value is set aside any more.
            self.config_load.set_aside.clear();
        }
        for (id, sent_answer) in &request.params.theme_updates {
            // The core settled it: the draft no longer holds the answer. Until the library the core
            // answers is read below, the entry says what the answer did.
            self.update_answers.remove(id);
            self.use_shipped.remove(id);
            if let Some(entry) = self
                .library
                .as_mut()
                .and_then(|library| library.theme_mut(id))
            {
                match sent_answer.answer.as_str() {
                    "update" => {
                        if let Some(update) = entry.update.take() {
                            entry.version = Some(update.to);
                            entry.shipped_in = update.shipped_in;
                        }
                    }
                    "keep" => entry.update = None,
                    _ => entry.before = None,
                }
            }
        }
        if let Some(sent_theme) = &sent.theme {
            self.theme.mark_saved(
                sent_theme,
                SavedTheme {
                    revision: raw.appearance_revision.clone(),
                    name: raw.appearance_name.clone(),
                    description: raw.appearance_description.clone(),
                    values: raw.appearance_values.clone(),
                },
            );
            self.update_library_entry(sent_theme, &raw);
        }
        // The layers the core wrote: each draft becomes its baseline, under the revision it answered,
        // and the library holds the document it wrote.
        for (id, (sent_values, _)) in &sent.layers {
            let answer = raw
                .layers
                .as_ref()
                .and_then(|answer| answer.get(id))
                .filter(|answer| answer.get("removed").and_then(Value::as_bool) != Some(true));
            let saved = answer.and_then(|answer| {
                Some(Saved {
                    revision: answer.get("revision")?.as_str()?.to_owned(),
                    name: answer.get("name")?.as_str()?.to_owned(),
                    values: serde_json::from_value::<Values>(answer.get("values")?.clone()).ok()?,
                })
            });
            self.update_library_layer(id, saved.as_ref());
            self.layers.mark_saved(id, sent_values, saved);
        }
        // A layer is a document of the library: the first write of a started one adds it to the active
        // layers, an emptied one takes it away. The core says so in the composition it answers, which
        // the composition follows when this save did not send one.
        if sent.composition.is_none()
            && !sent.layers.is_empty()
            && let Some(response) = raw.composition.as_ref()
        {
            let applied = Composition {
                base: response.base.clone(),
                layers: response.layers.clone().unwrap_or_default(),
                targets: response.targets.clone().unwrap_or_default(),
            };
            self.composition.follow(applied.clone());
            self.update_library_composition(&applied, Some(response));
        }
        if sent.config.is_some() || !sent.layers.is_empty() {
            self.layers.settle();
        }
        let import_warnings = raw
            .effects
            .as_ref()
            .and_then(|effects| effects.get("import_warnings"))
            .and_then(Value::as_array)
            .map(|warnings| {
                warnings
                    .iter()
                    .filter_map(|warning| warning.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(sent_effects) = &sent.effects {
            self.effects.mark_saved(sent_effects, raw.effects.as_ref());
        }
        if let Some(sent_composition) = &sent.composition {
            let response = raw.composition.as_ref();
            let applied = Composition {
                base: response
                    .and_then(|composition| composition.base.clone())
                    .or_else(|| sent_composition.base.clone()),
                layers: response
                    .and_then(|composition| composition.layers.clone())
                    .unwrap_or_else(|| sent_composition.layers.clone()),
                targets: response
                    .and_then(|composition| composition.targets.clone())
                    .unwrap_or_else(|| sent_composition.targets.clone()),
            };
            self.composition
                .mark_saved(sent_composition, applied.clone());
            self.update_library_composition(&applied, response);
        }
        // A save that settled updates answers with the library as it now is: the versions, the
        // documents the core updated off the desktop, and what `Go back` can bring back.
        if let Some(appearance) = raw.appearance.as_ref().filter(|value| !value.is_null())
            && let Err(error) = self.adopt_library_appearance(appearance)
        {
            eprintln!("[loof-settings] the Theme library of the save could not be read: {error}");
        }
        SavedReport {
            restart_required: raw.restart_required,
            config_saved: sent.config.is_some(),
            theme_saved: sent.theme.is_some(),
            effects_saved: sent.effects.is_some(),
            composition_saved: sent.composition.is_some(),
            issues: raw.issues,
            import_warnings,
        }
    }

    /// The library holds the layer the core wrote (`Some`), or no longer has it (`None`): a started
    /// layer enters it, a removed one leaves it.
    fn update_library_layer(&mut self, id: &str, saved: Option<&Saved>) {
        let Some(library) = self.library.as_mut() else {
            return;
        };
        let Some(saved) = saved else {
            // A layer gloof ships that goes is remembered, as the core does: `Bring them back`.
            if let Some(entry) = library.theme(id)
                && entry.original.is_some()
                && !library
                    .shipped_removed
                    .layers
                    .iter()
                    .any(|gone| gone.id == id)
            {
                let gone = crate::library::RemovedEntry {
                    id: id.to_owned(),
                    name: entry
                        .original
                        .as_ref()
                        .map_or_else(|| entry.name.clone(), |original| original.name.clone()),
                };
                library.shipped_removed.layers.push(gone);
            }
            library.themes.retain(|theme| theme.id != id);
            library.stack.retain(|entry| entry.id != id);
            return;
        };
        match library.theme_mut(id) {
            Some(entry) => {
                entry.revision = Some(saved.revision.clone());
                entry.name.clone_from(&saved.name);
                entry.values = saved.values.clone();
            }
            None => library.themes.push(ThemeEntry {
                id: id.to_owned(),
                name: saved.name.clone(),
                kind: Some("layer".to_owned()),
                revision: Some(saved.revision.clone()),
                values: saved.values.clone(),
                deletable: true,
                provenance: Some(crate::library::Provenance {
                    source: "carve".to_owned(),
                    item: None,
                }),
                ..ThemeEntry::default()
            }),
        }
    }

    /// The library reflects the saved document (revision, name, description, values) and,
    /// for the active base Theme, its composed values.
    fn update_library_entry(&mut self, sent: &SentTheme, raw: &RawResponse) {
        let baseline_values = self.theme.baseline_values().clone();
        let name = self.theme.baseline_name().to_owned();
        let description = self.theme.baseline_description().to_owned();
        let revision = self.theme.revision().map(str::to_owned);
        let Some(library) = self.library.as_mut() else {
            return;
        };
        let Some(id) = sent.theme_id.as_deref() else {
            return;
        };
        if let Some(entry) = library.theme_mut(id) {
            entry.revision = revision;
            entry.name = name;
            entry.description = Some(description);
            entry.values = baseline_values;
        }
        if library.active_theme.as_deref() == Some(id)
            && let Some(composed) = &raw.appearance_composed_values
        {
            library.composed_values = Some(composed.clone());
        }
    }

    fn update_library_composition(
        &mut self,
        applied: &Composition,
        response: Option<&crate::save::CompositionResponse>,
    ) {
        let Some(library) = self.library.as_mut() else {
            return;
        };
        library.active_theme.clone_from(&applied.base);
        library.active_layers.clone_from(&applied.layers);
        library.layer_targets.clone_from(&applied.targets);
        if let Some(composed) = response.and_then(|response| response.composed_values.clone()) {
            library.composed_values = Some(composed);
        }
        // The core's full projection (themes, stack) replaces the local library: it
        // carries the exact state after activation.
        if let Some(appearance) = response.and_then(|response| response.appearance.as_ref())
            && let Ok(snapshot) = serde_json::from_value::<AppearanceSnapshot>(appearance.clone())
            && let Some(fresh) = snapshot.library
        {
            self.library = Some(fresh);
        }
    }
}

/// The names of the surfaces of a configuration document.
fn surface_names(config: &Value) -> Vec<&str> {
    config
        .get("surface")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|surface| surface.get("name").and_then(Value::as_str))
        .collect()
}

/// The layers a save and a preview send: the draft of each layer that differs from the
/// library, with the revision it was read at. A layer that goes sends nothing in its `values`; a layer
/// started here sends its name, and its targets and its switch from the composition (which also gives
/// it its place in the order); one with no setting is not sent at all.
pub(crate) fn layer_params(
    drafts: &LayerDrafts,
    composition: &CompositionDraft,
) -> BTreeMap<String, crate::save::LayerParams> {
    drafts
        .dirty_ids()
        .map(|id| {
            let values = drafts.values(id).cloned().unwrap_or_default();
            let params = if drafts.is_started(id) {
                crate::save::LayerParams {
                    values,
                    expected_revision: None,
                    name: drafts.name(id).map(str::to_owned),
                    targets: composition
                        .targets_of(id)
                        .map(<[String]>::to_vec)
                        .unwrap_or_default(),
                    active: (!composition.layer_enabled(id)).then_some(false),
                }
            } else {
                crate::save::LayerParams {
                    values,
                    expected_revision: drafts.revision(id).map(str::to_owned),
                    name: drafts
                        .name(id)
                        .filter(|name| Some(*name) != drafts.baseline_name(id))
                        .map(str::to_owned),
                    targets: Vec::new(),
                    active: None,
                }
            };
            (id.to_owned(), params)
        })
        .collect()
}

fn document_of(entry: &ThemeEntry) -> ThemeDocument {
    ThemeDocument {
        id: Some(entry.id.clone()),
        revision: entry.revision.clone(),
        values: entry.values.clone(),
        name: entry.name.clone(),
        description: entry.description.clone().unwrap_or_default(),
    }
}

/// The values of the modified Theme document, for the engine functions.
impl SettingsModel {}
