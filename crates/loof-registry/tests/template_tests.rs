//! The variation template: generation, per-object default, markers and every
//! refusal of `build.rs`. `build.rs` cannot be unit-tested as a script, so its logic lives in
//! `build_support/`, included here with `#[path]`: these tests run the same code on small
//! registries written as TOML text.

#[path = "../build_support/mod.rs"]
mod build_support;

use std::collections::HashSet;

use build_support::graph::{alias_edges, check_read_rule, find_cycle};
use build_support::raw::{RawFile, RawNode, RawParam};
use build_support::template;

/// The part of `build.rs` that concerns the template, in its order: expansion, then the checks of
/// the alias graph on the expanded registry. `Err` carries every message `build.rs` would panic
/// with.
fn compile(text: &str) -> Result<(Vec<RawNode>, Vec<RawParam>), Vec<String>> {
    let file: RawFile = toml::from_str(text).expect("the test registry parses");
    let (mut nodes, mut params) = (file.nodes, file.params);
    let mut errors = Vec::new();
    template::expand(&mut nodes, &mut params, &mut errors);

    let param_ids: HashSet<&str> = params.iter().map(|p| p.id.as_str()).collect();
    let edges = alias_edges(&params, &param_ids, &mut errors);
    if let Some(cycle) = find_cycle(&edges) {
        errors.push(format!("alias cycle: {}", cycle.join(" -> ")));
    }
    check_read_rule(&params, &edges, &mut errors);
    if errors.is_empty() {
        Ok((nodes, params))
    } else {
        Err(errors)
    }
}

fn param<'a>(params: &'a [RawParam], id: &str) -> &'a RawParam {
    params
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("param {id} not found"))
}

fn node<'a>(nodes: &'a [RawNode], id: &str) -> &'a RawNode {
    nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("node {id} not found"))
}

fn refused(text: &str) -> String {
    compile(text)
        .err()
        .expect("the registry is refused")
        .join("\n")
}

/// The nodes the Bar and the Dock already declare by hand, and the root's own.
const SKELETON: &str = r#"
[[node]]
id = "modules"
label = "Modules"
facet = "modules"
[[node]]
id = "modules.tray"
label = "Tray"
facet = "modules"
[[node]]
id = "bar"
label = "Bar"
facet = "activation"
[[node]]
id = "bar.modules"
label = "Modules"
facet = "modules"
[[node]]
id = "dock"
label = "Dock"
facet = "activation"
[[node]]
id = "dock.modules"
label = "Modules"
facet = "modules"
"#;

/// A tray tile size, the root of a Bar and a Dock variation; `extra` adds fields to its table.
fn tray_size(extra: &str) -> String {
    format!(
        r#"{SKELETON}
[[param]]
id = "modules.tray.size"
kind = "length"
default = "20px"
min = 14
max = 32
step = 1
unit = "px"
level = "advanced"
document = "theme"
label = "Tray tile size"
description = "Clickable tile size of a tray icon."
consumers = []
objects = ["bar", "dock"]
{extra}
"#
    )
}

#[test]
fn a_root_with_objects_generates_one_aliased_variation_per_object() {
    let (_, params) = compile(&tray_size("")).expect("valid");

    let root = param(&params, "modules.tray.size");
    assert_eq!(root.generated_from, None, "the root is not generated");
    assert_eq!(
        root.objects.as_deref(),
        Some(&["bar".to_string(), "dock".to_string()][..])
    );

    for object in ["bar", "dock"] {
        let id = format!("{object}.modules.tray.size");
        let variation = param(&params, &id);
        assert_eq!(variation.default, "{modules.tray.size}", "{id}: pure alias");
        assert_eq!(variation.kind, root.kind);
        assert_eq!(variation.min, root.min);
        assert_eq!(variation.max, root.max);
        assert_eq!(variation.step, root.step);
        assert_eq!(variation.unit, root.unit);
        assert_eq!(variation.level, root.level);
        assert_eq!(variation.document, root.document);
        assert_eq!(variation.label, root.label);
        assert_eq!(variation.description, root.description);
        assert_eq!(variation.consumers, [object], "{id}: read by its object");
        assert_eq!(
            variation.objects, None,
            "{id}: a variation has no variation"
        );
    }
    assert_eq!(params.len(), 3, "the root and its two variations");
}

