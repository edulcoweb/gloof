//! Common mechanics of the controls: visual states, look per state, activation and keyboard
//! navigation. No window is needed to test the logic part.
//!
//! Every control comes in five states (`normal`, `hover`, `focus`, `disabled`, `error`). Each
//! widget computes a [`Looks`] (one [`Look`] per state) from the tokens; [`StateStyle`] derives
//! from it what applies at rest and what GPUI must apply on hover and focus. The forced state
//! ([`ControlState`] passed to `.preview(…)`) serves the gallery: it freezes a look to show it in a
//! capture, where the real state depends on the mouse and keyboard.

use gpui::{
    BoxShadow, FontWeight, Hsla, InteractiveElement, KeyDownEvent, Keystroke, Pixels, Rgba,
    StatefulInteractiveElement, Styled, px,
};

use crate::tokens::{
    NON_TEXT_CONTRAST, TEXT_CONTRAST, Tokens, contrast_ratio, ensure_contrast, over,
};

/// Visual state of a control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ControlState {
    #[default]
    Normal,
    Hover,
    Focus,
    Disabled,
    Error,
}

impl ControlState {
    /// The five states, in the order of the gallery columns.
    pub const ALL: [ControlState; 5] = [
        ControlState::Normal,
        ControlState::Hover,
        ControlState::Focus,
        ControlState::Disabled,
        ControlState::Error,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ControlState::Normal => "normal",
            ControlState::Hover => "hover",
            ControlState::Focus => "focus",
            ControlState::Disabled => "disabled",
            ControlState::Error => "error",
        }
    }

    /// A forced state freezes the look: neither real hover nor focus is added to it.
    pub fn is_interactive(self) -> bool {
        matches!(self, ControlState::Normal)
    }
}

/// Look of a control in a state.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub bg: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    /// Focus (or alert) ring drawn as a shadow without blur.
    pub ring: Option<BoxShadow>,
    pub opacity: f32,
}

impl Look {
    /// Applies background, border, text and ring to an element or to a style refinement.
    pub fn apply<S: Styled>(&self, element: S) -> S {
        let element = element
            .bg(self.bg)
            .border_color(self.border)
            .text_color(self.text);
        match &self.ring {
            Some(ring) => element.shadow(vec![ring.clone()]),
            None => element.shadow(Vec::new()),
        }
    }
}

/// A [`Look`] per state.
#[derive(Clone, Debug, PartialEq)]
pub struct Looks {
    pub normal: Look,
    pub hover: Look,
    pub focus: Look,
    pub disabled: Look,
    pub error: Look,
}

/// The color without transparency: a border raised for contrast must be visible.
fn opaque(color: Hsla) -> Rgba {
    Rgba {
        a: 1.,
        ..color.to_rgb()
    }
}

impl Looks {
    /// Text fallback rule: in each state (except disabled, exempt), the text reaches 4.5:1 on its
    /// background (the look's background, or, if it is translucent, each background where the
    /// widget can sit). Only the text adjusts, toward light or dark; the backgrounds stay the
    /// Theme's.
    pub fn legible(mut self, t: &Tokens) -> Self {
        let containers = t.colors.containers();
        for look in [
            &mut self.normal,
            &mut self.hover,
            &mut self.focus,
            &mut self.error,
        ] {
            let backdrops: Vec<Rgba> = containers
                .iter()
                .map(|container| over(look.bg.to_rgb(), *container))
                .collect();
            look.text = ensure_contrast(look.text.to_rgb(), &backdrops, TEXT_CONTRAST).into();
        }
        self
    }

    /// Fallback rule for a control's limit: at rest and on hover, its border or
    /// fill reaches 3:1 on each background; otherwise the border adjusts.
    pub fn bounded(mut self, t: &Tokens) -> Self {
        let containers = t.colors.containers();
        for look in [&mut self.normal, &mut self.hover] {
            let fill_ok = containers
                .iter()
                .all(|container| contrast_ratio(look.bg.to_rgb(), *container) >= NON_TEXT_CONTRAST);
            if !fill_ok {
                look.border =
                    ensure_contrast(opaque(look.border), &containers, NON_TEXT_CONTRAST).into();
            }
        }
        self
    }

