//! Collapsed hint of an auto-hidden Dock: the handle left at the screen edge once the Dock
//! has fully slid out, so that something says it exists and where it comes back.
//!
//! Everything here is pure geometry and colour; `dock.rs` feeds it and paints the result.
//!
//! - The handle is a thin capsule flush with the screen edge, 3 px thick (never thicker than the
//!   wake zone), with round ends. Its length is the Dock's own at rest (`dock`) or a fixed one
//!   (`fixed`, centred on the Dock).
//! - It is painted without any input area, so the window stays click-through: a click lands on the
//!   application underneath, as it does everywhere else on the hidden Dock's edge. Pointing at it
//!   wakes the Dock because it sits inside the wake zone, which covers the whole edge: the handle
//!   needs no wake rule of its own.
//! - Colours follow the Design System: the accent at rest (primary-500), a step brighter as the
//!   pointer enters the revealed zone (primary-400), the motion shade while the dwell that wakes
//!   the Dock runs (primary-300). Nothing moves on its own.
//! - It fades with the slide (opacity = how far the Dock is out of the screen). Under reduced
//!   motion it does not fade: it shows once the Dock is out and goes the moment it wakes.

use crate::args::Edge;
use crate::dock_theme::faded;
use loof_style::Rgba;

/// Thickness of the handle, in logical pixels (the mockup's 3 px capsule).
pub const THICKNESS: f32 = 3.;

/// Shortest handle, in logical pixels: below it the capsule would read as a dot.
pub const MIN_LENGTH: f32 = 12.;

/// Length of a fixed handle when the configuration does not say (`collapsed_hint_fixed_width`).
pub const FIXED_DEFAULT: u32 = 36;

/// How long the handle is along the screen edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    /// The Dock's own length at rest.
    Dock,
    /// A fixed length in logical pixels, centred on the Dock.
    Fixed(u32),
}

/// What stays at the screen edge once the Dock has fully retracted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollapsedHint {
    /// A handle, the default.
    Handle(Width),
    /// Nothing.
    None,
}

impl Default for CollapsedHint {
    fn default() -> Self {
        Self::Handle(Width::Dock)
    }
}

impl CollapsedHint {
    /// The configuration, as the core validated it (`collapsed_hint`, `collapsed_hint_width`,
    /// `collapsed_hint_fixed_width`). An unknown word reads as the default.
    pub fn parse(hint: &str, width: &str, fixed: u32) -> Self {
        match hint {
            "none" => Self::None,
            _ => Self::Handle(match width {
                "fixed" => Width::Fixed(fixed),
                _ => Width::Dock,
            }),
        }
    }
}

/// Where the pointer is, relative to a retracted Dock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Away from the revealed zone: the anchor colour.
    #[default]
    Rest,
    /// In the revealed zone: one step above rest, colour only.
    Near,
    /// On the wake band, the dwell that brings the Dock back running.
    Waking,
}

/// The state for a pointer `near` the edge (inside the revealed zone) while the wake dwell does or
/// does not run. Waking wins over near: it is the later step.
pub fn state(near: bool, waking: bool) -> State {
    if waking {
        State::Waking
    } else if near {
        State::Near
    } else {
        State::Rest
    }
}

/// The three shades of the handle: the accent at rest, hover, motion (primary-500, 400, 300).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub rest: Rgba,
    pub near: Rgba,
    pub waking: Rgba,
}

impl Colors {
    pub fn of(&self, state: State) -> Rgba {
        match state {
            State::Rest => self.rest,
            State::Near => self.near,
            State::Waking => self.waking,
        }
    }
}

/// The colour painted for `state` while the Dock is `slide` out of the screen (0: shown, 1: fully
/// retracted). Without reduced motion the handle fades with the slide; with it, it only shows once
/// the Dock is fully out.
pub fn paint(colors: &Colors, state: State, slide: f32, reduced_motion: bool) -> Rgba {
    faded(colors.of(state), opacity(slide, reduced_motion))
}

/// Opacity of the handle for a slide position (see [`paint`]).
pub fn opacity(slide: f32, reduced_motion: bool) -> f32 {
    if reduced_motion {
        if slide >= 1. { 1. } else { 0. }
    } else {
        slide.clamp(0., 1.)
    }
}

/// Thickness of the handle for a wake zone `wake` logical pixels thick (the physical band over the
/// scale factor, so below one logical pixel on a scaled screen): never thicker than the zone, so
/// that everything drawn wakes the Dock. No floor: a one-pixel band at 200 % is half a logical
/// pixel, which paints one physical pixel, not two.
pub fn thickness(wake: f32) -> f32 {
    if wake.is_nan() {
        return 0.;
    }
    wake.clamp(0., THICKNESS)
}

