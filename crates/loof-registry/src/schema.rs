//! JSON Schema of `gloof.toml`, derived from the registry's `document = "config"` params: editors
//! such as Taplo / Even Better TOML read it for autocompletion, hover
//! documentation and validation. Nothing here is hand-written per setting: names, types, enums,
//! bounds, defaults and descriptions all come from the declarations in `registry/config.toml`.
//!
//! Only the *shape* of the file is declared by hand (where each registry id lands in the
//! document), mirroring `loof-core`'s `Config`:
//!
//! - `behavior.*` params are root keys;
//! - `launcher.*` params are the keys of the root `[launcher]` table;
//! - `bar.defaults.*` / `dock.defaults.*` are `[defaults.bar]` / `[defaults.dock]`, which also
//!   hold `[defaults.<kind>.modules.<type>]`, the options of a Module type on that kind of
//!   surface only;
//! - `modules.<type>.*` params are the options of a Module, both in `[defaults.modules.<type>]`
//!   and in a Module occurrence of a zone (`{ type = "<type>", ... }`);
//! - the other `bar.*` / `dock.*` params are the fields of a `[[surface]]`.
//!
//! **Unknown keys.** The core never refuses a document over an unknown key: it sets the value
//! aside and keeps the rest (the Settings validator reports it as a per-path issue). The schema
//! mirrors this: no object carries `additionalProperties: false`, so an unknown or former key is
//! left alone instead of being flagged as an error.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{Document, Kind, Node, Param, Registry};

const SCHEMA_DIALECT: &str = "http://json-schema.org/draft-07/schema#";

impl Registry {
    /// The JSON Schema (draft-07) of `gloof.toml` as a value. Regenerate the committed
    /// `schemas/gloof.schema.json` with `cargo run -p loof-registry --features json --example
    /// gloof_schema`; the crate's `gloof_schema_is_up_to_date` test fails when it drifts.
    pub fn config_json_schema(&self) -> Value {
        let params: Vec<&'static Param> = self
            .params()
            .iter()
            .filter(|param| param.document == Document::Config)
            .collect();
        let module_types = self.module_types();

        let mut root_properties = Map::new();
        for param in params
            .iter()
            .filter(|param| param.id.starts_with("behavior."))
        {
            root_properties.insert(key_of(param).to_owned(), param_schema(param));
        }
        let launcher: Vec<&Param> = params
            .iter()
            .copied()
            .filter(|param| param.id.starts_with("launcher."))
            .collect();
        root_properties.insert(
            "launcher".into(),
            json!({
                "title": "Launcher",
                "description": "The keyboard Launcher: a search box, opened by a global                     shortcut, that starts an application or a gloof command. Off by default.",
                "type": "object",
                "properties": properties(&launcher),
            }),
        );
        root_properties.insert("defaults".into(), defaults_schema(&params, &module_types));
        root_properties.insert(
            "surface".into(),
            json!({
                "title": "Surfaces",
                "description": "The Bars and Docks gloof shows, one `[[surface]]` table each. \
                    A surface left without a value for a setting inherits it from `[defaults.bar]` \
                    / `[defaults.dock]`, then from the built-in default.",
                "type": "array",
                "items": { "$ref": "#/definitions/surface" },
            }),
        );

        let mut definitions = Map::new();
        definitions.insert("surface".into(), surface_schema(&params));
        definitions.insert("moduleList".into(), module_list_schema());
        definitions.insert("moduleEntry".into(), module_entry_schema(&module_types));
        definitions.insert("moduleObject".into(), module_object_schema(&module_types));
        definitions.insert("pinnedList".into(), pinned_list_schema());
        definitions.insert("pinnedApp".into(), pinned_app_schema());
        definitions.insert("pinnedDetailed".into(), pinned_detailed_schema());
        for module in &module_types {
            definitions.insert(module.definition_name(), module.options_schema(&params));
        }

        json!({
            "$schema": SCHEMA_DIALECT,
            "title": "gloof.toml",
            "description": "Configuration of gloof. Generated from the canonical parameter \
                registry; unknown keys are tolerated and set aside by gloof.",
            "type": "object",
            "properties": root_properties,
            "definitions": definitions,
        })
    }

