//! The wording rule of the registry descriptions: `build_support/wording.rs`, run
//! here on small registries written as TOML text, the way `build.rs` runs it on the real one.

#[path = "../build_support/mod.rs"]
mod build_support;

use build_support::raw::RawFile;
use build_support::wording::{check_descriptions, refused};

/// What `build.rs` checks: `Err` carries every message it would panic with.
fn compile(text: &str) -> Result<(), String> {
    let file: RawFile = toml::from_str(text).expect("the test registry parses");
    let mut errors = Vec::new();
    check_descriptions(&file.nodes, &file.params, &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn param(document: &str, description: &str) -> String {
    format!(
        r#"
[[param]]
id = "x.y"
kind = "number"
default = "1"
level = "simple"
document = "{document}"
label = "Y"
description = "{description}"
"#
    )
}

#[test]
fn a_plain_description_passes() {
    let text = param(
        "theme",
        "Size of the text of the Dock's text Modules, on one line. Its transparency is part of the color; see #fff.",
    );
    assert_eq!(compile(&text), Ok(()));
}

#[test]
fn each_refused_form_is_named() {
    for (description, rule) in [
        ("Fill of the badge (ADR 330).", "a decision reference"),
        ("Fill of the badge, see ADR-330.", "a decision reference"),
        ("Keeps the old key (TASK-62.5).", "a task reference"),
        (
            "Fits the thickness of an item. (#343)",
            "an issue reference",
        ),
        ("Grain and highlight drawn in CSS.", "CSS"),
        ("Shown by the GPUI host.", "GPUI"),
        ("Without the DWM border.", "DWM"),
        ("The tint keeps its Alpha.", "alpha"),
        ("The chips used to take it from an opacity.", "used to"),
        ("Legacy alias of the focus indicator.", "legacy"),
    ] {
        let found = refused(description);
        assert!(
            found.iter().any(|(name, _)| name.contains(rule)),
            "{description:?} should be refused as {rule}: {found:?}"
        );
    }
}

#[test]
fn what_looks_alike_but_is_not_a_reference_passes() {
    for description in [
        "Alphabetical order, then an adrenaline of 3.",
        "Colors like #1a1a1a or #fff are accepted.",
        "Numbers up to #5 are fine, a lone digit is not an issue.",
        "Uses cssText nowhere and focus-used totals.",
        "The ADR of the song.",
    ] {
        assert!(
            refused(description).is_empty(),
            "{description:?}: {:?}",
            refused(description)
        );
    }
}

#[test]
fn a_theme_effect_or_config_description_is_checked_and_the_message_says_where() {
    for document in ["theme", "effect", "config"] {
        let error = compile(&param(document, "Fill of the badge (ADR 330).")).unwrap_err();
        assert!(error.contains("param x.y"), "{error}");
        assert!(error.contains("a decision reference"), "{error}");
        assert!(error.contains("ADR 330"), "{error}");
    }
}

#[test]
fn a_node_description_is_checked() {
    let error = compile(
        r#"
[[node]]
id = "x"
label = "X"
facet = "content"
description = "Shown in a GPUI Dock."
"#,
    )
    .unwrap_err();
    assert!(error.contains("node x"), "{error}");
}

#[test]
fn every_offence_of_a_description_is_reported() {
    let error = compile(&param("theme", "Its alpha (ADR 330) used to be CSS.")).unwrap_err();
    assert_eq!(error.lines().count(), 4, "{error}");
}