    /// Fallback rule for the focus indicator: its border, ring or fill reaches
    /// 3:1 on each background; otherwise the focus state's border adjusts.
    pub fn focusable(mut self, t: &Tokens) -> Self {
        let containers = t.colors.containers();
        let look = &mut self.focus;
        let ring = look.ring.as_ref().map(|ring| ring.color.to_rgb());
        let visible = containers.iter().all(|container| {
            let fill = contrast_ratio(look.bg.to_rgb(), *container);
            let border = contrast_ratio(look.border.to_rgb(), *container);
            let ring = ring.map_or(1., |ring| contrast_ratio(ring, *container));
            fill.max(border).max(ring) >= NON_TEXT_CONTRAST
        });
        if !visible {
            look.border =
                ensure_contrast(opaque(look.border), &containers, NON_TEXT_CONTRAST).into();
        }
        self
    }
}

/// The tone of the value a field displays: an own value is in `text-strong`, mono
/// 600; an inherited or hidden value is in `text-muted`, normal weight; without instruction, the
/// control's look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ValueTone {
    #[default]
    Normal,
    Strong,
    Muted,
}

impl ValueTone {
    /// The color and weight of the value; `base`: the text of the control's look. A locked control
    /// (`locked`, inherited value) keeps its look.
    pub fn resolve(self, base: Hsla, locked: bool, t: &Tokens) -> (Hsla, FontWeight) {
        match self {
            _ if locked => (base, FontWeight::NORMAL),
            ValueTone::Normal => (base, FontWeight::NORMAL),
            ValueTone::Strong => (t.colors.text_strong, FontWeight::SEMIBOLD),
            ValueTone::Muted => (t.colors.text_muted, FontWeight::NORMAL),
        }
    }
}

/// What applies to an element: rest, then the hover and focus refinements (absent
/// when the state is forced, disabled or in error).
#[derive(Clone, Debug, PartialEq)]
pub struct StateStyle {
    pub state: ControlState,
    pub base: Look,
    pub hover: Option<Look>,
    pub focus: Option<Look>,
    /// Dashed border: the value is inherited and locked ([`Looks::inherited_style`]).
    pub dashed: bool,
}

impl Looks {
    pub fn get(&self, state: ControlState) -> &Look {
        match state {
            ControlState::Normal => &self.normal,
            ControlState::Hover => &self.hover,
            ControlState::Focus => &self.focus,
            ControlState::Disabled => &self.disabled,
            ControlState::Error => &self.error,
        }
    }

    /// Effective state: the forced state wins, then `disabled`, then `error`.
    pub fn effective(disabled: bool, error: bool, forced: Option<ControlState>) -> ControlState {
        forced.unwrap_or(if disabled {
            ControlState::Disabled
        } else if error {
            ControlState::Error
        } else {
            ControlState::Normal
        })
    }

    pub fn style(&self, disabled: bool, error: bool, forced: Option<ControlState>) -> StateStyle {
        let state = Self::effective(disabled, error, forced);
        let live = forced.is_none() && !disabled;
        StateStyle {
            state,
            base: self.get(state).clone(),
            // In error, hover changes nothing: the red stays readable.
            hover: (live && !error).then(|| self.hover.clone()),
            // In error, focus keeps the red: the error stays readable during the correction.
            focus: live.then(|| {
                if error {
                    self.error.clone()
                } else {
                    self.focus.clone()
                }
            }),
            dashed: false,
        }
    }

    /// Like [`style`](Self::style), for a control that shows an **inherited** value
    /// when `inherited`: the control is not interactive (disabled state: no gesture edits it), but
    /// it stays readable, without the dimming of a disabled control: value in `text-muted`, normal
    /// weight, dashed border. A forced state (gallery) wins.
    pub fn inherited_style(
        &self,
        inherited: bool,
        disabled: bool,
        error: bool,
        forced: Option<ControlState>,
        t: &Tokens,
    ) -> StateStyle {
        self.inherited_style_with(
            inherited,
            disabled,
            error,
            forced,
            Look {
                opacity: 1.,
                text: t.colors.text_muted,
                ..self.disabled.clone()
            },
        )
    }

    /// [`inherited_style`](Self::inherited_style) with the `locked` look that the control chooses
    /// for its inherited value (a switch, a card, a slider do not lock like a field).
    pub fn inherited_style_with(
        &self,
        inherited: bool,
        disabled: bool,
        error: bool,
        forced: Option<ControlState>,
        locked: Look,
    ) -> StateStyle {
        if !inherited || forced.is_some() {
            return self.style(disabled, error, forced);
        }
        let mut style = self.style(true, false, None);
        style.base = locked;
        style.dashed = true;
        style
    }

