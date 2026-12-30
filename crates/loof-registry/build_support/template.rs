//! The variation template: one root parameter declares `objects = ["bar",
//! "dock"]`, and `build.rs` generates the per-object variations aliased on it, instead of the
//! registry repeating a full `[[param]]` per object.
//!
//! ```toml
//! [[param]]
//! id = "modules.tray.size"            # the root
//! objects = ["bar", "dock"]           # -> bar.modules.tray.size, dock.modules.tray.size
//! object_defaults = { dock = "32px" } # a default per object; the others alias the root
//! ```
//!
//! A variation copies the root's `kind`, bounds, `level`, `document`, `label`, `description` and
//! every other presentation field. Its default is `{<root id>}` (a pure alias, like the
//! hand-written variations of `modules.separator`), unless `object_defaults` says otherwise. It
//! carries the markers `generated_from` and `object`, and the nodes between the object and the
//! parameter are generated too, `link`ed to the root's nodes. A root with a single object
//! generates nothing: it is edited directly.
//!
//! A second axis, the module types (the `chip` part): a base parameter
//! `modules.common.<rest>` with `types = ["cpu", "ram"]` generates `modules.cpu.<rest>` and
//! `modules.ram.<rest>`, aliased on the base (default `{modules.common.<rest>}`), with the markers
//! `generated_from` and `module_type`. `common` is the reserved base segment, not a module type.
//! The closed set of types is [`KNOWN_MODULE_TYPES`]. The axis does not combine with `objects`
//! (a refusal with its own message: a part varied by object as well as by type would need
//! `<object>.modules.<type>.<rest>` ids that the chip, which only the Bar has for now, does not
//! have yet, see the Dock's chip).
//!
//! The closed set of objects is [`KNOWN_OBJECTS`]. The checks here (unknown object, collision,
//! variation without a root) come with the checks of the alias graph in [`super::graph`] (cycle,
//! "declared ⇔ read"), which run on the expanded registry and so cover the generated ids as the
//! declared ones.

use std::collections::{HashMap, HashSet};

use super::raw::{RawNode, RawParam};

/// One object a root parameter can be varied for.
pub struct ObjectSpec {
    /// The name written in `objects = [...]` and carried by a variation as its `object`.
    pub name: &'static str,
    /// The id prefix of the object's variations: `bar` gives `bar.modules.tray.size`.
    pub prefix: &'static str,
    /// The `loof-style` slices that read a variation of this object, unless the root says
    /// otherwise in `object_consumers`. Empty for `surfaces`: its variations are the common
    /// surface recipe, read through the Flyout, Panel and Overlay that inherit from it.
    pub consumers: &'static [&'static str],
}

/// The closed set of objects.
///
/// `bar` and `dock` are the two surfaces whose parameters repeat the modules'. `surfaces` is the
/// third duplicate of `shell.background`: `surfaces.common.background.*` aliases it as
/// `bar.background.*` and `dock.background.*` do (and `surfaces.common.background` is already
/// `link`ed to `shell.background`). The Flyout, Panel and Overlay kinds are not objects here: they
/// inherit from `surfaces.common`, a relation the registry already expresses by `link`, and Q7's
/// Flyout variations by Bar/Dock are the `bar`/`dock` objects of a `modules.<type>.flyout.*` root.
pub const KNOWN_OBJECTS: &[ObjectSpec] = &[
    ObjectSpec {
        name: "bar",
        prefix: "bar",
        consumers: &["bar"],
    },
    ObjectSpec {
        name: "dock",
        prefix: "dock",
        consumers: &["dock"],
    },
    ObjectSpec {
        name: "surfaces",
        prefix: "surfaces.common",
        consumers: &[],
    },
];

/// The reserved segment of the base every module type inherits from: `modules.common.<rest>`.
pub const COMMON_SEGMENT: &str = "common";

