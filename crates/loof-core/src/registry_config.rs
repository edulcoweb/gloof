//! Bridges `loof_registry`'s `document = "config"` domain into
//! the shapes `settings.rs`'s config validation and the installed-Module fragment merge need,
//! read straight off `loof_registry::Registry.to_json()` — the same JSON `SettingsSnapshot.registry`
//! sends to Settings. Replaces a separate config schema and `crate::modules::extend_config_schema`
//! as the source both used to read: there is now exactly one schema-shaped value, the registry.
//!
//! A `modules.<type>` node is a Module catalog entry (shared with the Theme when that
//! Module also has an appearance, config-only otherwise) when its `id` is exactly two segments
//! (`modules.<type>`, never a deeper `modules.<type>.<facet>`) and it carries a `description`. Its
//! real Module type name (as written in `gloof.toml`/the module option map) is `node.key` when set
//! (`modules.tray` -> `"systray"`), else the id's own last segment — see `config.toml`'s header.

use serde_json::{Value, json};
use std::collections::BTreeSet;

use crate::modules::{
    ModuleError, ModuleManifest, ModuleOptionKind, ModuleOptionSpec, ModuleSnapshot,
};

fn is_module_catalog_node(node: &Value) -> bool {
    let Some(id) = node["id"].as_str() else {
        return false;
    };
    let Some(rest) = id.strip_prefix("modules.") else {
        return false;
    };
    // `modules.common` is the reserved base the module types inherit from (their `chip` part), not
    // a Module type.
    !rest.is_empty()
        && rest != "common"
        && !rest.contains('.')
        && node.get("description").is_some_and(Value::is_string)
}

/// A `modules.<type>` node's real Module type name (see the module doc comment).
fn module_real_type(node: &Value) -> String {
    node["key"].as_str().map(str::to_owned).unwrap_or_else(|| {
        node["id"]
            .as_str()
            .and_then(|id| id.rsplit('.').next())
            .unwrap_or_default()
            .to_owned()
    })
}

fn module_catalog_nodes(registry: &Value) -> impl Iterator<Item = &Value> {
    registry["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|node| is_module_catalog_node(node))
}

/// Every Module type declared in the registry today (built-in and, once merged by
/// [`extend_registry_json`], installed) — replaces the former config schema's flat `[[module]]`
/// catalog as the set `ModuleLibrary::open_or_create` refuses to let an installed archive shadow.
pub(crate) fn built_in_module_ids(registry: &Value) -> BTreeSet<String> {
    module_catalog_nodes(registry)
        .map(module_real_type)
        .collect()
}

/// The `modules.<type>` node whose real Module type name is `kind`.
fn find_module_node<'a>(registry: &'a Value, kind: &str) -> Option<&'a Value> {
    module_catalog_nodes(registry).find(|node| module_real_type(node) == kind)
}

/// The `document = "config"` param declared as an option of `kind`'s owning node, by its real
/// `gloof.toml` option name (`key`) — not by id, which may be a different (kebab-case) spelling.
fn find_module_option<'a>(registry: &'a Value, kind: &str, key: &str) -> Option<&'a Value> {
    let node = find_module_node(registry, kind)?;
    let node_id = node["id"].as_str()?;
    let prefix = format!("{node_id}.");
    registry["params"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|param| {
            param["document"].as_str() == Some("config")
                && param["key"].as_str() == Some(key)
                && param["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&prefix))
        })
}

/// The `kind` of a surface's zone (`bar.start`, `dock.center`, …): the Modules it hosts.
const MODULE_LIST_KIND: &str = "module_list";

