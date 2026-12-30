//! An element painted turned and scaled about its centre, for the previews that need a tilt (an icon
//! that spins away, a shard that falls). Layout and hit areas stay those of the untransformed child:
//! the transform is only applied when painting, as the Dock's own `Transformed` does (the same
//! matrix, so a preview and the Dock turn an icon the same way).

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, TransformationMatrix, Window,
};

/// The matrix that scales by `scale` and turns clockwise on screen (y runs down) by `tilt_deg`
/// degrees about `center`, in logical pixels.
pub fn about(center: (f32, f32), scale: f32, tilt_deg: f32) -> TransformationMatrix {
    if scale == 1. && tilt_deg == 0. {
        return TransformationMatrix::unit();
    }
    let (sin, cos) = tilt_deg.to_radians().sin_cos();
    let m = [[scale * cos, -scale * sin], [scale * sin, scale * cos]];
    TransformationMatrix {
        rotation_scale: m,
        // Keeps the pivot fixed: t = c - M·c.
        translation: [
            center.0 - (m[0][0] * center.0 + m[0][1] * center.1),
            center.1 - (m[1][0] * center.0 + m[1][1] * center.1),
        ],
    }
}

/// Paints its child scaled and turned about the middle of its bounds.
pub struct Tilted {
    child: AnyElement,
    scale: f32,
    tilt_deg: f32,
}

impl Tilted {
    pub fn new(child: impl IntoElement, scale: f32, tilt_deg: f32) -> Self {
        Self {
            child: child.into_any_element(),
            scale,
            tilt_deg,
        }
    }
}

impl IntoElement for Tilted {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Tilted {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let pivot = (
            f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.,
            f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.,
        );
        let matrix = about(pivot, self.scale, self.tilt_deg);
        window.loof_with_transformation(matrix, |window| self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, px};

    use super::*;

    fn at(matrix: &TransformationMatrix, x: f32, y: f32) -> (f32, f32) {
        let moved = matrix.apply(point(px(x), px(y)));
        (f32::from(moved.x), f32::from(moved.y))
    }

    fn close((x, y): (f32, f32), (ex, ey): (f32, f32)) {
        assert!(
            (x - ex).abs() < 1e-3 && (y - ey).abs() < 1e-3,
            "({x}, {y}) is not ({ex}, {ey})"
        );
    }

    #[test]
    fn at_rest_the_matrix_is_exactly_the_unit() {
        assert_eq!(about((120., 40.), 1., 0.), TransformationMatrix::unit());
    }

    #[test]
    fn it_scales_and_turns_about_the_pivot() {
        let center = (100., 50.);
        close(at(&about(center, 2., 0.), 100., 50.), (100., 50.));
        close(at(&about(center, 2., 0.), 116., 66.), (132., 82.));
        // A quarter turn, clockwise on screen: right becomes down.
        close(at(&about(center, 1., 90.), 110., 50.), (100., 60.));
    }
}
