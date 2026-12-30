//! The layers a save writes, by identifier.
//!
//! A layer is the one way to differ: it applies everywhere, or to the instances and types its entry
//! in `layer_targets` names. The `layers` parameter of `settings.save` and of the live preview is how
//! a client writes one, whatever it targets: a map from the identifier of a layer to what the client
//! wants of it.
//!
//! | The identifier is…        | A write with values                        | A write with none             |
//! | ------------------------- | ------------------------------------------ | ----------------------------- |
//! | a layer of the library    | rewrites its document (and renames it)     | removes the layer             |
//! | a layer gloof ships       | rewrites its document                      | removes the layer and remembers it (`dismissed_bundled`) |
//! | unknown to the library    | creates it under that identifier           | nothing                       |
//!
//! A layer a client started in its draft is known to it by an identifier before the save, so the
//! identifier is the client's to propose; the library refuses one it has. A new layer comes with its
//! name and its targets (none: it applies everywhere) and is active: it takes the place the composition
//! of the same request gives it, last when that composition does not list it.
//! A layer cannot be empty (the library refuses a document without a value), so a layer whose last
//! setting went is removed with it, shipped or not, and a new one with no setting is not
//! created. A shipped layer that goes is remembered in `dismissed_bundled` by the composition the
//! same save writes, and comes back with `Bring them back`.
//!
//! Nothing is written here: [`plan`] builds the documents and the composition they leave, and
//! `settings.save` runs them in its one transaction with the Theme, the configuration and the Effects.

use std::collections::{BTreeMap, BTreeSet};

use crate::themes::{
    LayerTargets, PreparedThemeProfile, PreparedThemeRemoval, ThemeLibrary, ThemeProvenance,
    is_valid_target, normalized_targets,
};

/// What the client wants of one layer in a save.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayerWrite {
    /// The whole document of the layer (empty: none).
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// The revision of the layer the client edited; `None` for a layer it started.
    #[serde(default)]
    pub expected_revision: Option<String>,
    /// The name of the layer: required to create it, a rename otherwise.
    #[serde(default)]
    pub name: Option<String>,
    /// Where a new layer applies (instances and `type:…`; empty: everywhere). Ignored for a layer the
    /// library has: its targets are the composition's.
    #[serde(default)]
    pub targets: Vec<String>,
    /// A new layer enters the active layers (the default), or is only kept in the library.
    #[serde(default = "on")]
    pub active: bool,
}

fn on() -> bool {
    true
}

/// Why a save of layers was refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PlanError {
    /// The layer `id` changed since the client read it.
    Conflict {
        id: String,
        current: String,
    },
    Invalid(String),
}

/// What a save did to one layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Created or rewritten.
    Written,
    Removed,
}

/// The documents and the composition one save of layers leaves.
#[derive(Debug)]
pub(crate) struct LayerPlan {
    /// The active layers once the save is written, in order.
    pub layers: Vec<String>,
    /// The table of targets once the save is written.
    pub targets: LayerTargets,
    /// The layers to create or rewrite.
    pub written: Vec<PreparedThemeProfile>,
    /// The layers to remove.
    pub removed: Vec<PreparedThemeRemoval>,
    /// The shipped layers among `removed`: the composition remembers them as removed.
    pub dismissed: BTreeSet<String>,
    /// The layers this save touched, by identifier.
    pub touched: BTreeMap<String, Outcome>,
}

impl LayerPlan {
    /// The document `id` has once the plan is written.
    pub(crate) fn document_of(&self, id: &str) -> Option<&PreparedThemeProfile> {
        self.written.iter().find(|prepared| prepared.id() == id)
    }

    /// The revision `id` has once the plan is written.
    pub(crate) fn revision_of(&self, themes: &ThemeLibrary, id: &str) -> Option<String> {
        match self.document_of(id) {
            Some(prepared) => Some(prepared.revision().to_owned()),
            None => themes.revision(id).map(str::to_owned),
        }
    }
}

/// The keys a layer accepts: any key of the Theme. A key of the configuration is refused, and every
/// value goes through the registry's own checks. A key the surface does not consume is not an error:
/// it has no effect on it.
pub(crate) fn check_values(values: &BTreeMap<String, String>) -> Result<(), String> {
    for id in values.keys() {
        if let Some(param) = loof_registry::Registry.param(id)
            && param.document != loof_registry::Document::Theme
        {
            return Err(format!("`{id}` is not a Theme setting"));
        }
    }
    crate::settings::validate_theme_ids_against_registry(values)
}

/// The layers `writes` create: the identifiers the library does not have, written with a setting. A
/// composition sent in the same request may list them (and name their targets) at the place the client
/// gave them.
pub(crate) fn pending(
    themes: &ThemeLibrary,
    writes: &BTreeMap<String, LayerWrite>,
) -> BTreeSet<String> {
    writes
        .iter()
        .filter(|(id, write)| !themes.contains(id) && !write.values.is_empty())
        .map(|(id, _)| id.clone())
        .collect()
}

