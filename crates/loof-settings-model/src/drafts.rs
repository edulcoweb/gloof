//! The three Settings drafts: configuration, Theme, Effects, plus the active
//! Theme composition (compatibility guide R2).
//!
//! Each draft carries its **baseline** (the last saved state or one received from the core), its
//! **revision** (the optimistic guard the core compares on save) and its **conflict**
//! (the core answered `conflict`: the baseline is stale). A draft is modified when its
//! content differs from its baseline.
//!
//! Deliberate differences from `settings.js`:
//!
//! - the conflict is specific to each draft (`conflict_target`), not a global flag, and it
//!   lasts until the next snapshot: the revision is stale, retrying with it would fail
//!   again (the JS clears it on every edit and on Discard, which allows failing in a loop);
//! - content comparisons are structural, not `JSON.stringify` comparisons,
//!   hence insensitive to key order.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::engine::Values;

// Replaying drafts onto new baselines (adopting a cancellable core state): a child module, which
// sees the private fields of the drafts.
mod rebase;

/// The core refused the save because the document changed outside Settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Conflict {
    /// The document's current revision on the core side, when it gave it.
    pub current_revision: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------------------------

/// The configuration draft: the full JSON document (`config` of the snapshot).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ConfigDraft {
    baseline: Value,
    draft: Value,
    revision: Option<String>,
    #[serde(skip)]
    conflict: Option<Conflict>,
    /// Incremented on every change to the draft: deferred validation ignores the responses
    /// of a stale version (`draftVersion` of the JS).
    #[serde(skip)]
    version: u64,
    /// Gestures on the desktop (objects, Modules) waiting for the activity log.
    #[serde(skip)]
    activity: crate::activity::Queue,
}

impl Default for ConfigDraft {
    fn default() -> Self {
        Self::new(Value::Null, None)
    }
}

impl ConfigDraft {
    pub fn new(config: Value, revision: Option<String>) -> Self {
        Self {
            baseline: config.clone(),
            draft: config,
            revision,
            conflict: None,
            version: 0,
            activity: Default::default(),
        }
    }

    pub fn baseline(&self) -> &Value {
        &self.baseline
    }

    pub fn draft(&self) -> &Value {
        &self.draft
    }

    pub fn revision(&self) -> Option<&str> {
        self.revision.as_deref()
    }

    pub fn conflict(&self) -> Option<&Conflict> {
        self.conflict.as_ref()
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_dirty(&self) -> bool {
        self.draft != self.baseline
    }

    /// Modifies the draft in place (`markDraftChanged`). What it does to the objects and Modules is
    /// queued for the activity log: this is the one door every such gesture goes through.
    pub fn edit<R>(&mut self, edit: impl FnOnce(&mut Value) -> R) -> R {
        let before = crate::activity::Layout::of(&self.draft);
        let result = self.edit_quietly(edit);
        let after = crate::activity::Layout::of(&self.draft);
        self.activity.extend(crate::activity::diff(&before, &after));
        result
    }

    /// [`Self::edit`] for a change whose caller tells the log itself (a rename, a Discard): the
    /// comparison is skipped, so that it is not told twice, and as something else.
    pub fn edit_quietly<R>(&mut self, edit: impl FnOnce(&mut Value) -> R) -> R {
        let result = edit(&mut self.draft);
        self.version += 1;
        result
    }

    pub fn set_draft(&mut self, config: Value) {
        let before = crate::activity::Layout::of(&self.draft);
        self.draft = config;
        self.version += 1;
        let after = crate::activity::Layout::of(&self.draft);
        self.activity.extend(crate::activity::diff(&before, &after));
    }

    /// What the desktop gestures since the last call queued, oldest first.
    pub fn take_activity(&mut self) -> Vec<loof_ipc::activity::Event> {
        self.activity.take()
    }

    /// Queues an event the caller knows better than the comparison does.
    pub fn note_activity(&mut self, event: loof_ipc::activity::Event) {
        self.activity.push(event);
    }

    /// Brings the draft back to the baseline.
    pub fn discard(&mut self) {
        self.draft = self.baseline.clone();
        self.version += 1;
    }

    pub(crate) fn set_conflict(&mut self, conflict: Conflict) {
        self.conflict = Some(conflict);
    }

    /// The same draft, baseline and revision, with another content: what a partial save sends
    /// (the baseline plus the changes the recap leaves checked).
    pub(crate) fn with_draft(&self, draft: Value) -> Self {
        Self {
            draft,
            ..self.clone()
        }
    }

    /// The core saved `sent`: it is the new baseline, at the new revision. The
    /// draft is not touched: what the user modified during the call stays modified.
    pub(crate) fn mark_saved(&mut self, sent: Value, revision: Option<String>) {
        self.baseline = sent;
        if revision.is_some() {
            self.revision = revision;
        }
        self.conflict = None;
        self.version += 1;
    }
}

// ---------------------------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------------------------

/// What prevents saving the Theme document as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeDraftIssue {
    /// The name, trimmed, must be 1 to 80 characters long.
    NameLength,
    /// The description, trimmed, does not exceed 240 characters.
    DescriptionLength,
}

