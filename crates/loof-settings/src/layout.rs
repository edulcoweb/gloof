//! The size of the Settings window and the width of its pages. A page
//! follows the window width: its content fills the room up to [`PAGE_MAX_WIDTH`], then stays
//! centered, with equal margins on either side. No page keeps a fixed column that would leave a gap
//! to the right of a wide window.
//!
//! The window opens at [`opening_size`], which adds up named figures instead of repeating a number
//! (a window 900 by 644 for a page that Home fills exactly); it never reads the screens. The
//! libraries are a column of rows.

use gpui::{Div, IntoElement, ParentElement, Styled, div, px};
use loof_gpui_kit::tokens::Tokens;

use crate::home::{LIST_HEAD, NOTE_ROOM, PAGE_GAP, ROW_HEIGHT};
use crate::nav_mode::SIDEBAR_WIDTH;
use crate::section::{PAGE_BOTTOM, PAGE_TOP};

/// Maximum width of a page, inner margins included. Beyond it the label / control rows would become
/// too long for the eye to follow, and the page centers. The opening size (900 px, sidebar
/// included) is below it.
pub const PAGE_MAX_WIDTH: f32 = 960.;

/// The natural line of a row of the Library (636 px measured, and the margin of a long name): the
/// list opens at this width, and goes narrow below it.
pub const LIBRARY_LINE: f32 = 660.;

/// The plan of Home at the opening size: a map of 200 px in its frame (2 x 20 px of inset and
/// border). On a column of 660 two screens of aspect 3.1 make a map of 620 by 200, which fills the
/// column: it is the first height at which the plan loses nothing.
pub const OPENING_MAP_HEIGHT: f32 = 240.;
/// The rows of cards that the opening height keeps under the plan: two, so that the window stays
/// 900 by 644. The four cards take one row on four columns (two on a narrow column) and the plan
/// takes the other: 290 px instead of 240, with no empty space. A fifth card would need
/// the second row on four columns.
pub const HOME_RESERVED_ROWS: f32 = 2.;

/// The minimum size of the page, sidebar out: Carve's width, so that what fits in Carve fits here,
/// and the height of about ten rows under a header and a foot on a 1366 x 768 screen at 125 %.
pub const MIN_PAGE_SIZE: (f32, f32) = (520., 480.);

/// The size of the client area at which Settings opens, in logical pixels.
///
/// Width: the sidebar, the two gutters of the page and the line of the Library. Height: the natural
/// height of Home, from the header to the foot: the margins of the page, the row of the status, the
/// plan with its note, the title of the list and two of its rows. `fit_height` still brings the
/// height down on a screen too short for it.
pub fn opening_size(t: &Tokens) -> (f32, f32) {
    let width = SIDEBAR_WIDTH + 2. * t.spacing.page_padding + LIBRARY_LINE;
    let height = t.spacing.header_height
        + PAGE_TOP
        + ROW_HEIGHT
        + PAGE_GAP
        + OPENING_MAP_HEIGHT
        + NOTE_ROOM
        + PAGE_GAP
        + LIST_HEAD
        + HOME_RESERVED_ROWS * ROW_HEIGHT
        + PAGE_BOTTOM
        + crate::footer::footer_height(t);
    (width, height)
}

/// A preview and its words on one line: the one rule of every view that draws a picture beside what
/// it says (the showcase of the page `Theme`, the desktop of `Change Theme`). The picture is an
/// illustration, the words and their controls are the content: where the room does not hold both at
/// their least width, the view leaves the picture out, or puts it under, and the words take the
/// line. A view never crops either of them to keep them side by side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beside {
    /// The width of the preview, which does not shrink.
    pub preview: f32,
    /// The least width of what stands beside it: under it, words wrap badly or controls are cut.
    pub words: f32,
    /// The space between the two.
    pub gap: f32,
}

impl Beside {
    /// The least room that holds the preview and its words side by side.
    pub const fn least(self) -> f32 {
        self.preview + self.gap + self.words
    }

    /// Does `room`, the width the view gives the two (its own padding and border out), hold them
    /// side by side?
    pub fn fits(self, room: f32) -> bool {
        room >= self.least()
    }
}

/// The width a page gives its content: the page (`header_width().min(PAGE_MAX_WIDTH)` in the full
/// window, the width of the window in the compact form) less its padding on each side.
pub fn content_room(page: f32, t: &Tokens) -> f32 {
    (page - 2. * t.spacing.page_padding).max(0.)
}

