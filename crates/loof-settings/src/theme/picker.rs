//! The Theme editor's color picker: the Theme color list, the live preview
//! and OK / Cancel.
//!
//! Choosing a Theme color writes its **reference** (`{palette.primary.400}`), never a copy of its
//! value; a free color is written in its notation. A Theme color keeps its alpha beside its
//! reference (`color-mix(in srgb, {palette.primary.400} 82%, transparent)`): touching the
//! alpha keeps the token, and the picker never shows this formula. While the picker is open, each
//! change is written into the document's draft, which the editor already shows live on the Bar and
//! the Dock (`Shell::changed` sends the preview to the core). OK keeps what is written; Cancel,
//! Esc, a click outside or an OK without a change **restore exactly** the document's earlier
//! values, through a snapshot taken at the first change: reference, literal, or absence of a value
//! (the row inherits again).
//!
//! This module carries Settings' part (the draft, the names); the popup is in the kit
//! (`loof_gpui_kit::color_picker`).

use gpui::Rgba;
use loof_gpui_kit::color_picker::{
    AUTO_REFERENCE, AlphaLink, ColorChoice, PaletteColor, TokenAlpha,
};
use loof_settings_model::registry::pure_alias;
use loof_settings_model::theme_editor::hierarchy::{aliases_to, is_foundation_colour};
use loof_style::color_alpha::{AlphaPart, format_color_alpha, parse_color_alpha};

use super::controls::picker_color;
use crate::app::Shell;
use crate::palette;

/// The text that a choice writes into the document:
///
/// - a Theme color at 100 %: its reference alone, `{palette.x.y}`;
/// - a Theme color at another alpha: `color-mix(in srgb, {palette.x.y} 82%, transparent)`;
/// - a Theme color whose alpha follows a setting: `color-mix(in srgb, {palette.x.y}
///   calc({material.x} * 100%), transparent)`;
/// - a free color: the value in its notation, alpha included.
pub(crate) fn stored_text(choice: &ColorChoice) -> String {
    match choice {
        // The `Auto` entry of an icon color: the word, not a reference, and no alpha.
        ColorChoice::Reference { reference, .. } if reference.as_ref() == AUTO_REFERENCE => {
            loof_settings_model::theme_editor::look::AUTO.to_owned()
        }
        ColorChoice::Reference {
            reference, alpha, ..
        } => format_color_alpha(
            &format!("{{{reference}}}"),
            &match alpha {
                TokenAlpha::Fixed(alpha) => AlphaPart::Fixed(*alpha),
                TokenAlpha::Linked(id) => AlphaPart::Linked(id.to_string()),
            },
        ),
        ColorChoice::Literal { text, .. } => text.clone(),
    }
}

/// A color value read as "base · alpha" for the flow's picker.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TokenColour {
    /// The base's hue, at the alpha that the value gives it (the token's own is not shown).
    pub color: Rgba,
    /// The Theme color that the base is; `None`: a literal base.
    pub reference: Option<String>,
    /// The setting that the alpha follows; `None`: a fixed alpha.
    pub link: Option<AlphaLink>,
}

/// Reads `value` (a `color-mix` of a base on `transparent`): the base's hue, resolved by `resolve`,
/// and the alpha, fixed or linked (its value read by `resolve`). `None` for any other form, or if
/// the base or the linked setting is not readable.
pub(crate) fn read_token_alpha(
    value: &str,
    resolve: impl Fn(&str) -> Option<String>,
) -> Option<TokenColour> {
    let (base, part) = parse_color_alpha(value)?;
    let (rgb, reference, own_alpha) = match pure_alias(&base) {
        Some(id) => (picker_color(&resolve(id)?)?.color, Some(id.to_owned()), 1.),
        None => {
            let literal = picker_color(&base)?.color;
            (literal, None, literal.a)
        }
    };
    let (alpha, link) = match part {
        AlphaPart::Fixed(alpha) => (alpha, None),
        AlphaPart::Linked(id) => {
            let link = alpha_link(&id, &resolve)?;
            (link.value, Some(link))
        }
    };
    Some(TokenColour {
        color: Rgba {
            a: (own_alpha * alpha).clamp(0., 1.),
            ..rgb
        },
        reference,
        link,
    })
}