pub const THEME_NAME_MAX: usize = 80;
pub const THEME_DESCRIPTION_MAX: usize = 240;

/// The draft of the Theme document being modified: **a single document at a time**, base, layer or
/// another installed Theme. The active composition is another state
/// ([`CompositionDraft`]): an inactive layer can be modified.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ThemeDraft {
    document_id: Option<String>,
    revision: Option<String>,
    baseline_values: Values,
    values: Values,
    baseline_name: String,
    name: String,
    baseline_description: String,
    description: String,
    #[serde(skip)]
    conflict: Option<Conflict>,
}

/// The content of a Theme document loaded into the draft.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeDocument {
    pub id: Option<String>,
    pub revision: Option<String>,
    pub values: Values,
    pub name: String,
    pub description: String,
}

impl ThemeDraft {
    /// Loads a document: baseline and draft equal.
    pub fn load(document: ThemeDocument) -> Self {
        let description = document.description.trim().to_owned();
        Self {
            document_id: document.id,
            revision: document.revision,
            baseline_values: document.values.clone(),
            values: document.values,
            baseline_name: document.name.clone(),
            name: document.name,
            baseline_description: description.clone(),
            description,
            conflict: None,
        }
    }

    /// The id of the modified document, `None` when the library is unavailable.
    pub fn document_id(&self) -> Option<&str> {
        self.document_id.as_deref()
    }

    pub fn revision(&self) -> Option<&str> {
        self.revision.as_deref()
    }

    pub fn conflict(&self) -> Option<&Conflict> {
        self.conflict.as_ref()
    }

    pub fn values(&self) -> &Values {
        &self.values
    }

    pub fn baseline_values(&self) -> &Values {
        &self.baseline_values
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn baseline_name(&self) -> &str {
        &self.baseline_name
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn baseline_description(&self) -> &str {
        &self.baseline_description
    }

    /// Replaces the draft values (typically the result of an engine function).
    pub fn set_values(&mut self, values: Values) {
        self.values = values;
    }

    pub fn set_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
    }

    pub fn set_description(&mut self, description: impl Into<String>) {
        self.description = description.into();
    }

    /// `markAppearanceChanged`: the name and description are compared trimmed, the values as
    /// they are.
    pub fn is_dirty(&self) -> bool {
        self.name.trim() != self.baseline_name
            || self.description.trim() != self.baseline_description
            || self.values != self.baseline_values
    }

    /// The problems that block saving (`validThemeName`, `validThemeDescription`).
    /// A clean draft never has any.
    pub fn issues(&self) -> Vec<ThemeDraftIssue> {
        let mut issues = Vec::new();
        if !self.is_dirty() {
            return issues;
        }
        let name_length = self.name.trim().chars().count();
        if !(1..=THEME_NAME_MAX).contains(&name_length) {
            issues.push(ThemeDraftIssue::NameLength);
        }
        if self.description.trim().chars().count() > THEME_DESCRIPTION_MAX {
            issues.push(ThemeDraftIssue::DescriptionLength);
        }
        issues
    }

    /// Brings values, name and description back to the baseline.
    pub fn discard(&mut self) {
        self.values = self.baseline_values.clone();
        self.name = self.baseline_name.clone();
        self.description = self.baseline_description.clone();
    }

    pub(crate) fn set_conflict(&mut self, conflict: Conflict) {
        self.conflict = Some(conflict);
    }

    /// The same document, baseline and revision, with another content: what a partial save sends.
    pub(crate) fn with_content(&self, values: Values, name: String, description: String) -> Self {
        Self {
            values,
            name,
            description,
            ..self.clone()
        }
    }

    /// The core saved `sent`: the baseline becomes what the core echoed (or `sent`), at the
    /// new revision. The draft follows the baseline if it did not move during the call;
    /// otherwise it keeps the changes made in the meantime.
    pub(crate) fn mark_saved(&mut self, sent: &SentTheme, echo: SavedTheme) {
        let values = echo.values.unwrap_or_else(|| sent.values.clone());
        let name = echo
            .name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| sent.name.trim().to_owned());
        let description = echo
            .description
            .unwrap_or_else(|| sent.description.trim().to_owned());
        if self.values == sent.values {
            self.values = values.clone();
        }
        if self.name == sent.name {
            self.name = name.clone();
        }
        if self.description == sent.description {
            self.description = description.clone();
        }
        self.baseline_values = values;
        self.baseline_name = name;
        self.baseline_description = description;
        if echo.revision.is_some() {
            self.revision = echo.revision;
        }
        self.conflict = None;
    }
}

