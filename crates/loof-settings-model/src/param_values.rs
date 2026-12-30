//! Reading and writing a registry parameter in the draft that carries it, in its textual form.
//!
//! This is what the `kind` widget engine asks of the model: "the value of
//! `dock.defaults.thickness`", "write `72` into `dock.defaults.thickness`", without the view
//! knowing in which document or under which key the parameter is stored.
//!
//! - a `document = "theme"` parameter lives in the values of the Theme draft (strings); the value
//!   read is the **effective** value (inheritance resolved) and the write is normalized by the
//!   engine: going back to the inherited value removes the override ([`crate::engine::set_value`]);
//! - a `document = "config"` parameter lives in the JSON configuration document, at the path given
//!   by [`crate::config_schema::config_path`]; an absent key reads as the registry default. The
//!   textual form follows the JSON type: a boolean is written `true` or `false`, a number in
//!   decimal, the rest as a string.
//!
//! Instance parameters (`bar.name`) and Effect parameters (`document = "effect"`) have no fixed
//! place: they go back to the Objects and Effects pages and are rejected here.

use std::fmt;

use serde_json::{Number, Value};

use crate::config_schema::{config_path, config_value, remove_config_value, set_config_value};
use crate::engine;
use crate::state::SettingsModel;

/// Why a parameter cannot be read or written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParamError {
    Unknown(String),
    /// The parameter has no fixed place in a draft (instance, Effect).
    Unsupported(String),
    /// The value does not fit the parameter's `kind`.
    InvalidValue {
        id: String,
        raw: String,
        expected: &'static str,
    },
    Engine(String),
}

