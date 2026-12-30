//! Parentage and labels of a registry id, for the crumbs and the foundation colours of the pickers
//! (`themeParentIdOf`, `themeLabelOf`, `themeAncestorChain`, `themeCrumbFor` of `settings.js`).

use crate::engine::Values;
use crate::registry::Registry;

/// Safeguard against a parentage cycle (the JS caps at 24 links).
const MAX_DEPTH: usize = 24;

/// The parent of an id: the explicit `parent` of a node (attachment to a root) when it is declared
/// and does not designate the node itself, otherwise one id segment higher. An unknown id has no
/// parent.
pub fn parent_id_of(registry: &Registry, id: &str) -> Option<String> {
    let by_segment = || id.rfind('.').map(|dot| id[..dot].to_owned());
    if let Some(node) = registry.node(id) {
        // A few head nodes declare `parent = "<their own id>"`: they anchor the root
        // itself, it is not a real edge.
        return match node.parent.as_deref() {
            Some(parent) if !parent.is_empty() && parent != id => Some(parent.to_owned()),
            _ => by_segment(),
        };
    }
    if registry.param(id).is_some() {
        return by_segment();
    }
    None
}

/// The label of an id: a root wins over a node with the same id (the anchor node carries a
/// shorter label), then a node, then a parameter; otherwise the id itself.
/// The root of what the whole Theme shares (the palette, the shape, the density, the icons).
const FOUNDATIONS: &str = "foundations";

pub fn label_of(registry: &Registry, id: &str) -> String {
    if let Some(root) = registry.roots().iter().find(|root| root.id == id) {
        // What the whole Theme shares is the `Theme` on the screen: the registry's label of
        // that root (`Foundations`) is no word of Settings any more.
        if root.id == FOUNDATIONS {
            return "Theme".to_owned();
        }
        return root.label.clone();
    }
    if let Some(node) = registry.node(id) {
        return node.label.clone();
    }
    if let Some(param) = registry.param(id) {
        return param.label.clone();
    }
    id.to_owned()
}

/// The ancestors of an id, from the nearest to the root.
pub fn ancestor_chain(registry: &Registry, id: &str) -> Vec<String> {
    let mut chain = Vec::new();
    let mut current = parent_id_of(registry, id);
    while let Some(parent) = current {
        if chain.len() >= MAX_DEPTH {
            break;
        }
        current = parent_id_of(registry, &parent);
        chain.push(parent);
    }
    chain
}

/// "root · immediate parent" of a target id (or just the parent's label when it already names the
/// root), and the node to select to get there. Shared by the "↖ source" badge and the
/// "↖ Overrides…" row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceCrumb {
    pub text: String,
    /// The node to scroll into view; `None` when the target has no parent.
    pub target_node_id: Option<String>,
}

pub fn crumb_for(registry: &Registry, target_id: &str) -> SourceCrumb {
    let Some(parent_id) = parent_id_of(registry, target_id) else {
        return SourceCrumb {
            text: label_of(registry, target_id),
            target_node_id: None,
        };
    };
    let chain = ancestor_chain(registry, target_id);
    let root_label = chain.last().map(|last| label_of(registry, last));
    let immediate = label_of(registry, &parent_id);
    let text = match root_label {
        Some(root) if !root.is_empty() && root != immediate => format!("{root} · {immediate}"),
        _ => immediate,
    };
    SourceCrumb {
        text,
        target_node_id: Some(parent_id),
    }
}

/// A token that the color picker offers as a "Theme color": a `palette.*` color declared `reference
/// = true` (19 in the registry: Primary, Plane, Text, Border, Feedback). Aliases (Accent,
/// Semantic), the brand and expressions are not.
pub fn is_foundation_colour(param: &crate::registry::Param) -> bool {
    param.reference
        && param.kind == "color"
        && param.document == "theme"
        && param.id.starts_with("palette.")
}

