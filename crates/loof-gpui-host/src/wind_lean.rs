//! Windy on the icons of a Status bar: each one leans with the screen's one wind where it
//! stands, about the middle of its base on the screen edge, as the icons of a Dock do: a damped
//! spring of its own that the wind across it pushes (`wind::Wind::lean_deg`), keyed by where it
//! stands.
//!
//! The lean is worked out when the icon is painted, from where it is painted on the screen: no
//! layout is tracked for it, and a Module that moves leans where it stands. Layout and hit areas
//! stay those of the upright icon, like every transformation of the shell
//! (`Window::loof_with_transformation`).

use crate::args::Edge;
use gpui::{IntoElement, Window};
use loof_shell_native::wind::{Point, Sway, Wind};

/// The wind of one frame over a window: its settings, the time on its clock
/// ([`loof_shell_native::wind::now`], the wall clock every surface reads), and where the window is
/// on the screen, so that what it holds samples the screen's one wind where it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gust {
    pub wind: Wind,
    pub time: f64,
    /// Where the window's client area starts on the virtual desktop, physical pixels.
    pub origin: Point,
    /// Physical pixels per logical pixel of the window.
    pub scale: f32,
}

impl Gust {
    pub(crate) const CALM: Self = Self {
        wind: Wind::OFF,
        time: 0.,
        origin: [0.; 2],
        scale: 1.,
    };

    /// The wind `wind` over `window` now; calm when it does not blow.
    pub(crate) fn over(wind: Wind, window: &Window) -> Self {
        if !wind.is_on() {
            return Self::CALM;
        }
        Self {
            wind,
            time: loof_shell_native::wind::now(),
            origin: screen_origin(window),
            scale: window.scale_factor(),
        }
    }

    /// Does it lean anything?
    pub(crate) fn blows(&self) -> bool {
        self.wind.is_on()
    }

    /// The point of the screen at (`x`, `y`) logical pixels of the window.
    pub(crate) fn point(&self, x: f32, y: f32) -> Point {
        [
            self.origin[0] + x * self.scale,
            self.origin[1] + y * self.scale,
        ]
    }

    /// `child`, leaning with this wind on a band on `edge`; `child` itself when no wind blows.
    pub(crate) fn lean(&self, edge: Edge, child: impl IntoElement) -> gpui::AnyElement {
        if !self.blows() {
            return child.into_any_element();
        }
        Leaning {
            child: child.into_any_element(),
            gust: *self,
            edge,
        }
        .into_any_element()
    }
}

/// Where the client area of `window` starts on the virtual desktop, physical pixels: from its
/// handle, or from GPUI's bounds when it has none (a test window).
pub(crate) fn screen_origin(window: &Window) -> Point {
    if let Some(origin) = crate::native::hwnd_of(window).and_then(crate::native::client_origin) {
        return [origin.0 as f32, origin.1 as f32];
    }
    let origin = window.bounds().origin;
    let scale = window.scale_factor();
    [f32::from(origin.x) * scale, f32::from(origin.y) * scale]
}

/// The axis across an icon standing on a band on `edge`: x on a top or a bottom band, y on a side.
pub(crate) fn across(edge: Edge) -> [f32; 2] {
    if edge.lateral() { [0., 1.] } else { [1., 0.] }
}

/// The sense of the lean on a band on `edge`: the free end of the icon goes where the wind across
/// it blows (clockwise on a bottom band for a wind to the right), as on a Dock.
pub(crate) fn sign(edge: Edge) -> f32 {
    match edge {
        Edge::Bottom | Edge::Left => 1.,
        Edge::Top | Edge::Right => -1.,
    }
}

/// The pivot of an icon on a band on `edge`, as a fraction of its bounds: the middle of the side
/// toward the screen edge.
fn pivot(edge: Edge) -> (f32, f32) {
    match edge {
        Edge::Top => (0.5, 0.),
        Edge::Bottom => (0.5, 1.),
        Edge::Left => (0., 0.5),
        Edge::Right => (1., 0.5),
    }
}

/// How far an icon centred at (`x`, `y`) logical pixels of the window, on a band on `edge`, leans,
/// degrees, in the sense of `edge`. Its spring is that of its place along the band ([`Sway::at`]).
pub(crate) fn tilt(gust: &Gust, edge: Edge, x: f32, y: f32) -> f32 {
    let along = if edge.lateral() { y } else { x };
    gust.wind
        .lean_deg(gust.time, gust.point(x, y), across(edge), Sway::at(along))
        * sign(edge)
}

struct Leaning {
    child: gpui::AnyElement,
    gust: Gust,
    edge: Edge,
}