/// The closed set of module types: the `modules.<type>` nodes of the registry. The
/// reserved base `common` is not one of them.
pub const KNOWN_MODULE_TYPES: &[&str] = &[
    "applications",
    "separator",
    "tray",
    "start",
    "system-menu",
    "datetime",
    "brand",
    "label",
    "spacer",
    "active-window",
    "notifications",
    "cpu",
    "ram",
    "disk",
    "net",
    "bat",
    "vol",
    "media",
    "windows-update",
    "privacy",
    "language",
    "mic",
    "gpu",
    "bluetooth",
    "brightness",
    "weather",
];

fn object_spec(name: &str) -> Option<&'static ObjectSpec> {
    KNOWN_OBJECTS.iter().find(|spec| spec.name == name)
}

fn known_object_names() -> String {
    KNOWN_OBJECTS
        .iter()
        .map(|spec| spec.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// A root parameter whose variations are to be generated.
struct Plan<'a> {
    root: &'a RawParam,
    /// The part of the root id that follows `object_base` (the whole id without a base).
    rest: &'a str,
    /// What the root-side id of a node or parameter is made of, in front of a `rest` prefix.
    base: Option<&'a str>,
    objects: Vec<&'static ObjectSpec>,
}

impl Plan<'_> {
    fn variation_id(&self, spec: &ObjectSpec) -> String {
        format!("{}.{}", spec.prefix, self.rest)
    }

    /// The root-side id for a prefix of `rest` (`modules.tray` for `bar.modules.tray`).
    fn root_side(&self, rest_prefix: &str) -> String {
        match self.base {
            Some(base) => format!("{base}.{rest_prefix}"),
            None => rest_prefix.to_string(),
        }
    }
}

/// Validates every `objects` declaration and appends the generated variations (and their nodes)
/// to `params` and `nodes`, after the declared ones. Every problem found is pushed to `errors`.
pub fn expand(nodes: &mut Vec<RawNode>, params: &mut Vec<RawParam>, errors: &mut Vec<String>) {
    let declared_params: HashSet<String> = params.iter().map(|p| p.id.clone()).collect();
    let declared_nodes: HashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();

    let mut plans: Vec<Plan> = Vec::new();
    for root in params.iter() {
        if let Some(plan) = plan_for(root, errors) {
            plans.push(plan);
        }
    }

    // Pass 1: the id of every variation, and the collisions between them and the declared ids.
    let mut generated: HashMap<String, String> = HashMap::new();
    let mut by_object: HashMap<&str, HashMap<&str, String>> = HashMap::new();
    for plan in plans.iter().filter(|plan| plan.objects.len() > 1) {
        for spec in &plan.objects {
            let id = plan.variation_id(spec);
            let from = format!("variation of {} for {}", plan.root.id, spec.name);
            if declared_params.contains(&id) {
                errors.push(format!(
                    "generated id {id} ({from}) collides with the declared parameter {id}: declare it once, as the root's variation or by hand"
                ));
            } else if declared_nodes.contains(&id) {
                errors.push(format!(
                    "generated id {id} ({from}) collides with the declared node {id}"
                ));
            } else if let Some(previous) = generated.insert(id.clone(), from) {
                errors.push(format!(
                    "generated id {id} is produced twice: {previous}, and {}",
                    plan.root.id
                ));
            }
            by_object
                .entry(spec.name)
                .or_default()
                .insert(plan.root.id.as_str(), id);
        }
    }

    // Pass 2: the variations, and the intermediate nodes they hang from.
    let declared_node_by_id: HashMap<&str, &RawNode> =
        nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut new_params: Vec<RawParam> = Vec::new();
    let mut new_nodes: Vec<RawNode> = Vec::new();
    let mut new_node_ids: HashSet<String> = HashSet::new();
    for plan in plans.iter().filter(|plan| plan.objects.len() > 1) {
        for spec in &plan.objects {
            let ids = &by_object[spec.name];
            new_params.push(variation(plan, spec, ids));

            let segments: Vec<&str> = plan.rest.split('.').collect();
            for depth in 1..segments.len() {
                let rest_prefix = segments[..depth].join(".");
                let node_id = format!("{}.{rest_prefix}", spec.prefix);
                if declared_nodes.contains(&node_id) || new_node_ids.contains(&node_id) {
                    continue;
                }
                // A parameter can parent another one (`modules.vol.icon` and `modules.vol.icon.pack`):
                // when the parent is varied too, its variation is that parent, no node stands for it.
                if generated.contains_key(&node_id) {
                    continue;
                }
                let root_node_id = plan.root_side(&rest_prefix);
                let Some(root_node) = declared_node_by_id.get(root_node_id.as_str()) else {
                    errors.push(format!(
                        "variation {} of {} has no root: the node {root_node_id} to generate {node_id} from is not declared",
                        plan.variation_id(spec),
                        plan.root.id
                    ));
                    continue;
                };
                new_node_ids.insert(node_id.clone());
                new_nodes.push(RawNode {
                    id: node_id,
                    label: root_node.label.clone(),
                    facet: root_node.facet.clone(),
                    link: Some(root_node_id),
                    toggle: root_node.toggle.as_ref().map(|toggle| ids_of(toggle, ids)),
                    compose: root_node.compose.clone(),
                    when: root_node.when.as_ref().map(|when| map_when(when, ids)),
                    search_terms: root_node.search_terms.clone(),
                    generated_from: Some(root_node.id.clone()),
                    object: Some(spec.name.to_string()),
                    ..RawNode::default()
                });
            }
        }
    }
    params.extend(new_params);
    nodes.extend(new_nodes);
    expand_types(nodes, params, errors);
}

