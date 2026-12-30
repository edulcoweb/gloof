//! Settings that the material does not render are dead levers: Carve's lists leave them out and
//! Every value says why (P10-P12 of the Look face).
//!
//! The matrix is read from the host (`loof-gpui-host/src/materials.rs`, `glass.rs`) and from
//! `loof-shell-native/src/material_surface.rs`: the capture blur radius is only used by Custom Blur
//! and Custom Glass; the Custom Glass recipe, Neon contours and Chromatic motion are stages of the
//! sole Custom Glass pipeline; system materials (Acrylic, Thin, Mica, Mica Alt) are drawn by
//! Windows, without radius or recipe; grain is painted on every material except "No
//! material"; the tint (color and opacity) is painted everywhere. A value already set for a hidden
//! setting stays in the document: only the display changes.
//!
//! The rule is the registry's `when`, read by `dead_lever` on the values the shell draws.

use loof_settings_model::Registry;
use loof_settings_model::engine::{self, Values};
use loof_settings_model::theme_editor::look::dead_lever;
use loof_settings_model::theme_editor::look::source::LookInput;

const MATERIALS: [&str; 8] = [
    "off",
    "wallpaper",
    "blur",
    "custom-glass",
    "acrylic",
    "thin",
    "mica",
    "mica-alt",
];

fn registry() -> Registry {
    Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
}

fn pairs(values: &[(&str, &str)]) -> Values {
    values
        .iter()
        .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
        .collect()
}

/// The setting `id` has an effect with `values`: Carve offers it, it is no dead lever. An id the
/// registry does not know would pass for ever, so it is refused.
fn lives(registry: &Registry, values: &Values, id: &str) -> bool {
    assert!(registry.param(id).is_some(), "{id} is not in the registry");
    dead_lever(&LookInput::new(registry, values, values), id).is_none()
}

/// The Glass preset selects a recipe and drives no CSS itself (`status = "orphan"`, a macro
/// selector): it is no lever, so only its condition is the rule.
const PRESET: &str = "shell.background.custom-glass.preset";

/// The condition of the registry on `id` holds with `values`.
fn when_holds(registry: &Registry, values: &Values, id: &str) -> bool {
    let when = registry.param(id).and_then(|param| param.when.clone());
    let lookup = |other: &str| -> engine::EngineResult<Option<String>> {
        engine::resolve(registry, values, other).map(|resolved| Some(resolved.value))
    };
    when.is_none_or(|when| engine::evaluate_when(&when, &lookup).unwrap())
}

const RECIPE: [&str; 14] = [
    "shell.background.custom-glass.refraction",
    "shell.background.custom-glass.depth",
    "shell.background.custom-glass.curve",
    "shell.background.custom-glass.outer-ring",
    "shell.background.custom-glass.dispersion",
    "shell.background.custom-glass.magnify",
    "shell.background.custom-glass.saturation",
    "shell.background.custom-glass.light-floor",
    "shell.background.custom-glass.rim",
    "shell.background.custom-glass.rim-width",
    "shell.background.custom-glass.dark-edge",
    "shell.background.custom-glass.light-spill",
    "shell.background.custom-glass.inner-glow",
    "shell.background.custom-glass.inner-shade",
];

#[test]
fn the_shell_shows_only_what_its_material_renders() {
    let registry = registry();
    for material in MATERIALS {
        // Neon contours and Chromatic motion are on in the document: their titles and settings
        // nevertheless only display under Custom Glass.
        let values = pairs(&[
            ("shell.background.material", material),
            ("shell.neon.enabled", "1"),
            ("shell.chromatic-motion.enabled", "1"),
        ]);
        let custom_glass = material == "custom-glass";
        assert_eq!(
            when_holds(&registry, &values, PRESET),
            custom_glass,
            "{material}: the Glass preset"
        );
        for id in RECIPE {
            assert_eq!(
                lives(&registry, &values, id),
                custom_glass,
                "{material}: {id}"
            );
        }
        for id in [
            "shell.neon.enabled",
            "shell.neon.intensity",
            "shell.neon.sensitivity",
            "shell.neon.softness",
            "shell.neon.separation",
            "shell.neon.primary",
            "shell.neon.secondary",
            "shell.chromatic-motion.enabled",
            "shell.chromatic-motion.pattern",
            "shell.chromatic-motion.target",
            "shell.chromatic-motion.amount",
            "shell.chromatic-motion.speed",
            "shell.chromatic-motion.primary",
            "shell.chromatic-motion.secondary",
        ] {
            assert_eq!(
                lives(&registry, &values, id),
                custom_glass,
                "{material}: {id}"
            );
        }
        assert_eq!(
            lives(&registry, &values, "shell.background.blur-radius"),
            matches!(material, "blur" | "custom-glass"),
            "{material}: capture blur radius"
        );
        for id in [
            "shell.background.grain.opacity",
            "shell.background.grain.opacity",
            "shell.background.grain.size",
        ] {
            assert_eq!(
                lives(&registry, &values, id),
                material != "off",
                "{material}: {id}"
            );
        }
        // The tint is painted under all materials.
        assert!(
            lives(&registry, &values, "shell.background.color"),
            "{material}"
        );
        assert!(
            lives(&registry, &values, "shell.background.material"),
            "{material}"
        );
    }
}

