//! The layers being edited: one draft per layer Carve wrote to, beside the Theme draft.
//!
//! A layer is a document of the library, with its values. The model only keeps a draft of the layers
//! it wrote to; every other layer is read from the library, so a layer nobody touched costs nothing.
//! A draft remembers the revision the layer was read at, so that a Save sends exactly what changed and
//! the next one sees no false conflict:
//!
//! ```text
//! first write in a layer →  the entry is created from the library: baseline = values = what it read
//! Start a layer          →  an entry with no revision: the layer is not in the library yet
//! Save                   →  SaveParams.layers[id] = { values, expected_revision, name, … }
//! answer                 →  the entry takes the revision and the values the core wrote
//! Discard                →  every entry goes back to its baseline, a started layer disappears
//! ```
//!
//! A started layer with no value is **nothing**: Save does not create it and the recap does not speak
//! of it ([`LayerDrafts::is_dirty`]). It stays in the draft, active and last in the order, so that
//! the page can keep writing in it; it is harmless until it holds a setting.
//!
//! The draft of a layer holds its values and its name, nothing else: the place of the layer in the
//! order, whether it is on and where it applies belong to the composition
//! ([`crate::drafts::CompositionDraft`]), which lists a started layer like any other.
//!
//! The Theme draft and the layer drafts are separate documents; the Look face writes either, and its
//! history ([`crate::theme_editor::look::GestureLog`]) says which ([`DocKey`]).

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

use crate::drafts::Conflict;
use crate::engine::Values;

/// A style with no value: the one of a layer that has none.
pub static NO_VALUES: Values = Values::new();

/// The document a line of the Look face is written in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum DocKey {
    /// The edited Theme: what a page writes at its parent level.
    #[default]
    Theme,
    /// The layer with this identifier: what a page writes in layer mode.
    Layer(String),
}

impl DocKey {
    /// The identifier of the layer, for the layer document.
    pub fn layer(&self) -> Option<&str> {
        match self {
            Self::Theme => None,
            Self::Layer(id) => Some(id),
        }
    }
}

/// What a layer is, as the draft holds it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Entry {
    /// The layer is not in the library yet: it was started in this draft.
    started: bool,
    /// The layer goes away at the next Save.
    removed: bool,
    /// The revision the layer was read at; `None` for a started layer.
    revision: Option<String>,
    baseline_name: String,
    name: String,
    baseline: Values,
    values: Values,
    #[serde(skip)]
    conflict: Option<Conflict>,
}

impl Entry {
    fn is_dirty(&self) -> bool {
        if self.started {
            return !self.removed && !self.values.is_empty();
        }
        self.removed || self.values != self.baseline || self.name != self.baseline_name
    }
}

/// The drafts of the layers, by identifier.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LayerDrafts {
    entries: BTreeMap<String, Entry>,
    /// The started layers, in the order they were started: they come last in the order of the layers.
    order: Vec<String>,
}

impl LayerDrafts {
    /// Opens the draft of a layer of the library, as it reads now (a no-op when it has one).
    pub fn open(&mut self, id: &str, name: &str, revision: Option<&str>, values: &Values) {
        self.entries.entry(id.to_owned()).or_insert_with(|| Entry {
            revision: revision.map(str::to_owned),
            baseline_name: name.to_owned(),
            name: name.to_owned(),
            baseline: values.clone(),
            values: values.clone(),
            ..Entry::default()
        });
    }

    /// Starts a layer called `name`. Nothing is written until it holds a setting; its place, its
    /// switch and its targets are the composition's.
    pub fn start(&mut self, id: &str, name: &str) {
        self.entries.insert(
            id.to_owned(),
            Entry {
                started: true,
                name: name.to_owned(),
                ..Entry::default()
            },
        );
        self.order.retain(|own| own != id);
        self.order.push(id.to_owned());
    }

    /// The identifier of the draft, borrowed from the draft itself.
    pub fn id_of(&self, id: &str) -> Option<&str> {
        self.entries.get_key_value(id).map(|(own, _)| own.as_str())
    }

