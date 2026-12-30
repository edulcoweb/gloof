//! Reads `registry/*.toml`, validates the graph, and generates `$OUT_DIR/registry.rs`:
//! static tables of `Node`/`Param`/`Macro`/`Root` plus a module of `&str` id constants. No TOML
//! parsing happens at run time — an invalid registry fails the build, not a later `unwrap`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

// The validation shared with the tests of the variation template (`tests/template_tests.rs`).
mod build_support;
use build_support::graph::{alias_edges, check_read_rule, find_cycle};
use build_support::raw::{RawFile, RawMacro, RawNode, RawParam, RawRoot, RawState};
use build_support::summary::{check_search_terms, check_summaries};
use build_support::template;
use build_support::wording::check_descriptions;

// The text of a `kind = "set"` value, shared with the crate (`loof_registry::value_set`).
#[allow(dead_code)]
#[path = "src/value_set.rs"]
mod value_set;

const KNOWN_KINDS: &[&str] = &[
    "color",
    "length",
    "number",
    "percent",
    "duration",
    "easing",
    "bool",
    "enum",
    // Several of `values` at once, joined by commas in their order.
    "set",
    "material",
    "shadow",
    "border",
    "font",
    "weight",
    "text",
    // `document = "config"` only — no `loof_style::Kind` counterpart, kept as
    // TOML text with the pre-registry config schema's own vocabulary/spelling.
    "integer",
    "string",
    "string list",
    "string map",
    "module list",
    "pinned list",
];
/// Surface-kind restriction on a `Node`/`Param` (`applies_to`, mirroring the
/// pre-registry config schema's field of the same name).
const KNOWN_APPLIES_TO: &[&str] = &["bar", "dock", "bar,dock"];
const KNOWN_LEVELS: &[&str] = &["simple", "advanced"];
const KNOWN_DOCUMENTS: &[&str] = &["theme", "config"];
/// Closed list of `widget` overrides: a case `kind` alone doesn't pin down, today
/// the material grid and the glass-preset grid (`appearanceChoiceGridKind` in `settings.js`,
/// migrated to explicit registry declarations), plus `"visual"`
/// (`document = "config"` only — the pre-registry config schema's
/// `editor = "visual"`, an enum shown as illustrated choices instead of a plain select; the JS
/// engine wiring for it is a later phase, this only carries the data through).
const KNOWN_WIDGETS: &[&str] = &["custom:material-grid", "custom:glass-preset-grid", "visual"];
const KNOWN_FACETS: &[&str] = &[
    "activation",
    "background",
    "frame",
    "spacing",
    "content",
    "shadow",
    "animation",
    "modules",
];
/// A parameter that nothing reads any more leaves the registry, and a migration drops its key
/// from the documents that hold it: there is no status to keep it declared.
const KNOWN_STATUSES: &[&str] = &["active", "orphan"];
/// Closed list of `value_type` values — the `loof_style::Value` payload shapes a `kind = "enum"`
/// param can close on beyond a bare CSS string (see the `Kind` doc table in `loof-registry/src/lib.rs`).
const KNOWN_VALUE_TYPES: &[&str] = &[
    "glass-motion-pattern",
    "glass-motion-target",
    "popup-motion",
    "popup-origin",
    "popup-easing",
    "dock-extent",
    "dock-liquid",
    "unpin-animation",
    "ungroup-animation",
    "launch-animation",
    "focus-animation",
    "close-animation",
    "attention-animation",
    "follow-animation",
    "magnification-animation",
    "drag-animation",
    "icon-pack",
    "icon-key",
    // A `color` that may also be the word `auto`.
    "auto-color",
];
/// Closed list of `effect_kind` values — mirrors `loof_core::effects::ParameterKind`'s variants
/// (`boolean` and `choice` excluded: neither a boolean Theme value nor a closed keyword ever makes
/// sense as an Effect reference source).
const KNOWN_EFFECT_KINDS: &[&str] = &[
    "number",
    "color",
    "length",
    "radius",
    "blur",
    "border_width",
    "material_opacity",
    "border_opacity",
    "shadow_opacity",
];
/// Closed list of `[[macro]]` `kind` values (`"scale"` alongside the
/// original `"preset"`).
const KNOWN_MACRO_KINDS: &[&str] = &["preset", "scale"];
/// The title Settings gives a Module's options that declare no `group`: a `group` can't reuse it.
const UNGROUPED_OPTIONS: &str = "Options";
/// Longest `group` title, in characters: a section heading, not a sentence.
const GROUP_MAX_CHARS: usize = 24;