    /// [`Registry::config_json_schema`] rendered as the exact text committed in
    /// `schemas/gloof.schema.json`: pretty-printed, object keys sorted (so the text never depends
    /// on whether `serde_json` keeps insertion order in the current build), one trailing newline.
    pub fn config_json_schema_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(&sorted(self.config_json_schema()))
            .expect("serialize the config JSON Schema");
        text.push('\n');
        text
    }

    /// One entry per Module type the config knows: a registry node `modules.<segment>` that
    /// declares `applies_to`, in registry order. The type name written in `gloof.toml` is the
    /// node's `key` when it has one (`systray` for `modules.tray`), its id segment otherwise.
    fn module_types(&self) -> Vec<ModuleType> {
        self.nodes()
            .iter()
            .filter(|node| node.applies_to.is_some())
            .filter_map(|node| {
                let segment = node.id.strip_prefix("modules.")?;
                (!segment.contains('.')).then_some(ModuleType {
                    node,
                    name: node.key.unwrap_or(segment),
                })
            })
            .collect()
    }
}

struct ModuleType {
    node: &'static Node,
    name: &'static str,
}

impl ModuleType {
    fn definition_name(&self) -> String {
        format!("moduleOptions_{}", self.name)
    }

    fn reference(&self) -> Value {
        json!({ "$ref": format!("#/definitions/{}", self.definition_name()) })
    }

    /// Params of this Module, in registry order.
    fn params<'a>(&self, params: &[&'a Param]) -> Vec<&'a Param> {
        let prefix = format!("{}.", self.node.id);
        params
            .iter()
            .copied()
            .filter(|param| {
                param
                    .id
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.contains('.'))
            })
            .collect()
    }

    /// The options of the Module, shared by `[defaults.modules.<type>]` and a zone occurrence.
    fn options_schema(&self, params: &[&Param]) -> Value {
        let mut description = self
            .node
            .description
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Options of the `{}` Module.", self.name));
        if let Some(applies_to) = self.node.applies_to {
            description.push_str(&format!(
                " Available on: {}.",
                applies_to.replace(',', ", ")
            ));
        }
        json!({
            "title": self.node.label,
            "description": description,
            "type": "object",
            "properties": properties(&self.params(params)),
        })
    }
}

/// `{ key: schema }` for the given params, in order.
fn properties(params: &[&Param]) -> Map<String, Value> {
    params
        .iter()
        .map(|param| (key_of(param).to_owned(), param_schema(param)))
        .collect()
}

/// The name a param has in `gloof.toml`: its `key`, or its last id segment when it has none.
fn key_of(param: &Param) -> &str {
    param
        .key
        .unwrap_or_else(|| param.id.rsplit('.').next().unwrap_or(param.id))
}

fn defaults_schema(params: &[&Param], module_types: &[ModuleType]) -> Value {
    let table = |prefix: &str, kind: &str, title: &str, description: &str| {
        let selected: Vec<&Param> = params
            .iter()
            .copied()
            .filter(|param| param.id.starts_with(prefix))
            .collect();
        // The options of a Module type for every Module of this kind of surface:
        // only the types that can be placed on it.
        let kind_modules: Map<String, Value> = module_types
            .iter()
            .filter(|module| {
                module
                    .node
                    .applies_to
                    .is_some_and(|applies| applies.split(',').any(|candidate| candidate == kind))
            })
            .map(|module| (module.name.to_owned(), module.reference()))
            .collect();
        let mut properties = properties(&selected);
        properties.insert(
            "modules".into(),
            json!({
                "title": "Module option defaults",
                "description": format!(
                    "Option defaults per Module type for the {kind}s only, \
                    `[defaults.{kind}.modules.<type>]`. They win over `[defaults.modules.<type>]` \
                    and lose to the options of an occurrence."
                ),
                "type": "object",
                "properties": kind_modules,
            }),
        );
        json!({
            "title": title,
            "description": description,
            "type": "object",
            "properties": properties,
        })
    };
    let modules: Map<String, Value> = module_types
        .iter()
        .map(|module| (module.name.to_owned(), module.reference()))
        .collect();
    json!({
        "title": "Defaults",
        "description": "Settings shared by every surface of a kind, and option defaults shared by \
            every occurrence of a Module type. An explicit value on a surface or a Module \
            always wins.",
        "type": "object",
        "properties": {
            "bar": table(
                "bar.defaults.",
                "bar",
                "Bar defaults",
                "Defaults of every `[[surface]]` of type `bar`.",
            ),
            "dock": table(
                "dock.defaults.",
                "dock",
                "Dock defaults",
                "Defaults of every `[[surface]]` of type `dock`.",
            ),
            "modules": {
                "title": "Module option defaults",
                "description": "Option defaults per Module type, `[defaults.modules.<type>]`. \
                    Only options belong here: never `type` nor the zone composition.",
                "type": "object",
                "properties": modules,
            },
        },
    })
}

