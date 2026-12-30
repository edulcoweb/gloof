//! A popup drawn at one frame of the score: on the card of a preset, and on the preview of the page.
//!
//! The scene is a trigger and a small Presentation above it, in the colours of Settings: a glyph, a
//! title and two lines of text. Every frame goes through [`Strip::at_each`], the very warp the glass
//! of the PopupHost cuts (`loof_style::popup_warp`), so that the outline of the popup and what it
//! holds bend, turn, tilt, wave and fold as on the desktop. A card is a tenth the size of a Flyout:
//! its change of size and its slide are enlarged so that they read ([`miniature_scale`],
//! [`Scene::travel`]); the preview is the same scene, larger ([`Scene::scaled`]).

use gpui::{AnyElement, Hsla, PathBuilder, canvas, point, prelude::*, px};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla};
use loof_style::popup_motion::Pose;
use loof_style::popup_score::{Act, Frame, Origin};
use loof_style::popup_warp::{Place, Strip};

/// Where things stand in a scene, in its px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
    pub size: (f32, f32),
    /// The Presentation at rest: its top left corner and its size.
    pub popup_at: (f32, f32),
    pub popup: (f32, f32),
    pub radius: f32,
    /// The trigger it opens from, under it and to the left, so that a zoom from the trigger is not a
    /// zoom from the center.
    pub trigger_at: (f32, f32),
    pub trigger_size: (f32, f32),
    /// The pointer, in the space of the Presentation.
    pub cursor: (f32, f32),
    /// The px of the scene a px of the settings makes (waves, perspective).
    pub unit: f32,
    /// The slide is drawn this many px of the scene per px of the settings, at most `max_travel`.
    pub travel: f32,
    pub max_travel: f32,
    /// How much larger than the card the scene is.
    pub k: f32,
}

impl Scene {
    /// The field of a card: 62 × 68 px (the 68 px card less its border and padding).
    pub const CARD: Self = Self {
        size: (62., 68.),
        popup_at: (11., 9.),
        popup: (40., 32.),
        radius: 7.,
        trigger_at: (13., 52.),
        trigger_size: (18., 6.),
        cursor: (21., 38.),
        unit: 0.12,
        travel: 0.5,
        max_travel: 34.,
        k: 1.,
    };

    /// The same scene `k` times larger.
    pub const fn scaled(self, k: f32) -> Self {
        Self {
            size: (self.size.0 * k, self.size.1 * k),
            popup_at: (self.popup_at.0 * k, self.popup_at.1 * k),
            popup: (self.popup.0 * k, self.popup.1 * k),
            radius: self.radius * k,
            trigger_at: (self.trigger_at.0 * k, self.trigger_at.1 * k),
            trigger_size: (self.trigger_size.0 * k, self.trigger_size.1 * k),
            cursor: (self.cursor.0 * k, self.cursor.1 * k),
            unit: self.unit * k,
            travel: self.travel * k,
            max_travel: self.max_travel * k,
            k: self.k * k,
        }
    }

    /// The trigger, in the space of the Presentation.
    pub fn trigger_local(&self) -> (f32, f32) {
        (
            self.trigger_at.0 + self.trigger_size.0 / 2. - self.popup_at.0,
            self.trigger_at.1 + self.trigger_size.1 / 2. - self.popup_at.1,
        )
    }

    fn rect(&self) -> [f32; 4] {
        [
            self.popup_at.0,
            self.popup_at.1,
            self.popup_at.0 + self.popup.0,
            self.popup_at.1 + self.popup.1,
        ]
    }

    /// The point `origin` names, in the space of the Presentation.
    pub fn origin(&self, origin: Origin) -> (f32, f32) {
        origin.local(self.popup, Some(self.trigger_local()), Some(self.cursor))
    }

    /// Where the slide of `act` comes from, in px of the settings: its distance (drawn at the scale
    /// of the scene and held to it) from the center toward the origin.
    pub fn shift(&self, act: &Act, origin: (f32, f32)) -> (f32, f32) {
        let travel = (act.slide_distance.max(0.) * self.travel).min(self.max_travel);
        let (dx, dy) = (origin.0 - self.popup.0 / 2., origin.1 - self.popup.1 / 2.);
        let length = dx.hypot(dy);
        if length < 0.01 {
            return (0., 0.);
        }
        let unit = self.unit.max(0.001);
        (dx / length * travel / unit, dy / length * travel / unit)
    }
}