/// What Settings sent for the Theme (to update the baseline with what left).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SentTheme {
    pub theme_id: Option<String>,
    pub values: Values,
    pub name: String,
    pub description: String,
}

/// What the core returns for the saved Theme.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SavedTheme {
    pub revision: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub values: Option<Values>,
}

// ---------------------------------------------------------------------------------------------
// Composition
// ---------------------------------------------------------------------------------------------

/// A composition: the base Theme and the ordered layers. It is a state distinct
/// from the modified document (R2): a layer can be modified without being active, and a
/// Theme can be activated without being modified.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Composition {
    pub base: Option<String>,
    /// In application order: the last layer wins.
    pub layers: Vec<String>,
    /// Where each targeted layer applies: a layer id to the instances and types it is
    /// limited to. A layer with no entry applies everywhere. A layer that is turned off keeps its
    /// entry. Sorted, without repeats and without an empty list, as the core keeps it.
    pub targets: BTreeMap<String, Vec<String>>,
}

/// The members of a composition that differ from the active composition. A missing member stays
/// unchanged on the core side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompositionChange {
    pub base: Option<String>,
    pub layers: Option<Vec<String>>,
    /// The **complete** table of targets, when it differs from the active one.
    pub targets: Option<BTreeMap<String, Vec<String>>>,
}

impl CompositionChange {
    pub fn is_empty(&self) -> bool {
        self.base.is_none() && self.layers.is_none() && self.targets.is_none()
    }
}

/// A layer listed in the composition header, active or not.
///
/// The core only knows **active** layers (`composition.layers`). A layer's toggle
/// nevertheless keeps it in the header list (mockup 2, decision 6): it is only a matter of
/// draft, which has no equivalent in the saved composition.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LayerSlot {
    pub id: String,
    pub enabled: bool,
}

/// The active composition (the one the core applies) and the draft composition.
///
/// Changing the base, activating, removing or reordering a layer is part of the live draft: the
/// preview is immediate, Save keeps, Discard returns to the active composition.
///
/// The listed layers ([`CompositionDraft::layer_slots`]) are the order of the layers, whatever their
/// state: a disabled layer stays in the list, outside `draft().layers`, until the next Discard or
/// snapshot. A layer that is off but keeps its targets is listed too, after the
/// active ones, when the composition is read from the core.
///
/// A layer started in the draft is listed at once, where it was put. While it holds no setting it is a
/// *ghost*: it is in the list and in the order the pages read, but not in `draft()`, so that it is no
/// change (nothing to save, nothing to preview) and leaves no trace in the layers or the targets that
/// Save sends. The first setting written in it (see [`CompositionDraft::set_ghost`]) makes it a layer
/// of the draft, at the place it already has.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompositionDraft {
    active: Composition,
    draft: Composition,
    /// The header layers, in order, toggle included. `draft.layers` is the active
    /// projection of it, ghosts left out.
    slots: Vec<LayerSlot>,
    /// The ghosts, with where each applies (empty: everywhere).
    ghosts: BTreeMap<String, Vec<String>>,
}

/// What deleting an instance took away from the layers of the draft (see
/// [`CompositionDraft::remove_target`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TargetRemoval {
    /// The layers that targeted the instance among others: they keep the others.
    narrowed: Vec<String>,
    /// The layers that targeted it alone, switched off, with whether they were on.
    switched_off: Vec<(String, bool)>,
    /// The ghosts that targeted it among others.
    narrowed_ghosts: Vec<String>,
    /// The ghosts that targeted it alone: they left the list.
    ghosts: Vec<String>,
}

impl TargetRemoval {
    /// No layer targeted the instance.
    pub fn is_empty(&self) -> bool {
        self.narrowed.is_empty()
            && self.switched_off.is_empty()
            && self.narrowed_ghosts.is_empty()
            && self.ghosts.is_empty()
    }
}

