//! Tooltip: a single one for the whole application (`.ds-tooltip` of the current CSS: `overlay`
//! surface, `control-border-selected` border, `sm` radius, 11 px). GPUI handles the delay, the
//! position and the disappearance; this module only provides the look.
//!
//! The bubble is at most [`MAX_WIDTH`] px and its text wraps: a flex element does not shrink below
//! the width of its content (the text stays on one line unless allowed otherwise), so
//! without `min_w_0` on the text the box capped at the maximum width would let the text
//! overflow it (Scratchpad tooltip cut off at the window edge).
//!
//! ```text
//! div().id("help").tooltip(tooltip_text("Explains the setting"))
//! ```

use std::rc::Rc;

use gpui::{
    AnyView, App, Context, ElementId, InteractiveElement, IntoElement, Render, RenderOnce,
    SharedString, StatefulInteractiveElement, Window, div, prelude::*, px,
};

use crate::tokens::tokens;

/// The callback of a bubble's link.
type LinkClick = Rc<dyn Fn(&mut Window, &mut App)>;

/// Maximum width of the bubble, in px (borders and margins included).
pub const MAX_WIDTH: f32 = 360.;

/// Tooltip bubble: text, and optional shortcut displayed in the footer.
#[derive(IntoElement, Clone)]
pub struct Tooltip {
    text: SharedString,
    shortcut: Option<SharedString>,
    link: Option<(SharedString, LinkClick)>,
}

impl Tooltip {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            shortcut: None,
            link: None,
        }
    }

    /// A clickable link in the footer ("Go to source ↗"): the bubble must then stay open when the
    /// pointer enters it (`hoverable_tooltip`, see [`tooltip_with_link`]).
    pub fn link(
        mut self,
        label: impl Into<SharedString>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.link = Some((label.into(), Rc::new(on_click)));
        self
    }

    /// Keyboard shortcut displayed on the right ("Ctrl+S").
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }
}

impl RenderOnce for Tooltip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let c = &t.colors;
        div()
            .max_w(px(MAX_WIDTH))
            .px(px(t.spacing.lg))
            .py(px(t.spacing.md))
            .flex()
            .items_center()
            .gap(px(t.spacing.lg))
            .border_1()
            .border_color(c.control_border_selected)
            .rounded(px(t.radii.sm))
            .bg(c.overlay)
            .text_color(c.text)
            .text_size(px(t.typography.small))
            .line_height(px(t.typography.small * 1.4))
            .font_family(t.typography.font.clone())
            .shadow(vec![t.shadows.overlay.clone()])
            .child(div().min_w_0().child(self.text))
            .when_some(self.link, |bubble, (label, on_click)| {
                let hover = c.accent_text_strong;
                bubble.child(
                    div()
                        .id(ElementId::Name(SharedString::from("tooltip-link")))
                        .flex_none()
                        .cursor_pointer()
                        .text_color(c.accent_text)
                        .hover(move |style| style.text_color(hover))
                        .on_click(move |_, window, cx| on_click(window, cx))
                        .child(label),
                )
            })
            .when_some(self.shortcut, |bubble, shortcut| {
                bubble.child(
                    div()
                        .text_color(c.text_faint)
                        .font_family(t.typography.mono.clone())
                        .child(shortcut),
                )
            })
    }
}

/// Tooltip view, what GPUI displays on hover.
struct TooltipView(Tooltip);

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

/// Constructor to pass to `.tooltip(…)` of an element with an identifier.
pub fn tooltip_text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| TooltipView(Tooltip::new(text.clone()))).into()
}

/// Same thing with a shortcut.
pub fn tooltip_with_shortcut(
    text: impl Into<SharedString>,
    shortcut: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let (text, shortcut) = (text.into(), shortcut.into());
    move |_, cx| {
        cx.new(|_| TooltipView(Tooltip::new(text.clone()).shortcut(shortcut.clone())))
            .into()
    }
}

/// A tooltip with a clickable link ("Go to source ↗"). To be passed to `.hoverable_tooltip(…)` and
/// not to `.tooltip(…)`: GPUI then keeps the bubble open when the pointer moves from the element to
/// the bubble, and the link can be clicked.
pub fn tooltip_with_link(
    text: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let (text, label) = (text.into(), label.into());
    let on_click: LinkClick = Rc::new(on_click);
    move |_, cx| {
        let on_click = on_click.clone();
        cx.new(|_| {
            TooltipView(
                Tooltip::new(text.clone())
                    .link(label.clone(), move |window, cx| on_click(window, cx)),
            )
        })
        .into()
    }
}
