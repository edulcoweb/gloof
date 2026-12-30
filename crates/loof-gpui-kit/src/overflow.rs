//! Overflow of a row of elements (tabs) onto **a single line**: what does not fit in
//! the width goes into an overflow selector ("+3 ▾"). The computation is pure (widths as
//! input, indexes as output): it is tested without a window, and the caller measures the widths
//! (shaped text, or boxes measured at the previous frame) and redoes the computation when the
//! available width changes.
//!
//! Rules:
//!
//! - everything fits: no selector;
//! - otherwise the selector takes its place ([`Layout::overflow`]) and the elements enter **in
//!   order** as long as they fit (an element too wide is not skipped to fit a smaller one
//!   behind it: the visible order stays the row's);
//! - the pinned element (the active tab) is **always visible**: its width is reserved first,
//!   and it is displayed in its place in the original order. If it was not in the prefix that fits,
//!   it takes the place of the last visible element;
//! - at least the pinned element stays visible even in a width narrower than it.

/// Where each element of the row goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The visible indexes, in original order.
    pub visible: Vec<usize>,
    /// The indexes moved into the selector, in original order.
    pub hidden: Vec<usize>,
}

impl Layout {
    /// An overflow selector is needed.
    pub fn overflow(&self) -> bool {
        !self.hidden.is_empty()
    }
}

/// Distributes `widths` (width of each element) into `available`.
///
/// - `gap`: the space between two neighboring elements of the row;
/// - `fixed`: the width of the neighbors that always stay (the gap preceding them included);
/// - `trigger`: the width of the overflow selector (the gap preceding it not included: it is
///   added here);
/// - `pinned`: the index that must stay visible.
pub fn fit(
    widths: &[f32],
    gap: f32,
    available: f32,
    fixed: f32,
    trigger: f32,
    pinned: Option<usize>,
) -> Layout {
    let count = widths.len();
    let pinned = pinned.filter(|&index| index < count);
    // Width of a row of `n` elements (gaps included).
    let row = |picked: &[usize]| -> f32 {
        picked.iter().map(|&i| widths[i]).sum::<f32>() + gap * picked.len().saturating_sub(1) as f32
    };
    let everything: Vec<usize> = (0..count).collect();
    if row(&everything) + fixed <= available {
        return Layout {
            visible: everything,
            hidden: Vec::new(),
        };
    }
    // The selector takes its place: what remains is for the elements.
    let room = available - fixed - trigger - gap;
    let mut visible: Vec<usize> = pinned.into_iter().collect();
    for index in 0..count {
        if Some(index) == pinned {
            continue;
        }
        let mut candidate = visible.clone();
        candidate.push(index);
        if row(&candidate) > room {
            // No skipping: the visible order stays the row's.
            break;
        }
        visible = candidate;
    }
    visible.sort_unstable();
    let hidden = (0..count).filter(|i| !visible.contains(i)).collect();
    Layout { visible, hidden }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_without_a_trigger() {
        let layout = fit(&[100., 100., 100.], 6., 400., 0., 60., None);
        assert_eq!(layout.visible, vec![0, 1, 2]);
        assert!(!layout.overflow());
    }

    #[test]
    fn the_exact_fit_does_not_overflow() {
        // 3 x 100 + 2 gaps = 312, + fixed 88 = 400.
        let layout = fit(&[100., 100., 100.], 6., 400., 88., 60., None);
        assert!(!layout.overflow());
        let layout = fit(&[100., 100., 100.], 6., 399., 88., 60., None);
        assert!(layout.overflow());
    }

    #[test]
    fn what_does_not_fit_goes_to_the_trigger_in_order() {
        // room = 400 - 0 - 60 - 6 = 334 : 3 elements (312) fit, a 4th (418) does not.
        let layout = fit(&[100.; 5], 6., 400., 0., 60., None);
        assert_eq!(layout.visible, vec![0, 1, 2]);
        assert_eq!(layout.hidden, vec![3, 4]);
    }

    #[test]
    fn a_wide_element_stops_the_prefix_even_if_a_smaller_one_would_fit() {
        let layout = fit(&[100., 300., 20.], 6., 300., 0., 40., None);
        assert_eq!(layout.visible, vec![0]);
        assert_eq!(layout.hidden, vec![1, 2]);
    }

    #[test]
    fn the_pinned_element_is_always_visible_and_replaces_the_last() {
        // Same room as above (334 -> 3 elements) ; the pinned 5th takes the 3rd place.
        let layout = fit(&[100.; 6], 6., 400., 0., 60., Some(4));
        assert_eq!(layout.visible, vec![0, 1, 4]);
        assert_eq!(layout.hidden, vec![2, 3, 5]);
    }

    #[test]
    fn the_pinned_element_stays_in_its_place_when_it_is_in_the_prefix() {
        let layout = fit(&[100.; 6], 6., 400., 0., 60., Some(1));
        assert_eq!(layout.visible, vec![0, 1, 2]);
    }

    #[test]
    fn the_pinned_element_stays_even_in_a_room_too_small_for_it() {
        let layout = fit(&[100., 200., 100.], 6., 50., 0., 40., Some(1));
        assert_eq!(layout.visible, vec![1]);
        assert_eq!(layout.hidden, vec![0, 2]);
    }

    #[test]
    fn the_fixed_neighbours_shrink_the_room() {
        let wide = fit(&[100.; 4], 6., 400., 0., 60., None);
        let narrow = fit(&[100.; 4], 6., 400., 120., 60., None);
        assert!(narrow.visible.len() < wide.visible.len());
    }

    #[test]
    fn no_elements_no_overflow() {
        let layout = fit(&[], 6., 10., 50., 40., None);
        assert!(layout.visible.is_empty() && !layout.overflow());
    }

    #[test]
    fn a_pinned_index_out_of_range_is_ignored() {
        let layout = fit(&[100.; 5], 6., 400., 0., 60., Some(9));
        assert_eq!(layout.visible, vec![0, 1, 2]);
    }
}
