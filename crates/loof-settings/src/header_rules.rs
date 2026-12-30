//! What the one header of the window holds: the same
//! editor in two sizes, three bands told apart by their grounds. The rules are here, apart from the
//! drawing (`caption`), so that they are read and tested without a window.
//!
//! ```text
//! [⌕ Search settings  Ctrl K        ] [◎ Select] [⤢ Expand] [x]                     band 1, the compact form
//! [⌕ Search settings  Ctrl K]          [◎ Select] [⤡ Compact] [-][□][x]          band 1, the full window
//! [⌕ [Main dock ×] batt                                               ]          band 1, searching
//! ◈ ‹ main_dock ▾                          Rename  Turn off  Remove  ⋯            band 2, the navigation
//! [All docks | This dock only]  Changes apply to this dock only. The ot…          band 3, the scope
//! ```
//!
//! - **Search**: a field in both forms, the magnifier and `Ctrl K` inside. At rest it is as wide as
//!   the line lets it be, up to the first button. Open, in both forms, the field takes the words and
//!   covers the whole band, so that the tag of the page and the query read in full: the other controls
//!   of band 1 are covered until `Esc` or the focus leaving it closes the search. The results hang
//!   under the band.
//! - **Select** (`Select on desktop`, the feature's name in its tooltip and in sentences): in both
//!   forms, `Done` while it is on. From the full window it folds the window to the compact form for
//!   the time of the designation. When the line runs short, the search shrinks first, down to
//!   [`SEARCH_MIN_WIDTH`]; past it the button keeps its icon alone ([`select_labelled`]).
//! - **The size**: `Expand` in the compact form, unusable while selecting on the desktop; `Compact` in
//!   the full window, only on the page of an object that stands on the desktop (a Bar, a Dock, a placed
//!   module, the Popups): elsewhere there is nothing to stand against, and the button is absent. Both
//!   are buttons like `Select`, their word next to their icon.
//! - The buttons of the window close the line; they are not Tab stops (the system's in the full
//!   window, `Esc` closes the column). The line never wraps.

use crate::frame::Mode;

/// The narrowest the search field gets: below, `Select` gives up its word.
pub(crate) const SEARCH_MIN_WIDTH: f32 = 96.;

/// What the header is drawn from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeaderState {
    pub form: Mode,
    /// The page is that of an object that stands on the desktop: `Compact` has something to stand
    /// against.
    pub anchored: bool,
    /// `Select on desktop` is on.
    pub selecting: bool,
    /// The search is open.
    pub search_open: bool,
}

/// The search of the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Search {
    /// The field at rest: its magnifier, its words and `Ctrl K`. A click opens the search.
    Field,
    /// The same field taking the words, over the whole band: both forms while searching. Tab stays
    /// in it.
    Input,
}

/// The size button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Size {
    /// `Expand`; `enabled` is false while selecting on the desktop.
    Expand { enabled: bool },
    /// `Compact`.
    Compact,
}

impl Size {
    /// The word the button shows next to its icon.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Expand { .. } => "Expand",
            Self::Compact => "Compact",
        }
    }
}

/// A control of the line, in the order it is drawn and reached by Tab. Read by the tests only: the
/// view draws the controls in this order, and Tab follows the order of the elements.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Control {
    Search,
    Select,
    Size,
}

/// The header for `state`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    pub search: Search,
    pub size: Option<Size>,
}

impl Header {
    pub(crate) fn of(state: HeaderState) -> Self {
        let search = if state.search_open {
            Search::Input
        } else {
            Search::Field
        };
        let size = match state.form {
            Mode::Compact => Some(Size::Expand {
                enabled: !state.selecting,
            }),
            // Selecting from the full window folds it: no `Compact` to offer meanwhile.
            Mode::Full => (state.anchored && !state.selecting).then_some(Size::Compact),
        };
        Self { search, size }
    }

    /// The word of the button of `Select on desktop`: `Select`, `Done` while it is on.
    pub(crate) fn select_words(selecting: bool) -> &'static str {
        if selecting { "Done" } else { "Select" }
    }

    /// The search covers band 1: the other controls are not drawn while it is open.
    pub(crate) fn covers_line(&self) -> bool {
        self.search == Search::Input
    }

    /// The controls band 1 shows, left to right: the search alone while it is open.
    #[cfg(test)]
    pub(crate) fn visible(&self) -> Vec<Control> {
        if self.covers_line() {
            return vec![Control::Search];
        }
        let mut shown = vec![Control::Search, Control::Select];
        if self.size.is_some() {
            shown.push(Control::Size);
        }
        shown
    }

    /// The Tab stops of the line, in visual order (left to right). A disabled `Expand` is no stop;
    /// the field that takes the words keeps Tab.
    #[cfg(test)]
    pub(crate) fn tab_order(&self) -> Vec<Control> {
        let mut stops = vec![Control::Search];
        if self.search == Search::Input {
            return stops;
        }
        stops.push(Control::Select);
        if matches!(
            self.size,
            Some(Size::Compact | Size::Expand { enabled: true })
        ) {
            stops.push(Control::Size);
        }
        stops
    }
}

/// What the line holds besides the search field, in logical pixels, `Select` with its word: its padding, its gaps, the buttons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LineRoom {
    /// What the line takes besides the search and `Select`.
    pub rest: f32,
    /// `Select` (or `Done`) with its word.
    pub select_labelled: f32,
}

/// Whether `Select` keeps its word on a line `width` wide: the search shrinks first,
/// down to [`SEARCH_MIN_WIDTH`]; only then does the button keep its icon alone.
pub(crate) fn select_labelled(width: f32, room: LineRoom) -> bool {
    width >= SEARCH_MIN_WIDTH + room.select_labelled + room.rest
}

