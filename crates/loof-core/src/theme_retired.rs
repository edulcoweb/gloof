//! The 40 Theme parameters that left the registry with Theme format 19.
//!
//! Nothing read them any more: the composed values that fed the former CSS host, the "native glass"
//! switches the material of a background replaced, the highlight opacities whose reflection is no
//! longer drawn, six settings of the custom glass and the sizes of the Tray overflow. They
//! stayed declared so that an older Theme still loaded; the migration drops their keys instead
//! ([`take_retired`]), and this list is the only place that still names them.

use std::collections::BTreeMap;

/// `(id, CSS name)` of each parameter: the CSS name is how a document of format 3 and older spelt
/// it.
pub(crate) const RETIRED: [(&str, &str); 40] = [
    (
        "bar.background.native-glass-enabled",
        "--bar-native-glass-enabled",
    ),
    (
        "bar.background.highlight-opacity",
        "--bar-glass-highlight-opacity",
    ),
    ("dock.composed.text", "--dock-fg"),
    ("dock.composed.accent", "--dock-accent"),
    ("dock.composed.accent-focus", "--dock-accent-focus"),
    (
        "dock.background.native-glass-enabled",
        "--dock-native-glass-enabled",
    ),
    (
        "dock.background.highlight-opacity",
        "--dock-glass-highlight-opacity",
    ),
    ("dock.frame.composed.border", "--dock-border"),
    ("dock.frame.composed.radius", "--dock-radius"),
    ("dock.frame.composed.radius-fallback", "--border-radius"),
    ("dock.items.composed.radius", "--ic-radius"),
    (
        "dock.modules.applications.icons.use-bar-settings",
        "--dock-application-icon-use-bar-settings",
    ),
    (
        "dock.modules.applications.indicators.counter.composed.background",
        "--badge-bg",
    ),
    (
        "dock.modules.applications.indicators.counter.composed.text",
        "--badge-fg",
    ),
    (
        "dock.modules.applications.indicators.focus.composed.width",
        "--focus-width",
    ),
    (
        "dock.modules.applications.indicators.focus.composed.height",
        "--focus-height",
    ),
    (
        "dock.modules.applications.indicators.focus.composed.radius",
        "--focus-radius",
    ),
    (
        "dock.modules.applications.indicators.focus.composed.color",
        "--focus-color",
    ),
    ("material.highlight-opacity", "--glass-highlight-opacity"),
    (
        "modules.tray.composed.overflow-item-size",
        "--systray-overflow-item-size",
    ),
    (
        "modules.tray.composed.overflow-icon-size",
        "--systray-overflow-icon-size",
    ),
    (
        "modules.tray.composed.overflow-gap",
        "--systray-overflow-gap",
    ),
    (
        "shell.background.highlight-opacity",
        "--shell-background-highlight-opacity",
    ),
    (
        "shell.background.custom-glass.angle",
        "--shell-custom-glass-angle",
    ),
    (
        "shell.background.custom-glass.zoom",
        "--shell-custom-glass-zoom",
    ),
    (
        "shell.background.custom-glass.edge-refraction",
        "--shell-custom-glass-edge-refraction",
    ),
    (
        "shell.background.custom-glass.color-spread",
        "--shell-custom-glass-color-spread",
    ),
    (
        "shell.background.custom-glass.color-bleed",
        "--shell-custom-glass-color-bleed",
    ),
    (
        "shell.background.custom-glass.edge-light",
        "--shell-custom-glass-edge-light",
    ),
    ("surfaces.common.composed.background", "--popup-bg"),
    ("surfaces.common.composed.border", "--popup-border"),
    ("surfaces.common.composed.radius", "--popup-radius"),
    ("surfaces.common.composed.shadow", "--popup-shadow"),
    (
        "surfaces.common.background.highlight-opacity",
        "--popup-surface-background-highlight-opacity",
    ),
    (
        "surfaces.flyout.background.native-glass-enabled",
        "--flyout-native-glass-enabled",
    ),
    (
        "surfaces.flyout.background.highlight-opacity",
        "--flyout-glass-highlight-opacity",
    ),
    (
        "surfaces.overlay.background.native-glass-enabled",
        "--overlay-native-glass-enabled",
    ),
    (
        "surfaces.overlay.background.highlight-opacity",
        "--overlay-glass-highlight-opacity",
    ),
    (
        "surfaces.panel.background.native-glass-enabled",
        "--panel-native-glass-enabled",
    ),
    (
        "surfaces.panel.background.highlight-opacity",
        "--panel-glass-highlight-opacity",
    ),
];

/// Whether `name` is the CSS name of one of the parameters: a format 3 document that carries it
/// loses nothing a Theme still reads.
pub(crate) fn is_retired_css(name: &str) -> bool {
    RETIRED.iter().any(|(_, css)| *css == name)
}

/// Removes the keys of the parameters from `values`, by id and by CSS name, whatever they held.
/// Returns how many keys went.
pub(crate) fn take_retired(values: &mut BTreeMap<String, String>) -> usize {
    RETIRED
        .iter()
        .flat_map(|(id, css)| [*id, *css])
        .filter(|key| values.remove(*key).is_some())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_registry::Registry;

    #[test]
    fn no_listed_key_is_a_parameter_of_the_registry_any_more() {
        for (id, css) in RETIRED {
            assert!(Registry.param(id).is_none(), "{id} is declared again");
            assert!(
                crate::theme_keys::id_for_css_name(css).is_none(),
                "{css} names a parameter again"
            );
        }
    }

    #[test]
    fn the_keys_are_distinct() {
        let keys: std::collections::BTreeSet<&str> =
            RETIRED.iter().flat_map(|(id, css)| [*id, *css]).collect();
        assert_eq!(keys.len(), 80);
    }

    #[test]
    fn take_retired_removes_both_spellings_and_keeps_the_rest() {
        let mut values = BTreeMap::from([
            ("dock.composed.text".to_owned(), "#fff".to_owned()),
            ("--dock-fg".to_owned(), "#000".to_owned()),
            ("--popup-shadow".to_owned(), "none".to_owned()),
            ("dock.composed.muted-text".to_owned(), "#888".to_owned()),
            ("shape.radius".to_owned(), "3px".to_owned()),
        ]);
        assert_eq!(take_retired(&mut values), 3);
        assert_eq!(
            values.keys().map(String::as_str).collect::<Vec<_>>(),
            ["dock.composed.muted-text", "shape.radius"]
        );
        assert_eq!(take_retired(&mut values), 0);
    }
}
