//! Rows of the Gates page list: real settings of the canonical registry, as the core sends them
//! (`SettingsSnapshot.registry`) and as `loof-settings-model` reads them. Without GPUI.

use loof_settings_model::Registry;
use loof_settings_model::registry::Param;
use serde_json::Value;

/// Number of rows in the list of the "scrolling" prerequisite (point 3).
pub const ROW_COUNT: usize = 400;

/// The simple widget displayed to the right of a row, according to the setting's `kind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Widget {
    /// Switch (`bool`).
    Toggle(bool),
    /// Color swatch (literal `color` `#rrggbb`).
    Swatch(u32),
    /// Choice value (`enum`): a text chip.
    Chip(String),
    /// Everything else: the default value as text.
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub id: String,
    pub widget: Widget,
}

/// Where the rows come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Registry of the core snapshot.
    Core,
    /// Registry compiled into the binary, when the core is not joined.
    Compiled,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Core => "core snapshot",
            Self::Compiled => "compiled registry (core not reached)",
        }
    }
}

/// Reads the JSON registry and draws `count` rows from it: the active settings in declaration
/// order, taken again in a loop if the registry has fewer.
pub fn rows_from_registry(registry: &Value, count: usize) -> Result<Vec<Row>, String> {
    let registry = Registry::from_value(registry).map_err(|error| error.to_string())?;
    let params: Vec<&Param> = registry
        .params()
        .iter()
        .filter(|param| param.status.is_empty() || param.status == "active")
        .collect();
    if params.is_empty() {
        return Err("the registry has no active parameter".into());
    }
    Ok((0..count)
        .map(|position| row_of(params[position % params.len()]))
        .collect())
}

/// The registry compiled into the binary (`loof-registry`), in the snapshot format.
pub fn compiled_registry() -> Value {
    loof_registry::Registry.to_json()
}

fn row_of(param: &Param) -> Row {
    let widget = match param.kind.as_str() {
        "bool" => Widget::Toggle(matches!(param.default.as_str(), "true" | "1")),
        "color" => match parse_hex(&param.default) {
            Some(rgb) => Widget::Swatch(rgb),
            None => Widget::Text(param.default.clone()),
        },
        "enum" => Widget::Chip(param.default.clone()),
        _ => Widget::Text(param.default.clone()),
    };
    Row {
        label: if param.label.is_empty() {
            param.id.clone()
        } else {
            param.label.clone()
        },
        id: param.id.clone(),
        widget,
    }
}

/// `#rrggbb` or `#rgb` into `0xrrggbb`.
fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    match digits.len() {
        6 => u32::from_str_radix(digits, 16).ok(),
        3 => {
            let value = u32::from_str_radix(digits, 16).ok()?;
            let (r, g, b) = ((value >> 8) & 0xf, (value >> 4) & 0xf, value & 0xf);
            Some(((r * 0x11) << 16) | ((g * 0x11) << 8) | (b * 0x11))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn widgets_follow_the_parameter_kind() {
        let registry = json!({"params": [
            {"id": "a.on", "kind": "bool", "label": "On", "default": "true", "status": "active"},
            {"id": "a.color", "kind": "color", "label": "Tint", "default": "#336699"},
            {"id": "a.alias", "kind": "color", "default": "{a.color}"},
            {"id": "a.mode", "kind": "enum", "label": "Mode", "default": "fill"},
            {"id": "a.gap", "kind": "length", "label": "Gap", "default": "8px"},
            {"id": "a.old", "kind": "bool", "default": "true", "status": "retired"},
        ]});
        let rows = rows_from_registry(&registry, 5).unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].widget, Widget::Toggle(true));
        assert_eq!(rows[1].widget, Widget::Swatch(0x336699));
        // Color alias: not a literal color, displayed as text; with no label, the id.
        assert_eq!(rows[2].widget, Widget::Text("{a.color}".into()));
        assert_eq!(rows[2].label, "a.alias");
        assert_eq!(rows[3].widget, Widget::Chip("fill".into()));
        assert_eq!(rows[4].widget, Widget::Text("8px".into()));
    }

    #[test]
    fn a_short_registry_is_repeated_to_fill_the_list() {
        let registry = json!({"params": [
            {"id": "a", "kind": "bool", "default": "false"},
            {"id": "b", "kind": "bool", "default": "true"},
        ]});
        let rows = rows_from_registry(&registry, 5).unwrap();
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "a", "b", "a"]);
    }

    #[test]
    fn an_empty_registry_is_an_error() {
        assert!(rows_from_registry(&json!({"params": []}), 3).is_err());
        assert!(rows_from_registry(&json!({"params": "x"}), 3).is_err());
    }

    #[test]
    fn hex_colors_accept_short_and_long_forms() {
        assert_eq!(parse_hex("#fff"), Some(0xffffff));
        assert_eq!(parse_hex("#1a2b3c"), Some(0x1a2b3c));
        assert_eq!(parse_hex("#12"), None);
        assert_eq!(parse_hex("red"), None);
    }

    /// The registry actually compiled provides at least 400 active settings: the list of the Gates
    /// page does not have to repeat rows.
    #[test]
    fn the_compiled_registry_fills_the_list_without_repeating() {
        let registry = compiled_registry();
        let rows = rows_from_registry(&registry, ROW_COUNT).unwrap();
        assert_eq!(rows.len(), ROW_COUNT);
        let distinct: std::collections::HashSet<&str> =
            rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(distinct.len(), ROW_COUNT);
    }
}
