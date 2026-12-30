//! Vertical scrolling area with a thin scrollbar, in the kit's look: scrolling with the
//! wheel and the touchpad (GPUI), thumb dragging, keyboard when the area has focus
//! (arrows, Page, Home, End).
//!
//! A **trailing space** ([`END_SPACE`] px, adjustable through [`ScrollArea::end_space`]) follows
//! the content: at the end of the page one sees one is at the end (the last element does not stick
//! to the area's edge), like the trailing space of the Theme flow list.
//!
//! The area is sized like any element (`.h(px(300.))`, `.flex_1()`, `.max_h(…)`);
//! its content is added with `.child(…)`.

use gpui::{
    AnyElement, App, ElementId, FocusHandle, IntoElement, MouseButton, ParentElement, Pixels,
    RenderOnce, ScrollHandle, StyleRefinement, Styled, Window, div, point, prelude::*, px,
};

use crate::drag::{DragArea, OnDrag};
use crate::interaction::{LINE_STEP, key, ring};
use crate::tokens::{alpha_hsla, tokens};

const TRACK_WIDTH: f32 = 10.;

/// The default trailing space under the last child, in px.
pub const END_SPACE: f32 = 24.;
const MIN_THUMB: f32 = 28.;

/// Scrollbar thumb: top position and height, in px, in the track of
/// `viewport` px high. `max_offset` is the maximum scroll distance (content minus
/// window) and `offset` the current scroll (positive downward). `None` without overflow.
pub fn thumb_metrics(viewport: f32, max_offset: f32, offset: f32) -> Option<(f32, f32)> {
    if max_offset <= 0.5 || viewport <= 0. {
        return None;
    }
    let content = viewport + max_offset;
    let height = (viewport * viewport / content).clamp(MIN_THUMB.min(viewport), viewport);
    let travel = viewport - height;
    let top = (offset / max_offset).clamp(0., 1.) * travel;
    Some((top, height))
}

/// Scroll corresponding to a pointer position (0–1 along the track): the thumb
/// centers under the pointer.
pub fn offset_for_pointer(viewport: f32, max_offset: f32, fraction: f32) -> f32 {
    match thumb_metrics(viewport, max_offset, 0.) {
        None => 0.,
        Some((_, thumb)) => {
            let travel = (viewport - thumb).max(1.);
            let top = (fraction * viewport - thumb / 2.).clamp(0., travel);
            top / travel * max_offset
        }
    }
}

/// Scroll after a key (`offset` positive downward), clamped to `0..=max_offset`.
pub fn offset_after_key(pressed: &str, offset: f32, max_offset: f32, viewport: f32) -> Option<f32> {
    let line = f32::from(LINE_STEP);
    let page = (viewport - line).max(line);
    let next = match pressed {
        key::DOWN => offset + line,
        key::UP => offset - line,
        key::PAGE_DOWN | key::SPACE => offset + page,
        key::PAGE_UP => offset - page,
        key::HOME => 0.,
        key::END => max_offset,
        _ => return None,
    }
    .clamp(0., max_offset.max(0.));
    ((next - offset).abs() > 0.01).then_some(next)
}

#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    style: StyleRefinement,
    children: Vec<AnyElement>,
    handle: Option<ScrollHandle>,
    end_space: f32,
    focusable: bool,
    column: bool,
}

impl ScrollArea {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            children: Vec::new(),
            handle: None,
            end_space: END_SPACE,
            focusable: true,
            column: false,
        }
    }

    /// The area is not a Tab stop and does not take the focus on click: its children are
    /// controls that have their own (a popup's list). It scrolls with the wheel and the bar; the
    /// scroll keys that its children do not take keep scrolling it.
    pub fn unfocusable(mut self) -> Self {
        self.focusable = false;
        self
    }

    /// The children are laid out as a flex column, so that one of them can grow (`flex_grow`) to the
    /// height of the area where the content is shorter: a minimum height in percent does not resolve
    /// there.
    pub fn column(mut self) -> Self {
        self.column = true;
        self
    }

    /// The free space under the last child, in px (0: the content goes up to the edge).
    pub fn end_space(mut self, space: f32) -> Self {
        self.end_space = space.max(0.);
        self
    }

    /// Drives the scrolling from outside: a rail that brings a section to the top
    /// (`ScrollHandle::scroll_to_top_of_item`, the index is that of the direct child). Without a
    /// handle supplied, the area keeps its own.
    pub fn handle(mut self, handle: ScrollHandle) -> Self {
        self.handle = Some(handle);
        self
    }

    /// Tracks the scrolling with the caller's handle instead of its own: the caller reads the
    /// position (visible section of an index rail) and scrolls to a direct child
    /// (`ScrollHandle::scroll_to_top_of_item`). The area's children are the direct children of the
    /// scrolling, in the order of `.child(…)`.
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

impl Styled for ScrollArea {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

#[derive(Clone)]
struct ScrollState {
    handle: ScrollHandle,
    thumb_drag: DragArea,
    focus: FocusHandle,
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let state_entity =
            window.use_keyed_state::<ScrollState>((self.id.clone(), "state"), cx, |_, cx| {
                ScrollState {
                    handle: ScrollHandle::new(),
                    thumb_drag: DragArea::new(),
                    focus: cx.focus_handle().tab_index(0).tab_stop(true),
                }
            });
        let state = state_entity.read(cx).clone();
        let handle = self.handle.clone().unwrap_or_else(|| state.handle.clone());
        let viewport = f32::from(handle.bounds().size.height);
        let max_offset = f32::from(handle.max_offset().height);
        let offset = -f32::from(handle.offset().y);
        let thumb = thumb_metrics(viewport, max_offset, offset);

