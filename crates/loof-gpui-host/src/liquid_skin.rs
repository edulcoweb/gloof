//! The outline of a liquid body painted by GPUI and handed to the glass: what the
//! Dock's capsule and a liquid popup share. The same outline is read by three consumers, so that
//! they cannot disagree: the glass of Blur and Custom Glass (`Surface::set_hill`, in physical
//! pixels, see [`body_in_pixels`]), the plain background and border (a filled path, [`skin`]), and
//! the region of a system material.

use crate::material_geometry::{BodyShape, Hill, HillEdge};
use gpui::Styled;
use std::cell::RefCell;
use std::rc::Rc;

/// What the capsule paints of the hill: its profile as the frame lays it, in logical pixels, and
/// the points of its outline, kept from one frame to the next.
#[derive(Default)]
pub(crate) struct Paint {
    pub hill: Hill,
    pub on: bool,
    /// The zoom and the slide the skin is painted with, when what it lies in is ([`Pose`]).
    pub pose: Option<Pose>,
    pub outer: Vec<(f32, f32)>,
    pub inner: Vec<(f32, f32)>,
}

/// The zoom and the slide of a group the skin is painted in ([`crate::dock::Transformed`]): a
/// painted path does not take the transformation of its group the way quads do, so the skin puts
/// its own points where the group puts the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub scale: f32,
    /// The pivot of the zoom, as a fraction of the box the skin is laid over.
    pub origin: (f32, f32),
    /// The slide after the zoom, logical pixels.
    pub offset: (f32, f32),
}

impl Pose {
    /// Where the pose puts `point`, the skin being laid over `rect` (left, top, right, bottom).
    pub(crate) fn place(&self, rect: [f32; 4], point: (f32, f32)) -> (f32, f32) {
        let pivot = (
            rect[0] + (rect[2] - rect[0]) * self.origin.0,
            rect[1] + (rect[3] - rect[1]) * self.origin.1,
        );
        (
            pivot.0 + (point.0 - pivot.0) * self.scale + self.offset.0,
            pivot.1 + (point.1 - pivot.1) * self.scale + self.offset.1,
        )
    }
}

/// `source` (logical pixels, in the frame of the edge) in physical pixels, into `out` without
/// allocating once its buffers are large enough. How far the outline reaches beyond the capsule
/// goes up in whole steps of [`Hill::STEP`], so that the glass and the window of a system material
/// change size in few steps, and never further than the window (`room`, logical, in the frame of
/// the edge).
pub(crate) fn body_in_pixels(
    source: &BodyShape,
    scale: f32,
    room: [f32; 4],
    edge: HillEdge,
    out: &mut BodyShape,
) {
    out.ring.clear();
    out.ring.extend(source.ring.iter().map(|d| d * scale));
    out.thickness.clear();
    out.thickness
        .extend(source.thickness.iter().map(|h| h * scale));
    out.grid = source.grid;
    out.origin = source.origin.map(|value| value * scale);
    out.cell = source.cell * scale;
    let mut reach = [0f32; 4];
    for side in 0..4 {
        let far = source.reach[side] * scale;
        if far > 0. {
            let stepped = ((far + 2.) / Hill::STEP).ceil() * Hill::STEP;
            reach[side] = stepped.min((room[side] * scale).floor().max(0.));
        }
    }
    out.reach = edge.screen_sides(reach);
    // A shift per unit of slope and a most shift are lengths; a bend per pixel of thickness is the
    // inverse of one; the light of a slope has no unit.
    let [lens, swell, glint, most] = source.optics;
    out.optics = [lens * scale, swell / scale.max(1e-3), glint, most * scale];
}

/// The background and the border of the capsule, painted along the hill: `fill` over the whole
/// outline, then a ring `border` wide in `stroke`. Laid over the border box of the capsule, like the
/// Bar's border. A painted path does not follow the transform of an entry or an exit the way the
/// quads do: [`Paint::pose`] puts it there instead. Its edges are the multisampled ones of paths,
/// not the analytic ones of quads: the owner will see the outline a little softer than the rounded
/// rectangle it replaces.
pub(crate) fn skin(
    paint: Rc<RefCell<Paint>>,
    radii: [f32; 4],
    borders: [f32; 4],
    fill: Option<gpui::Rgba>,
    stroke: gpui::Rgba,
) -> gpui::Canvas<()> {
    let width = borders.into_iter().fold(0., f32::max);
    skin_around(paint, radii, borders, [width, 0.], fill, stroke)
}