/// Validates a `kind = "set"` param: at least two `values` to choose among, a `min_items`
/// no larger than them, and a literal default that is a set of them in canonical form. `min_items`
/// belongs to a set only.
fn check_set(p: &RawParam, errors: &mut Vec<String>) {
    if p.kind != "set" {
        if p.min_items.is_some() {
            errors.push(format!(
                "min_items declared on a kind other than set: {} (param {})",
                p.kind, p.id
            ));
        }
        return;
    }
    let values = p.values.as_deref().unwrap_or_default();
    if values.len() < 2 {
        errors.push(format!(
            "a set needs at least two values to choose among (param {})",
            p.id
        ));
    }
    if values
        .iter()
        .any(|value| value.is_empty() || value.contains(value_set::SEPARATOR))
    {
        errors.push(format!(
            "a value of a set is empty or holds a comma (param {})",
            p.id
        ));
    }
    let min_items = p.min_items.unwrap_or(0);
    if min_items as usize > values.len() {
        errors.push(format!(
            "min_items {min_items} is more than the values of the set (param {})",
            p.id
        ));
    }
    if !p.default.contains('{')
        && let Err(error) = value_set::members(&p.default, values, min_items)
    {
        errors.push(format!("default of a set: {error} (param {})", p.id));
    }
}

/// Validates `group` on params: a short, trimmed title, only on a `modules.<type>.*` config param
/// (the only options Settings sorts into sections). Within a Module, options without a group come
/// first and the params of one group stay contiguous, so the registry reads in the order Settings
/// shows them (sections follow the first appearance of their group).
fn check_groups(params: &[RawParam], errors: &mut Vec<String>) {
    // Per Module: the groups already closed, and the one currently open.
    let mut seen: HashMap<&str, (HashSet<&str>, Option<&str>)> = HashMap::new();
    for p in params {
        let owner = p.id.rsplit_once('.').map_or("", |(owner, _)| owner);
        let is_module_option = p.document == "config"
            && owner.starts_with("modules.")
            && owner.matches('.').count() == 1;
        let Some(group) = p.group.as_deref() else {
            if is_module_option && seen.get(owner).is_some_and(|(_, open)| open.is_some()) {
                errors.push(format!(
                    "option without a group after a grouped one in {owner}: ungrouped options come first (param {})",
                    p.id
                ));
            }
            continue;
        };
        if !is_module_option {
            errors.push(format!(
                "group declared outside a modules.<type> config param (param {})",
                p.id
            ));
            continue;
        }
        if group.trim() != group || group.is_empty() {
            errors.push(format!(
                "group empty or not trimmed: {group:?} (param {})",
                p.id
            ));
        }
        if group.chars().count() > GROUP_MAX_CHARS {
            errors.push(format!(
                "group longer than {GROUP_MAX_CHARS} characters: {group} (param {})",
                p.id
            ));
        }
        if group.eq_ignore_ascii_case(UNGROUPED_OPTIONS) {
            errors.push(format!(
                "group = {group:?} is the title of ungrouped options: omit it (param {})",
                p.id
            ));
        }
        let (closed, open) = seen.entry(owner).or_default();
        if *open != Some(group) {
            if closed.contains(group) {
                errors.push(format!(
                    "group {group} of {owner} is split by another group: keep its params together (param {})",
                    p.id
                ));
            }
            if let Some(previous) = open.replace(group) {
                closed.insert(previous);
            }
        }
    }
}

/// Splits a registry `default` string's leading numeric literal from its trailing unit suffix
/// (`"8px"` -> `(8.0, "px")`, `"0.72"` -> `(0.72, "")`) — `None` when it doesn't start with a
/// number at all (a color, a keyword, an alias reference still in `{id}` form, …).
fn leading_number_and_unit(default: &str) -> Option<(f64, &str)> {
    let end = default
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(default.len());
    let (number, unit) = default.split_at(end);
    number.parse::<f64>().ok().map(|n| (n, unit))
}

