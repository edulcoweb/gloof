//! Dead levers: a setting that has no effect here.
//!
//! The short lists, the exceptions and the sentences leave a dead lever out; Every value keeps
//! it and says why in its From column, in the registry's own words:
//!
//! | Registry                                              | From column                          |
//! | ----------------------------------------------------- | ------------------------------------ |
//! | `when = "x in [blur, custom-glass]"`, `x` is Thin     | `Needs Custom Blur or Custom Glass`  |
//! | `...border.color` with `...border.width` at 0         | `Border width is 0`                  |
//! | `status = "orphan"`                                   | `Unused`                       |
//!
//! The condition is read on the stacked values (the edited document under the layers that mask it),
//! which is what the shell draws. The `toggle` of a node is not a dead lever: a chip that is off is
//! a notice with its own action (`Turn on for Battery`), not a setting that does nothing.

use super::source::LookInput;
use crate::engine::{self, Values};
use crate::registry::{Param, Registry};

/// Why a setting has no effect here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeadReason {
    /// The setting is orphan: nothing reads it. Only `density.preset`, which serves as a
    /// decision, is never reported as such.
    Unused,
    /// A choice has to be made first: the registry `when` is `param in [values]`, `param == value`
    /// or `param = a or b`, and the value is not one of them.
    Needs {
        /// The setting that decides (`dock.background.material`).
        param: String,
        /// Its label (`Material`).
        label: String,
        /// The labels of the values that switch this setting on (`Custom Blur`, `Custom Glass`).
        values: Vec<String>,
    },
    /// The border has no width, so its color shows nowhere.
    BorderWidthZero,
    /// Any other condition of the registry that is not met.
    Inactive,
}

impl DeadReason {
    /// The words of the From column.
    pub fn words(&self) -> String {
        match self {
            Self::Unused => "Unused".to_owned(),
            Self::Needs { values, .. } => format!("Needs {}", join_or(values)),
            Self::BorderWidthZero => "Border width is 0".to_owned(),
            Self::Inactive => "Inactive here".to_owned(),
        }
    }

    /// The sentence after a gesture on a setting that is dead here: `Applies only when Material is
    /// Custom Blur or Custom Glass`. `None` for a reason that is not a choice to make.
    pub fn applies_only_when(&self) -> Option<String> {
        match self {
            Self::Needs { label, values, .. } => {
                Some(format!("Applies only when {label} is {}", join_or(values)))
            }
            _ => None,
        }
    }
}

fn join_or(words: &[String]) -> String {
    words.join(" or ")
}

/// Why the setting `id` has no effect on the stacked values of `input`, or `None` when it does.
///
/// Cost: the evaluation of one condition and one resolution per ancestor that has one; no full
/// resolve of the document.
pub fn dead_lever(input: &LookInput<'_>, id: &str) -> Option<DeadReason> {
    let registry = input.registry();
    let param = registry.param(id)?;
    if param.status == "orphan" && id != "density.preset" {
        return Some(DeadReason::Unused);
    }
    if let Some(reason) = unmet_when(registry, input.stacked(), param.when.as_deref()) {
        return Some(reason);
    }
    // The conditions of the nodes above are the setting's too (`when`, never `toggle`).
    let mut ancestor = id.rfind('.').map(|dot| &id[..dot]);
    while let Some(node_id) = ancestor {
        if let Some(node) = registry.node(node_id)
            && let Some(reason) = unmet_when(registry, input.stacked(), node.when.as_deref())
        {
            return Some(reason);
        }
        ancestor = node_id.rfind('.').map(|dot| &node_id[..dot]);
    }
    border_width_is_zero(registry, input.stacked(), param).then_some(DeadReason::BorderWidthZero)
}

/// The setting `id` depends on: the one its condition reads (`dock.background.material` for
/// a veil), that of a node above it (the same Material for what `Neon contours` holds), or the width
/// of the border for its colour. A page lists `id` under that setting, as its child. `None` for a
/// setting that depends on no other.
pub fn parent_of(registry: &Registry, id: &str) -> Option<String> {
    let param = registry.param(id)?;
    let reads = |when: Option<&str>| {
        let when = when?.trim().trim_start_matches('!').trim_start();
        let end = when
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
            .unwrap_or(when.len());
        (end > 0).then(|| when[..end].to_owned())
    };
    if let Some(parent) = reads(param.when.as_deref()) {
        return Some(parent);
    }
    let mut ancestor = id.rfind('.').map(|dot| &id[..dot]);
    while let Some(node_id) = ancestor {
        if let Some(parent) = registry
            .node(node_id)
            .and_then(|node| reads(node.when.as_deref()))
        {
            return Some(parent);
        }
        ancestor = node_id.rfind('.').map(|dot| &node_id[..dot]);
    }
    widths_of(registry, id).into_iter().next()
}

