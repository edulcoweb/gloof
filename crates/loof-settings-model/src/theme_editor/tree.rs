//! The Theme places tree as owned types (`themeTree` of `settings.js`).
//!
//! [`crate::engine::build_tree`] borrows the registry: its output cannot be kept alongside it. The
//! view needs to keep the tree from one frame to the next (it only changes with the registry and
//! the level), hence this copy that only carries ids: parameters are re-read from the registry.

use crate::engine::{self, TreeLevel, TreeNode, TreeOptions, TreeRoot};
use crate::registry::{Compose, Registry};

/// A tree node: its child nodes and the ids of its parameters visible at the chosen level.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeInfo {
    pub id: String,
    pub label: String,
    pub facet: String,
    pub toggle: Option<String>,
    pub link: Option<String>,
    pub compose: Option<Compose>,
    pub nodes: Vec<NodeInfo>,
    pub params: Vec<String>,
}

/// A display root (Foundations, Shared background, Objects, Popups, Theme details).
#[derive(Clone, Debug, PartialEq)]
pub struct RootInfo {
    pub id: String,
    pub label: String,
    pub nodes: Vec<NodeInfo>,
    /// The parameters lifted from an anchor node flattened into the root.
    pub params: Vec<String>,
}

impl NodeInfo {
    fn of(node: &TreeNode<'_>) -> Self {
        Self {
            id: node.id.to_owned(),
            label: node.label.to_owned(),
            facet: node.facet.to_owned(),
            toggle: node.toggle.map(str::to_owned),
            link: node.link.map(str::to_owned),
            compose: node.compose,
            nodes: node.nodes.iter().map(Self::of).collect(),
            params: node.params.iter().map(|param| param.id.clone()).collect(),
        }
    }

    /// This node and all its descendants, in tree order.
    pub fn walk<'a>(&'a self, visit: &mut dyn FnMut(&'a NodeInfo)) {
        visit(self);
        for child in &self.nodes {
            child.walk(visit);
        }
    }
}

impl RootInfo {
    fn of(root: &TreeRoot<'_>) -> Self {
        Self {
            id: root.id.to_owned(),
            label: root.label.to_owned(),
            nodes: root.nodes.iter().map(NodeInfo::of).collect(),
            params: root.params.iter().map(|param| param.id.clone()).collect(),
        }
    }
}

/// The tree of the `theme` document at the chosen level, without the `effects` root (Effects have
/// their own page).
pub fn owned_tree(registry: &Registry, level: TreeLevel) -> Vec<RootInfo> {
    engine::build_tree(
        registry,
        TreeOptions {
            document: "theme",
            level,
        },
    )
    .iter()
    .filter(|root| root.id != "effects")
    .map(RootInfo::of)
    .collect::<Vec<_>>()
    .into_iter()
    .fold(Vec::new(), |mut roots, root| {
        // "Theme details" (name and description of the document) comes first, in the rail as in the
        // flow; the registry files it last, the order of the other roots is its own.
        if root.id == "details" {
            roots.insert(0, root);
        } else {
            roots.push(root);
        }
        roots
    })
}

/// Finds a node by its id in the whole tree.
pub fn find_node<'a>(tree: &'a [RootInfo], id: &str) -> Option<&'a NodeInfo> {
    let mut found = None;
    for root in tree {
        for node in &root.nodes {
            node.walk(&mut |candidate| {
                if found.is_none() && candidate.id == id {
                    found = Some(candidate);
                }
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_effects_root_is_left_out_and_roots_keep_their_order() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        let tree = owned_tree(&registry, TreeLevel::Simple);
        let ids: Vec<&str> = tree.iter().map(|root| root.id.as_str()).collect();
        assert!(!ids.contains(&"effects"));
        // « Theme details » comes first, then the roots in the order of the registry.
        assert_eq!(ids.first(), Some(&"details"));
        assert_eq!(ids.get(1), Some(&"foundations"));
        assert!(find_node(&tree, "shape").is_some());
        assert!(find_node(&tree, "ghost").is_none());
    }

    #[test]
    fn the_advanced_tree_holds_at_least_every_simple_parameter() {
        let registry = Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry");
        let count = |level| {
            let mut total = 0;
            for root in owned_tree(&registry, level) {
                total += root.params.len();
                for node in &root.nodes {
                    node.walk(&mut |node| total += node.params.len());
                }
            }
            total
        };
        let (simple, advanced) = (count(TreeLevel::Simple), count(TreeLevel::Advanced));
        assert!(simple > 50, "simple {simple}");
        assert!(advanced > simple, "advanced {advanced} vs simple {simple}");
    }
}