/// The Theme color that a color parameter points to, whether it references it itself
/// (`{palette.primary.400}` written in the document) or inherits it by alias (the default
/// `{palette.primary.500}` of a border, or a chain that goes through other settings), with or
/// without its own alpha ("token · alpha" form). `None` for a free value: a literal, an
/// expression, or a chain that ends on a literal of another setting. `values` is the document whose
/// row shows the value.
pub fn foundation_reference(
    registry: &Registry,
    values: &Values,
    param_id: &str,
) -> Option<String> {
    if registry.param(param_id)?.kind != "color" {
        return None;
    }
    let mut current = param_id.to_owned();
    for _ in 0..MAX_DEPTH {
        let raw = values
            .get(&current)
            .map(String::as_str)
            .or_else(|| registry.param(&current).map(|param| param.default.as_str()))?;
        // A colour that carries an alpha of its own, written "token · alpha", still points
        // at its token: touching the alpha keeps the link.
        // `var({id}, fallback)` (the `*.composed.*` colours) points at `id` as `{id}` does.
        let target = match crate::theme_editor::look::reading::reference_of(raw) {
            Some(target) => target.to_owned(),
            None => {
                let (base, _) = loof_style::color_alpha::parse_color_alpha(raw)?;
                crate::registry::pure_alias(&base)?.to_owned()
            }
        };
        if registry.param(&target).is_some_and(is_foundation_colour) {
            return Some(target);
        }
        current = target;
    }
    None
}

