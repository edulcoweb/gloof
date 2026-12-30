//! Placement of a popup in the window: below the trigger if there is room, otherwise above,
//! otherwise below letting it snap into the window (`snap_to_window`). Pure logic.

use gpui::{Corner, Pixels, Point, point, px};

/// Where to open a popup of `popup_height` px from a trigger whose top and bottom are
/// `top` and `bottom` (window px), in a window of `viewport_height` px.
///
/// Returns the popup's anchor and its offset. The popup is an `anchored()` child of the trigger's
/// container; GPUI places it by default at its static position, that is the bottom-left corner of
/// the trigger (first child of the container). `trigger_height` is the trigger's height, `gap` the
/// space left between the two.
pub fn placement(
    viewport_height: f32,
    top: f32,
    bottom: f32,
    popup_height: f32,
    trigger_height: f32,
    gap: f32,
) -> (Corner, Point<Pixels>) {
    let margin = 8.;
    let room_below = viewport_height - bottom - gap - margin;
    let room_above = top - gap - margin;
    if popup_height <= room_below || room_below >= room_above {
        (Corner::TopLeft, point(px(0.), px(gap)))
    } else {
        (
            Corner::BottomLeft,
            point(px(0.), px(-(trigger_height + gap))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_below_when_it_fits() {
        let (corner, offset) = placement(760., 100., 136., 200., 36., 4.);
        assert_eq!(corner, Corner::TopLeft);
        assert_eq!(offset, point(px(0.), px(4.)));
    }

    #[test]
    fn flips_above_near_the_bottom_edge() {
        let (corner, offset) = placement(760., 650., 686., 200., 36., 4.);
        assert_eq!(corner, Corner::BottomLeft);
        assert_eq!(offset, point(px(0.), px(-40.)));
    }

    #[test]
    fn stays_below_when_neither_side_fits_but_below_is_larger() {
        let (corner, _) = placement(300., 100., 136., 500., 36., 4.);
        assert_eq!(corner, Corner::TopLeft);
    }

    #[test]
    fn stays_above_when_above_has_more_room_and_neither_fits() {
        let (corner, _) = placement(300., 200., 236., 500., 36., 4.);
        assert_eq!(corner, Corner::BottomLeft);
    }
}
