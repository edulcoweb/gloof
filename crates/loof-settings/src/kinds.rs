//! The `kind` → kit widget table: Settings contains no code specific to a setting, it
//! provides one widget per registry `kind`, and a test checks that each `kind` has one. A single
//! case goes through `widget = "custom:<name>"`, declared and tested.
//!
//! A `kind` whose widget does not yet exist in the kit is **explicitly** [`KindWidget::NotPorted`],
//! with the reason and the batch that delivers it: never a silent absence. When a widget arrives,
//! the entry changes and the exhaustiveness test keeps covering the registry.
//!
//! | `kind`                                          | kit widget                            |
//! | ----------------------------------------------- | ------------------------------------- |
//! | `bool`                                          | [`Switch`](loof_gpui_kit::switch)     |
//! | `color`                                         | [`ColorPicker`](loof_gpui_kit::color_picker) |
//! | `length` `number` `integer` `percent` `duration`| [`Slider`](loof_gpui_kit::slider) with numeric field |
//! | `enum` `material`                               | cards (≤ 3 choices) or dropdown list, according to the model's `engine::widget_for` |
//! | `set`                                           | [`Chips`](loof_gpui_kit::chips): one checkable chip per value |
//! | `widget = "custom:material-grid"` `"custom:glass-preset-grid"` | grid of previewed tiles (Theme editor, `theme::controls`) |
//! | `easing` `font` `weight` `text` `shadow` `border` `string` | [`TextInput`](loof_gpui_kit::text_input) |
//! | `string_list`                                   | ordered list of closed values (`objects/lists.rs`) |
//! | `string_map`                                    | one text field per allowed key (`objects/lists.rs`) |
//! | `module_list`                                   | composition of an instance's areas (`objects/modules.rs`) |
//! | `pinned_list`                                   | not ported: migration only, never shown |

use loof_settings_model::registry::Param;

/// The kit widget that edits a `kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindWidget {
    Switch,
    ColorPicker,
    /// Slider with numeric field (the value may carry a unit: `20px`).
    Slider,
    /// Closed choice: cards or dropdown list depending on the number of options.
    Choice,
    /// Several closed choices at once: one checkable chip per option.
    Chips,
    /// Single-line text field.
    TextField,
    /// Grid of previewed tiles: `custom:material-grid` and `custom:glass-preset-grid` (Theme
    /// editor, `theme::controls`).
    Grid,
    /// Ordered list of closed values: move up, move down, remove, add (Objects).
    StringList,
    /// String table: one text field per allowed key (Objects).
    StringMap,
    /// The areas of an instance and their Modules (Objects › Modules).
    ModuleComposition,
    /// No widget in the kit yet: the page displays the value read-only with this
    /// reason.
    NotPorted(&'static str),
}

impl KindWidget {
    /// The widget name, for the demonstration page and the messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::Switch => "Switch",
            Self::ColorPicker => "ColorPicker",
            Self::Slider => "Slider",
            Self::Choice => "ChoiceCards / Select",
            Self::Chips => "Chips",
            Self::TextField => "TextInput",
            Self::Grid => "preview tile grid",
            Self::StringList => "string list editor",
            Self::StringMap => "string map editor",
            Self::ModuleComposition => "zone composition",
            Self::NotPorted(_) => "not ported",
        }
    }
}

/// The pinned-application lists serve only for migration: Settings never shows
/// them, no editor is ported.
const PINNED_LIST: KindWidget = KindWidget::NotPorted("migration only, never shown in Objects");

/// The table: exactly the [`WIDGET_KINDS`], in the same order.
pub const TABLE: [(&str, KindWidget); 21] = [
    ("color", KindWidget::ColorPicker),
    ("length", KindWidget::Slider),
    ("number", KindWidget::Slider),
    ("percent", KindWidget::Slider),
    ("duration", KindWidget::Slider),
    ("easing", KindWidget::TextField),
    ("bool", KindWidget::Switch),
    ("enum", KindWidget::Choice),
    ("set", KindWidget::Chips),
    ("material", KindWidget::Choice),
    ("shadow", KindWidget::TextField),
    ("border", KindWidget::TextField),
    ("font", KindWidget::TextField),
    ("weight", KindWidget::TextField),
    ("text", KindWidget::TextField),
    ("integer", KindWidget::Slider),
    ("string", KindWidget::TextField),
    ("string_list", KindWidget::StringList),
    ("string_map", KindWidget::StringMap),
    ("module_list", KindWidget::ModuleComposition),
    ("pinned_list", PINNED_LIST),
];

/// The widget of a `kind`, `None` for a `kind` unknown to the table.
pub fn widget_of_kind(kind: &str) -> Option<KindWidget> {
    TABLE
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, widget)| *widget)
}

/// The widget of a setting: the `custom:<name>` escape hatch wins (material and glass preset
/// grids, ported with the Theme editor), otherwise its `kind`. An unknown `custom:` stays
/// explicitly not ported.
pub fn widget_for_param(param: &Param) -> Option<KindWidget> {
    match param.widget.as_deref() {
        Some("custom:material-grid" | "custom:glass-preset-grid") => Some(KindWidget::Grid),
        Some(widget) if widget.starts_with("custom:") => {
            Some(KindWidget::NotPorted("custom widget not ported"))
        }
        _ => widget_of_kind(&param.kind),
    }
}