/// A parameter can parent another one (`modules.tray.icon` and `modules.tray.icon.pack`, as the Volume
/// icon and its pack do): when both are varied, the variation of the parent is the parent, no node is
/// generated in its place. The variation keeps the root's `keywords` (the icon picker's).
#[test]
fn a_varied_parameter_parents_the_variation_of_its_child() {
    let root = |id: &str, extra: &str| {
        format!(
            r#"
[[param]]
id = "{id}"
kind = "text"
default = ""
level = "simple"
document = "theme"
label = "Icon"
description = "An icon."
consumers = []
objects = ["bar", "dock"]
{extra}
"#
        )
    };
    let text = format!(
        "{SKELETON}{}{}",
        root("modules.tray.icon", "keywords = [\"grid\"]"),
        root("modules.tray.icon.pack", "")
    );
    let (nodes, params) = compile(&text).expect("valid");
    for object in ["bar", "dock"] {
        let parent = format!("{object}.modules.tray.icon");
        let child = format!("{parent}.pack");
        assert_eq!(param(&params, &parent).keywords, ["grid"]);
        assert_eq!(
            param(&params, &child).generated_from.as_deref(),
            Some("modules.tray.icon.pack")
        );
        assert!(
            nodes.iter().all(|n| n.id != parent),
            "{parent} is a parameter, not a node"
        );
    }
}

#[test]
fn a_variation_carries_the_markers_of_its_root_and_object() {
    let (_, params) = compile(&tray_size("")).expect("valid");
    for object in ["bar", "dock"] {
        let variation = param(&params, &format!("{object}.modules.tray.size"));
        assert_eq!(
            variation.generated_from.as_deref(),
            Some("modules.tray.size")
        );
        assert_eq!(variation.object.as_deref(), Some(object));
    }
}