#[test]
fn a_hidden_setting_keeps_its_stored_value_and_comes_back_with_it() {
    let registry = registry();
    let stored = pairs(&[
        ("shell.background.material", "mica"),
        ("shell.neon.enabled", "1"),
        ("shell.neon.intensity", "1.5"),
        ("shell.chromatic-motion.enabled", "1"),
        ("shell.background.custom-glass.refraction", "9"),
    ]);
    for id in [
        "shell.neon.enabled",
        "shell.neon.intensity",
        "shell.chromatic-motion.enabled",
        "shell.background.custom-glass.refraction",
    ] {
        assert!(!lives(&registry, &stored, id), "{id} is dead under Mica");
    }
    // Changing material erases nothing: out-of-scope values stay in the document.
    let back = engine::set_value(
        &registry,
        &stored,
        "shell.background.material",
        "custom-glass",
    )
    .unwrap();
    for (id, value) in &stored {
        if id != "shell.background.material" {
            assert_eq!(back.get(id), Some(value), "{id} is kept");
        }
    }
    for id in [
        "shell.neon.enabled",
        "shell.neon.intensity",
        "shell.chromatic-motion.enabled",
        "shell.background.custom-glass.refraction",
    ] {
        assert!(
            lives(&registry, &back, id),
            "{id} is back under Custom Glass"
        );
    }
    // And vice versa: going back under Mica hides them without touching the document.
    let away = engine::set_value(&registry, &back, "shell.background.material", "mica").unwrap();
    for (id, value) in &stored {
        if id != "shell.background.material" {
            assert_eq!(away.get(id), Some(value), "{id} is kept");
        }
    }
    assert!(!lives(&registry, &away, "shell.neon.enabled"));
}

/// Each surface that has its own material only shows, for it, what the host renders.
#[test]
fn every_surface_shows_only_what_its_own_material_renders() {
    let registry = registry();
    let surfaces = [
        "bar",
        "dock",
        "surfaces.common",
        "surfaces.flyout",
        "surfaces.panel",
        "surfaces.overlay",
    ];
    for surface in surfaces {
        let material = format!("{surface}.background.material");
        for value in MATERIALS {
            // The Shell stays on Mica: only the surface's own material changes.
            let values = pairs(&[
                ("shell.background.material", "mica"),
                (material.as_str(), value),
            ]);
            let is_visible = |id: &str| lives(&registry, &values, id);
            assert_eq!(
                is_visible(&format!("{surface}.background.blur-radius")),
                matches!(value, "blur" | "custom-glass"),
                "{surface} = {value}: blur radius"
            );
            for id in [
                "background.grain.opacity",
                "background.grain.opacity",
                "background.grain.size",
            ] {
                assert_eq!(
                    is_visible(&format!("{surface}.{id}")),
                    value != "off",
                    "{surface} = {value}: {id}"
                );
            }
        }
    }
}

#[test]
fn the_bar_islands_exist_only_for_the_materials_gloof_computes() {
    let registry = registry();
    for material in MATERIALS {
        let values = pairs(&[
            ("bar.background.material", material),
            ("modules.common.chip.enabled", "1"),
        ]);
        assert_eq!(
            lives(&registry, &values, "bar.background.islands"),
            matches!(material, "blur" | "custom-glass"),
            "{material}"
        );
        // The rest of the swatch is settable under all materials.
        assert!(lives(&registry, &values, "modules.common.chip.radius"));
    }
}

/// A surface's own background follows the same matrix: under Mica, neither blur radius nor recipe.
#[test]
fn an_opened_dock_background_group_follows_the_same_matrix() {
    let registry = registry();
    for material in MATERIALS {
        let values = pairs(&[("dock.background.material", material)]);
        assert!(
            lives(&registry, &values, "dock.background.material"),
            "{material}"
        );
        assert_eq!(
            lives(&registry, &values, "dock.background.blur-radius"),
            matches!(material, "blur" | "custom-glass"),
            "{material}: blur radius"
        );
        assert_eq!(
            lives(&registry, &values, "dock.background.grain.opacity"),
            material != "off",
            "{material}: highlight"
        );
    }
}

