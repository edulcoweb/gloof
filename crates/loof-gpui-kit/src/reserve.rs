//! Reserved slots of the setting rows.
//!
//! A setting row shows, depending on the state of its value, a dot "●" (modified, not
//! saved) and buttons ("Reset", "↶ Undo", "⛓ Inherit"). If these elements **enter and
//! leave the layout**, the control's width changes with the state: when dragging a slider
//! toward the inherited value, the button disappears, the cell resizes and the value changes
//! under the mouse.
//!
//! Rule: **no control width depends on the modified or inherited state.** These elements are
//! always built and always measured; when they are not needed, they are *invisible* ([`reserved`]):
//! GPUI keeps their room but does not draw them, so they have neither click area nor Tab stop.

use gpui::{
    BorderStyle, Bounds, Corners, Div, Edges, Hsla, IntoElement, PaintQuad, ParentElement, Styled,
    canvas, div, point, px, size, transparent_black,
};

use crate::tokens::Tokens;

/// An element that keeps its place whether `shown` or not: shown, it behaves normally;
/// otherwise its layout is kept but it is neither drawn, nor clickable, nor focusable.
pub fn reserved(shown: bool, content: impl IntoElement) -> Div {
    let slot = div().flex_none().flex().items_center().child(content);
    if shown { slot } else { slot.invisible() }
}

/// The "●" dot of a modified, unsaved value. Always present in the layout:
/// `shown` only reveals it.
pub fn modified_dot(shown: bool, t: &Tokens) -> Div {
    reserved(
        shown,
        div()
            .text_size(px(7.))
            .text_color(t.colors.accent_text)
            .child("●"),
    )
}

/// The diameter of a signal dot and the gap between two stacked dots.
const SIGNAL_DOT: f32 = 6.;
const SIGNAL_GAP: f32 = 3.;

/// The signal at the start of a setting row: a solid 6 px dot per state, **never orchid** (it is
/// reserved for actions). An override is an `info` dot, an unsaved change a `warn` dot; with both,
/// the dots stack (`info` on top, `warn` below, 3 px gap, 15 px in all) and the group is centered
/// in the cell; with only one, it is centered. The cell is `width` × `height` px: it keeps its
/// size, no state changes the row's height. No state: an empty cell.
pub fn signal_glyph(
    overriding: bool,
    unsaved: bool,
    info: Hsla,
    warn: Hsla,
    width: f32,
    height: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let dot = |y: f32, color: Hsla| PaintQuad {
                bounds: Bounds::new(
                    point(center.x - px(SIGNAL_DOT / 2.), center.y + px(y)),
                    size(px(SIGNAL_DOT), px(SIGNAL_DOT)),
                ),
                corner_radii: Corners::all(px(SIGNAL_DOT / 2.)),
                background: color.into(),
                border_widths: Edges::all(px(0.)),
                border_color: transparent_black(),
                border_style: BorderStyle::Solid,
            };
            let half_stack = SIGNAL_DOT + SIGNAL_GAP / 2.;
            match (overriding, unsaved) {
                (true, true) => {
                    window.paint_quad(dot(-half_stack, info));
                    window.paint_quad(dot(SIGNAL_GAP / 2., warn));
                }
                (true, false) => window.paint_quad(dot(-SIGNAL_DOT / 2., info)),
                (false, true) => window.paint_quad(dot(-SIGNAL_DOT / 2., warn)),
                (false, false) => {}
            }
        },
    )
    .flex_none()
    .w(px(width))
    .h(px(height))
}

// Two stacked dots (6 px + 3 px + 6 px = 15 px) fit the 20 px lead box of a label line: no state changes the
// height of a line.
const _: () = assert!(2. * SIGNAL_DOT + SIGNAL_GAP == 15. && 15. <= 20.);