#[test]
fn a_default_per_object_replaces_the_alias_of_that_object_only() {
    let (_, params) = compile(&tray_size(r#"object_defaults = { dock = "32px" }"#)).expect("valid");
    assert_eq!(
        param(&params, "dock.modules.tray.size").default,
        "32px",
        "the Dock keeps its own default"
    );
    assert_eq!(
        param(&params, "bar.modules.tray.size").default,
        "{modules.tray.size}",
        "the Bar still follows the root"
    );
    // The divergence stays listed on the root.
    let root = param(&params, "modules.tray.size");
    let listed = root.object_defaults.as_ref().expect("listed");
    assert_eq!(listed.get("dock").map(String::as_str), Some("32px"));
}

#[test]
fn a_default_per_object_may_be_an_alias() {
    let text = format!(
        r#"{}
[[param]]
id = "modules.tray.gap"
kind = "length"
default = "6px"
level = "simple"
document = "theme"
label = "Gap"
consumers = ["bar"]
"#,
        tray_size(r#"object_defaults = { dock = "{modules.tray.gap}" }"#)
    );
    let (_, params) = compile(&text).expect("valid");
    assert_eq!(
        param(&params, "dock.modules.tray.size").default,
        "{modules.tray.gap}"
    );
}

#[test]
fn consumers_and_aliases_can_be_given_per_object() {
    let (_, params) = compile(&tray_size(
        r#"
object_consumers = { dock = ["dock", "systray"] }
object_aliases = { bar = ["--tray-size"] }
"#,
    ))
    .expect("valid");
    let dock = param(&params, "dock.modules.tray.size");
    assert_eq!(dock.consumers, ["dock", "systray"]);
    assert!(dock.aliases.is_empty());
    let bar = param(&params, "bar.modules.tray.size");
    assert_eq!(bar.consumers, ["bar"]);
    assert_eq!(bar.aliases, ["--tray-size"]);
}

#[test]
fn the_nodes_between_the_object_and_the_param_are_generated_and_linked_to_the_root() {
    let text = format!(
        r#"{SKELETON}
[[node]]
id = "modules.tray.shadow"
label = "Shadow"
facet = "shadow"
toggle = "modules.tray.shadow.enabled"

[[param]]
id = "modules.tray.shadow.enabled"
kind = "bool"
default = "0"
level = "simple"
document = "theme"
label = "Enabled"
consumers = []
objects = ["bar", "dock"]

[[param]]
id = "modules.tray.shadow.blur"
kind = "length"
default = "4px"
level = "simple"
document = "theme"
label = "Blur"
consumers = []
objects = ["bar", "dock"]
when = "modules.tray.shadow.enabled"
"#
    );
    let (nodes, params) = compile(&text).expect("valid");

    let shadow = node(&nodes, "bar.modules.tray.shadow");
    assert_eq!(shadow.link.as_deref(), Some("modules.tray.shadow"));
    assert_eq!(shadow.label, "Shadow");
    assert_eq!(shadow.facet, "shadow");
    assert_eq!(
        shadow.toggle.as_deref(),
        Some("bar.modules.tray.shadow.enabled"),
        "the toggle is the object's own"
    );
    assert_eq!(
        shadow.generated_from.as_deref(),
        Some("modules.tray.shadow")
    );
    assert_eq!(shadow.object.as_deref(), Some("bar"));
    assert_eq!(
        node(&nodes, "dock.modules.tray.shadow").toggle.as_deref(),
        Some("dock.modules.tray.shadow.enabled")
    );
    // `bar.modules.tray` has no hand-written node and its root does exist: generated, once.
    assert_eq!(
        nodes.iter().filter(|n| n.id == "bar.modules.tray").count(),
        1
    );
    assert_eq!(
        node(&nodes, "bar.modules.tray").link.as_deref(),
        Some("modules.tray")
    );
    // The hand-written `bar.modules` is neither duplicated nor altered.
    let modules: Vec<_> = nodes.iter().filter(|n| n.id == "bar.modules").collect();
    assert_eq!(modules.len(), 1);
    assert_eq!(modules[0].link, None);
    assert_eq!(modules[0].generated_from, None);

    assert_eq!(
        param(&params, "bar.modules.tray.shadow.blur")
            .when
            .as_deref(),
        Some("bar.modules.tray.shadow.enabled"),
        "a `when` follows the object's own variation of the param it reads"
    );
}

#[test]
fn a_when_keeps_its_operator_and_its_values() {
    let text = format!(
        r#"{SKELETON}
[[param]]
id = "modules.tray.mode"
kind = "enum"
default = "a"
values = ["a", "b", "c"]
level = "simple"
document = "theme"
label = "Mode"
consumers = []
objects = ["bar", "dock"]

[[param]]
id = "modules.tray.depth"
kind = "number"
default = "1"
level = "simple"
document = "theme"
label = "Depth"
consumers = []
objects = ["bar", "dock"]
when = "modules.tray.mode in [b, c]"
"#
    );
    let (_, params) = compile(&text).expect("valid");
    assert_eq!(
        param(&params, "dock.modules.tray.depth").when.as_deref(),
        Some("dock.modules.tray.mode in [b, c]")
    );
}

#[test]
fn a_root_with_a_single_object_generates_nothing() {
    let text = format!(
        r#"{SKELETON}
[[param]]
id = "modules.cpu.gap"
kind = "length"
default = "4px"
level = "simple"
document = "theme"
label = "Gap"
consumers = ["bar"]
objects = ["bar"]
"#
    );
    let (nodes, params) = compile(&text).expect("valid");
    assert_eq!(params.len(), 1, "no variation");
    assert!(nodes.iter().all(|n| n.generated_from.is_none()));
    assert_eq!(
        param(&params, "modules.cpu.gap").objects.as_deref(),
        Some(&["bar".to_string()][..]),
        "the root still records its object"
    );
}

/// `shell.background.color` is aliased by the Bar, the Dock and the common surfaces: the template
/// replaces the `shell` segment by each object's prefix.
fn shell_background(extra_params: &str) -> String {
    format!(
        r##"
[[node]]
id = "shell"
label = "Shell"
facet = "activation"
[[node]]
id = "shell.background"
label = "Background"
facet = "background"
[[node]]
id = "bar"
label = "Bar"
facet = "activation"
[[node]]
id = "dock"
label = "Dock"
facet = "activation"
[[node]]
id = "surfaces"
label = "Surfaces"
facet = "content"
[[node]]
id = "surfaces.common"
label = "Common"
facet = "activation"
[[node]]
id = "surfaces.flyout"
label = "Flyout"
facet = "activation"

[[param]]
id = "shell.background.color"
kind = "color"
default = "#101820"
level = "simple"
document = "theme"
label = "Tint color"
consumers = []
objects = ["bar", "dock", "surfaces"]
object_base = "shell"

[[param]]
id = "surfaces.flyout.background.color"
kind = "color"
default = "{{surfaces.common.background.color}}"
level = "simple"
document = "theme"
label = "Tint color"
consumers = ["popup"]
{extra_params}
"##
    )
}

#[test]
fn an_object_base_replaces_the_leading_segment_instead_of_being_prefixed() {
    let (nodes, params) = compile(&shell_background("")).expect("valid");
    for (object, id) in [
        ("bar", "bar.background.color"),
        ("dock", "dock.background.color"),
        ("surfaces", "surfaces.common.background.color"),
    ] {
        let variation = param(&params, id);
        assert_eq!(variation.default, "{shell.background.color}");
        assert_eq!(variation.object.as_deref(), Some(object));
        assert_eq!(
            variation.generated_from.as_deref(),
            Some("shell.background.color")
        );
    }
    assert_eq!(
        node(&nodes, "surfaces.common.background").link.as_deref(),
        Some("shell.background"),
        "the node between the object and the param links to the root's node"
    );
    // The bar and the dock read it directly; the common surface recipe through the Flyout.
    assert_eq!(param(&params, "bar.background.color").consumers, ["bar"]);
    assert!(
        param(&params, "surfaces.common.background.color")
            .consumers
            .is_empty()
    );
}

#[test]
fn a_surfaces_variation_that_no_surface_inherits_is_refused() {
    // Same registry, without the Flyout that reads the common recipe.
    let text = shell_background("").replace(
        "default = \"{surfaces.common.background.color}\"",
        "default = \"#000000\"",
    );
    let errors = refused(&text);
    assert!(
        errors.contains("surfaces.common.background.color")
            && errors.contains("neither read")
            && errors.contains("generated from shell.background.color for surfaces"),
        "{errors}"
    );
}

// ── refusals ──────────────────────────────────────────────────────────────────────────────

#[test]
fn an_unknown_object_is_refused() {
    let errors = refused(&tray_size("").replace(r#"["bar", "dock"]"#, r#"["bar", "sidebar"]"#));
    assert!(
        errors.contains("unknown object \"sidebar\"")
            && errors.contains("modules.tray.size")
            && errors.contains("known objects: bar, dock, surfaces"),
        "{errors}"
    );
}

#[test]
fn an_object_listed_twice_or_none_at_all_is_refused() {
    let twice = refused(&tray_size("").replace(r#"["bar", "dock"]"#, r#"["bar", "bar"]"#));
    assert!(twice.contains("object bar listed twice"), "{twice}");
    let none = refused(&tray_size("").replace(r#"["bar", "dock"]"#, "[]"));
    assert!(none.contains("objects is empty"), "{none}");
}

#[test]
fn a_generated_id_that_collides_with_a_declared_param_is_refused() {
    let text = format!(
        r#"{}
[[param]]
id = "dock.modules.tray.size"
kind = "length"
default = "32px"
level = "simple"
document = "theme"
label = "Tray tile size"
consumers = ["dock"]
"#,
        tray_size("")
    );
    let errors = refused(&text);
    assert!(
        errors.contains("generated id dock.modules.tray.size")
            && errors.contains("collides with the declared parameter"),
        "{errors}"
    );
}

#[test]
fn a_generated_id_that_collides_with_a_declared_node_is_refused() {
    let text = format!(
        r#"{}
[[node]]
id = "bar.modules.tray.size"
label = "Size"
facet = "modules"
"#,
        tray_size("")
    );
    let errors = refused(&text);
    assert!(
        errors.contains("generated id bar.modules.tray.size")
            && errors.contains("collides with the declared node"),
        "{errors}"
    );
}

#[test]
fn two_roots_generating_the_same_id_are_refused() {
    // `shell.x` with `object_base` and a plain `x`-less root cannot both give `bar.x`.
    let text = format!(
        r#"{SKELETON}
[[node]]
id = "shell"
label = "Shell"
facet = "activation"

[[param]]
id = "shell.modules.tray.size"
kind = "length"
default = "20px"
level = "simple"
document = "theme"
label = "Size"
consumers = []
objects = ["bar", "dock"]
object_base = "shell"

[[param]]
id = "modules.tray.size"
kind = "length"
default = "20px"
level = "simple"
document = "theme"
label = "Size"
consumers = []
objects = ["bar", "dock"]
"#
    );
    let errors = refused(&text);
    assert!(errors.contains("is produced twice"), "{errors}");
}

#[test]
fn a_variation_without_a_root_node_is_refused() {
    // `modules.cpu` is not declared: nothing to generate `bar.modules.cpu` from.
    let text = format!(
        r#"{SKELETON}
[[param]]
id = "modules.cpu.gap"
kind = "length"
default = "4px"
level = "simple"
document = "theme"
label = "Gap"
consumers = []
objects = ["bar", "dock"]
"#
    );
    let errors = refused(&text);
    assert!(
        errors.contains("variation bar.modules.cpu.gap of modules.cpu.gap has no root")
            && errors.contains("modules.cpu")
            && errors.contains("not declared"),
        "{errors}"
    );
}

#[test]
fn template_fields_without_objects_are_refused() {
    for field in [
        r#"object_defaults = { dock = "32px" }"#,
        r#"object_aliases = { dock = ["--x"] }"#,
        r#"object_consumers = { dock = ["dock"] }"#,
        r#"object_base = "modules""#,
    ] {
        let text = tray_size("").replace(r#"objects = ["bar", "dock"]"#, field);
        let errors = refused(&text);
        let name = field.split(' ').next().unwrap();
        assert!(
            errors.contains(&format!("{name} declared without objects")),
            "{name}: {errors}"
        );
    }
}

#[test]
fn a_per_object_field_naming_a_foreign_object_is_refused() {
    let errors = refused(&tray_size(r#"object_defaults = { surfaces = "1px" }"#));
    assert!(
        errors.contains("object_defaults names \"surfaces\", which is not in objects"),
        "{errors}"
    );
}

#[test]
fn a_root_outside_the_theme_document_is_refused() {
    let text = tray_size("")
        .replace(r#"document = "theme""#, r#"document = "config""#)
        .replace(r#"consumers = []"#, "consumers = []\nkey = \"size\"");
    let errors = refused(&text);
    assert!(errors.contains("document other than theme"), "{errors}");
}

#[test]
fn an_object_base_that_is_not_a_prefix_of_the_id_is_refused() {
    let errors = refused(&tray_size(r#"object_base = "shell""#));
    assert!(errors.contains("is not a leading id prefix"), "{errors}");
}

#[test]
fn a_root_already_under_an_object_needs_an_object_base() {
    let text = tray_size("").replace(
        r#"id = "modules.tray.size""#,
        r#"id = "bar.modules.tray.size""#,
    );
    let errors = refused(&text);
    assert!(
        errors.contains("already lives under the object bar"),
        "{errors}"
    );
}

#[test]
fn an_alias_cycle_through_a_generated_id_is_refused() {
    // The Dock's default aliases the Bar's variation, which aliases the Dock's: a cycle that
    // only exists once the variations are generated.
    let text = tray_size(
        r#"object_defaults = { bar = "{dock.modules.tray.size}", dock = "{bar.modules.tray.size}" }"#,
    );
    let errors = refused(&text);
    assert!(
        errors.contains("alias cycle")
            && errors.contains("bar.modules.tray.size")
            && errors.contains("dock.modules.tray.size"),
        "{errors}"
    );
}

#[test]
fn a_root_defaulting_to_its_own_variation_is_a_cycle() {
    let errors = refused(&tray_size("").replace(
        r#"default = "20px""#,
        r#"default = "{bar.modules.tray.size}""#,
    ));
    assert!(errors.contains("alias cycle"), "{errors}");
}

#[test]
fn a_root_whose_variations_nobody_reads_is_refused() {
    let errors = refused(&tray_size(r#"object_consumers = { bar = [], dock = [] }"#));
    assert!(
        errors.contains("neither read")
            && errors.contains("bar.modules.tray.size")
            && errors.contains("dock.modules.tray.size")
            && errors.contains("modules.tray.size"),
        "{errors}"
    );
}

#[test]
fn a_variation_nobody_reads_is_refused_even_when_a_sibling_object_is_read() {
    // The root is reachable through the Bar; the Dock's variation is not read by anyone.
    let errors = refused(&tray_size(r#"object_consumers = { dock = [] }"#));
    assert!(errors.contains("dock.modules.tray.size"), "{errors}");
    assert!(
        !errors.contains(
            "param neither read (directly or through a read heir) nor derived/unused: bar."
        ),
        "{errors}"
    );
}

#[test]
fn an_unused_root_hands_its_exemption_to_its_variations() {
    let (_, params) = compile(&tray_size(
        r#"
object_consumers = { bar = [], dock = [] }
unused = "waits for the Tray rewrite"
"#,
    ))
    .expect("an unused root is not refused");
    assert_eq!(
        param(&params, "dock.modules.tray.size").unused.as_deref(),
        Some("waits for the Tray rewrite")
    );
}

// ── the type axis (the `chip` part) ──────────────────────────────────────────────

/// The base node, two module types and the chip nodes the generated nodes link to.
const TYPES_SKELETON: &str = r#"
[[node]]
id = "modules"
label = "Modules"
facet = "modules"
[[node]]
id = "modules.common"
label = "All modules"
facet = "modules"
[[node]]
id = "modules.cpu"
label = "CPU"
facet = "modules"
[[node]]
id = "modules.ram"
label = "RAM"
facet = "modules"
[[node]]
id = "modules.common.chip"
label = "Chip"
facet = "content"
toggle = "modules.common.chip.enabled"
[[node]]
id = "modules.common.chip.background"
label = "Background"
facet = "background"
"#;

/// A chip toggle and a chip fill color on the base. `enabled` and `color` are the extra fields of
/// their tables (`types = [...]`, `unused = ...`).
fn chip(enabled: &str, color: &str) -> String {
    format!(
        r##"{TYPES_SKELETON}
[[param]]
id = "modules.common.chip.enabled"
kind = "bool"
default = "0"
level = "simple"
document = "theme"
label = "Enable chip"
consumers = ["bar"]
{enabled}

[[param]]
id = "modules.common.chip.background.color"
kind = "color"
default = "#202020"
level = "simple"
document = "theme"
label = "Fill color"
description = "Chip fill."
aliases = ["--bar-module-background-color", "bar.chips.background.color"]
consumers = ["bar"]
references = ["palette.plane.bg"]
when = "modules.common.chip.enabled"
{color}
"##
    )
}

/// The fill color with the given `types = [...]`, the toggle without.
fn chip_types(types: &str) -> String {
    chip("", &format!("types = {types}"))
}

#[test]
fn a_base_with_types_generates_one_aliased_variation_per_type() {
    let text = chip(r#"types = ["cpu", "ram"]"#, r#"types = ["cpu", "ram"]"#);
    let (_, params) = compile(&text).expect("valid");

    let base = param(&params, "modules.common.chip.background.color");
    assert_eq!(base.generated_from, None, "the base is not generated");
    assert_eq!(base.module_type, None);
    assert_eq!(
        base.types.as_deref(),
        Some(&["cpu".to_string(), "ram".to_string()][..])
    );
    for module_type in ["cpu", "ram"] {
        let id = format!("modules.{module_type}.chip.background.color");
        let variation = param(&params, &id);
        assert_eq!(
            variation.default, "{modules.common.chip.background.color}",
            "{id}: a pure alias of the base"
        );
        assert_eq!(variation.kind, base.kind);
        assert_eq!(variation.level, base.level);
        assert_eq!(variation.document, base.document);
        assert_eq!(variation.label, base.label);
        assert_eq!(variation.description, base.description);
        assert_eq!(
            variation.consumers, base.consumers,
            "{id}: read like the base"
        );
        assert_eq!(variation.references, base.references);
        assert!(
            variation.aliases.is_empty(),
            "{id}: the former names stay on the base"
        );
        assert_eq!(
            variation.generated_from.as_deref(),
            Some("modules.common.chip.background.color")
        );
        assert_eq!(variation.module_type.as_deref(), Some(module_type));
        assert_eq!(variation.object, None, "{id}: a type is not an object");
        assert_eq!(variation.types, None);
        assert_eq!(variation.objects, None);
        assert_eq!(
            variation.when.as_deref(),
            Some(format!("modules.{module_type}.chip.enabled").as_str()),
            "{id}: a `when` follows the type's own variation of the param it reads"
        );
    }
    // The two base params, and a variation of each for the two types.
    assert_eq!(params.len(), 2 + 2 * 2);
}

#[test]
fn the_nodes_between_the_type_and_the_param_are_generated_and_linked_to_the_base() {
    let text = chip(r#"types = ["cpu", "ram"]"#, r#"types = ["cpu", "ram"]"#);
    let (nodes, _) = compile(&text).expect("valid");

    let chip = node(&nodes, "modules.cpu.chip");
    assert_eq!(chip.link.as_deref(), Some("modules.common.chip"));
    assert_eq!(chip.label, "Chip");
    assert_eq!(chip.facet, "content");
    assert_eq!(
        chip.toggle.as_deref(),
        Some("modules.cpu.chip.enabled"),
        "the toggle is the type's own"
    );
    assert_eq!(chip.generated_from.as_deref(), Some("modules.common.chip"));
    assert_eq!(chip.module_type.as_deref(), Some("cpu"));
    assert_eq!(chip.object, None);
    assert_eq!(
        node(&nodes, "modules.ram.chip.background").link.as_deref(),
        Some("modules.common.chip.background")
    );
    // The declared `modules.cpu` is neither duplicated nor altered.
    let declared: Vec<_> = nodes.iter().filter(|n| n.id == "modules.cpu").collect();
    assert_eq!(declared.len(), 1);
    assert_eq!(declared[0].link, None);
    assert_eq!(declared[0].generated_from, None);
    assert_eq!(
        nodes.iter().filter(|n| n.id == "modules.cpu.chip").count(),
        1
    );
}

#[test]
fn a_base_without_types_in_its_sibling_keeps_its_toggle() {
    // `enabled` has no types: the generated chip node keeps pointing at the base toggle.
    let (nodes, params) = compile(&chip_types(r#"["cpu"]"#)).expect("valid");
    assert_eq!(
        node(&nodes, "modules.cpu.chip").toggle.as_deref(),
        Some("modules.common.chip.enabled")
    );
    assert!(params.iter().all(|p| p.id != "modules.cpu.chip.enabled"));
}

#[test]
fn the_reserved_base_segment_is_not_a_module_type() {
    let errors = refused(&chip_types(r#"["cpu", "common"]"#));
    assert!(
        errors.contains("\"common\" is the reserved base, not a module type"),
        "{errors}"
    );
}

#[test]
fn an_unknown_type_is_refused_with_the_closed_list() {
    let errors = refused(&chip_types(r#"["cpu", "toaster"]"#));
    assert!(
        errors.contains("unknown module type \"toaster\"")
            && errors.contains("known types: applications, separator, tray")
            && errors.contains("weather"),
        "{errors}"
    );
}

#[test]
fn a_type_listed_twice_or_none_at_all_is_refused() {
    let twice = refused(&chip_types(r#"["cpu", "cpu"]"#));
    assert!(twice.contains("type cpu listed twice"), "{twice}");
    let none = refused(&chip_types("[]"));
    assert!(none.contains("types is empty"), "{none}");
}

#[test]
fn types_and_objects_cannot_be_combined() {
    let errors = refused(&chip(
        "",
        "types = [\"cpu\"]\nobjects = [\"bar\", \"dock\"]",
    ));
    assert!(
        errors.contains("types and objects cannot be combined")
            && errors.contains("modules.common.chip.background.color"),
        "{errors}"
    );
}

#[test]
fn types_refuse_the_per_object_fields() {
    for field in [
        r#"object_defaults = { dock = "1px" }"#,
        r#"object_aliases = { dock = ["--x"] }"#,
        r#"object_consumers = { dock = ["dock"] }"#,
        r#"object_base = "modules""#,
    ] {
        let errors = refused(&chip("", &format!("types = [\"cpu\"]\n{field}")));
        let name = field.split(' ').next().unwrap();
        assert!(
            errors.contains(&format!("{name} declared with types")),
            "{name}: {errors}"
        );
    }
}

#[test]
fn types_outside_the_common_base_or_the_theme_document_are_refused() {
    let outside = chip_types(r#"["cpu"]"#).replace(
        r#"id = "modules.common.chip.background.color""#,
        r#"id = "modules.cpu.chip.background.color""#,
    );
    let errors = refused(&outside);
    assert!(
        errors.contains("types declared on a param outside the base modules.common.<...>"),
        "{errors}"
    );

    let config = format!(
        r#"{TYPES_SKELETON}
[[param]]
id = "modules.common.chip.mode"
kind = "string"
default = "a"
level = "simple"
document = "config"
key = "mode"
label = "Mode"
types = ["cpu"]
"#
    );
    let errors = refused(&config);
    assert!(
        errors.contains("types declared on a document other than theme"),
        "{errors}"
    );
}

#[test]
fn a_type_without_its_node_is_refused() {
    // `modules.disk` is not declared: nothing to hang `modules.disk.chip` from.
    let errors = refused(&chip_types(r#"["cpu", "disk"]"#));
    assert!(
        errors.contains("module type disk has no node modules.disk"),
        "{errors}"
    );
}

#[test]
fn a_variation_without_a_base_node_is_refused() {
    // `modules.common.chip.border` is not declared: nothing to generate
    // `modules.cpu.chip.border` from.
    let text = format!(
        r#"{TYPES_SKELETON}
[[param]]
id = "modules.common.chip.border.width"
kind = "length"
default = "1px"
level = "simple"
document = "theme"
label = "Border width"
consumers = ["bar"]
types = ["cpu"]
"#
    );
    let errors = refused(&text);
    assert!(
        errors.contains(
            "variation modules.cpu.chip.border.width of modules.common.chip.border.width has no root"
        ) && errors.contains("modules.common.chip.border")
            && errors.contains("not declared"),
        "{errors}"
    );
}

#[test]
fn a_type_id_that_collides_with_a_declared_param_or_node_is_refused() {
    let param_collision = format!(
        r##"{}
[[param]]
id = "modules.cpu.chip.background.color"
kind = "color"
default = "#000000"
level = "simple"
document = "theme"
label = "Fill color"
consumers = ["bar"]
"##,
        chip_types(r#"["cpu"]"#)
    );
    let errors = refused(&param_collision);
    assert!(
        errors.contains("generated id modules.cpu.chip.background.color")
            && errors.contains("collides with the declared parameter"),
        "{errors}"
    );

    let node_collision = format!(
        r#"{}
[[node]]
id = "modules.cpu.chip.background.color"
label = "Fill"
facet = "background"
"#,
        chip_types(r#"["cpu"]"#)
    );
    let errors = refused(&node_collision);
    assert!(
        errors.contains("collides with the declared node"),
        "{errors}"
    );
}

#[test]
fn a_base_whose_variations_nobody_reads_is_refused() {
    let text = chip_types(r#"["cpu"]"#).replacen(
        "consumers = [\"bar\"]\nreferences",
        "consumers = []\nreferences",
        1,
    );
    let errors = refused(&text);
    assert!(
        errors.contains("neither read")
            && errors.contains("modules.cpu.chip.background.color")
            && errors
                .contains("generated from modules.common.chip.background.color for the type cpu"),
        "{errors}"
    );
}

#[test]
fn a_base_defaulting_to_its_own_type_variation_is_a_cycle() {
    let text = chip_types(r#"["cpu"]"#).replace(
        r##"default = "#202020""##,
        r#"default = "{modules.cpu.chip.background.color}""#,
    );
    let errors = refused(&text);
    assert!(errors.contains("alias cycle"), "{errors}");
}

#[test]
fn an_unused_base_hands_its_exemption_to_its_types() {
    let text = chip_types(r#"["cpu"]"#).replacen(
        "consumers = [\"bar\"]\nreferences",
        "consumers = []\nunused = \"waits for the Dock chip\"\nreferences",
        1,
    );
    let (_, params) = compile(&text).expect("an unused base is not refused");
    assert_eq!(
        param(&params, "modules.cpu.chip.background.color")
            .unused
            .as_deref(),
        Some("waits for the Dock chip")
    );
}
