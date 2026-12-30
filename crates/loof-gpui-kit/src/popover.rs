//! Popover: a floating panel anchored in the window (header changes panel,
//! mockup 1 `.changes-panel`). No veil: a click elsewhere closes it, Escape too. The focus
//! enters it on opening and Tab loops within the panel while it is open; it is the application that
//! removes it (`on_dismiss`) and gives the focus back to its root.
//!
//! The panel is a deferred element (painted above the page) positioned by its top edge and its
//! right edge in the window: the caller computes them (under the header, to the right of the page
//! margin), because it is the one that knows where the button that opens it is.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RenderOnce, Styled, Window, deferred, div, prelude::*, px,
};

use crate::button::Handler;
use crate::focus::{FocusNext, FocusPrev};
use crate::interaction::{is_key, key};
use crate::tokens::tokens;

struct PopoverFocus {
    /// Handle of the panel: focus entry point, before the first control.
    start: FocusHandle,
    /// Handle after the last control: used to turn back on Shift+Tab.
    end: FocusHandle,
    entered: Rc<Cell<bool>>,
}

#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    top: f32,
    right: f32,
    width: f32,
    on_dismiss: Option<Handler>,
    children: Vec<AnyElement>,
}

impl Popover {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            top: 0.,
            right: 0.,
            width: 380.,
            on_dismiss: None,
            children: Vec::new(),
        }
    }

    /// Distance from the window's top edge and right edge, in px.
    pub fn position(mut self, top: f32, right: f32) -> Self {
        self.top = top;
        self.right = right;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Called on Escape and on a click outside the panel; the application removes the popover.
    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let state =
            window.use_keyed_state::<PopoverFocus>((self.id.clone(), "focus"), cx, |_, cx| {
                PopoverFocus {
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
            // First display: the focus enters the panel at the next frame, when its
            // tab stops exist.
            let start = start.clone();
            window.on_next_frame(move |window, _| {
                window.focus(&start);
                window.focus_next();
            });
        }
        let dismiss = self.on_dismiss.clone();
        let outside = self.on_dismiss.clone();
        let trap_next_start = start.clone();
        let trap_prev_start = start.clone();
        let trap_end = end.clone();
        let panel = div()
            .id((self.id.clone(), "panel"))
            .track_focus(&start)
            .occlude()
            .absolute()
            .top(px(self.top))
            .right(px(self.right))
            .w(px(self.width))
            .flex()
            .flex_col()
            .border_1()
            .border_color(t.colors.border)
            .rounded(px(t.radii.md))
            .bg(t.colors.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            // Escape: a `Cancel` action of a panel control (text field) takes precedence, otherwise
            // the key arrives here.
            .capture_key_down(move |event, window, cx| {
                if is_key(&event.keystroke, key::ESCAPE) {
                    if let Some(handler) = &dismiss {
                        handler(window, cx);
                    }
                    cx.stop_propagation();
                }
            })
            // Tab loops within the panel: leave by one end, come back in by the other.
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
            .children(self.children)
            .child(
                div()
                    .id((self.id.clone(), "end"))
                    .track_focus(&end)
                    .size(px(0.)),
            );
        // A transparent area under the panel catches the click outside the panel.
        let backdrop = div()
            .id((self.id.clone(), "backdrop"))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .when_some(outside, |backdrop, handler| {
                backdrop.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    handler(window, cx);
                })
            });
        deferred(
            div()
                .id(self.id.clone())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(backdrop)
                .child(panel),
        )
        .with_priority(5)
    }
}