    /// [`inherited_style`](Self::inherited_style) for a control that may be `editable` while it
    /// shows an inherited value (the rows of Carve's Look face): the same muted value and
    /// dashed border, but no lock, so the control keeps its state, its hover, its focus and its
    /// gestures. With `editable` false it is exactly [`inherited_style`](Self::inherited_style).
    pub fn inheriting_style(
        &self,
        inherited: bool,
        editable: bool,
        disabled: bool,
        error: bool,
        forced: Option<ControlState>,
        t: &Tokens,
    ) -> StateStyle {
        self.inheriting_style_with(
            inherited,
            editable,
            disabled,
            error,
            forced,
            Look {
                opacity: 1.,
                text: t.colors.text_muted,
                ..self.disabled.clone()
            },
        )
    }

    /// [`inheriting_style`](Self::inheriting_style) with the `locked` look that the control chooses
    /// for its inherited value.
    pub fn inheriting_style_with(
        &self,
        inherited: bool,
        editable: bool,
        disabled: bool,
        error: bool,
        forced: Option<ControlState>,
        locked: Look,
    ) -> StateStyle {
        if !(inherited && editable) || forced.is_some() {
            return self.inherited_style_with(inherited, disabled, error, forced, locked);
        }
        let mut style = self.style(disabled, error, None);
        // A disabled or invalid control keeps the look of its state; a normal one wears the
        // inherited look and stays live.
        if style.state == ControlState::Normal {
            style.base = locked;
            style.dashed = true;
        }
        style
    }
}

/// Sets the rest look and wires hover and focus. The element must already be focusable
/// (`tab_index`) for `focus` to apply.
pub fn stateful<E>(element: E, style: &StateStyle) -> E
where
    E: Styled + StatefulInteractiveElement,
{
    let element = style.base.apply(element);
    let element = if style.dashed {
        element.border_dashed()
    } else {
        element
    };
    let element = if style.base.opacity < 1. {
        element.opacity(style.base.opacity)
    } else {
        element
    };
    let element = match &style.hover {
        Some(look) => {
            let look = look.clone();
            element.hover(move |refinement| look.apply(refinement))
        }
        None => element,
    };
    match &style.focus {
        Some(look) => {
            let look = look.clone();
            element.focus(move |refinement| look.apply(refinement))
        }
        None => element,
    }
}

/// Same thing for an element without an identifier: only the rest look applies.
pub fn static_look<E: Styled + InteractiveElement>(element: E, style: &StateStyle) -> E {
    let element = style.base.apply(element);
    let element = if style.dashed {
        element.border_dashed()
    } else {
        element
    };
    if style.base.opacity < 1. {
        element.opacity(style.base.opacity)
    } else {
        element
    }
}

/// Two-layer focus ring for a given edge: color and 3 px thickness.
pub fn ring(color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(3.),
    }
}

// ── Keyboard ─────────────────────────────────────────────────────────────────────────────────

/// Named keys used by the widgets (GPUI names: `enter`, `space`, `escape`…).
pub mod key {
    pub const ENTER: &str = "enter";
    pub const SPACE: &str = "space";
    pub const ESCAPE: &str = "escape";
    pub const TAB: &str = "tab";
    pub const UP: &str = "up";
    pub const DOWN: &str = "down";
    pub const LEFT: &str = "left";
    pub const RIGHT: &str = "right";
    pub const HOME: &str = "home";
    pub const END: &str = "end";
    pub const PAGE_UP: &str = "pageup";
    pub const PAGE_DOWN: &str = "pagedown";
    pub const BACKSPACE: &str = "backspace";
    pub const DELETE: &str = "delete";
}

fn plain(keystroke: &Keystroke) -> bool {
    let m = &keystroke.modifiers;
    !(m.control || m.alt || m.platform || m.function)
}

/// Enter or Space, without modifier: activates the focused control.
pub fn is_activation(keystroke: &Keystroke) -> bool {
    plain(keystroke) && matches!(keystroke.key.as_str(), key::ENTER | key::SPACE)
}

/// Named key without modifier (Shift allowed: Shift+Tab stays a `tab` key).
pub fn is_key(keystroke: &Keystroke, name: &str) -> bool {
    plain(keystroke) && keystroke.key == name
}

/// Same thing from the GPUI event.
pub fn event_is_activation(event: &KeyDownEvent) -> bool {
    is_activation(&event.keystroke)
}

/// Direction of a move in a group (cards, segments, tabs, list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Prev,
    Next,
    First,
    Last,
}