/// Checks one param's template fields; the plan to generate its variations, when it has valid
/// `objects`.
fn plan_for<'a>(root: &'a RawParam, errors: &mut Vec<String>) -> Option<Plan<'a>> {
    let id = root.id.as_str();
    if root.types.is_some() && root.objects.is_some() {
        errors.push(format!(
            "types and objects cannot be combined (param {id}): a base is varied by module type or by object, not both"
        ));
        return None;
    }
    if root.types.is_some() {
        // The type axis checks its own fields in `type_plan_for`.
        return None;
    }
    let Some(names) = &root.objects else {
        for (field, declared) in [
            ("object_base", root.object_base.is_some()),
            ("object_defaults", root.object_defaults.is_some()),
            ("object_aliases", root.object_aliases.is_some()),
            ("object_consumers", root.object_consumers.is_some()),
        ] {
            if declared {
                errors.push(format!("{field} declared without objects (param {id})"));
            }
        }
        return None;
    };
    let mut valid = true;
    if names.is_empty() {
        errors.push(format!("objects is empty (param {id})"));
        valid = false;
    }
    if root.document != "theme" {
        errors.push(format!(
            "objects declared on a document other than theme (param {id})"
        ));
        valid = false;
    }
    let mut objects: Vec<&'static ObjectSpec> = Vec::new();
    for name in names {
        match object_spec(name) {
            None => {
                errors.push(format!(
                    "unknown object {name:?} in objects (param {id}); known objects: {}",
                    known_object_names()
                ));
                valid = false;
            }
            Some(spec) if objects.iter().any(|seen| seen.name == spec.name) => {
                errors.push(format!("object {name} listed twice (param {id})"));
                valid = false;
            }
            Some(spec) => objects.push(spec),
        }
    }

    let mut check_keys = |field: &str, keys: Option<Vec<&String>>| {
        for key in keys.into_iter().flatten() {
            if !names.contains(key) {
                errors.push(format!(
                    "{field} names {key:?}, which is not in objects (param {id})"
                ));
                valid = false;
            }
        }
    };
    check_keys(
        "object_defaults",
        root.object_defaults.as_ref().map(|m| m.keys().collect()),
    );
    check_keys(
        "object_aliases",
        root.object_aliases.as_ref().map(|m| m.keys().collect()),
    );
    check_keys(
        "object_consumers",
        root.object_consumers.as_ref().map(|m| m.keys().collect()),
    );

    let (rest, base) = match root.object_base.as_deref() {
        Some(base) => match id
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix('.'))
        {
            Some(rest) if !base.is_empty() && !rest.is_empty() => (rest, Some(base)),
            _ => {
                errors.push(format!(
                    "object_base {base:?} is not a leading id prefix of the param {id}"
                ));
                return None;
            }
        },
        None => {
            if let Some(owner) = KNOWN_OBJECTS.iter().find(|spec| {
                id.strip_prefix(spec.prefix)
                    .is_some_and(|rest| rest.starts_with('.'))
            }) {
                errors.push(format!(
                    "root {id} already lives under the object {}: declare its leading segment as object_base, or keep it a plain param",
                    owner.name
                ));
                valid = false;
            }
            (id, None)
        }
    };
    valid.then_some(Plan {
        root,
        rest,
        base,
        objects,
    })
}