/// The change of size is enlarged on a card: a zoom from .92 of a 40 px card moves its edges by
/// 1.6 px, which does not tell a zoom from a fade. Below 1 the scale is drawn raised to
/// [`SCALE_GAIN`]; above 1 (the overshoot of a bounce) its distance to 1 is drawn that many times
/// larger, held to [`SCALE_SWELL`].
const SCALE_GAIN: f32 = 4.5;
const SCALE_SWELL: f32 = 0.2;

/// The scale `scale` of the score, as a scene draws it.
pub fn miniature_scale(scale: f32) -> f32 {
    if scale < 1. {
        scale.max(0.).powf(SCALE_GAIN)
    } else {
        1. + SCALE_SWELL * (SCALE_GAIN * (scale - 1.) / SCALE_SWELL).tanh()
    }
}

/// What the popup holds, in the space of a card's Presentation: a glyph, a title, two lines.
const MARKS: [(Mark, [f32; 4]); 4] = [
    (Mark::Glyph, [6., 6., 6., 6.]),
    (Mark::Title, [15., 7.5, 18., 3.]),
    (Mark::Line, [6., 17., 28., 3.]),
    (Mark::Line, [6., 23., 20., 3.]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Glyph,
    Title,
    Line,
}

/// The popup at one frame: its outline and what it holds, in px of the scene, and its opacity.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub outline: Vec<(f32, f32)>,
    marks: Vec<(Mark, Vec<(f32, f32)>)>,
    pub opacity: f32,
}

/// The steps a side of the outline is drawn in: enough for its folds and its waves.
const SIDE_STEPS: usize = 24;
const CORNER_STEPS: usize = 4;

/// The outline of the rounded rectangle `rect` (left, top, right, bottom), clockwise from the top
/// left corner, in small steps.
fn rounded(rect: [f32; 4], radius: f32, steps: usize) -> Vec<(f32, f32)> {
    let [left, top, right, bottom] = rect;
    let r = radius
        .min((right - left) / 2.)
        .min((bottom - top) / 2.)
        .max(0.);
    let mut points = Vec::with_capacity(4 * (steps + CORNER_STEPS + 1));
    let side = |from: (f32, f32), to: (f32, f32), points: &mut Vec<(f32, f32)>| {
        for step in 0..steps {
            let part = step as f32 / steps as f32;
            points.push((
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            ));
        }
    };
    let corner = |center: (f32, f32), from: f32, points: &mut Vec<(f32, f32)>| {
        for step in 0..CORNER_STEPS {
            let angle = (from + 90. * step as f32 / CORNER_STEPS as f32).to_radians();
            points.push((center.0 + r * angle.cos(), center.1 + r * angle.sin()));
        }
    };
    side((left + r, top), (right - r, top), &mut points);
    corner((right - r, top + r), -90., &mut points);
    side((right, top + r), (right, bottom - r), &mut points);
    corner((right - r, bottom - r), 0., &mut points);
    side((right - r, bottom), (left + r, bottom), &mut points);
    corner((left + r, bottom - r), 90., &mut points);
    side((left, bottom - r), (left, top + r), &mut points);
    corner((left + r, top + r), 180., &mut points);
    points
}

/// The popup of `scene` at `frame` of `act`, its motion starting from `origin`.
pub fn shape(scene: &Scene, act: &Act, frame: Frame, origin: Origin) -> Shape {
    let local = scene.origin(origin);
    let pivot = (scene.popup_at.0 + local.0, scene.popup_at.1 + local.1);
    let place = Place {
        rect: scene.rect(),
        origin: pivot,
        pivot,
        unit: scene.unit,
    };
    let pose = Pose {
        scale: miniature_scale(frame.pose.scale),
        ..frame.pose
    };
    let strip = Strip::at_each(&act.played(), place, pose, frame.gone);
    let outline = rounded(scene.rect(), scene.radius, SIDE_STEPS)
        .into_iter()
        .map(|p| strip.place(p))
        .collect();
    let k = scene.k;
    let marks = MARKS
        .iter()
        .map(|(mark, [x, y, w, h])| {
            let left = scene.popup_at.0 + x * k;
            let top = scene.popup_at.1 + y * k;
            let rect = [left, top, left + w * k, top + h * k];
            let radius = if *mark == Mark::Glyph { 2. } else { 1.5 } * k;
            let points = rounded(rect, radius, 6)
                .into_iter()
                .map(|p| strip.place(p))
                .collect();
            (*mark, points)
        })
        .collect();
    Shape {
        outline,
        marks,
        opacity: strip.opacity,
    }
}