impl fmt::Display for ParamError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(id) => write!(formatter, "unknown parameter \"{id}\""),
            Self::Unsupported(id) => write!(
                formatter,
                "parameter \"{id}\" has no fixed place in a draft (instance or Effect parameter)"
            ),
            Self::InvalidValue { id, raw, expected } => {
                write!(
                    formatter,
                    "\"{raw}\" is not {expected} (parameter \"{id}\")"
                )
            }
            Self::Engine(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ParamError {}

/// The textual form of a JSON number: without a decimal if it is a whole number.
fn number_text(number: &Number) -> String {
    if let Some(integer) = number.as_i64() {
        integer.to_string()
    } else if let Some(unsigned) = number.as_u64() {
        unsigned.to_string()
    } else {
        number.as_f64().map_or_else(String::new, |float| {
            if float.fract() == 0. && float.abs() < 1e15 {
                format!("{float:.0}")
            } else {
                float.to_string()
            }
        })
    }
}

pub(crate) fn json_text(value: &Value) -> String {
    match value {
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number_text(number),
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The JSON value that `raw` writes for a configuration parameter of this `kind`.
pub(crate) fn json_of(kind: &str, id: &str, raw: &str) -> Result<Value, ParamError> {
    let invalid = |expected: &'static str| ParamError::InvalidValue {
        id: id.to_owned(),
        raw: raw.to_owned(),
        expected,
    };
    match kind {
        "bool" => match raw {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(invalid("true or false")),
        },
        "integer" => raw
            .trim()
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_| invalid("a whole number")),
        "number" | "length" | "percent" | "duration" => {
            let text = raw.trim();
            if let Ok(integer) = text.parse::<i64>() {
                return Ok(Value::from(integer));
            }
            text.parse::<f64>()
                .ok()
                .filter(|float| float.is_finite())
                .and_then(Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| invalid("a number"))
        }
        _ => Ok(Value::String(raw.to_owned())),
    }
}

impl SettingsModel {
    /// The current value (draft) of parameter `id`, in textual form.
    pub fn param_value(&self, id: &str) -> Result<String, ParamError> {
        let registry = self.registry();
        let param = registry
            .param(id)
            .ok_or_else(|| ParamError::Unknown(id.to_owned()))?;
        match param.document.as_str() {
            "theme" => engine::resolve(registry, self.theme().values(), id)
                .map(|resolved| resolved.value)
                .map_err(|error| ParamError::Engine(error.to_string())),
            "config" => {
                let path = config_path(registry, param)
                    .ok_or_else(|| ParamError::Unsupported(id.to_owned()))?;
                Ok(config_value(self.config().draft(), &path)
                    .map_or_else(|| param.default.clone(), json_text))
            }
            _ => Err(ParamError::Unsupported(id.to_owned())),
        }
    }

    /// The saved value (baseline) of a configuration parameter, in textual form: what the file
    /// holds, not the draft being edited. Home reads it, since it states what runs.
    pub fn saved_param_value(&self, id: &str) -> Result<String, ParamError> {
        let registry = self.registry();
        let param = registry
            .param(id)
            .ok_or_else(|| ParamError::Unknown(id.to_owned()))?;
        let path = config_path(registry, param)
            .filter(|_| param.document == "config")
            .ok_or_else(|| ParamError::Unsupported(id.to_owned()))?;
        Ok(config_value(self.config().baseline(), &path)
            .map_or_else(|| param.default.clone(), json_text))
    }

    /// Writes `raw` into the draft that carries `id`. The draft does not change if the value is
    /// rejected.
    pub fn set_param_value(&mut self, id: &str, raw: &str) -> Result<(), ParamError> {
        let registry = self.registry();
        let param = registry
            .param(id)
            .ok_or_else(|| ParamError::Unknown(id.to_owned()))?;
        match param.document.as_str() {
            "theme" => {
                // A layer's missing id falls through to the Themes below it, not to the registry
                // default the engine resolves: normalizing would drop a value equal to that
                // default and let the base's value win on the surfaces.
                let layer = self
                    .edited_document()
                    .is_some_and(|document| document.entry.is_layer());
                let next = if layer {
                    let mut next = self.theme().values().clone();
                    next.insert(id.to_owned(), raw.to_owned());
                    next
                } else {
                    engine::set_value(registry, self.theme().values(), id, raw)
                        .map_err(|error| ParamError::Engine(error.to_string()))?
                };
                self.theme_mut().set_values(next);
                Ok(())
            }
            "config" => {
                let path = config_path(registry, param)
                    .ok_or_else(|| ParamError::Unsupported(id.to_owned()))?;
                let value = json_of(&param.kind, id, raw)?;
                // A key absent from the baseline reads as the product default: going back to it
                // removes the key instead of materializing the default in the document,
                // which would otherwise see a change where the effective value does not move.
                let back_to_default = config_value(self.config().baseline(), &path).is_none()
                    && json_of(&param.kind, id, &param.default)
                        .is_ok_and(|default| default == value);
                self.config_mut().edit(|config| {
                    if back_to_default {
                        remove_config_value(config, &path);
                    // Rewriting the value already there does not make the draft a change.
                    } else if config_value(config, &path) != Some(&value) {
                        set_config_value(config, &path, value);
                    }
                });
                Ok(())
            }
            _ => Err(ParamError::Unsupported(id.to_owned())),
        }
    }
}

/// The state of a configuration parameter row: what the row grammar of the settings
/// pages shows (value, product default, modified here).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigParamState {
    /// The effective value of the draft, in textual form.
    pub value: String,
    /// The product default, as the registry declares it.
    pub default: String,
    /// The effective value is the product default (key absent, or equal to it).
    pub is_default: bool,
    /// The draft document carries the key (a written override).
    pub explicit: bool,
    /// The draft differs from the baseline for this parameter: "modified here".
    pub modified: bool,
}

impl SettingsModel {
    /// The state of a configuration row, `Unsupported` for a parameter with no fixed place in the
    /// document (Theme, instance, Effect).
    pub fn config_param_state(&self, id: &str) -> Result<ConfigParamState, ParamError> {
        let registry = self.registry();
        let param = registry
            .param(id)
            .ok_or_else(|| ParamError::Unknown(id.to_owned()))?;
        let path = config_path(registry, param)
            .filter(|_| param.document == "config")
            .ok_or_else(|| ParamError::Unsupported(id.to_owned()))?;
        let draft = config_value(self.config().draft(), &path);
        let value = draft.map_or_else(|| param.default.clone(), json_text);
        let default = json_of(&param.kind, id, &param.default).ok();
        let effective = draft.cloned().or_else(|| default.clone());
        Ok(ConfigParamState {
            is_default: effective.is_some() && effective == default,
            explicit: draft.is_some(),
            modified: draft != config_value(self.config().baseline(), &path),
            default: param.default.clone(),
            value,
        })
    }

