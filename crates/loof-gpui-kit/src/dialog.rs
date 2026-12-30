//! Modal dialog: veil over the whole window, centered card, focus trapped inside
//! (Tab and Shift+Tab loop over the dialog's controls, through the [`crate::focus`] actions),
//! Escape closes it.
//!
//! To be placed as the **last child** of a container the size of the window:
//!
//! ```text
//! root.child(Dialog::new("confirm-close")
//!     .title("Discard changes?")
//!     .description("Unsaved changes will be lost.")
//!     .action(Button::new("keep", "Keep editing"))
//!     .action(Button::new("discard", "Discard").danger())
//!     .on_dismiss(|window, cx| { /* close, then give the focus back */ }))
//! ```
//!
//! The focus enters the dialog on its first display. Giving it back to the element that had it is
//! up to the application (GPUI does not keep it): remember `window.focused(cx)` before
//! opening.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ElementId, FocusHandle, FontWeight, IntoElement, MouseButton,
    ParentElement, Pixels, RenderOnce, SharedString, Window, canvas, deferred, div, prelude::*, px,
};

use crate::button::Handler;
use crate::focus::{FocusNext, FocusPrev};
use crate::icons::{Icon, icon};
use crate::interaction::{is_key, key};
use crate::tokens::{Tokens, tokens};

/// Kind of a dialog: the icon and the title's tint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DialogKind {
    #[default]
    Plain,
    /// Confirmation of a destructive action.
    Danger,
    Info,
}

/// The card of a dialog, without veil or focus trap: used as is by the gallery.
#[derive(IntoElement)]
pub struct DialogPanel {
    kind: DialogKind,
    title: SharedString,
    description: Option<SharedString>,
    width: f32,
    body: Vec<AnyElement>,
    actions: Vec<AnyElement>,
}

impl DialogPanel {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            kind: DialogKind::Plain,
            title: title.into(),
            description: None,
            width: 440.,
            body: Vec::new(),
            actions: Vec::new(),
        }
    }

    pub fn kind(mut self, kind: DialogKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Footer button, from left to right; the main action last.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl ParentElement for DialogPanel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.body.extend(elements);
    }
}

/// The padding of the card, around its title, its body and its actions.
const CARD_PADDING: f32 = 20.;

/// The width the body of a dialog asked `width` wide gets in a window `viewport` wide: the card
/// never stands past the window less the margin of the veil, and its padding and its border come
/// off. A body that puts two things side by side decides with it whether both fit.
pub fn body_width(width: f32, viewport: f32, t: &Tokens) -> f32 {
    (width.min(viewport - 2. * t.spacing.xl) - 2. * (CARD_PADDING + 1.)).max(0.)
}

fn kind_icon(kind: DialogKind, t: &Tokens) -> Option<(Icon, gpui::Hsla)> {
    match kind {
        DialogKind::Plain => None,
        DialogKind::Danger => Some((Icon::Warning, t.colors.danger)),
        DialogKind::Info => Some((Icon::Info, t.colors.info)),
    }
}

impl RenderOnce for DialogPanel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let accent = kind_icon(self.kind, &t);
        div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.xl))
            .w(px(self.width))
            .max_w_full()
            // `--sp-5` (20 px): the Spacing tokens have no step between `xl` (16) and `xxl` (24).
            .p(px(CARD_PADDING))
            .border_1()
            .border_color(t.colors.border)
            // 12 px, on the 4 px grid: the validated look of the card is kept (only off-grid values
            // are rounded).
            .rounded(px(t.radii.md + 4.))
            .bg(t.colors.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(t.spacing.lg))
                    .when_some(accent, |row, (which, tint)| {
                        row.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(px(28.))
                                .rounded(px(t.radii.md))
                                .bg(crate::tokens::alpha_hsla(tint, 0.14))
                                .child(icon(which, px(16.)).text_color(tint)),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(t.spacing.xs))
                            .child(
                                div()
                                    .text_size(px(t.typography.base))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.colors.text_strong)
                                    .child(self.title),
                            )
                            .when_some(self.description, |col, text| {
                                col.child(
                                    div()
                                        .text_size(px(t.typography.body))
                                        .line_height(px(t.typography.body * 1.5))
                                        .text_color(t.colors.text_muted)
                                        .child(text),
                                )
                            }),
                    ),
            )
            .children(self.body)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(t.spacing.md))
                    .pt(px(t.spacing.md))
                    .children(self.actions),
            )
    }
}

struct DialogFocus {
    /// Handle of the card: focus entry point, before the first control.
    start: FocusHandle,
    /// Handle after the last control: used to turn back on Shift+Tab.
    end: FocusHandle,
    entered: Rc<Cell<bool>>,
}

/// Complete modal dialog: veil, card, trapped focus.
#[derive(IntoElement)]
pub struct Dialog {
    id: ElementId,
    panel: DialogPanel,
    dismiss_on_scrim: bool,
    on_dismiss: Option<Handler>,
    /// Painted in its place among its siblings rather than deferred.
    in_flow: bool,
    /// Where the card was last laid out, when someone asks.
    measured: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
}

