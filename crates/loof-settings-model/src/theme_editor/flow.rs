//! What Carve still asks of the old continuous flow of the Theme editor: which Effects
//! an object panel is the panel of ([`related_effects_target`]) and which shared Module type a node
//! belongs to ([`shared_module_type`]). The flow itself is gone with the Theme page.

use loof_style::popup_motion::PresentationKind;

use crate::registry::Registry;

/// What the Effects of a panel are the Effects of: the target they declare (`bar`, `dock` or
/// `surfaces`, as [`crate::effects::Target::wire`] writes it) and, for a popup surface, which of
/// Flyouts, Panels and Overlays the panel is. `None` for a panel with no Related effects.
pub fn related_effects_target(object: &str) -> Option<(&'static str, Option<PresentationKind>)> {
    Some(match object {
        "bar" => ("bar", None),
        "dock" => ("dock", None),
        "surfaces.flyout" => ("surfaces", Some(PresentationKind::Flyout)),
        "surfaces.panel" => ("surfaces", Some(PresentationKind::Panel)),
        "surfaces.overlay" => ("surfaces", Some(PresentationKind::Overlay)),
        _ => return None,
    })
}

/// The nearest shared Module type (`modules.<type>`) to `node_id` (itself or one of its
/// ancestors) that has configuration parameters: where "Behavior in Objects ↗" leads.
pub fn shared_module_type(registry: &Registry, node_id: &str) -> Option<String> {
    let mut current = node_id.to_owned();
    loop {
        if let Some(node) = registry.node(&current)
            && is_module_catalog_node(node)
            && has_document_children(registry, &current, "config")
        {
            return Some(node.key.clone().unwrap_or_else(|| {
                current[current.rfind('.').map_or(0, |dot| dot + 1)..].to_owned()
            }));
        }
        let dot = current.rfind('.')?;
        current.truncate(dot);
    }
}

fn is_module_catalog_node(node: &crate::registry::Node) -> bool {
    let Some(rest) = node.id.strip_prefix("modules.") else {
        return false;
    };
    !rest.is_empty() && !rest.contains('.') && node.description.is_some()
}

fn has_document_children(registry: &Registry, node_id: &str, document: &str) -> bool {
    let prefix = format!("{node_id}.");
    registry.params().iter().any(|param| {
        (if document == "theme" {
            param.in_theme_editor()
        } else {
            param.document == document
        }) && param.id.starts_with(&prefix)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bar_the_dock_and_the_three_popup_surfaces_have_related_effects() {
        // The panels that open on their Effects, and nowhere else (not the Common
        // surfaces, not a Module).
        assert_eq!(related_effects_target("bar"), Some(("bar", None)));
        assert_eq!(related_effects_target("dock"), Some(("dock", None)));
        assert_eq!(
            related_effects_target("surfaces.flyout"),
            Some(("surfaces", Some(PresentationKind::Flyout)))
        );
        assert_eq!(
            related_effects_target("surfaces.panel"),
            Some(("surfaces", Some(PresentationKind::Panel)))
        );
        assert_eq!(
            related_effects_target("surfaces.overlay"),
            Some(("surfaces", Some(PresentationKind::Overlay)))
        );
        assert_eq!(related_effects_target("surfaces.common"), None);
        assert_eq!(related_effects_target("modules.cpu"), None);
    }
}