/// The `(Module type, option key)` pairs a running shell applies without a restart: the
/// `document = "config"` options of a Module catalog node that the registry declares `live = true`.
/// An option that says nothing (an installed Module's) is not one of them.
pub(crate) fn live_options(registry: &Value) -> loof_ipc::live_config::LiveOptions {
    let params = registry["params"].as_array();
    let modules = module_catalog_nodes(registry)
        .flat_map(|node| {
            let kind = module_real_type(node);
            let prefix = format!("{}.", node["id"].as_str().unwrap_or_default());
            params
                .into_iter()
                .flatten()
                .filter(move |param| {
                    param["document"].as_str() == Some("config")
                        && param["live"].as_bool() == Some(true)
                        && param["id"]
                            .as_str()
                            .is_some_and(|id| id.starts_with(&prefix))
                })
                .filter_map(move |param| Some((kind.clone(), param["key"].as_str()?.to_owned())))
        })
        .collect();
    // A live setting of a root table (the Launcher's): `<table>.<name>`, written under its `key`.
    // A surface's module lists are live too, but that is `composition`, not a setting.
    let live_params = || {
        params.into_iter().flatten().filter(|param| {
            param["document"].as_str() == Some("config")
                && param["live"].as_bool() == Some(true)
                && param["kind"].as_str() != Some(MODULE_LIST_KIND)
        })
    };
    let table_of = |param: &Value| {
        let (table, _) = param["id"].as_str()?.split_once('.')?;
        Some((table.to_owned(), param["key"].as_str()?.to_owned()))
    };
    let settings = live_params()
        .filter_map(table_of)
        .filter(|(table, _)| !matches!(table.as_str(), "modules" | "behavior" | "bar" | "dock"))
        .collect();
    // A property of a surface, in the defaults of its type or in an occurrence; its name,
    // presence and screen apply at Save by relaunching the host with the new set of surfaces.
    let (relaunch, surfaces): (BTreeSet<_>, BTreeSet<_>) = live_params()
        .filter_map(table_of)
        .filter(|(table, _)| matches!(table.as_str(), "bar" | "dock"))
        .partition(|(_, key)| loof_ipc::live_config::RELAUNCH_KEYS.contains(&key.as_str()));
    // A key of the document root: `behavior.<name>`.
    let root = live_params()
        .filter_map(table_of)
        .filter(|(table, _)| table == "behavior")
        .map(|(_, key)| key)
        .collect();
    loof_ipc::live_config::LiveOptions {
        modules,
        settings,
        surfaces,
        root,
        // The host rebuilds a surface's Modules from its declaration, and the core gives a Bar
        // that gains `applications` its pins.
        composition: true,
        relaunch,
    }
}

pub(crate) fn module_applies_to(registry: &Value, kind: &str) -> Option<String> {
    find_module_node(registry, kind).and_then(|node| node["applies_to"].as_str().map(str::to_owned))
}

/// A submitted module option's value against its declared `kind`/bounds — the same checks
/// `settings.rs`'s `validate_schema_module_options` ran against the pre-registry config schema,
/// now against the registry's own `Kind` spelling (`"string_list"`/`"string_map"`, an underscore:
/// `loof_registry::Kind`'s `#[serde(rename_all = "snake_case")]`). `applies_to` is the OPTION's
/// own restriction only, never the owning node's (an option with none is unrestricted, exactly
/// like the pre-registry config schema — the node's own restriction is checked once already, at
/// the Module-occurrence level, by `validate_module_occurrences`).
pub(crate) fn option_lookup<'a>(
    registry: &'a Value,
    kind: &str,
    key: &str,
) -> Option<ModuleOptionLookup<'a>> {
    let _ = find_module_node(registry, kind)?;
    let param = find_module_option(registry, kind, key)?;
    Some(ModuleOptionLookup {
        kind: param["kind"].as_str().unwrap_or(""),
        applies_to: param["applies_to"].as_str(),
        values: param["values"].as_array(),
        min: param["min"].as_f64(),
        max: param["max"].as_f64(),
    })
}

pub(crate) struct ModuleOptionLookup<'a> {
    pub kind: &'a str,
    pub applies_to: Option<&'a str>,
    pub values: Option<&'a Vec<Value>>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

fn option_kind_name(kind: &ModuleOptionKind) -> &'static str {
    match kind {
        ModuleOptionKind::Boolean => "bool",
        ModuleOptionKind::Integer => "integer",
        ModuleOptionKind::Number => "number",
        ModuleOptionKind::String => "string",
        ModuleOptionKind::Enum => "enum",
    }
}

fn option_default(option: &ModuleOptionSpec) -> String {
    match &option.default {
        Value::String(value) => value.clone(),
        value => value.to_string(),
    }
}

fn applies_to(surfaces: &std::collections::BTreeSet<crate::config::SurfaceKind>) -> &'static str {
    let bar = surfaces.contains(&crate::config::SurfaceKind::Bar);
    let dock = surfaces.contains(&crate::config::SurfaceKind::Dock);
    match (bar, dock) {
        (true, true) => "bar,dock",
        (true, false) => "bar",
        (false, true) => "dock",
        (false, false) => "",
    }
}