fn main() {
    let registry_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("registry");
    println!("cargo:rerun-if-changed=registry");
    println!("cargo:rerun-if-changed=build_support");
    println!("cargo:rerun-if-changed=src/value_set.rs");

    let mut files: Vec<(String, RawFile)> = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(&registry_dir)
        .unwrap_or_else(|e| panic!("read registry/ ({registry_dir:?}): {e}"))
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "toml"))
        .collect();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let parsed: RawFile =
            toml::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
        files.push((
            path.file_name().unwrap().to_string_lossy().into_owned(),
            parsed,
        ));
    }

    let mut nodes: Vec<RawNode> = Vec::new();
    let mut params: Vec<RawParam> = Vec::new();
    let mut roots: Vec<RawRoot> = Vec::new();
    let mut macros: Vec<RawMacro> = Vec::new();
    let mut facets: Vec<String> = Vec::new();
    for (_, file) in &mut files {
        nodes.append(&mut file.nodes);
        params.append(&mut file.params);
        roots.append(&mut file.roots);
        macros.append(&mut file.macros);
        if !file.facets.is_empty() {
            facets = std::mem::take(&mut file.facets);
        }
    }

    let mut errors: Vec<String> = Vec::new();

    // ── per-object variations: generated before any validation, which therefore
    // covers the generated ids as it does the declared ones ────────────────────────────────────
    template::expand(&mut nodes, &mut params, &mut errors);

    // ── unique ids (nodes and params share the same namespace) ────────────────────────────
    let mut seen_ids: HashMap<&str, &str> = HashMap::new();
    for n in &nodes {
        if let Some(prev) = seen_ids.insert(n.id.as_str(), "node") {
            errors.push(format!(
                "duplicate id: {} (already declared as {prev})",
                n.id
            ));
        }
    }
    for p in &params {
        if let Some(prev) = seen_ids.insert(p.id.as_str(), "param") {
            errors.push(format!(
                "duplicate id: {} (already declared as {prev})",
                p.id
            ));
        }
    }
    let node_ids: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let param_ids: HashSet<&str> = params.iter().map(|p| p.id.as_str()).collect();
    let root_ids: HashSet<&str> = roots.iter().map(|r| r.id.as_str()).collect();
    let icon_key_ids: HashSet<&str> = params
        .iter()
        .filter(|p| p.value_type.as_deref() == Some("icon-key"))
        .map(|p| p.id.as_str())
        .collect();

    // ── every prefix that carries children is a declared node ──────────────────────────────
    let check_prefixes = |id: &str, errors: &mut Vec<String>| {
        let segs: Vec<&str> = id.split('.').collect();
        for i in 1..segs.len() {
            let prefix = segs[..i].join(".");
            // `modules.<type>.icon` is a free icon (text) that its own `.pack` sits under: the one
            // param other params are named under.
            let icon_key = icon_key_ids.contains(prefix.as_str());
            if !node_ids.contains(prefix.as_str()) && !icon_key {
                errors.push(format!(
                    "prefix without a node: {prefix} (required by {id})"
                ));
            }
        }
    };
    for n in &nodes {
        check_prefixes(&n.id, &mut errors);
    }
    for p in &params {
        check_prefixes(&p.id, &mut errors);
    }

    // ── known parent/root, facet, kind, level, document, status ─────────────────────────
    for n in &nodes {
        if let Some(parent) = &n.parent
            && !root_ids.contains(parent.as_str())
        {
            errors.push(format!("unknown root: {parent} (node {})", n.id));
        }
        if !KNOWN_FACETS.contains(&n.facet.as_str()) {
            errors.push(format!("unknown facet: {} (node {})", n.facet, n.id));
        }
        if let Some(toggle) = &n.toggle
            && !param_ids.contains(toggle.as_str())
        {
            errors.push(format!("unknown toggle: {toggle} (node {})", n.id));
        }
        if let Some(link) = &n.link
            && !node_ids.contains(link.as_str())
        {
            errors.push(format!("unknown link: {link} (node {})", n.id));
        }
        if let Some(compose) = &n.compose {
            check_compose(compose, n, &params, &mut errors);
        }
        if let Some(when) = &n.when {
            check_when(when, &param_ids, &n.id, &mut errors);
        }
        if let Some(applies_to) = &n.applies_to
            && !KNOWN_APPLIES_TO.contains(&applies_to.as_str())
        {
            errors.push(format!("unknown applies_to: {applies_to} (node {})", n.id));
        }
    }
    for p in &params {
        if !KNOWN_KINDS.contains(&p.kind.as_str()) {
            errors.push(format!("unknown kind: {} (param {})", p.kind, p.id));
        }
        if !KNOWN_LEVELS.contains(&p.level.as_str()) {
            errors.push(format!("unknown level: {} (param {})", p.level, p.id));
        }
        if !KNOWN_DOCUMENTS.contains(&p.document.as_str()) {
            errors.push(format!("unknown document: {} (param {})", p.document, p.id));
        }
        if let Some(status) = &p.status
            && !KNOWN_STATUSES.contains(&status.as_str())
        {
            errors.push(format!("unknown status: {status} (param {})", p.id));
        }
        if let Some(value_type) = &p.value_type {
            // `icon-key` is a free text (`"<pack>:<name>"`), `auto-color` a colour that may also be
            // `auto`, `glass-motion-pattern` the elements of a set, the other types close an
            // enum.
            let expected = match value_type.as_str() {
                "icon-key" => "text",
                "auto-color" => "color",
                "glass-motion-pattern" => "set",
                _ => "enum",
            };
            if p.kind != expected {
                errors.push(format!(
                    "value_type {value_type} declared on a kind other than {expected}: {} (param {})",
                    p.kind, p.id
                ));
            }
            if !KNOWN_VALUE_TYPES.contains(&value_type.as_str()) {
                errors.push(format!("unknown value_type: {value_type} (param {})", p.id));
            }
        }
        check_set(p, &mut errors);
        if let Some(widget) = &p.widget {
            if !KNOWN_WIDGETS.contains(&widget.as_str()) {
                errors.push(format!("unknown widget: {widget} (param {})", p.id));
            }
            if widget == "visual"
                && (p.kind != "enum" || p.values.as_ref().is_none_or(|v| v.len() < 2))
            {
                errors.push(format!(
                    "widget = \"visual\" requires an enum of at least two values: {}",
                    p.id
                ));
            }
        }
        if let Some(effect_kind) = &p.effect_kind {
            if !p.reference {
                errors.push(format!(
                    "effect_kind declared without reference = true (param {})",
                    p.id
                ));
            }
            if !KNOWN_EFFECT_KINDS.contains(&effect_kind.as_str()) {
                errors.push(format!(
                    "unknown effect_kind: {effect_kind} (param {})",
                    p.id
                ));
            }
        }
        if p.reference && p.document != "theme" {
            errors.push(format!(
                "reference = true on a document other than theme (param {})",
                p.id
            ));
        }
        if let Some(when) = &p.when {
            check_when(when, &param_ids, &p.id, &mut errors);
        }
        if let Some(applies_to) = &p.applies_to
            && !KNOWN_APPLIES_TO.contains(&applies_to.as_str())
        {
            errors.push(format!("unknown applies_to: {applies_to} (param {})", p.id));
        }
        if p.live.is_some() && p.document != "config" {
            errors.push(format!(
                "live declared on a document other than config (param {})",
                p.id
            ));
        }
        match (p.document.as_str(), p.key.as_deref()) {
            ("config", None) | ("config", Some("")) => {
                errors.push(format!(
                    "document = \"config\" without a key (param {})",
                    p.id
                ));
            }
            ("theme", Some(_)) => {
                errors.push(format!(
                    "key declared on a document other than config (param {})",
                    p.id
                ));
            }
            _ => {}
        }
        if let Some(value_descriptions) = &p.value_descriptions {
            let values = p.values.as_deref().unwrap_or_default();
            for key in value_descriptions.keys() {
                if !values.iter().any(|value| value == key) {
                    errors.push(format!(
                        "value_descriptions references an undeclared value: {key} (param {})",
                        p.id
                    ));
                }
            }
        }
    }

    check_groups(&params, &mut errors);

    // `slider_max` / `slider_step`: a slider track shorter than the validation range, on a bounded
    // number only.
    for p in &params {
        if p.slider_max.is_none() && p.slider_step.is_none() {
            continue;
        }
        match (p.min, p.max, p.slider_max) {
            (Some(min), Some(max), Some(slider_max)) => {
                if slider_max <= min || slider_max > max {
                    errors.push(format!(
                        "slider_max must lie in ({min}, {max}] (param {})",
                        p.id
                    ));
                }
            }
            _ => errors.push(format!(
                "slider_max/slider_step need min, max and a slider_max (param {})",
                p.id
            )),
        }
        if p.slider_step.is_some_and(|step| step <= 0.) {
            errors.push(format!("slider_step must be positive (param {})", p.id));
        }
    }

    // ── the funnel's short lists, states and search terms (Carve) ─────────────────────
    check_summaries(&nodes, &params, &mut errors);
    check_search_terms(&nodes, &params, &mut errors);

    // ── the wording of the Theme and Effect descriptions ─────────────────────────────
    check_descriptions(&nodes, &params, &mut errors);

    // ── resolvable {id} aliases + no cycle (over ALL the {id} references of a default) ──────
    let edges = alias_edges(&params, &param_ids, &mut errors);
    if let Some(cycle) = find_cycle(&edges) {
        errors.push(format!("alias cycle: {}", cycle.join(" -> ")));
    }

    // ── neither consumed (directly, or via a reached heir), nor derived, nor unused ───
    // Same transitive closure as `Registry::is_reachable` (recomputed at run time): it is NOT
    // written in the TOMLs, `consumers` only carries the direct consumption there.
    check_read_rule(&params, &edges, &mut errors);

    // ── CSS alias duplicated between two params ─────────────────────────────────────────────
    let mut alias_owner: HashMap<&str, &str> = HashMap::new();
    for p in &params {
        for alias in &p.aliases {
            if let Some(prev) = alias_owner.insert(alias.as_str(), p.id.as_str()) {
                errors.push(format!(
                    "duplicate CSS alias: {alias} ({prev} and {})",
                    p.id
                ));
            }
            // An alias that is a former canonical id (a renamed parameter, migration by
            // aliases) must not be the live id of another one: a document key would be ambiguous.
            if param_ids.contains(alias.as_str()) {
                errors.push(format!(
                    "alias {alias} of {} is the id of an existing param",
                    p.id
                ));
            }
        }
    }

    // ── macros: unique id, known kind, real driver param and targets, well-formed ratio ───────
    let param_by_id: HashMap<&str, &RawParam> = params.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut seen_macro_ids: HashSet<&str> = HashSet::new();
    for m in &macros {
        if !seen_macro_ids.insert(m.id.as_str()) {
            errors.push(format!("duplicate macro id: {}", m.id));
        }
        if !KNOWN_MACRO_KINDS.contains(&m.kind.as_str()) {
            errors.push(format!("unknown macro kind: {} (macro {})", m.kind, m.id));
        }
        if !param_ids.contains(m.param.as_str()) {
            errors.push(format!("macro {}: unknown driver param: {}", m.id, m.param));
        }
        if m.kind != "scale" {
            if !m.targets.is_empty() || !m.ratios.is_empty() {
                errors.push(format!(
                    "macro {}: targets/ratios are reserved for kind = \"scale\"",
                    m.id
                ));
            }
            continue;
        }
        if m.targets.is_empty() {
            errors.push(format!("macro {}: kind = \"scale\" without targets", m.id));
        }
        for ratio_target in m.ratios.keys() {
            if !m.targets.contains(ratio_target) {
                errors.push(format!(
                    "macro {}: ratio declared for {ratio_target}, which is missing from targets",
                    m.id
                ));
            }
        }
        let Some(driver) = param_by_id.get(m.param.as_str()) else {
            continue; // already reported above (unknown driver param)
        };
        let Some((driver_number, driver_unit)) = leading_number_and_unit(&driver.default) else {
            errors.push(format!(
                "macro {}: default of driver param {} is not numeric: {}",
                m.id, m.param, driver.default
            ));
            continue;
        };
        if driver_number == 0.0 {
            errors.push(format!(
                "macro {}: default of driver param {} is zero, ratio undefined",
                m.id, m.param
            ));
        }
        for target in &m.targets {
            let Some(target_param) = param_by_id.get(target.as_str()) else {
                errors.push(format!("macro {}: unknown target: {target}", m.id));
                continue;
            };
            if let Some(explicit) = m.ratios.get(target) {
                if explicit.parse::<f64>().is_err() {
                    errors.push(format!(
                        "macro {}: non-numeric ratio for {target}: {explicit}",
                        m.id
                    ));
                }
                continue;
            }
            // No ratio declared: the default rule divides the target's default by the driver's —
            // the two must share the same unit for it to make sense.
            match leading_number_and_unit(&target_param.default) {
                Some((_, target_unit)) if target_unit == driver_unit => {}
                Some((_, target_unit)) => errors.push(format!(
                    "macro {}: unit of {target} ({target_unit}) differs from the driver {} ({driver_unit}) — declare an explicit ratio",
                    m.id, m.param
                )),
                None => errors.push(format!(
                    "macro {}: default of target {target} is not numeric: {}",
                    m.id, target_param.default
                )),
            }
        }
    }

    if !errors.is_empty() {
        panic!(
            "loof-registry: invalid registry ({} error(s)):\n{}",
            errors.len(),
            errors.join("\n")
        );
    }

    // ── generation of $OUT_DIR/registry.rs ──────────────────────────────────────────────────
    let mut out = String::new();
    out.push_str("// @generated by loof-registry/build.rs from registry/*.toml. Do not edit.\n\n");

    write_nodes(&mut out, &nodes);
    write_params(&mut out, &params);
    write_roots(&mut out, &roots);
    write_macros(&mut out, &macros, &param_by_id);
    write_facets(&mut out, &facets);
    write_ids(&mut out, &params);

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR is set by cargo");
    std::fs::write(Path::new(&out_dir).join("registry.rs"), out)
        .expect("write $OUT_DIR/registry.rs");
}

