//! The "gloof" wordmark of the sidebar (mockup 1, `.wordmark`), taken from the brand's SVG
//! `assets/branding/prod/gloof-wordmark.svg`: vectorized Hanken Grotesk letters, solid eye
//! (`primary-500`), ring eye (`text-strong`), arc (`primary-300`).
//!
//! GPUI paints an SVG as a single-color mask; the wordmark has three (those of the tokens, which
//! therefore follow the core's palette). The brand file is therefore split at run time into three
//! layers with the same frame, superimposed: the ink, the solid eye and the arc. An update of the
//! brand file stays the single source.

use std::sync::OnceLock;

use gpui::{App, IntoElement, RenderOnce, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::tokens::tokens;

/// The brand's SVG, as the repository holds it.
const BRAND_SVG: &str = include_str!("../../../assets/branding/prod/gloof-wordmark.svg");

/// Proportions of the brand SVG's frame (`viewBox="0 0 3028.8 1724.6"`).
const ASPECT: f32 = 3028.8 / 1724.6;

/// A layer of the wordmark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The letters `g`, `l`, `f` and the ring eye: `text-strong`.
    Ink,
    /// The solid eye: `primary-500`.
    Eye,
    /// The arc: `primary-300`.
    Arc,
}

impl Layer {
    pub(crate) fn of(icon: Icon) -> Option<Self> {
        match icon {
            Icon::WordmarkInk => Some(Self::Ink),
            Icon::WordmarkEye => Some(Self::Eye),
            Icon::WordmarkArc => Some(Self::Arc),
            _ => None,
        }
    }

    fn of_line(line: &str) -> Option<Self> {
        let element = line.trim_start();
        if !(element.starts_with("<path") || element.starts_with("<ellipse")) {
            return None;
        }
        Some(if line.contains("primary-500") {
            Self::Eye
        } else if line.contains("primary-300") {
            Self::Arc
        } else {
            Self::Ink
        })
    }
}

/// An SVG containing only the elements of `layer`, with the same frame and the same transformation.
/// The colors are replaced by an opaque white: GPUI only uses the alpha.
pub fn layer_markup(layer: Layer) -> String {
    static LAYERS: OnceLock<[String; 3]> = OnceLock::new();
    let layers = LAYERS.get_or_init(|| {
        let build = |wanted: Layer| {
            let mut out = String::from(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3028.8 1724.6">"#,
            );
            let mut inside = false;
            for line in BRAND_SVG.lines() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("<g ") {
                    inside = true;
                    out.push_str(trimmed);
                } else if trimmed.starts_with("</g>") {
                    inside = false;
                    out.push_str("</g>");
                } else if inside && Layer::of_line(line) == Some(wanted) {
                    out.push_str(&strip_variables(trimmed));
                }
            }
            out.push_str("</svg>");
            out
        };
        [build(Layer::Ink), build(Layer::Eye), build(Layer::Arc)]
    });
    match layer {
        Layer::Ink => layers[0].clone(),
        Layer::Eye => layers[1].clone(),
        Layer::Arc => layers[2].clone(),
    }
}

/// `var(--text-strong, #eceef2)` becomes `#ffffff`: the mask has no CSS variables.
fn strip_variables(element: &str) -> String {
    let mut out = String::with_capacity(element.len());
    let mut rest = element;
    while let Some(start) = rest.find("var(") {
        out.push_str(&rest[..start]);
        match rest[start..].find(')') {
            Some(end) => {
                out.push_str("#ffffff");
                rest = &rest[start + end + 1..];
            }
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The wordmark, `height` px high (the width follows the proportions of the brand's frame).
#[derive(IntoElement)]
pub struct Wordmark {
    height: f32,
}

impl Wordmark {
    pub fn new(height: f32) -> Self {
        Self { height }
    }
}

impl RenderOnce for Wordmark {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let size = gpui::size(px(self.height * ASPECT), px(self.height));
        let layer = |which: Icon, color: gpui::Hsla| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(icon(which, size.width).h(size.height).text_color(color))
        };
        div()
            .relative()
            .flex_none()
            .w(size.width)
            .h(size.height)
            .child(layer(Icon::WordmarkInk, t.colors.text_strong))
            .child(layer(Icon::WordmarkEye, t.colors.primary_500))
            .child(layer(Icon::WordmarkArc, t.colors.primary_300))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_layers_split_the_brand_file_without_loss() {
        let ink = layer_markup(Layer::Ink);
        let eye = layer_markup(Layer::Eye);
        let arc = layer_markup(Layer::Arc);
        // g, l, f and the ring: three letters, one ring.
        assert_eq!(ink.matches("<path").count(), 3, "{ink}");
        assert_eq!(ink.matches("<ellipse").count(), 1);
        assert_eq!(eye.matches("<ellipse").count(), 1);
        assert_eq!(arc.matches("<path").count(), 1);
        for layer in [&ink, &eye, &arc] {
            assert!(layer.contains("viewBox=\"0 0 3028.8 1724.6\""));
            assert!(layer.contains("<g transform"), "{layer}");
            assert!(!layer.contains("var("));
            assert!(layer.ends_with("</g></svg>"));
        }
    }

    #[test]
    fn variables_become_an_opaque_mask() {
        assert_eq!(
            strip_variables(r#"<path fill="var(--text-strong, #eceef2)"/>"#),
            r##"<path fill="#ffffff"/>"##
        );
    }
}
