//! Replaying discarded drafts onto new baselines (adopting a cancellable core
//! state).
//!
//! Each draft is compared with **its own old baseline**: what the user changed
//! is replayed on top of the new baseline; what they did not touch follows the core. It is a
//! three-way merge (old baseline, old draft, new baseline) where the user wins
//! on what they modified, and nothing else. Revisions stay those of the new baseline:
//! a Save therefore sends the replayed draft under the current core's guard, and if the core moved
//! again in the meantime, the conflict is displayed normally.

use std::collections::BTreeSet;

use serde_json::Value;

use super::{
    CompositionDraft, ConfigDraft, EffectImport, EffectsContent, EffectsDraft, LayerSlot,
    ThemeDraft, slots_of,
};

/// The three-way merge of a JSON document: `base` is the old baseline, `draft` the old
/// draft, `fresh` the new baseline.
///
/// - nothing changed by the user: the new baseline;
/// - objects: key by key (a key added or modified by the user wins, a key removed
///   by them is removed);
/// - arrays of the same length in the three states: element by element; otherwise, or for any
///   other value, the user's draft as a whole.
pub(crate) fn merge_json(base: &Value, draft: &Value, fresh: &Value) -> Value {
    if draft == base {
        return fresh.clone();
    }
    match (base, draft, fresh) {
        (Value::Object(base), Value::Object(draft), Value::Object(fresh)) => {
            let mut merged = fresh.clone();
            let keys: BTreeSet<&String> = base.keys().chain(draft.keys()).collect();
            for key in keys {
                match (base.get(key), draft.get(key)) {
                    (before, Some(after)) if before != Some(after) => {
                        let value = match (before, fresh.get(key)) {
                            (Some(before), Some(fresh)) => merge_json(before, after, fresh),
                            // Both sides created this section: the keys the user did not write
                            // follow the new baseline.
                            (None, Some(fresh)) if after.is_object() && fresh.is_object() => {
                                merge_json(&Value::Object(Default::default()), after, fresh)
                            }
                            _ => after.clone(),
                        };
                        merged.insert(key.clone(), value);
                    }
                    (Some(_), None) => {
                        merged.remove(key);
                    }
                    _ => {}
                }
            }
            Value::Object(merged)
        }
        (Value::Array(base), Value::Array(draft), Value::Array(fresh))
            if base.len() == draft.len() && draft.len() == fresh.len() =>
        {
            Value::Array(
                base.iter()
                    .zip(draft)
                    .zip(fresh)
                    .map(|((base, draft), fresh)| merge_json(base, draft, fresh))
                    .collect(),
            )
        }
        _ => draft.clone(),
    }
}

impl ConfigDraft {
    /// Replays the draft of `old` onto this baseline. `true` when this draft differs from the
    /// baseline afterwards (otherwise the core already has the same changes).
    pub(crate) fn replay(&mut self, old: &ConfigDraft) -> bool {
        if !old.is_dirty() {
            return false;
        }
        self.draft = merge_json(&old.baseline, &old.draft, &self.baseline);
        self.version += 1;
        self.is_dirty()
    }
}

impl ThemeDraft {
    /// Replays the draft of `old` (the same document): values, name and description that
    /// the user modified; the others follow the baseline. `false` when `old` is clean or
    /// is not the same document.
    pub(crate) fn replay(&mut self, old: &ThemeDraft) -> bool {
        if !old.is_dirty() || old.document_id != self.document_id {
            return false;
        }
        let keys: BTreeSet<&String> = old
            .baseline_values
            .keys()
            .chain(old.values.keys())
            .collect();
        for key in keys {
            let before = old.baseline_values.get(key);
            let after = old.values.get(key);
            if before == after {
                continue;
            }
            match after {
                Some(value) => {
                    self.values.insert(key.clone(), value.clone());
                }
                None => {
                    self.values.remove(key);
                }
            }
        }
        if old.name.trim() != old.baseline_name {
            self.name.clone_from(&old.name);
        }
        if old.description.trim() != old.baseline_description {
            self.description.clone_from(&old.description);
        }
        self.is_dirty()
    }
}