/// Where a zone's capsule of length `length` sits along an edge `window` long: zone 0 at the start,
/// 1 centred, 2 at the end (the grid of the Dock's three zones).
pub fn zone_span(zone: usize, window: f32, length: f32) -> (f32, f32) {
    let start = match zone {
        0 => 0.,
        2 => window - length,
        _ => (window - length) / 2.,
    };
    (start, start + length)
}

/// The smallest interval holding every capsule of the Dock at rest, `None` without any.
pub fn union(spans: impl IntoIterator<Item = (f32, f32)>) -> Option<(f32, f32)> {
    spans
        .into_iter()
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// `(start, length)` of the handle along an edge `window` long, from the Dock's interval at rest
/// (`None` for a Dock with nothing in it). `None` when there is no room for a handle.
pub fn span(width: Width, dock: Option<(f32, f32)>, window: f32) -> Option<(f32, f32)> {
    if !window.is_finite() || window < MIN_LENGTH {
        return None;
    }
    let (start, end) = dock.map_or((0., window), |(start, end)| {
        (start.clamp(0., window), end.clamp(0., window))
    });
    let centre = (start + end) / 2.;
    let length = match (width, dock) {
        (Width::Dock, Some(_)) => end - start,
        (Width::Fixed(length), _) => length as f32,
        // A Dock with nothing in it has no length to follow.
        (Width::Dock, None) => FIXED_DEFAULT as f32,
    }
    .clamp(MIN_LENGTH, window);
    Some(((centre - length / 2.).clamp(0., window - length), length))
}

/// A rectangle in window coordinates, logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The handle in a window of `(width, height)`: flush with the screen edge of `edge`, `along`
/// being its `(start, length)` along that edge.
pub fn rect(edge: Edge, window: (f32, f32), along: (f32, f32), thickness: f32) -> Rect {
    let (start, length) = along;
    match edge {
        Edge::Top => Rect {
            x: start,
            y: 0.,
            width: length,
            height: thickness,
        },
        Edge::Bottom => Rect {
            x: start,
            y: window.1 - thickness,
            width: length,
            height: thickness,
        },
        Edge::Left => Rect {
            x: 0.,
            y: start,
            width: thickness,
            height: length,
        },
        Edge::Right => Rect {
            x: window.0 - thickness,
            y: start,
            width: thickness,
            height: length,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY_500: Rgba = Rgba::new(0.72, 0.33, 0.79, 1.);
    const PRIMARY_400: Rgba = Rgba::new(0.75, 0.38, 0.81, 1.);
    const PRIMARY_300: Rgba = Rgba::new(0.78, 0.53, 0.83, 1.);

    fn colors() -> Colors {
        Colors {
            rest: PRIMARY_500,
            near: PRIMARY_400,
            waking: PRIMARY_300,
        }
    }

    #[test]
    fn the_configuration_reads_as_the_default_when_unknown() {
        assert_eq!(CollapsedHint::default(), CollapsedHint::Handle(Width::Dock));
        assert_eq!(
            CollapsedHint::parse("handle", "dock", 36),
            CollapsedHint::Handle(Width::Dock)
        );
        assert_eq!(
            CollapsedHint::parse("handle", "fixed", 80),
            CollapsedHint::Handle(Width::Fixed(80))
        );
        assert_eq!(
            CollapsedHint::parse("none", "fixed", 80),
            CollapsedHint::None
        );
        assert_eq!(
            CollapsedHint::parse("line", "wide", 80),
            CollapsedHint::Handle(Width::Dock)
        );
    }

    #[test]
    fn the_colour_climbs_the_primary_scale_with_the_pointer() {
        assert_eq!(state(false, false), State::Rest);
        assert_eq!(state(true, false), State::Near);
        // The dwell that wakes the Dock is the latest step, whatever else holds.
        assert_eq!(state(true, true), State::Waking);
        assert_eq!(state(false, true), State::Waking);
        let colors = colors();
        assert_eq!(colors.of(State::Rest), PRIMARY_500);
        assert_eq!(colors.of(State::Near), PRIMARY_400);
        assert_eq!(colors.of(State::Waking), PRIMARY_300);
    }

    #[test]
    fn the_handle_fades_with_the_slide() {
        // Dock shown: nothing. Dock fully out: the whole colour. In between: in proportion.
        assert_eq!(opacity(0., false), 0.);
        assert_eq!(opacity(0.25, false), 0.25);
        assert_eq!(opacity(1., false), 1.);
        assert_eq!(opacity(1.7, false), 1.);
        assert_eq!(opacity(-0.2, false), 0.);
        let faint = paint(&colors(), State::Near, 0.5, false);
        assert_eq!(
            (faint.r, faint.g, faint.b, faint.a),
            (0.75, 0.38, 0.81, 0.5)
        );
    }

    #[test]
    fn reduced_motion_replaces_the_fade_with_a_step() {
        assert_eq!(opacity(0., true), 0.);
        assert_eq!(opacity(0.99, true), 0.);
        assert_eq!(opacity(1., true), 1.);
        assert_eq!(paint(&colors(), State::Rest, 0.5, true).a, 0.);
        assert_eq!(paint(&colors(), State::Rest, 1., true), PRIMARY_500);
    }

    #[test]
    fn the_handle_is_never_thicker_than_the_wake_zone() {
        assert_eq!(thickness(4.), THICKNESS);
        assert_eq!(thickness(3.), 3.);
        assert_eq!(thickness(2.), 2.);
        // A one-pixel band at 200 % is half a logical pixel: the handle stays inside it.
        assert_eq!(thickness(0.5), 0.5);
        assert_eq!(thickness(0.), 0.);
        assert_eq!(thickness(-1.), 0.);
        assert_eq!(thickness(f32::NAN), 0.);
        assert_eq!(thickness(40.), THICKNESS);
    }

    #[test]
    fn a_dock_wide_handle_follows_the_dock_at_rest() {
        // A Dock 220 long, centred in a 1000 long edge.
        assert_eq!(
            span(Width::Dock, Some((390., 610.)), 1000.),
            Some((390., 220.))
        );
        // A Dock resting at the start of the edge: the handle stays where it comes back.
        assert_eq!(span(Width::Dock, Some((0., 300.)), 1000.), Some((0., 300.)));
        // Past the window: cut at its ends.
        assert_eq!(
            span(Width::Dock, Some((-20., 1200.)), 1000.),
            Some((0., 1000.))
        );
        // A sliver of Dock still gives a capsule, centred on it.
        assert_eq!(
            span(Width::Dock, Some((500., 504.)), 1000.),
            Some((496., MIN_LENGTH))
        );
        // Nothing in the Dock: a default handle, centred.
        assert_eq!(
            span(Width::Dock, None, 1000.),
            Some((482., FIXED_DEFAULT as f32))
        );
    }

    #[test]
    fn a_fixed_handle_is_centred_on_the_dock() {
        assert_eq!(
            span(Width::Fixed(36), Some((390., 610.)), 1000.),
            Some((482., 36.))
        );
        // A Dock pushed to the end: the handle sits on its middle, not on the screen's.
        assert_eq!(
            span(Width::Fixed(40), Some((700., 1000.)), 1000.),
            Some((830., 40.))
        );
        // Never out of the edge, never longer than it, never a dot.
        assert_eq!(
            span(Width::Fixed(80), Some((0., 20.)), 1000.),
            Some((0., 80.))
        );
        assert_eq!(span(Width::Fixed(5000), None, 1000.), Some((0., 1000.)));
        assert_eq!(span(Width::Fixed(8), None, 1000.), Some((494., MIN_LENGTH)));
        // An edge too short for any handle draws none.
        assert_eq!(span(Width::Fixed(36), None, 8.), None);
        assert_eq!(span(Width::Dock, None, f32::NAN), None);
    }

    #[test]
    fn the_union_of_the_capsules_is_the_length_of_the_dock() {
        assert_eq!(union([]), None);
        assert_eq!(union([(100., 200.)]), Some((100., 200.)));
        // Start menu on the left, applications in the middle, system menu on the right.
        assert_eq!(
            union([
                zone_span(0, 1000., 60.),
                (390., 610.),
                zone_span(2, 1000., 80.)
            ]),
            Some((0., 1000.))
        );
        assert_eq!(zone_span(0, 1000., 60.), (0., 60.));
        assert_eq!(zone_span(1, 1000., 60.), (470., 530.));
        assert_eq!(zone_span(2, 1000., 80.), (920., 1000.));
    }

    #[test]
    fn the_handle_lies_flush_with_each_screen_edge() {
        let window = (1000., 150.);
        let along = (390., 220.);
        assert_eq!(
            rect(Edge::Bottom, window, along, 3.),
            Rect {
                x: 390.,
                y: 147.,
                width: 220.,
                height: 3.
            }
        );
        assert_eq!(
            rect(Edge::Top, window, along, 3.),
            Rect {
                x: 390.,
                y: 0.,
                width: 220.,
                height: 3.
            }
        );
        // Down a side the lengths read as heights.
        let window = (150., 1000.);
        assert_eq!(
            rect(Edge::Left, window, along, 3.),
            Rect {
                x: 0.,
                y: 390.,
                width: 3.,
                height: 220.
            }
        );
        assert_eq!(
            rect(Edge::Right, window, along, 2.),
            Rect {
                x: 148.,
                y: 390.,
                width: 2.,
                height: 220.
            }
        );
    }
}
