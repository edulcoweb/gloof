//! The Settings tokens that the active Theme overrides: palette and radii
//! of the resolved style, read from the `appearance` projection of the core snapshot.
//!
//! **Why not `ToUi::Style`.** The core only sends `Style` to the Dock, Bar and Popup surfaces
//! (`typed_style` in `loof-core/src/ws.rs`): the Settings role receives its snapshot then nothing
//! more that is typed. The old Settings already does what this module does: it applies the composed
//! values of the active Theme as CSS variables (`composed_values` of the library, or the values of
//! the active Theme when the library is missing), by the CSS name of each parameter
//! (`--primary-500`, `--radius`). The source is therefore the same, with no protocol addition.
//!
//! Only **overridden values** count: a token the Theme does not touch keeps the Settings
//! fallback value (`settings-theme.css`), so that a default Theme changes nothing about the
//! look of the application. The result is a simple inventory of CSS name → value; the GPUI
//! application turns it into its tokens (`Palette::set`, `Radii`).

use crate::engine::{Values, resolve};
use crate::registry::Registry;

/// The CSS names of the Settings palette that the Theme can override.
pub const PALETTE_NAMES: [&str; 19] = [
    "--bg",
    "--surface",
    "--raised",
    "--overlay",
    "--border-subtle",
    "--border",
    "--text-muted",
    "--text",
    "--text-strong",
    "--primary-200",
    "--primary-300",
    "--primary-400",
    "--primary-500",
    "--primary-600",
    "--primary-700",
    "--ok",
    "--warn",
    "--danger",
    "--info",
];

/// The radii that the Theme can override.
pub const RADIUS_NAMES: [&str; 3] = ["--radius-sm", "--radius", "--radius-lg"];

/// What the Theme overrides: colors (CSS value as is, `#rrggbb`) and radii (px).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TokenOverrides {
    pub colors: Vec<(&'static str, String)>,
    pub radii: Vec<(&'static str, f32)>,
}

impl TokenOverrides {
    pub fn is_empty(&self) -> bool {
        self.colors.is_empty() && self.radii.is_empty()
    }
}

/// « 12px », « 12 » → 12.
fn pixels(text: &str) -> Option<f32> {
    let number = text.trim().trim_end_matches("px").trim();
    number.parse::<f32>().ok().filter(|value| value.is_finite())
}

/// The tokens that `values` (the composed values of the active Theme) override. A parameter whose
/// value is an alias (`{palette.primary.500}`) is resolved; an unreadable value is ignored.
pub fn token_overrides(registry: &Registry, values: &Values) -> TokenOverrides {
    let mut overrides = TokenOverrides::default();
    let id_of = |name: &str| {
        registry
            .params()
            .iter()
            .find(|param| {
                param.document == "theme" && param.aliases.iter().any(|alias| alias == name)
            })
            .map(|param| param.id.as_str())
    };
    for name in PALETTE_NAMES {
        let Some(id) = id_of(name).filter(|id| values.contains_key(*id)) else {
            continue;
        };
        if let Ok(resolved) = resolve(registry, values, id)
            && resolved.value.trim_start().starts_with('#')
        {
            overrides.colors.push((name, resolved.value));
        }
    }
    for name in RADIUS_NAMES {
        let Some(id) = id_of(name).filter(|id| values.contains_key(*id)) else {
            continue;
        };
        if let Ok(resolved) = resolve(registry, values, id)
            && let Some(radius) = pixels(&resolved.value)
        {
            overrides.radii.push((name, radius));
        }
    }
    overrides
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        let json = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        Registry::from_value(&json).unwrap()
    }

    #[test]
    fn a_theme_without_overrides_leaves_every_token_at_its_fallback() {
        assert!(token_overrides(&registry(), &Values::new()).is_empty());
    }

    #[test]
    fn overridden_palette_and_radii_are_read_by_css_name() {
        let registry = registry();
        let mut values = Values::new();
        values.insert("palette.primary.500".into(), "#3366ff".into());
        values.insert("shape.radius".into(), "12px".into());
        // A value that is not a color does not become a token.
        values.insert("palette.plane.bg".into(), "not a color".into());
        let overrides = token_overrides(&registry, &values);
        assert_eq!(overrides.colors, [("--primary-500", "#3366ff".to_owned())]);
        assert_eq!(overrides.radii, [("--radius", 12.)]);
    }

    #[test]
    fn every_palette_name_is_a_theme_parameter_of_the_registry() {
        let registry = registry();
        for name in PALETTE_NAMES.into_iter().chain(RADIUS_NAMES) {
            assert!(
                registry
                    .params()
                    .iter()
                    .any(|param| param.document == "theme"
                        && param.aliases.iter().any(|alias| alias == name)),
                "{name}"
            );
        }
    }
}