impl Dialog {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            panel: DialogPanel::new(""),
            dismiss_on_scrim: false,
            on_dismiss: None,
            in_flow: false,
            measured: None,
        }
    }

    /// Writes in `card` where the card is laid out, at each frame: a test reads there whether it
    /// holds in the window.
    pub fn measured(mut self, card: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        self.measured = Some(card);
        self
    }

    /// The dialog is painted where it is mounted, not deferred: for a body that holds a control
    /// with a panel of its own (a color picker, a select), which GPUI cannot defer from inside a
    /// deferred element. The caller mounts it after everything it must cover.
    pub fn in_flow(mut self) -> Self {
        self.in_flow = true;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.panel.title = title.into();
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.panel.description = Some(description.into());
        self
    }

    pub fn kind(mut self, kind: DialogKind) -> Self {
        self.panel.kind = kind;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.panel.width = width;
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.panel.actions.push(action.into_any_element());
        self
    }

    /// A click on the veil also closes (no, by default: a decision is not lost through a
    /// stray click).
    pub fn dismiss_on_scrim(mut self, dismiss: bool) -> Self {
        self.dismiss_on_scrim = dismiss;
        self
    }

    /// Called on Escape (and on a click on the veil if enabled); the application removes the
    /// dialog.
    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.panel.body.extend(elements);
    }
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let state =
            window.use_keyed_state::<DialogFocus>((self.id.clone(), "focus"), cx, |_, cx| {
                DialogFocus {
                    start: cx.focus_handle().tab_index(0).tab_stop(false),
                    end: cx.focus_handle().tab_index(0).tab_stop(false),
                    entered: Rc::new(Cell::new(false)),
                }
            });
        let (start, end, entered) = {
            let s = state.read(cx);
            (s.start.clone(), s.end.clone(), s.entered.clone())
        };
        if !entered.replace(true) {
            // First display: the focus enters the card at the next frame, when its
            // tab stops exist.
            let start = start.clone();
            window.on_next_frame(move |window, _| {
                window.focus(&start);
                window.focus_next();
            });
        }
        let dismiss = self.on_dismiss.clone();
        let scrim_dismiss = self.on_dismiss.clone().filter(|_| self.dismiss_on_scrim);
        let trap_next_start = start.clone();
        let trap_prev_start = start.clone();
        let trap_end = end.clone();
        // Never wider than the window: the card keeps its width up to the window's, less a margin,
        // and its content wraps inside it rather than standing past both edges.
        let panel = div()
            .id((self.id.clone(), "panel"))
            .max_w_full()
            .min_w_0()
            .track_focus(&start)
            .occlude()
            // Escape: GPUI first tries the `Cancel` action (focus); a control of the dialog that
            // listens to it (text field) keeps it, otherwise the key reaches this listener.
            .capture_key_down(move |event, window, cx| {
                if is_key(&event.keystroke, key::ESCAPE) {
                    if let Some(handler) = &dismiss {
                        handler(window, cx);
                    }
                    cx.stop_propagation();
                }
            })
            // Tab loops within the card: leave by one end, come back in by the other. Actions
            // take precedence over key listeners, hence an action and not `on_key_down`.
            .on_action(move |_: &FocusNext, window, cx| {
                window.focus_next();
                if !trap_next_start.contains_focused(window, cx) {
                    window.focus(&trap_next_start);
                    window.focus_next();
                }
                cx.stop_propagation();
            })
            .on_action(move |_: &FocusPrev, window, cx| {
                window.focus_prev();
                if !trap_prev_start.contains_focused(window, cx) {
                    window.focus(&trap_end);
                    window.focus_prev();
                }
                cx.stop_propagation();
            })
            .relative()
            .child(self.panel)
            .children(self.measured.map(|card| {
                canvas(move |area, _, _| card.set(Some(area)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
            }))
            .child(
                div()
                    .id((self.id.clone(), "end"))
                    .track_focus(&end)
                    .size(px(0.)),
            );
        let veil = div()
            .id(self.id.clone())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(t.spacing.xl))
            .bg(t.colors.scrim)
            .occlude()
            .when_some(scrim_dismiss, |scrim, handler| {
                scrim.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    handler(window, cx);
                })
            })
            .child(panel);
        if self.in_flow {
            veil.into_any_element()
        } else {
            deferred(veil).with_priority(10).into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The body of a card is what the window leaves it, less the veil's margin, the card's padding
    /// and its border.
    #[test]
    fn the_body_is_the_card_less_its_padding_and_border() {
        let t = Tokens::fallback();
        let chrome = 2. * (CARD_PADDING + 1.);
        // A window wide enough: the width asked.
        assert_eq!(body_width(720., 1_200., &t), 720. - chrome);
        // A narrow one: the window less the veil's margin.
        assert_eq!(
            body_width(720., 486., &t),
            486. - 2. * t.spacing.xl - chrome
        );
        assert_eq!(body_width(720., 10., &t), 0.);
    }
}