/// The variation of `plan.root` for `spec`.
fn variation(plan: &Plan, spec: &ObjectSpec, ids: &HashMap<&str, String>) -> RawParam {
    let root = plan.root;
    let default = match root
        .object_defaults
        .as_ref()
        .and_then(|defaults| defaults.get(spec.name))
    {
        Some(default) => default.clone(),
        None => format!("{{{}}}", root.id),
    };
    let consumers = match root
        .object_consumers
        .as_ref()
        .and_then(|consumers| consumers.get(spec.name))
    {
        Some(consumers) => consumers.clone(),
        None => spec.consumers.iter().map(|s| s.to_string()).collect(),
    };
    let aliases = root
        .object_aliases
        .as_ref()
        .and_then(|aliases| aliases.get(spec.name))
        .cloned()
        .unwrap_or_default();
    RawParam {
        id: plan.variation_id(spec),
        kind: root.kind.clone(),
        default,
        min: root.min,
        max: root.max,
        step: root.step,
        unit: root.unit.clone(),
        level: root.level.clone(),
        document: root.document.clone(),
        label: root.label.clone(),
        description: root.description.clone(),
        value_type: root.value_type.clone(),
        widget: root.widget.clone(),
        aliases,
        consumers,
        derived: root.derived,
        status: root.status.clone(),
        unused: root.unused.clone(),
        values: root.values.clone(),
        value_labels: root.value_labels.clone(),
        references: root.references.clone(),
        when: root.when.as_ref().map(|when| map_when(when, ids)),
        // A variation is not a foundation to point an Effect at: only the root is.
        reference: false,
        effect_kind: None,
        applies_to: root.applies_to.clone(),
        value_descriptions: root.value_descriptions.clone(),
        search_terms: root.search_terms.clone(),
        keywords: root.keywords.clone(),
        generated_from: Some(root.id.clone()),
        object: Some(spec.name.to_string()),
        ..RawParam::default()
    }
}

/// `id` as seen from the object: the variation of `id` when it has one, `id` itself otherwise.
fn ids_of(id: &str, ids: &HashMap<&str, String>) -> String {
    ids.get(id).cloned().unwrap_or_else(|| id.to_string())
}

/// A `when` expression with its leading id mapped to the object's variation of it, if it has one
/// (`when = "modules.x.mode in [a, b]"` reads `bar.modules.x.mode` in the Bar's variation).
fn map_when(expr: &str, ids: &HashMap<&str, String>) -> String {
    let body = expr
        .trim_start()
        .strip_prefix('!')
        .unwrap_or(expr.trim_start());
    let body = body.trim_start();
    let offset = expr.len() - body.len();
    let id_len = body.find(char::is_whitespace).unwrap_or(body.len());
    match ids.get(&body[..id_len]) {
        Some(mapped) => format!("{}{mapped}{}", &expr[..offset], &body[id_len..]),
        None => expr.to_string(),
    }
}

/// A base parameter whose per-type variations are to be generated.
struct TypePlan<'a> {
    root: &'a RawParam,
    /// The part of the base id after `modules.common.` (`chip.background.color`).
    rest: &'a str,
    types: Vec<&'static str>,
}

impl TypePlan<'_> {
    fn variation_id(&self, module_type: &str) -> String {
        format!("modules.{module_type}.{}", self.rest)
    }
}