/// What a configuration leaves of a table of targets: a target names an instance of `surfaces` or a
/// type (`bar`, `dock`). An instance that is gone, renamed or deleted, takes its name out of the
/// table; a layer left without a target goes inactive and keeps its document. Returns
/// whether anything changed.
pub(crate) fn settle(
    layers: &mut Vec<String>,
    targets: &mut LayerTargets,
    surfaces: &BTreeSet<String>,
) -> bool {
    let mut changed = false;
    targets.retain(|id, list| {
        let before = list.len();
        list.retain(|target| {
            matches!(target.as_str(), "type:bar" | "type:dock")
                || surfaces.contains(target.as_str())
        });
        changed |= list.len() != before;
        let kept = !list.is_empty();
        if !kept {
            layers.retain(|active| active != id);
        }
        kept
    });
    changed
}

/// Plans the writes of `writes` over the composition (`layers`, `targets`).
pub(crate) fn plan(
    themes: &ThemeLibrary,
    mut layers: Vec<String>,
    mut targets: LayerTargets,
    writes: &BTreeMap<String, LayerWrite>,
) -> Result<LayerPlan, PlanError> {
    let mut written: Vec<PreparedThemeProfile> = Vec::new();
    let mut removed: Vec<PreparedThemeRemoval> = Vec::new();
    let mut touched: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut dismissed: BTreeSet<String> = BTreeSet::new();
    for (id, write) in writes {
        if themes.contains(id) {
            if !themes.is_layer(id) {
                return Err(PlanError::Invalid(format!("`{id}` is not a layer")));
            }
            if let Some(expected) = write.expected_revision.as_deref() {
                let stored = themes.revision(id).unwrap_or_default();
                if stored != expected {
                    return Err(PlanError::Conflict {
                        id: id.clone(),
                        current: stored.to_owned(),
                    });
                }
            }
            if write.values.is_empty() {
                // One rule for every layer: without a value it goes. One gloof ships is remembered
                // as removed, so that an update of gloof does not install it again.
                layers.retain(|active| active != id);
                targets.remove(id);
                let removal = themes
                    .prepare_layer_removal(id)
                    .map_err(PlanError::Invalid)?;
                if removal.is_shipped() {
                    dismissed.insert(id.clone());
                }
                removed.push(removal);
                touched.insert(id.clone(), Outcome::Removed);
                continue;
            }
            check_values(&write.values).map_err(PlanError::Invalid)?;
            if let Some(name) = write.name.as_deref()
                && themes.name_taken_besides(name, id)
            {
                return Err(PlanError::Invalid(format!(
                    "a Theme is already called `{}`",
                    name.trim()
                )));
            }
            let mut values = write.values.clone();
            crate::theme_keys::canonicalize_values(&mut values);
            written.push(
                themes
                    .prepare_update(id, None, write.name.as_deref(), None, values, false)
                    .map_err(PlanError::Invalid)?,
            );
            touched.insert(id.clone(), Outcome::Written);
            continue;
        }
        // A layer the client started: nothing to create until it has a setting.
        if write.values.is_empty() {
            continue;
        }
        let name = write
            .name
            .as_deref()
            .ok_or_else(|| PlanError::Invalid(format!("the new layer `{id}` needs a `name`")))?;
        if let Some(bad) = write.targets.iter().find(|target| !is_valid_target(target)) {
            return Err(PlanError::Invalid(format!(
                "`{bad}` cannot name an instance or a type"
            )));
        }
        check_values(&write.values).map_err(PlanError::Invalid)?;
        let mut values = write.values.clone();
        crate::theme_keys::canonicalize_values(&mut values);
        let reserved: Vec<&PreparedThemeProfile> = written.iter().collect();
        let prepared = themes
            .prepare_new_layer_as(
                Some(id),
                name,
                values,
                Some(ThemeProvenance {
                    source: "carve".to_owned(),
                    item: None,
                }),
                &reserved,
            )
            .map_err(PlanError::Invalid)?;
        written.push(prepared);
        if !write.targets.is_empty() {
            targets.insert(id.clone(), write.targets.clone());
        }
        // The composition the client sent may already list the new layer at the place it chose; the
        // layer is appended last only when it does not.
        if !write.active {
            layers.retain(|active| active != id);
        } else if !layers.contains(id) {
            layers.push(id.clone());
        }
        touched.insert(id.clone(), Outcome::Written);
    }
    Ok(LayerPlan {
        layers,
        targets: normalized_targets(&targets),
        written,
        removed,
        dismissed,
        touched,
    })
}