/// A node in the exact shape `loof_registry::Node` serializes to — every field
/// `null`/empty except the few an installed Module's catalog entry actually carries.
fn installed_module_node(manifest: &ModuleManifest) -> Value {
    json!({
        "id": format!("modules.{}", manifest.id),
        "label": manifest.name,
        "facet": "modules",
        "parent": Value::Null,
        "link": Value::Null,
        "toggle": Value::Null,
        "compose": Value::Null,
        "when": Value::Null,
        "description": manifest.description.as_deref().unwrap_or("Installed module"),
        "applies_to": applies_to(&manifest.surfaces),
        "key": Value::Null,
    })
}

/// A param in the exact shape `loof_registry::Param` serializes to.
fn installed_module_param(
    manifest: &ModuleManifest,
    key: &str,
    option: &ModuleOptionSpec,
) -> Value {
    json!({
        "id": format!("modules.{}.{key}", manifest.id),
        "kind": option_kind_name(&option.kind),
        "default": option_default(option),
        "min": option.minimum,
        "max": option.maximum,
        "step": option.step,
        "unit": Value::Null,
        "level": "simple",
        "document": "config",
        "label": option.label,
        "description": option.description,
        "value_type": Value::Null,
        "widget": Value::Null,
        "aliases": Value::Array(vec![]),
        "consumers": Value::Array(vec![]),
        "derived": false,
        "status": "active",
        "unused": Value::Null,
        "values": if option.values.is_empty() { Value::Null } else { json!(option.values) },
        "value_labels": Value::Null,
        "references": Value::Null,
        "when": Value::Null,
        "reference": false,
        "effect_kind": Value::Null,
        "key": key,
        "applies_to": Value::Null,
        "live": false,
        "max_length": Value::Null,
        "value_descriptions": Value::Null,
        // An installed Module declares no Settings sections: its options stay under "Options".
        "group": Value::Null,
    })
}