/// The number (0 to 1) of a numeric Theme setting, as `resolve` reads it.
pub(crate) fn number_of(text: &str) -> Option<f32> {
    let number: f32 = text.trim().parse().ok()?;
    number.is_finite().then(|| number.clamp(0., 1.))
}

/// The numeric setting `id` as an alpha link: its readable name and its value.
pub(crate) fn alpha_link(id: &str, resolve: impl Fn(&str) -> Option<String>) -> Option<AlphaLink> {
    Some(AlphaLink {
        id: id.to_owned().into(),
        label: link_label(id).into(),
        value: number_of(&resolve(id)?)?,
    })
}

/// The readable name of a linked setting, drawn from its identifier: `material.border.opacity`
/// becomes "Material border opacity".
pub(crate) fn link_label(id: &str) -> String {
    // The registry names `material.opacity` by what it does for the tint.
    if id == "material.opacity" {
        return "Shared tint opacity".to_owned();
    }
    let words = id.replace(['.', '-'], " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The setting that the alpha of color `id` follows by default: the link of `color-mix(... calc({x}
/// * 100%) ...)` in its registry default, following its pure aliases (`{other.color}`).
pub(crate) fn default_link_id(
    registry: &loof_settings_model::Registry,
    id: &str,
) -> Option<String> {
    let mut current = id.to_owned();
    for _ in 0..8 {
        let default = registry.param(&current)?.default.as_str();
        if let Some((_, AlphaPart::Linked(link))) = parse_color_alpha(default) {
            return Some(link);
        }
        current = pure_alias(default)?.to_owned();
    }
    None
}

/// The Theme colors that the picker offers: the registry's `palette.*` with `reference = true`
/// (Primary, Plane, Text, Border, Feedback), with the value that `value_of` gives each. Those whose
/// value is not a readable color (an expression) are skipped.
pub fn foundation_entries(
    registry: &loof_settings_model::Registry,
    value_of: impl Fn(&str) -> Option<String>,
) -> Vec<(String, PaletteColor)> {
    let mut entries: Vec<(String, PaletteColor)> = registry
        .params()
        .iter()
        .filter(|param| is_foundation_colour(param))
        .filter_map(|param| {
            let color = picker_color(&value_of(&param.id)?)?.color;
            Some((
                param.id.clone(),
                palette::reference_color(registry, param, color),
            ))
        })
        .collect();
    palette::order(&mut entries);
    entries
}

impl Shell {
    /// The edited document's Theme colors (the [`ThemeUi::colors`](super::ThemeUi) cache, rebuilt
    /// with the flow) without the setting `id` nor those that go through it (writing their
    /// reference in `id` would make a cycle).
    pub(crate) fn theme_colors_without(&self, id: &str) -> Vec<PaletteColor> {
        let registry = self.settings.registry();
        let values = self.settings.theme().values();
        self.theme_ui
            .colors
            .iter()
            .filter(|(own, _)| own != id && !aliases_to(registry, values, own, id))
            .map(|(_, entry)| entry.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use loof_gpui_kit::color_picker::ColorChoice;
    use loof_settings_model::SettingsModel;

    use super::*;

    fn model() -> SettingsModel {
        let mut model = SettingsModel::new();
        let demo = crate::offline::demo_snapshot();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance: demo.appearance,
                effects: demo.effects,
            })
            .expect("the demo snapshot is valid");
        model
    }

    fn reference(id: &str) -> ColorChoice {
        with_alpha(id, TokenAlpha::Fixed(1.))
    }

    fn with_alpha(id: &str, alpha: TokenAlpha) -> ColorChoice {
        ColorChoice::Reference {
            reference: id.to_owned().into(),
            color: gpui::rgb(0xbe61ce),
            alpha,
        }
    }

    fn literal(text: &str) -> ColorChoice {
        ColorChoice::Literal {
            text: text.to_owned(),
            color: gpui::rgb(0x123456),
        }
    }

    #[test]
    fn a_choice_writes_a_reference_or_the_literal_in_its_notation() {
        assert_eq!(
            stored_text(&reference("palette.primary.400")),
            "{palette.primary.400}"
        );
        assert_eq!(stored_text(&literal("#12345680")), "#12345680");
    }

    /// The `Auto` entry of an icon color writes the word, whatever alpha the editor holds, and
    /// the draft takes it as a value of the setting.
    #[test]
    fn the_auto_entry_writes_the_word_auto() {
        let auto = |alpha| with_alpha(AUTO_REFERENCE, alpha);
        assert_eq!(stored_text(&auto(TokenAlpha::Fixed(1.))), "auto");
        assert_eq!(stored_text(&auto(TokenAlpha::Fixed(0.4))), "auto");
        let mut model = model();
        let id = "modules.cpu.icon-color";
        model
            .set_param_value(id, "{palette.accent.rest}")
            .expect("a Theme colour");
        model
            .set_param_value(id, &stored_text(&auto(TokenAlpha::Fixed(1.))))
            .expect("auto is accepted");
        assert_eq!(model.param_value(id).as_deref(), Ok("auto"));
    }

    #[test]
    fn the_alpha_of_a_theme_colour_is_written_next_to_its_token() {
        // 100 %: the reference alone.
        assert_eq!(
            stored_text(&with_alpha("palette.primary.500", TokenAlpha::Fixed(1.))),
            "{palette.primary.500}"
        );
        // Another percentage keeps the token, over transparent.
        assert_eq!(
            stored_text(&with_alpha("palette.primary.500", TokenAlpha::Fixed(0.82))),
            "color-mix(in srgb, {palette.primary.500} 82%, transparent)"
        );
        assert_eq!(
            stored_text(&with_alpha("palette.primary.500", TokenAlpha::Fixed(0.))),
            "color-mix(in srgb, {palette.primary.500} 0%, transparent)"
        );
        // A linked alpha writes the link, not its current value.
        assert_eq!(
            stored_text(&with_alpha(
                "palette.primary.500",
                TokenAlpha::Linked("material.border.opacity".into())
            )),
            "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)"
        );
    }

    /// What a Theme document resolves ids to, for the tests that read a "token and alpha" value.
    fn resolver(id: &str) -> Option<String> {
        match id {
            "palette.primary.500" => Some("#b853ca".to_owned()),
            "palette.plane.surface" => Some("#0e0f13".to_owned()),
            "material.border.opacity" => Some(".18".to_owned()),
            "material.opacity" => Some("0.72".to_owned()),
            "palette.accent.soft" => {
                Some("color-mix(in srgb, #b853ca 45%, transparent)".to_owned())
            }
            _ => None,
        }
    }

    #[test]
    fn a_token_with_a_fixed_alpha_opens_on_the_token_at_that_alpha() {
        let token = read_token_alpha(
            "color-mix(in srgb, {palette.primary.500} 82%, transparent)",
            resolver,
        )
        .expect("a token and an alpha");
        assert_eq!(token.reference.as_deref(), Some("palette.primary.500"));
        assert_eq!(token.link, None);
        assert!((token.color.a - 0.82).abs() < 1e-6);
        // The tint is the token's own, not a copy of the formula's text.
        assert_eq!(
            loof_gpui_kit::color::serialize_color(
                Rgba {
                    a: 1.,
                    ..token.color
                },
                Default::default()
            ),
            "#b853ca"
        );
    }

    #[test]
    fn a_linked_alpha_opens_with_its_origin_and_its_current_value() {
        let token = read_token_alpha(
            "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)",
            resolver,
        )
        .expect("a token and a linked alpha");
        assert_eq!(token.reference.as_deref(), Some("palette.primary.500"));
        assert!((token.color.a - 0.18).abs() < 1e-6);
        let link = token.link.expect("the alpha follows a setting");
        assert_eq!(link.id.as_ref(), "material.border.opacity");
        assert_eq!(link.label.as_ref(), "Material border opacity");
        assert!((link.value - 0.18).abs() < 1e-6);
        // The var() envelopes read the same.
        let wrapped = read_token_alpha(
            "color-mix(in srgb, var({palette.primary.500}) calc(var({material.border.opacity}) * 100%), transparent)",
            resolver,
        )
        .expect("var() envelopes");
        assert_eq!(wrapped.reference.as_deref(), Some("palette.primary.500"));
        assert!(wrapped.link.is_some());
    }

    #[test]
    fn a_literal_base_opens_as_a_free_colour_at_its_alpha() {
        let token = read_token_alpha("color-mix(in srgb, #ffffff 40%, transparent)", resolver)
            .expect("a literal and an alpha");
        assert_eq!(token.reference, None);
        assert!((token.color.a - 0.4).abs() < 1e-6);
        // A literal that has an alpha of its own keeps it under the mix.
        let both = read_token_alpha(
            "color-mix(in srgb, rgba(255, 255, 255, .5) 40%, transparent)",
            resolver,
        )
        .expect("a translucent literal");
        assert!((both.color.a - 0.2).abs() < 1e-6);
    }

    #[test]
    fn what_is_not_a_readable_token_and_alpha_is_left_to_the_text_field() {
        for value in [
            "{palette.primary.500}",
            "#b853ca80",
            "var({palette.primary.500})",
            // A base the document cannot resolve to a colour, or a link to nothing.
            "color-mix(in srgb, {palette.missing} 50%, transparent)",
            "color-mix(in srgb, {palette.accent.soft} 50%, transparent)",
            "color-mix(in srgb, {palette.primary.500} calc({material.missing} * 100%), transparent)",
            "color-mix(in srgb, {palette.primary.500} 50%, black)",
        ] {
            assert_eq!(read_token_alpha(value, resolver), None, "{value}");
        }
    }

    #[test]
    fn a_linked_setting_is_named_from_its_id() {
        assert_eq!(
            link_label("material.border.opacity"),
            "Material border opacity"
        );
        assert_eq!(
            link_label("material.shadow-opacity"),
            "Material shadow opacity"
        );
        assert_eq!(link_label("material.opacity"), "Shared tint opacity");
        assert_eq!(link_label(""), "");
    }

    #[test]
    fn a_setting_value_is_a_number_from_zero_to_one() {
        assert_eq!(number_of(".18"), Some(0.18));
        assert_eq!(number_of(" 0.5 "), Some(0.5));
        assert_eq!(number_of("2"), Some(1.));
        assert_eq!(number_of("-1"), Some(0.));
        assert_eq!(number_of("18%"), None);
        assert_eq!(number_of(""), None);
        assert_eq!(number_of("NaN"), None);
    }

    #[test]
    fn the_registry_gives_a_default_link_only_to_the_colours_that_have_one() {
        use loof_settings_model::Registry;
        let registry =
            Registry::from_value(&loof_registry::Registry.to_json()).expect("compiled registry");
        // A plain default has no link; an unknown id neither.
        assert_eq!(default_link_id(&registry, "palette.primary.500"), None);
        assert_eq!(default_link_id(&registry, "no.such.colour"), None);
        // A default that is a `color-mix` of a token with a linked alpha has one, whatever the id: this
        // follows the defaults of the registry that is compiled in.
        let linked: Vec<_> = registry
            .params()
            .iter()
            .filter(|param| param.kind == "color")
            .filter_map(|param| Some((param.id.clone(), default_link_id(&registry, &param.id)?)))
            .collect();
        for (id, link) in &linked {
            let numeric = registry
                .param(link)
                .unwrap_or_else(|| panic!("`{id}` links to `{link}`, which does not exist"));
            assert_eq!(numeric.kind, "number", "`{id}` links to `{link}`");
        }
    }

    #[test]
    fn the_list_offers_the_nineteen_reference_colours_grouped_like_the_registry() {
        let model = model();
        let entries = foundation_entries(model.registry(), |id| model.param_value(id).ok());
        assert_eq!(
            entries.len(),
            19,
            "{:?}",
            entries.iter().map(|(id, _)| id).collect::<Vec<_>>()
        );
        let groups: Vec<String> = {
            let mut groups: Vec<String> = Vec::new();
            for (_, entry) in &entries {
                let section = entry
                    .section
                    .clone()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                if groups.last() != Some(&section) {
                    groups.push(section);
                }
            }
            groups
        };
        assert_eq!(groups, ["Primary", "Plane", "Text", "Border", "Feedback"]);
        // Each entry carries its reference (its id); no alias, no expression.
        assert!(entries.iter().all(|(id, entry)| {
            entry
                .reference
                .as_ref()
                .is_some_and(|reference| reference == id.as_str())
        }));
        assert!(
            !entries
                .iter()
                .any(|(id, _)| id.contains("accent") || id.contains("semantic"))
        );
    }
}
