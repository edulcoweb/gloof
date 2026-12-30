//! Comparison of the configuration draft with its baseline, and per-entry restoration.
//!
//! Each modified path is attributed to a sidebar entry:
//!
//! - `surface[<name>]`: Status bars or Docks depending on the instance `type` (an instance of
//!   another type, or without a type, goes back to Advanced);
//! - `defaults.bar.*` and `defaults.dock.*`: Status bars and Docks (their "Defaults" entry);
//! - `defaults.modules.*`: Module defaults;
//! - `launcher.*`: Launcher (the `[launcher]` table);
//! - everything else: Advanced.
//!
//! Instances are compared by `name` (their canonical identity), not by position:
//! deleting an instance does not shift all the following ones into as many changes. A zone
//! (`left`, `center`, `right`) that differs counts as a single change.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::change_lines::{lookup, segments};
use crate::cost::Entry;

/// A modified configuration path and the entry it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigChange {
    /// A readable path: `hide_taskbar`, `surface[main].height`, `defaults.modules.clock.format`.
    pub path: String,
    pub entry: Entry,
}

pub(crate) const ZONES: [&str; 3] = ["start", "center", "end"];

/// The root table of the Launcher in the configuration document.
const LAUNCHER_KEY: &str = "launcher";

#[derive(Clone, Copy, PartialEq, Eq)]
enum SurfaceKind {
    Bar,
    Dock,
    Other,
}

impl SurfaceKind {
    fn of(surface: &Value) -> Self {
        match surface.get("type").and_then(Value::as_str) {
            Some("bar") => Self::Bar,
            Some("dock") => Self::Dock,
            _ => Self::Other,
        }
    }

    fn entry(self) -> Entry {
        match self {
            Self::Bar => Entry::StatusBars,
            Self::Dock => Entry::Docks,
            Self::Other => Entry::Advanced,
        }
    }

    fn defaults_key(self) -> Option<&'static str> {
        match self {
            Self::Bar => Some("bar"),
            Self::Dock => Some("dock"),
            Self::Other => None,
        }
    }
}

fn surface_name(surface: &Value) -> Option<&str> {
    surface.get("name").and_then(Value::as_str)
}

fn union_keys<'a>(left: &'a Map<String, Value>, right: &'a Map<String, Value>) -> Vec<&'a String> {
    let mut keys: Vec<&String> = left.keys().collect();
    keys.extend(right.keys().filter(|key| !left.contains_key(*key)));
    keys
}

/// The leaf-to-leaf differences of two subtrees: two objects are compared key by key, and so is an
/// object against nothing, so that the first default of a type is told by its key. The rest
/// (scalar, list, addition, removal, type change, an empty object) is a change at this path.
fn diff_tree(
    path: &str,
    baseline: Option<&Value>,
    draft: Option<&Value>,
    entry: Entry,
    out: &mut Vec<ConfigChange>,
) {
    if baseline == draft {
        return;
    }
    let empty = Map::new();
    let tables = match (baseline, draft) {
        (Some(Value::Object(left)), Some(Value::Object(right))) => Some((left, right)),
        (None, Some(Value::Object(right))) if !right.is_empty() => Some((&empty, right)),
        (Some(Value::Object(left)), None) if !left.is_empty() => Some((left, &empty)),
        _ => None,
    };
    if let Some((left, right)) = tables {
        for key in union_keys(left, right) {
            diff_tree(
                &format!("{path}.{key}"),
                left.get(key),
                right.get(key),
                entry,
                out,
            );
        }
        return;
    }
    out.push(ConfigChange {
        path: path.to_owned(),
        entry,
    });
}

fn diff_surface_fields(name: &str, baseline: &Value, draft: &Value, out: &mut Vec<ConfigChange>) {
    let entry = SurfaceKind::of(draft).entry();
    let path = format!("surface[{name}]");
    let (Some(left), Some(right)) = (baseline.as_object(), draft.as_object()) else {
        out.push(ConfigChange { path, entry });
        return;
    };
    for key in union_keys(left, right) {
        let (before, after) = (left.get(key), right.get(key));
        if before == after {
            continue;
        }
        if ZONES.contains(&key.as_str()) {
            out.push(ConfigChange {
                path: format!("{path}.{key}"),
                entry,
            });
        } else {
            diff_tree(&format!("{path}.{key}"), before, after, entry, out);
        }
    }
}