        let mut outer = div();
        *outer.style() = self.style;
        let focused = self.focusable && state.focus.is_focused(window);
        let mut outer = outer
            .id(self.id.clone())
            .relative()
            .overflow_hidden()
            .when(focused, |o| o.shadow(vec![ring(t.colors.focus_ring)]));

        let key_handle = handle.clone();
        let focusable = self.focusable;
        let scroller = div()
            .id((self.id.clone(), "scroll"))
            .size_full()
            .overflow_y_scroll()
            .when(self.column, |scroller| scroller.flex().flex_col())
            .track_scroll(&handle)
            .when(focusable, |scroller| scroller.track_focus(&state.focus))
            // A click in the area focuses the area, unless a control inside it already took the
            // click: this listener runs after the control's own (bubbling), and taking the focus
            // back would leave every text and number field of a page unable to be typed in by
            // mouse. GPUI's own click-to-focus on the tracked handle already skips what a
            // control prevented; this one only repeats it for the area itself.
            .when(focusable, |scroller| {
                scroller.on_mouse_down(MouseButton::Left, {
                    let focus = state.focus.clone();
                    move |_, window, _| {
                        if !window.default_prevented() {
                            window.focus(&focus);
                        }
                    }
                })
            })
            .on_key_down(move |event, window, cx| {
                let stroke = &event.keystroke;
                if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
                    return;
                }
                let viewport = f32::from(key_handle.bounds().size.height);
                let max = f32::from(key_handle.max_offset().height);
                let current = -f32::from(key_handle.offset().y);
                if let Some(next) = offset_after_key(&stroke.key, current, max, viewport) {
                    key_handle.set_offset(point(key_handle.offset().x, px(-next)));
                    window.refresh();
                    cx.stop_propagation();
                }
            })
            .children(self.children)
            .when(self.end_space > 0., |scroller| {
                scroller.child(div().flex_none().h(px(self.end_space)))
            });
        outer = outer.child(scroller);

        if let Some((top, height)) = thumb {
            let drag_handle = handle.clone();
            let on_drag: OnDrag = std::rc::Rc::new(move |_x, y, window, _cx| {
                let viewport = f32::from(drag_handle.bounds().size.height);
                let max = f32::from(drag_handle.max_offset().height);
                let next = offset_for_pointer(viewport, max, y);
                drag_handle.set_offset(point(drag_handle.offset().x, px(-next)));
                window.refresh();
            });
            let press = on_drag.clone();
            let area = state.thumb_drag.clone();
            let press_area = area.clone();
            let active = area.is_dragging();
            outer = outer.child(
                div()
                    .id((self.id.clone(), "bar"))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(TRACK_WIDTH))
                    .child(area.tracker(on_drag))
                    .child(
                        div()
                            .absolute()
                            .top(px(top))
                            .right(px(2.))
                            .w(px(6.))
                            .h(Pixels::from(height))
                            .rounded_full()
                            .bg(if active {
                                t.colors.primary_400
                            } else {
                                alpha_hsla(t.colors.text_muted, 0.45)
                            })
                            .hover(|s| s.bg(alpha_hsla(t.colors.text_muted, 0.75))),
                    )
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        press_area.press(event.position, &press, window, cx);
                    }),
            );
        }
        outer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_thumb_without_overflow() {
        assert_eq!(thumb_metrics(300., 0., 0.), None);
        assert_eq!(thumb_metrics(0., 100., 0.), None);
    }

    #[test]
    fn thumb_size_follows_the_visible_share() {
        // Content = 2 × window: thumb of half.
        let (top, height) = thumb_metrics(300., 300., 0.).unwrap();
        assert_eq!((top, height), (0., 150.));
        let (top, _) = thumb_metrics(300., 300., 300.).unwrap();
        assert_eq!(
            top, 150.,
            "at the bottom, the thumb touches the bottom of the track"
        );
        let (top, _) = thumb_metrics(300., 300., 150.).unwrap();
        assert_eq!(top, 75.);
    }

    #[test]
    fn thumb_never_shrinks_below_the_minimum() {
        let (_, height) = thumb_metrics(300., 100_000., 0.).unwrap();
        assert_eq!(height, MIN_THUMB);
    }

    #[test]
    fn pointer_offset_is_the_inverse_of_thumb_position() {
        let (viewport, max) = (300., 300.);
        assert_eq!(offset_for_pointer(viewport, max, 0.), 0.);
        assert_eq!(offset_for_pointer(viewport, max, 1.), max);
        assert!((offset_for_pointer(viewport, max, 0.5) - 150.).abs() < 1e-3);
        let offset = offset_for_pointer(viewport, max, 0.5);
        let (top, height) = thumb_metrics(viewport, max, offset).unwrap();
        assert!(
            (top + height / 2. - 150.).abs() < 1e-3,
            "thumb centred under the pointer"
        );
    }

    #[test]
    fn keys_scroll_by_line_page_and_ends_within_bounds() {
        assert_eq!(offset_after_key("down", 0., 500., 300.), Some(40.));
        assert_eq!(offset_after_key("up", 10., 500., 300.), Some(0.));
        assert_eq!(offset_after_key("up", 0., 500., 300.), None);
        assert_eq!(offset_after_key("pagedown", 0., 500., 300.), Some(260.));
        assert_eq!(offset_after_key("pagedown", 400., 500., 300.), Some(500.));
        assert_eq!(offset_after_key("end", 0., 500., 300.), Some(500.));
        assert_eq!(offset_after_key("end", 500., 500., 300.), None);
        assert_eq!(offset_after_key("home", 120., 500., 300.), Some(0.));
        assert_eq!(offset_after_key("x", 0., 500., 300.), None);
        assert_eq!(
            offset_after_key("down", 0., 0., 300.),
            None,
            "nothing to scroll"
        );
    }
}
