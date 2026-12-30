//! The alpha belongs to the colour. The registry lost the 26
//! opacities that only faded their own colour and kept seven layer opacities (the Shell, the Bar,
//! the Dock and the four Surfaces); those seven went too. No `(<base>.color,
//! <base>.opacity)` pair is left in the registry: every transparency of a fill is the alpha of its
//! colour, and the grain and the highlight keep their own opacity.

use loof_registry::{Kind, Registry};

/// The seven layer opacities that were removed, and the CSS names they answered to.
const LAYER_OPACITIES: &[(&str, &[&str])] = &[
    ("shell.background.opacity", &["--shell-background-opacity"]),
    ("bar.background.opacity", &["--bar-background-opacity"]),
    (
        "dock.background.opacity",
        &[
            "--dock-frame-background-opacity",
            "dock.frame.background.opacity",
        ],
    ),
    (
        "surfaces.common.background.opacity",
        &["--popup-surface-background-opacity"],
    ),
    (
        "surfaces.flyout.background.opacity",
        &["--flyout-background-opacity"],
    ),
    (
        "surfaces.overlay.background.opacity",
        &["--overlay-background-opacity"],
    ),
    (
        "surfaces.panel.background.opacity",
        &["--panel-background-opacity"],
    ),
];

#[test]
fn the_layer_opacities_are_gone() {
    for (id, aliases) in LAYER_OPACITIES {
        assert!(Registry.param(id).is_none(), "{id} should be gone");
        for alias in *aliases {
            assert!(Registry.by_alias(alias).is_none(), "{alias} should be gone");
        }
    }
}

#[test]
fn no_colour_has_an_opacity_sibling() {
    let numbers: Vec<&str> = Registry
        .params()
        .iter()
        .filter(|param| param.kind == Kind::Number)
        .map(|param| param.id)
        .collect();
    for color in Registry.params().iter().filter(|p| p.kind == Kind::Color) {
        if let Some(base) = color.id.strip_suffix(".color") {
            let sibling = format!("{base}.opacity");
            assert!(
                !numbers.contains(&sibling.as_str()),
                "{} has an opacity sibling, {sibling}: its transparency is its alpha",
                color.id
            );
        }
    }
}

/// The 30 removed ids: 26 opacities that only faded their own colour, the four frame
/// shadow opacities (the Dock's became a colour, the three of the Surfaces were never drawn).
#[test]
fn the_duplicate_opacities_are_gone() {
    for id in [
        "bar.chips.background.opacity",
        "bar.chips.border.opacity",
        "bar.chips.shadow.opacity",
        "bar.modules.separator.background.opacity",
        "bar.modules.separator.border.opacity",
        "bar.modules.separator.shadow.opacity",
        "dock.modules.separator.background.opacity",
        "dock.modules.separator.border.opacity",
        "dock.modules.separator.shadow.opacity",
        "modules.separator.background.opacity",
        "modules.separator.border.opacity",
        "modules.separator.shadow.opacity",
        "dock.frame.border.opacity",
        "dock.items.background.opacity",
        "dock.items.border.opacity",
        "dock.items.shadow.opacity",
        "dock.modules.applications.indicators.counter.shadow.opacity",
        "dock.modules.applications.indicators.focus.shadow.opacity",
        "dock.modules.applications.indicators.open-window.shadow.opacity",
        "surfaces.common.frame.border.opacity",
        "surfaces.flyout.frame.border.opacity",
        "surfaces.panel.frame.border.opacity",
        "surfaces.common.items.background.opacity",
        "surfaces.flyout.items.background.opacity",
        "surfaces.overlay.items.background.opacity",
        "surfaces.panel.items.background.opacity",
        "dock.frame.shadow-opacity",
        "surfaces.common.frame.shadow-opacity",
        "surfaces.flyout.frame.shadow-opacity",
        "surfaces.panel.frame.shadow-opacity",
    ] {
        assert!(Registry.param(id).is_none(), "{id} should be gone");
    }
}

/// The chip part of the modules has colours only, on the common base and on each of the
/// types generated from it: the opacities removed from `bar.chips.*` do not come back
/// under `modules.<type>.chip.*`.
#[test]
fn the_chip_part_has_no_opacity() {
    let chips: Vec<&str> = Registry
        .params()
        .iter()
        .map(|param| param.id)
        .filter(|id| id.starts_with("modules.") && id.contains(".chip."))
        .collect();
    assert!(
        chips.len() > 100,
        "the base and the 24 types: {}",
        chips.len()
    );
    let opacities: Vec<&&str> = chips.iter().filter(|id| id.contains("opacity")).collect();
    assert!(opacities.is_empty(), "{opacities:?}");
}

/// The colour that took over a removed opacity keeps its transparency in its default, in the
/// "token · alpha" form ([`loof_style::color_alpha`]-shaped text).
#[test]
fn the_colours_that_took_over_an_opacity_carry_it_in_their_default() {
    for (id, expected) in [
        (
            "modules.common.chip.background.color",
            "color-mix(in srgb, {palette.plane.raised} 82%, transparent)",
        ),
        (
            "modules.common.chip.shadow.color",
            "color-mix(in srgb, #000000 24%, transparent)",
        ),
        (
            "dock.frame.border.color",
            "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)",
        ),
        (
            "dock.items.border.color",
            "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)",
        ),
        (
            "surfaces.common.frame.border.color",
            "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)",
        ),
        (
            "dock.frame.shadow.color",
            "color-mix(in srgb, #000000 calc({material.shadow-opacity} * 100%), transparent)",
        ),
        (
            "shell.background.color",
            "color-mix(in srgb, {palette.plane.surface} calc({material.opacity} * 100%), transparent)",
        ),
    ] {
        assert_eq!(Registry.param(id).expect(id).default, expected, "{id}");
    }
}
