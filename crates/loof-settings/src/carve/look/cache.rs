//! What the Look face keeps between two frames so that painting builds nothing: the recipe and the
//! funnel of the selection, keyed by what they were built from.
//!
//! The model builds them once per version of the draft ([`Recipe::build`], [`Funnel::build`]); the
//! draft has no counter of its own, so the key is a [`Stamp`]: a hash of the edited values and of
//! their saved baseline, the document, the layers of the draft composition and the Effects
//! assignments the footer reads. Computing a stamp is one pass over a few hundred short strings
//! (tens of microseconds); building what it guards is a few milliseconds in debug. A frame that
//! changed nothing builds nothing, and nothing runs on a timer.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use loof_settings_model::SettingsModel;
use loof_settings_model::carve::Selection;
use loof_settings_model::registry::Registry;
use loof_settings_model::theme_editor::look::{FunnelView, InstanceNote, ReachIndex, Recipe};
use serde_json::Value;

/// What the cached views were built from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stamp {
    /// The edited values and their baseline.
    values: u64,
    /// The edited document, the base of the composition and its active layers.
    document: Option<String>,
    base: Option<String>,
    layers: Vec<String>,
    /// The Theme library is usable.
    appearance: bool,
    /// The Effects assignments the footer reads.
    effects: Vec<Value>,
    /// The layers being edited, where they apply, the objects taken back to the generic, and the
    /// instances there are (the mode of an object).
    instances: u64,
    /// The version of the configuration draft: where the Modules are placed decides which Effects
    /// fit an object.
    config: u64,
}

impl Stamp {
    /// The stamp of the model as it is now.
    pub fn of(model: &SettingsModel) -> Self {
        let mut hasher = DefaultHasher::new();
        let theme = model.theme();
        theme.values().hash(&mut hasher);
        theme.baseline_values().hash(&mut hasher);
        theme.name().hash(&mut hasher);
        let mut instances = DefaultHasher::new();
        model.layer_fingerprint().hash(&mut instances);
        model.instance_names().hash(&mut instances);
        let draft = model.composition().draft();
        Self {
            values: hasher.finish(),
            document: theme.document_id().map(str::to_owned),
            base: draft.base.clone(),
            layers: model.active_layers(),
            appearance: model.appearance_available(),
            effects: model.effects().draft().assignments.clone(),
            instances: instances.finish(),
            config: model.config().version(),
        }
    }
}

/// The reverse index of the registry: built once, and again if the registry changes.
#[derive(Default)]
struct Reach {
    /// `(params, nodes)`: a cheap fingerprint of the registry the index was built from.
    of: (usize, usize),
    index: Option<Rc<ReachIndex>>,
}

/// The bands at the top of the window: a layer being edited, and the instances that keep
/// their own look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Bands {
    /// The document being edited is a layer: its words, and the way back to the Theme under it.
    pub layer: Option<LayerNote>,
    /// A Theme is being changed and an instance keeps its own look: `main keeps its own look ·
    /// Review`.
    pub instances: Option<InstanceNote>,
}

/// The note shown while a layer is edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LayerNote {
    /// `Editing the layer Frosted dock`.
    pub text: String,
    /// `Back to Daylight copy`.
    pub back: String,
    /// The Theme the link opens.
    pub base: String,
}

impl Bands {
    fn of(model: &SettingsModel) -> Self {
        Self {
            instances: model.instance_look_note(),
            ..Self::of_document(model)
        }
    }

    fn of_document(model: &SettingsModel) -> Self {
        let Some(edited) = model.edited_document() else {
            return Self::default();
        };
        let entry = edited.entry;
        let name = model.theme().name();
        let name = if name.is_empty() { &entry.name } else { name };
        // A Theme, `gloof` included, is edited where it is: it has no band.
        if entry.is_layer() {
            let base = model
                .active_theme_id()
                .and_then(|id| model.library().and_then(|library| library.theme(id)));
            return Self {
                layer: base.map(|base| LayerNote {
                    text: format!("Editing the layer {name}"),
                    back: format!("Back to {}", base.name),
                    base: base.id.clone(),
                }),
                instances: None,
            };
        }
        Self::default()
    }
}

/// How many funnels are kept for a draft: the parts of an object, and the place left.
const FUNNELS_KEPT: usize = 24;

/// The cached recipe and funnel.
#[derive(Default)]
pub(crate) struct Cache {
    reach: Reach,
    recipe: Option<(Stamp, Rc<Recipe>)>,
    funnels: Vec<(Selection, Rc<FunnelView>)>,
    funnels_for: Option<Stamp>,
    bands: Option<(Stamp, Rc<Bands>)>,
    /// How many times a view was built: the self-test checks that a frame builds nothing.
    pub builds: usize,
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cache")
            .field("builds", &self.builds)
            .finish_non_exhaustive()
    }
}