/// Axis on which a group reacts to the arrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
    /// All four arrows (cards in a grid).
    Both,
}

/// Move requested by a key, according to the group's axis.
pub fn step_for_key(keystroke: &Keystroke, axis: Axis) -> Option<Step> {
    if !plain(keystroke) {
        return None;
    }
    let horizontal = matches!(axis, Axis::Horizontal | Axis::Both);
    let vertical = matches!(axis, Axis::Vertical | Axis::Both);
    match keystroke.key.as_str() {
        key::LEFT if horizontal => Some(Step::Prev),
        key::RIGHT if horizontal => Some(Step::Next),
        key::UP if vertical => Some(Step::Prev),
        key::DOWN if vertical => Some(Step::Next),
        key::HOME => Some(Step::First),
        key::END => Some(Step::Last),
        _ => None,
    }
}

/// Next index among `enabled` (list of "selectable" flags); does not wrap around.
/// `current` may be `None` (nothing selected): `Next` then takes the first, `Prev` the
/// last. `None` if no target exists.
pub fn step_index(current: Option<usize>, enabled: &[bool], step: Step) -> Option<usize> {
    let ok = |index: &usize| enabled.get(*index).copied().unwrap_or(false);
    match step {
        Step::First => (0..enabled.len()).find(ok),
        Step::Last => (0..enabled.len()).rev().find(ok),
        Step::Next => match current {
            None => (0..enabled.len()).find(ok),
            Some(c) => (c + 1..enabled.len()).find(ok),
        },
        Step::Prev => match current {
            None => (0..enabled.len()).rev().find(ok),
            Some(c) => (0..c.min(enabled.len())).rev().find(ok),
        },
    }
}

