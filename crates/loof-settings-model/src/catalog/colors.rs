//! The four colors of a Theme thumbnail (mockup 4, choice 14): background, surface, accent
//! and text, read from the Theme values, otherwise from the registry default, otherwise from the
//! Settings fallback palette.

use crate::engine::Values;
use crate::registry::Registry;

/// The registry ids that feed the thumbnail (those of `themeSwatches` in the old Settings,
/// plus the base plane background).
pub const BG: &str = "palette.plane.bg";
pub const SURFACE: &str = "palette.plane.surface";
pub const ACCENT: &str = "palette.primary.500";
pub const TEXT: &str = "palette.text.default";
/// The info color (the frame of the "Dock primary frame" layer is drawn with it).
pub const INFO: &str = "palette.feedback.info";

/// Fallback colors: the Settings token set (`settings-theme.css`, `:root`).
pub(super) const FALLBACK: PreviewColors = PreviewColors {
    bg: 0x08090a,
    surface: 0x0e0f13,
    accent: 0xb853ca,
    text: 0xc9cdd8,
    info: 0x4cc2ff,
};

/// The `0xRRGGBB` colors of the thumbnail: the Theme's four, plus the info color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewColors {
    pub bg: u32,
    pub surface: u32,
    pub accent: u32,
    pub text: u32,
    pub info: u32,
}

impl PreviewColors {
    /// The colors of a Theme: `values` first, then the registry default, then the fallback.
    pub fn of_values(values: &Values, registry: &Registry) -> Self {
        let pick = |id: &str, fallback: u32| {
            values
                .get(id)
                .and_then(|value| parse_hex(value))
                .or_else(|| {
                    registry
                        .param(id)
                        .and_then(|param| parse_hex(&param.default))
                })
                .unwrap_or(fallback)
        };
        Self {
            bg: pick(BG, FALLBACK.bg),
            surface: pick(SURFACE, FALLBACK.surface),
            accent: pick(ACCENT, FALLBACK.accent),
            text: pick(TEXT, FALLBACK.text),
            info: pick(INFO, FALLBACK.info),
        }
    }

    /// A sparse layer: its own colors, otherwise the fallback. Layers change few things; the
    /// preview stays readable.
    pub fn of_layer(values: &Values) -> Self {
        let pick = |id: &str, fallback: u32| {
            values
                .get(id)
                .and_then(|value| parse_hex(value))
                .unwrap_or(fallback)
        };
        Self {
            bg: pick(BG, FALLBACK.bg),
            surface: pick(SURFACE, FALLBACK.surface),
            accent: pick(ACCENT, FALLBACK.accent),
            text: pick(TEXT, FALLBACK.text),
            info: pick(INFO, FALLBACK.info),
        }
    }
}

/// What a layer changes, read from the keys it declares: a layer's thumbnail
/// highlights the touched parts on the background of the active base Theme, and shows its colors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerFootprint {
    /// The colors the layer declares (`#rgb`, `#rrggbb`), distinct, palette first, at most
    /// four.
    pub colors: Vec<u32>,
    pub dock: bool,
    pub bar: bool,
    /// The shell background (`shell.*`).
    pub background: bool,
    /// Panels, menus and overlays (`surfaces.*`).
    pub panels: bool,
}

