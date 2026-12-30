//! Scrollbar of a variable-row-height list (`gpui::list`).
//!
//! [`crate::scroll_area::ScrollArea`] wraps a whole content; a variable-row list only
//! builds the visible rows and measures the others as it scrolls, so it keeps its
//! state in a `ListState`. This bar reads that state (position, height measured so far) and
//! drives it on drag: same look as the scrolling area.
//!
//! The total height of a list whose distant rows are not yet measured is an
//! estimate: the thumb may resize a little as it scrolls, never jump
//! during a drag (GPUI freezes the height while dragging).
//!
//! ```text
//! div().relative().child(list(state.clone(), render_row).size_full())
//!     .child(ListScrollbar::new("flow-scrollbar", state))
//! ```

use gpui::{
    App, ElementId, IntoElement, ListState, MouseButton, Pixels, RenderOnce, Window, div, point,
    prelude::*, px,
};

use crate::drag::{DragArea, OnDrag};
use crate::scroll_area::{offset_for_pointer, thumb_metrics};
use crate::tokens::{alpha_hsla, tokens};

const TRACK_WIDTH: f32 = 10.;

#[derive(IntoElement)]
pub struct ListScrollbar {
    id: ElementId,
    state: ListState,
}

impl ListScrollbar {
    pub fn new(id: impl Into<ElementId>, state: ListState) -> Self {
        Self {
            id: id.into(),
            state,
        }
    }
}

impl RenderOnce for ListScrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let drag = window
            .use_keyed_state::<DragArea>((self.id.clone(), "drag"), cx, |_, _| DragArea::new())
            .read(cx)
            .clone();
        let state = self.state;
        let viewport = f32::from(state.viewport_bounds().size.height);
        let max_offset = f32::from(state.max_offset_for_scrollbar().height);
        let offset = -f32::from(state.scroll_px_offset_for_scrollbar().y);
        let mut track = div()
            .id((self.id.clone(), "bar"))
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(TRACK_WIDTH));
        let Some((top, height)) = thumb_metrics(viewport, max_offset, offset) else {
            return track;
        };
        let on_drag: OnDrag = {
            let state = state.clone();
            std::rc::Rc::new(move |_x, y, window, _cx| {
                let viewport = f32::from(state.viewport_bounds().size.height);
                let max = f32::from(state.max_offset_for_scrollbar().height);
                let next = offset_for_pointer(viewport, max, y);
                state.set_offset_from_scrollbar(point(Pixels::ZERO, px(-next)));
                window.refresh();
            })
        };
        let press = on_drag.clone();
        let area = drag.clone();
        let active = drag.is_dragging();
        track = track
            .child(drag.tracker(on_drag))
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
            .on_mouse_down(MouseButton::Left, {
                let state = state.clone();
                move |event, window, cx| {
                    state.scrollbar_drag_started();
                    area.press(event.position, &press, window, cx);
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, _| {
                state.scrollbar_drag_ended()
            });
        track
    }
}