/// The slots of a composition: the active layers in order, then the layers that are off but keep
/// their targets.
fn slots_of(composition: &Composition) -> Vec<LayerSlot> {
    let off = composition
        .targets
        .keys()
        .filter(|id| !composition.layers.contains(id));
    composition
        .layers
        .iter()
        .map(|id| LayerSlot {
            id: id.clone(),
            enabled: true,
        })
        .chain(off.map(|id| LayerSlot {
            id: id.clone(),
            enabled: false,
        }))
        .collect()
}

impl CompositionDraft {
    pub fn new(active: Composition) -> Self {
        Self {
            slots: slots_of(&active),
            draft: active.clone(),
            active,
            ghosts: BTreeMap::new(),
        }
    }

    /// The slots once more from the draft, the ghosts keeping the place they have.
    fn reslot(&mut self) {
        let ghosts: Vec<LayerSlot> = self
            .slots
            .iter()
            .filter(|slot| self.ghosts.contains_key(&slot.id))
            .cloned()
            .collect();
        self.slots = slots_of(&self.draft);
        self.slots.extend(ghosts);
        self.sync();
    }

    pub fn active(&self) -> &Composition {
        &self.active
    }

    pub fn draft(&self) -> &Composition {
        &self.draft
    }

    pub fn is_dirty(&self) -> bool {
        self.draft != self.active
    }

    /// The layers listed in the header, in order, active or not.
    pub fn layer_slots(&self) -> &[LayerSlot] {
        &self.slots
    }

    /// The layer is listed in the header (active or not).
    pub fn lists_layer(&self, layer_id: &str) -> bool {
        self.slots.iter().any(|slot| slot.id == layer_id)
    }

