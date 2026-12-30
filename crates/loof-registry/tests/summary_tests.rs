//! The build rules of the funnel's short lists, states and search terms (Carve):
//! `build_support/summary.rs`, run here on small registries written as TOML text, the way
//! `build.rs` runs it on the real one.

#[path = "../build_support/mod.rs"]
mod build_support;

use build_support::raw::RawFile;
use build_support::summary::{SUMMARY_MAX, check_search_terms, check_summaries};

/// What `build.rs` checks, in its order: `Err` carries every message it would panic with.
fn compile(text: &str) -> Result<(), String> {
    let file: RawFile = toml::from_str(text).expect("the test registry parses");
    let mut errors = Vec::new();
    check_summaries(&file.nodes, &file.params, &mut errors);
    check_search_terms(&file.nodes, &file.params, &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// A node `box` with a simple Theme param, an advanced one, a config one, and a palette color.
const BASE: &str = r##"
[[node]]
id = "box"
label = "Box"
facet = "frame"
SUMMARY
[[param]]
id = "box.radius"
kind = "length"
default = "4px"
level = "simple"
document = "theme"
label = "Radius"
[[param]]
id = "box.shadow"
kind = "length"
default = "4px"
level = "advanced"
document = "theme"
label = "Shadow"
[[param]]
id = "box.name"
kind = "string"
default = "x"
level = "simple"
document = "config"
key = "name"
label = "Name"
[[param]]
id = "other.radius"
kind = "length"
default = "4px"
level = "simple"
document = "theme"
label = "Other radius"
[[param]]
id = "palette.primary.200"
kind = "color"
default = "#fff"
level = "simple"
document = "theme"
label = "Attention"
"##;

fn with_summary(lines: &str) -> Result<(), String> {
    compile(&BASE.replace("SUMMARY", lines))
}

#[test]
fn the_cap_matches_the_runtime_constant() {
    assert_eq!(SUMMARY_MAX, 8);
}

#[test]
fn a_valid_summary_state_and_terms_pass() {
    with_summary(
        r#"summary = ["box.radius", "palette.primary.200"]
states = [{ id = "attention", label = "Attention", phrase = "In Attention, it glows", summary = ["palette.primary.200"] }]
search_terms = ["corners", "rounded"]"#,
    )
    .expect("accepted");
}

#[test]
fn an_unknown_id_is_refused() {
    let error = with_summary(r#"summary = ["box.nope"]"#).unwrap_err();
    assert!(error.contains("unknown param box.nope"), "{error}");
    assert!(error.contains("summary of node box"), "{error}");
}

#[test]
fn an_advanced_or_config_param_is_refused() {
    let error = with_summary(r#"summary = ["box.shadow", "box.name"]"#).unwrap_err();
    assert!(error.contains("box.shadow is advanced"), "{error}");
    assert!(error.contains("box.name is a config param"), "{error}");
}

#[test]
fn a_param_outside_the_subtree_is_refused() {
    let error = with_summary(r#"summary = ["other.radius"]"#).unwrap_err();
    assert!(
        error.contains("neither under box nor in palette.*"),
        "{error}"
    );
}

#[test]
fn more_than_eight_ids_is_refused() {
    let ids = ["\"box.radius\""; 9].join(", ");
    let error = with_summary(&format!("summary = [{ids}]")).unwrap_err();
    assert!(error.contains("9 ids, at most 8"), "{error}");
    assert!(error.contains("listed twice"), "{error}");
}

#[test]
fn a_state_is_checked_like_a_summary() {
    let error = with_summary(
        r#"states = [{ id = "Rest", label = "Rest", phrase = "p", summary = ["other.radius"] }, { id = "rest", label = "Rest", phrase = "p", summary = [] }]"#,
    )
    .unwrap_err();
    assert!(error.contains("lowercase letters"), "{error}");
    assert!(error.contains("Rest is the part itself"), "{error}");
    assert!(error.contains("no summary"), "{error}");
    assert!(
        error.contains("neither under box nor in palette.*"),
        "{error}"
    );
}

#[test]
fn search_terms_are_trimmed_lowercase_and_unique() {
    let error =
        with_summary(r#"search_terms = [" corners", "Rounded", "box", "box"]"#).unwrap_err();
    assert!(error.contains("not trimmed"), "{error}");
    assert!(error.contains("not lowercase"), "{error}");
    assert!(error.contains("repeats the label"), "{error}");
    assert!(error.contains("listed twice"), "{error}");
}

/// An object's `items` node and the variation of what all the modules share that the object keeps.
const OBJECT: &str = r##"
[[node]]
id = "dock.items"
label = "Items"
facet = "content"
SUMMARY
[[param]]
id = "dock.items.radius"
kind = "length"
default = "4px"
level = "simple"
document = "theme"
label = "Radius"
[[param]]
id = "dock.modules.common.hover.color"
kind = "color"
default = "#fff"
level = "simple"
document = "theme"
label = "Hover color"
[[param]]
id = "bar.modules.common.hover.color"
kind = "color"
default = "#fff"
level = "simple"
document = "theme"
label = "Hover color"
"##;

#[test]
fn an_object_lists_the_hover_of_the_modules_on_its_own_kind() {
    compile(&OBJECT.replace(
        "SUMMARY",
        r#"summary = ["dock.items.radius", "dock.modules.common.hover.color"]"#,
    ))
    .expect("the Dock lists its own variation of the shared hover");
    let error =
        compile(&OBJECT.replace("SUMMARY", r#"summary = ["bar.modules.common.hover.color"]"#))
            .unwrap_err();
    assert!(
        error.contains("bar.modules.common.hover.color is neither under dock.items"),
        "{error}"
    );
}