/// Merges every installed Module's manifest into the registry JSON sent to Settings (replaces
/// `crate::modules::extend_config_schema`, the same
/// mechanism meant for installed Modules — a fragment in the registry's own
/// grammar, merged at load time). Structural validity (known option kind, known surface kind,
/// unique option key) is already enforced by `ModuleManifest`'s typed fields at manifest-parse
/// time (`deny_unknown_fields`, closed enums, a `BTreeMap` per option) — there is no separate
/// `build.rs`-style pass to re-run here, unlike a hand-authored `registry/*.toml`.
pub(crate) fn extend_registry_json(
    registry: &Value,
    snapshot: &ModuleSnapshot,
) -> Result<Value, ModuleError> {
    let mut extended = registry.clone();
    let object = extended
        .as_object_mut()
        .ok_or_else(|| ModuleError::Invalid("Registry root is not an object".to_owned()))?;
    object
        .entry("nodes")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| ModuleError::Invalid("Registry nodes are not an array".to_owned()))?;
    object
        .entry("params")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| ModuleError::Invalid("Registry params are not an array".to_owned()))?;

    for entry in &snapshot.modules {
        let manifest = &entry.manifest;
        object["nodes"]
            .as_array_mut()
            .expect("nodes array checked above")
            .push(installed_module_node(manifest));
        for (key, option) in &manifest.options {
            object["params"]
                .as_array_mut()
                .expect("params array checked above")
                .push(installed_module_param(manifest, key, option));
        }
    }
    Ok(extended)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn config_params(registry: &Value) -> impl Iterator<Item = &Value> {
        registry["params"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|param| param["document"].as_str() == Some("config"))
    }

    fn surface(zone: &str, modules: Value) -> Value {
        json!({ "surface": [{ "type": "bar", "name": "top", zone: modules }] })
    }

    /// `live_config` applies a change of composition without a restart: the registry says
    /// so of every zone, and of nothing else of a surface, whose fields a restart applies.
    #[test]
    fn the_registry_flags_the_zones_live_as_live_config_treats_them() {
        let registry = loof_registry::Registry.to_json();
        let live = live_options(&registry);
        assert!(live.composition);

        let mut zones: Vec<&str> = config_params(&registry)
            .filter(|param| param["kind"].as_str() == Some(MODULE_LIST_KIND))
            .map(|param| param["id"].as_str().unwrap_or_default())
            .collect();
        zones.sort_unstable();
        assert_eq!(
            zones,
            [
                "bar.center",
                "bar.end",
                "bar.start",
                "dock.center",
                "dock.end",
                "dock.start"
            ]
        );
        // The other keys of a surface it applies live: the Dock's auto-hide and handle, and the
        // geometry of a Bar or a Dock, which `surface_payload` pushes, in the occurrence and in the
        // defaults of the type.
        // Its name, presence and screen apply at Save by relaunching the host, and the
        // pins of a Dock in `gloof.toml` are read by a migration at startup alone.
        let mut shown_live = 0;
        let mut relaunched = 0;
        for param in config_params(&registry) {
            let id = param["id"].as_str().unwrap_or_default();
            let on_a_surface = id.starts_with("bar.") || id.starts_with("dock.");
            let is_zone = zones.contains(&id);
            let key = param["key"].as_str().unwrap_or_default();
            let is_shown_live =
                on_a_surface && !is_zone && crate::config::LIVE_DECLARATION_KEYS.contains(&key);
            let is_relaunched = on_a_surface && loof_ipc::live_config::RELAUNCH_KEYS.contains(&key);
            shown_live += usize::from(is_shown_live);
            relaunched += usize::from(is_relaunched);
            assert_eq!(
                param["live"].as_bool() == Some(true) && on_a_surface,
                is_zone || is_shown_live || is_relaunched || id == "dock.pinned",
                "{id}: `live` must be true exactly for the zones, the keys of \
                 `LIVE_DECLARATION_KEYS` (live_config applies a change of composition, and what the \
                 core pushes of a surface's geometry and a Dock's auto-hide), the keys the core \
                 applies by relaunching the host and the inert `pinned`, and no other field of a \
                 surface"
            );
        }
        assert_eq!(
            relaunched, 6,
            "name, enabled and monitor of a Bar and a Dock"
        );
        assert_eq!(
            live.relaunch,
            ["bar", "dock"]
                .iter()
                .flat_map(|kind| {
                    loof_ipc::live_config::RELAUNCH_KEYS
                        .iter()
                        .map(move |key| ((*kind).to_owned(), (*key).to_owned()))
                })
                .collect::<std::collections::BTreeSet<_>>()
        );
        assert_eq!(
            shown_live, 38,
            "the Dock's 7 hiding keys, its place above the windows and 4 geometry keys, the \
             Bar's 4 auto-hide keys and 3 geometry keys, in the occurrence and in \
             the defaults"
        );
        let hiding = [
            "auto_hide",
            "auto_hide_delay",
            "auto_hide_wake",
            "auto_hide_wake_delay",
            "collapsed_hint",
            "collapsed_hint_width",
            "collapsed_hint_fixed_width",
        ];
        // A Bar reserves its band as soon as it has one: it has no `reserves_space` of its own. It
        // auto-hides like a Dock, without a handle.
        let properties: std::collections::BTreeSet<(String, String)> = hiding
            .iter()
            .chain(&["on_top", "edge", "thickness", "reserved", "reserves_space"])
            .map(|key| ("dock".to_owned(), (*key).to_owned()))
            .chain(
                hiding[..4]
                    .iter()
                    .chain(&["edge", "thickness", "reserved"])
                    .map(|key| ("bar".to_owned(), (*key).to_owned())),
            )
            .collect();
        assert!(
            properties
                .iter()
                .all(|(_, key)| crate::config::LIVE_DECLARATION_KEYS.contains(&key.as_str())),
            "every live property of a surface is pushed with its declaration"
        );
        let inert = ("dock".to_owned(), "pinned".to_owned());
        assert_eq!(
            live.surfaces,
            properties.into_iter().chain([inert]).collect(),
            "the live properties of a surface are these, and the inert pins of a Dock"
        );
        assert_eq!(
            live.root.iter().map(String::as_str).collect::<Vec<_>>(),
            [
                "customize_modifier",
                "fullscreen_saving",
                "hide_taskbar",
                "version"
            ]
        );

        // What `live_config` does with a zone key, whichever the registry declares.
        for id in zones {
            let key = id.split_once('.').map_or(id, |(_, key)| key);
            let running = surface(key, json!(["clock", "battery"]));
            let moved = surface(key, json!(["battery", "network", "clock"]));
            assert!(
                loof_ipc::live_config::differs_only_by_live_options(&running, &moved, &live),
                "{id}: live_config must apply a reordered and extended zone without a restart"
            );
        }
        assert!(
            !live
                .settings
                .iter()
                .any(|(table, _)| matches!(table.as_str(), "bar" | "dock" | "behavior")),
            "a zone is `composition`, not a live setting of a root table"
        );
    }
}