/// `<id>`, `!<id>`, `<id> == v`, `<id> != v`, `<id> in [a, b]`, `<id> = v1 or v2 or ...`
/// (disjunction of discrete values — the pre-registry config schema's `requires`,
/// e.g. `"group_pinned = start or end"`) — mirrors `theme-engine.js`'s `evaluateWhen` exactly. The
/// leading id is checked against the known param ids; a value list (`in [...]`/`= ... or ...`)
/// must not be empty. Values themselves are free text, not checked against the target param's own
/// `values` — `when` can reference a param declared after this one in file order.
fn check_when(expr: &str, param_ids: &HashSet<&str>, owner: &str, errors: &mut Vec<String>) {
    let trimmed = expr.trim();
    let negated = trimmed.starts_with('!');
    let body = trimmed.strip_prefix('!').unwrap_or(trimmed).trim();
    let id = body.split_whitespace().next().unwrap_or(body);
    if !param_ids.contains(id) {
        errors.push(format!(
            "when references an unknown id: {id} (in {owner}: \"{expr}\")"
        ));
        return;
    }
    let rest = body[id.len()..].trim();
    if rest.is_empty() {
        return; // `<id>` or `!<id>`
    }
    if negated {
        errors.push(format!(
            "malformed when (a lone ! must precede a bare id): {expr} (in {owner})"
        ));
        return;
    }
    if let Some(list) = rest.strip_prefix("in ").map(str::trim) {
        let Some(inner) = list.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
            errors.push(format!(
                "malformed when (expected in [...]): {expr} (in {owner})"
            ));
            return;
        };
        if inner.split(',').all(|value| value.trim().is_empty()) {
            errors.push(format!("when \"in\" without a value: {expr} (in {owner})"));
        }
        return;
    }
    if let Some(value) = rest.strip_prefix("== ").map(str::trim) {
        if value.is_empty() {
            errors.push(format!("when \"==\" without a value: {expr} (in {owner})"));
        }
        return;
    }
    if let Some(value) = rest.strip_prefix("!= ").map(str::trim) {
        if value.is_empty() {
            errors.push(format!("when \"!=\" without a value: {expr} (in {owner})"));
        }
        return;
    }
    if let Some(list) = rest.strip_prefix("= ").map(str::trim) {
        if list.split(" or ").all(|value| value.trim().is_empty()) {
            errors.push(format!("when \"=\" without a value: {expr} (in {owner})"));
        }
        return;
    }
    errors.push(format!("malformed when: {expr} (in {owner})"));
}