    /// The draft of `id`, if it has one (it may be empty: a style removed).
    pub fn values(&self, id: &str) -> Option<&Values> {
        self.entries.get(id).map(|entry| &entry.values)
    }

    /// What the library has for `id`: its saved values. Empty for a started layer.
    pub fn baseline(&self, id: &str) -> Option<&Values> {
        self.entries.get(id).map(|entry| &entry.baseline)
    }

    /// The name of the draft of `id`.
    pub fn name(&self, id: &str) -> Option<&str> {
        self.entries.get(id).map(|entry| entry.name.as_str())
    }

    /// The name the library has for `id`.
    pub fn baseline_name(&self, id: &str) -> Option<&str> {
        self.entries
            .get(id)
            .map(|entry| entry.baseline_name.as_str())
    }

    /// The layer was started in this draft: the library does not have it.
    pub fn is_started(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|entry| entry.started)
    }

    /// The layer goes away at the next Save.
    pub fn is_removed(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|entry| entry.removed)
    }

    /// The layers started in this draft that are still there, in the order they were started.
    pub fn started(&self) -> impl Iterator<Item = &str> {
        self.order
            .iter()
            .map(String::as_str)
            .filter(|id| self.entries.get(*id).is_some_and(|entry| !entry.removed))
    }

    /// The revision the layer was read at.
    pub fn revision(&self, id: &str) -> Option<&str> {
        self.entries.get(id)?.revision.as_deref()
    }

    pub fn conflict(&self, id: &str) -> Option<&Conflict> {
        self.entries.get(id)?.conflict.as_ref()
    }

    pub fn set_conflict(&mut self, id: &str, conflict: Conflict) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.conflict = Some(conflict);
        }
    }

    /// Replaces the draft of `id`; the entry must have been opened or started.
    pub fn set_values(&mut self, id: &str, values: Values) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.values = values;
        }
    }

    /// Renames the draft of `id`.
    pub fn set_name(&mut self, id: &str, name: &str) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.name = name.to_owned();
        }
    }

    /// The layer goes away at the next Save; a started one just disappears.
    pub fn remove(&mut self, id: &str) {
        match self.entries.get_mut(id) {
            Some(entry) if entry.started => {
                self.entries.remove(id);
                self.order.retain(|own| own != id);
            }
            Some(entry) => {
                entry.removed = true;
                entry.values = Values::new();
            }
            None => {}
        }
    }

    /// The draft of `id` differs from what the library has. A started layer with no value is not a
    /// change: there is nothing to save.
    pub fn is_id_dirty(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(Entry::is_dirty)
    }

    pub fn is_dirty(&self) -> bool {
        self.entries.values().any(Entry::is_dirty)
    }

    /// The identifiers whose draft differs from the library.
    pub fn dirty_ids(&self) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.is_dirty())
            .map(|(id, _)| id.as_str())
    }

    /// Every draft goes back to its baseline; a layer started here disappears.
    pub fn discard(&mut self) {
        self.entries.retain(|_, entry| !entry.started);
        for entry in self.entries.values_mut() {
            entry.values = entry.baseline.clone();
            entry.name = entry.baseline_name.clone();
            entry.removed = false;
            entry.conflict = None;
        }
        let entries = &self.entries;
        self.order.retain(|id| entries.contains_key(id));
    }

    /// The core wrote the layer `id`: the draft is the baseline, under the revision it answered. A draft
    /// written since the request left stays a draft over the new baseline.
    pub(crate) fn mark_saved(&mut self, id: &str, sent: &Values, answer: Option<Saved>) {
        let Some(answer) = answer else {
            // The layer is gone for the core, and for the client.
            self.entries.remove(id);
            self.order.retain(|own| own != id);
            return;
        };
        let Some(entry) = self.entries.get_mut(id) else {
            return;
        };
        let moved_on = entry.values != *sent;
        entry.started = false;
        entry.revision = Some(answer.revision);
        entry.baseline_name.clone_from(&answer.name);
        entry.baseline = answer.values.clone();
        if !moved_on {
            entry.values = answer.values;
            entry.name = answer.name;
        }
        entry.conflict = None;
        self.order.retain(|own| own != id);
    }

    /// Replays the drafts of `old` onto the layers as the library has them now (adopting a core
    /// state): a layer started in `old` comes back as it was; a layer of the library
    /// gets the values and the name the user changed, on top of what the library has now and under
    /// its new revision. `fresh` reads a layer of the library: its name, revision and values. Returns
    /// the names of the layers that are no longer in the library.
    pub(crate) fn replay(
        &mut self,
        old: &LayerDrafts,
        fresh: impl Fn(&str) -> Option<(String, Option<String>, Values)>,
    ) -> Vec<String> {
        let mut lost = Vec::new();
        for (id, entry) in old.entries.iter().filter(|(_, entry)| entry.is_dirty()) {
            match fresh(id) {
                Some((name, revision, values)) => {
                    let mut merged = values.clone();
                    let keys: std::collections::BTreeSet<&String> =
                        entry.baseline.keys().chain(entry.values.keys()).collect();
                    for key in keys {
                        if entry.baseline.get(key) == entry.values.get(key) {
                            continue;
                        }
                        match entry.values.get(key) {
                            Some(value) => merged.insert(key.clone(), value.clone()),
                            None => merged.remove(key),
                        };
                    }
                    let renamed = entry.name != entry.baseline_name;
                    self.entries.insert(
                        id.clone(),
                        Entry {
                            started: false,
                            removed: entry.removed,
                            revision,
                            baseline_name: name.clone(),
                            name: if renamed { entry.name.clone() } else { name },
                            baseline: values,
                            values: if entry.removed { Values::new() } else { merged },
                            conflict: None,
                        },
                    );
                }
                None if entry.started => {
                    self.entries.insert(id.clone(), entry.clone());
                    self.order.retain(|own| own != id);
                    self.order.push(id.clone());
                }
                None => lost.push(entry.name.clone()),
            }
        }
        lost
    }

    /// Forgets the entries that hold nothing the library does not: after a Save.
    pub(crate) fn settle(&mut self) {
        self.entries
            .retain(|_, entry| entry.started || entry.is_dirty());
        let entries = &self.entries;
        self.order.retain(|id| entries.contains_key(id));
    }

    /// The drafts of a partial save: the baselines, plus what the recap keeps.
    ///
    /// `keep_layer` says whether the layer itself is kept: its creation, its name, its removal. A
    /// started layer that is not kept is not created. `keep_value` says whether one value of a layer
    /// is kept, by the identifier of the layer and the key of the value. A layer the draft emptied
    /// has no value to tell one by one: it goes with `keep_layer`.
    pub fn partial(
        &self,
        keep_layer: impl Fn(&str) -> bool,
        keep_value: impl Fn(&str, &str) -> bool,
    ) -> Self {
        let mut partial = self.clone();
        partial.entries.retain(|id, entry| {
            let layer = keep_layer(id);
            if entry.started && !layer {
                return false;
            }
            if !layer {
                entry.name = entry.baseline_name.clone();
                entry.removed = false;
            }
            if entry.values.is_empty() && !entry.started {
                if !layer {
                    entry.values = entry.baseline.clone();
                }
                return true;
            }
            let mut values = entry.baseline.clone();
            let keys: Vec<&String> = entry.baseline.keys().chain(entry.values.keys()).collect();
            for key in keys {
                if !keep_value(id, key) {
                    continue;
                }
                match entry.values.get(key) {
                    Some(value) => values.insert(key.clone(), value.clone()),
                    None => values.remove(key),
                };
            }
            entry.values = values;
            true
        });
        let entries = &partial.entries;
        partial.order.retain(|id| entries.contains_key(id));
        partial
    }

    /// A number that changes when a draft does, for the caches of the views (the `Stamp`): nothing
    /// is cloned.
    pub fn fingerprint(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for (id, entry) in &self.entries {
            id.hash(&mut hasher);
            entry.values.hash(&mut hasher);
            entry.baseline.hash(&mut hasher);
            entry.name.hash(&mut hasher);
            entry.started.hash(&mut hasher);
            entry.removed.hash(&mut hasher);
        }
        self.order.hash(&mut hasher);
        hasher.finish()
    }
}

