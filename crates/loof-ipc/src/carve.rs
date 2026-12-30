//! What Carve tells the core about itself: the editor is hidden by `H` with a draft pending.
//!
//! The core owns the notification-area icon, so Settings tells it when that icon must carry a `warn`
//! dot ([`method`](crate::settings::method::CARVE_HIDDEN)). The dot is state, not a command history:
//! each call replaces the last, and the core drops it when the Settings connection closes.

use serde_json::{Value, json};

use crate::pick::is_valid_accent;

/// `{ hidden: bool, color?: "#rrggbb" }`: whether the editor is hidden with a draft, and the `warn`
/// colour of the edited Theme the dot is drawn in (the design system's `palette.feedback.warn`
/// when it is absent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hidden {
    pub hidden: bool,
    pub color: Option<[u8; 3]>,
}

impl Hidden {
    /// The command's parameters.
    pub fn to_params(&self) -> Value {
        let mut params = json!({ "hidden": self.hidden });
        if let Some([r, g, b]) = self.color {
            params["color"] = Value::String(format!("#{r:02x}{g:02x}{b:02x}"));
        }
        params
    }

    /// Reads the parameters. `hidden` is required; a `color` that is not `#rrggbb` is refused rather
    /// than guessed at (the core draws with it).
    pub fn from_params(params: &Value) -> Result<Self, String> {
        let hidden = params
            .get("hidden")
            .and_then(Value::as_bool)
            .ok_or_else(|| "`hidden` must be a boolean".to_owned())?;
        let color = match params.get("color") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if text.len() == 7 && is_valid_accent(text) => {
                let byte = |at: usize| u8::from_str_radix(&text[at..at + 2], 16);
                match (byte(1), byte(3), byte(5)) {
                    (Ok(r), Ok(g), Ok(b)) => Some([r, g, b]),
                    _ => return Err("`color` must be #rrggbb".to_owned()),
                }
            }
            Some(_) => return Err("`color` must be #rrggbb".to_owned()),
        };
        Ok(Self { hidden, color })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parameters_round_trip() {
        for value in [
            Hidden {
                hidden: true,
                color: Some([0xe8, 0xb3, 0x4b]),
            },
            Hidden {
                hidden: false,
                color: None,
            },
        ] {
            assert_eq!(Hidden::from_params(&value.to_params()), Ok(value));
        }
        assert_eq!(
            Hidden {
                hidden: true,
                color: Some([0xe8, 0xb3, 0x4b])
            }
            .to_params(),
            json!({ "hidden": true, "color": "#e8b34b" })
        );
    }

    #[test]
    fn what_is_not_a_boolean_or_a_hex_colour_is_refused() {
        assert!(Hidden::from_params(&json!({})).is_err());
        assert!(Hidden::from_params(&json!({ "hidden": "yes" })).is_err());
        for color in ["red", "#fff", "#e8b34b80", "#gggggg", "e8b34b"] {
            assert!(
                Hidden::from_params(&json!({ "hidden": true, "color": color })).is_err(),
                "{color}"
            );
        }
        assert!(Hidden::from_params(&json!({ "hidden": true, "color": 3 })).is_err());
        // Null is the same as absent.
        assert_eq!(
            Hidden::from_params(&json!({ "hidden": true, "color": null })),
            Ok(Hidden {
                hidden: true,
                color: None
            })
        );
    }
}