fn surfaces_of(value: Option<&Value>) -> Option<&[Value]> {
    match value {
        None => Some(&[]),
        Some(Value::Array(list)) => Some(list),
        Some(_) => None,
    }
}

fn diff_surfaces(baseline: Option<&Value>, draft: Option<&Value>, out: &mut Vec<ConfigChange>) {
    let (Some(before), Some(after)) = (surfaces_of(baseline), surfaces_of(draft)) else {
        out.push(ConfigChange {
            path: "surface".to_owned(),
            entry: Entry::Advanced,
        });
        return;
    };
    for (index, surface) in after.iter().enumerate() {
        let Some(name) = surface_name(surface) else {
            // Without identity, the only possible comparison is positional.
            if before.get(index) != Some(surface) {
                out.push(ConfigChange {
                    path: format!("surface[#{index}]"),
                    entry: SurfaceKind::of(surface).entry(),
                });
            }
            continue;
        };
        match before
            .iter()
            .find(|candidate| surface_name(candidate) == Some(name))
        {
            None => out.push(ConfigChange {
                path: format!("surface[{name}]"),
                entry: SurfaceKind::of(surface).entry(),
            }),
            Some(previous) => diff_surface_fields(name, previous, surface, out),
        }
    }
    for previous in before {
        let Some(name) = surface_name(previous) else {
            continue;
        };
        if !after
            .iter()
            .any(|candidate| surface_name(candidate) == Some(name))
        {
            out.push(ConfigChange {
                path: format!("surface[{name}]"),
                entry: SurfaceKind::of(previous).entry(),
            });
        }
    }
    // The relative order of instances of the same type (excluding additions and removals).
    for kind in [SurfaceKind::Bar, SurfaceKind::Dock, SurfaceKind::Other] {
        let common_names = |list: &[Value], other: &[Value]| -> Vec<String> {
            list.iter()
                .filter(|surface| SurfaceKind::of(surface) == kind)
                .filter_map(surface_name)
                .filter(|name| {
                    other
                        .iter()
                        .any(|candidate| surface_name(candidate) == Some(*name))
                })
                .map(str::to_owned)
                .collect()
        };
        if common_names(before, after) != common_names(after, before) {
            out.push(ConfigChange {
                path: "surface[order]".to_owned(),
                entry: kind.entry(),
            });
        }
    }
}

fn as_map<'a>(
    value: Option<&'a Value>,
    empty: &'a Map<String, Value>,
) -> Option<&'a Map<String, Value>> {
    match value {
        None => Some(empty),
        Some(Value::Object(map)) => Some(map),
        Some(_) => None,
    }
}

fn diff_defaults(baseline: Option<&Value>, draft: Option<&Value>, out: &mut Vec<ConfigChange>) {
    let empty = Map::new();
    let (Some(left), Some(right)) = (as_map(baseline, &empty), as_map(draft, &empty)) else {
        out.push(ConfigChange {
            path: "defaults".to_owned(),
            entry: Entry::Advanced,
        });
        return;
    };
    for key in union_keys(left, right) {
        let entry = match key.as_str() {
            "bar" => Entry::StatusBars,
            "dock" => Entry::Docks,
            "modules" => Entry::ModuleDefaults,
            _ => Entry::Advanced,
        };
        diff_tree(
            &format!("defaults.{key}"),
            left.get(key),
            right.get(key),
            entry,
            out,
        );
    }
}

/// The configuration paths modified between `baseline` and `draft`, each attributed to an
/// entry. Empty if and only if the two documents are equal.
pub fn diff(baseline: &Value, draft: &Value) -> Vec<ConfigChange> {
    let mut out = Vec::new();
    if baseline == draft {
        return out;
    }
    if let (Value::Object(left), Value::Object(right)) = (baseline, draft) {
        for key in union_keys(left, right) {
            let (before, after) = (left.get(key), right.get(key));
            if before == after {
                continue;
            }
            match key.as_str() {
                "surface" => diff_surfaces(before, after, &mut out),
                "defaults" => diff_defaults(before, after, &mut out),
                // A missing table reads as an empty one, so enabling the Launcher counts one change
                // per key and not one for the whole table.
                LAUNCHER_KEY => {
                    let empty = Value::Object(Map::new());
                    diff_tree(
                        key,
                        before.or(Some(&empty)),
                        after.or(Some(&empty)),
                        Entry::Launcher,
                        &mut out,
                    );
                }
                _ => diff_tree(key, before, after, Entry::Advanced, &mut out),
            }
        }
    }
    if out.is_empty() {
        // A difference that the fine comparison does not see (for example `defaults: {}` versus
        // an absent key) remains a change: the draft is modified.
        out.push(ConfigChange {
            path: "$".to_owned(),
            entry: Entry::Advanced,
        });
    }
    out
}

