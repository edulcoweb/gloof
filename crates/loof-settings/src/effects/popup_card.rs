//! The small Presentation the cards of Liquid's popups open and close (`liquid_popup`): a trigger
//! and a card in the colours of Settings, placed by a pose. Popup motion draws its own scene through
//! the warp of the host ([`super::popup_motion::scene`]); Liquid's body only needs a pose.

use gpui::{AnyElement, Hsla, div, prelude::*, px};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla};
use loof_style::popup_motion::Pose;

/// The trigger is pressed and the Presentation has not shown yet, in milliseconds.
pub(super) const ENTER_LEAD_MS: f32 = 350.;
/// The place stays empty after an exit, then the Presentation comes back over [`RETURN_MS`].
pub(super) const EXIT_GONE_MS: f32 = 450.;
pub(super) const RETURN_MS: f32 = 200.;

/// What the field of a card gives a scene: 62 × 68 px (the 68 px card minus its border and padding;
/// the field has no frame of its own).
pub(super) const W: f32 = 62.;
pub(super) const H: f32 = 68.;
/// The Presentation at rest: a card, centred, and its place.
pub(super) const POPUP: (f32, f32) = (40., 32.);
const POPUP_AT: (f32, f32) = ((W - POPUP.0) / 2., 9.);
pub(super) const CENTER: (f32, f32) = (POPUP.0 / 2., POPUP.1 / 2.);
/// The trigger it opens from, under it and to the left.
const TRIGGER: (f32, f32) = (13., 52.);
const TRIGGER_SIZE: (f32, f32) = (18., 6.);
/// The trigger, in the local space of the Presentation.
pub(super) const TRIGGER_LOCAL: (f32, f32) = (
    TRIGGER.0 + TRIGGER_SIZE.0 / 2. - POPUP_AT.0,
    TRIGGER.1 + TRIGGER_SIZE.1 / 2. - POPUP_AT.1,
);
/// The Presentation of the card is about a tenth the size of a Flyout: the travel is scaled by half
/// and held to what the well can show.
pub(super) const TRAVEL_SCALE: f32 = 0.5;
pub(super) const MAX_TRAVEL: f32 = 34.;

/// Where a Presentation is on the card: its pose, and the point of the Presentation it scales about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub pose: Pose,
    /// In the local space of the Presentation, in px.
    pub origin: (f32, f32),
}

impl Stage {
    pub(super) const REST: Self = Self {
        pose: Pose::REST,
        origin: CENTER,
    };
}

/// A pose of the host as the card draws it (its change of size enlarged so that it reads).
pub(super) fn miniature(pose: Pose) -> Pose {
    Pose {
        scale: super::popup_motion::scene::miniature_scale(pose.scale),
        ..pose
    }
}

/// The top left corner of the Presentation at `stage`, and its scale.
pub(super) fn placed(stage: Stage) -> (f32, f32, f32) {
    let s = stage.pose.scale.max(0.01);
    let left = POPUP_AT.0 + stage.origin.0 * (1. - s) + stage.pose.offset.0;
    let top = POPUP_AT.1 + stage.origin.1 * (1. - s) + stage.pose.offset.1;
    (left, top, s)
}

/// The outline of the Presentation at `stage`: dotted, in the colour of its border, over the card.
pub(super) fn outline(stage: Stage, t: &Tokens) -> AnyElement {
    let (left, top, s) = placed(stage);
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(POPUP.0 * s))
        .h(px(POPUP.1 * s))
        .rounded(px(7. * s))
        .border_1()
        .border_dashed()
        .border_color(alpha_hsla(t.colors.primary_300, 0.95))
        .into_any_element()
}

/// What a card of the Presentation holds, at the scale `s`: a glyph, a title and two lines of text.
pub(super) fn card_contents(s: f32, t: &Tokens) -> Vec<gpui::Div> {
    let c = &t.colors;
    let line = |x: f32, y: f32, length: f32, color: Hsla| {
        div()
            .absolute()
            .left(px(x * s))
            .top(px(y * s))
            .w(px(length * s))
            .h(px(3. * s))
            .rounded(px(1.5 * s))
            .bg(color)
    };
    vec![
        div()
            .absolute()
            .left(px(6. * s))
            .top(px(6. * s))
            .size(px(6. * s))
            .rounded(px(2. * s))
            .bg(c.primary_400),
        line(15., 7.5, 18., alpha_hsla(c.text_muted, 0.8)),
        line(6., 17., 28., alpha_hsla(c.text_muted, 0.4)),
        line(6., 23., 20., alpha_hsla(c.text_muted, 0.4)),
    ]
}

/// The Presentation: a card in the colours of Settings, a title and two lines of text, at `stage`.
fn presentation(stage: Stage, t: &Tokens) -> AnyElement {
    let (left, top, s) = placed(stage);
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(POPUP.0 * s))
        .h(px(POPUP.1 * s))
        .rounded(px(7. * s))
        .border_1()
        .border_color(alpha_hsla(t.colors.primary_300, 0.6))
        .bg(t.colors.surface)
        .opacity(stage.pose.opacity)
        .children(card_contents(s, t))
        .into_any_element()
}

/// The trigger the Presentation opens from (orchid while it is being used).
pub(super) fn trigger(pressed: bool, t: &Tokens) -> gpui::Div {
    let c = &t.colors;
    div()
        .absolute()
        .left(px(TRIGGER.0))
        .top(px(TRIGGER.1))
        .w(px(TRIGGER_SIZE.0))
        .h(px(TRIGGER_SIZE.1))
        .rounded(px(3.))
        .bg(if pressed {
            c.primary_300
        } else {
            alpha_hsla(c.text_muted, 0.5)
        })
}

/// The scene of a card that opens or closes a Presentation: the trigger (orchid while it is being
/// used) and the Presentation at its pose, with `ghost` outlined if the card is still.
pub(super) fn popup_scene(
    stage: Option<Stage>,
    ghost: Option<Stage>,
    pressed: bool,
    t: &Tokens,
) -> AnyElement {
    let trigger = trigger(pressed, t);
    div()
        .size_full()
        .relative()
        .child(trigger)
        .children(stage.map(|stage| presentation(stage, t)))
        .children(ghost.map(|ghost| outline(ghost, t)))
        .into_any_element()
}