/// A `[[surface]]` table. `type` selects which registry params apply (`bar.*` or `dock.*`); the
/// top-level `properties` merge both kinds so completion works before `type` is written, and the
/// per-kind `then` branches carry the exact definition (enum, bounds, default) of each kind.
fn surface_schema(params: &[&Param]) -> Value {
    let kind_params = |prefix: &str| -> Vec<&Param> {
        params
            .iter()
            .copied()
            .filter(|param| {
                param
                    .id
                    .strip_prefix(prefix)
                    .is_some_and(|rest| !rest.contains('.'))
            })
            .collect()
    };
    let bar = kind_params("bar.");
    let dock = kind_params("dock.");

    let mut merged: Map<String, Value> = Map::new();
    for param in bar.iter().chain(dock.iter()) {
        let schema = param_schema(param);
        let key = key_of(param).to_owned();
        let schema = match merged.remove(&key) {
            Some(previous) => merge_schemas(previous, schema),
            None => schema,
        };
        merged.insert(key, schema);
    }
    let mut properties_all = Map::new();
    properties_all.insert(
        "type".into(),
        json!({
            "title": "Type",
            "description": "Kind of the surface: `bar` (Bar) or `dock`. It selects the \
                settings and defaults that apply.",
            "type": "string",
            "enum": ["bar", "dock"],
        }),
    );
    properties_all.extend(merged);

    let branch = |kind: &str, selected: &[&Param]| {
        json!({
            "if": { "properties": { "type": { "const": kind } }, "required": ["type"] },
            "then": { "properties": properties(selected) },
        })
    };
    json!({
        "title": "Surface",
        "description": "One Bar or Dock. A surface is one window with one identity: the \
            same bar on two monitors is two `[[surface]]` tables with distinct names.",
        "type": "object",
        "required": ["type"],
        "properties": properties_all,
        "allOf": [branch("bar", &bar), branch("dock", &dock)],
    })
}

/// Merges the definitions of the same key declared for both surface kinds into one that accepts
/// either: enum values are united, bounds widened, and the per-kind default dropped.
fn merge_schemas(first: Value, second: Value) -> Value {
    if first == second {
        return first;
    }
    let (Value::Object(mut merged), Value::Object(other)) = (first, second) else {
        unreachable!("param schemas are objects");
    };
    merged.remove("default");
    if let (Some(Value::Array(values)), Some(Value::Array(more))) =
        (merged.get_mut("enum"), other.get("enum"))
    {
        for value in more {
            if !values.contains(value) {
                values.push(value.clone());
            }
        }
    }
    let number = |schema: &Map<String, Value>, key: &str| schema.get(key).and_then(Value::as_f64);
    for (key, pick) in [
        ("minimum", f64::min as fn(f64, f64) -> f64),
        ("maximum", f64::max),
    ] {
        let widened = match (number(&merged, key), number(&other, key)) {
            (Some(a), Some(b)) => Some(pick(a, b)),
            _ => None,
        };
        match widened {
            Some(value) => {
                merged.insert(key.into(), number_value(value));
            }
            None => {
                merged.remove(key);
            }
        }
    }
    Value::Object(merged)
}

fn module_list_schema() -> Value {
    json!({
        "type": "array",
        "items": { "$ref": "#/definitions/moduleEntry" },
    })
}

/// A Module occurrence: its bare type name, or a table carrying the type and its options.
fn module_entry_schema(module_types: &[ModuleType]) -> Value {
    json!({
        "title": "Module",
        "description": "A Module of a zone: its type name (`\"datetime\"`), or an inline table \
            with its options (`{ type = \"datetime\", blocks = [\"hour_24\"] }`).",
        "anyOf": [
            { "type": "string", "enum": type_names(module_types) },
            { "$ref": "#/definitions/moduleObject" },
        ],
    })
}

fn module_object_schema(module_types: &[ModuleType]) -> Value {
    let branches: Vec<Value> = module_types
        .iter()
        .map(|module| {
            json!({
                "if": { "properties": { "type": { "const": module.name } }, "required": ["type"] },
                "then": module.reference(),
            })
        })
        .collect();
    json!({
        "type": "object",
        "required": ["type"],
        "properties": {
            "type": {
                "title": "Type",
                "description": "Type of the Module.",
                "type": "string",
                "enum": type_names(module_types),
            },
            "enabled": {
                "title": "Enabled",
                "description": "`false` puts the Module in standby: it stays declared, at its rank, \
                    but is not shown. Every Module has it.",
                "type": "boolean",
                "default": true,
            },
        },
        "allOf": branches,
    })
}