fn set_or_remove(target: &mut Map<String, Value>, key: &str, value: Option<&Value>) {
    match value {
        Some(value) => {
            target.insert(key.to_owned(), value.clone());
        }
        None => {
            target.remove(key);
        }
    }
}

/// Removes a `defaults` object that became empty when the baseline had none.
fn prune_empty_defaults(baseline: &Value, root: &mut Map<String, Value>) {
    let empty = root
        .get("defaults")
        .and_then(Value::as_object)
        .is_some_and(Map::is_empty);
    if empty && baseline.get("defaults").is_none() {
        root.remove("defaults");
    }
}

fn restore_defaults_key(baseline: &Value, root: &mut Map<String, Value>, key: &str) {
    let before = baseline
        .get("defaults")
        .and_then(|defaults| defaults.get(key));
    if before.is_none() && !root.contains_key("defaults") {
        return;
    }
    let defaults = root
        .entry("defaults".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(defaults) = defaults.as_object_mut() {
        set_or_remove(defaults, key, before);
    }
    prune_empty_defaults(baseline, root);
}

fn restore_surfaces(baseline: &Value, root: &mut Map<String, Value>, kind: SurfaceKind) {
    let before = baseline
        .get("surface")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let after = root
        .get("surface")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut result: Vec<Value> = Vec::new();
    for surface in &after {
        if SurfaceKind::of(surface) != kind {
            result.push(surface.clone());
            continue;
        }
        match surface_name(surface)
            .and_then(|name| before.iter().find(|b| surface_name(b) == Some(name)))
        {
            Some(previous) => result.push(previous.clone()),
            // Without identity, nothing allows finding it in the baseline: it is kept.
            None if surface_name(surface).is_none() => result.push(surface.clone()),
            // Added since the baseline: undone.
            None => {}
        }
    }
    for (index, previous) in before.iter().enumerate() {
        let removed = SurfaceKind::of(previous) == kind
            && surface_name(previous).is_some_and(|name| {
                !after
                    .iter()
                    .any(|candidate| surface_name(candidate) == Some(name))
            });
        if removed {
            result.insert(index.min(result.len()), previous.clone());
        }
    }
    if result.is_empty() && baseline.get("surface").is_none() {
        root.remove("surface");
    } else {
        root.insert("surface".to_owned(), Value::Array(result));
    }
}

/// Restores in `draft` the subtree of an entry from `baseline` (per-section Discard,
/// )The other entries keep their changes. No effect for Theme and Effects,
/// which are not pieces of the configuration.
pub fn restore_entry(baseline: &Value, draft: &mut Value, entry: Entry) {
    let Some(root) = draft.as_object_mut() else {
        if entry.is_config() {
            *draft = baseline.clone();
        }
        return;
    };
    match entry {
        Entry::Theme | Entry::Effects => {}
        Entry::ModuleDefaults => restore_defaults_key(baseline, root, "modules"),
        Entry::Launcher => set_or_remove(root, LAUNCHER_KEY, baseline.get(LAUNCHER_KEY)),
        Entry::StatusBars | Entry::Docks => {
            let kind = if entry == Entry::StatusBars {
                SurfaceKind::Bar
            } else {
                SurfaceKind::Dock
            };
            if let Some(key) = kind.defaults_key() {
                restore_defaults_key(baseline, root, key);
            }
            restore_surfaces(baseline, root, kind);
        }
        Entry::Advanced => restore_advanced(baseline, root),
    }
}

fn restore_advanced(baseline: &Value, root: &mut Map<String, Value>) {
    let before = baseline.as_object();
    let keys: Vec<String> = root
        .keys()
        .chain(before.into_iter().flat_map(Map::keys))
        .filter(|key| !matches!(key.as_str(), "surface" | "defaults" | LAUNCHER_KEY))
        .cloned()
        .collect();
    for key in keys {
        set_or_remove(root, &key, before.and_then(|before| before.get(&key)));
    }
    let default_keys: Vec<String> = root
        .get("defaults")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::keys)
        .chain(
            baseline
                .get("defaults")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(Map::keys),
        )
        .filter(|key| !matches!(key.as_str(), "bar" | "dock" | "modules"))
        .cloned()
        .collect();
    for key in default_keys {
        restore_defaults_key(baseline, root, &key);
    }
    restore_surfaces(baseline, root, SurfaceKind::Other);
    // A `defaults: {}` versus an absent key: the baseline prevails.
    let is_blank = |defaults: Option<&Value>| {
        defaults.is_none_or(|defaults| defaults.as_object().is_some_and(Map::is_empty))
    };
    if is_blank(root.get("defaults")) && is_blank(baseline.get("defaults")) {
        set_or_remove(root, "defaults", baseline.get("defaults"));
    }
}