/// The widget family that the model's engine (`engine::widget_for`) expects for a setting,
/// to check that the table and the engine say the same thing.
#[cfg(test)]
fn family_of_spec(spec: &loof_settings_model::engine::WidgetSpec) -> KindWidget {
    use loof_settings_model::engine::WidgetSpec as Spec;
    match spec {
        Spec::Color => KindWidget::ColorPicker,
        Spec::Switch => KindWidget::Switch,
        Spec::Cards { .. } | Spec::Select { .. } => KindWidget::Choice,
        Spec::Set { .. } => KindWidget::Chips,
        Spec::Slider { .. } => KindWidget::Slider,
        Spec::Text => KindWidget::TextField,
        Spec::Grid { .. } => KindWidget::Grid,
        Spec::List => KindWidget::StringList,
        Spec::Map => KindWidget::StringMap,
        Spec::ModuleList => KindWidget::ModuleComposition,
        Spec::PinnedList => PINNED_LIST,
    }
}

/// A numeric value with its unit: `20px` → `(20.0, "px")`, `72` → `(72.0, "")`, `50%` →
/// `(50.0, "%")`. `None` for a value that is not a number followed by a unit (`auto`,
/// `calc(…)`, a `{id}` reference): the page then displays it read-only.
pub fn split_number(raw: &str) -> Option<(f64, String)> {
    let raw = raw.trim();
    let end = raw
        .char_indices()
        .find(|(index, character)| {
            !(character.is_ascii_digit()
                || *character == '.'
                || (*index == 0 && matches!(character, '-' | '+')))
        })
        .map_or(raw.len(), |(index, _)| index);
    let (number, unit) = raw.split_at(end);
    if !unit
        .chars()
        .all(|character| character.is_ascii_alphabetic() || character == '%')
    {
        return None;
    }
    let value: f64 = number.parse().ok()?;
    value.is_finite().then(|| (value, unit.to_owned()))
}

/// The text of a number rewritten into the draft: without a decimal if it is whole, otherwise at
/// most four useful decimals.
pub fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 {
        return format!("{:.0}", value.round());
    }
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use loof_settings_model::Registry;
    use loof_settings_model::engine::{self, WIDGET_KINDS};

    use super::*;

    fn compiled_registry() -> Registry {
        Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
    }

    #[test]
    fn the_table_covers_exactly_the_closed_list_of_kinds() {
        let table: Vec<&str> = TABLE.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(table, WIDGET_KINDS, "same kinds, same order");
        for kind in WIDGET_KINDS {
            assert!(widget_of_kind(kind).is_some(), "no widget for kind {kind}");
        }
        assert_eq!(widget_of_kind("hologram"), None);
    }

    #[test]
    fn every_kind_of_the_real_registry_has_an_entry() {
        let registry = compiled_registry();
        assert!(!registry.params().is_empty());
        let mut missing = Vec::new();
        for param in registry.params() {
            if widget_for_param(param).is_none() {
                missing.push(format!("{} ({})", param.id, param.kind));
            }
        }
        assert!(missing.is_empty(), "kinds without a widget: {missing:?}");
    }

    #[test]
    fn the_table_agrees_with_the_model_engine_for_every_parameter() {
        let registry = compiled_registry();
        for param in registry.params() {
            let spec = engine::widget_for(param).unwrap_or_else(|error| panic!("{error}"));
            let expected = family_of_spec(&spec);
            let actual = widget_for_param(param).unwrap();
            match (expected, actual) {
                (KindWidget::NotPorted(_), KindWidget::NotPorted(_)) => {}
                (expected, actual) => {
                    assert_eq!(actual, expected, "{} ({})", param.id, param.kind);
                }
            }
        }
    }

    #[test]
    fn a_number_keeps_its_unit_through_a_round_trip() {
        assert_eq!(split_number("20px"), Some((20., "px".into())));
        assert_eq!(split_number("72"), Some((72., String::new())));
        assert_eq!(split_number(" 50% "), Some((50., "%".into())));
        assert_eq!(split_number("-4.5em"), Some((-4.5, "em".into())));
        assert_eq!(split_number("200ms"), Some((200., "ms".into())));
        assert_eq!(split_number("auto"), None);
        assert_eq!(split_number("calc(1px + 2px)"), None);
        assert_eq!(split_number("{shape.radius}"), None);
        assert_eq!(split_number(""), None);
        assert_eq!(format_number(20.), "20");
        assert_eq!(format_number(0.30000000000000004), "0.3");
        assert_eq!(format_number(1.5), "1.5");
        assert_eq!(format_number(-4.5), "-4.5");
    }

    #[test]
    fn not_ported_kinds_are_explicit_and_say_why() {
        let not_ported: Vec<&str> = TABLE
            .iter()
            .filter(|(_, widget)| matches!(widget, KindWidget::NotPorted(_)))
            .map(|(kind, _)| *kind)
            .collect();
        assert_eq!(not_ported, ["pinned_list"]);
        for (_, widget) in TABLE {
            if let KindWidget::NotPorted(reason) = widget {
                assert!(!reason.is_empty());
            }
        }
    }

    #[test]
    fn a_custom_widget_wins_over_the_kind() {
        let registry = compiled_registry();
        let custom: Vec<&Param> = registry
            .params()
            .iter()
            .filter(|param| {
                param
                    .widget
                    .as_deref()
                    .is_some_and(|widget| widget.starts_with("custom:"))
            })
            .collect();
        assert!(!custom.is_empty(), "the registry declares custom widgets");
        for param in custom {
            // The registry's two grids are ported; another `custom:` would be explicitly
            // not ported, never silently absent.
            assert_eq!(
                widget_for_param(param),
                Some(KindWidget::Grid),
                "{}",
                param.id
            );
        }
    }
}