    /// The layer is listed **and** active.
    pub fn layer_enabled(&self, layer_id: &str) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.id == layer_id && slot.enabled)
    }

    /// Recomputes the active layers of the draft from the listed layers, the ghosts left out.
    fn sync(&mut self) {
        self.draft.layers = self
            .slots
            .iter()
            .filter(|slot| slot.enabled && !self.ghosts.contains_key(&slot.id))
            .map(|slot| slot.id.clone())
            .collect();
    }

    /// Lists a layer started in the draft, last and enabled, as a ghost aimed at `targets` (empty:
    /// everywhere).
    pub fn start_layer(&mut self, layer_id: &str, mut targets: Vec<String>) {
        targets.sort();
        targets.dedup();
        self.slots.retain(|slot| slot.id != layer_id);
        self.slots.push(LayerSlot {
            id: layer_id.to_owned(),
            enabled: true,
        });
        self.draft.targets.remove(layer_id);
        self.ghosts.insert(layer_id.to_owned(), targets);
        self.sync();
    }

    /// The layer was started here and holds no setting yet.
    pub fn is_ghost(&self, layer_id: &str) -> bool {
        self.ghosts.contains_key(layer_id)
    }

    /// A listed layer becomes a ghost (it holds no setting and is not in the library) or a layer of
    /// the draft again (it holds one): its targets go from one table to the other, the place it has
    /// in the list stays.
    pub fn set_ghost(&mut self, layer_id: &str, ghost: bool) {
        if ghost == self.ghosts.contains_key(layer_id) || !self.lists_layer(layer_id) {
            return;
        }
        if ghost {
            let targets = self.draft.targets.remove(layer_id).unwrap_or_default();
            self.ghosts.insert(layer_id.to_owned(), targets);
        } else if let Some(targets) = self.ghosts.remove(layer_id)
            && !targets.is_empty()
        {
            self.draft.targets.insert(layer_id.to_owned(), targets);
        }
        self.sync();
    }

    pub fn set_base(&mut self, theme_id: impl Into<String>) {
        self.draft.base = Some(theme_id.into());
    }

    /// Activates the layer at the end of the order if it is absent, removes it otherwise. Returns
    /// `true` when the layer is active after the call.
    pub fn toggle_layer(&mut self, layer_id: &str) -> bool {
        if self.layer_enabled(layer_id) {
            self.remove_layer(layer_id);
            false
        } else {
            self.add_layer(layer_id);
            true
        }
    }

    /// Adds a layer at the end of the list, enabled. A layer already listed is only
    /// enabled, in place. Returns `true` when something changed.
    pub fn add_layer(&mut self, layer_id: &str) -> bool {
        match self.slots.iter_mut().find(|slot| slot.id == layer_id) {
            Some(slot) if slot.enabled => return false,
            Some(slot) => slot.enabled = true,
            None => self.slots.push(LayerSlot {
                id: layer_id.to_owned(),
                enabled: true,
            }),
        }
        self.sync();
        true
    }

    /// The toggle of a listed layer: disabled, it stays in the list. Returns `true`
    /// when something changed.
    pub fn set_layer_enabled(&mut self, layer_id: &str, enabled: bool) -> bool {
        let Some(slot) = self.slots.iter_mut().find(|slot| slot.id == layer_id) else {
            return false;
        };
        if slot.enabled == enabled {
            return false;
        }
        slot.enabled = enabled;
        self.sync();
        true
    }

    /// Removes a layer from the composition (the cross): it also leaves the list.
    pub fn remove_layer(&mut self, layer_id: &str) -> bool {
        let before = self.slots.len();
        self.slots.retain(|slot| slot.id != layer_id);
        self.ghosts.remove(layer_id);
        let removed = self.slots.len() != before;
        if removed {
            self.sync();
        }
        removed
    }

    /// Moves a layer of the list (handle or arrows) to another position, toggle
    /// included. No effect if `from` or `to` is out of bounds.
    pub fn move_slot(&mut self, from: usize, to: usize) {
        let length = self.slots.len();
        if from < length && to < length && from != to {
            let slot = self.slots.remove(from);
            self.slots.insert(to, slot);
            self.sync();
        }
    }

    /// Moves an **active** layer to another position in the active order. No effect if `from`
    /// or `to` is out of bounds.
    pub fn move_layer(&mut self, from: usize, to: usize) {
        let enabled: Vec<usize> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.enabled)
            .map(|(index, _)| index)
            .collect();
        if let (Some(&from), Some(&to)) = (enabled.get(from), enabled.get(to)) {
            self.move_slot(from, to);
        }
    }

    pub fn set_layers(&mut self, layers: Vec<String>) {
        self.draft.layers = layers;
        let targets = std::mem::take(&mut self.draft.targets);
        self.reslot();
        self.draft.targets = targets;
    }

    /// Replaces the table of targets of the draft (a Setup that is tried on brings its own). A layer
    /// that is off but keeps its targets is listed.
    pub fn set_targets(&mut self, targets: BTreeMap<String, Vec<String>>) {
        self.draft.targets = targets;
        for id in self.draft.targets.keys() {
            if !self.slots.iter().any(|slot| slot.id == *id) {
                self.slots.push(LayerSlot {
                    id: id.clone(),
                    enabled: false,
                });
            }
        }
    }

    /// Sets where the layer `layer_id` applies in the draft: sorted, without repeats; an empty list
    /// takes the entry away (the table keeps no empty list, as the core does).
    pub fn set_targets_of(&mut self, layer_id: &str, mut targets: Vec<String>) {
        targets.sort();
        targets.dedup();
        if let Some(own) = self.ghosts.get_mut(layer_id) {
            *own = targets;
        } else if targets.is_empty() {
            self.draft.targets.remove(layer_id);
        } else {
            self.draft.targets.insert(layer_id.to_owned(), targets);
        }
    }

    /// Where the layer `layer_id` applies in the draft; `None`: everywhere.
    pub fn targets_of(&self, layer_id: &str) -> Option<&[String]> {
        self.draft
            .targets
            .get(layer_id)
            .or_else(|| self.ghosts.get(layer_id))
            .filter(|targets| !targets.is_empty())
            .map(Vec::as_slice)
    }

    /// The instance `from` is now `to`: every layer that targeted it targets the new name, in the
    /// same draft, so that the Save moves both in one transaction. Returns whether a
    /// layer was touched.
    pub fn rename_target(&mut self, from: &str, to: &str) -> bool {
        if from == to {
            return false;
        }
        let mut changed = false;
        for list in self
            .draft
            .targets
            .values_mut()
            .chain(self.ghosts.values_mut())
        {
            if list.iter().any(|target| target == from) {
                list.retain(|target| target != from);
                list.push(to.to_owned());
                list.sort();
                list.dedup();
                changed = true;
            }
        }
        changed
    }

    /// The instance `to` is a copy of `from`: every layer that targets `from` by its name targets the
    /// copy too, in the same draft, so the copy keeps the style of the original and shares its
    /// layers. Returns whether a layer was touched.
    pub fn copy_target(&mut self, from: &str, to: &str) -> bool {
        let mut changed = false;
        for list in self
            .draft
            .targets
            .values_mut()
            .chain(self.ghosts.values_mut())
        {
            if list.iter().any(|target| target == from) && !list.iter().any(|target| target == to) {
                list.push(to.to_owned());
                list.sort();
                changed = true;
            }
        }
        changed
    }

    /// The instance `name` is deleted from the draft: no layer targets it any more. A layer
    /// that targeted it among others keeps the others. One that targeted it alone is switched off
    /// and loses its entry, since an empty list would mean everywhere; a ghost that targeted it alone
    /// holds nothing and leaves the list. Returns what changed, for a Discard to put it back
    /// ([`CompositionDraft::restore_target`]).
    pub fn remove_target(&mut self, name: &str) -> TargetRemoval {
        let mut removal = TargetRemoval::default();
        for (id, list) in &mut self.draft.targets {
            if list.iter().any(|target| target == name) {
                list.retain(|target| target != name);
                removal.narrowed.push(id.clone());
            }
        }
        for (id, list) in &mut self.ghosts {
            if list.iter().any(|target| target == name) {
                list.retain(|target| target != name);
                removal.narrowed_ghosts.push(id.clone());
            }
        }
        let alone: Vec<String> = removal
            .narrowed
            .iter()
            .filter(|id| self.draft.targets.get(*id).is_some_and(Vec::is_empty))
            .cloned()
            .collect();
        for id in alone {
            removal.narrowed.retain(|narrowed| *narrowed != id);
            self.draft.targets.remove(&id);
            let enabled = self.layer_enabled(&id);
            if let Some(slot) = self.slots.iter_mut().find(|slot| slot.id == id) {
                slot.enabled = false;
            }
            removal.switched_off.push((id, enabled));
        }
        let lone_ghosts: Vec<String> = removal
            .narrowed_ghosts
            .iter()
            .filter(|id| self.ghosts.get(*id).is_some_and(Vec::is_empty))
            .cloned()
            .collect();
        for id in lone_ghosts {
            removal.narrowed_ghosts.retain(|narrowed| *narrowed != id);
            self.slots.retain(|slot| slot.id != id);
            self.ghosts.remove(&id);
            removal.ghosts.push(id);
        }
        self.sync();
        removal
    }

    /// Puts back what [`CompositionDraft::remove_target`] took away for the instance `name`.
    pub fn restore_target(&mut self, name: &str, removal: &TargetRemoval) {
        let add = |list: &mut Vec<String>| {
            if !list.iter().any(|target| target == name) {
                list.push(name.to_owned());
                list.sort();
            }
        };
        for id in &removal.narrowed {
            add(self.draft.targets.entry(id.clone()).or_default());
        }
        for id in &removal.narrowed_ghosts {
            if let Some(list) = self.ghosts.get_mut(id) {
                add(list);
            }
        }
        for (id, enabled) in &removal.switched_off {
            add(self.draft.targets.entry(id.clone()).or_default());
            match self.slots.iter_mut().find(|slot| slot.id == *id) {
                Some(slot) => slot.enabled = *enabled,
                None => self.slots.push(LayerSlot {
                    id: id.clone(),
                    enabled: *enabled,
                }),
            }
        }
        for id in &removal.ghosts {
            if !self.lists_layer(id) {
                self.start_layer(id, vec![name.to_owned()]);
            }
        }
        self.sync();
    }

    /// The draft members that differ from the active composition.
    pub fn change(&self) -> CompositionChange {
        CompositionChange {
            base: (self.draft.base != self.active.base)
                .then(|| self.draft.base.clone())
                .flatten(),
            layers: (self.draft.layers != self.active.layers).then(|| self.draft.layers.clone()),
            targets: (self.draft.targets != self.active.targets)
                .then(|| self.draft.targets.clone()),
        }
    }

    /// The core moved the composition under a save that did not send it (the style of an instance
    /// adds a layer): the new composition is the active one. A draft that was clean follows; one that
    /// was not keeps its own changes and takes the layers the core added, last.
    pub(crate) fn follow(&mut self, applied: Composition) {
        if !self.is_dirty() {
            self.draft = applied.clone();
            self.active = applied;
            self.reslot();
            return;
        }
        let added: Vec<String> = applied
            .layers
            .iter()
            .filter(|id| !self.active.layers.contains(id) && !self.lists_layer(id))
            .cloned()
            .collect();
        for id in &added {
            self.add_layer(id);
            if let Some(targets) = applied.targets.get(id) {
                self.draft.targets.insert(id.clone(), targets.clone());
            }
        }
        self.active = applied;
    }

    pub fn discard(&mut self) {
        self.draft = self.active.clone();
        self.ghosts.clear();
        self.reslot();
    }

    /// The core applied the sent composition (`sent`): `applied` is the new active
    /// composition. The draft follows it if it did not move during the call; the disabled layers
    /// of the list stay there.
    pub(crate) fn mark_saved(&mut self, sent: &Composition, applied: Composition) {
        if self.draft == *sent {
            self.draft = applied.clone();
        }
        self.active = applied;
        let enabled: Vec<&String> = self
            .slots
            .iter()
            .filter(|slot| slot.enabled && !self.ghosts.contains_key(&slot.id))
            .map(|slot| &slot.id)
            .collect();
        if enabled.iter().copied().ne(self.draft.layers.iter()) {
            self.reslot();
        } else {
            self.sync();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Effects
// ---------------------------------------------------------------------------------------------

/// The editable content of the Effects: the installed catalog, the assignments and the targetable
/// surfaces. Items stay opaque JSON documents: their shape belongs to the core
/// (`EffectSnapshot`), and this model only compares and sends whole assignments.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EffectsContent {
    pub effects: Vec<Value>,
    pub assignments: Vec<Value>,
    pub surfaces: Vec<Value>,
    /// The packages the core set aside at load time (`invalid_effects`): never
    /// edited, only shown with their reason and deletable.
    pub invalid: Vec<Value>,
    /// The problems of the saved assignments (`assignment_issues`): they only
    /// degrade what applies, and Settings shows them on their Effect.
    pub issues: Vec<Value>,
}

impl EffectsContent {
    /// Reads `{ effects, assignments, surfaces, invalid_effects, assignment_issues }` from the
    /// snapshot or from a save response.
    pub fn from_value(value: &Value) -> Self {
        let array = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Self {
            effects: array("effects"),
            assignments: array("assignments"),
            surfaces: array("surfaces"),
            invalid: array("invalid_effects"),
            issues: array("assignment_issues"),
        }
    }
}

/// An imported Effect archive, awaiting save.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EffectImport {
    /// The id of the Effect the archive brings, according to `settings.effect.inspect`.
    pub effect_id: String,
    pub filename: String,
    pub archive_base64: String,
}