impl CompositionDraft {
    /// Replays the draft of `old` onto the new active composition: the base and the layers
    /// that the user changed, minus those that `base_exists` and `layer_exists` no longer
    /// recognize (returned in the second value). A composition the user
    /// did not touch follows the core.
    pub(crate) fn replay(
        &mut self,
        old: &CompositionDraft,
        base_exists: impl Fn(&str) -> bool,
        layer_exists: impl Fn(&str) -> bool,
    ) -> (bool, Vec<String>) {
        let mut dropped = Vec::new();
        if old.draft.base != old.active.base
            && let Some(base) = &old.draft.base
        {
            if base_exists(base) {
                self.draft.base = Some(base.clone());
            } else {
                dropped.push(format!("base Theme `{base}`"));
            }
        }
        if old.slots != slots_of(&old.active) {
            let mut kept: Vec<LayerSlot> = Vec::new();
            for slot in &old.slots {
                if layer_exists(&slot.id) {
                    kept.push(slot.clone());
                } else if !old.ghosts.contains_key(&slot.id) {
                    dropped.push(format!("layer `{}`", slot.id));
                }
            }
            self.slots = kept;
            self.sync();
        }
        if old.draft.targets != old.active.targets {
            for (id, list) in &old.draft.targets {
                if old.active.targets.get(id) != Some(list) && layer_exists(id) {
                    self.draft.targets.insert(id.clone(), list.clone());
                }
            }
            for id in old.active.targets.keys() {
                if !old.draft.targets.contains_key(id) {
                    self.draft.targets.remove(id);
                }
            }
        }
        (self.is_dirty(), dropped)
    }
}

/// The assignments of an Effect, in order: the identity used to compare them, like the
/// change count (an Effect, not a position).
fn assignments_of(list: &[Value], effect: &str) -> Vec<Value> {
    list.iter()
        .filter(|assignment| assignment.get("effect").and_then(Value::as_str) == Some(effect))
        .cloned()
        .collect()
}

fn effect_names(list: &[Value]) -> impl Iterator<Item = &str> {
    list.iter()
        .filter_map(|assignment| assignment.get("effect").and_then(Value::as_str))
}

