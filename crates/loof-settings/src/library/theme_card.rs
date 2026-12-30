//! The card of a Theme: what stands for a Theme on the page
//! `Theme` and in `Change Theme`, without drawing a piece of the desktop.
//!
//! ```text
//! ╭────────────────────────────────╮   the wallpaper of the preview: the Theme's background
//! │  ╭──────────────────────────╮  │   and two blobs, its primary and its info colour
//! │  │ ● ● ● ●            ╭───╮ │  │   the status colours (OK, Warning, Error, Info)
//! │  │                    │● ○│ │  │   gloofy at the Theme's radius, its full eye the primary
//! │  │ Catppuccin Mocha   ╰───╯ │  │   the name, in the Theme's strong text colour
//! │  ╰──────────────────────────╯  │   the inner card: the Theme's material and radius
//! ╰────────────────────────────────╯
//! ```
//!
//! Everything comes from the Theme's own tokens ([`ThemePreview`]). GPUI has no backdrop blur: the
//! material reads as the alpha of its fill over the blobs, as in the Library's miniature.
//!
//! The geometry is pure ([`CardLayout`]) and tested without a window.

use gpui::{
    AnyElement, BoxShadow, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div,
    point, prelude::FluentBuilder as _, px, rgb,
};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::tokens::alpha_hsla;
use loof_settings_model::catalog::ThemePreview;

/// The width the card's proportions are drawn at (the mockup's).
pub(crate) const BASE_WIDTH: f32 = 168.;
/// Height over width.
const RATIO: f32 = 80. / 168.;

fn hsla(value: u32) -> Hsla {
    rgb(value).into()
}

/// Where each part of a card `width` px wide stands, for a Theme of radius `radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CardLayout {
    pub width: f32,
    pub height: f32,
    /// The radius of the outer card: Settings' own, whatever the Theme.
    pub outer_radius: f32,
    /// How far the inner card stands from the outer one.
    pub inset: f32,
    /// The inner card's radius: the Theme's, at the card's scale.
    pub radius: f32,
    /// The padding of the inner card's content.
    pub pad: f32,
    pub dot: f32,
    pub dot_gap: f32,
    /// The top of the dots: higher than gloofy's centre, so that they weigh less.
    pub dot_top: f32,
    /// gloofy's side, and its radius (the Theme's, never more than round).
    pub gloofy: f32,
    pub gloofy_radius: f32,
    pub name_size: f32,
    pub name_bottom: f32,
}

impl CardLayout {
    pub(crate) fn of(width: f32, radius: f32) -> Self {
        let k = width / BASE_WIDTH;
        let height = width * RATIO;
        let inset = 12. * k;
        let pad = 8. * k;
        let gloofy = (height - 2. * inset) * 0.42;
        Self {
            width,
            height,
            outer_radius: 10. * k,
            inset,
            radius: (radius.max(0.) * k).min((height - 2. * inset) / 2.),
            pad,
            dot: (6. * k).max(4.),
            dot_gap: (4. * k).max(3.),
            dot_top: pad * 0.75,
            gloofy,
            gloofy_radius: (radius.max(0.) * k).min(gloofy / 2.),
            name_size: 12. * k,
            name_bottom: 7. * k,
        }
    }
}

/// gloofy's eyes in a square of side 90 (`gloof-gloofy-pose.svg` set in a square): centre and radii.
const EYES: [(f32, f32, f32, f32); 2] = [(27., 45., 11., 13.), (63., 45., 11., 13.)];