/// The Effects draft: modified assignments, imported archives, deleted Effects.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EffectsDraft {
    available: bool,
    unavailable_reason: String,
    revision: Option<String>,
    baseline: EffectsContent,
    draft: EffectsContent,
    imports: Vec<EffectImport>,
    deletions: Vec<String>,
    #[serde(skip)]
    conflict: Option<Conflict>,
    /// Problems the view detected in addition to those the model computes itself (parameter
    /// bounds, contested zones: [`EffectsDraft::issues`]).
    #[serde(skip)]
    extra_issues: Vec<String>,
    /// The Theme tokens a parameter can reference, taken from the registry; `None` as long as it
    /// is not known (local validation then lets the core decide).
    #[serde(skip)]
    theme_tokens: Option<Vec<crate::effect_tokens::ThemeToken>>,
}

impl EffectsDraft {
    /// Adopts the Effects state received from the core (`adoptEffects`): baseline and draft equal,
    /// imports and deletions forgotten.
    pub fn adopt(value: &Value) -> Self {
        Self {
            available: value
                .get("available")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            unavailable_reason: value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            revision: value
                .get("revision")
                .and_then(Value::as_str)
                .filter(|revision| !revision.is_empty())
                .map(str::to_owned),
            baseline: EffectsContent::from_value(value),
            draft: EffectsContent::from_value(value),
            imports: Vec::new(),
            deletions: Vec::new(),
            conflict: None,
            extra_issues: Vec::new(),
            theme_tokens: None,
        }
    }

