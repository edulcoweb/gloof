//! The palette of Foundations on the real registry: what follows the accent, the steps
//! set by hand, `Match the accent`, the contrast alert and Foundations' `All settings`.

use loof_settings_model::engine::Values;
use loof_settings_model::registry::Registry;
use loof_settings_model::theme_editor::look::{
    DecisionKind, EveryChips, FROM_THE_ACCENT, LookInput, ReachIndex, Recipe, WhyAction,
    accent_gives, accent_writes, apply_why_action, contrast_alert, every_rows_of_foundations,
    every_tree, follows_accent, hand_steps, link_of, palette_sentence, status_match, status_writes,
    why_of,
};
use serde_json::Value;

fn registry() -> Registry {
    Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
}

fn daylight() -> Values {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../loof-core/tests/fixtures/bundled-themes/daylight.json"
    );
    let text = std::fs::read_to_string(path).expect("the Daylight fixture");
    let json = serde_json::from_str::<Value>(&text).expect("Daylight JSON")["values"].clone();
    serde_json::from_value(json).expect("Daylight values")
}

/// An accent chosen in Carve: the scale and the statuses it generates.
fn chosen(registry: &Registry, anchor: &str) -> Values {
    accent_writes(registry, &Values::new(), anchor, true).unwrap()
}

#[test]
fn daylight_follows_its_accent_and_breaks_no_link() {
    let registry = registry();
    let values = daylight();
    let input = LookInput::new(&registry, &values, &values);
    assert!(hand_steps(&input).is_empty(), "{:?}", hand_steps(&input));
    assert!(
        status_match(&input),
        "its statuses are its accent's, within a step"
    );
    assert_eq!(link_of(&input, "palette.primary.300"), None);
    // Its planes are translucent: no contrast is measured.
    assert_eq!(contrast_alert(&input), None);
}

#[test]
fn the_default_scale_is_the_default_accents() {
    let registry = registry();
    let none = Values::new();
    let input = LookInput::new(&registry, &none, &none);
    assert!(follows_accent(&input, "palette.primary.300"));
    assert_eq!(
        accent_gives(&input, "palette.primary.300").as_deref(),
        Some("#c887d3"),
        "the registry's own step"
    );
    assert!(hand_steps(&input).is_empty());
    assert_eq!(contrast_alert(&input), None);
}

#[test]
fn a_step_set_by_hand_is_an_exception_of_palette_and_follows_again() {
    let registry = registry();
    let saved = chosen(&registry, "#e78b84");
    let mut values = saved.clone();
    values.insert("palette.primary.300".to_owned(), "#ffc46b".to_owned());
    let input = LookInput::new(&registry, &values, &saved);
    assert_eq!(hand_steps(&input), ["palette.primary.300"]);

    let reach = ReachIndex::build(&registry);
    let recipe = Recipe::build(&input, &reach);
    let palette = recipe.decision(DecisionKind::Accent);
    assert_eq!(palette.label, "Palette");
    assert_eq!(palette.hand_steps, ["palette.primary.300"]);
    assert!(palette.has_exceptions(), "the disc");

    let link = link_of(&input, "palette.primary.300").expect("the hint");
    assert_eq!(link.source, "the accent");
    assert_eq!(
        link.tooltip(),
        "Doesn't follow the accent, which gives #f4b3ad · Why this value"
    );
    let why = why_of(&input, "palette.primary.300").expect("a why");
    assert!(
        why.answer
            .ends_with("set Motion to #ffc46b, so it doesn't follow the accent."),
        "{}",
        why.answer
    );
    let follow = WhyAction::FollowAccentAgain {
        value: "#f4b3ad".to_owned(),
    };
    assert_eq!(why.actions, std::slice::from_ref(&follow));
    assert_eq!(follow.label(), "Use the value of the accent");
    let next = apply_why_action(&input, "palette.primary.300", &follow).unwrap();
    let input = LookInput::new(&registry, &next, &saved);
    assert!(hand_steps(&input).is_empty());
    let why = why_of(&input, "palette.primary.300").expect("a why");
    assert_eq!(why.answer, "The accent gives this motion.");
    assert!(why.actions.is_empty());
}

#[test]
fn a_new_accent_regenerates_the_whole_scale() {
    let registry = registry();
    let mut values = chosen(&registry, "#e78b84");
    values.insert("palette.primary.300".to_owned(), "#ffc46b".to_owned());
    let next = accent_writes(&registry, &values, "#6fb3a3", true).unwrap();
    let input = LookInput::new(&registry, &next, &values);
    assert!(hand_steps(&input).is_empty(), "300 regenerated too");
    assert!(status_match(&input));
    let before = LookInput::new(&registry, &values, &values);
    assert_eq!(
        palette_sentence(&before, &input, "palette.primary.500").as_deref(),
        Some("300 regenerated too")
    );
    // Without a step set by hand, the usual sentence.
    let plain = chosen(&registry, "#e78b84");
    let before = LookInput::new(&registry, &plain, &plain);
    assert_eq!(
        palette_sentence(&before, &input, "palette.primary.500"),
        None
    );
}