/// The card of a Theme, `width` px wide. `tag`, when there is one, sits in its bottom right corner
/// (`In use`, `Preview`).
pub(crate) fn theme_card(
    preview: &ThemePreview,
    name: &str,
    width: f32,
    tag: Option<AnyElement>,
) -> AnyElement {
    let at = CardLayout::of(width, preview.radius);
    let k = width / BASE_WIDTH;
    let strong = hsla(preview.strong);
    let inner_height = at.height - 2. * at.inset;

    // The wallpaper: the Theme's background and two blobs, its primary and its info colour. GPUI
    // clips a child to the rectangle of its parent, not to its rounded corners: the blobs stay
    // inside the card and take its radius where they touch a corner (owner's review of 17 Dec).
    let corner = px(at.outer_radius);
    let wallpaper = [
        // A quarter disc from the bottom left corner.
        div()
            .absolute()
            .left_0()
            .bottom_0()
            .w(px(72. * k))
            .h(px(70. * k))
            .rounded_tr(px(70. * k))
            .rounded_bl(corner)
            .bg(alpha_hsla(hsla(preview.primary), 0.45)),
        // A low hill against the bottom right corner.
        div()
            .absolute()
            .right_0()
            .bottom_0()
            .w(px(92. * k))
            .h(px(46. * k))
            .rounded_tl(px(46. * k))
            .rounded_tr(px(22. * k))
            .rounded_br(corner)
            .bg(alpha_hsla(hsla(preview.status.info), 0.35)),
    ];

    let dots = div()
        .absolute()
        .left(px(at.pad))
        .top(px(at.dot_top))
        .flex()
        .gap(px(at.dot_gap))
        .children(
            preview
                .status
                .colors()
                .map(|color| div().size(px(at.dot)).rounded_full().bg(hsla(color))),
        );

    let u = at.gloofy / 90.;
    let eye = |index: usize| {
        let (cx, cy, rx, ry) = EYES[index];
        div()
            .absolute()
            .left(px((cx - rx) * u))
            .top(px((cy - ry) * u))
            .w(px(2. * rx * u))
            .h(px(2. * ry * u))
            .rounded_full()
    };
    let gloofy = div()
        .absolute()
        .right(px(at.pad))
        .top(px(at.pad))
        .size(px(at.gloofy))
        .rounded(px(at.gloofy_radius))
        .bg(hsla(preview.raised))
        .border_1()
        .border_color(alpha_hsla(strong, 0.35))
        .child(eye(0).bg(hsla(preview.primary)))
        .child(eye(1).border(px((5. * u).max(1.))).border_color(strong));

    let name = div()
        .absolute()
        .left(px(at.pad))
        .right(px(at.pad))
        .bottom(px(at.name_bottom))
        .min_w_0()
        .ellipsis()
        .text_size(px(at.name_size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(strong)
        .child(SharedString::from(name.to_owned()));

    let material = div()
        .absolute()
        .left(px(at.inset))
        .top(px(at.inset))
        .w(px(at.width - 2. * at.inset))
        .h(px(inner_height))
        .rounded(px(at.radius))
        .overflow_hidden()
        .bg(alpha_hsla(hsla(preview.surface), preview.material_opacity))
        .border_1()
        .border_color(alpha_hsla(strong, 0.12))
        .shadow(vec![BoxShadow {
            color: alpha_hsla(gpui::black(), 0.35),
            offset: point(px(0.), px(2. * k)),
            blur_radius: px(10. * k),
            spread_radius: px(0.),
        }])
        .child(dots)
        .child(gloofy)
        .child(name);

    div()
        .relative()
        .flex_none()
        .w(px(at.width))
        .h(px(at.height))
        .rounded(corner)
        .overflow_hidden()
        .bg(hsla(preview.bg))
        .children(wallpaper)
        .child(material)
        .when_some(tag, |card, tag| {
            card.child(div().absolute().right(px(6.)).bottom(px(6.)).child(tag))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::CardLayout;

    #[test]
    fn the_card_keeps_its_proportions_and_the_themes_radius() {
        let small = CardLayout::of(168., 14.);
        assert_eq!(small.height, 80.);
        assert_eq!(small.radius, 14.);
        // gloofy takes the Theme's radius, never more than round.
        assert!(small.gloofy_radius <= small.gloofy / 2.);
        let square = CardLayout::of(168., 4.);
        assert_eq!(square.gloofy_radius, 4.);
        // Twice as wide, everything doubles, the radius with it.
        let large = CardLayout::of(336., 14.);
        assert_eq!(large.height, 160.);
        assert_eq!(large.radius, 28.);
        assert_eq!(large.inset, 2. * small.inset);
    }

    #[test]
    fn the_dots_sit_above_gloofys_centre() {
        let at = CardLayout::of(168., 8.);
        assert!(at.dot_top + at.dot / 2. < at.pad + at.gloofy / 2.);
    }
}