/// Scroll height per line and page step (px), for the scrolling area.
pub const LINE_STEP: Pixels = px(40.);

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn stroke(key: &str, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_owned(),
            key_char: None,
        }
    }

    #[test]
    fn enter_and_space_activate_only_without_modifiers() {
        assert!(is_activation(&stroke("enter", Modifiers::default())));
        assert!(is_activation(&stroke("space", Modifiers::default())));
        assert!(!is_activation(&stroke("space", Modifiers::control())));
        assert!(!is_activation(&stroke("a", Modifiers::default())));
        // Shift+Enter stays an activation (no side effect); Alt+Enter does not.
        assert!(is_activation(&stroke("enter", Modifiers::shift())));
        assert!(!is_activation(&stroke("enter", Modifiers::alt())));
    }

    #[test]
    fn arrows_follow_the_group_axis() {
        let left = stroke("left", Modifiers::default());
        let down = stroke("down", Modifiers::default());
        assert_eq!(step_for_key(&left, Axis::Horizontal), Some(Step::Prev));
        assert_eq!(step_for_key(&left, Axis::Vertical), None);
        assert_eq!(step_for_key(&down, Axis::Vertical), Some(Step::Next));
        assert_eq!(step_for_key(&down, Axis::Both), Some(Step::Next));
        assert_eq!(
            step_for_key(&stroke("end", Modifiers::default()), Axis::Horizontal),
            Some(Step::Last)
        );
        assert_eq!(
            step_for_key(&stroke("left", Modifiers::alt()), Axis::Both),
            None
        );
    }

    #[test]
    fn step_index_skips_disabled_and_never_wraps() {
        let enabled = [true, false, true, true];
        assert_eq!(step_index(Some(0), &enabled, Step::Next), Some(2));
        assert_eq!(step_index(Some(3), &enabled, Step::Next), None);
        assert_eq!(step_index(Some(2), &enabled, Step::Prev), Some(0));
        assert_eq!(step_index(Some(0), &enabled, Step::Prev), None);
        assert_eq!(step_index(None, &enabled, Step::Next), Some(0));
        assert_eq!(step_index(None, &enabled, Step::Prev), Some(3));
        assert_eq!(step_index(Some(2), &enabled, Step::First), Some(0));
        assert_eq!(step_index(Some(0), &enabled, Step::Last), Some(3));
        assert_eq!(step_index(None, &[false, false], Step::First), None);
        assert_eq!(step_index(None, &[], Step::Last), None);
    }

    fn look(opacity: f32) -> Look {
        Look {
            bg: gpui::black(),
            border: gpui::black(),
            text: gpui::white(),
            ring: None,
            opacity,
        }
    }

    fn looks() -> Looks {
        Looks {
            normal: look(1.),
            hover: look(1.),
            focus: look(1.),
            disabled: look(0.4),
            error: look(1.),
        }
    }

    #[test]
    fn an_inherited_control_is_locked_but_stays_readable() {
        let t = Tokens::fallback();
        let looks = looks();
        let style = looks.inherited_style(true, false, false, None, &t);
        // Not interactive, like a disabled control: no hover, no focus, nothing to edit.
        assert_eq!(style.state, ControlState::Disabled);
        assert!(style.hover.is_none() && style.focus.is_none());
        // Not faded: the value is muted and the border dashed instead.
        assert_eq!(style.base.opacity, 1.);
        assert_eq!(style.base.text, t.colors.text_muted);
        assert!(style.dashed);
        // Off, it is the ordinary style; a forced state (gallery) wins.
        assert_eq!(
            looks.inherited_style(false, false, false, None, &t),
            looks.style(false, false, None)
        );
        let forced = looks.inherited_style(true, false, false, Some(ControlState::Hover), &t);
        assert!(!forced.dashed && forced.state == ControlState::Hover);
    }

    #[test]
    fn an_editable_inherited_control_looks_inherited_and_stays_live() {
        let t = Tokens::fallback();
        let looks = looks();
        let style = looks.inheriting_style(true, true, false, false, None, &t);
        // The same muted value and dashed border as the locked one...
        assert_eq!(style.base.text, t.colors.text_muted);
        assert_eq!(style.base.opacity, 1.);
        assert!(style.dashed);
        // ...but the control is in its normal state, with its hover and focus.
        assert_eq!(style.state, ControlState::Normal);
        assert!(style.hover.is_some() && style.focus.is_some());
        // Not editable: exactly the locked style. Not inherited: the ordinary one.
        assert_eq!(
            looks.inheriting_style(true, false, false, false, None, &t),
            looks.inherited_style(true, false, false, None, &t)
        );
        assert_eq!(
            looks.inheriting_style(false, true, false, false, None, &t),
            looks.style(false, false, None)
        );
        // A document that is locked keeps the disabled look; a forced state wins.
        let locked = looks.inheriting_style(true, true, true, false, None, &t);
        assert_eq!(locked.state, ControlState::Disabled);
        assert!(!locked.dashed);
        let forced =
            looks.inheriting_style(true, true, false, false, Some(ControlState::Focus), &t);
        assert!(!forced.dashed && forced.state == ControlState::Focus);
    }

    #[test]
    fn an_own_value_is_strong_a_hidden_one_muted_and_a_locked_one_keeps_its_look() {
        let t = Tokens::fallback();
        let base = t.colors.text;
        assert_eq!(
            ValueTone::Strong.resolve(base, false, &t),
            (t.colors.text_strong, FontWeight::SEMIBOLD)
        );
        assert_eq!(
            ValueTone::Muted.resolve(base, false, &t),
            (t.colors.text_muted, FontWeight::NORMAL)
        );
        assert_eq!(
            ValueTone::Normal.resolve(base, false, &t),
            (base, FontWeight::NORMAL)
        );
        // An inherited value stays muted and light whatever the tone asked for.
        assert_eq!(
            ValueTone::Strong.resolve(t.colors.text_muted, true, &t),
            (t.colors.text_muted, FontWeight::NORMAL)
        );
    }

    #[test]
    fn effective_state_precedence() {
        use ControlState::*;
        assert_eq!(Looks::effective(false, false, None), Normal);
        assert_eq!(Looks::effective(true, true, None), Disabled);
        assert_eq!(Looks::effective(false, true, None), Error);
        assert_eq!(Looks::effective(true, true, Some(Hover)), Hover);
    }

    #[test]
    fn live_controls_get_hover_and_focus_refinements() {
        let looks = looks();
        let live = looks.style(false, false, None);
        assert!(live.hover.is_some() && live.focus.is_some());
        let disabled = looks.style(true, false, None);
        assert!(disabled.hover.is_none() && disabled.focus.is_none());
        assert_eq!(disabled.base.opacity, 0.4);
        let error = looks.style(false, true, None);
        assert!(error.hover.is_none());
        assert_eq!(
            error.focus.as_ref(),
            Some(&looks.error),
            "an error's focus stays red"
        );
        let forced = looks.style(false, false, Some(ControlState::Hover));
        assert!(forced.hover.is_none() && forced.focus.is_none());
        assert_eq!(forced.state, ControlState::Hover);
    }
}