// ---------------------------------------------------------------------------------------------
// Partial application: the baseline plus some of the changes (the recap of the single Save)
// ---------------------------------------------------------------------------------------------

/// Merges two lists of keyed elements: `base` plus the changes of `draft` whose key `kept` accepts.
///
/// A kept key present on both sides takes the draft element, a kept key only in `base` goes away,
/// a kept key only in `draft` comes in after the nearest preceding draft element that is there (at
/// the start otherwise). With `order`, the elements that exist in `draft` follow its order, in
/// the places they already occupy. With everything kept the result is `draft`.
pub(crate) fn merge_keyed(
    base: Vec<(String, Value)>,
    draft: &[(String, Value)],
    kept: &dyn Fn(&str) -> bool,
    order: bool,
) -> Vec<Value> {
    let mut result = base;
    let keys: Vec<String> = result.iter().map(|(key, _)| key.clone()).collect();
    for key in keys {
        if !kept(&key) {
            continue;
        }
        let Some(at) = result.iter().position(|(candidate, _)| *candidate == key) else {
            continue;
        };
        match draft.iter().find(|(candidate, _)| *candidate == key) {
            Some((_, value)) => result[at].1 = value.clone(),
            None => {
                result.remove(at);
            }
        }
    }
    for (index, (key, value)) in draft.iter().enumerate() {
        if !kept(key) || result.iter().any(|(candidate, _)| candidate == key) {
            continue;
        }
        let at = draft[..index]
            .iter()
            .rev()
            .find_map(|(previous, _)| {
                result
                    .iter()
                    .position(|(candidate, _)| candidate == previous)
            })
            .map_or(0, |position| position + 1);
        result.insert(at, (key.clone(), value.clone()));
    }
    if order {
        let rank = |key: &str| draft.iter().position(|(candidate, _)| candidate == key);
        let slots: Vec<usize> = (0..result.len())
            .filter(|&index| rank(&result[index].0).is_some())
            .collect();
        let mut elements: Vec<(String, Value)> =
            slots.iter().map(|&slot| result[slot].clone()).collect();
        elements.sort_by_key(|(key, _)| rank(key));
        for (slot, element) in slots.into_iter().zip(elements) {
            result[slot] = element;
        }
    }
    result.into_iter().map(|(_, value)| value).collect()
}

/// Keys of the surfaces of a document: the name, or `#<position>` without one.
fn keyed_surfaces(config: &Value) -> Vec<(String, Value)> {
    config
        .get("surface")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, surface)| {
            let key = surface_name(surface).map_or_else(|| format!("#{index}"), str::to_owned);
            (key, surface.clone())
        })
        .collect()
}

/// Sets (`Some`) or removes (`None`) the value at `parts` of `node`, creating the tables on the way.
/// `draft` is the same node in the draft: a table that ends up empty is removed unless the draft
/// has it too, so that applying every change gives the draft back.
fn assign_path(node: &mut Value, draft: Option<&Value>, parts: &[String], target: Option<&Value>) {
    if !node.is_object() {
        *node = Value::Object(Map::new());
    }
    let Some(map) = node.as_object_mut() else {
        return;
    };
    if parts.len() >= 3 && parts[0] == "surface" {
        let name = parts[1].as_str();
        let draft_surface = draft
            .and_then(|draft| draft.get("surface"))
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter()
                    .find(|surface| surface_name(surface) == Some(name))
            });
        let surface = map
            .get_mut("surface")
            .and_then(Value::as_array_mut)
            .and_then(|list| {
                list.iter_mut()
                    .find(|surface| surface_name(surface) == Some(name))
            });
        if let Some(surface) = surface {
            assign_path(surface, draft_surface, &parts[2..], target);
        }
        return;
    }
    let key = parts[0].as_str();
    if parts.len() == 1 {
        match target {
            Some(value) => {
                map.insert(key.to_owned(), value.clone());
            }
            None => {
                map.remove(key);
            }
        }
        return;
    }
    let child = map
        .entry(key.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let draft_child = draft.and_then(|draft| draft.get(key));
    assign_path(child, draft_child, &parts[1..], target);
    if child.as_object().is_some_and(Map::is_empty) && draft_child.is_none() {
        map.remove(key);
    }
}