/// What the core answered of a layer it wrote.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Saved {
    pub revision: String,
    pub name: String,
    pub values: Values,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(entries: &[(&str, &str)]) -> Values {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn opened() -> LayerDrafts {
        let mut drafts = LayerDrafts::default();
        drafts.open(
            "dock-right",
            "dock-right",
            Some("r1"),
            &values(&[("dock.background.grain.opacity", "0.4")]),
        );
        drafts
    }

    #[test]
    fn opening_a_layer_makes_a_clean_draft_and_a_write_a_dirty_one() {
        let mut drafts = opened();
        assert!(!drafts.is_dirty());
        assert_eq!(drafts.revision("dock-right"), Some("r1"));
        assert!(drafts.values("other").is_none());
        drafts.set_values(
            "dock-right",
            values(&[("dock.background.grain.opacity", "0.9")]),
        );
        assert_eq!(drafts.dirty_ids().collect::<Vec<_>>(), ["dock-right"]);
        let before = drafts.fingerprint();
        drafts.discard();
        assert!(!drafts.is_dirty());
        assert_eq!(
            drafts.values("dock-right").unwrap()["dock.background.grain.opacity"],
            "0.4"
        );
        assert_ne!(before, drafts.fingerprint());
    }

    #[test]
    fn a_started_layer_with_no_value_is_not_a_change_and_a_discard_takes_it_away() {
        let mut drafts = LayerDrafts::default();
        drafts.start("dock-3", "dock-3");
        assert!(drafts.is_started("dock-3"));
        assert!(!drafts.is_dirty(), "nothing to save yet");
        assert_eq!(drafts.started().collect::<Vec<_>>(), ["dock-3"]);
        drafts.set_values("dock-3", values(&[("dock.frame.radius", "4px")]));
        assert!(drafts.is_dirty());
        drafts.discard();
        assert!(drafts.values("dock-3").is_none());
        assert_eq!(drafts.started().count(), 0);
    }

    #[test]
    fn a_rename_of_the_layer_is_a_change_of_its_draft() {
        let mut drafts = opened();
        drafts.set_name("dock-right", "Right");
        assert!(drafts.is_id_dirty("dock-right"));
        drafts.discard();
        assert_eq!(drafts.name("dock-right"), Some("dock-right"));
    }

    #[test]
    fn a_saved_draft_becomes_the_baseline_under_the_revision_the_core_answered() {
        let mut drafts = opened();
        let sent = values(&[("dock.background.grain.opacity", "0.9")]);
        drafts.set_values("dock-right", sent.clone());
        let answer = || Saved {
            revision: "r2".into(),
            name: "dock-right".into(),
            values: values(&[("dock.background.grain.opacity", "0.9")]),
        };
        drafts.mark_saved("dock-right", &sent, Some(answer()));
        assert!(!drafts.is_dirty());
        assert_eq!(drafts.revision("dock-right"), Some("r2"));
        // Something typed since the request left is still a draft.
        let mut again = opened();
        again.set_values(
            "dock-right",
            values(&[("dock.background.grain.opacity", "0.7")]),
        );
        again.mark_saved("dock-right", &sent, Some(answer()));
        assert!(again.is_dirty());
        // A removed layer is gone.
        let mut removed = opened();
        removed.remove("dock-right");
        assert!(removed.is_removed("dock-right") && removed.is_dirty());
        removed.mark_saved("dock-right", &Values::new(), None);
        assert!(removed.values("dock-right").is_none());
    }
}