    /// Sets the referenceable Theme tokens (`None`: unknown). Called on every adoption of a
    /// snapshot, after the registry.
    pub fn set_theme_tokens(&mut self, tokens: Option<Vec<crate::effect_tokens::ThemeToken>>) {
        self.theme_tokens = tokens;
    }

    pub fn theme_tokens(&self) -> Option<&[crate::effect_tokens::ThemeToken]> {
        self.theme_tokens.as_deref()
    }

    pub fn is_available(&self) -> bool {
        self.available
    }

    pub fn unavailable_reason(&self) -> &str {
        &self.unavailable_reason
    }

    pub fn revision(&self) -> Option<&str> {
        self.revision.as_deref()
    }

    pub fn conflict(&self) -> Option<&Conflict> {
        self.conflict.as_ref()
    }

    pub fn baseline(&self) -> &EffectsContent {
        &self.baseline
    }

    pub fn draft(&self) -> &EffectsContent {
        &self.draft
    }

    pub fn imports(&self) -> &[EffectImport] {
        &self.imports
    }

    pub fn deletions(&self) -> &[String] {
        &self.deletions
    }

    /// The problems that block saving and previewing before any RPC: those of the model
    /// (out-of-bounds values, contested zones, see [`EffectsDraft::issues`]), then those the view
    /// added.
    pub fn local_issues(&self) -> Vec<String> {
        let mut messages = self.issues().messages();
        messages.extend(self.extra_issues.iter().cloned());
        messages
    }

