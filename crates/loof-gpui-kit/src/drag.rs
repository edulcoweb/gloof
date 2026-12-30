//! Drag area: measures its own box at each frame and follows the pointer (even outside the
//! area) as long as the left button stays down. Used by the square and the hue strip of the
//! color picker.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Canvas, DispatchPhase, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Styled, Window, canvas,
};

/// Position callback: receives the pointer position relative to the area, from 0 to 1 on each
/// axis (clamped).
pub type OnDrag = Rc<dyn Fn(f32, f32, &mut Window, &mut App)>;

#[derive(Clone, Default)]
pub struct DragArea {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: Rc<Cell<bool>>,
}

/// Pointer position in a box, from 0 to 1 (clamped). Empty box: (0, 0).
pub fn fraction_in(bounds: Bounds<Pixels>, position: Point<Pixels>) -> (f32, f32) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let axis = |offset: f32, extent: f32| {
        if extent <= 0. {
            0.
        } else {
            (offset / extent).clamp(0., 1.)
        }
    };
    (
        axis(f32::from(position.x) - f32::from(bounds.origin.x), width),
        axis(f32::from(position.y) - f32::from(bounds.origin.y), height),
    )
}

impl DragArea {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.get()
    }

    /// Drag start at `position` (called from the area's `on_mouse_down`): sends the
    /// first position.
    pub fn press(
        &self,
        position: Point<Pixels>,
        on_drag: &OnDrag,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.dragging.set(true);
        let (x, y) = fraction_in(self.bounds.get(), position);
        on_drag(x, y, window, cx);
    }

    /// Invisible element that covers the area (`absolute`, full size): measures the box and follows
    /// the drag. To be placed as a child of the area, which must be positioned (`relative`).
    pub fn tracker(&self, on_drag: OnDrag) -> Canvas<()> {
        let bounds = self.bounds.clone();
        let dragging = self.dragging.clone();
        canvas(
            {
                let bounds = bounds.clone();
                move |area, _, _| bounds.set(area)
            },
            move |_, _, window, _| {
                let move_dragging = dragging.clone();
                let move_bounds = bounds.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !move_dragging.get() {
                        return;
                    }
                    if event.pressed_button != Some(MouseButton::Left) {
                        move_dragging.set(false);
                        return;
                    }
                    let (x, y) = fraction_in(move_bounds.get(), event.position);
                    on_drag(x, y, window, cx);
                });
                let up_dragging = dragging.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| up_dragging.set(false));
            },
        )
        .absolute()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn area() -> Bounds<Pixels> {
        Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(200.), px(100.)),
        }
    }

    #[test]
    fn position_is_relative_and_clamped() {
        assert_eq!(fraction_in(area(), point(px(110.), px(70.))), (0.5, 0.5));
        assert_eq!(fraction_in(area(), point(px(-50.), px(500.))), (0., 1.));
        assert_eq!(fraction_in(area(), point(px(210.), px(20.))), (1., 0.));
    }

    #[test]
    fn empty_area_gives_zero() {
        assert_eq!(
            fraction_in(Bounds::default(), point(px(5.), px(5.))),
            (0., 0.)
        );
    }
}