    /// The **saved** value of a configuration parameter, in textual form: what the last save holds,
    /// `None` when its key is absent there (the row then follows its default). What `Undo` of a
    /// Launcher row restores ([`Self::launcher_row_window`](crate::SettingsModel::launcher_row_window)).
    pub fn config_param_saved(&self, id: &str) -> Result<Option<String>, ParamError> {
        let registry = self.registry();
        let param = registry
            .param(id)
            .ok_or_else(|| ParamError::Unknown(id.to_owned()))?;
        let path = config_path(registry, param)
            .filter(|_| param.document == "config")
            .ok_or_else(|| ParamError::Unsupported(id.to_owned()))?;
        Ok(config_value(self.config().baseline(), &path).map(json_text))
    }

    /// The path that the core gives to the validation problems of a configuration parameter
    /// (`hide_taskbar`, `defaults.dock.thickness`): the storage path, segments joined by a
    /// dot.
    pub fn config_issue_path(&self, id: &str) -> Option<String> {
        let registry = self.registry();
        let param = registry.param(id)?;
        config_path(registry, param).map(|path| path.join("."))
    }

    /// Brings a configuration parameter back to its product default: the key is removed from the
    /// draft (the default is not materialized, it keeps following the product).
    /// No effect, and no draft version change, if the key is already absent.
    pub fn reset_param_value(&mut self, id: &str) -> Result<(), ParamError> {
        let registry = self.registry();
        let param = registry
            .param(id)
            .ok_or_else(|| ParamError::Unknown(id.to_owned()))?;
        let path = config_path(registry, param)
            .filter(|_| param.document == "config")
            .ok_or_else(|| ParamError::Unsupported(id.to_owned()))?;
        if config_value(self.config().draft(), &path).is_some() {
            self.config_mut().edit(|config| {
                remove_config_value(config, &path);
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn numbers_read_back_without_a_decimal_point_when_whole() {
        assert_eq!(json_text(&json!(60)), "60");
        assert_eq!(json_text(&json!(60.0)), "60");
        assert_eq!(json_text(&json!(1.5)), "1.5");
        assert_eq!(json_text(&json!(true)), "true");
        assert_eq!(json_text(&json!("bottom")), "bottom");
    }

    fn model_with_layer() -> SettingsModel {
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&crate::Snapshot {
                revision: "r1".into(),
                config: json!({}),
                registry: loof_registry::Registry.to_json(),
                appearance: json!({
                    "available": true,
                    "library": {
                        "active_theme": "gloof",
                        "active_layers": ["wide"],
                        "themes": [
                            {
                                "id": "gloof", "name": "Gloof", "kind": "base",
                                "values": { "dock.items.icon-size": "40px" }
                            },
                            {
                                "id": "wide", "name": "Wide dock", "kind": "layer",
                                "values": { "dock.items.icon-size": "48px" }
                            }
                        ],
                        "stack": []
                    }
                }),
                effects: json!({ "available": false }),
            })
            .unwrap();
        model
    }

    #[test]
    fn a_base_theme_value_back_at_its_default_drops_the_override() {
        let mut model = model_with_layer();
        model.open_document("gloof").unwrap();
        model
            .set_param_value("dock.items.icon-size", "32px")
            .unwrap();
        assert_eq!(model.theme().values().get("dock.items.icon-size"), None);
        assert_eq!(model.param_value("dock.items.icon-size").unwrap(), "32px");
    }

    // A layer's missing id falls through to the Themes below it: the registry default written in
    // a layer stays, or the base's 40 px would win on the surfaces.
    #[test]
    fn a_layer_keeps_a_value_equal_to_the_registry_default() {
        let mut model = model_with_layer();
        model.open_document("wide").unwrap();
        model
            .set_param_value("dock.items.icon-size", "32px")
            .unwrap();
        assert_eq!(
            model.theme().values().get("dock.items.icon-size"),
            Some(&"32px".to_owned())
        );
    }

    #[test]
    fn a_value_is_written_as_the_json_type_of_its_kind() {
        assert_eq!(json_of("bool", "x", "true").unwrap(), json!(true));
        assert_eq!(json_of("integer", "x", " 12 ").unwrap(), json!(12));
        assert_eq!(json_of("number", "x", "72").unwrap(), json!(72));
        assert_eq!(json_of("number", "x", "0.5").unwrap(), json!(0.5));
        assert_eq!(json_of("enum", "x", "bottom").unwrap(), json!("bottom"));
        assert!(json_of("bool", "x", "yes").is_err());
        assert!(json_of("integer", "x", "1.5").is_err());
        assert!(json_of("number", "x", "NaN").is_err());
        assert!(json_of("number", "x", "").is_err());
    }
}
