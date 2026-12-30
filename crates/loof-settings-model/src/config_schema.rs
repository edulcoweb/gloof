//! Configuration schema rebuilt from the registry: port of `configSchemaFromRegistry`
//! (`settings.js`) and of the accessors that read it (`moduleCatalog`,
//! `surfaceParameter`, `moduleParameter`, `rootParameter`).
//!
//! The registry is the single source of configuration parameters; this view takes up the
//! shape that the Objects and Advanced pages consume: a storage key (`key`), a scope
//! (root, module, type defaults, surface) and the cost (`live`).

use std::collections::{BTreeSet, HashMap};

use crate::registry::{Node, Param, Registry};

/// Where a configuration parameter applies, based on its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigScope {
    /// `behavior.*`: global settings.
    Root,
    /// `launcher.*`: the keyboard Launcher settings, a `[launcher]` table at the root
    /// of the document, next to `behavior.*` but on its own Objects page.
    Launcher,
    /// `modules.<type>.*`: a Module option.
    Module,
    /// `<type>.defaults.*`: default value of a surface type.
    Defaults,
    /// `<type>.*`: an instance property.
    Surface,
}

/// A catalog Module (a `modules.<type>` node that carries a description).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigModule {
    /// The real name of the Module type (`systray` for the `modules.tray` node).
    pub type_name: String,
    pub label: String,
    /// The surface types that host it, comma-separated (`bar,dock`).
    pub applies_to: String,
    pub description: Option<String>,
}

/// A configuration parameter, in the form of the old TOML schema.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigParam {
    pub key: Option<String>,
    /// The old type name: the registry `kind`, except `string list`, `string map`,
    /// `module list` and `pinned list` (space instead of underscore).
    pub kind: String,
    pub default: String,
    /// True only if the registry declares `live = true`: the running shell applies it without a
    /// restart. An installed Module's option, which says nothing, asks for one.
    pub live: bool,
    pub description: String,
    pub label: String,
    pub values: Option<Vec<String>>,
    pub value_labels: Option<Vec<(String, String)>>,
    pub value_descriptions: Option<Vec<(String, String)>>,
    /// `widget = "visual"` in the registry.
    pub visual_editor: bool,
    /// The registry's `search_terms`: synonyms `Search settings` finds the setting by.
    pub search_terms: Vec<String>,
    pub max_length: Option<u32>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub step: Option<f64>,
    pub unit: Option<String>,
    pub scope: ConfigScope,
    pub module: Option<String>,
    pub applies_to: Option<String>,
    /// The display condition of a Module option, in its unprefixed form
    /// (`group_pinned = start or end`).
    pub requires: Option<String>,
}

/// The Modules and configuration parameters of the registry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigSchema {
    pub modules: Vec<ConfigModule>,
    pub params: Vec<ConfigParam>,
}

fn legacy_type(kind: &str) -> String {
    match kind {
        "string_list" => "string list",
        "string_map" => "string map",
        "module_list" => "module list",
        "pinned_list" => "pinned list",
        other => other,
    }
    .to_owned()
}

fn last_segment(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

fn is_module_catalog_node(node: &Node) -> bool {
    let Some(rest) = node.id.strip_prefix("modules.") else {
        return false;
    };
    !rest.is_empty() && !rest.contains('.') && node.description.is_some()
}

/// `node.key || <last segment of the id>`.
fn module_real_type(node: &Node) -> String {
    node.key
        .as_deref()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| last_segment(&node.id))
        .to_owned()
}