impl DeadReason {
    /// The setting cannot be edited because of another one, which brings it back: a page
    /// does not list it meanwhile. A setting nothing reads is not such a case.
    pub fn waits_for_a_parent(&self) -> bool {
        !matches!(self, Self::Unused)
    }
}

/// `...border.color[.side]` with `...border.width[.side]` at 0.
fn border_width_is_zero(registry: &Registry, values: &Values, param: &Param) -> bool {
    let widths = widths_of(registry, &param.id);
    !widths.is_empty()
        && widths.iter().all(|width_id| {
            let Ok(value) = engine::effective_value_of(registry, values, width_id) else {
                return false;
            };
            let value = value.trim().trim_end_matches("px").trim();
            value.parse::<f64>().is_ok_and(|width| width == 0.)
        })
}

/// The widths that go with a border color: the one setting `width_of` names, or, when the width is
/// a `compose` node of four sides (the Dock, the popups and the Launcher), its members,
/// of which the color shows none when all are at 0. Empty when the color has no width.
fn widths_of(registry: &Registry, color_id: &str) -> Vec<String> {
    let Some(width_id) = width_of(color_id) else {
        return Vec::new();
    };
    if registry.param(&width_id).is_some() {
        return vec![width_id];
    }
    let prefix = format!("{width_id}.");
    registry
        .node(&width_id)
        .filter(|node| node.compose.is_some())
        .map(|_| {
            registry
                .params()
                .iter()
                .filter(|param| param.id.starts_with(&prefix))
                .map(|param| param.id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The id of the width that goes with a border color: `dock.items.border.color` →
/// `dock.items.border.width`, `bar.frame.border.color.bottom` → `bar.frame.border.width.bottom`.
fn width_of(color_id: &str) -> Option<String> {
    let (head, side) = match color_id.rsplit_once('.') {
        Some((head, last)) if head.ends_with(".border.color") => (head, Some(last)),
        _ => (color_id, None),
    };
    let stem = head.strip_suffix(".border.color")?;
    Some(match side {
        Some(side) => format!("{stem}.border.width.{side}"),
        None => format!("{stem}.border.width"),
    })
}

/// The reason a condition is not met, `None` when it is met (or absent, or not understood).
fn unmet_when(registry: &Registry, values: &Values, when: Option<&str>) -> Option<DeadReason> {
    let when = when.map(str::trim).filter(|when| !when.is_empty())?;
    let lookup = |id: &str| -> engine::EngineResult<Option<String>> {
        engine::resolve(registry, values, id).map(|resolved| Some(resolved.value))
    };
    if engine::evaluate_when(when, &lookup).unwrap_or(true) {
        return None;
    }
    Some(needs_of(registry, when).unwrap_or(DeadReason::Inactive))
}

/// `param in [a, b]`, `param == a` and `param = a or b`, with the labels of the values.
fn needs_of(registry: &Registry, when: &str) -> Option<DeadReason> {
    let id_end =
        when.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))?;
    let (param_id, rest) = when.split_at(id_end);
    let rest = rest.trim_start();
    let raw: Vec<&str> = if let Some(list) = rest
        .strip_prefix("in")
        .map(str::trim_start)
        .and_then(|list| list.strip_prefix('['))
        .and_then(|list| list.strip_suffix(']'))
    {
        list.split(',').map(str::trim).collect()
    } else if let Some(value) = rest.strip_prefix("==") {
        vec![value.trim()]
    } else if let Some(values) = rest
        .strip_prefix('=')
        .filter(|values| !values.starts_with('='))
    {
        values.split(" or ").map(str::trim).collect()
    } else {
        return None;
    };
    let param = registry.param(param_id)?;
    let values = raw
        .into_iter()
        .filter(|value| !value.is_empty())
        .map(|value| {
            param
                .value_labels
                .iter()
                .flatten()
                .find(|(key, _)| key == value)
                .map_or_else(|| value.to_owned(), |(_, label)| label.clone())
        })
        .collect();
    Some(DeadReason::Needs {
        param: param_id.to_owned(),
        label: param.label.clone(),
        values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "macros": [],
            "nodes": [
                { "id": "dock", "label": "Dock", "facet": "frame" },
                { "id": "dock.glass", "label": "Glass", "facet": "frame", "when": "dock.material != off" }
            ],
            "params": [
                { "id": "dock.material", "label": "Material", "kind": "material", "default": "thin", "values": ["off", "thin", "blur", "custom-glass"], "value_labels": [["blur", "Blur"], ["custom-glass", "Glass"], ["off", "No material"], ["thin", "Thin"]], "document": "theme", "level": "simple" },
                { "id": "dock.blur", "label": "Blur radius", "kind": "length", "default": "4px", "when": "dock.material in [blur, custom-glass]", "document": "theme", "level": "simple" },
                { "id": "dock.exact", "label": "Exact", "kind": "length", "default": "4px", "when": "dock.material == blur", "document": "theme", "level": "simple" },
                { "id": "dock.grain", "label": "Grain", "kind": "number", "default": "0", "when": "dock.material != off", "document": "theme", "level": "simple" },
                { "id": "dock.glass.sheen", "label": "Sheen", "kind": "number", "default": "0", "document": "theme", "level": "simple" },
                { "id": "dock.border.color", "label": "Border color", "kind": "color", "default": "#fff", "document": "theme", "level": "simple" },
                { "id": "dock.border.width", "label": "Border width", "kind": "length", "default": "0px", "document": "theme", "level": "simple" },
                { "id": "bar.border.color.bottom", "label": "Bottom", "kind": "color", "default": "#fff", "document": "theme", "level": "simple" },
                { "id": "bar.border.width.bottom", "label": "Bottom", "kind": "length", "default": "2px", "document": "theme", "level": "simple" },
                { "id": "dock.old", "label": "Old", "kind": "length", "default": "1px", "status": "orphan", "document": "theme", "level": "simple" },
                { "id": "density.preset", "label": "Density", "kind": "enum", "default": "normal", "status": "orphan", "values": ["normal"], "document": "theme", "level": "simple" }
            ]
        }))
        .unwrap()
    }

    fn input<'a>(registry: &'a Registry, values: &'a Values) -> LookInput<'a> {
        LookInput::new(registry, values, values)
    }

    fn values(entries: &[(&str, &str)]) -> Values {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_choice_that_is_not_made_says_what_it_needs_in_the_registry_words() {
        let registry = registry();
        let thin = Values::new();
        let reason = dead_lever(&input(&registry, &thin), "dock.blur").unwrap();
        assert_eq!(reason.words(), "Needs Blur or Glass");
        assert_eq!(
            reason.applies_only_when().as_deref(),
            Some("Applies only when Material is Blur or Glass")
        );
        assert_eq!(
            dead_lever(&input(&registry, &thin), "dock.exact")
                .unwrap()
                .words(),
            "Needs Blur"
        );
        let blur = values(&[("dock.material", "blur")]);
        assert_eq!(dead_lever(&input(&registry, &blur), "dock.blur"), None);
    }

    #[test]
    fn a_condition_that_is_not_a_choice_is_inactive_here() {
        let registry = registry();
        let off = values(&[("dock.material", "off")]);
        let reason = dead_lever(&input(&registry, &off), "dock.grain").unwrap();
        assert_eq!(reason, DeadReason::Inactive);
        assert_eq!(reason.words(), "Inactive here");
        assert_eq!(reason.applies_only_when(), None);
        assert_eq!(
            dead_lever(&input(&registry, &Values::new()), "dock.grain"),
            None
        );
    }

    #[test]
    fn the_condition_of_a_node_above_is_the_settings_too() {
        let registry = registry();
        let off = values(&[("dock.material", "off")]);
        assert_eq!(
            dead_lever(&input(&registry, &off), "dock.glass.sheen"),
            Some(DeadReason::Inactive)
        );
        assert_eq!(
            dead_lever(&input(&registry, &Values::new()), "dock.glass.sheen"),
            None
        );
    }

    #[test]
    fn a_border_color_is_dead_when_its_width_is_zero() {
        let registry = registry();
        let flat = Values::new();
        assert_eq!(
            dead_lever(&input(&registry, &flat), "dock.border.color"),
            Some(DeadReason::BorderWidthZero)
        );
        assert_eq!(DeadReason::BorderWidthZero.words(), "Border width is 0");
        let drawn = values(&[("dock.border.width", "1px")]);
        assert_eq!(
            dead_lever(&input(&registry, &drawn), "dock.border.color"),
            None
        );
        // The side follows its own width.
        assert_eq!(
            dead_lever(&input(&registry, &flat), "bar.border.color.bottom"),
            None
        );
        let none = values(&[("bar.border.width.bottom", "0px")]);
        assert_eq!(
            dead_lever(&input(&registry, &none), "bar.border.color.bottom"),
            Some(DeadReason::BorderWidthZero)
        );
        // The width itself is never dead because of it.
        assert_eq!(
            dead_lever(&input(&registry, &flat), "dock.border.width"),
            None
        );
    }

    #[test]
    fn an_orphan_is_unused_except_the_density_selector() {
        let registry = registry();
        let none = Values::new();
        let reason = dead_lever(&input(&registry, &none), "dock.old").unwrap();
        assert_eq!(reason, DeadReason::Unused);
        assert_eq!(reason.words(), "Unused");
        assert_eq!(dead_lever(&input(&registry, &none), "density.preset"), None);
        assert_eq!(dead_lever(&input(&registry, &none), "ghost"), None);
    }
}
