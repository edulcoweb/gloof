//! One line of text that ends with `…` where it does not fit.
//!
//! GPUI's `truncate()` (overflow hidden, no wrap, ellipsis) draws the ellipsis only when the text is
//! **first** measured with a definite width. A text node caches its measure, and with `nowrap` the
//! cache ignores the width it was measured at: in a flex row, taffy first asks for the intrinsic
//! size (an unbounded width), the full text is shaped and cached, and the later pass that knows
//! the real width gets the cached size back, so the box is clipped (`overflow_hidden`) but no
//! `…` is drawn. Which rows suffer depends on how taffy sizes them, so `truncate()` looks right in
//! some places and clipped in others.
//!
//! [`Ellipsis::ellipsis`] asks for the same thing differently: the text wraps (`normal`) but is
//! clamped to one line, which makes the cache depend on the width, and the text is cut with an
//! ellipsis to the width it is given. Use it on the element that holds the text, which has to be
//! able to shrink (`min_w_0()` in a flex row, `flex_1()` or a width in a flex column).

use gpui::Styled;

/// A line of text cut with `…` when its box is narrower than it.
pub trait Ellipsis: Styled + Sized {
    /// One line, cut with an ellipsis, in place of `truncate()`.
    fn ellipsis(self) -> Self {
        self.overflow_hidden()
            .whitespace_normal()
            .text_ellipsis()
            .line_clamp(1)
    }
}

impl<T: Styled> Ellipsis for T {}
