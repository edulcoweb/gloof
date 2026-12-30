//! The registry `palette.*` colors arranged by section for the kit's color picker: one title per
//! registry group ("Primary", "Plane", "Feedback"…), in
//! an order that puts first what is sought most (the identity color, the planes, the text).
//! The titles come from the registry (the `palette.<group>` nodes): a group added later
//! appears on its own, after the known groups.

use loof_gpui_kit::color_picker::PaletteColor;
use loof_settings_model::Registry;
use loof_settings_model::registry::Param;

/// The order of the sections: the identity color first, then what follows from it, the planes, the
/// text, the borders, the status feedback, the brand, finally the semantic aliases.
const ORDER: [&str; 8] = [
    "primary", "accent", "plane", "text", "border", "feedback", "brand", "semantic",
];

/// The group of a `palette.<group>.<name>` color.
fn group_of(id: &str) -> Option<&str> {
    id.strip_prefix("palette.")?.split('.').next()
}

/// The palette entry of a `palette.*` setting: its color, and its section (the group label
/// in the registry).
pub fn palette_color(registry: &Registry, param: &Param, color: gpui::Rgba) -> PaletteColor {
    let entry = PaletteColor::new(param.label.clone(), color);
    match group_of(&param.id) {
        Some(group) => entry.section(loof_settings_model::theme_editor::hierarchy::label_of(
            registry,
            &format!("palette.{group}"),
        )),
        None => entry,
    }
}

/// The full name of a Theme color, as the link row said it: "Theme · Primary · Hover". The label
/// is omitted when it repeats the group: "Theme · Primary".
pub fn full_name(registry: &Registry, id: &str) -> String {
    use loof_settings_model::theme_editor::hierarchy::{crumb_for, label_of, parent_id_of};
    let label = label_of(registry, id);
    let group = parent_id_of(registry, id).map(|parent| label_of(registry, &parent));
    let place = crumb_for(registry, id).text;
    if group.as_deref() == Some(label.as_str()) {
        place
    } else {
        format!("{place} · {label}")
    }
}

/// The palette entry of a Theme color offered to the picker's list: its resolved color, its
/// section, its **reference** (its id: choosing it writes `{id}`, not a copy) and its full name.
pub fn reference_color(registry: &Registry, param: &Param, color: gpui::Rgba) -> PaletteColor {
    palette_color(registry, param, color)
        .referencing(param.id.clone())
        .with_full_name(full_name(registry, &param.id))
}

/// The rank of a group in [`ORDER`]; unknown groups follow, in registry order.
fn rank(id: &str) -> usize {
    group_of(id)
        .and_then(|group| ORDER.iter().position(|known| *known == group))
        .unwrap_or(ORDER.len())
}

/// Arranges the `(id, color)` entries by section, without changing the order within a section.
pub fn order<T>(entries: &mut [(String, T)]) {
    entries.sort_by_key(|(id, _)| rank(id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_come_in_the_documented_order_and_keep_registry_order_inside() {
        let mut entries: Vec<(String, ())> = [
            "palette.semantic.bg",
            "palette.plane.bg",
            "palette.primary.500",
            "palette.zzz.new",
            "palette.primary.200",
            "palette.feedback.ok",
        ]
        .map(|id| (id.to_owned(), ()))
        .into();
        order(&mut entries);
        let ids: Vec<&str> = entries.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "palette.primary.500",
                "palette.primary.200",
                "palette.plane.bg",
                "palette.feedback.ok",
                "palette.semantic.bg",
                "palette.zzz.new",
            ]
        );
    }

    #[test]
    fn the_group_is_the_second_segment_of_the_id() {
        assert_eq!(group_of("palette.primary.500"), Some("primary"));
        assert_eq!(group_of("dock.frame.radius.top-left"), None);
    }

    #[test]
    fn a_theme_colour_is_named_by_its_group_unless_its_label_repeats_it() {
        let registry =
            Registry::from_value(&loof_registry::Registry.to_json()).expect("compiled registry");
        assert_eq!(
            full_name(&registry, "palette.primary.400"),
            "Theme · Primary · Hover"
        );
        assert_eq!(
            full_name(&registry, "palette.primary.500"),
            "Theme · Primary"
        );
        assert_eq!(
            full_name(&registry, "palette.plane.bg"),
            "Theme · Plane · Background"
        );
        let param = registry.param("palette.plane.bg").expect("a token");
        let entry = reference_color(&registry, param, gpui::rgb(0x08090a));
        assert_eq!(entry.reference, Some("palette.plane.bg".into()));
        assert_eq!(entry.short_name(), "Plane · Background");
        assert_eq!(entry.full_name(), "Theme · Plane · Background");
    }
}
