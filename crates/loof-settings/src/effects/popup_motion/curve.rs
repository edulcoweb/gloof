//! A curve edited by its handles: the cubic Bézier curve of a component's tempo, or of the
//! sides of the funnel, drawn from (0, 0) to (1, 1) with its two handles, which the pointer drags.
//! There are no sliders for its four numbers: the handles are them.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, ElementId, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    PathBuilder, Pixels, RenderOnce, Window, canvas, div, point, prelude::*, px,
};
use loof_gpui_kit::tokens::{alpha_hsla, tokens};

/// What a change of the curve gives the page: its four numbers.
type OnChange = Rc<dyn Fn([f32; 4], &mut Window, &mut App)>;

/// The room around the plot for a handle at its edge, px.
const MARGIN: f32 = 10.;
const HANDLE: f32 = 12.;
const SAMPLES: usize = 48;

/// The point `s` of the way along the curve of handles `(x1, y1)` and `(x2, y2)`.
fn bezier([x1, y1, x2, y2]: [f32; 4], s: f32) -> (f32, f32) {
    let u = 1. - s;
    let (a, b, c) = (3. * u * u * s, 3. * u * s * s, s * s * s);
    (a * x1 + b * x2 + c, a * y1 + b * y2 + c)
}

/// The lowest and highest value the view shows: `least` at least, and the curve and its handles.
pub fn view(curve: [f32; 4], least: (f32, f32)) -> (f32, f32) {
    let (mut low, mut high) = least;
    low = low.min(curve[1]).min(curve[3]);
    high = high.max(curve[1]).max(curve[3]);
    for step in 0..=SAMPLES {
        let (_, y) = bezier(curve, step as f32 / SAMPLES as f32);
        low = low.min(y);
        high = high.max(y);
    }
    (low, high)
}

/// A curve and its two handles.
#[derive(IntoElement)]
pub struct CurveEditor {
    id: ElementId,
    curve: [f32; 4],
    /// The values a handle may take, and the least the view shows.
    bounds: (f32, f32),
    least: (f32, f32),
    size: (f32, f32),
    on_change: Option<OnChange>,
}

impl CurveEditor {
    pub fn new(id: impl Into<ElementId>, curve: [f32; 4]) -> Self {
        Self {
            id: id.into(),
            curve,
            bounds: (-1., 2.),
            least: (-0.25, 1.25),
            size: (200., 120.),
            on_change: None,
        }
    }

    /// The values the handles may take, and the least the view shows.
    pub fn range(mut self, bounds: (f32, f32), least: (f32, f32)) -> Self {
        self.bounds = bounds;
        self.least = least;
        self
    }

