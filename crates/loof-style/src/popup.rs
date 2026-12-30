//! Popup slice: the Theme's three transient surfaces (Flyout, Panel,
//! Overlay), derived from the registry (`consumers` contains `"popup"`) instead of a hand-written
//! `TOKENS` list. The CSS names remain those of the text evaluated by the layers (unchanged); only
//! the output (`Style`) is now indexed by id. How they enter and leave is no longer the Theme's: it
//! is the Effect `gloof-surface-motion`'s (`motion_tokens()`, [`crate::popup_motion`]).

use crate::derive::token_by_id;
use crate::resolve::Token;

/// Tokens of a popup surface. The transparency of a row background or a border is the alpha of its
/// color, and so is the tint's. A popup draws no shadow (the window hugs the
/// frame).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub background_color: Token,
    pub background_material: Token,
    pub background_blur_radius: Token,
    pub item_background_color: Token,
    /// Top, right, bottom, left.
    pub border_width: [Token; 4],
    pub border_color: Token,
    pub radius: Token,
    /// Glass grain.
    pub glass: crate::glass::Glass,
    /// Veil of the Acrylic and Thin system materials.
    pub veil: crate::glass::Veil,
    /// The ink of the surface: its text, its muted text and its accent, which follow All
    /// popups (`surfaces.common.composed.*`) and the palette by default.
    pub text: Token,
    pub muted_text: Token,
    pub accent: Token,
}

/// `object` is the registry name segment (`"flyout"`, `"panel"`, `"overlay"`, under
/// `surfaces.<object>.*`).
fn surface(object: &str) -> Surface {
    let id = |suffix: &str| token_by_id(&format!("surfaces.{object}.{suffix}"));
    Surface {
        background_color: id("background.color"),
        background_material: id("background.material"),
        background_blur_radius: id("background.blur-radius"),
        item_background_color: id("items.background.color"),
        border_width: ["top", "right", "bottom", "left"]
            .map(|side| id(&format!("frame.border.width.{side}"))),
        border_color: id("frame.border.color"),
        radius: id("frame.radius"),
        glass: crate::glass::glass(&format!("surfaces.{object}")),
        veil: crate::glass::veil(&format!("surfaces.{object}")),
        text: id("composed.text"),
        muted_text: id("composed.muted-text"),
        accent: id("composed.accent"),
    }
}

/// The ids of the Effect `gloof-surface-motion` (`effects.surface-motion.*`, version 3): how
/// Flyout, Panel and Overlay enter and leave, the same for the three. Absent from the style while
/// the Effect is inactive; `applies` says, apart, which of the three it animates. Read as a
/// [`crate::popup_score::Score`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionTokens {
    /// What the motion starts from: the trigger, the pointer or one of nine points of the popup.
    pub origin: Token,
    pub enter_duration: Token,
    pub exit_duration: Token,
    /// On, the exit plays the entrance backwards and [`Self::exit`] is not read.
    pub exit_mirror: Token,
    /// The components of the entrance (no prefix) and of the exit (`exit-`).
    pub enter: ActTokens,
    pub exit: ActTokens,
    /// `[flyout, panel, overlay]`: `1` for a Presentation the Effect applies to, `0` for the others.
    pub applies: [Token; 3],
}

/// The switch, the range and the tempo of one component of an act.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpanTokens {
    pub on: Token,
    pub start: Token,
    pub end: Token,
    /// `x1, y1, x2, y2` of its tempo; the bounce and the waves have none.
    pub curve: Option<[Token; 4]>,
}

/// The ids of one act of the Effect: its nine components and their values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActTokens {
    pub zoom: SpanTokens,
    pub slide: SpanTokens,
    pub fade: SpanTokens,
    pub bounce: SpanTokens,
    pub funnel: SpanTokens,
    pub rotation: SpanTokens,
    pub tilt: SpanTokens,
    pub waves: SpanTokens,
    pub folds: SpanTokens,
    pub zoom_from: Token,
    pub slide_distance: Token,
    pub bounce_overshoot: Token,
    pub funnel_neck: Token,
    pub funnel_travel: Token,
    /// `x1, y1, x2, y2` of the shape of the funnel's sides.
    pub funnel_sides: [Token; 4],
    pub funnel_bend_end: Token,
    pub funnel_slide_start: Token,
    pub rotation_angle: Token,
    pub rotation_turns: Token,
    pub tilt_x: Token,
    pub tilt_y: Token,
    pub tilt_perspective: Token,
    pub waves_amplitude: Token,
    pub waves_count: Token,
    pub waves_speed: Token,
    pub folds_count: Token,
    pub folds_depth: Token,
}