impl Cache {
    /// The reverse index of the registry, built on first use.
    pub fn reach(&mut self, registry: &Registry) -> Rc<ReachIndex> {
        let of = (registry.params().len(), registry.nodes().len());
        if self.reach.of != of || self.reach.index.is_none() {
            self.reach = Reach {
                of,
                index: Some(Rc::new(ReachIndex::build(registry))),
            };
        }
        self.reach.index.clone().unwrap_or_default()
    }

    /// The recipe of the edited document.
    pub fn recipe(&mut self, model: &SettingsModel, stamp: &Stamp) -> Rc<Recipe> {
        if let Some((built_from, recipe)) = &self.recipe
            && built_from == stamp
        {
            return recipe.clone();
        }
        let reach = self.reach(model.registry());
        let recipe = Rc::new(Recipe::build(&model.look_input(), &reach));
        self.builds += 1;
        self.recipe = Some((stamp.clone(), recipe.clone()));
        recipe
    }

    /// The bands of the top of the window.
    pub fn bands(&mut self, model: &SettingsModel, stamp: &Stamp) -> Rc<Bands> {
        if let Some((built_from, bands)) = &self.bands
            && built_from == stamp
        {
            return bands.clone();
        }
        let bands = Rc::new(Bands::of(model));
        self.bands = Some((stamp.clone(), bands.clone()));
        bands
    }

    /// The funnel of `selection` on the edited document.
    pub fn funnel(
        &mut self,
        model: &SettingsModel,
        stamp: &Stamp,
        selection: &Selection,
    ) -> Rc<FunnelView> {
        // An object draws its parts in one frame: every one of them is kept for this draft.
        if self.funnels_for.as_ref() != Some(stamp) {
            self.funnels.clear();
            self.funnels_for = Some(stamp.clone());
        }
        if let Some((_, funnel)) = self.funnels.iter().find(|(own, _)| own == selection) {
            return funnel.clone();
        }
        let funnel = Rc::new(model.funnel(selection));
        self.builds += 1;
        if self.funnels.len() >= FUNNELS_KEPT {
            self.funnels.remove(0);
        }
        self.funnels.push((selection.clone(), funnel.clone()));
        funnel
    }
}

#[cfg(test)]
mod tests {
    use loof_settings_model::Snapshot;

    use super::*;

    /// The demonstration snapshot, with `edit` applied to its appearance document.
    fn model_with(edit: impl FnOnce(&mut Value)) -> SettingsModel {
        let mut model = SettingsModel::new();
        let demo = crate::offline::demo_snapshot();
        let mut appearance = demo.appearance;
        edit(&mut appearance);
        model
            .adopt_snapshot(&Snapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance,
                effects: demo.effects,
            })
            .expect("the demo snapshot is valid");
        model
    }

    #[test]
    fn only_a_change_of_the_draft_changes_the_stamp() {
        let mut model = model_with(|_| {});
        let first = Stamp::of(&model);
        assert_eq!(first, Stamp::of(&model), "nothing changed");
        let values = loof_settings_model::engine::set_value(
            model.registry(),
            model.theme().values(),
            "dock.background.grain.opacity",
            "0.7",
        )
        .expect("a value");
        model.theme_mut().set_values(values);
        assert_ne!(first, Stamp::of(&model));
    }

    #[test]
    fn the_recipe_and_the_funnel_are_built_once_per_stamp() {
        let model = model_with(|_| {});
        let mut cache = Cache::default();
        let stamp = Stamp::of(&model);
        let selection = Selection::root();
        let first = cache.recipe(&model, &stamp);
        let again = cache.recipe(&model, &stamp);
        assert!(Rc::ptr_eq(&first, &again));
        let funnel = cache.funnel(&model, &stamp, &selection);
        assert!(Rc::ptr_eq(
            &funnel,
            &cache.funnel(&model, &stamp, &selection)
        ));
        assert_eq!(cache.builds, 2, "one recipe, one funnel");
    }

    #[test]
    fn a_theme_has_no_band_not_even_the_one_that_ships() {
        assert_eq!(Bands::of(&model_with(|_| {})), Bands::default());
        let shipped = model_with(|appearance| {
            appearance["library"]["themes"][0]["undeletable"] = serde_json::json!(true);
            appearance["library"]["themes"][0]["provenance"] =
                serde_json::json!({ "source": "bundled" });
        });
        assert_eq!(Bands::of(&shipped), Bands::default());
    }
}
