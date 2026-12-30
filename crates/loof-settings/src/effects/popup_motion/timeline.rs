//! The timeline of an act, in % of the act: one track per component switched on, its range
//! a bar dragged by its two ends (or whole, by its middle), and the two events of the funnel
//! (`Sides bent`, `Travel starts`) dragged along its bar.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, DispatchPhase, ElementId, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, RenderOnce, SharedString, Window, canvas,
    div, prelude::*, px, relative,
};
use loof_gpui_kit::tokens::{alpha_hsla, tokens};
use loof_style::popup_score::Span;

use super::Component;

/// The column of the names of the tracks, px.
const LABELS: f32 = 76.;
const ROW: f32 = 22.;
/// The line of the label of an event, px.
const LABEL: f32 = 14.;
/// Two events closer than this share of the act have their labels on two lines.
const CLOSE: f32 = 0.2;
/// The grip at each end of a bar, px.
const GRIP: f32 = 8.;

/// A track: its component and its range, shares of the act.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub component: Component,
    pub start: f32,
    pub end: f32,
}

/// An event of the funnel, on its bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The sides are fully bent (`funnel-bend-end`).
    SidesBent,
    /// The popup starts to travel into the funnel (`funnel-slide-start`).
    TravelStarts,
}

impl Event {
    pub const fn label(self) -> &'static str {
        match self {
            Self::SidesBent => "Sides bent",
            Self::TravelStarts => "Travel starts",
        }
    }
}

type OnRange = Rc<dyn Fn(Component, f32, f32, &mut Window, &mut App)>;
type OnEvent = Rc<dyn Fn(Event, f32, &mut Window, &mut App)>;
type OnSelect = Rc<dyn Fn(Component, &mut Window, &mut App)>;

/// What the pointer holds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    Start(usize),
    End(usize),
    /// The whole bar, held this far from its start.
    Bar(usize, f32),
    Event(Event),
}

#[derive(Default)]
struct Held {
    grip: Rc<Cell<Option<Grip>>>,
    /// The track area, as last laid out.
    area: Rc<Cell<Bounds<Pixels>>>,
}

/// The timeline of an act.
#[derive(IntoElement)]
pub struct Timeline {
    id: ElementId,
    tracks: Vec<Track>,
    selected: Option<Component>,
    /// The events of the funnel, where they stand in the act.
    events: Vec<(Event, f32)>,
    on_range: Option<OnRange>,
    on_event: Option<OnEvent>,
    on_select: Option<OnSelect>,
}

impl Timeline {
    pub fn new(id: impl Into<ElementId>, tracks: Vec<Track>) -> Self {
        Self {
            id: id.into(),
            tracks,
            selected: None,
            events: Vec::new(),
            on_range: None,
            on_event: None,
            on_select: None,
        }
    }

    pub fn selected(mut self, component: Component) -> Self {
        self.selected = Some(component);
        self
    }

    pub fn events(mut self, events: Vec<(Event, f32)>) -> Self {
        self.events = events;
        self
    }

