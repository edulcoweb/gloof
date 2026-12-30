//! The radius tiers: `Small · Default · Large · Pill`.
//!
//! A tier is a step of the shape scale, written as an alias (`{shape.radius-lg}`): choosing a card
//! writes the alias, so the line keeps following the scale (Roundness moves every `Large` at once).
//! A literal value on a line that has tiers is `Custom` (a detached value, see
//! [`super::source::Provenance::detached`]); the cards then show none chosen.
//!
//! A parameter has tiers when it is a `length` whose registry default reaches one of the four shape
//! parameters through its alias chain (`dock.frame.radius` → `{shape.radius-lg}`, `dock.items.radius` →
//! `{shape.radius}`, a Flyout radius → `{surfaces.common.frame.radius}` → `{shape.radius-lg}`).
//! A length of the Theme also has tiers when its registry `references` list names shape steps
//! (`bar.frame.radius.*` default to a literal `0px` yet can follow the scale); it then offers the
//! steps it declares.

use crate::engine::{Values, effective_value_of, js_number_to_string};
use crate::registry::{Param, Registry, pure_alias};

/// How many aliases a chain is followed through before giving up (a cycle guard).
const MAX_HOPS: usize = 8;

/// A step of the shape scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tier {
    Small,
    Default,
    Large,
    Pill,
}

impl Tier {
    /// The cards, in the order they are shown.
    pub const ALL: [Tier; 4] = [Self::Small, Self::Default, Self::Large, Self::Pill];

    /// The card label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Default => "Default",
            Self::Large => "Large",
            Self::Pill => "Pill",
        }
    }

    /// The shape parameter the tier is.
    pub fn param_id(self) -> &'static str {
        match self {
            Self::Small => "shape.radius-sm",
            Self::Default => "shape.radius",
            Self::Large => "shape.radius-lg",
            Self::Pill => "shape.radius-pill",
        }
    }

    /// What choosing the card writes: the alias of the step.
    pub fn alias(self) -> String {
        format!("{{{}}}", self.param_id())
    }

    /// How a line that follows the step names its source (`⛓ Default radius`).
    pub fn source_label(self) -> &'static str {
        match self {
            Self::Small => "Small radius",
            Self::Default => "Default radius",
            Self::Large => "Large radius",
            Self::Pill => "Pill",
        }
    }

    /// The tier a shape parameter is, `None` for any other id.
    pub fn from_param_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tier| tier.param_id() == id)
    }
}

/// A card of a tier row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierOption {
    pub tier: Tier,
    /// What choosing the card writes (`{shape.radius-pill}`).
    pub alias: String,
    /// The step's current length (`22 px`, `999 px`), for the chosen card and its tooltip.
    pub length: String,
}

/// The cards of a tier row and which one is chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierSet {
    pub options: Vec<TierOption>,
    /// The chosen card: the value follows that step. `None` when the value is a free length
    /// (`Custom`).
    pub current: Option<Tier>,
}

/// The tier whose step `raw` (a written value or a registry default) follows, through any number of
/// aliases. `None` for a literal or an alias chain that ends elsewhere.
pub fn tier_of(registry: &Registry, values: &Values, raw: &str) -> Option<Tier> {
    let mut raw = raw.trim().to_owned();
    for _ in 0..MAX_HOPS {
        let target = pure_alias(&raw)?.to_owned();
        if let Some(tier) = Tier::from_param_id(&target) {
            return Some(tier);
        }
        raw = values
            .get(&target)
            .cloned()
            .or_else(|| registry.param(&target).map(|param| param.default.clone()))?;
    }
    None
}

/// The shape steps the registry `references` of `param` declare, in the order of [`Tier::ALL`].
fn declared_steps(param: &Param) -> Vec<Tier> {
    let references = param.references.as_deref().unwrap_or_default();
    Tier::ALL
        .into_iter()
        .filter(|tier| references.iter().any(|id| id == tier.param_id()))
        .collect()
}

/// The parameter has tiers: a length of the Theme whose registry default follows the shape scale, or
/// whose declared `references` name shape steps.
pub fn has_tiers(registry: &Registry, param: &Param) -> bool {
    param.kind == "length"
        && param.document == "theme"
        && Tier::from_param_id(&param.id).is_none()
        && Tier::ALL
            .iter()
            .all(|tier| registry.param(tier.param_id()).is_some())
        && (tier_of(registry, &Values::new(), &param.default).is_some()
            || !declared_steps(param).is_empty())
}