fn act_tokens(prefix: &str) -> ActTokens {
    let id = |suffix: &str| token_by_id(&format!("effects.surface-motion.{prefix}{suffix}"));
    let four = |name: &str| ["x1", "y1", "x2", "y2"].map(|end| id(&format!("{name}-{end}")));
    let span = |name: &str, curved: bool| SpanTokens {
        on: id(name),
        start: id(&format!("{name}-start")),
        end: id(&format!("{name}-end")),
        curve: curved.then(|| four(&format!("{name}-curve"))),
    };
    ActTokens {
        zoom: span("zoom", true),
        slide: span("slide", true),
        fade: span("fade", true),
        bounce: span("bounce", false),
        funnel: span("funnel", true),
        rotation: span("rotation", true),
        tilt: span("tilt", true),
        waves: span("waves", false),
        folds: span("folds", true),
        zoom_from: id("zoom-from"),
        slide_distance: id("slide-distance"),
        bounce_overshoot: id("bounce-overshoot"),
        funnel_neck: id("funnel-neck"),
        funnel_travel: id("funnel-travel"),
        funnel_sides: four("funnel-sides"),
        funnel_bend_end: id("funnel-bend-end"),
        funnel_slide_start: id("funnel-slide-start"),
        rotation_angle: id("rotation-angle"),
        rotation_turns: id("rotation-turns"),
        tilt_x: id("tilt-x"),
        tilt_y: id("tilt-y"),
        tilt_perspective: id("tilt-perspective"),
        waves_amplitude: id("waves-amplitude"),
        waves_count: id("waves-count"),
        waves_speed: id("waves-speed"),
        folds_count: id("folds-count"),
        folds_depth: id("folds-depth"),
    }
}

/// The Effect's tokens, see [`MotionTokens`].
pub fn motion() -> MotionTokens {
    let id = |suffix: &str| token_by_id(&format!("effects.surface-motion.{suffix}"));
    MotionTokens {
        origin: id("origin"),
        enter_duration: id("enter-duration"),
        exit_duration: id("exit-duration"),
        exit_mirror: id("exit-mirror"),
        enter: act_tokens(""),
        exit: act_tokens("exit-"),
        applies: [id("flyout"), id("panel"), id("overlay")],
    }
}

/// All the optional tokens of the Effect `gloof-surface-motion`: absent while the Effect is
/// inactive.
pub fn motion_tokens() -> &'static [Token] {
    crate::derive::surface_motion_tokens()
}

/// The ids of the Effect `gloof-liquid` the popup surfaces read (`effects.liquid.*`): the
/// liquid their material is made of ([`crate::popup_body`]). Absent from the style while the Effect
/// is inactive or given no popup; `applies` says which of the three are liquid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiquidTokens {
    pub character: Token,
    pub amount: Token,
    pub stiffness: Token,
    pub wave_speed: Token,
    pub damping: Token,
    pub viscosity: Token,
    pub highlights: Token,
    pub impact: Token,
    pub wake_strength: Token,
    pub wake_width: Token,
    /// `[flyout, panel, overlay]`: `1` for a Presentation the Effect applies to, `0` for the others.
    pub applies: [Token; 3],
}

/// The Effect Liquid's tokens, see [`LiquidTokens`].
pub fn liquid() -> LiquidTokens {
    let id = |suffix: &str| token_by_id(&format!("effects.liquid.{suffix}"));
    LiquidTokens {
        character: id("character"),
        amount: id("amount"),
        stiffness: id("stiffness"),
        wave_speed: id("wave-speed"),
        damping: id("damping"),
        viscosity: id("viscosity"),
        highlights: id("highlights"),
        impact: id("impact"),
        wake_strength: id("wake-strength"),
        wake_width: id("wake-width"),
        applies: [id("flyout"), id("panel"), id("overlay")],
    }
}

/// The optional tokens of the Effect `gloof-liquid` a popup surface reads: absent while the
/// Effect is inactive.
pub fn liquid_tokens() -> &'static [Token] {
    crate::derive::liquid_popup_tokens()
}

