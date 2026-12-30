//! Layered resolution: registry defaults, base Theme, then Effect. The free CSS overrides
//! (Theme layer, installation, instance) are removed. The last layer that declares a
//! property wins; its references are evaluated on the composed state.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::eval::{Scope, evaluate, evaluate_token};
use crate::value::{Kind, Value};

/// Origin of a value, in increasing order of precedence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Registry,
    Theme,
    Effect,
}

/// Raw declaration of a custom property in a layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub raw: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub origin: Origin,
    pub declarations: Vec<Declaration>,
}

/// Public registry token: canonical identifier (`loof_registry`), CSS name used
/// internally for the layered evaluation (`var()`/`calc()` remain CSS text, cf. `derive.rs`), type
/// declared once. `id` indexes `Style`; `name` is only an evaluation detail — two tokens from
/// different slices that share a CSS name (legacy) remain two distinct `Style` entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
}

/// Effective value of a token and its provenance.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resolved {
    pub value: Value,
    pub origin: Origin,
}

/// Diagnostic: a layer's value could not be retained.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub token: String,
    pub origin: Origin,
    pub message: String,
}

/// Resolved style of a surface, indexed by canonical identifier (`loof_registry`) — no longer by
/// CSS name: two tokens from different slices that share a CSS name remain two
/// distinct keys. This is the form carried by `ToUi::Style` (`loof-ipc`, protocol v3+).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub values: BTreeMap<String, Resolved>,
    pub issues: Vec<Issue>,
}

impl Style {
    /// Resolved value for the canonical identifier `id` (`loof_registry::ids::*`).
    pub fn get(&self, id: &str) -> Option<Value> {
        self.values.get(id).map(|resolved| resolved.value)
    }
}

/// Resolves `tokens` over `layers`, assumed to be already in precedence order. `Style` is indexed
/// by `token.id`; the layers themselves remain addressed by `token.name` (CSS), unchanged.
///
/// An invalid value in a layer is reported and replaced by that of the previous layer that
/// evaluates, down to the registry defaults: a broken setting never empties a token.
pub fn resolve(tokens: &[Token], layers: &[Layer]) -> Style {
    let mut style = Style::default();
    for token in tokens {
        // Declarations of this token, from the strongest to the weakest.
        let mut candidates: Vec<(Origin, usize)> = Vec::new();
        for (index, layer) in layers.iter().enumerate().rev() {
            if layer.declarations.iter().any(|d| d.name == token.name) {
                candidates.push((layer.origin, index));
            }
        }
        for (origin, cut) in candidates {
            // The composed state seen from this layer: its references see all the layers, but the
            // token itself takes the value of the candidate layer.
            let lookup = |name: &str| -> Option<String> {
                let limit = if name == token.name {
                    cut + 1
                } else {
                    layers.len()
                };
                layers[..limit]
                    .iter()
                    .rev()
                    .find_map(|layer| layer.declarations.iter().rev().find(|d| d.name == name))
                    .map(|d| d.raw.clone())
            };
            match evaluate_token(token.name, token.kind, &Scope { lookup: &lookup }) {
                Ok(value) => {
                    style
                        .values
                        .insert(token.id.to_owned(), Resolved { value, origin });
                    break;
                }
                Err(error) => style.issues.push(Issue {
                    token: token.name.to_owned(),
                    origin,
                    message: error.0,
                }),
            }
        }
    }
    style
}

/// Evaluates an isolated expression over the composed layers (preview, diagnostics).
pub fn evaluate_in(raw: &str, kind: Kind, layers: &[Layer]) -> Result<Value, String> {
    let lookup = |name: &str| -> Option<String> {
        layers
            .iter()
            .rev()
            .find_map(|layer| layer.declarations.iter().rev().find(|d| d.name == name))
            .map(|d| d.raw.clone())
    };
    evaluate(raw, kind, &Scope { lookup: &lookup }).map_err(|error| error.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(origin: Origin, declarations: &[(&str, &str)]) -> Layer {
        Layer {
            origin,
            declarations: declarations
                .iter()
                .map(|(name, raw)| Declaration {
                    name: (*name).to_owned(),
                    raw: (*raw).to_owned(),
                })
                .collect(),
        }
    }

    const ICON: Token = Token {
        id: "icon-size",
        name: "--icon-size",
        kind: Kind::Length,
    };
    const RADIUS: Token = Token {
        id: "ic-radius",
        name: "--ic-radius",
        kind: Kind::Length,
    };

    #[test]
    fn later_layers_win_and_references_see_the_composed_state() {
        let layers = [
            layer(
                Origin::Registry,
                &[
                    ("--icon-size", "32px"),
                    ("--ic-radius", "calc(var(--icon-size) * .25)"),
                ],
            ),
            layer(Origin::Theme, &[("--icon-size", "40px")]),
            layer(Origin::Effect, &[("--icon-size", "48px")]),
        ];
        let style = resolve(&[ICON, RADIUS], &layers);
        assert_eq!(
            style.values["icon-size"],
            Resolved {
                value: Value::Length(48.),
                origin: Origin::Effect
            }
        );
        // The radius, declared by the registry, follows the effective size of the last layer.
        assert_eq!(
            style.values["ic-radius"],
            Resolved {
                value: Value::Length(12.),
                origin: Origin::Registry
            }
        );
        assert!(style.issues.is_empty());
    }

    #[test]
    fn an_invalid_layer_falls_back_to_the_previous_one_and_is_reported() {
        let layers = [
            layer(Origin::Registry, &[("--icon-size", "32px")]),
            layer(Origin::Theme, &[("--icon-size", "40px")]),
            layer(Origin::Effect, &[("--icon-size", "big")]),
        ];
        let style = resolve(&[ICON], &layers);
        assert_eq!(
            style.values["icon-size"],
            Resolved {
                value: Value::Length(40.),
                origin: Origin::Theme
            }
        );
        assert_eq!(style.issues.len(), 1);
        assert_eq!(style.issues[0].origin, Origin::Effect);
    }

    #[test]
    fn self_reference_uses_the_value_below_not_a_cycle() {
        // `--icon-size: calc(var(--icon-size) + 8px)` in a layer: CSS rejects it (cycle), the value
        // falls back to the previous layer.
        let layers = [
            layer(Origin::Registry, &[("--icon-size", "32px")]),
            layer(
                Origin::Theme,
                &[("--icon-size", "calc(var(--icon-size) + 8px)")],
            ),
        ];
        let style = resolve(&[ICON], &layers);
        assert_eq!(style.get("icon-size"), Some(Value::Length(32.)));
        assert_eq!(style.issues.len(), 1);
        assert!(style.issues[0].message.contains("cycle"));
    }

    #[test]
    fn missing_everywhere_leaves_the_token_out() {
        let style = resolve(&[ICON], &[layer(Origin::Registry, &[])]);
        assert!(style.values.is_empty());
    }
}