/// Validates every `types` declaration and appends the per-type variations (and the nodes between
/// the type and the parameter) after the declared ones.
fn expand_types(nodes: &mut Vec<RawNode>, params: &mut Vec<RawParam>, errors: &mut Vec<String>) {
    let declared_params: HashSet<String> = params.iter().map(|p| p.id.clone()).collect();
    let declared_nodes: HashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();

    let mut plans: Vec<TypePlan> = Vec::new();
    for root in params.iter() {
        if let Some(plan) = type_plan_for(root, errors) {
            plans.push(plan);
        }
    }

    // Every type a plan names must have its own `modules.<type>` node to hang the part from.
    let mut missing_type_nodes: HashSet<&str> = HashSet::new();
    for plan in &plans {
        for module_type in &plan.types {
            let node = format!("modules.{module_type}");
            if !declared_nodes.contains(&node) && missing_type_nodes.insert(module_type) {
                errors.push(format!(
                    "module type {module_type} has no node {node} to generate its variations under (param {})",
                    plan.root.id
                ));
            }
        }
    }

    // Pass 1: the id of every variation, and the collisions with the declared or already
    // generated ids.
    let mut generated: HashMap<String, String> = HashMap::new();
    let mut by_type: HashMap<&str, HashMap<&str, String>> = HashMap::new();
    for plan in &plans {
        for module_type in &plan.types {
            let id = plan.variation_id(module_type);
            let from = format!("variation of {} for {module_type}", plan.root.id);
            if declared_params.contains(&id) {
                errors.push(format!(
                    "generated id {id} ({from}) collides with the declared parameter {id}: declare it once, as the variation of the base or by hand"
                ));
            } else if declared_nodes.contains(&id) {
                errors.push(format!(
                    "generated id {id} ({from}) collides with the declared node {id}"
                ));
            } else if let Some(previous) = generated.insert(id.clone(), from) {
                errors.push(format!(
                    "generated id {id} is produced twice: {previous}, and {}",
                    plan.root.id
                ));
            }
            by_type
                .entry(module_type)
                .or_default()
                .insert(plan.root.id.as_str(), id);
        }
    }

    // Pass 2: the variations, and the intermediate nodes they hang from.
    let declared_node_by_id: HashMap<&str, &RawNode> =
        nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut new_params: Vec<RawParam> = Vec::new();
    let mut new_nodes: Vec<RawNode> = Vec::new();
    let mut new_node_ids: HashSet<String> = HashSet::new();
    for plan in &plans {
        for module_type in &plan.types {
            let ids = &by_type[module_type];
            new_params.push(type_variation(plan, module_type, ids));

            let segments: Vec<&str> = plan.rest.split('.').collect();
            for depth in 1..segments.len() {
                let rest_prefix = segments[..depth].join(".");
                let node_id = format!("modules.{module_type}.{rest_prefix}");
                if declared_nodes.contains(&node_id) || new_node_ids.contains(&node_id) {
                    continue;
                }
                let root_node_id = format!("modules.{COMMON_SEGMENT}.{rest_prefix}");
                let Some(root_node) = declared_node_by_id.get(root_node_id.as_str()) else {
                    errors.push(format!(
                        "variation {} of {} has no root: the node {root_node_id} to generate {node_id} from is not declared",
                        plan.variation_id(module_type),
                        plan.root.id
                    ));
                    continue;
                };
                new_node_ids.insert(node_id.clone());
                new_nodes.push(RawNode {
                    id: node_id,
                    label: root_node.label.clone(),
                    facet: root_node.facet.clone(),
                    link: Some(root_node_id),
                    toggle: root_node.toggle.as_ref().map(|toggle| ids_of(toggle, ids)),
                    compose: root_node.compose.clone(),
                    when: root_node.when.as_ref().map(|when| map_when(when, ids)),
                    // The short list of the base, on the ids of this type (the object axis keeps none:
                    // a Bar or Dock variation of a node has its own list, declared by hand).
                    summary: root_node.summary.iter().map(|id| ids_of(id, ids)).collect(),
                    search_terms: root_node.search_terms.clone(),
                    generated_from: Some(root_node.id.clone()),
                    module_type: Some((*module_type).to_string()),
                    ..RawNode::default()
                });
            }
        }
    }
    params.extend(new_params);
    nodes.extend(new_nodes);
}

