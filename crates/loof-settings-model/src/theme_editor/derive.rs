//! What inherits structurally: the rule that tells a line which follows another setting
//! of the Theme from a root value and from a reference to a foundation.
//!
//! [`structural_source`] is the one Carve's Look still asks (`look::level`, `look::scope`).

use crate::registry::{Registry, pure_alias};

/// The roots of the foundations: an alias to one of them is a reference to a foundation, not a
/// structural inheritance, and its line stays an ordinary line.
const FOUNDATION_ROOTS: [&str; 3] = ["palette", "shape", "material"];

/// `id` is, or lives under, a foundation root (`palette.*`, `shape.*`, `material.*`).
fn is_foundation(id: &str) -> bool {
    id.split('.')
        .next()
        .is_some_and(|root| FOUNDATION_ROOTS.contains(&root))
}

/// The parameter `param_id` inherits from structurally: the target of its pure alias, unless that target
/// is a foundation. `None` for a root value, a literal, a composite expression or a foundation reference.
pub fn structural_source<'a>(registry: &'a Registry, param_id: &str) -> Option<&'a str> {
    let param = registry.param(param_id)?;
    pure_alias(&param.default).filter(|target| !is_foundation(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        let param = |id: &str, default: &str| {
            serde_json::json!({
                "id": id, "label": id, "kind": "length", "default": default,
                "document": "theme", "level": "simple"
            })
        };
        let node = |id: &str, parent: Option<&str>| {
            let mut node = serde_json::json!({ "id": id, "label": id, "facet": "f" });
            if let Some(parent) = parent {
                node["parent"] = parent.into();
            }
            node
        };
        Registry::from_value(&serde_json::json!({
            "facets": ["f"],
            "roots": [{ "id": "r", "label": "Root", "order": 1 }],
            "nodes": [node("shape", Some("r")), node("src", Some("r")), node("dst", Some("r")), node("mix", Some("r"))],
            "params": [
                param("shape.radius", "8px"),
                param("src.a", "1px"),
                param("dst.a", "{src.a}"),
                param("mix.k", "9px"),
                param("mix.r", "{shape.radius}"),
            ],
            "macros": []
        }))
        .expect("the fixture registry")
    }

    #[test]
    fn an_alias_to_a_foundation_is_not_a_structural_inheritance() {
        let registry = registry();
        assert_eq!(structural_source(&registry, "dst.a"), Some("src.a"));
        assert_eq!(structural_source(&registry, "mix.r"), None);
        assert_eq!(structural_source(&registry, "mix.k"), None);
        assert_eq!(structural_source(&registry, "src.a"), None);
        assert!(is_foundation("palette.primary.500") && is_foundation("material.grain"));
        assert!(!is_foundation("shell.background") && !is_foundation("shaper.x"));
    }
}
