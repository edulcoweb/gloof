//! Who reaches whom (the exceptions of a decision): the reverse index of the `{id}`
//! references of the registry defaults.
//!
//! [`Registry::heirs_of`] only knows the **pure** aliases (`{a}`). A default such as
//! `color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)`
//! reaches the accent all the same, and a change of accent must reach it. [`ReachIndex`] indexes every
//! reference of every default, composite expressions included, and answers "what does this decision
//! reach" by a walk down the references.
//!
//! # Performance
//!
//! [`ReachIndex::build`] makes one pass over the parameters (about 1,500 defaults) and is built once
//! per registry; the registry never changes while Settings is open. [`ReachIndex::closure`] is a
//! breadth-first walk of the subgraph that reaches the anchors (a few hundred ids at most) and
//! allocates one set; the recipe calls it four times per build and the view caches the recipe.

use std::collections::{HashMap, HashSet};

use super::source::LookInput;
use super::tiers::Tier;
use crate::registry::Registry;

/// How many references a value is followed through before giving up (a cycle guard).
const MAX_HOPS: usize = 8;

/// The ids a text refers to: `{id}` anywhere in it, in order (`var({a}, 8px)`, `calc({a} * 2)`).
pub fn references_in(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            let open = rest.find('{')?;
            let after = &rest[open + 1..];
            let close = after.find('}')?;
            let inner = &after[..close];
            if inner.contains('{') {
                // `{{x}`: restart at the inner brace.
                rest = &rest[open + 1..];
                continue;
            }
            rest = &after[close + 1..];
            if !inner.is_empty() {
                return Some(inner);
            }
        }
    })
}

/// The reverse index of the references of the registry defaults.
#[derive(Clone, Debug, Default)]
pub struct ReachIndex {
    /// For each id, the parameters whose default refers to it, in declaration order.
    referrers: HashMap<String, Vec<String>>,
}

impl ReachIndex {
    /// Indexes the references of every default of the registry.
    pub fn build(registry: &Registry) -> Self {
        let mut referrers: HashMap<String, Vec<String>> = HashMap::new();
        for param in registry.params() {
            let mut seen: Vec<&str> = Vec::new();
            for target in references_in(&param.default) {
                if target != param.id && !seen.contains(&target) {
                    seen.push(target);
                    referrers
                        .entry(target.to_owned())
                        .or_default()
                        .push(param.id.clone());
                }
            }
        }
        Self { referrers }
    }

    /// The parameters whose default refers to `id`, pure alias or composite expression.
    pub fn referrers(&self, id: &str) -> &[String] {
        self.referrers.get(id).map_or(&[], Vec::as_slice)
    }

    /// Every parameter whose default reaches one of `anchors`, directly or through others, the
    /// anchors themselves left out. The anchors are what a decision sets; what the closure holds is
    /// what the decision moves.
    pub fn closure(&self, anchors: &[&str]) -> HashSet<String> {
        let mut reached: HashSet<String> = HashSet::new();
        let mut queue: Vec<&str> = anchors.to_vec();
        while let Some(id) = queue.pop() {
            for referrer in self.referrers(id) {
                if anchors.contains(&referrer.as_str()) {
                    continue;
                }
                if reached.insert(referrer.clone()) {
                    queue.push(referrer);
                }
            }
        }
        reached
    }
}

/// The written text `raw` still follows an anchor: it refers to one, or to a setting that does (read
/// on the edited document, then the registry defaults). A tier of the shape scale counts when
/// `tiers_follow` (a tier alias is not an exception to Roundness).
pub(super) fn follows(
    input: &LookInput<'_>,
    raw: &str,
    anchors: &[&str],
    tiers_follow: bool,
) -> bool {
    follows_at(input, raw, anchors, tiers_follow, 0)
}

fn follows_at(
    input: &LookInput<'_>,
    raw: &str,
    anchors: &[&str],
    tiers_follow: bool,
    depth: usize,
) -> bool {
    if depth > MAX_HOPS {
        return false;
    }
    references_in(raw).any(|target| {
        if anchors.contains(&target) || (tiers_follow && Tier::from_param_id(target).is_some()) {
            return true;
        }
        let next = input
            .values()
            .get(target)
            .map(String::as_str)
            .or_else(|| input.registry().param(target).map(|p| p.default.as_str()));
        next.is_some_and(|next| follows_at(input, next, anchors, tiers_follow, depth + 1))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "nodes": [], "macros": [],
            "params": [
                { "id": "palette.primary.500", "label": "Primary", "kind": "color", "default": "#b853ca", "document": "theme", "level": "simple" },
                { "id": "palette.accent.rest", "label": "Accent", "kind": "color", "default": "{palette.primary.500}", "document": "theme", "level": "simple" },
                { "id": "material.opacity", "label": "Opacity", "kind": "number", "default": ".18", "document": "theme", "level": "simple" },
                { "id": "dock.border", "label": "Border color", "kind": "color", "default": "color-mix(in srgb, {palette.accent.rest} calc({material.opacity} * 100%), transparent)", "document": "theme", "level": "simple" },
                { "id": "popups.border", "label": "Border color", "kind": "color", "default": "{dock.border}", "document": "theme", "level": "simple" },
                { "id": "dock.size", "label": "Size", "kind": "length", "default": "calc({material.opacity} * 10px)", "document": "theme", "level": "simple" },
                { "id": "dock.self", "label": "Self", "kind": "length", "default": "{dock.self}", "document": "theme", "level": "simple" }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn references_are_read_inside_composite_expressions() {
        let found: Vec<&str> =
            references_in("color-mix(in srgb, {a.b} calc({c} * 100%), var({d}, 8px))").collect();
        assert_eq!(found, ["a.b", "c", "d"]);
        assert_eq!(references_in("24px").count(), 0);
        assert_eq!(references_in("{}").count(), 0);
        assert_eq!(references_in("{{x}").collect::<Vec<_>>(), ["x"]);
        assert_eq!(references_in("{open").count(), 0);
    }

    #[test]
    fn the_index_holds_composites_that_heirs_of_does_not() {
        let registry = registry();
        let index = ReachIndex::build(&registry);
        assert_eq!(
            index.referrers("palette.accent.rest"),
            ["dock.border".to_owned()]
        );
        // `heirs_of` only sees pure aliases.
        assert!(registry.heirs_of("palette.accent.rest").is_empty());
        assert_eq!(
            index.referrers("material.opacity"),
            ["dock.border".to_owned(), "dock.size".to_owned()]
        );
        assert!(
            index.referrers("dock.self").is_empty(),
            "a self reference is not one"
        );
    }

    #[test]
    fn the_closure_reaches_through_aliases_and_expressions() {
        let registry = registry();
        let index = ReachIndex::build(&registry);
        let reached = index.closure(&["palette.primary.500"]);
        let mut ids: Vec<&str> = reached.iter().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["dock.border", "palette.accent.rest", "popups.border"]);
        // An anchor is never in its own closure, even when another anchor reaches it.
        let both = index.closure(&["palette.primary.500", "palette.accent.rest"]);
        assert!(!both.contains("palette.accent.rest"));
    }
}
