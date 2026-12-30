//! The row being set keeps its place in the window: rows that come or go above it, as a value
//! changes, never push it away from the pointer.
//!
//! The scroll of a page is an offset from the top of its content, so content that comes above a row
//! moves the row. The row that is being set is the one that holds the keyboard, or, when none does,
//! the one under the pointer. At each paint it tells where it stands in the viewport
//! ([`anchored_row`]); when it moved while the scroll did not, the scroll takes the difference back
//! ([`settle`]). A scroll of the page itself moves the offset, and is left alone.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Div, ParentElement, ScrollHandle, Stateful, Styled, canvas, point, px};

/// Where the row being set stood at its last paint.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Held {
    /// The key of the row.
    id: String,
    /// Its top in the viewport.
    top: f32,
    /// The scroll of the page then (zero at the top, negative below).
    offset: f32,
}

/// The place the page keeps for the row being set.
pub(crate) type Anchor = Rc<RefCell<Option<Held>>>;

/// Under this, a row has not moved and the page has not scrolled.
const SLACK: f32 = 0.5;

/// The row `id` is painted at `top` in the viewport, the page scrolled at `offset` (`max`: how far
/// it can scroll). Gives the scroll that puts the row back where `held` saw it, when the row moved
/// and the scroll did not, and what to hold from now on. A scroll at its end takes back what it
/// can, and the row is held where that leaves it.
pub(crate) fn settle(
    held: Option<&Held>,
    id: &str,
    top: f32,
    offset: f32,
    max: f32,
) -> (Option<f32>, Held) {
    let hold = |top, offset| Held {
        id: id.to_owned(),
        top,
        offset,
    };
    let Some(held) = held.filter(|held| held.id == id) else {
        return (None, hold(top, offset));
    };
    let moved = top - held.top;
    if (offset - held.offset).abs() > SLACK || moved.abs() <= SLACK {
        return (None, hold(top, offset));
    }
    let wanted = (offset - moved).clamp(-max.max(0.), 0.);
    if (wanted - offset).abs() <= SLACK {
        return (None, hold(top, offset));
    }
    (Some(wanted), hold(top + (wanted - offset), wanted))
}

/// What a row needs to keep its place.
pub(crate) struct Anchoring {
    pub(crate) id: String,
    pub(crate) anchor: Anchor,
    pub(crate) handle: ScrollHandle,
    /// The row holds the keyboard: it is the one being set, wherever the pointer is. Otherwise it is
    /// while the pointer is on it.
    pub(crate) focused: bool,
}

/// `row`, which keeps its place while it is being set.
pub(crate) fn anchored_row(row: Stateful<Div>, anchoring: Anchoring) -> Stateful<Div> {
    let Anchoring {
        id,
        anchor,
        handle,
        focused,
    } = anchoring;
    // Painted with the row: only then is its place known.
    let probe = canvas(
        move |at, window, _| {
            if !focused && !at.contains(&window.mouse_position()) {
                return;
            }
            let viewport = handle.bounds();
            let offset = handle.offset();
            let top = f32::from(at.origin.y - viewport.origin.y);
            let max = f32::from(handle.max_offset().height);
            let held = anchor.borrow().clone();
            let (wanted, hold) = settle(held.as_ref(), &id, top, f32::from(offset.y), max);
            *anchor.borrow_mut() = Some(hold);
            if let Some(wanted) = wanted {
                handle.set_offset(point(offset.x, px(wanted)));
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    row.relative().child(probe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_pushed_down_while_the_page_did_not_scroll_is_put_back() {
        let (none, held) = settle(None, "radius", 440., -300., 900.);
        assert_eq!(none, None, "first paint: nothing to compare with");
        // Three rows of 45 px came above it.
        let (wanted, after) = settle(Some(&held), "radius", 575., -300., 1035.);
        assert_eq!(wanted, Some(-435.));
        assert_eq!((after.top, after.offset), (440., -435.));
        // Settled: the next paint finds it where it was.
        assert_eq!(settle(Some(&after), "radius", 440., -435., 1035.).0, None);
        // They go again: the row comes back up, and so does the scroll.
        let (wanted, _) = settle(Some(&after), "radius", 305., -435., 900.);
        assert_eq!(wanted, Some(-300.));
    }

    #[test]
    fn a_scroll_of_the_page_is_left_alone() {
        let (_, held) = settle(None, "radius", 440., -300., 900.);
        let (wanted, after) = settle(Some(&held), "radius", 340., -400., 900.);
        assert_eq!(wanted, None);
        assert_eq!((after.top, after.offset), (340., -400.));
        // Another row takes the pointer: it is held from where it stands.
        assert_eq!(settle(Some(&after), "padding", 295., -400., 900.).0, None);
    }

    #[test]
    fn a_scroll_at_its_end_takes_back_what_it_can_once() {
        let (_, held) = settle(None, "radius", 200., -40., 40.);
        // Rows went above it, and the page cannot scroll up past its top.
        let (wanted, after) = settle(Some(&held), "radius", 110., -40., 0.);
        assert_eq!(wanted, Some(0.));
        assert_eq!((after.top, after.offset), (150., 0.));
        assert_eq!(settle(Some(&after), "radius", 150., 0., 0.).0, None);
    }
}