/// `compose = "sides"` (children exactly `top`/`right`/`bottom`/`left`) or `"corners"`
/// (`top-left`/`top-right`/`bottom-right`/`bottom-left`). Checked against the node's own direct
/// param children, by their last id segment.
fn check_compose(compose: &str, node: &RawNode, params: &[RawParam], errors: &mut Vec<String>) {
    let prefix = format!("{}.", node.id);
    let mut leaves: Vec<&str> = params
        .iter()
        .filter_map(|p| p.id.strip_prefix(prefix.as_str()))
        .filter(|rest| !rest.contains('.'))
        .collect();
    leaves.sort_unstable();
    let expected: &[&str] = match compose {
        "sides" => &["bottom", "left", "right", "top"],
        "corners" => &["bottom-left", "bottom-right", "top-left", "top-right"],
        other => {
            errors.push(format!("unknown compose: {other} (node {})", node.id));
            return;
        }
    };
    if leaves != expected {
        errors.push(format!(
            "compose = \"{compose}\" but the children of {} are {leaves:?}, expected {expected:?}",
            node.id
        ));
    }
}

fn rust_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn rust_opt_str(s: &Option<String>) -> String {
    match s {
        Some(v) => format!("Some({})", rust_str(v)),
        None => "None".to_string(),
    }
}