/// A registry `when` (`<full id> <op> …`) brought back to the form that the Modules page reads
/// (`<option key> <op> …`).
///
/// JS parity: a parameter referenced without a key is written `null`, like `${null}`.
fn bare_module_requires(when: &str, registry: &Registry) -> String {
    let end = when
        .find(|character: char| !(character.is_ascii_alphanumeric() || "_.-".contains(character)))
        .unwrap_or(when.len());
    let (id, rest) = when.split_at(end);
    // `/^([\w.-]+)(.*)$/`: without an identifier, or with a line ending in the rest, no
    // match and the string is returned as is.
    if id.is_empty() || rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return when.to_owned();
    }
    let bare_key = match registry.param(id) {
        Some(referenced) => referenced.key.clone().unwrap_or_else(|| "null".to_owned()),
        None => last_segment(id).to_owned(),
    };
    format!("{bare_key}{rest}")
}

fn config_param(
    param: &Param,
    registry: &Registry,
    module_nodes: &HashMap<&str, &Node>,
) -> ConfigParam {
    let segments: Vec<&str> = param.id.split('.').collect();
    let mut result = ConfigParam {
        key: param.key.clone(),
        kind: legacy_type(&param.kind),
        default: param.default.clone(),
        live: param.live == Some(true),
        description: param.description.clone().unwrap_or_default(),
        label: param.label.clone(),
        values: param.values.clone(),
        value_labels: param.value_labels.clone(),
        value_descriptions: param.value_descriptions.clone(),
        visual_editor: param.widget.as_deref() == Some("visual"),
        search_terms: param.search_terms.clone(),
        max_length: param.max_length,
        minimum: param.min,
        maximum: param.max,
        step: param.step,
        unit: param.unit.clone().filter(|unit| !unit.is_empty()),
        scope: ConfigScope::Surface,
        module: None,
        applies_to: None,
        requires: None,
    };
    if segments[0] == "behavior" {
        result.scope = ConfigScope::Root;
    } else if segments[0] == "launcher" {
        result.scope = ConfigScope::Launcher;
    } else if segments[0] == "modules" {
        let node = segments
            .get(1)
            .and_then(|segment| module_nodes.get(format!("modules.{segment}").as_str()));
        result.scope = ConfigScope::Module;
        result.module = Some(match node {
            Some(node) => module_real_type(node),
            None => segments.get(1).copied().unwrap_or("undefined").to_owned(),
        });
        // The option has ITS restriction, never the node's (like the core validation): a
        // Module without its own `applies_to` is unrestricted even if its occurrence has one.
        result.applies_to = param
            .applies_to
            .clone()
            .filter(|applies| !applies.is_empty());
        if let Some(when) = param.when.as_deref().filter(|when| !when.is_empty()) {
            result.requires = Some(bare_module_requires(when, registry));
        }
    } else if segments.get(1) == Some(&"defaults") {
        result.scope = ConfigScope::Defaults;
        result.applies_to = Some(segments[0].to_owned());
    } else {
        result.scope = ConfigScope::Surface;
        result.applies_to = Some(segments[0].to_owned());
    }
    result
}

impl ConfigSchema {
    /// Rebuilds the schema from the registry `document = "config"` parameters.
    pub fn from_registry(registry: &Registry) -> Self {
        let module_nodes: HashMap<&str, &Node> = registry
            .nodes()
            .iter()
            .filter(|node| is_module_catalog_node(node))
            .map(|node| (node.id.as_str(), node))
            .collect();
        let modules = registry
            .nodes()
            .iter()
            .filter(|node| is_module_catalog_node(node))
            .map(|node| ConfigModule {
                type_name: module_real_type(node),
                label: node.label.clone(),
                applies_to: node
                    .applies_to
                    .clone()
                    .filter(|applies| !applies.is_empty())
                    .unwrap_or_else(|| "bar,dock".to_owned()),
                description: node.description.clone(),
            })
            .collect();
        let params = registry
            .params()
            .iter()
            .filter(|param| param.document == "config")
            .map(|param| config_param(param, registry, &module_nodes))
            .collect();
        Self { modules, params }
    }