#[test]
fn match_the_accent_reads_the_values() {
    let registry = registry();
    let saved = chosen(&registry, "#e78b84");
    let input = LookInput::new(&registry, &saved, &saved);
    assert!(status_match(&input));

    // One status set by hand turns it off, and Why offers to match again.
    let mut values = saved.clone();
    values.insert("palette.feedback.warn".to_owned(), "#ffaa00".to_owned());
    let input = LookInput::new(&registry, &values, &saved);
    assert!(!status_match(&input));
    assert_eq!(
        palette_sentence(
            &LookInput::new(&registry, &saved, &saved),
            &input,
            "palette.feedback.warn"
        )
        .as_deref(),
        Some("Status colors no longer match the accent")
    );
    assert_eq!(link_of(&input, "palette.feedback.warn"), None, "no hint");
    let why = why_of(&input, "palette.feedback.warn").expect("a why");
    assert_eq!(why.actions, [WhyAction::MatchAccent]);
    let matched =
        apply_why_action(&input, "palette.feedback.warn", &WhyAction::MatchAccent).unwrap();
    assert!(status_match(&LookInput::new(&registry, &matched, &saved)));

    // Off: the four keys leave, back to the default, which is not the accent's.
    let off = status_writes(&LookInput::new(&registry, &saved, &saved), false).unwrap();
    assert!(off.keys().all(|id| !id.starts_with("palette.feedback.")));
    assert!(!status_match(&LookInput::new(&registry, &off, &saved)));
    let on = status_writes(&LookInput::new(&registry, &off, &saved), true).unwrap();
    assert!(status_match(&LookInput::new(&registry, &on, &saved)));
}

#[test]
fn a_plane_has_no_link_and_offers_its_default() {
    let registry = registry();
    let saved = Values::new();
    let mut values = saved.clone();
    values.insert("palette.plane.surface".to_owned(), "#323642".to_owned());
    let input = LookInput::new(&registry, &values, &saved);
    assert_eq!(link_of(&input, "palette.plane.surface"), None);
    let why = why_of(&input, "palette.plane.surface").expect("a why");
    assert_eq!(why.action(), Some(&WhyAction::UseDefault));
    assert_eq!(
        contrast_alert(&input).as_deref(),
        Some("Muted text reads at 3.7:1 on Surface, under 4.5:1")
    );
}

#[test]
fn all_settings_of_foundations_lists_its_keys_and_names_the_accent() {
    let registry = registry();
    let saved = chosen(&registry, "#e78b84");
    let mut values = saved.clone();
    values.insert("palette.primary.300".to_owned(), "#ffc46b".to_owned());
    let input = LookInput::new(&registry, &values, &saved);
    let tree = every_tree(&input);
    let view = every_rows_of_foundations(&input, &tree, "", EveryChips::default());
    assert_eq!(view.title, "Theme · every key, with its source");
    let from = |id: &str| {
        view.rows()
            .find(|row| row.row.id == id)
            .map(|row| row.from.clone())
            .unwrap_or_else(|| panic!("{id} is listed"))
    };
    assert_eq!(from("palette.primary.200"), FROM_THE_ACCENT);
    assert_eq!(from("palette.feedback.warn"), FROM_THE_ACCENT);
    // A key with no effect says so, whatever it follows.
    assert_eq!(from("palette.feedback.attention"), "Unused");
    assert_ne!(
        from("palette.feedback.ok"),
        "Unused",
        "the Bluetooth and clock modules read it"
    );
    assert_ne!(from("palette.primary.300"), FROM_THE_ACCENT, "set by hand");
    assert_ne!(
        from("palette.primary.500"),
        FROM_THE_ACCENT,
        "the accent keeps its author"
    );
    // The shape and the shared background that Material sets are Foundations' too; no object is.
    assert!(view.rows().any(|row| row.row.id == "shape.radius"));
    assert!(
        view.rows()
            .any(|row| row.row.id == "shell.background.material")
    );
    // The recipe's order: the palette first, the icons last.
    let groups: Vec<&str> = view
        .items
        .iter()
        .filter_map(|item| match item {
            loof_settings_model::theme_editor::look::EveryItem::Group(path) => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        groups
            .first()
            .is_some_and(|path| path.starts_with("Palette")),
        "{groups:?}"
    );
    assert_eq!(groups.last(), Some(&"Icons"), "{groups:?}");
    assert!(view.rows().all(|row| {
        let root = row.row.id.split('.').next().unwrap_or_default();
        !matches!(root, "bar" | "dock" | "surfaces" | "modules" | "launcher")
    }));
}