impl EffectsDraft {
    /// Replays the draft of `old` onto the Effects the core just sent: the assignments of an Effect
    /// that the user changed (added, modified, removed) replace those of the core for that same
    /// Effect; the imports still useful (the Effect is not already installed) and the deletions
    /// still possible (it is) are kept. What targets an unknown Effect is returned in the second
    /// value.
    pub(crate) fn replay(&mut self, old: &EffectsDraft) -> (bool, Vec<String>) {
        if !old.is_dirty() {
            return (false, Vec::new());
        }
        let mut dropped = Vec::new();
        let installed: BTreeSet<String> = self
            .baseline
            .effects
            .iter()
            .filter_map(|effect| effect.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect();
        let imports: Vec<EffectImport> = old
            .imports
            .iter()
            .filter(|import| !installed.contains(&import.effect_id))
            .cloned()
            .collect();
        let known = |effect: &str| {
            installed.contains(effect) || imports.iter().any(|import| import.effect_id == effect)
        };

        let names: BTreeSet<&str> = effect_names(&old.baseline.assignments)
            .chain(effect_names(&old.draft.assignments))
            .collect();
        for name in names {
            let before = assignments_of(&old.baseline.assignments, name);
            let after = assignments_of(&old.draft.assignments, name);
            if before == after {
                continue;
            }
            if !after.is_empty() && !known(name) {
                dropped.push(format!("Effect `{name}`"));
                continue;
            }
            replace_group(&mut self.draft, name, after);
        }
        self.imports = imports;
        self.deletions = old
            .deletions
            .iter()
            .filter(|effect| installed.contains(*effect))
            .cloned()
            .collect();
        (self.is_dirty(), dropped)
    }
}

/// Replaces the assignments of `effect` by `group`, in place of the first one that exists; at
/// the end of the list if there is none; removes them all when `group` is empty.
fn replace_group(content: &mut EffectsContent, effect: &str, group: Vec<Value>) {
    let is_effect =
        |assignment: &Value| assignment.get("effect").and_then(Value::as_str) == Some(effect);
    let position = content.assignments.iter().position(is_effect);
    content
        .assignments
        .retain(|assignment| !is_effect(assignment));
    match position {
        Some(position) => {
            let at = position.min(content.assignments.len());
            content.assignments.splice(at..at, group);
        }
        None => content.assignments.extend(group),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::drafts::Composition;

    #[test]
    fn untouched_documents_follow_the_core() {
        let base = json!({ "a": 1, "b": { "c": 2 } });
        let fresh = json!({ "a": 9, "b": { "c": 8 }, "d": true });
        assert_eq!(merge_json(&base, &base, &fresh), fresh);
    }

    /// Both the draft and the core created `defaults`: what was written outside must survive the
    /// replay, and with it the next Save.
    #[test]
    fn a_section_both_sides_created_keeps_what_the_core_wrote() {
        let base = json!({ "a": 1 });
        let draft = json!({ "a": 1, "defaults": { "dock": { "gap": 4 } } });
        let fresh =
            json!({ "a": 1, "defaults": { "bar": { "reserved": 45 }, "dock": { "gap": 8 } } });
        assert_eq!(
            merge_json(&base, &draft, &fresh),
            json!({ "a": 1, "defaults": { "bar": { "reserved": 45 }, "dock": { "gap": 4 } } })
        );
        // A value that is not a section stays the user's.
        let scalar = json!({ "a": 1, "b": 2 });
        let core = json!({ "a": 1, "b": { "c": 3 } });
        assert_eq!(merge_json(&base, &scalar, &core), scalar);
    }

    #[test]
    fn the_user_wins_only_on_what_they_changed() {
        let base = json!({ "a": 1, "b": { "c": 2, "e": 3 }, "gone": 0 });
        let draft = json!({ "a": 1, "b": { "c": 20, "e": 3 }, "added": "x" });
        let fresh = json!({ "a": 9, "b": { "c": 8, "e": 30 }, "gone": 5, "core": 1 });
        // `gone`: the user removed it, it is removed in the result too.
        assert_eq!(
            merge_json(&base, &draft, &fresh),
            json!({ "a": 9, "b": { "c": 20, "e": 30 }, "core": 1, "added": "x" })
        );
    }

    #[test]
    fn arrays_of_the_same_length_merge_by_position_otherwise_the_user_wins() {
        let base = json!({ "s": [{ "n": "a", "w": 1 }, { "n": "b", "w": 1 }] });
        let draft = json!({ "s": [{ "n": "a", "w": 1 }, { "n": "b", "w": 2 }] });
        let fresh = json!({ "s": [{ "n": "a", "w": 7 }, { "n": "b", "w": 1 }] });
        assert_eq!(
            merge_json(&base, &draft, &fresh),
            json!({ "s": [{ "n": "a", "w": 7 }, { "n": "b", "w": 2 }] })
        );
        let longer = json!({ "s": [{ "n": "a", "w": 1 }, { "n": "b", "w": 1 }, { "n": "c" }] });
        assert_eq!(merge_json(&base, &longer, &fresh), longer);
    }

    #[test]
    fn a_composition_replays_only_what_the_user_changed() {
        let mut old = CompositionDraft::new(Composition {
            base: Some("gloof".into()),
            layers: vec!["frame".into()],
            ..Composition::default()
        });
        old.set_base("nord");
        old.add_layer("sep");
        let mut fresh = CompositionDraft::new(Composition {
            base: Some("gloof".into()),
            layers: vec!["frame".into(), "other".into()],
            ..Composition::default()
        });
        let (dirty, dropped) = fresh.replay(&old, |_| true, |_| true);
        assert!(dirty && dropped.is_empty());
        assert_eq!(fresh.draft().base.as_deref(), Some("nord"));
        // The layers were touched by the user: their list wins.
        assert_eq!(fresh.draft().layers, ["frame", "sep"]);
        assert_eq!(
            fresh.active().layers,
            ["frame", "other"],
            "the active one is the core's"
        );

        // A base the user did not touch follows the core; a vanished layer is reported.
        let mut layers_only = CompositionDraft::new(Composition {
            base: Some("gloof".into()),
            layers: vec![],
            ..Composition::default()
        });
        layers_only.add_layer("gone");
        let mut fresh = CompositionDraft::new(Composition {
            base: Some("nord".into()),
            layers: vec![],
            ..Composition::default()
        });
        let (dirty, dropped) = fresh.replay(&layers_only, |_| true, |id| id != "gone");
        assert!(!dirty);
        assert_eq!(dropped, ["layer `gone`"]);
        assert_eq!(fresh.draft().base.as_deref(), Some("nord"));
    }

    #[test]
    fn a_composition_follows_the_layer_the_core_added_and_keeps_the_users_changes() {
        let applied = Composition {
            base: Some("gloof".into()),
            layers: vec!["frame".into(), "top".into()],
            targets: [("top".to_owned(), vec!["top".to_owned()])].into(),
        };
        // Clean: the draft is the new active composition.
        let mut clean = CompositionDraft::new(Composition {
            base: Some("gloof".into()),
            layers: vec!["frame".into()],
            ..Composition::default()
        });
        clean.follow(applied.clone());
        assert!(!clean.is_dirty());
        assert_eq!(clean.draft(), &applied);
        // Being edited: the user's base stays a draft, the layer comes in last, with its targets.
        let mut edited = CompositionDraft::new(Composition {
            base: Some("gloof".into()),
            layers: vec!["frame".into()],
            ..Composition::default()
        });
        edited.set_base("nord");
        edited.follow(applied.clone());
        assert_eq!(edited.active(), &applied);
        assert_eq!(edited.draft().base.as_deref(), Some("nord"));
        assert_eq!(edited.draft().layers, ["frame", "top"]);
        assert_eq!(edited.draft().targets, applied.targets);
        assert_eq!(edited.change().base.as_deref(), Some("nord"));
        assert!(edited.change().layers.is_none());
    }

    #[test]
    fn the_targets_the_user_changed_are_replayed_and_the_rest_follows_the_core() {
        let targets =
            |entries: Vec<(&str, Vec<&str>)>| -> std::collections::BTreeMap<String, Vec<String>> {
                entries
                    .into_iter()
                    .map(|(id, list)| {
                        (id.to_owned(), list.into_iter().map(str::to_owned).collect())
                    })
                    .collect()
            };
        let mut old = CompositionDraft::new(Composition {
            targets: targets(vec![("a", vec!["dock"]), ("b", vec!["bar"])]),
            ..Composition::default()
        });
        old.set_targets(targets(vec![("a", vec!["dock", "side"])]));
        let mut fresh = CompositionDraft::new(Composition {
            targets: targets(vec![
                ("a", vec!["dock"]),
                ("b", vec!["bar"]),
                ("c", vec!["top"]),
            ]),
            ..Composition::default()
        });
        let (dirty, dropped) = fresh.replay(&old, |_| true, |_| true);
        assert!(dirty && dropped.is_empty());
        assert_eq!(
            fresh.draft().targets,
            targets(vec![("a", vec!["dock", "side"]), ("c", vec!["top"])]),
            "`a` is the user's, `b` was cleared by them, `c` is the core's"
        );
        // A layer that is gone is not brought back by its targets.
        let (_, _) = fresh.replay(&old, |_| true, |id| id != "a");
        assert!(!fresh.draft().targets.contains_key("gone"));
    }
}