    /// The size of the plot, px (the handles have their room around it).
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = (width, height);
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn([f32; 4], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

/// The handle being dragged (0 or 1), between two frames.
#[derive(Default)]
struct Grab {
    handle: Rc<Cell<Option<usize>>>,
    /// The width the element was last laid out at: the plot fills it.
    width: Rc<Cell<f32>>,
}

impl RenderOnce for CurveEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let c = t.colors;
        let (grab, measured) = {
            let state = window
                .use_keyed_state((self.id.clone(), "grab"), cx, |_, _| Grab::default())
                .read(cx);
            (state.handle.clone(), state.width.clone())
        };
        // The plot fills the width it is given (`size` until it is laid out once).
        let (width, height) = match measured.get() {
            laid if laid > 2. * MARGIN + 40. => (laid - 2. * MARGIN, self.size.1),
            _ => self.size,
        };
        let (low, high) = view(self.curve, self.least);
        let span = (high - low).max(1e-3);
        // The time `u` and the value `v` as a point of the element, from its top left corner.
        let at = move |u: f32, v: f32| {
            (
                MARGIN + width * u,
                MARGIN + height * (1. - (v - low) / span),
            )
        };
        let curve = self.curve;
        let accent = c.primary_300;
        let axis = alpha_hsla(c.text_muted, 0.35);
        let arm = alpha_hsla(c.text_muted, 0.6);
        let plot = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let place =
                    |(x, y): (f32, f32)| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                // The values 0 and 1.
                for level in [0., 1.] {
                    let mut line = PathBuilder::stroke(px(1.));
                    line.move_to(place(at(0., level)));
                    line.line_to(place(at(1., level)));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, axis);
                    }
                }
                // The two arms, from the ends of the curve to its handles.
                for (from, to) in [
                    ((0., 0.), (curve[0], curve[1])),
                    ((1., 1.), (curve[2], curve[3])),
                ] {
                    let mut line = PathBuilder::stroke(px(1.));
                    line.move_to(place(at(from.0, from.1)));
                    line.line_to(place(at(to.0, to.1)));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, arm);
                    }
                }
                let mut line = PathBuilder::stroke(px(2.));
                for step in 0..=SAMPLES {
                    let (u, v) = bezier(curve, step as f32 / SAMPLES as f32);
                    let to = place(at(u, v));
                    if step == 0 {
                        line.move_to(to);
                    } else {
                        line.line_to(to);
                    }
                }
                if let Ok(path) = line.build() {
                    window.paint_path(path, accent);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        // The pointer drags a handle: the move anywhere in the window, held to the plot.
        let hit = {
            let (grab, on_change, bounds_y) = (grab.clone(), self.on_change.clone(), self.bounds);
            canvas(
                |_, _, _| (),
                move |area: Bounds<Pixels>, (), window, _| {
                    let Some(on_change) = on_change else {
                        return;
                    };
                    let (grab_move, grab_up) = (grab.clone(), grab.clone());
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let Some(handle) = grab_move.get() else {
                            return;
                        };
                        if event.pressed_button != Some(MouseButton::Left) {
                            grab_move.set(None);
                            return;
                        }
                        let x = f32::from(event.position.x - area.origin.x) - MARGIN;
                        let y = f32::from(event.position.y - area.origin.y) - MARGIN;
                        let u = (x / width).clamp(0., 1.);
                        let v = (low + (1. - y / height) * span).clamp(bounds_y.0, bounds_y.1);
                        let mut next = curve;
                        next[handle * 2] = (u * 100.).round() / 100.;
                        next[handle * 2 + 1] = (v * 100.).round() / 100.;
                        if next != curve {
                            on_change(next, window, cx);
                        }
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| {
                        grab_up.set(None);
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        let handle = |index: usize| {
            let (x, y) = at(curve[index * 2], curve[index * 2 + 1]);
            let grab = grab.clone();
            div()
                .id((self.id.clone(), if index == 0 { "first" } else { "second" }))
                .absolute()
                .left(px(x - HANDLE / 2.))
                .top(px(y - HANDLE / 2.))
                .size(px(HANDLE))
                .rounded_full()
                .border_2()
                .border_color(accent)
                .bg(c.surface)
                .cursor_grab()
                .hover(|style| style.bg(c.primary_400))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    grab.set(Some(index));
                    window.refresh();
                    cx.stop_propagation();
                })
        };
        div()
            .id(self.id.clone())
            .relative()
            .w_full()
            .min_w(px(self.size.0 + 2. * MARGIN))
            .h(px(height + 2. * MARGIN))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let laid = f32::from(bounds.size.width);
                        if (laid - measured.get()).abs() > 0.5 {
                            measured.set(laid);
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(plot)
            .child(hit)
            .child(handle(0))
            .child(handle(1))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_holds_the_curve_and_its_handles() {
        assert_eq!(view([0.2, 0.8, 0.2, 1.], (0., 1.)), (0., 1.));
        let (low, high) = view([0.3, -0.6, 0.7, 1.6], (0., 1.));
        assert!(low <= -0.6 && high >= 1.6);
        // The ends of the curve are its own.
        assert_eq!(bezier([0.4, 0.1, 0.6, 0.9], 0.), (0., 0.));
        assert_eq!(bezier([0.4, 0.1, 0.6, 0.9], 1.), (1., 1.));
    }
}
