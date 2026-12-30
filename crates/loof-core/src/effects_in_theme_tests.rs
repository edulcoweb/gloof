use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use loof_ipc::SurfaceId;
use loof_style::popup_motion::PresentationKind;

use super::*;
use crate::effects::{
    EffectAssignment, EffectRuntime, EffectTarget, ParameterValue, SurfaceOverride,
    ThemeTokenReference,
};

fn root(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "loof-effects-in-theme-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn id(name: &str) -> SurfaceId {
    SurfaceId::new_public(name).unwrap()
}

fn surfaces() -> BTreeMap<SurfaceId, EffectTarget> {
    BTreeMap::from([
        (id("main_dock"), EffectTarget::Dock),
        (id("side_dock"), EffectTarget::Dock),
        (id("top_bar"), EffectTarget::Bar),
        (SurfaceId::internal_popup(), EffectTarget::NotificationPanel),
    ])
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(value)
}

fn text(value: &str) -> ParameterValue {
    ParameterValue::Text(value.to_owned())
}

fn assignment(
    effect: &str,
    scope: AssignmentScope,
    parameters: &[(&str, ParameterValue)],
) -> EffectAssignment {
    EffectAssignment {
        effect: effect.to_owned(),
        enabled: true,
        scope,
        parameters: parameters
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect(),
        overrides: BTreeMap::new(),
        presentations: BTreeSet::new(),
    }
}

/// A profile as the beta left it: every bundled Effect assigned, some of it customised.
fn assignments() -> Vec<EffectAssignment> {
    let organic = assignment(
        "gloof-dock-organic-motion",
        AssignmentScope::AllDocks,
        &[
            ("magnification_scale", number(2.15)),
            ("influence", text("160px")),
        ],
    );
    let systray = assignment(
        "gloof-systray-organic-drag",
        AssignmentScope::AllBars,
        &[
            ("pickup_scale", number(1.2)),
            ("source_opacity", number(1.0)),
            (
                "indicator_color",
                ParameterValue::Theme(ThemeTokenReference {
                    theme: "--primary-700".to_owned(),
                }),
            ),
        ],
    );
    let motion = assignment(
        "gloof-surface-motion",
        AssignmentScope::Presentations {
            kinds: [PresentationKind::Flyout, PresentationKind::Overlay].into(),
        },
        &[
            ("enter-duration", number(260.0)),
            ("origin", text("cursor")),
        ],
    );
    let mut liquid = assignment(
        "gloof-liquid",
        AssignmentScope::AllDocks,
        &[("amount", number(1.15))],
    );
    liquid.presentations = [PresentationKind::Panel].into();
    let mut response = assignment("gloof-dock-app-response", AssignmentScope::AllDocks, &[]);
    response.overrides = BTreeMap::from([
        (
            id("main_dock"),
            SurfaceOverride {
                enabled: Some(false),
                parameters: BTreeMap::new(),
            },
        ),
        (
            id("side_dock"),
            SurfaceOverride {
                enabled: None,
                parameters: BTreeMap::from([("intensity".to_owned(), number(2.0))]),
            },
        ),
    ]);
    vec![organic, systray, motion, liquid, response]
}

fn open(root: &Path) -> (EffectRuntime, ThemeLibrary) {
    let effects = EffectRuntime::open_or_create(root.join("effects"), surfaces()).unwrap();
    let themes = ThemeLibrary::open_or_seed(root.join("themes"), BTreeMap::new()).unwrap();
    (effects, themes)
}

/// The Effect layer of every surface, read the way the core draws it.
fn drawn(effects: &EffectRuntime, themes: &ThemeLibrary) -> BTreeMap<String, Option<String>> {
    let stack = themes
        .style_stack(
            themes.active_id(),
            themes.active_layer_ids(),
            themes.layer_targets(),
            None,
        )
        .unwrap();
    surfaces()
        .into_keys()
        .map(|surface| {
            let slice = effects.slice(&surface).unwrap();
            let theme = stack.theme_for(slice, &surface);
            (
                surface.to_string(),
                effects.effect_css(&surface, Some(&theme)),
            )
        })
        .collect()
}

fn layer_targeting<'a>(
    themes: &'a ThemeLibrary,
    target: &str,
) -> (usize, &'a BTreeMap<String, String>) {
    let (id, _) = themes
        .layer_targets()
        .iter()
        .find(|(_, list)| list.len() == 1 && list[0] == target)
        .unwrap_or_else(|| panic!("no layer for {target}"));
    let at = themes
        .active_layer_ids()
        .iter()
        .position(|active| active == id)
        .unwrap();
    (at, &themes.profile(id).unwrap().values)
}