    /// Adds (or removes, with an empty list) problems the view detected itself.
    pub fn set_local_issues(&mut self, issues: Vec<String>) {
        self.extra_issues = issues;
    }

    /// `markEffectsChanged`: the draft differs from the baseline, or archives are to be
    /// imported, or Effects to be deleted.
    pub fn is_dirty(&self) -> bool {
        self.draft != self.baseline || !self.imports.is_empty() || !self.deletions.is_empty()
    }

    /// Modifies the draft content in place.
    pub fn edit<R>(&mut self, edit: impl FnOnce(&mut EffectsContent) -> R) -> R {
        edit(&mut self.draft)
    }

    pub fn stage_import(&mut self, import: EffectImport) {
        self.imports.push(import);
    }

    pub fn stage_deletion(&mut self, effect_id: impl Into<String>) {
        let effect_id = effect_id.into();
        if !self.deletions.contains(&effect_id) {
            self.deletions.push(effect_id);
        }
    }

    /// Brings the content back to the baseline and forgets imports and deletions (`discardDraft`).
    pub fn discard(&mut self) {
        self.draft = self.baseline.clone();
        self.imports.clear();
        self.deletions.clear();
        self.extra_issues.clear();
    }

    /// A Library action changed the installed packages, not the assignments (an Effect
    /// duplicated): `library` (the `effects` of the response) becomes the baseline, with its
    /// revision. The draft takes the new catalog and keeps its own assignments, imports and
    /// deletions: a draft that was clean stays clean.
    pub(crate) fn adopt_library(&mut self, library: &Value) {
        let fresh = EffectsContent::from_value(library);
        if let Some(revision) = library
            .get("revision")
            .and_then(Value::as_str)
            .filter(|revision| !revision.is_empty())
        {
            self.revision = Some(revision.to_owned());
        }
        self.draft.effects = fresh.effects.clone();
        self.draft.surfaces = fresh.surfaces.clone();
        self.draft.invalid = fresh.invalid.clone();
        self.draft.issues = fresh.issues.clone();
        self.baseline = fresh;
    }

    pub(crate) fn set_conflict(&mut self, conflict: Conflict) {
        self.conflict = Some(conflict);
    }

    /// The same baseline and revision, with another content: what a partial save sends. The
    /// catalog and the targetable surfaces stay those of the baseline; only the assignments, the
    /// imports and the deletions the recap leaves checked differ from it.
    pub(crate) fn with_content(
        &self,
        assignments: Vec<Value>,
        imports: Vec<EffectImport>,
        deletions: Vec<String>,
    ) -> Self {
        let mut draft = self.baseline.clone();
        draft.assignments = assignments;
        Self {
            draft,
            imports,
            deletions,
            ..self.clone()
        }
    }

    /// The core saved `sent`: `snapshot` (`effects` of the response) is the new state. Only
    /// the imports and deletions sent are consumed, those queued during the call
    /// stay. Without a snapshot, what was sent becomes the baseline.
    pub(crate) fn mark_saved(&mut self, sent: &SentEffects, snapshot: Option<&Value>) {
        let content = snapshot.map_or_else(|| sent.content.clone(), EffectsContent::from_value);
        if let Some(revision) = snapshot
            .and_then(|snapshot| snapshot.get("revision"))
            .and_then(Value::as_str)
        {
            self.revision = Some(revision.to_owned());
        }
        if self.draft == sent.content {
            self.draft = content.clone();
        }
        self.baseline = content;
        self.imports.retain(|import| !sent.imports.contains(import));
        self.deletions
            .retain(|deletion| !sent.deletions.contains(deletion));
        self.conflict = None;
    }
}

/// What Settings sent for the Effects.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SentEffects {
    pub content: EffectsContent,
    pub imports: Vec<EffectImport>,
    pub deletions: Vec<String>,
}