/// What `Esc` closes first, among what the header opened. The rule as the tests state it: the key
/// handlers of the search and of `Select on desktop` each take `Esc` in this order, they do not call
/// [`escape`].
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Escape {
    /// The search closes (and the results with it); nothing else.
    Search,
    /// `Select on desktop` ends (a Place it started ends first: the gesture's own rule); the form the
    /// window had comes back.
    Select,
    /// Nothing of the header: what `Esc` did before (the sheets of the page, one step up, leaving).
    Page,
}

/// The precedence of `Esc`: the search open, then `Select on desktop`, then the page.
#[cfg(test)]
pub(crate) fn escape(state: HeaderState) -> Escape {
    if state.search_open {
        Escape::Search
    } else if state.selecting {
        Escape::Select
    } else {
        Escape::Page
    }
}

/// The form `Done` (or `Esc`) gives back when `Select on desktop` ends: the full window when it was
/// started there and nothing was designated; after a designation the page of the object stays in the
/// compact form, against it.
pub(crate) fn form_after_select(started_in: Mode, designated: bool) -> Mode {
    if designated {
        Mode::Compact
    } else {
        started_in
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(form: Mode) -> HeaderState {
        HeaderState {
            form,
            anchored: false,
            selecting: false,
            search_open: false,
        }
    }

    #[test]
    fn both_forms_have_the_search_field_select_and_their_size() {
        let compact = Header::of(state(Mode::Compact));
        assert_eq!(compact.search, Search::Field);
        assert_eq!(compact.size, Some(Size::Expand { enabled: true }));
        assert_eq!(compact.size.map(Size::words), Some("Expand"));
        // Expand is offered on any page of the compact form, anchored or not.
        let anchored = Header::of(HeaderState {
            anchored: true,
            ..state(Mode::Compact)
        });
        assert_eq!(anchored.size, compact.size);
        let full = Header::of(state(Mode::Full));
        assert_eq!(full.search, Search::Field);
    }

    #[test]
    fn the_full_window_offers_compact_only_on_the_page_of_an_object_of_the_desktop() {
        let home = Header::of(state(Mode::Full));
        assert_eq!(home.size, None);
        let dock = Header::of(HeaderState {
            anchored: true,
            ..state(Mode::Full)
        });
        assert_eq!(dock.size, Some(Size::Compact));
        assert_eq!(dock.size.map(Size::words), Some("Compact"));
    }

    #[test]
    fn the_search_in_use_covers_the_band_in_both_forms() {
        for form in [Mode::Compact, Mode::Full] {
            let open = HeaderState {
                search_open: true,
                anchored: true,
                ..state(form)
            };
            let header = Header::of(open);
            assert_eq!(header.search, Search::Input, "{form:?}");
            assert!(header.covers_line());
            // Select, the size and the buttons of the window are covered while it is in use.
            assert_eq!(header.visible(), [Control::Search]);
            assert_eq!(header.tab_order(), [Control::Search]);
            // Closed (`Esc`, the focus leaving it), they are back.
            let closed = Header::of(HeaderState {
                search_open: false,
                ..open
            });
            assert!(!closed.covers_line());
            assert_eq!(
                closed.visible(),
                [Control::Search, Control::Select, Control::Size]
            );
        }
    }

    #[test]
    fn selecting_says_done_and_holds_the_size_back() {
        assert_eq!(Header::select_words(false), "Select");
        assert_eq!(Header::select_words(true), "Done");
        let selecting = Header::of(HeaderState {
            selecting: true,
            anchored: true,
            ..state(Mode::Compact)
        });
        assert_eq!(selecting.size, Some(Size::Expand { enabled: false }));
        assert_eq!(selecting.tab_order(), [Control::Search, Control::Select]);
        let full = Header::of(HeaderState {
            selecting: true,
            anchored: true,
            ..state(Mode::Full)
        });
        assert_eq!(full.size, None);
    }

    #[test]
    fn tab_follows_the_line_from_left_to_right() {
        assert_eq!(
            Header::of(state(Mode::Compact)).tab_order(),
            [Control::Search, Control::Select, Control::Size]
        );
        assert_eq!(
            Header::of(state(Mode::Full)).tab_order(),
            [Control::Search, Control::Select]
        );
        let dock = HeaderState {
            anchored: true,
            ..state(Mode::Full)
        };
        assert_eq!(
            Header::of(dock).tab_order(),
            [Control::Search, Control::Select, Control::Size]
        );
    }

    #[test]
    fn the_search_shrinks_before_select_gives_up_its_words() {
        let room = LineRoom {
            rest: 200.,
            select_labelled: 150.,
        };
        let edge = SEARCH_MIN_WIDTH + 150. + 200.;
        assert!(select_labelled(edge, room));
        assert!(select_labelled(edge + 300., room), "the search grows");
        assert!(!select_labelled(edge - 1., room));
    }

    #[test]
    fn escape_closes_the_search_then_ends_select_then_is_the_pages() {
        let all = HeaderState {
            form: Mode::Compact,
            anchored: true,
            selecting: true,
            search_open: true,
        };
        assert_eq!(escape(all), Escape::Search);
        assert_eq!(
            escape(HeaderState {
                search_open: false,
                ..all
            }),
            Escape::Select
        );
        assert_eq!(escape(state(Mode::Full)), Escape::Page);
    }

    #[test]
    fn done_gives_the_full_window_back_unless_something_was_designated() {
        assert_eq!(form_after_select(Mode::Full, false), Mode::Full);
        assert_eq!(form_after_select(Mode::Full, true), Mode::Compact);
        assert_eq!(form_after_select(Mode::Compact, false), Mode::Compact);
        assert_eq!(form_after_select(Mode::Compact, true), Mode::Compact);
    }
}