/// The cards of the line `id` and the chosen one, or `None` when the line has no tiers.
///
/// `values` is the document the lengths and the chosen card are read from (the stacked values). A
/// line whose default follows the scale offers the four cards; one that only declares `references`
/// offers the steps it declares.
pub fn tiers_of(registry: &Registry, values: &Values, id: &str) -> Option<TierSet> {
    let param = registry.param(id)?;
    if !has_tiers(registry, param) {
        return None;
    }
    let raw = values.get(id).unwrap_or(&param.default);
    let offered: Vec<Tier> = if tier_of(registry, &Values::new(), &param.default).is_some() {
        Tier::ALL.to_vec()
    } else {
        declared_steps(param)
    };
    let options = offered
        .into_iter()
        .map(|tier| TierOption {
            tier,
            alias: tier.alias(),
            length: step_length(registry, values, tier),
        })
        .collect();
    Some(TierSet {
        options,
        current: tier_of(registry, values, raw),
    })
}

/// `22 px`: the current length of a step.
fn step_length(registry: &Registry, values: &Values, tier: Tier) -> String {
    effective_value_of(registry, values, tier.param_id())
        .ok()
        .and_then(|value| {
            let value = value.trim().trim_end_matches("px").trim();
            value.parse::<f64>().ok()
        })
        .map_or_else(
            || tier.label().to_owned(),
            |number| format!("{} px", js_number_to_string((number * 100.).round() / 100.)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "nodes": [], "macros": [],
            "params": [
                { "id": "shape.radius", "label": "Default radius", "kind": "length", "default": "8px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-sm", "label": "Small radius", "kind": "length", "default": "5px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-lg", "label": "Large radius", "kind": "length", "default": "20px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-pill", "label": "Radius pill", "kind": "length", "default": "999px", "document": "theme", "level": "advanced" },
                { "id": "dock.frame.radius", "label": "Radius", "kind": "length", "default": "{shape.radius-lg}", "document": "theme", "level": "simple" },
                { "id": "popups.radius", "label": "Radius", "kind": "length", "default": "{dock.frame.radius}", "document": "theme", "level": "simple" },
                { "id": "bar.corner", "label": "Corner", "kind": "length", "default": "0px", "document": "theme", "level": "simple", "references": ["shape.radius", "shape.radius-pill"] },
                { "id": "dock.gap", "label": "Gap", "kind": "length", "default": "6px", "document": "theme", "level": "simple" },
                { "id": "dock.alias", "label": "Alias", "kind": "length", "default": "{dock.gap}", "document": "theme", "level": "simple" }
            ]
        }))
        .unwrap()
    }

    fn values(entries: &[(&str, &str)]) -> Values {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_line_has_tiers_when_its_default_reaches_the_shape_scale() {
        let registry = registry();
        for id in ["dock.frame.radius", "popups.radius"] {
            assert!(tiers_of(&registry, &Values::new(), id).is_some(), "{id}");
        }
        for id in [
            "dock.gap",
            "dock.alias",
            "shape.radius",
            "shape.radius-pill",
            "ghost",
        ] {
            assert!(tiers_of(&registry, &Values::new(), id).is_none(), "{id}");
        }
    }

    #[test]
    fn the_chosen_card_follows_the_alias_chain_and_a_literal_chooses_none() {
        let registry = registry();
        let none = Values::new();
        let set = tiers_of(&registry, &none, "dock.frame.radius").unwrap();
        assert_eq!(set.current, Some(Tier::Large));
        assert_eq!(
            tiers_of(&registry, &none, "popups.radius").unwrap().current,
            Some(Tier::Large),
            "through two aliases"
        );
        let pill = values(&[("dock.frame.radius", "{shape.radius-pill}")]);
        assert_eq!(
            tiers_of(&registry, &pill, "dock.frame.radius")
                .unwrap()
                .current,
            Some(Tier::Pill)
        );
        let free = values(&[("dock.frame.radius", "24px")]);
        assert_eq!(
            tiers_of(&registry, &free, "dock.frame.radius")
                .unwrap()
                .current,
            None,
            "a free length is Custom: no card is chosen"
        );
    }

    #[test]
    fn the_cards_are_the_four_steps_with_their_current_length() {
        let registry = registry();
        let moved = values(&[("shape.radius-lg", "22px")]);
        let set = tiers_of(&registry, &moved, "dock.frame.radius").unwrap();
        let cards: Vec<(&str, &str, &str)> = set
            .options
            .iter()
            .map(|card| (card.tier.label(), card.alias.as_str(), card.length.as_str()))
            .collect();
        assert_eq!(
            cards,
            [
                ("Small", "{shape.radius-sm}", "5 px"),
                ("Default", "{shape.radius}", "8 px"),
                ("Large", "{shape.radius-lg}", "22 px"),
                ("Pill", "{shape.radius-pill}", "999 px"),
            ]
        );
    }

    #[test]
    fn a_literal_default_with_declared_shape_references_offers_those_steps() {
        let registry = registry();
        let set = tiers_of(&registry, &Values::new(), "bar.corner").unwrap();
        let tiers: Vec<Tier> = set.options.iter().map(|card| card.tier).collect();
        assert_eq!(tiers, [Tier::Default, Tier::Pill]);
        assert_eq!(set.current, None, "a free 0px is Custom");
    }
}