/// [`skin`] for a capsule whose outline is not its border box (a zone or an island of the
/// Bar, whose glass is the box inside its border). The canvas reaches `outset` beyond the box it is
/// laid in (top, right, bottom, left): the outline is that canvas. `border`: how much of the border
/// lies inside the outline, and how much outside it.
pub(crate) fn skin_around(
    paint: Rc<RefCell<Paint>>,
    radii: [f32; 4],
    outset: [f32; 4],
    border: [f32; 2],
    fill: Option<gpui::Rgba>,
    stroke: gpui::Rgba,
) -> gpui::Canvas<()> {
    let [inside, outside] = border;
    gpui::canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let mut paint = paint.borrow_mut();
            if !paint.on || (paint.hill.body.is_none() && paint.hill.heights.is_empty()) {
                return;
            }
            let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let rect = [
                x,
                y,
                x + f32::from(bounds.size.width),
                y + f32::from(bounds.size.height),
            ];
            let Paint {
                hill,
                pose,
                outer,
                inner,
                ..
            } = &mut *paint;
            let pose = *pose;
            let posed = |points: &mut [(f32, f32)]| {
                if let Some(pose) = pose {
                    for point in points {
                        *point = pose.place(rect, *point);
                    }
                }
            };
            // The outer edge of what is painted: the outline, or the outer edge of a border that
            // lies outside it.
            if outside > 0. {
                hill.outline_inset(rect, radii, -outside, outer);
            } else {
                hill.outline(rect, radii, outer);
            }
            posed(outer);
            let polygon =
                |builder: &mut gpui::PathBuilder, points: &[(f32, f32)], reverse: bool| {
                    let mut points: Box<dyn Iterator<Item = &(f32, f32)>> = if reverse {
                        Box::new(points.iter().rev())
                    } else {
                        Box::new(points.iter())
                    };
                    let Some(first) = points.next() else {
                        return;
                    };
                    builder.move_to(gpui::point(gpui::px(first.0), gpui::px(first.1)));
                    for next in points {
                        builder.line_to(gpui::point(gpui::px(next.0), gpui::px(next.1)));
                    }
                    builder.close();
                };
            if let Some(fill) = fill.filter(|fill| fill.a > 0.) {
                let mut builder = gpui::PathBuilder::fill();
                polygon(&mut builder, outer, false);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, fill);
                }
            }
            if inside + outside > 0. && stroke.a > 0. {
                hill.outline_inset(rect, radii, inside, inner);
                posed(inner);
                let mut builder = gpui::PathBuilder::fill();
                polygon(&mut builder, outer, false);
                polygon(&mut builder, inner, true);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, stroke);
                }
            }
        },
    )
    .absolute()
    .top(gpui::px(-outset[0]))
    .right(gpui::px(-outset[1]))
    .bottom(gpui::px(-outset[2]))
    .left(gpui::px(-outset[3]))
}

#[cfg(test)]
mod tests {
    use super::Pose;

    /// The skin is posed as `Transformed` poses the quads beside it: zoomed around the
    /// pivot of the box it is laid over, then slid.
    #[test]
    fn a_pose_zooms_the_skin_around_its_pivot_then_slides_it() {
        let rect = [10., 20., 210., 120.];
        let pose = Pose {
            scale: 0.5,
            origin: (0.5, 1.),
            offset: (4., -6.),
        };
        // The pivot only slides; a corner comes half way to it, then slides.
        assert_eq!(pose.place(rect, (110., 120.)), (114., 114.));
        assert_eq!(pose.place(rect, (10., 20.)), (64., 64.));
        let rest = Pose {
            scale: 1.,
            origin: (0.3, 0.7),
            offset: (0., 0.),
        };
        assert_eq!(rest.place(rect, (33., 44.)), (33., 44.));
    }
}