/// How deep the Dock's icons sit in the glass, and how much of its tone they take, are shown
/// with the glass settings, under the materials that draw a glass over the content, and nowhere else.
#[test]
fn the_dock_content_depth_and_tone_show_with_blur_and_custom_glass_only() {
    let registry = registry();
    for material in MATERIALS {
        let values = pairs(&[("dock.background.material", material)]);
        for id in [
            "dock.background.content-depth",
            "dock.background.content-tone",
        ] {
            assert_eq!(
                lives(&registry, &values, id),
                matches!(material, "blur" | "custom-glass"),
                "{material}: {id}"
            );
        }
    }
}

/// The Dock's material and its tint sit in the same Background node. The tint is painted
/// over every material, so its row is there whatever the material.
#[test]
fn the_dock_background_node_holds_the_tint_next_to_the_material() {
    let registry = registry();
    for material in MATERIALS {
        let values = pairs(&[("dock.background.material", material)]);
        assert!(
            lives(&registry, &values, "dock.background.color"),
            "{material}"
        );
    }
    // Under Frame there is no second Background node any more.
    assert!(registry.node("dock.frame.background").is_none());
    assert!(
        registry
            .params()
            .iter()
            .all(|param| !param.id.starts_with("dock.frame.background."))
    );
}

const DOCK_NEON_AND_MOTION: [&str; 9] = [
    "dock.background.neon.enabled",
    "dock.background.neon.intensity",
    "dock.background.neon.sensitivity",
    "dock.background.neon.softness",
    "dock.background.neon.separation",
    "dock.background.neon.primary",
    "dock.background.chromatic-motion.enabled",
    "dock.background.chromatic-motion.pattern",
    "dock.background.chromatic-motion.target",
];

/// Neon contours and Chromatic motion are live under Dock > Background when the DOCK is
/// in Custom Glass, whatever the Shell's material is (Mica, for instance): the condition is read on the
/// Dock's own material. The Shell's own Neon and Chromatic motion stay tied to the Shell's material.
#[test]
fn the_dock_neon_and_chromatic_motion_follow_the_docks_own_material() {
    let registry = registry();
    for shell in MATERIALS {
        for dock in MATERIALS {
            let values = pairs(&[
                ("shell.background.material", shell),
                ("dock.background.material", dock),
                ("dock.background.neon.enabled", "1"),
                ("dock.background.chromatic-motion.enabled", "1"),
                ("shell.neon.enabled", "1"),
                ("shell.chromatic-motion.enabled", "1"),
            ]);
            for id in DOCK_NEON_AND_MOTION {
                assert_eq!(
                    lives(&registry, &values, id),
                    dock == "custom-glass",
                    "shell {shell}, dock {dock}: {id}"
                );
            }
            assert_eq!(
                lives(&registry, &values, "shell.neon.intensity"),
                shell == "custom-glass",
                "shell {shell}, dock {dock}: the Shell's own Neon"
            );
        }
    }
    // A Dock that does not set its material inherits the Shell's: Custom Glass shows them too.
    let inherited = pairs(&[
        ("shell.background.material", "custom-glass"),
        ("dock.background.neon.enabled", "1"),
    ]);
    assert!(lives(
        &registry,
        &inherited,
        "dock.background.neon.intensity"
    ));
}

/// The Dock's Neon contours inherit the Shell's value until the Dock overrides it; an override changes the
/// Dock alone.
#[test]
fn the_dock_neon_inherits_the_shell_value_until_it_overrides_it() {
    let registry = registry();
    let value_of = |values: &Values, id: &str| {
        engine::resolve(&registry, values, id)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"))
            .value
    };
    let shell_only = pairs(&[("shell.neon.intensity", "1.6"), ("shell.neon.enabled", "1")]);
    assert_eq!(
        value_of(&shell_only, "dock.background.neon.intensity"),
        "1.6"
    );
    assert_eq!(value_of(&shell_only, "dock.background.neon.enabled"), "1");
    let overridden = pairs(&[
        ("shell.neon.intensity", "1.6"),
        ("dock.background.neon.intensity", "0.4"),
    ]);
    assert_eq!(
        value_of(&overridden, "dock.background.neon.intensity"),
        "0.4"
    );
    assert_eq!(value_of(&overridden, "shell.neon.intensity"), "1.6");
}
