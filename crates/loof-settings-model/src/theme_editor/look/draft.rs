//! The draft a page writes: one accessor, so the Look face never says which
//! document.
//!
//! A page writes the Theme, except in layer mode: when the object the page is in (an instance, a module
//! placed in it, or a part of either) has a layer, and the user did not take the object back to the
//! generic, **every** gesture of the page goes to that layer, a layer taking any key of the Theme
//! ([`crate::layer_mode`]):
//!
//! | The page                                           | `palette.primary.500` | `bar.background.grain.opacity` | `modules.cpu.chip.radius` |
//! | -------------------------------------------------- | --------------------- | ------------------------ | ------------------------- |
//! | `All Docks`, `Every Applications`, the popups      | Theme                 | Theme                    | Theme                     |
//! | the Status bar `main`, without a layer             | Theme                 | Theme                    | Theme                     |
//! | the Status bar `main`, in its layer (or a module)  | the layer             | the layer                | the layer                 |
//!
//! One family of keys is the Theme's on every page: what all the modules share (`modules.common.*`),
//! which a Status bar shows as its `Module slots` and `Writes All modules.`
//!
//! [`SettingsModel::look_doc`] gives the document of a key, [`SettingsModel::look_draft`] reads it,
//! [`SettingsModel::set_look_draft`] and [`SettingsModel::write_look`] write it. Nothing here knows a
//! window.

use crate::carve::Selection;
use crate::engine::{self, Values};
pub use crate::layer_drafts::DocKey;
use crate::param_values::ParamError;
use crate::state::SettingsModel;

impl SettingsModel {
    /// The document the key `key` is written in on the page of `selection`: the layer of the object in
    /// layer mode, the Theme anywhere else. What has one value for the whole desktop is the exception
    /// in layer mode ([`super::written_in_theme`]): it is written in the Theme, where the lines of its
    /// part are read from. Written in the layer of the object, the line would keep showing the value
    /// of the Theme: a switch that never turns on.
    pub fn look_doc(&self, selection: &Selection, key: &str) -> DocKey {
        if super::written_in_theme(self.registry(), key) {
            return DocKey::Theme;
        }
        self.look_page_doc(selection)
    }

    /// The document the page itself is about: the layer it writes, the Theme anywhere else.
    pub fn look_page_doc(&self, selection: &Selection) -> DocKey {
        self.layer_mode(selection)
            .map_or(DocKey::Theme, |mode| DocKey::Layer(mode.id))
    }

    /// The draft of `doc`, as the page edits it.
    pub fn look_draft(&self, doc: &DocKey) -> &Values {
        match doc {
            DocKey::Theme => self.theme().values(),
            DocKey::Layer(id) => self.layer_values(id),
        }
    }

    /// Replaces the draft of `doc`.
    pub fn set_look_draft(&mut self, doc: &DocKey, values: Values) {
        match doc {
            DocKey::Theme => self.theme_mut().set_values(values),
            DocKey::Layer(id) => {
                self.open_layer(id);
                self.layers_mut().set_values(id, values);
                self.settle_ghost(id);
            }
        }
    }

    /// Writes `raw` at `id` in the draft of `doc`. The Theme normalizes a value equal to what the
    /// registry would give; a layer never does, since what is missing falls through to the Theme below
    /// it, not to the registry.
    pub fn write_look(&mut self, doc: &DocKey, id: &str, raw: &str) -> Result<(), ParamError> {
        match doc {
            DocKey::Theme => self.set_param_value(id, raw),
            DocKey::Layer(layer) => {
                if self.registry().param(id).is_none() {
                    return Err(ParamError::Unknown(id.to_owned()));
                }
                // The engine checks the value as it does for the Theme (`set_param_value`), on what
                // the layer reads: its Theme below, then its own document. Only its normalization is
                // left out: what is missing falls through to the Theme, not to the registry.
                let stacked = self.layer_stack(layer, None);
                engine::set_value(self.registry(), &stacked, id, raw)
                    .map_err(|error| ParamError::Engine(error.to_string()))?;
                self.edit_layer_values(layer, |values| {
                    values.insert(id.to_owned(), raw.to_owned());
                });
                Ok(())
            }
        }
    }

    /// What the layer `layer` reads: the Theme with its layers, then the layer's own document without
    /// `leaving`.
    fn layer_stack(&self, layer: &str, leaving: Option<&str>) -> Values {
        let mut stacked = self.look_input().stacked().clone();
        let mut own = self.layer_values(layer).clone();
        if let Some(key) = leaving {
            own.remove(key);
        }
        stacked.extend(own);
        stacked
    }

    /// A value that went back to what the layer reads without it is not written: the keys
    /// among `keys` whose value equals what the Theme and the registry give leave the layer. Returns
    /// the keys that left. Called when a gesture ends, never during it.
    pub fn drop_inherited(&mut self, layer: &str, keys: &[String]) -> Vec<String> {
        let mut dropped = Vec::new();
        for key in keys {
            let Some(raw) = self.layer_values(layer).get(key).cloned() else {
                continue;
            };
            let stacked = self.layer_stack(layer, Some(key));
            let inherited = engine::resolve(self.registry(), &stacked, key)
                .is_ok_and(|resolved| engine::same_value(&resolved.value, &raw));
            if inherited {
                self.edit_layer_values(layer, |values| {
                    values.remove(key);
                });
                dropped.push(key.clone());
            }
        }
        dropped
    }
}