    /// The Module options that apply without a restart, as `gloof.toml` writes them.
    pub fn live_options(&self) -> loof_ipc::live_config::LiveOptions {
        let live = || self.params.iter().filter(|param| param.live);
        // A property of a surface, in the defaults of its type or in an occurrence; its name,
        // presence and screen apply at Save by relaunching the host, as the core decides it.
        let (relaunch, surfaces): (BTreeSet<_>, BTreeSet<_>) = live()
            .filter(|param| matches!(param.scope, ConfigScope::Surface | ConfigScope::Defaults))
            .filter(|param| param.kind != "module list")
            .filter_map(|param| Some((param.applies_to.clone()?, param.key.clone()?)))
            .partition(|(_, key)| loof_ipc::live_config::RELAUNCH_KEYS.contains(&key.as_str()));
        loof_ipc::live_config::LiveOptions {
            modules: live()
                .filter(|param| param.scope == ConfigScope::Module)
                .filter_map(|param| Some((param.module.clone()?, param.key.clone()?)))
                .collect(),
            settings: live()
                .filter(|param| param.scope == ConfigScope::Launcher)
                .filter_map(|param| Some(("launcher".to_owned(), param.key.clone()?)))
                .collect(),
            surfaces,
            root: live()
                .filter(|param| param.scope == ConfigScope::Root)
                .filter_map(|param| param.key.clone())
                .collect(),
            // As the core decides it.
            composition: true,
            relaunch,
        }
    }

    /// The Modules that a surface type hosts (`moduleCatalog`), or all of them without a type.
    pub fn module_catalog(&self, surface_kind: Option<&str>) -> Vec<&ConfigModule> {
        self.modules
            .iter()
            .filter(|module| {
                surface_kind
                    .is_none_or(|kind| module.applies_to.split(',').any(|part| part == kind))
            })
            .collect()
    }

    pub fn module_definition(&self, module_type: &str) -> Option<&ConfigModule> {
        self.modules
            .iter()
            .find(|module| module.type_name == module_type)
    }

    /// The parameters of a scope that satisfy `predicate` (`params(scope, predicate)`).
    pub fn params_in(
        &self,
        scope: ConfigScope,
        predicate: impl Fn(&ConfigParam) -> bool,
    ) -> Vec<&ConfigParam> {
        self.params
            .iter()
            .filter(|param| param.scope == scope && predicate(param))
            .collect()
    }

    /// The instance property `key` of a surface type (`surfaceParameter`).
    pub fn surface_parameter(&self, surface_kind: &str, key: &str) -> Option<&ConfigParam> {
        self.params_in(ConfigScope::Surface, |param| {
            param.key.as_deref() == Some(key) && param.applies_to.as_deref() == Some(surface_kind)
        })
        .into_iter()
        .next()
    }

    /// The default value `key` of a surface type, or failing that its instance property
    /// (`surfaceDefaultParameter`).
    pub fn surface_default_parameter(&self, surface_kind: &str, key: &str) -> Option<&ConfigParam> {
        self.params_in(ConfigScope::Defaults, |param| {
            param.key.as_deref() == Some(key) && param.applies_to.as_deref() == Some(surface_kind)
        })
        .into_iter()
        .next()
        .or_else(|| self.surface_parameter(surface_kind, key))
    }

    /// The global setting `key` (`rootParameter`).
    pub fn root_parameter(&self, key: &str) -> Option<&ConfigParam> {
        self.params_in(ConfigScope::Root, |param| param.key.as_deref() == Some(key))
            .into_iter()
            .next()
    }

    /// The option `key` of a Module (`moduleParameter`).
    pub fn module_parameter(&self, module_type: &str, key: &str) -> Option<&ConfigParam> {
        self.params_in(ConfigScope::Module, |param| {
            param.module.as_deref() == Some(module_type) && param.key.as_deref() == Some(key)
        })
        .into_iter()
        .next()
    }
}

// ---------------------------------------------------------------------------------------------
// Storage path of a parameter in the configuration document
// ---------------------------------------------------------------------------------------------