/// The value of `from` goes through `target` following its aliases (it is it, or depends on it):
/// writing `{from}` into `target` would make a cycle. The color picker does not offer these tokens.
pub fn aliases_to(registry: &Registry, values: &Values, from: &str, target: &str) -> bool {
    let mut current = from;
    for _ in 0..MAX_DEPTH {
        if current == target {
            return true;
        }
        let Some(raw) = values
            .get(current)
            .map(String::as_str)
            .or_else(|| registry.param(current).map(|param| param.default.as_str()))
        else {
            return false;
        };
        match crate::registry::pure_alias(raw) {
            Some(next) => current = next,
            None => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": ["frame"],
            "roots": [{ "id": "foundations", "label": "Foundations", "order": 1 }],
            "nodes": [
                { "id": "shape", "label": "Shape", "facet": "frame", "parent": "foundations" },
                { "id": "dock", "label": "Dock", "facet": "frame", "parent": "dock" },
                { "id": "dock.frame", "label": "Frame", "facet": "frame" }
            ],
            "params": [
                { "id": "shape.radius", "label": "Radius", "kind": "length", "default": "8px", "document": "theme", "level": "simple" },
                { "id": "dock.frame.radius", "label": "Radius", "kind": "length", "default": "{shape.radius}", "document": "theme", "level": "simple" }
            ],
            "macros": []
        }))
        .unwrap()
    }

    #[test]
    fn a_node_attaches_to_its_declared_root_and_a_self_parent_falls_back_to_the_id() {
        let registry = registry();
        assert_eq!(
            parent_id_of(&registry, "shape").as_deref(),
            Some("foundations")
        );
        assert_eq!(
            parent_id_of(&registry, "dock"),
            None,
            "a self parent is not an edge"
        );
        assert_eq!(
            parent_id_of(&registry, "dock.frame").as_deref(),
            Some("dock")
        );
        assert_eq!(
            parent_id_of(&registry, "dock.frame.radius").as_deref(),
            Some("dock.frame")
        );
        assert_eq!(parent_id_of(&registry, "ghost.id"), None);
    }

    #[test]
    fn labels_prefer_a_root_then_a_node_then_a_parameter() {
        let registry = registry();
        assert_eq!(label_of(&registry, "foundations"), "Theme");
        assert_eq!(label_of(&registry, "dock.frame"), "Frame");
        assert_eq!(label_of(&registry, "shape.radius"), "Radius");
        assert_eq!(label_of(&registry, "ghost"), "ghost");
    }

    #[test]
    fn a_source_crumb_names_root_and_parent_unless_the_parent_is_the_root() {
        let registry = registry();
        let radius = crumb_for(&registry, "shape.radius");
        assert_eq!(radius.text, "Theme · Shape");
        assert_eq!(radius.target_node_id.as_deref(), Some("shape"));
        let shape = crumb_for(&registry, "shape");
        assert_eq!(shape.text, "Theme");
        let orphan = crumb_for(&registry, "ghost");
        assert_eq!(orphan.target_node_id, None);
    }

    fn colours() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": ["frame"],
            "roots": [{ "id": "foundations", "label": "Foundations", "order": 1 }],
            "nodes": [
                { "id": "palette", "label": "Palette", "facet": "frame", "parent": "foundations" },
                { "id": "dock", "label": "Dock", "facet": "frame", "parent": "dock" },
                { "id": "dock.frame", "label": "Frame", "facet": "frame" }
            ],
            "params": [
                { "id": "palette.primary.500", "label": "Primary", "kind": "color", "default": "#b853ca", "document": "theme", "level": "simple", "reference": true },
                { "id": "palette.primary.400", "label": "Hover", "kind": "color", "default": "#be61ce", "document": "theme", "level": "simple", "reference": true },
                { "id": "palette.accent.rest", "label": "Rest", "kind": "color", "default": "{palette.primary.500}", "document": "theme", "level": "advanced" },
                { "id": "dock.frame.border", "label": "Border", "kind": "color", "default": "{palette.accent.rest}", "document": "theme", "level": "simple" },
                { "id": "dock.frame.fill", "label": "Fill", "kind": "color", "default": "#101010", "document": "theme", "level": "simple" },
                { "id": "dock.frame.edge", "label": "Edge", "kind": "color", "default": "{dock.frame.fill}", "document": "theme", "level": "simple" },
                { "id": "dock.frame.radius", "label": "Radius", "kind": "length", "default": "{palette.primary.500}", "document": "theme", "level": "simple" }
            ],
            "macros": []
        }))
        .unwrap()
    }

    fn with(entries: &[(&str, &str)]) -> Values {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_colour_points_at_the_foundation_colour_it_is_set_to_or_inherits() {
        let registry = colours();
        // Inherited: the default goes through an alias (Accent) down to Primary.
        assert_eq!(
            foundation_reference(&registry, &Values::new(), "dock.frame.border").as_deref(),
            Some("palette.primary.500")
        );
        // Written in the document: the reference wins over the default.
        let set = with(&[("dock.frame.border", "{palette.primary.400}")]);
        assert_eq!(
            foundation_reference(&registry, &set, "dock.frame.border").as_deref(),
            Some("palette.primary.400")
        );
        // `var({id}, fallback)`, the form of the registry's composed colours, points at `id` too.
        let var = with(&[("dock.frame.border", "var({palette.accent.rest}, #b853ca)")]);
        assert_eq!(
            foundation_reference(&registry, &var, "dock.frame.border").as_deref(),
            Some("palette.primary.500")
        );
    }

    #[test]
    fn a_free_colour_points_at_nothing() {
        let registry = colours();
        // A written literal, even equal to a token: a free color.
        let literal = with(&[("dock.frame.border", "#b853ca")]);
        assert_eq!(
            foundation_reference(&registry, &literal, "dock.frame.border"),
            None
        );
        // A token is not a reference to itself; neither is a chain that ends on a literal.
        assert_eq!(
            foundation_reference(&registry, &Values::new(), "palette.primary.500"),
            None
        );
        assert_eq!(
            foundation_reference(&registry, &Values::new(), "dock.frame.edge"),
            None
        );
        // Only colors have a Theme color.
        assert_eq!(
            foundation_reference(&registry, &Values::new(), "dock.frame.radius"),
            None
        );
        assert_eq!(
            foundation_reference(&registry, &Values::new(), "ghost"),
            None
        );
    }

    #[test]
    fn only_reference_palette_colours_are_foundation_colours() {
        let registry = colours();
        let offered: Vec<&str> = registry
            .params()
            .iter()
            .filter(|param| is_foundation_colour(param))
            .map(|param| param.id.as_str())
            .collect();
        assert_eq!(offered, ["palette.primary.500", "palette.primary.400"]);
    }

    #[test]
    fn a_value_that_aliases_back_to_a_parameter_would_make_a_cycle() {
        let registry = colours();
        let none = Values::new();
        // Accent follows Primary 500: writing `{palette.accent.rest}` into Primary 500 would make a
        // cycle.
        assert!(aliases_to(
            &registry,
            &none,
            "palette.accent.rest",
            "palette.primary.500"
        ));
        assert!(aliases_to(
            &registry,
            &none,
            "dock.frame.border",
            "palette.primary.500"
        ));
        // A literal, or another chain: no cycle.
        assert!(!aliases_to(
            &registry,
            &none,
            "palette.primary.400",
            "palette.primary.500"
        ));
        let moved = with(&[("palette.accent.rest", "{palette.primary.400}")]);
        assert!(!aliases_to(
            &registry,
            &moved,
            "palette.accent.rest",
            "palette.primary.500"
        ));
        assert!(aliases_to(
            &registry,
            &moved,
            "palette.accent.rest",
            "palette.primary.400"
        ));
    }
}
