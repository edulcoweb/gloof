//! The Settings tokens, fed by the active Theme.
//!
//! The core does not send `ToUi::Style` to the Settings role (see
//! `loof_settings_model::chrome_tokens`): the palette and the radii come from the active Theme's
//! composed values, which the snapshot carries (`appearance.library.composed_values`) and which the
//! answer to a save or a Library action updates. Without an override, or without a core, the
//! `settings-theme.css` fallback tokens stay in place: a default Theme changes nothing in the
//! application's look.

use loof_gpui_kit::tokens::{Palette, Radii, Tokens};
use loof_settings_model::Values;
use loof_settings_model::chrome_tokens::{TokenOverrides, token_overrides};

use crate::app::Shell;

/// The token set of a set of overrides.
pub fn tokens_from(overrides: &TokenOverrides) -> Tokens {
    let mut palette = Palette::fallback();
    for (name, value) in &overrides.colors {
        palette.set(name, value);
    }
    let mut radii = Radii::FALLBACK;
    for (name, radius) in &overrides.radii {
        match *name {
            "--radius-sm" => radii.sm = *radius,
            "--radius" => radii.md = *radius,
            "--radius-lg" => radii.lg = *radius,
            _ => {}
        }
    }
    Tokens::from_palette(&palette, radii)
}

/// The values from which Settings draws its tokens: those of the Theme preview in progress (what
/// the core shows the surfaces, candidate composition included) as long as the model wants one,
/// otherwise the composed values of the saved Theme, otherwise those of the active base Theme.
/// Settings thus follows the desktop at the same moment, without Save.
pub fn token_source(
    previewing: bool,
    preview_values: Option<&Values>,
    composed: Option<&Values>,
    active_base: Option<&Values>,
) -> Option<Values> {
    previewing
        .then_some(preview_values)
        .flatten()
        .or(composed)
        .or(active_base)
        .cloned()
}

impl Shell {
    fn token_source_values(&self) -> Option<Values> {
        let library = self.settings.library();
        let values = token_source(
            self.settings.theme_preview_params().is_some(),
            self.previews.theme_values(),
            library.and_then(|library| library.composed_values.as_ref()),
            library
                .and_then(|library| library.active_base())
                .map(|theme| &theme.values),
        );
        // The demonstration under another Theme: its values lie under whatever a demo
        // library sets, so that every scenario is drawn with that Theme's palette.
        match crate::offline::offline_theme() {
            Some(theme) => {
                let mut merged = theme.values.clone();
                merged.extend(values.unwrap_or_default());
                Some(merged)
            }
            None => values,
        }
    }

    /// Sets the active Theme's tokens if its composed values changed since last time.
    /// The windows repaint with the new tokens.
    pub(crate) fn sync_tokens(&mut self, cx: &mut gpui::Context<Self>) {
        let values = self.token_source_values();
        if values == self.theme_values {
            return;
        }
        self.theme_values = values;
        let overrides = match &self.theme_values {
            Some(values) => token_overrides(self.settings.registry(), values),
            None => TokenOverrides::default(),
        };
        tokens_from(&overrides).install(cx);
        cx.refresh_windows();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(primary: &str) -> Values {
        Values::from([("palette.primary.500".to_owned(), primary.to_owned())])
    }

    // "Use as base" opens a preview; Settings takes its tokens from its values, like the
    // surfaces, without waiting for Save.
    #[test]
    fn settings_tokens_follow_the_preview_while_one_is_wanted() {
        let (preview, saved, base) = (values("#111111"), values("#222222"), values("#333333"));
        let source = |previewing, preview: Option<&Values>| {
            token_source(previewing, preview, Some(&saved), Some(&base))
        };
        assert_eq!(source(true, Some(&preview)), Some(preview.clone()));
        // Waiting for the core's answer, or no more draft (Discard, Save): the saved Theme.
        assert_eq!(source(true, None), Some(saved.clone()));
        assert_eq!(source(false, Some(&preview)), Some(saved.clone()));
        assert_eq!(
            token_source(false, None, None, Some(&base)),
            Some(base.clone())
        );
        assert_eq!(token_source(true, None, None, None), None);
    }

    #[test]
    fn no_override_is_the_fallback_set() {
        assert_eq!(tokens_from(&TokenOverrides::default()), Tokens::fallback());
    }

    // A user Theme whose text is almost invisible on its backgrounds: the Settings tokens
    // adjust the text's luminance (4.5:1 on each background), never the Theme's backgrounds.
    #[test]
    fn a_theme_with_unreadable_text_gets_readable_text_tokens() {
        let overrides = TokenOverrides {
            colors: vec![
                ("--bg", "#101216".to_owned()),
                ("--surface", "#14161c".to_owned()),
                ("--text", "#1c1f27".to_owned()),
                ("--text-strong", "#20232c".to_owned()),
                ("--text-muted", "#181a21".to_owned()),
            ],
            radii: Vec::new(),
        };
        let tokens = tokens_from(&overrides);
        let colors = &tokens.colors;
        let containers = colors.containers();
        for (name, text) in [
            ("text", colors.text),
            ("text-strong", colors.text_strong),
            ("text-muted", colors.text_muted),
            ("text-faint", colors.text_faint),
        ] {
            let worst = loof_gpui_kit::tokens::worst_contrast(text.to_rgb(), &containers);
            assert!(worst >= 4.5, "{name}: {worst:.2}");
        }
        // The Theme's background is the Theme's.
        assert_eq!(
            loof_gpui_kit::tokens::format_hex(colors.bg.to_rgb()),
            "#101216"
        );
    }

    #[test]
    fn overrides_rederive_the_palette_and_the_radii() {
        let overrides = TokenOverrides {
            colors: vec![("--primary-500", "#3366ff".to_owned())],
            radii: vec![("--radius", 12.), ("--radius-lg", 30.)],
        };
        let tokens = tokens_from(&overrides);
        let base = Tokens::fallback();
        assert_ne!(tokens.colors.primary_500, base.colors.primary_500);
        assert_ne!(
            tokens.colors.control_bg_selected,
            base.colors.control_bg_selected
        );
        assert_eq!(tokens.colors.text, base.colors.text);
        assert_eq!((tokens.radii.md, tokens.radii.lg), (12., 30.));
        assert_eq!(tokens.radii.sm, base.radii.sm);
    }
}