/// The baseline plus the changes at `paths` (the paths [`diff`] reports): what the configuration
/// is once only those are saved. Every path applied gives `draft`; none gives `baseline`.
///
/// A whole instance (`surface[name]`) comes or goes, the relative order of the instances
/// (`surface[order]`) follows the draft, a zone (`surface[name].center`) is replaced as a block
/// and any other path is set or removed where it stands. The modules of a zone that only gained
/// or lost some go through [`apply_zone_subset`] instead.
pub fn apply_paths(baseline: &Value, draft: &Value, paths: &[String]) -> Value {
    if paths.is_empty() {
        return baseline.clone();
    }
    // The undetected difference stands alone (see `diff`): it is the whole draft.
    if paths.iter().any(|path| path == "$") {
        return draft.clone();
    }
    let mut result = baseline.clone();
    let mut whole: BTreeSet<String> = BTreeSet::new();
    let mut order = false;
    let mut leaves: Vec<&String> = Vec::new();
    for path in paths {
        match segments(path).as_slice() {
            [root, key] if root == "surface" && key == "order" => order = true,
            [root, key] if root == "surface" => {
                whole.insert(key.clone());
            }
            _ => leaves.push(path),
        }
    }
    if !whole.is_empty() || order {
        let merged = merge_keyed(
            keyed_surfaces(baseline),
            &keyed_surfaces(draft),
            &|key| whole.contains(key),
            order,
        );
        if let Some(root) = result.as_object_mut() {
            if merged.is_empty() && draft.get("surface").is_none() {
                root.remove("surface");
            } else {
                root.insert("surface".to_owned(), Value::Array(merged));
            }
        }
    }
    for path in leaves {
        let parts = segments(path);
        if !parts.is_empty() {
            assign_path(&mut result, Some(draft), &parts, lookup(draft, path));
        }
    }
    result
}

/// How a zone went from `before` to `after`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ZoneDelta {
    /// `after` is `before` with modules inserted: their positions in `after`.
    Added(Vec<usize>),
    /// `after` is `before` without some modules: their positions in `before`.
    Removed(Vec<usize>),
    /// Reordered, replaced, or modules added and removed at once.
    Other,
}

/// The positions of `long` that are not part of `short`, when `short` is a subsequence of it.
fn extras(long: &[Value], short: &[Value]) -> Option<Vec<usize>> {
    let mut extra = Vec::new();
    let mut matched = 0;
    for (index, module) in long.iter().enumerate() {
        if short.get(matched) == Some(module) {
            matched += 1;
        } else {
            extra.push(index);
        }
    }
    (matched == short.len()).then_some(extra)
}

pub(crate) fn zone_delta(before: &[Value], after: &[Value]) -> ZoneDelta {
    if after.len() > before.len() {
        if let Some(extra) = extras(after, before) {
            return ZoneDelta::Added(extra);
        }
    } else if after.len() < before.len()
        && let Some(extra) = extras(before, after)
    {
        return ZoneDelta::Removed(extra);
    }
    ZoneDelta::Other
}

/// The identity of the module at `positions[at]` of `list`: its declaration as text
/// (`"clock"`, `{"type":"clock",…}`) and how many equal ones precede it among `positions`.
pub(crate) fn module_identity(list: &[Value], positions: &[usize], at: usize) -> (String, usize) {
    let module = &list[positions[at]];
    let nth = positions[..at]
        .iter()
        .filter(|&&position| list[position] == *module)
        .count();
    (module.to_string(), nth)
}

/// The zone array of a surface: empty when the zone is absent, `None` when it is not a list.
pub(crate) fn zone_values(config: &Value, surface: &str, zone: &str) -> Option<Vec<Value>> {
    match lookup(config, &format!("surface[{surface}]")).and_then(|surface| surface.get(zone)) {
        None => Some(Vec::new()),
        Some(Value::Array(list)) => Some(list.clone()),
        Some(_) => None,
    }
}