pub fn flyout() -> Surface {
    surface("flyout")
}
pub fn panel() -> Surface {
    surface("panel")
}
/// The Overlay covers the screen: its border is a transparent color by default.
pub fn overlay() -> Surface {
    surface("overlay")
}

/// Geometry specific to each surface.
pub fn flyout_anchor_gap() -> Token {
    token_by_id("surfaces.flyout.geometry.anchor-gap")
}
pub fn flyout_screen_margin() -> Token {
    token_by_id("surfaces.flyout.geometry.screen-margin")
}
pub fn flyout_max_width() -> Token {
    token_by_id("surfaces.flyout.geometry.max-width")
}
pub fn panel_anchor_gap() -> Token {
    token_by_id("surfaces.panel.geometry.anchor-gap")
}
pub fn panel_screen_margin() -> Token {
    token_by_id("surfaces.panel.geometry.screen-margin")
}
pub fn panel_width() -> Token {
    token_by_id("surfaces.panel.geometry.width")
}
pub fn panel_height() -> Token {
    token_by_id("surfaces.panel.geometry.height")
}
pub fn overlay_inset() -> Token {
    token_by_id("surfaces.overlay.geometry.inset")
}
pub fn overlay_content_max_width() -> Token {
    token_by_id("surfaces.overlay.geometry.content-max-width")
}

/// The palette's text and accents: what a view draws where its surface's ink ([`Surface::text`],
/// [`Surface::muted_text`], [`Surface::accent`]) is absent, and its strong text and accent steps.
pub fn text() -> Token {
    token_by_id("palette.semantic.text")
}
pub fn text_muted() -> Token {
    token_by_id("palette.semantic.text-muted")
}
pub fn text_strong() -> Token {
    token_by_id("palette.text.strong")
}
pub fn primary() -> Token {
    token_by_id("palette.primary.500")
}
/// `primary-400`: hover and focus, one step above rest (keyboard focus ring).
pub fn primary_hover() -> Token {
    token_by_id("palette.primary.400")
}
pub fn primary_soft() -> Token {
    token_by_id("palette.primary.300")
}
pub fn primary_strong() -> Token {
    token_by_id("palette.primary.600")
}
pub fn danger() -> Token {
    token_by_id("palette.feedback.danger")
}
pub fn raised() -> Token {
    token_by_id("palette.plane.raised")
}
pub fn radius() -> Token {
    token_by_id("shape.radius")
}

/// All the tokens of the Popup slice.
pub fn tokens() -> &'static [Token] {
    crate::derive::popup_tokens()
}

/// Resolution of the registry defaults alone for the Popup slice — before the first `ToUi::Style`.
pub fn defaults() -> crate::resolve::Style {
    crate::derive::defaults(tokens())
}

/// Root-scope selectors of the PopupHost in the current files.
pub const ROOTS: &[&str] = &[":root", "html", ".popup-stage"];

/// Rules specific to each surface, where `popup.css` declares its grain: their names are
/// prefixed by the surface, reading them together mixes nothing up.
pub const SURFACE_RULES: &[&str] = &[
    ".popup-stage[data-popup-surface='flyout']",
    ".popup-stage[data-popup-surface='panel']",
    ".popup-stage[data-popup-surface='overlay']",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_surface_field_is_in_tokens() {
        let ids: Vec<&str> = tokens().iter().map(|t| t.id).collect();
        for surface in [flyout(), panel(), overlay()] {
            let fields = vec![
                surface.background_color,
                surface.background_material,
                surface.background_blur_radius,
                surface.item_background_color,
                surface.border_width[0],
                surface.border_width[1],
                surface.border_width[2],
                surface.border_width[3],
                surface.border_color,
                surface.radius,
                surface.glass.grain_opacity,
                surface.glass.grain_size,
                surface.veil.color,
                surface.veil.strength,
                surface.veil.depth,
                surface.text,
                surface.muted_text,
                surface.accent,
            ];
            for token in fields {
                assert!(ids.contains(&token.id), "{} outside the slice", token.id);
            }
        }
    }

    #[test]
    fn tokens_list_each_id_once() {
        let mut ids: Vec<&str> = tokens().iter().map(|t| t.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "id declared twice in popup::tokens()");
    }
}