    pub fn on_range(
        mut self,
        handler: impl Fn(Component, f32, f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_range = Some(Rc::new(handler));
        self
    }

    pub fn on_event(
        mut self,
        handler: impl Fn(Event, f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(handler));
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(Component, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

/// The share of the act under `x`, in the track area `area`.
fn share(area: Bounds<Pixels>, x: Pixels) -> f32 {
    let width = f32::from(area.size.width).max(1.);
    (f32::from(x - area.origin.x) / width).clamp(0., 1.)
}

/// `value` on the hundredth.
fn hundredth(value: f32) -> f32 {
    (value * 100.).round() / 100.
}

/// Where the grip `grip` takes the range of `track` with the pointer at `at`.
fn moved(track: Track, grip: Grip, at: f32) -> (f32, f32) {
    let least = Span::MIN_LENGTH;
    match grip {
        Grip::Start(_) => (hundredth(at.clamp(0., track.end - least)), track.end),
        Grip::End(_) => (track.start, hundredth(at.clamp(track.start + least, 1.))),
        Grip::Bar(_, from) => {
            let length = track.end - track.start;
            let start = hundredth((at - from).clamp(0., 1. - length));
            (start, hundredth(start + length))
        }
        Grip::Event(_) => (track.start, track.end),
    }
}

impl RenderOnce for Timeline {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let c = t.colors;
        let held = window.use_keyed_state((self.id.clone(), "held"), cx, |_, _| Held::default());
        let (grip, area) = {
            let held = held.read(cx);
            (held.grip.clone(), held.area.clone())
        };
        let tracks = Rc::new(self.tracks.clone());
        // The ruler: 0 to 100 %, every quarter.
        let ruler = div()
            .relative()
            .h(px(16.))
            .flex_1()
            .children([0., 0.25, 0.5, 0.75, 1.].map(|at: f32| {
                let label = SharedString::from(format!("{} %", (at * 100.).round()));
                div()
                    .absolute()
                    .top_0()
                    .left(relative(at))
                    .when(at >= 1., |tick| tick.ml(px(-28.)))
                    .when(at > 0. && at < 1., |tick| tick.ml(px(-12.)))
                    .text_size(px(t.typography.caption))
                    .text_color(c.text_muted)
                    .child(label)
            }))
            // The track area, measured where every track has it.
            .child({
                let area = area.clone();
                canvas(move |bounds, _, _| area.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
            });
        // The pointer moves what it holds, anywhere in the window.
        let listen = {
            let (grip, area, tracks) = (grip.clone(), area.clone(), tracks.clone());
            let (on_range, on_event) = (self.on_range.clone(), self.on_event.clone());
            canvas(
                |_, _, _| (),
                move |_, (), window, _| {
                    let (grip_move, grip_up) = (grip.clone(), grip.clone());
                    let (on_range, on_event, tracks) =
                        (on_range.clone(), on_event.clone(), tracks.clone());
                    let area = area.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let Some(held) = grip_move.get() else {
                            return;
                        };
                        if event.pressed_button != Some(MouseButton::Left) {
                            grip_move.set(None);
                            return;
                        }
                        let at = share(area.get(), event.position.x);
                        match held {
                            Grip::Event(event) => {
                                if let Some(on_event) = &on_event {
                                    on_event(event, hundredth(at), window, cx);
                                }
                            }
                            Grip::Start(index) | Grip::End(index) | Grip::Bar(index, _) => {
                                let Some(track) = tracks.get(index).copied() else {
                                    return;
                                };
                                let (start, end) = moved(track, held, at);
                                if (start, end) != (track.start, track.end)
                                    && let Some(on_range) = &on_range
                                {
                                    on_range(track.component, start, end, window, cx);
                                }
                            }
                        }
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| {
                        grip_up.set(None);
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        let accent = c.primary_400;
        let rows = self.tracks.iter().enumerate().map(|(index, track)| {
            let selected = self.selected == Some(track.component);
            let funnel = track.component == Component::Funnel;
            let grab = |which: Grip| {
                let grip = grip.clone();
                move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                    grip.set(Some(which));
                    window.refresh();
                    cx.stop_propagation();
                }
            };
            let bar_grab = {
                let (grip, area, start) = (grip.clone(), area.clone(), track.start);
                move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                    let at = share(area.get(), event.position.x);
                    grip.set(Some(Grip::Bar(index, at - start)));
                    window.refresh();
                    cx.stop_propagation();
                }
            };
            let end_grip = |which: Grip, left: bool| {
                div()
                    .id(SharedString::from(format!(
                        "{}-{}",
                        track.component.word(),
                        if left { "start" } else { "end" }
                    )))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(GRIP))
                    .when(left, |grip| grip.left_0())
                    .when(!left, |grip| grip.right_0())
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_ew_resize()
                    .on_mouse_down(MouseButton::Left, grab(which))
                    .child(div().w(px(2.)).h(px(10.)).rounded(px(1.)).bg(c.text_strong))
            };
            let bar = div()
                .id(SharedString::from(format!(
                    "{}-bar",
                    track.component.word()
                )))
                .absolute()
                .top(px(3.))
                .h(px(ROW - 6.))
                .left(relative(track.start))
                .w(relative((track.end - track.start).max(0.)))
                .rounded(px(t.radii.sm))
                .border_1()
                .border_color(if selected {
                    accent
                } else {
                    alpha_hsla(accent, 0.6)
                })
                .bg(alpha_hsla(accent, if selected { 0.4 } else { 0.22 }))
                .cursor_grab()
                .on_mouse_down(MouseButton::Left, bar_grab)
                .child(end_grip(Grip::Start(index), true))
                .child(end_grip(Grip::End(index), false));
            let events = if funnel {
                self.events.clone()
            } else {
                Vec::new()
            };
            // The label of the later event reads to the right of its line, the other's to the
            // left: two events at the same instant stay legible.
            let positions: Vec<f32> = events.iter().map(|(_, at)| *at).collect();
            let close = positions
                .windows(2)
                .any(|pair| (pair[0] - pair[1]).abs() < CLOSE);
            let marks = events.into_iter().enumerate().map(|(index, (event, at))| {
                let grip = grip.clone();
                let others = positions
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != index)
                    .map(|(_, at)| *at);
                let rightwards = others
                    .clone()
                    .all(|other| at > other || (at == other && index > 0));
                // Two events close together: the second label goes one line lower.
                let lower = index > 0 && close;
                let label = div()
                    .absolute()
                    .top(px(if lower { ROW + LABEL } else { ROW }))
                    .whitespace_nowrap()
                    .text_size(px(t.typography.caption))
                    .text_color(c.text_muted)
                    .when(rightwards, |label| label.left(px(9.)))
                    .when(!rightwards, |label| label.right(px(9.)))
                    .child(SharedString::from(event.label()));
                div()
                    .id(SharedString::from(format!("funnel-{}", event.label())))
                    .absolute()
                    .top(px(0.))
                    .left(relative(at.clamp(0., 1.)))
                    .ml(px(-5.))
                    .w(px(10.))
                    .h(px(ROW + 2. * LABEL))
                    .cursor_ew_resize()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        grip.set(Some(Grip::Event(event)));
                        window.refresh();
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .absolute()
                            .left(px(4.))
                            .top_0()
                            .w(px(2.))
                            .h(px(ROW))
                            .bg(c.secondary_500),
                    )
                    .child(label)
            });
            let component = track.component;
            let on_select = self.on_select.clone();
            div()
                .id(SharedString::from(format!(
                    "track-{}",
                    track.component.word()
                )))
                .flex()
                .items_start()
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "name-{}",
                            track.component.word()
                        )))
                        .flex_none()
                        .w(px(LABELS))
                        .h(px(ROW))
                        .flex()
                        .items_center()
                        .text_size(px(t.typography.small))
                        .when(selected, |name| name.font_weight(FontWeight::SEMIBOLD))
                        .text_color(if selected {
                            c.text_strong
                        } else {
                            c.text_muted
                        })
                        .when_some(on_select, |name, on_select| {
                            name.cursor_pointer()
                                .on_click(move |_, window, cx| on_select(component, window, cx))
                        })
                        .child(SharedString::from(track.component.label())),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .h(px(match (funnel && !self.events.is_empty(), close) {
                            (false, _) => ROW,
                            (true, false) => ROW + LABEL,
                            (true, true) => ROW + 2. * LABEL,
                        }))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(ROW / 2.))
                                .h(px(1.))
                                .bg(c.border_subtle),
                        )
                        .child(bar)
                        .children(marks),
                )
        });
        let rows: Vec<AnyElement> = rows.map(IntoElement::into_any_element).collect();
        let empty = rows.is_empty();
        div()
            .id(self.id.clone())
            .relative()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .child(div().flex_none().w(px(LABELS)))
                    .child(ruler),
            )
            .children(rows)
            .when(empty, |timeline| {
                timeline.child(
                    div()
                        .pl(px(LABELS))
                        .text_size(px(t.typography.small))
                        .text_color(c.text_muted)
                        .child("No component is on."),
                )
            })
            .child(listen)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_dragged_by_its_ends_or_whole_and_keeps_its_least_length() {
        let track = Track {
            component: Component::Zoom,
            start: 0.2,
            end: 0.6,
        };
        assert_eq!(moved(track, Grip::Start(0), 0.1), (0.1, 0.6));
        assert_eq!(moved(track, Grip::Start(0), 0.9), (0.55, 0.6));
        assert_eq!(moved(track, Grip::End(0), 0.1), (0.2, 0.25));
        assert_eq!(moved(track, Grip::End(0), 0.8), (0.2, 0.8));
        // Whole, held 0.1 from its start: the bar keeps its length and stays in the act.
        assert_eq!(moved(track, Grip::Bar(0, 0.1), 0.5), (0.4, 0.8));
        assert_eq!(moved(track, Grip::Bar(0, 0.1), 0.95), (0.6, 1.));
        assert_eq!(moved(track, Grip::Bar(0, 0.1), 0.), (0., 0.4));
    }
}