fn type_names(module_types: &[ModuleType]) -> Vec<&'static str> {
    module_types.iter().map(|module| module.name).collect()
}

/// `PinnedList` params: only `dock.pinned` today, kept for migration. The shapes
/// mirror `loof-core`'s `PinnedApp`, which the registry does not describe field by field.
fn pinned_list_schema() -> Value {
    json!({
        "type": "array",
        "items": { "$ref": "#/definitions/pinnedApp" },
    })
}

fn pinned_app_schema() -> Value {
    json!({
        "anyOf": [
            {
                "type": "string",
                "description": "Path of an executable or of a `.lnk` shortcut.",
            },
            {
                "type": "object",
                "description": "A group: a virtual folder of pinned applications.",
                "required": ["group", "items"],
                "properties": {
                    "group": {
                        "type": "string",
                        "description": "Identifier of the group, unique in its Dock.",
                    },
                    "label": { "type": "string", "description": "Display name of the group." },
                    "items": {
                        "type": "array",
                        "description": "Pinned applications of the group (never another group).",
                        "items": {
                            "anyOf": [
                                { "type": "string" },
                                { "$ref": "#/definitions/pinnedDetailed" },
                            ],
                        },
                    },
                },
            },
            { "$ref": "#/definitions/pinnedDetailed" },
        ],
    })
}

fn pinned_detailed_schema() -> Value {
    json!({
        "type": "object",
        "description": "A pinned application: `exe`, `aumid`, or both (the AUMID stays the \
            identity and the launch target).",
        "properties": {
            "exe": { "type": "string", "description": "Path of an executable or `.lnk` shortcut." },
            "aumid": { "type": "string", "description": "Application User Model ID." },
            "label": { "type": "string", "description": "Display name." },
            "tentative": {
                "type": "boolean",
                "description": "Pinned from the installed applications list before any of its \
                    windows was seen; the first window observed settles the identity.",
                "default": false,
            },
        },
    })
}

/// The schema of one param.
fn param_schema(param: &Param) -> Value {
    let mut schema = Map::new();
    schema.insert("title".into(), param.label.into());

    let mut description = param.description.unwrap_or_default().to_owned();
    if let Some(kind) = param.applies_to.filter(|kind| !kind.contains(',')) {
        description.push_str(&format!(" Applies to the {kind} only."));
    }
    let description = description.trim().to_owned();
    if !description.is_empty() {
        schema.insert("description".into(), description.into());
    }

    match param.kind {
        Kind::Integer => {
            schema.insert("type".into(), "integer".into());
            insert_bounds(&mut schema, param);
        }
        Kind::Number | Kind::Percent => {
            schema.insert("type".into(), "number".into());
            insert_bounds(&mut schema, param);
        }
        Kind::Bool => {
            schema.insert("type".into(), "boolean".into());
        }
        Kind::Enum => {
            schema.insert("type".into(), "string".into());
            if let Some(values) = param.values {
                schema.insert("enum".into(), json!(values));
                insert_enum_docs(&mut schema, param, values);
            }
        }
        Kind::Set => {
            schema.insert("type".into(), "string".into());
            if let Some(values) = param.values {
                schema.insert(
                    "pattern".into(),
                    set_pattern(values, param.min_items).into(),
                );
            }
        }
        Kind::StringList => {
            schema.insert("type".into(), "array".into());
            let mut items = Map::from_iter([("type".into(), Value::from("string"))]);
            if let Some(values) = param.values {
                items.insert("enum".into(), json!(values));
                insert_enum_docs(&mut items, param, values);
            }
            schema.insert("items".into(), items.into());
            if let Some(max) = param.max_length {
                schema.insert("maxItems".into(), max.into());
            }
        }
        Kind::StringMap => {
            schema.insert("type".into(), "object".into());
            let mut value = Map::from_iter([("type".into(), Value::from("string"))]);
            if let Some(max) = param.max_length {
                value.insert("maxLength".into(), max.into());
            }
            if let Some(keys) = param.values {
                let known: Map<String, Value> = keys
                    .iter()
                    .map(|key| ((*key).to_owned(), Value::Object(value.clone())))
                    .collect();
                schema.insert("properties".into(), known.into());
            }
            schema.insert("additionalProperties".into(), value.into());
        }
        Kind::ModuleList => {
            schema.insert(
                "allOf".into(),
                json!([{ "$ref": "#/definitions/moduleList" }]),
            );
        }
        Kind::PinnedList => {
            schema.insert(
                "allOf".into(),
                json!([{ "$ref": "#/definitions/pinnedList" }]),
            );
            // `dock.pinned` is read for migration only and rewritten away.
            schema.insert("deprecated".into(), true.into());
        }
        // Theme-only kinds (colors, lengths, materials, …) never appear in the config document;
        // a free-form string is the honest fallback should one be declared.
        _ => {
            schema.insert("type".into(), "string".into());
        }
    }
    if matches!(param.kind, Kind::String | Kind::Text)
        && let Some(max) = param.max_length
    {
        schema.insert("maxLength".into(), max.into());
    }

    if let Some(default) = default_value(param) {
        schema.insert("default".into(), default);
    }
    Value::Object(schema)
}