/// Checks one param's `types`; the plan to generate its variations, when it is valid.
fn type_plan_for<'a>(root: &'a RawParam, errors: &mut Vec<String>) -> Option<TypePlan<'a>> {
    let id = root.id.as_str();
    let names = root.types.as_ref()?;
    if root.objects.is_some() {
        // Reported by `plan_for`, which sees the same param.
        return None;
    }
    let mut valid = true;
    for (field, declared) in [
        ("object_base", root.object_base.is_some()),
        ("object_defaults", root.object_defaults.is_some()),
        ("object_aliases", root.object_aliases.is_some()),
        ("object_consumers", root.object_consumers.is_some()),
    ] {
        if declared {
            errors.push(format!("{field} declared with types (param {id})"));
            valid = false;
        }
    }
    if names.is_empty() {
        errors.push(format!("types is empty (param {id})"));
        valid = false;
    }
    if root.document != "theme" {
        errors.push(format!(
            "types declared on a document other than theme (param {id})"
        ));
        valid = false;
    }
    let rest = id
        .strip_prefix("modules.")
        .and_then(|rest| rest.strip_prefix(COMMON_SEGMENT))
        .and_then(|rest| rest.strip_prefix('.'))
        .filter(|rest| !rest.is_empty());
    if rest.is_none() {
        errors.push(format!(
            "types declared on a param outside the base modules.{COMMON_SEGMENT}.<...> (param {id})"
        ));
        valid = false;
    }
    let mut types: Vec<&'static str> = Vec::new();
    for name in names {
        if name == COMMON_SEGMENT {
            errors.push(format!(
                "{COMMON_SEGMENT:?} is the reserved base, not a module type, in types (param {id})"
            ));
            valid = false;
        } else if let Some(known) = KNOWN_MODULE_TYPES.iter().find(|known| *known == name) {
            if types.contains(known) {
                errors.push(format!("type {name} listed twice (param {id})"));
                valid = false;
            } else {
                types.push(known);
            }
        } else {
            errors.push(format!(
                "unknown module type {name:?} in types (param {id}); known types: {}",
                KNOWN_MODULE_TYPES.join(", ")
            ));
            valid = false;
        }
    }
    valid.then(|| TypePlan {
        root,
        rest: rest.expect("checked above"),
        types,
    })
}

/// The variation of the base `plan.root` for `module_type`: the same presentation, the default an
/// alias of the base.
fn type_variation(plan: &TypePlan, module_type: &str, ids: &HashMap<&str, String>) -> RawParam {
    let root = plan.root;
    RawParam {
        id: plan.variation_id(module_type),
        kind: root.kind.clone(),
        default: format!("{{{}}}", root.id),
        min: root.min,
        max: root.max,
        step: root.step,
        unit: root.unit.clone(),
        level: root.level.clone(),
        document: root.document.clone(),
        label: root.label.clone(),
        description: root.description.clone(),
        value_type: root.value_type.clone(),
        widget: root.widget.clone(),
        // Former names stay on the base: a document key migrates to the base, never to a type.
        aliases: Vec::new(),
        consumers: root.consumers.clone(),
        derived: root.derived,
        status: root.status.clone(),
        unused: root.unused.clone(),
        values: root.values.clone(),
        value_labels: root.value_labels.clone(),
        references: root.references.clone(),
        when: root.when.as_ref().map(|when| map_when(when, ids)),
        reference: false,
        effect_kind: None,
        applies_to: root.applies_to.clone(),
        value_descriptions: root.value_descriptions.clone(),
        search_terms: root.search_terms.clone(),
        generated_from: Some(root.id.clone()),
        module_type: Some(module_type.to_string()),
        ..RawParam::default()
    }
}