/// Where the configuration document stores a `document = "config"` parameter that does not belong
/// to an instance: `behavior.*` at the root, `launcher.*` in the `[launcher]` table,
/// `<type>.defaults.*` under `defaults.<type>`, and `modules.<node>.*` under
/// `defaults.modules.<Module type>` (the real type of the node, which differs from its id for
/// `modules.tray`). An instance property (`bar.name`) depends on the instance: `None`.
///
/// The final key is the registry `key`, failing that the last segment of the id.
pub fn config_path(registry: &Registry, param: &Param) -> Option<Vec<String>> {
    if param.document != "config" {
        return None;
    }
    let key = param
        .key
        .clone()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| last_segment(&param.id).to_owned());
    let segments: Vec<&str> = param.id.split('.').collect();
    match segments.as_slice() {
        ["behavior", ..] => Some(vec![key]),
        ["launcher", ..] => Some(vec!["launcher".into(), key]),
        ["modules", node, ..] => {
            let node_id = format!("modules.{node}");
            let module = registry
                .nodes()
                .iter()
                .find(|candidate| candidate.id == node_id && is_module_catalog_node(candidate))
                .map_or_else(|| (*node).to_owned(), module_real_type);
            Some(vec!["defaults".into(), "modules".into(), module, key])
        }
        [surface, "defaults", ..] => Some(vec!["defaults".into(), (*surface).to_owned(), key]),
        _ => None,
    }
}

/// The value at `path` in the configuration document.
pub fn config_value<'a>(
    config: &'a serde_json::Value,
    path: &[String],
) -> Option<&'a serde_json::Value> {
    path.iter().try_fold(config, |value, key| value.get(key))
}

/// Writes `value` at `path`, creating the missing intermediate objects. An intermediate that is
/// not an object is replaced: a registry path always has objects for parents.
pub fn set_config_value(config: &mut serde_json::Value, path: &[String], value: serde_json::Value) {
    let mut current = config;
    for key in path {
        if !current.is_object() {
            *current = serde_json::Value::Object(serde_json::Map::new());
        }
        let Some(object) = current.as_object_mut() else {
            return;
        };
        current = object.entry(key.clone()).or_insert(serde_json::Value::Null);
    }
    *current = value;
}

/// Removes the value at `path` (the parameter returns to its produced default: an absent key reads
/// as the registry default) and the parent objects that became empty. Returns true if a
/// value was removed.
pub fn remove_config_value(config: &mut serde_json::Value, path: &[String]) -> bool {
    let Some((last, parents)) = path.split_last() else {
        return false;
    };
    fn remove(value: &mut serde_json::Value, parents: &[String], last: &str) -> bool {
        let Some(object) = value.as_object_mut() else {
            return false;
        };
        match parents.split_first() {
            None => object.remove(last).is_some(),
            Some((head, rest)) => {
                let Some(child) = object.get_mut(head) else {
                    return false;
                };
                let removed = remove(child, rest, last);
                if removed && child.as_object().is_some_and(serde_json::Map::is_empty) {
                    object.remove(head);
                }
                removed
            }
        }
    }
    remove(config, parents, last)
}

#[cfg(test)]
mod path_tests {
    use serde_json::json;

    use super::*;

    fn registry() -> Registry {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        Registry::from_value(&value).unwrap()
    }

    fn path_of(registry: &Registry, id: &str) -> Option<Vec<String>> {
        config_path(registry, registry.param(id).unwrap())
    }

    #[test]
    fn root_defaults_and_module_options_live_where_the_config_document_keeps_them() {
        let registry = registry();
        assert_eq!(
            path_of(&registry, "behavior.hide-taskbar").unwrap(),
            ["hide_taskbar"]
        );
        assert_eq!(
            path_of(&registry, "dock.defaults.thickness").unwrap(),
            ["defaults", "dock", "thickness"]
        );
        assert_eq!(
            path_of(&registry, "modules.label.text").unwrap(),
            ["defaults", "modules", "label", "text"]
        );
    }