#[test]
fn a_fresh_profile_moves_into_nothing_and_draws_as_seeded() {
    let root = root("fresh");
    let (effects, mut themes) = open(&root);
    assert!(effects.theme_driven_assignments().is_empty());
    let before = drawn(&effects, &themes);
    let theme = themes.profile(themes.active_id()).unwrap().values.clone();
    assert!(migrate(&effects, &mut themes).is_empty());
    // The seeded assignments are the registry's defaults: the Theme takes no key, no layer is made.
    assert_eq!(themes.profile(themes.active_id()).unwrap().values, theme);
    assert!(
        themes.layer_targets().is_empty(),
        "{:?}",
        themes.layer_targets()
    );
    assert!(effects.theme_driven_assignments().is_empty());
    assert_eq!(drawn(&effects, &themes), before);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_assignments_move_into_the_active_theme_and_the_layers_and_draw_the_same() {
    let root = root("move");
    let (effects, mut themes) = open(&root);
    effects.replace_assignments(assignments()).unwrap();
    let before = drawn(&effects, &themes);

    let problems = migrate(&effects, &mut themes);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("source_opacity"), "{problems:?}");

    // The Theme, sparse.
    let theme = &themes.profile(themes.active_id()).unwrap().values;
    for (key, value) in [
        ("effects.dock-organic-motion.magnification-scale", "2.15"),
        ("effects.dock-organic-motion.influence", "160px"),
        ("effects.systray-drag.pickup-scale", "1.2"),
        (
            "effects.systray-drag.indicator-color",
            "{palette.primary.700}",
        ),
        ("effects.surface-motion.enter-duration", "260"),
        ("effects.surface-motion.origin", "cursor"),
        ("effects.surface-motion.panel", "0"),
        ("effects.liquid.enabled", "1"),
        ("effects.liquid.panel", "1"),
        ("effects.liquid.amount", "1.15"),
    ] {
        assert_eq!(theme.get(key).map(String::as_str), Some(value), "{key}");
    }
    for absent in [
        "effects.dock-organic-motion.enabled",
        "effects.surface-motion.flyout",
        "effects.liquid.flyout",
        "effects.systray-drag.source-opacity",
    ] {
        assert!(!theme.contains_key(absent), "{absent}");
    }
    // Liquid on the Docks alone, the tray's drag on the Bars alone: the switches of each type,
    // at their defaults, and no layer of a type.
    for absent in [
        "effects.liquid.bar",
        "effects.liquid.dock",
        "effects.systray-drag.bar",
        "effects.systray-drag.dock",
    ] {
        assert!(!theme.contains_key(absent), "{absent}");
    }
    assert!(
        themes
            .layer_targets()
            .values()
            .all(|list| list.iter().all(|target| !target.starts_with("type:"))),
        "{:?}",
        themes.layer_targets()
    );
    // The overrides, in the layer of each Dock.
    let (_, main) = layer_targeting(&themes, "main_dock");
    assert_eq!(main["effects.dock-app-response.enabled"], "0");
    let (_, side) = layer_targeting(&themes, "side_dock");
    assert_eq!(side["effects.dock-app-response.intensity"], "2");

    // The library forgets them, after a copy; the surfaces are drawn as before.
    assert!(effects.theme_driven_assignments().is_empty());
    assert!(
        root.join("effects/library.toml.effects-in-theme.bak")
            .exists()
    );
    assert!(
        root.join("themes/library.toml.effects-in-theme.bak")
            .exists()
    );
    assert_eq!(drawn(&effects, &themes), before);

    // Once: a second start moves nothing.
    let (effects, mut themes) = open(&root);
    assert!(migrate(&effects, &mut themes).is_empty());
    assert_eq!(drawn(&effects, &themes), before);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_effect_on_named_instances_is_off_in_the_theme_and_on_in_their_layers() {
    let root = root("named");
    let (effects, mut themes) = open(&root);
    let mut list = assignments();
    list.retain(|assignment| assignment.effect != "gloof-dock-organic-motion");
    list.push(assignment(
        "gloof-dock-organic-motion",
        AssignmentScope::Surfaces {
            ids: [id("side_dock")].into(),
        },
        &[],
    ));
    effects.replace_assignments(list).unwrap();
    let before = drawn(&effects, &themes);
    migrate(&effects, &mut themes);
    let theme = &themes.profile(themes.active_id()).unwrap().values;
    assert_eq!(theme["effects.dock-organic-motion.enabled"], "0");
    let (_, side) = layer_targeting(&themes, "side_dock");
    assert_eq!(side["effects.dock-organic-motion.enabled"], "1");
    assert_eq!(drawn(&effects, &themes), before);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_shipped_active_theme_takes_them_as_its_changes() {
    let root = root("shipped");
    let (effects, mut themes) = open(&root);
    assert!(themes.is_bundled(themes.active_id()));
    let active = themes.active_id().to_owned();
    effects.replace_assignments(assignments()).unwrap();
    migrate(&effects, &mut themes);
    assert_eq!(themes.active_id(), active, "no copy");
    assert_eq!(
        themes.profile(&active).unwrap().values["effects.liquid.amount"],
        "1.15"
    );
    let _ = fs::remove_dir_all(&root);
}