/// The height the scrolling body of a dialog may take in a window `viewport` px high, once the card
/// around it (`card_chrome`: padding, title, description, actions) and a margin above and below are
/// out. A body that is longer scrolls instead of pushing the card out of the window (the window is
/// 480 px high at the least).
pub fn dialog_body_max(viewport: f32, card_chrome: f32) -> f32 {
    (viewport - card_chrome).max(DIALOG_BODY_MIN)
}

/// A dialog body keeps at least this much, whatever the window.
const DIALOG_BODY_MIN: f32 = 120.;

/// `inner` takes all the available width up to [`PAGE_MAX_WIDTH`], centered beyond. The
/// rendered container takes the full width of its parent.
pub fn centered<E: IntoElement + Styled>(inner: E) -> Div {
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(inner.flex_1().min_w_0().max_w(px(PAGE_MAX_WIDTH)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width a centered page takes in `available` px, and the margin left on each
    /// side: what `centered` asks of the layout.
    fn column(available: f32) -> (f32, f32) {
        let width = available.clamp(0., PAGE_MAX_WIDTH);
        (width, (available - width).max(0.) / 2.)
    }

    /// The one rule of a preview beside its words: side by side from the sum of the two and their
    /// gap, not a pixel under.
    #[test]
    fn a_preview_stands_beside_its_words_only_where_both_fit() {
        let pair = Beside {
            preview: 300.,
            words: 240.,
            gap: 12.,
        };
        assert_eq!(pair.least(), 552.);
        assert!(pair.fits(552.));
        assert!(!pair.fits(551.));
        // The content of the compact form (a 486 px window): the words alone.
        let t = Tokens::fallback();
        let compact = content_room(486., &t);
        assert_eq!(compact, 486. - 2. * t.spacing.page_padding);
        assert!(!pair.fits(compact));
        // The page at its widest: both.
        assert!(pair.fits(content_room(PAGE_MAX_WIDTH, &t)));
        assert_eq!(content_room(10., &t), 0.);
    }

    #[test]
    fn a_page_fills_the_window_then_centres_itself() {
        assert_eq!(PAGE_MAX_WIDTH, 960.);
        // Opening size: all the space, no margin.
        assert_eq!(column(716.), (716., 0.));
        assert_eq!(column(960.), (960., 0.));
        // Wide window: the page stops at its bound, the rest is shared equally.
        assert_eq!(column(1_200.), (PAGE_MAX_WIDTH, 120.));
        assert_eq!(column(1_736.), (PAGE_MAX_WIDTH, 388.));
    }

    #[test]
    fn the_window_opens_at_900_by_644_by_adding_up_named_figures() {
        let t = Tokens::fallback();
        // Width: the sidebar, 2 gutters and the line of the Library.
        assert_eq!(
            (SIDEBAR_WIDTH, t.spacing.page_padding, LIBRARY_LINE),
            (184., 28., 660.)
        );
        // Height, term by term: header 62, top 20, status 50, gap 16, plan 240, note 26, gap 16,
        // title 32, two rows 100, bottom 20, foot 62.
        let terms = [
            t.spacing.header_height,
            PAGE_TOP,
            ROW_HEIGHT,
            PAGE_GAP,
            OPENING_MAP_HEIGHT,
            NOTE_ROOM,
            PAGE_GAP,
            LIST_HEAD,
            HOME_RESERVED_ROWS * ROW_HEIGHT,
            PAGE_BOTTOM,
            crate::footer::footer_height(&t),
        ];
        assert_eq!(
            terms,
            [62., 20., 50., 16., 240., 26., 16., 32., 100., 20., 62.]
        );
        assert_eq!(terms.iter().sum::<f32>(), 644.);
        assert_eq!(opening_size(&t), (900., 644.));
    }

    #[test]
    fn the_opening_size_is_above_the_minimum_and_the_page_fits_its_bound() {
        let t = Tokens::fallback();
        let (width, height) = opening_size(&t);
        assert!(width >= crate::nav_mode::min_width());
        assert!(height >= MIN_PAGE_SIZE.1);
        assert!(width - SIDEBAR_WIDTH <= PAGE_MAX_WIDTH);
    }

    #[test]
    fn a_dialog_body_scrolls_rather_than_leave_the_window() {
        assert_eq!(dialog_body_max(480., 260.), 220.);
        assert_eq!(dialog_body_max(644., 260.), 384.);
        assert_eq!(dialog_body_max(100., 260.), DIALOG_BODY_MIN);
    }

    #[test]
    fn the_minimum_is_704_by_480_with_the_sidebar() {
        assert_eq!(MIN_PAGE_SIZE, (520., 480.));
        assert_eq!(crate::MIN_SIZE, MIN_PAGE_SIZE);
        assert_eq!(crate::nav_mode::min_width(), 704.);
    }
}
