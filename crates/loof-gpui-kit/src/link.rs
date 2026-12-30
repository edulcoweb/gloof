//! The text link: one rule, in one place.
//!
//! A link is orchid, as the design system says: what answers the
//! gesture is the primary tint. It reads as text, so it takes the *text* step of the orchid, not
//! the fill: [`crate::tokens::Colors::accent_text`] at rest (`primary-300` where it reads on every
//! ground, a deeper step on a light Theme) and [`crate::tokens::Colors::accent_text_strong`] under
//! the pointer or the focus (`primary-200`, or one step further in the direction of more contrast
//! on a light Theme). Both are already held to 4.5:1 on every ground text sits on.
//!
//! The underline is part of the rule: a link carries a 1 px underline at rest, so it never relies
//! on colour alone (WCAG 1.4.1). The underline follows the text colour, so it brightens with the
//! hover. A word that *acts* in a row (`Open`, `Use gloof's`, `More ›`) is not a link: it has no
//! underline but the same two colours, through [`colors`].

use gpui::{Hsla, StatefulInteractiveElement, Styled};

use crate::tokens::Tokens;

/// The colours of a link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkColors {
    /// At rest.
    pub rest: Hsla,
    /// Under the pointer or the focus.
    pub hover: Hsla,
}

/// The colours of a text link, and of the words that act: orchid text, one step stronger on hover.
pub fn colors(tokens: &Tokens) -> LinkColors {
    LinkColors {
        rest: tokens.colors.accent_text,
        hover: tokens.colors.accent_text_strong,
    }
}

/// Dresses an element as a text link: orchid at rest, one step stronger on hover. The underline is
/// not set here (it applies to text, see [`underlined`]): put it on the label's own element.
pub fn text_link<E: Styled + StatefulInteractiveElement>(element: E, tokens: &Tokens) -> E {
    let LinkColors { rest, hover } = colors(tokens);
    element
        .text_color(rest)
        .hover(move |style| style.text_color(hover))
}

/// The label of a link, with its 1 px underline.
pub fn underlined<E: Styled>(label: E) -> E {
    label.underline()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::{Palette, Radii, TEXT_CONTRAST, contrast_ratio, hex};

    fn light() -> Tokens {
        let mut p = Palette::fallback();
        p.bg = hex(0xf4f1ec);
        p.surface = hex(0xfbfaf7);
        p.raised = hex(0xffffff);
        p.overlay = hex(0xece8e1);
        p.border_subtle = hex(0xe4dfd7);
        p.border = hex(0xcfc8bd);
        p.text_muted = hex(0x6b665e);
        p.text = hex(0x2f2b26);
        p.text_strong = hex(0x1a1815);
        p.primary_200 = hex(0xecd3f0);
        p.primary_300 = hex(0xd39ade);
        p.primary_400 = hex(0xb964c9);
        p.primary_500 = hex(0xa347b5);
        p.primary_600 = hex(0x87309a);
        p.primary_700 = hex(0x6c2580);
        Tokens::from_palette(&p, Radii::FALLBACK)
    }

    #[test]
    fn a_link_is_the_orchid_text_step_in_every_theme() {
        for (name, t) in [("dark", Tokens::fallback()), ("light", light())] {
            let link = colors(&t);
            assert_eq!(link.rest, t.colors.accent_text, "{name} rest");
            assert_eq!(link.hover, t.colors.accent_text_strong, "{name} hover");
            assert_ne!(link.rest, link.hover, "{name}: the hover must show");
            // Not the neutral text it replaces.
            assert_ne!(link.rest, t.colors.text, "{name}: a link is orchid");
        }
    }

    #[test]
    fn a_link_reads_on_every_ground_at_rest_and_on_hover() {
        for (name, t) in [("dark", Tokens::fallback()), ("light", light())] {
            let link = colors(&t);
            for (state, color) in [("rest", link.rest), ("hover", link.hover)] {
                for ground in t.colors.containers() {
                    let ratio = contrast_ratio(color.to_rgb(), ground);
                    assert!(
                        ratio >= TEXT_CONTRAST,
                        "{name} {state}: {ratio:.2}:1 on {ground:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_hover_goes_toward_more_contrast_than_the_rest() {
        for (name, t) in [("dark", Tokens::fallback()), ("light", light())] {
            let link = colors(&t);
            for ground in t.colors.containers() {
                let rest = contrast_ratio(link.rest.to_rgb(), ground);
                let hover = contrast_ratio(link.hover.to_rgb(), ground);
                assert!(hover >= rest - 0.01, "{name}: {hover:.2} < {rest:.2}");
            }
        }
    }
}