/// The regular expression of a set's text: names of `values` joined by commas, in their
/// order, each at most once. A set starting with the `i`th name continues with any of the later
/// ones, each optional and in order, so the pattern lists one such run per first name; the empty
/// text is allowed when `min_items` is 0. It needs no lookaround, so every JSON Schema validator
/// reads it. A `min_items` above 1 is checked by gloof, not by the pattern.
fn set_pattern(values: &[&str], min_items: Option<u32>) -> String {
    let escaped: Vec<String> = values.iter().map(|value| escape_regex(value)).collect();
    let runs: Vec<String> = (0..escaped.len())
        .map(|first| {
            let mut run = escaped[first].clone();
            for later in &escaped[first + 1..] {
                run.push_str(&format!("(,{later})?"));
            }
            run
        })
        .collect();
    let optional = if min_items.unwrap_or(0) == 0 { "?" } else { "" };
    format!("^({}){optional}$", runs.join("|"))
}

fn escape_regex(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "\\^$.|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn insert_bounds(schema: &mut Map<String, Value>, param: &Param) {
    if let Some(min) = param.min {
        schema.insert("minimum".into(), number_value(min));
    }
    if let Some(max) = param.max {
        schema.insert("maximum".into(), number_value(max));
    }
}

/// Taplo's per-value documentation (`x-taplo.docs.enumValues`), from the registry's value
/// descriptions, or its value labels when there is no description. Other consumers ignore it.
fn insert_enum_docs(schema: &mut Map<String, Value>, param: &Param, values: &[&str]) {
    let lookup = |table: Option<&'static [(&'static str, &'static str)]>, value: &str| {
        table.and_then(|pairs| {
            pairs
                .iter()
                .find(|(key, _)| *key == value)
                .map(|(_, text)| *text)
        })
    };
    let docs: Vec<Value> = values
        .iter()
        .map(|value| {
            lookup(param.value_descriptions, value)
                .or_else(|| lookup(param.value_labels, value))
                .map_or(Value::Null, Value::from)
        })
        .collect();
    if docs.iter().any(|doc| !doc.is_null()) {
        schema.insert("x-taplo".into(), json!({ "docs": { "enumValues": docs } }));
    }
}

/// The registry default as a JSON value of the param's type, or `None` when the registry gives a
/// placeholder instead of a value (`(required)`, `(none)`) or none that fits.
fn default_value(param: &Param) -> Option<Value> {
    let text = param.default;
    if text.starts_with('(') {
        return None;
    }
    match param.kind {
        Kind::Bool => text.parse::<bool>().ok().map(Value::from),
        Kind::Integer => text.parse::<i64>().ok().map(Value::from),
        Kind::Number | Kind::Percent => text.parse::<f64>().ok().map(number_value),
        Kind::Enum | Kind::Set | Kind::String | Kind::Text => Some(text.into()),
        Kind::StringList | Kind::StringMap | Kind::PinnedList | Kind::ModuleList => {
            serde_json::from_str(text).ok()
        }
        _ => None,
    }
}

/// A whole number is written without a fractional part (`44`, not `44.0`).
fn number_value(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        Value::from(number as i64)
    } else {
        Value::from(number)
    }
}

/// Rebuilds `value` with every object's keys in sorted order.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let ordered: BTreeMap<String, Value> = map
                .into_iter()
                .map(|(key, value)| (key, sorted(value)))
                .collect();
            Value::Object(ordered.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::set_pattern;

    #[test]
    fn the_pattern_of_a_set_lists_one_run_per_first_name() {
        assert_eq!(
            set_pattern(&["a", "b", "c"], Some(1)),
            "^(a(,b)?(,c)?|b(,c)?|c)$"
        );
        assert_eq!(set_pattern(&["a", "b"], None), "^(a(,b)?|b)?$");
    }
}