/// Puts into `result` the zone `zone` of `surface` as it is with only the module changes that
/// `kept(declaration, nth)` accepts: the baseline zone plus the modules that were added and kept,
/// or minus the ones that were removed and kept. A zone that did not only gain or lose modules is
/// left alone (it is one change, applied by its path).
pub(crate) fn apply_zone_subset(
    result: &mut Value,
    baseline: &Value,
    draft: &Value,
    surface: &str,
    zone: &str,
    kept: &dyn Fn(&str, usize) -> bool,
) {
    let (Some(before), Some(after)) = (
        zone_values(baseline, surface, zone),
        zone_values(draft, surface, zone),
    ) else {
        return;
    };
    let list = match zone_delta(&before, &after) {
        ZoneDelta::Added(positions) => {
            let skipped: BTreeSet<usize> = (0..positions.len())
                .filter(|&at| {
                    let (decl, nth) = module_identity(&after, &positions, at);
                    !kept(&decl, nth)
                })
                .map(|at| positions[at])
                .collect();
            after
                .iter()
                .enumerate()
                .filter(|(index, _)| !skipped.contains(index))
                .map(|(_, module)| module.clone())
                .collect::<Vec<_>>()
        }
        ZoneDelta::Removed(positions) => {
            let gone: BTreeSet<usize> = (0..positions.len())
                .filter(|&at| {
                    let (decl, nth) = module_identity(&before, &positions, at);
                    kept(&decl, nth)
                })
                .map(|at| positions[at])
                .collect();
            before
                .iter()
                .enumerate()
                .filter(|(index, _)| !gone.contains(index))
                .map(|(_, module)| module.clone())
                .collect::<Vec<_>>()
        }
        ZoneDelta::Other => return,
    };
    let has_zone = |config: &Value| {
        lookup(config, &format!("surface[{surface}]"))
            .is_some_and(|instance| instance.get(zone).is_some())
    };
    let keep_key = has_zone(baseline) && has_zone(draft);
    let Some(instance) = result
        .get_mut("surface")
        .and_then(Value::as_array_mut)
        .and_then(|list| {
            list.iter_mut()
                .find(|item| surface_name(item) == Some(surface))
        })
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    if list.is_empty() && !keep_key {
        instance.remove(zone);
    } else {
        instance.insert(zone.to_owned(), Value::Array(list));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn paths(baseline: &Value, draft: &Value) -> Vec<String> {
        let mut paths: Vec<String> = diff(baseline, draft)
            .into_iter()
            .map(|change| change.path)
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    fn baseline() -> Value {
        json!({
            "hide_taskbar": true,
            "defaults": { "dock": { "thickness": 60 }, "modules": { "cpu": { "click": "a" } } },
            "launcher": { "width": 560 },
            "surface": [
                { "type": "bar", "name": "top", "thickness": 30, "start": ["cpu"], "center": [] },
                { "type": "dock", "name": "main", "center": ["applications"] },
                { "type": "dock", "name": "side", "center": [] },
            ],
        })
    }

    /// Drafts that exercise additions, removals, reordering and nested tables.
    fn drafts() -> Vec<Value> {
        let mut out = Vec::new();
        let mut draft = baseline();
        draft["surface"][0]["thickness"] = json!(40);
        draft["hide_taskbar"] = json!(false);
        draft["defaults"]["dock"]["thickness"] = json!(72);
        draft["defaults"]["modules"]["cpu"]["click"] = json!("b");
        draft["launcher"]["width"] = json!(700);
        out.push(draft);

        let mut draft = baseline();
        draft["surface"].as_array_mut().unwrap().remove(1);
        draft["surface"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "dock", "name": "new", "edge": "left" }));
        out.push(draft);

        let mut draft = baseline();
        draft["surface"].as_array_mut().unwrap().swap(1, 2);
        draft["surface"][0]["start"] = json!(["cpu", "ram"]);
        draft["surface"][0]["center"] = json!(["net"]);
        out.push(draft);

        // Everything removed: the tables and keys go with their last value.
        let mut draft = baseline();
        draft.as_object_mut().unwrap().remove("launcher");
        draft.as_object_mut().unwrap().remove("defaults");
        draft["surface"][0]
            .as_object_mut()
            .unwrap()
            .remove("thickness");
        out.push(draft);

        // Brand new tables and a new instance in the middle.
        let mut draft = baseline();
        draft["defaults"]["bar"] = json!({ "thickness": 44 });
        draft["extra"] = json!({ "key": 1 });
        draft["surface"]
            .as_array_mut()
            .unwrap()
            .insert(1, json!({ "type": "bar", "name": "mid" }));
        out.push(draft);
        out
    }

    #[test]
    fn every_path_applied_is_the_draft_and_none_is_the_baseline() {
        let baseline = baseline();
        for draft in drafts() {
            let all = paths(&baseline, &draft);
            assert_eq!(apply_paths(&baseline, &draft, &all), draft, "{all:?}");
            assert_eq!(apply_paths(&baseline, &draft, &[]), baseline);
        }
    }

    #[test]
    fn each_path_alone_moves_toward_the_draft_and_leaves_the_others() {
        let baseline = baseline();
        for draft in drafts() {
            let all = paths(&baseline, &draft);
            for path in &all {
                let one = apply_paths(&baseline, &draft, std::slice::from_ref(path));
                assert_ne!(one, baseline, "{path} changes something");
                let rest = paths(&one, &draft);
                assert_eq!(rest.len(), all.len() - 1, "{path}: {rest:?} of {all:?}");
                assert!(!rest.contains(path), "{path}");
            }
        }
    }

    #[test]
    fn leaving_out_any_one_path_leaves_exactly_that_change() {
        let baseline = baseline();
        for draft in drafts() {
            let all = paths(&baseline, &draft);
            for left_out in &all {
                let kept: Vec<String> = all.iter().filter(|p| *p != left_out).cloned().collect();
                let partial = apply_paths(&baseline, &draft, &kept);
                assert_eq!(
                    paths(&partial, &draft),
                    std::slice::from_ref(left_out),
                    "{left_out}"
                );
            }
        }
    }

    #[test]
    fn a_new_instance_comes_in_after_its_neighbour() {
        let baseline = baseline();
        let mut draft = baseline.clone();
        draft["surface"]
            .as_array_mut()
            .unwrap()
            .insert(2, json!({ "type": "dock", "name": "between" }));
        let one = apply_paths(&baseline, &draft, &["surface[between]".to_owned()]);
        assert_eq!(one, draft);
    }

    #[test]
    fn the_undetected_difference_is_the_whole_draft() {
        let baseline = json!({ "hide_taskbar": true });
        let draft = json!({ "hide_taskbar": true, "defaults": {} });
        assert_eq!(paths(&baseline, &draft), ["$"]);
        assert_eq!(apply_paths(&baseline, &draft, &["$".to_owned()]), draft);
    }

    #[test]
    fn zones_gain_and_lose_modules() {
        let list = |items: &[&str]| -> Vec<Value> { items.iter().map(|i| json!(i)).collect() };
        assert_eq!(
            zone_delta(&list(&["a"]), &list(&["a", "b"])),
            ZoneDelta::Added(vec![1])
        );
        assert_eq!(
            zone_delta(&list(&["a", "b", "a"]), &list(&["b"])),
            ZoneDelta::Removed(vec![0, 2])
        );
        assert_eq!(zone_delta(&list(&["a"]), &list(&["b"])), ZoneDelta::Other);
        assert_eq!(
            zone_delta(&list(&["a", "b"]), &list(&["b", "a"])),
            ZoneDelta::Other
        );
        assert_eq!(
            zone_delta(&list(&["a", "b"]), &list(&["a", "c", "d"])),
            ZoneDelta::Other
        );
    }

    #[test]
    fn a_zone_subset_keeps_the_modules_that_are_left_out() {
        let baseline = json!({ "surface": [{ "name": "x", "type": "bar", "center": ["a"] }] });
        let draft =
            json!({ "surface": [{ "name": "x", "type": "bar", "center": ["b", "a", "c"] }] });
        let mut result = baseline.clone();
        apply_zone_subset(&mut result, &baseline, &draft, "x", "center", &|decl, _| {
            decl == "\"c\""
        });
        assert_eq!(result["surface"][0]["center"], json!(["a", "c"]));
        let mut result = baseline.clone();
        apply_zone_subset(&mut result, &baseline, &draft, "x", "center", &|_, _| true);
        assert_eq!(result, draft);
        let mut result = baseline.clone();
        apply_zone_subset(&mut result, &baseline, &draft, "x", "center", &|_, _| false);
        assert_eq!(result, baseline);
    }
}