impl IntoElement for Leaning {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for Leaning {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let center = bounds.center();
        let tilt_deg = tilt(
            &self.gust,
            self.edge,
            f32::from(center.x),
            f32::from(center.y),
        );
        let (fx, fy) = pivot(self.edge);
        let pivot = (
            f32::from(bounds.origin.x) + f32::from(bounds.size.width) * fx,
            f32::from(bounds.origin.y) + f32::from(bounds.size.height) * fy,
        );
        let matrix = crate::dock::item_transform(pivot, 1., tilt_deg);
        window.loof_with_transformation(matrix, |window| self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gust(intensity: f32, time: f64) -> Gust {
        Gust {
            wind: Wind {
                intensity,
                frequency: 1.,
                variability: 1.,
            },
            time,
            origin: [0., 1_400.],
            scale: 1.,
        }
    }

    #[test]
    fn a_calm_leaves_the_icon_upright() {
        assert!(!Gust::CALM.blows());
        assert_eq!(tilt(&Gust::CALM, Edge::Bottom, 400., 20.), 0.);
    }

    /// The icons of a bottom and a top band lean opposite ways in the same wind, as far, the way
    /// the wind across them blows.
    #[test]
    fn the_icons_of_a_bottom_and_a_top_band_lean_with_the_wind() {
        let mut leaned = 0;
        for step in 0..600 {
            let gust = gust(1., 1_795_000_000. + f64::from(step) * 0.2);
            let bottom = tilt(&gust, Edge::Bottom, 400., 20.);
            let top = tilt(&gust, Edge::Top, 400., 20.);
            assert_eq!(top, -bottom);
            assert!(bottom.abs() <= 1.3 * loof_shell_native::wind::MAX_TILT_DEG);
            let air = gust.wind.air(gust.time, gust.point(400., 20.));
            if air.level > 0.6 && air.dir[0].abs() > 0.8 {
                let asked = gust
                    .wind
                    .asked_lean(gust.time, gust.point(400., 20.), [1., 0.]);
                if asked.abs() > 2. && bottom.abs() > 2. {
                    // The spring lags, but a strong steady wind across leans it its way.
                    leaned += i32::from(bottom.signum() == asked.signum());
                }
            }
        }
        assert!(leaned > 5, "{leaned}");
    }

    #[test]
    fn intensity_scales_the_lean() {
        // Over a while, a wind of half the intensity leans the icon about 0.62 as far (the drive
        // of half the slider; its gusts also veer a little less, so only about).
        let mean = |intensity: f32| -> f32 {
            (0..900)
                .map(|step| {
                    let gust = gust(intensity, 1_795_000_030. + f64::from(step) / 30.);
                    tilt(&gust, Edge::Bottom, 400., 20.).abs()
                })
                .sum::<f32>()
                / 900.
        };
        let (half, full) = (mean(0.5), mean(1.));
        assert!(full > 0., "{full}");
        let ratio = half / full;
        assert!(ratio > 0.35 && ratio < 0.9, "{half} {full}");
    }

    /// Elements side by side on the band (Gloofy, a tray icon, the chevron next to it) each have
    /// the spring of their own place: they lean with the same wind, but not as one.
    #[test]
    fn neighbours_do_not_lean_as_one() {
        let mut apart = 0;
        for step in 0..300 {
            let gust = gust(1., 1_795_000_000. + f64::from(step) * 0.1);
            let here = tilt(&gust, Edge::Bottom, 1_600., 20.);
            let next = tilt(&gust, Edge::Bottom, 1_626., 20.);
            apart += i32::from((here - next).abs() > 0.05);
        }
        assert!(apart > 30, "{apart}");
    }

    /// The elements of a left and a right band lean opposite ways in the same wind, as far.
    #[test]
    fn the_elements_of_a_left_and_a_right_band_lean_opposite_ways() {
        for step in 0..100 {
            let gust = gust(1., 1_795_000_000. + f64::from(step) * 0.25);
            let left = tilt(&gust, Edge::Left, 20., 600.);
            let right = tilt(&gust, Edge::Right, 20., 600.);
            assert_eq!(right, -left);
        }
    }

    #[test]
    fn the_screen_point_follows_the_window() {
        let gust = Gust {
            origin: [100., 200.],
            scale: 1.5,
            ..gust(1., 0.)
        };
        assert_eq!(gust.point(10., 20.), [115., 230.]);
        assert_eq!(across(Edge::Bottom), [1., 0.]);
        assert_eq!(across(Edge::Left), [0., 1.]);
    }
}