impl LayerFootprint {
    pub fn of(values: &Values) -> Self {
        let mut footprint = Self::default();
        for id in values.keys() {
            let mut segments = id.split('.');
            match segments.next().unwrap_or("") {
                "dock" => footprint.dock = true,
                "bar" => footprint.bar = true,
                "shell" => footprint.background = true,
                "surfaces" | "surface" | "popup" | "popups" => footprint.panels = true,
                _ => {}
            }
        }
        // The palette first (the colors that tint everything), then the other declared colors.
        let palette = values.iter().filter(|(id, _)| id.starts_with("palette."));
        let others = values.iter().filter(|(id, _)| !id.starts_with("palette."));
        for (_, value) in palette.chain(others) {
            if let Some(color) = parse_hex(value)
                && !footprint.colors.contains(&color)
                && footprint.colors.len() < 4
            {
                footprint.colors.push(color);
            }
        }
        footprint
    }
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` (the alpha is dropped: see [`parse_hex_alpha`]); any
/// other form (`{…}` alias, `color-mix(…)`, keyword) is refused.
pub fn parse_hex(text: &str) -> Option<u32> {
    parse_hex_alpha(text).map(|(rgb, _)| rgb)
}

/// Like [`parse_hex`], with the alpha of the colour (`1` when the form has none). The shell multiplies
/// the alpha of a colour by the opacity that goes with it: the miniature does the same.
pub fn parse_hex_alpha(text: &str) -> Option<(u32, f32)> {
    let digits = text.trim().strip_prefix('#')?;
    if !digits.is_ascii() {
        return None;
    }
    match digits.len() {
        3 | 4 => {
            let mut nibbles = [0u32; 4];
            for (slot, ch) in nibbles.iter_mut().zip(digits.chars()) {
                *slot = ch.to_digit(16)?;
            }
            let rgb = nibbles[..3]
                .iter()
                .fold(0u32, |rgb, nibble| (rgb << 8) | (nibble * 17));
            let alpha = if digits.len() == 4 {
                nibbles[3] as f32 / 15.
            } else {
                1.
            };
            Some((rgb, alpha))
        }
        6 | 8 => {
            let rgb = u32::from_str_radix(&digits[..6], 16).ok()?;
            let alpha = if digits.len() == 8 {
                u8::from_str_radix(&digits[6..], 16).ok()? as f32 / 255.
            } else {
                1.
            };
            Some((rgb, alpha))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colors_are_read_in_their_three_forms_and_nothing_else() {
        assert_eq!(parse_hex("#b853ca"), Some(0xb853ca));
        assert_eq!(parse_hex(" #B853CA "), Some(0xb853ca));
        assert_eq!(parse_hex("#fa0"), Some(0xffaa00));
        assert_eq!(parse_hex("#112233cc"), Some(0x112233));
        assert_eq!(parse_hex("#fa08"), Some(0xffaa00));
        assert_eq!(parse_hex("{palette.primary.500}"), None);
        assert_eq!(parse_hex("color-mix(in srgb, red 50%, blue)"), None);
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#zzzzzz"), None);
        assert_eq!(parse_hex("red"), None);
        assert_eq!(parse_hex("#é1234"), None);
    }

    #[test]
    fn the_alpha_of_a_hex_color_is_read_with_it() {
        assert_eq!(parse_hex_alpha("#b853ca"), Some((0xb853ca, 1.)));
        assert_eq!(parse_hex_alpha("#fa0"), Some((0xffaa00, 1.)));
        assert_eq!(parse_hex_alpha("#112233ff"), Some((0x112233, 1.)));
        assert_eq!(parse_hex_alpha("#fa08"), Some((0xffaa00, 8. / 15.)));
        let (rgb, alpha) = parse_hex_alpha("#11223380").unwrap();
        assert_eq!(rgb, 0x112233);
        assert!((alpha - 128. / 255.).abs() < 1e-6);
        assert_eq!(parse_hex_alpha("#11223"), None);
        assert_eq!(parse_hex_alpha("#1122334"), None);
    }

    #[test]
    fn a_theme_falls_back_value_then_registry_then_palette() {
        let registry = Registry::default();
        let mut values = Values::new();
        values.insert(ACCENT.to_owned(), "#102030".to_owned());
        values.insert(SURFACE.to_owned(), "{not.a.color}".to_owned());
        let colors = PreviewColors::of_values(&values, &registry);
        assert_eq!(colors.accent, 0x102030);
        assert_eq!(colors.surface, FALLBACK.surface);
        assert_eq!(colors.bg, FALLBACK.bg);
        assert_eq!(colors.text, FALLBACK.text);
        assert_eq!(PreviewColors::of_layer(&Values::new()), FALLBACK);
    }

    #[test]
    fn a_layer_footprint_names_what_it_changes_and_keeps_its_colors() {
        let mut values = Values::new();
        values.insert("dock.frame.width".to_owned(), "3px".to_owned());
        values.insert("dock.background.fill".to_owned(), "#202020".to_owned());
        values.insert("palette.primary.500".to_owned(), "#d4a24c".to_owned());
        values.insert(
            "palette.accent.on".to_owned(),
            "{palette.primary.500}".to_owned(),
        );
        values.insert("shell.background.fill".to_owned(), "#101010".to_owned());
        let footprint = LayerFootprint::of(&values);
        assert!(footprint.dock && footprint.background);
        assert!(!footprint.bar && !footprint.panels);
        // The palette first, aliases are not colors.
        assert_eq!(footprint.colors, [0xd4a24c, 0x202020, 0x101010]);
        let mut odd = Values::new();
        odd.insert("custom.thing".to_owned(), "1".to_owned());
        assert_eq!(LayerFootprint::of(&odd), LayerFootprint::default());
    }
}