    #[test]
    fn the_launcher_keeps_its_options_in_its_own_root_table() {
        let registry = registry();
        for (id, key) in [
            ("launcher.enabled", "enabled"),
            ("launcher.shortcut", "shortcut"),
            ("launcher.presentation", "presentation"),
            ("launcher.width", "width"),
            ("launcher.fullscreen", "fullscreen"),
        ] {
            assert_eq!(path_of(&registry, id).unwrap(), ["launcher", key], "{id}");
        }
        let schema = ConfigSchema::from_registry(&registry);
        let launcher = schema.params_in(ConfigScope::Launcher, |_| true);
        assert_eq!(launcher.len(), 5);
        // Every one applies without a restart, under its own table.
        assert!(launcher.iter().all(|param| param.live));
        assert_eq!(schema.live_options().settings.len(), 5);
        // Neither a surface property nor a `behavior.*` setting.
        assert!(
            schema
                .params_in(ConfigScope::Surface, |param| param.applies_to.as_deref()
                    == Some("launcher"))
                .is_empty()
        );
        assert!(schema.root_parameter("enabled").is_none());
    }

    #[test]
    fn an_instance_property_and_a_theme_parameter_have_no_fixed_path() {
        let registry = registry();
        assert_eq!(path_of(&registry, "dock.name"), None);
        let theme = registry
            .params()
            .iter()
            .find(|param| param.document == "theme")
            .unwrap();
        assert_eq!(config_path(&registry, theme), None);
    }

    #[test]
    fn values_are_read_and_written_along_a_path_creating_the_parents() {
        let mut config = json!({ "defaults": { "dock": { "thickness": 60 } } });
        let path: Vec<String> = ["defaults", "dock", "thickness"].map(str::to_owned).into();
        assert_eq!(config_value(&config, &path), Some(&json!(60)));
        set_config_value(&mut config, &path, json!(72));
        assert_eq!(config["defaults"]["dock"]["thickness"], 72);

        let deep: Vec<String> = ["defaults", "modules", "clock", "format"]
            .map(str::to_owned)
            .into();
        assert_eq!(config_value(&config, &deep), None);
        set_config_value(&mut config, &deep, json!("HH:mm"));
        assert_eq!(config["defaults"]["modules"]["clock"]["format"], "HH:mm");
        assert_eq!(
            config["defaults"]["dock"]["thickness"], 72,
            "the rest is intact"
        );

        let mut empty = json!(null);
        set_config_value(&mut empty, &["hide_taskbar".to_owned()], json!(true));
        assert_eq!(empty, json!({ "hide_taskbar": true }));
    }

    #[test]
    fn removing_a_value_prunes_the_parents_it_leaves_empty() {
        let mut config = json!({
            "hide_taskbar": true,
            "defaults": { "dock": { "thickness": 60 }, "bar": { "thickness": 44 } },
        });
        let path =
            |keys: &[&str]| -> Vec<String> { keys.iter().map(|key| (*key).to_owned()).collect() };
        assert!(remove_config_value(
            &mut config,
            &path(&["defaults", "dock", "thickness"])
        ));
        assert_eq!(
            config,
            json!({ "hide_taskbar": true, "defaults": { "bar": { "thickness": 44 } } }),
            "the empty `dock` table goes, `bar` stays"
        );
        assert!(remove_config_value(
            &mut config,
            &path(&["defaults", "bar", "thickness"])
        ));
        assert_eq!(
            config,
            json!({ "hide_taskbar": true }),
            "the empty `defaults` goes too"
        );
        assert!(!remove_config_value(
            &mut config,
            &path(&["defaults", "bar", "thickness"])
        ));
        assert!(!remove_config_value(
            &mut config,
            &path(&["fullscreen_saving"])
        ));
        assert!(remove_config_value(&mut config, &path(&["hide_taskbar"])));
        assert_eq!(config, json!({}));
        assert!(!remove_config_value(&mut config, &[]));
    }
}