fn rust_opt_f64(v: Option<f64>) -> String {
    match v {
        Some(n) => format!("Some({n}_f64)"),
        None => "None".to_string(),
    }
}

fn rust_opt_u32(v: Option<u32>) -> String {
    match v {
        Some(n) => format!("Some({n}_u32)"),
        None => "None".to_string(),
    }
}

fn rust_opt_bool(v: Option<bool>) -> String {
    match v {
        Some(b) => format!("Some({b})"),
        None => "None".to_string(),
    }
}

fn rust_str_slice(items: &[String]) -> String {
    format!(
        "&[{}]",
        items
            .iter()
            .map(|s| rust_str(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn rust_opt_str_slice(items: &Option<Vec<String>>) -> String {
    match items {
        Some(v) => format!("Some({})", rust_str_slice(v)),
        None => "None".to_string(),
    }
}

fn rust_opt_pairs(map: &Option<BTreeMap<String, String>>) -> String {
    match map {
        Some(m) => format!(
            "Some(&[{}])",
            m.iter()
                .map(|(k, v)| format!("({}, {})", rust_str(k), rust_str(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => "None".to_string(),
    }
}

fn facet_variant(f: &str) -> &'static str {
    match f {
        "activation" => "Facet::Activation",
        "background" => "Facet::Background",
        "frame" => "Facet::Frame",
        "spacing" => "Facet::Spacing",
        "content" => "Facet::Content",
        "shadow" => "Facet::Shadow",
        "animation" => "Facet::Animation",
        "modules" => "Facet::Modules",
        other => unreachable!("facet validated above: {other}"),
    }
}

fn kind_variant(k: &str) -> &'static str {
    match k {
        "color" => "Kind::Color",
        "length" => "Kind::Length",
        "number" => "Kind::Number",
        "integer" => "Kind::Integer",
        "percent" => "Kind::Percent",
        "duration" => "Kind::Duration",
        "easing" => "Kind::Easing",
        "bool" => "Kind::Bool",
        "enum" => "Kind::Enum",
        "set" => "Kind::Set",
        "material" => "Kind::Material",
        "shadow" => "Kind::Shadow",
        "border" => "Kind::Border",
        "font" => "Kind::Font",
        "weight" => "Kind::Weight",
        "text" => "Kind::Text",
        "string" => "Kind::String",
        "string list" => "Kind::StringList",
        "string map" => "Kind::StringMap",
        "module list" => "Kind::ModuleList",
        "pinned list" => "Kind::PinnedList",
        other => unreachable!("kind validated above: {other}"),
    }
}

fn level_variant(l: &str) -> &'static str {
    match l {
        "simple" => "Level::Simple",
        "advanced" => "Level::Advanced",
        other => unreachable!("level validated above: {other}"),
    }
}

fn document_variant(d: &str) -> &'static str {
    match d {
        "theme" => "Document::Theme",
        "config" => "Document::Config",
        other => unreachable!("document validated above: {other}"),
    }
}

fn rust_opt_compose(c: &Option<String>) -> String {
    match c.as_deref() {
        Some("sides") => "Some(Compose::Sides)".to_string(),
        Some("corners") => "Some(Compose::Corners)".to_string(),
        Some(other) => unreachable!("compose validated above: {other}"),
        None => "None".to_string(),
    }
}

fn status_variant(s: &Option<String>) -> &'static str {
    match s.as_deref() {
        None | Some("active") => "Status::Active",
        Some("orphan") => "Status::Orphan",
        Some(other) => unreachable!("status validated above: {other}"),
    }
}

fn rust_states(states: &[RawState]) -> String {
    format!(
        "&[{}]",
        states
            .iter()
            .map(|state| format!(
                "NodeState {{ id: {}, label: {}, phrase: {}, summary: {} }}",
                rust_str(&state.id),
                rust_str(&state.label),
                rust_str(&state.phrase),
                rust_str_slice(&state.summary),
            ))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn write_nodes(out: &mut String, nodes: &[RawNode]) {
    writeln!(out, "pub static NODES: &[Node] = &[").unwrap();
    for n in nodes {
        writeln!(
            out,
            "    Node {{ id: {}, label: {}, facet: {}, parent: {}, link: {}, toggle: {}, compose: {}, when: {}, description: {}, applies_to: {}, key: {}, summary: {}, states: {}, search_terms: {}, generated_from: {}, object: {}, module_type: {} }},",
            rust_str(&n.id),
            rust_str(&n.label),
            facet_variant(&n.facet),
            rust_opt_str(&n.parent),
            rust_opt_str(&n.link),
            rust_opt_str(&n.toggle),
            rust_opt_compose(&n.compose),
            rust_opt_str(&n.when),
            rust_opt_str(&n.description),
            rust_opt_str(&n.applies_to),
            rust_opt_str(&n.key),
            rust_str_slice(&n.summary),
            rust_states(&n.states),
            rust_str_slice(&n.search_terms),
            rust_opt_str(&n.generated_from),
            rust_opt_str(&n.object),
            rust_opt_str(&n.module_type),
        )
        .unwrap();
    }
    writeln!(out, "];\n").unwrap();
}

fn write_params(out: &mut String, params: &[RawParam]) {
    writeln!(out, "pub static PARAMS: &[Param] = &[").unwrap();
    for p in params {
        writeln!(
            out,
            "    Param {{ id: {}, kind: {}, default: {}, min: {}, max: {}, step: {}, unit: {}, level: {}, document: {}, label: {}, description: {}, value_type: {}, widget: {}, aliases: {}, consumers: {}, derived: {}, status: {}, unused: {}, values: {}, value_labels: {}, min_items: {}, references: {}, when: {}, reference: {}, effect_kind: {}, key: {}, applies_to: {}, live: {}, max_length: {}, slider_max: {}, slider_step: {}, value_descriptions: {}, group: {}, search_terms: {}, keywords: {}, objects: {}, object_defaults: {}, types: {}, generated_from: {}, object: {}, module_type: {} }},",
            rust_str(&p.id),
            kind_variant(&p.kind),
            rust_str(&p.default),
            rust_opt_f64(p.min),
            rust_opt_f64(p.max),
            rust_opt_f64(p.step),
            rust_opt_str(&p.unit),
            level_variant(&p.level),
            document_variant(&p.document),
            rust_str(&p.label),
            rust_opt_str(&p.description),
            rust_opt_str(&p.value_type),
            rust_opt_str(&p.widget),
            rust_str_slice(&p.aliases),
            rust_str_slice(&p.consumers),
            p.derived,
            status_variant(&p.status),
            rust_opt_str(&p.unused),
            rust_opt_str_slice(&p.values),
            rust_opt_pairs(&p.value_labels),
            rust_opt_u32(p.min_items),
            rust_opt_str_slice(&p.references),
            rust_opt_str(&p.when),
            p.reference,
            rust_opt_str(&p.effect_kind),
            rust_opt_str(&p.key),
            rust_opt_str(&p.applies_to),
            rust_opt_bool(p.live),
            rust_opt_u32(p.max_length),
            rust_opt_f64(p.slider_max),
            rust_opt_f64(p.slider_step),
            rust_opt_pairs(&p.value_descriptions),
            rust_opt_str(&p.group),
            rust_str_slice(&p.search_terms),
            rust_str_slice(&p.keywords),
            rust_str_slice(p.objects.as_deref().unwrap_or_default()),
            rust_opt_pairs(&p.object_defaults),
            rust_str_slice(p.types.as_deref().unwrap_or_default()),
            rust_opt_str(&p.generated_from),
            rust_opt_str(&p.object),
            rust_opt_str(&p.module_type),
        )
        .unwrap();
    }
    writeln!(out, "];\n").unwrap();
}

fn write_roots(out: &mut String, roots: &[RawRoot]) {
    writeln!(out, "pub static ROOTS: &[Root] = &[").unwrap();
    for r in roots {
        writeln!(
            out,
            "    Root {{ id: {}, label: {}, order: {} }},",
            rust_str(&r.id),
            rust_str(&r.label),
            r.order,
        )
        .unwrap();
    }
    writeln!(out, "];\n").unwrap();
}

fn write_macros(out: &mut String, macros: &[RawMacro], param_by_id: &HashMap<&str, &RawParam>) {
    writeln!(out, "pub static MACROS: &[Macro] = &[").unwrap();
    for m in macros {
        let presets = m
            .presets
            .iter()
            .map(|preset| {
                let writes = preset
                    .writes
                    .iter()
                    .map(|(k, v)| format!("({}, {})", rust_str(k), rust_str(v)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "Preset {{ value: {}, label: {}, writes: &[{}] }}",
                    rust_str(&preset.value),
                    rust_str(&preset.label),
                    writes
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        // Every ratio is resolved to a literal f64 here, at build time — either the macro's own
        // declared `ratios` entry, or (the default "rule") that target's registry default
        // divided by the driver's. Validated above, so every `unwrap`/lookup here is infallible.
        let driver_number = param_by_id
            .get(m.param.as_str())
            .and_then(|p| leading_number_and_unit(&p.default))
            .map(|(n, _)| n);
        let targets = m
            .targets
            .iter()
            .map(|target| {
                let ratio = m
                    .ratios
                    .get(target)
                    .map(|r| r.parse::<f64>().unwrap())
                    .unwrap_or_else(|| {
                        let target_number = param_by_id
                            .get(target.as_str())
                            .and_then(|p| leading_number_and_unit(&p.default))
                            .map(|(n, _)| n)
                            .unwrap_or(0.);
                        target_number / driver_number.unwrap_or(1.)
                    });
                format!(
                    "ScaleTarget {{ id: {}, ratio: {ratio}_f64 }}",
                    rust_str(target)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            out,
            "    Macro {{ id: {}, kind: {}, label: {}, description: {}, param: {}, presets: &[{}], targets: &[{}] }},",
            rust_str(&m.id),
            rust_str(&m.kind),
            rust_str(&m.label),
            rust_opt_str(&m.description),
            rust_str(&m.param),
            presets,
            targets,
        )
        .unwrap();
    }
    writeln!(out, "];\n").unwrap();
}

fn write_facets(out: &mut String, facets: &[String]) {
    writeln!(
        out,
        "pub static FACETS: &[&str] = {};\n",
        rust_str_slice(facets)
    )
    .unwrap();
}

fn write_ids(out: &mut String, params: &[RawParam]) {
    writeln!(
        out,
        "/// One `&str` constant per param id, e.g. `ids::BAR_FRAME_RADIUS_TOP_LEFT`."
    )
    .unwrap();
    writeln!(out, "pub mod ids {{").unwrap();
    for p in params {
        let const_name = p.id.to_uppercase().replace(['.', '-'], "_");
        writeln!(
            out,
            "    pub const {const_name}: &str = {};",
            rust_str(&p.id)
        )
        .unwrap();
    }
    writeln!(out, "}}").unwrap();
}