/// The outline of the popup at the start of the entrance of `act` (or at the end of an exit): what
/// a still card outlines, so that animations that look alike without movement are told apart.
/// `None` when it is the popup at rest.
pub fn ghost(scene: &Scene, act: &Act, frame: Frame, origin: Origin) -> Option<Vec<(f32, f32)>> {
    let moved = frame.pose.scale != 1.
        || frame.pose.offset != (0., 0.)
        || [
            frame.gone.funnel,
            frame.gone.rotation,
            frame.gone.tilt,
            frame.gone.waves,
            frame.gone.folds,
        ]
        .iter()
        .any(|gone| *gone > 0.)
            && act.warps();
    moved.then(|| {
        let solid = Frame {
            pose: Pose {
                opacity: 1.,
                ..frame.pose
            },
            ..frame
        };
        shape(scene, act, solid, origin).outline
    })
}

/// Paints `points` as a closed path, filled with `fill` and edged with `edge`.
fn paint_polygon(
    window: &mut gpui::Window,
    origin: gpui::Point<gpui::Pixels>,
    points: &[(f32, f32)],
    fill: Option<Hsla>,
    edge: Option<(Hsla, f32)>,
) {
    let Some(&first) = points.first() else {
        return;
    };
    let at = |p: (f32, f32)| point(origin.x + px(p.0), origin.y + px(p.1));
    if let Some(fill) = fill {
        let mut path = PathBuilder::fill();
        path.move_to(at(first));
        for &p in &points[1..] {
            path.line_to(at(p));
        }
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, fill);
        }
    }
    if let Some((color, width)) = edge {
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(at(first));
        for &p in &points[1..] {
            path.line_to(at(p));
        }
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

/// The scene: the trigger (orchid while it is used), the popup if it is there, and `ghost`
/// outlined.
pub fn element(
    scene: &Scene,
    shape: Option<Shape>,
    ghost: Option<Vec<(f32, f32)>>,
    pressed: bool,
    t: &Tokens,
) -> AnyElement {
    let c = &t.colors;
    let trigger_color = if pressed {
        c.primary_300
    } else {
        alpha_hsla(c.text_muted, 0.5)
    };
    let [tx, ty] = [scene.trigger_at.0, scene.trigger_at.1];
    let trigger = rounded(
        [tx, ty, tx + scene.trigger_size.0, ty + scene.trigger_size.1],
        scene.trigger_size.1 / 2.,
        2,
    );
    let (surface, border, glyph, muted) = (c.surface, c.primary_300, c.primary_400, c.text_muted);
    let ghost_color = alpha_hsla(c.primary_300, 0.55);
    let edge = (scene.k / 2.).clamp(1., 1.5);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let origin = bounds.origin;
            paint_polygon(window, origin, &trigger, Some(trigger_color), None);
            if let Some(shape) = &shape {
                let o = shape.opacity.clamp(0., 1.);
                if o > 0.001 {
                    paint_polygon(
                        window,
                        origin,
                        &shape.outline,
                        Some(alpha_hsla(surface, o)),
                        Some((alpha_hsla(border, 0.6 * o), edge)),
                    );
                    for (mark, points) in &shape.marks {
                        let color = match mark {
                            Mark::Glyph => glyph,
                            Mark::Title => alpha_hsla(muted, 0.8),
                            Mark::Line => alpha_hsla(muted, 0.4),
                        };
                        let alpha = color.a * o;
                        paint_polygon(
                            window,
                            origin,
                            points,
                            Some(Hsla { a: alpha, ..color }),
                            None,
                        );
                    }
                }
            }
            if let Some(ghost) = &ghost {
                paint_polygon(window, origin, ghost, None, Some((ghost_color, 1.)));
            }
        },
    )
    .w(px(scene.size.0))
    .h(px(scene.size.1))
    .flex_none()
    .into_any_element()
}
