//! Virtualized list with uniform-height rows (prerequisite 3).
//!
//! [`VirtualList`] wraps GPUI's `uniform_list`: only the visible rows are built
//! and drawn, whatever the number of rows. Wheel and touchpad are those of
//! `uniform_list` (per-pixel scrolling). The keyboard is that of a Windows list: the list is
//! a Tab stop, a row is selected in it (arrows, Page Up/Down, Home, End) and
//! Enter or Space activate it. A click selects a row.
//!
//! The list does not know a row's content: the caller supplies `render_row(index,
//! selected, …)`, which renders the inside of the row (the list adds the fixed height, the
//! selection background and the click).
//!
//! A row can be left out of the selection ([`VirtualList::with_selectable`]): a group heading
//! drawn as a row of the list, which the arrows, Page Up/Down, Home, End and the click skip.
//!
//! Limit: no interactive scrollbar (a passive indicator follows the position); the kit's general
//! scrolling area is `scroll_area`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Div, EventEmitter, FocusHandle, Focusable, Global, IntoElement,
    KeyBinding, ListState, Pixels, Render, ScrollStrategy, UniformListScrollHandle, Window,
    actions, div, point, prelude::*, px, uniform_list,
};

use crate::focus::{Activate, focus_ring};
use crate::tokens::tokens;

actions!(
    loof_virtual_list,
    [
        SelectPrev,
        SelectNext,
        PageUp,
        PageDown,
        SelectFirst,
        SelectLast
    ]
);

/// Keyboard context of the list. Enter and Space (`Activate`) come from the common context
/// [`ACTIVATABLE_CONTEXT`] that the list also carries: a single binding in the whole kit.
pub const KEY_CONTEXT: &str = "LoofVirtualList";

/// The two identifiers the container carries (`KEY_CONTEXT` then `ACTIVATABLE_CONTEXT`).
const RENDER_CONTEXT: &str = "LoofVirtualList LoofActivatable";

// Look: kit tokens (see `Render`); only the position indicator's dimensions are here.
const THUMB_WIDTH: f32 = 4.;
const THUMB_MIN_HEIGHT: f32 = 24.;

/// Key bindings of the list; to be called once at application startup.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", SelectPrev, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("pageup", PageUp, context),
        KeyBinding::new("pagedown", PageDown, context),
        KeyBinding::new("home", SelectFirst, context),
        KeyBinding::new("end", SelectLast, context),
    ]);
}

/// What the list announces to its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VirtualListEvent {
    /// The selected row changed (keyboard or click).
    Selected(usize),
    /// Enter or Space on the selected row.
    Activated(usize),
}

/// Rendering of the inside of a row: index, selected or not.
pub type RenderRow = Rc<dyn Fn(usize, bool, &mut Window, &mut App) -> AnyElement>;

/// Whether a row can be selected; every row when the list has none.
pub type Selectable = Rc<dyn Fn(usize) -> bool>;

pub struct VirtualList {
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    count: usize,
    row_height: Pixels,
    selected: Option<usize>,
    render_row: RenderRow,
    selectable: Option<Selectable>,
    framed: bool,
}

impl EventEmitter<VirtualListEvent> for VirtualList {}

impl Focusable for VirtualList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl VirtualList {
    pub fn new(
        count: usize,
        row_height: Pixels,
        render_row: impl Fn(usize, bool, &mut Window, &mut App) -> AnyElement + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            count,
            row_height,
            selected: None,
            render_row: Rc::new(render_row),
            selectable: None,
            framed: true,
        }
    }

    /// Leaves out of the selection the rows for which `selectable` is false (group headings).
    /// The predicate is asked again at each move, so it may follow rows that change.
    pub fn with_selectable(mut self, selectable: impl Fn(usize) -> bool + 'static) -> Self {
        self.selectable = Some(Rc::new(selectable));
        self
    }

    /// Without its frame (border, rounding, field background): a list that is the page itself
    /// rather than a field in it. The focus ring stays.
    pub fn unframed(mut self) -> Self {
        self.framed = false;
        self
    }

    fn can_select(&self, index: usize) -> bool {
        self.selectable
            .as_ref()
            .is_none_or(|selectable| selectable(index))
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn set_count(&mut self, count: usize, cx: &mut Context<Self>) {
        self.count = count;
        self.selected = self.selected.filter(|&index| index < count);
        cx.notify();
    }

    /// Selects a row and makes it visible, without announcing an event.
    pub fn select(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.selected = index.filter(|&index| index < self.count && self.can_select(index));
        if let Some(index) = self.selected {
            self.scroll.scroll_to_item(index, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// Scrolls to the row `index`, placed at the top; for measurement benches.
    pub fn scroll_to(&mut self, index: usize, cx: &mut Context<Self>) {
        self.scroll
            .scroll_to_item_strict(index.min(self.count.saturating_sub(1)), ScrollStrategy::Top);
        cx.notify();
    }

    /// Scroll position: pixels between the top of the content and the top of the window.
    pub fn scroll_top(&self) -> Pixels {
        -self.scroll.0.borrow().base_handle.offset().y
    }

    /// Greatest scroll position; zero before the first draw.
    pub fn max_scroll_top(&self) -> Pixels {
        let viewport = self
            .scroll
            .0
            .borrow()
            .last_item_size
            .map_or(Pixels::ZERO, |size| size.item.height);
        (self.row_height * self.count - viewport).max(Pixels::ZERO)
    }

    /// Scrolls to the given position, clamped to the content; for measurement benches, which replay
    /// a wheel gesture without going through the mouse.
    pub fn set_scroll_top(&mut self, top: Pixels, cx: &mut Context<Self>) {
        let top = top.max(Pixels::ZERO).min(self.max_scroll_top());
        self.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(Pixels::ZERO, -top));
        cx.notify();
    }

    /// Rows that the list's window shows in full.
    fn page_size(&self) -> usize {
        let viewport = self
            .scroll
            .0
            .borrow()
            .last_item_size
            .map_or(Pixels::ZERO, |size| size.item.height);
        ((viewport / self.row_height).floor() as usize).max(1)
    }

    /// Range of the rows visible at the last draw; empty before the first.
    pub fn visible_range(&self) -> Range<usize> {
        let state = self.scroll.0.borrow();
        let Some(size) = state.last_item_size else {
            return 0..0;
        };
        let top = -state.base_handle.offset().y;
        let first = (top / self.row_height).floor().max(0.) as usize;
        let last = (((top + size.item.height) / self.row_height).ceil() as usize).min(self.count);
        first.min(last)..last
    }

    /// Moves the selection to `target`, or to the nearest selectable row from it, first in the
    /// direction of the move (`forward`), then back.
    fn move_selection(&mut self, target: Option<usize>, forward: bool, cx: &mut Context<Self>) {
        let target = target.and_then(|target| {
            nav::settle(target, self.count, forward, |index| self.can_select(index))
        });
        let Some(target) = target else { return };
        if self.selected != Some(target) {
            self.selected = Some(target);
            cx.emit(VirtualListEvent::Selected(target));
        }
        self.scroll.scroll_to_item(target, ScrollStrategy::Top);
        cx.notify();
    }

    fn select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(nav::step(self.selected, self.count, -1), false, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(nav::step(self.selected, self.count, 1), true, cx);
    }

    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_size() as isize;
        self.move_selection(nav::step(self.selected, self.count, -page), false, cx);
    }

    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_size() as isize;
        self.move_selection(nav::step(self.selected, self.count, page), true, cx);
    }

    fn select_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(nav::first(self.count), true, cx);
    }

    fn select_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(nav::last(self.count), false, cx);
    }

    fn activate(&mut self, _: &Activate, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected {
            cx.emit(VirtualListEvent::Activated(index));
        }
    }

    /// Position indicator, passive: a line that reflects the visible window.
    fn thumb(&self, color: gpui::Hsla) -> Option<impl IntoElement + use<>> {
        let state = self.scroll.0.borrow();
        let size = state.last_item_size?;
        let content = size.contents.height;
        let viewport = size.item.height;
        if content <= viewport || viewport <= Pixels::ZERO {
            return None;
        }
        let height = (viewport * (viewport / content)).max(px(THUMB_MIN_HEIGHT));
        let travel = viewport - height;
        let progress = (-state.base_handle.offset().y / (content - viewport)).clamp(0., 1.);
        Some(
            div()
                .absolute()
                .right(px(2.))
                .top(travel * progress)
                .w(px(THUMB_WIDTH))
                .h(height)
                .rounded_full()
                .bg(color),
        )
    }
}

impl Render for VirtualList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let row_height = self.row_height;
        let list = uniform_list(
            "loof-virtual-list",
            self.count,
            cx.processor(move |this, range: Range<usize>, window, cx| {
                range
                    .map(|index| this.row(index, row_height, window, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.scroll.clone())
        .size_full();

        let container = div()
            .id(("loof-virtual-list", cx.entity_id()))
            .key_context(RENDER_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::activate))
            .relative()
            .size_full()
            .overflow_hidden()
            .when(self.framed, |frame| {
                frame
                    .rounded(px(t.radii.sm))
                    .border_1()
                    .border_color(t.colors.border_subtle)
                    .bg(t.colors.field_bg)
            });
        focus_ring(container, &t)
            .child(list)
            .children(self.thumb(t.colors.border))
    }
}

impl VirtualList {
    fn row(
        &self,
        index: usize,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected == Some(index);
        let selected_bg = tokens(cx).colors.control_bg_selected;
        let content = (self.render_row)(index, selected, window, cx);
        let selectable = self.can_select(index);
        div()
            .id(("row", index))
            .w_full()
            .h(height)
            .when(selected, |row| row.bg(selected_bg))
            .when(selectable, |row| {
                row.on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle);
                    this.move_selection(Some(index), true, cx);
                }))
            })
            .child(content)
            .into_any_element()
    }
}

// -- Tab in a list of variable-height rows (`gpui::list`) --------------------------------------------

/// Direction of a Tab step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabDirection {
    /// Tab.
    Forward,
    /// Shift+Tab.
    Backward,
}

/// The pure logic of a virtualized list's Tab order, without GPUI: tested on its own.
///
/// `gpui::list` only paints the rows touching the window: only those have Tab stops, so the Tab tour
/// "stopped" at the window's edge (and varied from 46 to 54 stops depending on the scroll). The tour
/// is now the rows' own, in order: at the window's edge, Tab scrolls a page and carries on with the
/// rows that just appeared.
pub mod tab_order {
    use super::{RangeInclusive, TabDirection};

    /// Painted rows: from `first` (the first one, possibly cut off at the top) to the last one whose
    /// top is above the window's bottom. `bounds(ix)` gives `(top, bottom)` of row `ix` in the
    /// window's coordinates, `None` if it has not been measured.
    pub fn rendered_rows(
        first: usize,
        count: usize,
        view_bottom: f32,
        bounds: impl Fn(usize) -> Option<(f32, f32)>,
    ) -> Option<RangeInclusive<usize>> {
        let mut last = None;
        for ix in first..count {
            match bounds(ix) {
                Some((top, _)) if top < view_bottom => last = Some(ix),
                _ => break,
            }
        }
        last.map(|last| first..=last)
    }

    /// The last row already toured when Tab leaves the painted rows in `direction`; `None` when there
    /// is no row beyond (the list is at its end: Tab leaves the list).
    pub fn frontier(
        direction: TabDirection,
        rendered: &RangeInclusive<usize>,
        count: usize,
    ) -> Option<usize> {
        match direction {
            TabDirection::Forward => (*rendered.end() + 1 < count).then_some(*rendered.end()),
            TabDirection::Backward => (*rendered.start() > 0).then_some(*rendered.start()),
        }
    }

    /// How far to scroll (positive: down) to reach the next or previous page. A whole page: the next
    /// window touches the previous one with no gap, so no row is skipped.
    pub fn page_scroll(direction: TabDirection, view_height: f32) -> f32 {
        let page = view_height.max(1.);
        match direction {
            TabDirection::Forward => page,
            TabDirection::Backward => -page,
        }
    }

    /// Is this stop already behind the focus? After scrolling, the window partly finds the earlier
    /// rows again (or, at the very bottom, the list settles and shows some again): their stops are
    /// skipped. An unknown row (focus outside the list) is never skipped.
    pub fn already_toured(direction: TabDirection, frontier: usize, row: Option<usize>) -> bool {
        match (direction, row) {
            (_, None) => false,
            (TabDirection::Forward, Some(row)) => row <= frontier,
            (TabDirection::Backward, Some(row)) => row >= frontier,
        }
    }

    /// How far to scroll (positive: down) for a row with the given top and bottom to be whole in the
    /// window. Zero if it already is; a row taller than the window is aligned to the top.
    pub fn reveal_delta(top: f32, bottom: f32, view_top: f32, view_bottom: f32) -> f32 {
        if top < view_top || bottom - top > view_bottom - view_top {
            top - view_top
        } else if bottom > view_bottom {
            bottom - view_bottom
        } else {
            0.
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use TabDirection::{Backward, Forward};

        /// 30 px rows, the first one cut off by 10 px at the top, in a 100 px window.
        fn thirty(ix: usize) -> Option<(f32, f32)> {
            let top = ix as f32 * 30. - 10.;
            Some((top, top + 30.))
        }

        #[test]
        fn the_rendered_rows_are_those_touching_the_window() {
            // Tops: -10, 20, 50, 80, 110: row 4 starts below the bottom (100).
            assert_eq!(rendered_rows(0, 50, 100., thirty), Some(0..=3));
            assert_eq!(rendered_rows(0, 2, 100., thirty), Some(0..=1));
        }

        #[test]
        fn unmeasured_or_missing_rows_end_the_rendered_range() {
            assert_eq!(rendered_rows(0, 50, 100., |_| None), None);
            assert_eq!(rendered_rows(5, 5, 100., thirty), None);
            let known = |ix| (ix < 2).then(|| thirty(ix).unwrap());
            assert_eq!(rendered_rows(0, 50, 100., known), Some(0..=1));
        }

        #[test]
        fn the_frontier_is_the_last_toured_row_and_vanishes_at_the_ends() {
            assert_eq!(frontier(Forward, &(3..=9), 40), Some(9));
            assert_eq!(frontier(Backward, &(3..=9), 40), Some(3));
            assert_eq!(frontier(Forward, &(30..=39), 40), None);
            assert_eq!(frontier(Backward, &(0..=6), 40), None);
            assert_eq!(frontier(Forward, &(0..=0), 1), None);
        }

        #[test]
        fn a_page_scroll_goes_the_way_of_the_tab_and_never_stands_still() {
            assert_eq!(page_scroll(Forward, 400.), 400.);
            assert_eq!(page_scroll(Backward, 400.), -400.);
            assert_eq!(page_scroll(Forward, 0.), 1.);
        }

        #[test]
        fn rows_behind_the_frontier_are_skipped_in_each_direction() {
            assert!(already_toured(Forward, 9, Some(9)));
            assert!(already_toured(Forward, 9, Some(2)));
            assert!(!already_toured(Forward, 9, Some(10)));
            assert!(already_toured(Backward, 3, Some(3)));
            assert!(already_toured(Backward, 3, Some(8)));
            assert!(!already_toured(Backward, 3, Some(2)));
            assert!(!already_toured(Forward, 9, None));
            assert!(!already_toured(Backward, 3, None));
        }

        /// Replays the tour on a list of `count` rows that each have a stop, in a window of `visible`
        /// rows. Each page is walked in the Tab direction, then the window advances by a page (the list
        /// settles at the ends, so the last page shows some earlier rows again).
        fn tour(count: usize, visible: usize, direction: TabDirection) -> Vec<usize> {
            let max_top = count.saturating_sub(visible);
            let mut top = match direction {
                Forward => 0,
                Backward => max_top,
            };
            let mut frontier_row: Option<usize> = None;
            let mut toured = Vec::new();
            loop {
                let window = top..=(top + visible).min(count) - 1;
                let rows: Vec<usize> = match direction {
                    Forward => window.clone().collect(),
                    Backward => window.clone().rev().collect(),
                };
                for row in rows {
                    let behind = frontier_row
                        .is_some_and(|frontier| already_toured(direction, frontier, Some(row)));
                    if !behind {
                        toured.push(row);
                    }
                }
                let Some(next) = frontier(direction, &window, count) else {
                    return toured;
                };
                frontier_row = Some(next);
                top = match direction {
                    Forward => (top + visible).min(max_top),
                    Backward => top.saturating_sub(visible),
                };
            }
        }

        #[test]
        fn the_tour_visits_every_row_once_in_order_whatever_the_window_height() {
            for count in [1usize, 2, 7, 40, 41] {
                for visible in [1usize, 2, 3, 8, 50] {
                    let forward: Vec<usize> = (0..count).collect();
                    assert_eq!(
                        tour(count, visible, Forward),
                        forward,
                        "Tab, {count} rows, {visible} visible"
                    );
                    let backward: Vec<usize> = (0..count).rev().collect();
                    assert_eq!(
                        tour(count, visible, Backward),
                        backward,
                        "Shift+Tab, {count} rows, {visible} visible"
                    );
                }
            }
        }

        #[test]
        fn revealing_a_row_scrolls_the_least_that_makes_it_whole() {
            // A window from 0 to 100.
            assert_eq!(reveal_delta(20., 50., 0., 100.), 0.);
            assert_eq!(reveal_delta(80., 130., 0., 100.), 30.);
            assert_eq!(reveal_delta(-20., 10., 0., 100.), -20.);
            // Taller than the window: aligned to the top.
            assert_eq!(reveal_delta(40., 240., 0., 100.), 40.);
            assert_eq!(reveal_delta(-40., 240., 0., 100.), -40.);
            // Exactly against the edges: nothing to do.
            assert_eq!(reveal_delta(0., 100., 0., 100.), 0.);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    Start,
    End,
}

/// What the owner of a list does when Tab gives a row the focus (see [`ListTabs::on_reveal`]).
type RevealHook = Rc<dyn Fn(usize, &mut Window, &mut App)>;

struct TabsInner {
    state: ListState,
    /// Zero-size Tab stops before and after the rows: Tab reaches them when it leaves the painted
    /// rows. They are never a resting place (see [`tab_step`]).
    start: FocusHandle,
    end: FocusHandle,
    /// One handle (not a stop) per row, to know which row holds the focus.
    rows: RefCell<HashMap<usize, FocusHandle>>,
    /// Replaces the default reveal (see [`ListTabs::on_reveal`]).
    reveal_hook: RefCell<Option<RevealHook>>,
    /// Incremented on every Tab: cancels a scroll still pending from an earlier press.
    generation: Cell<u64>,
    /// A page is scrolling and the Tab's resumption is scheduled: the direction, and since when.
    pending: Cell<Option<(TabDirection, Instant)>>,
}

/// The Tab order of a `gpui::list` (variable-height rows, Settings' Theme editor).
///
/// Tab and Shift+Tab follow the rows' visual order, whatever the scroll: at the window's edge the
/// focus no longer loops over the painted rows, the list scrolls a page and the focus moves to the
/// row that just appeared. The row that takes the focus is brought whole into the window. The
/// wiring: one [`ListTabs`] per list (created once, kept with the [`ListState`]), [`ListTabs::wrap`]
/// around the `list(..)` element, and [`ListTabs::row`] around each rendered row. The window's root
/// carries [`crate::focus::tab_navigation`], which calls [`tab_step`] on every Tab.
#[derive(Clone)]
pub struct ListTabs(Rc<TabsInner>);

#[derive(Default)]
struct TabsRegistry(Vec<Weak<TabsInner>>);

impl Global for TabsRegistry {}

impl ListTabs {
    pub fn new(state: ListState, cx: &mut App) -> Self {
        let inner = Rc::new(TabsInner {
            state,
            start: cx.focus_handle().tab_stop(true),
            end: cx.focus_handle().tab_stop(true),
            rows: RefCell::default(),
            reveal_hook: RefCell::new(None),
            generation: Cell::new(0),
            pending: Cell::new(None),
        });
        let registry = cx.default_global::<TabsRegistry>();
        registry.0.retain(|tabs| tabs.strong_count() > 0);
        registry.0.push(Rc::downgrade(&inner));
        Self(inner)
    }

    /// The element that carries the list: two invisible Tab stops on either side of `list`. It fills
    /// its parent, like the list it wraps.
    pub fn wrap(&self, list: impl IntoElement) -> Div {
        div()
            .relative()
            .size_full()
            .child(div().absolute().size_0().track_focus(&self.0.start))
            .child(list)
            .child(div().absolute().size_0().track_focus(&self.0.end))
    }

    /// The painted row that holds the focus, if it is in the list.
    pub fn focused_row(&self, window: &Window, cx: &App) -> Option<usize> {
        self.0.focused_row(window, cx)
    }

    /// Does row `ix` hold the focus **itself**, on its own handle rather than on a control inside it?
    /// That is what a press on a spot of the row that no control took leaves: the wrapper of
    /// [`ListTabs::row`] takes the focus on mouse down (GPUI's default for a tracked handle), with no
    /// focus ring, since no look is attached to it.
    pub fn row_holds_focus(&self, ix: usize, window: &Window) -> bool {
        self.0
            .rows
            .borrow()
            .get(&ix)
            .is_some_and(|handle| handle.is_focused(window))
    }

    /// The rows painted at the last paint (the first one possibly cut off at the top, the last one
    /// possibly at the bottom); `None` while the list has measured nothing.
    pub fn painted_rows(&self) -> Option<RangeInclusive<usize>> {
        self.0.rendered().map(|(rows, _)| rows)
    }

    /// Takes over the reveal of the row that Tab gives the focus: `hook(row, window, cx)` replaces
    /// "scroll the least that makes it whole in the window". For a list whose window is partly covered
    /// (a band laid over its top): the owner knows what covers it. The hook runs inside the key
    /// handler, from the window, and must not update an entity the caller may be updating: it notes
    /// the row (the focus change already asks for a paint), the owner scrolls while it builds the list.
    pub fn on_reveal(&self, hook: impl Fn(usize, &mut Window, &mut App) + 'static) {
        *self.0.reveal_hook.borrow_mut() = Some(Rc::new(hook));
    }

    /// The focus is on one of the list's two zero-size stops: a Tab is waiting there for the next
    /// page to paint. For the tests, which let it paint before reading where the focus is.
    pub fn waits_for_a_page(&self, window: &Window) -> bool {
        self.0.start.is_focused(window) || self.0.end.is_focused(window)
    }

    /// A rendered row: the wrapper that tells which row holds the focus.
    pub fn row(&self, ix: usize, row: AnyElement, cx: &App) -> AnyElement {
        let handle = self
            .0
            .rows
            .borrow_mut()
            .entry(ix)
            .or_insert_with(|| cx.focus_handle())
            .clone();
        div()
            .w_full()
            .track_focus(&handle)
            .child(row)
            .into_any_element()
    }
}

impl TabsInner {
    /// Rows painted at the last paint, with the list's window.
    fn rendered(&self) -> Option<(RangeInclusive<usize>, gpui::Bounds<Pixels>)> {
        let view = self.state.viewport_bounds();
        let count = self.state.item_count();
        let first = self.state.logical_scroll_top().item_ix;
        let rows = tab_order::rendered_rows(first, count, f32::from(view.bottom()), |ix| {
            self.state
                .bounds_for_item(ix)
                .map(|b| (f32::from(b.top()), f32::from(b.bottom())))
        })?;
        Some((rows, view))
    }

    /// The painted row that holds the focus.
    fn focused_row(&self, window: &Window, cx: &App) -> Option<usize> {
        let (rows, _) = self.rendered()?;
        let handles = self.rows.borrow();
        rows.into_iter().find(|ix| {
            handles
                .get(ix)
                .is_some_and(|handle| handle.contains_focused(window, cx))
        })
    }

    /// Brings the whole row into the window (or lets the owner's hook do it).
    fn reveal(&self, row: usize, window: &mut Window, cx: &mut App) {
        let hook = self.reveal_hook.borrow().clone();
        if let Some(hook) = hook {
            hook(row, window, cx);
            return;
        }
        let Some(bounds) = self.state.bounds_for_item(row) else {
            return;
        };
        let view = self.state.viewport_bounds();
        let delta = tab_order::reveal_delta(
            f32::from(bounds.top()),
            f32::from(bounds.bottom()),
            f32::from(view.top()),
            f32::from(view.bottom()),
        );
        if delta != 0. {
            self.state.scroll_by(px(delta));
            window.refresh();
        }
    }

    fn sentinel(&self, handle: &FocusHandle) -> Option<Edge> {
        if self.start == *handle {
            Some(Edge::Start)
        } else if self.end == *handle {
            Some(Edge::End)
        } else {
            None
        }
    }
}

fn live_tabs(cx: &App) -> Vec<Rc<TabsInner>> {
    cx.try_global::<TabsRegistry>()
        .map(|registry| registry.0.iter().filter_map(Weak::upgrade).collect())
        .unwrap_or_default()
}

fn step(window: &mut Window, direction: TabDirection) {
    match direction {
        TabDirection::Forward => window.focus_next(),
        TabDirection::Backward => window.focus_prev(),
    }
}

/// A Tab waiting for a page to paint is no longer waited for beyond this delay.
const PAGE_TIMEOUT: Duration = Duration::from_millis(800);

/// A Tab or Shift+Tab step in the window: this is what [`crate::focus::tab_navigation`] does.
///
/// - The focus moves to the next stop. If it is a row's control stop, the row is brought whole into
///   the window.
/// - If it is the zero-size stop the list places before its rows (entered going forward) or after
///   them (entered going backward), it is skipped, towards the first or last painted row.
/// - If it is the opposite edge's stop (Tab used up the painted rows): when the list has more rows,
///   it scrolls a page and the focus resumes, two frames later, on the first row not yet toured;
///   otherwise the focus leaves the list.
///
/// A press in the same direction while the page scrolls (key held down) is absorbed: there is no stop
/// to reach yet, and letting it through would move the focus out of the list.
pub fn tab_step(window: &mut Window, cx: &mut App, direction: TabDirection) {
    let lists = live_tabs(cx);
    if lists.iter().any(|tabs| {
        tabs.pending
            .get()
            .is_some_and(|(pending, since)| pending == direction && since.elapsed() < PAGE_TIMEOUT)
    }) {
        return;
    }
    for tabs in &lists {
        tabs.generation.set(tabs.generation.get() + 1);
        tabs.pending.set(None);
    }
    step(window, direction);
    // Entering forward may land on an empty list, then on the next one: bounded.
    for _ in 0..8 {
        let Some(focused) = window.focused(cx) else {
            return;
        };
        let Some((tabs, edge)) = lists
            .iter()
            .find_map(|tabs| tabs.sentinel(&focused).map(|edge| (tabs, edge)))
        else {
            for tabs in &lists {
                if let Some(row) = tabs.focused_row(window, cx) {
                    tabs.reveal(row, window, cx);
                }
            }
            return;
        };
        let entering = matches!(
            (direction, edge),
            (TabDirection::Forward, Edge::Start) | (TabDirection::Backward, Edge::End)
        );
        if !entering && begin_page(tabs, window, direction) {
            return;
        }
        step(window, direction);
    }
}

/// Scrolls a page and schedules the Tab's resumption; false if there is no row beyond.
fn begin_page(tabs: &Rc<TabsInner>, window: &mut Window, direction: TabDirection) -> bool {
    let Some((rows, view)) = tabs.rendered() else {
        return false;
    };
    let Some(frontier) = tab_order::frontier(direction, &rows, tabs.state.item_count()) else {
        return false;
    };
    tabs.state.scroll_by(px(tab_order::page_scroll(
        direction,
        f32::from(view.size.height),
    )));
    window.refresh();
    let token = tabs.generation.get();
    tabs.pending.set(Some((direction, Instant::now())));
    let tabs = tabs.clone();
    // A first callback runs before the paint that applies the scroll, the second before the next one:
    // only then do the new rows' stops exist.
    window.on_next_frame(move |window, _| {
        window.refresh();
        window.on_next_frame(move |window, cx| {
            resume_page(&tabs, window, cx, direction, frontier, token);
        });
    });
    true
}

fn resume_page(
    tabs: &Rc<TabsInner>,
    window: &mut Window,
    cx: &mut App,
    direction: TabDirection,
    frontier: usize,
    token: u64,
) {
    if tabs.generation.get() != token {
        return;
    }
    tabs.pending.set(None);
    let (waiting, anchor) = match direction {
        TabDirection::Forward => (&tabs.end, &tabs.start),
        TabDirection::Backward => (&tabs.start, &tabs.end),
    };
    if window.focused(cx).as_ref() != Some(waiting) {
        return;
    }
    window.focus(anchor);
    // The page's stops are all in the painted frame: one step per stop, bounded for safety.
    for _ in 0..tabs.state.item_count().max(64) {
        step(window, direction);
        let Some(focused) = window.focused(cx) else {
            return;
        };
        if focused == *waiting {
            // No new stop in this page: the next one, or out of the list.
            if !begin_page(tabs, window, direction) {
                step(window, direction);
            }
            return;
        }
        let row = tabs.focused_row(window, cx);
        if !tab_order::already_toured(direction, frontier, row) {
            if let Some(row) = row {
                tabs.reveal(row, window, cx);
            }
            return;
        }
    }
}

/// Keyboard navigation: pure, without GPUI.
pub mod nav {
    /// Row reached by moving `delta` rows from `selected`, clamped to the list.
    /// Without a selection, the first move down picks the first row and up picks the
    /// last. `None` if the list is empty.
    pub fn step(selected: Option<usize>, count: usize, delta: isize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let last = count - 1;
        match selected {
            None if delta >= 0 => Some(0),
            None => Some(last),
            Some(current) => {
                let target = (current as isize).saturating_add(delta);
                Some(target.clamp(0, last as isize) as usize)
            }
        }
    }

    pub fn first(count: usize) -> Option<usize> {
        (count > 0).then_some(0)
    }

    pub fn last(count: usize) -> Option<usize> {
        count.checked_sub(1)
    }

    /// The selectable row nearest to `target`: `target` itself, else the next one in the
    /// direction of the move (`forward`), else the nearest one the other way. `None` when no row
    /// can be selected.
    pub fn settle(
        target: usize,
        count: usize,
        forward: bool,
        selectable: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        if target >= count {
            return None;
        }
        let after = || (target..count).find(|&index| selectable(index));
        let before = || (0..=target).rev().find(|&index| selectable(index));
        if forward {
            after().or_else(before)
        } else {
            before().or_else(after)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_heading_is_stepped_over_in_the_direction_of_the_move() {
            // Rows 0 and 4 are headings.
            let selectable = |index: usize| index != 0 && index != 4;
            assert_eq!(settle(4, 10, true, selectable), Some(5));
            assert_eq!(settle(4, 10, false, selectable), Some(3));
            // Nothing above the first heading: the move lands on the row under it.
            assert_eq!(settle(0, 10, false, selectable), Some(1));
            assert_eq!(settle(0, 10, true, selectable), Some(1));
            assert_eq!(settle(7, 10, true, selectable), Some(7));
        }

        #[test]
        fn a_list_of_headings_alone_selects_nothing() {
            assert_eq!(settle(0, 3, true, |_| false), None);
            assert_eq!(settle(5, 3, true, |_| true), None);
        }

        #[test]
        fn an_empty_list_selects_nothing() {
            assert_eq!(step(None, 0, 1), None);
            assert_eq!(step(Some(0), 0, -1), None);
            assert_eq!(first(0), None);
            assert_eq!(last(0), None);
        }

        #[test]
        fn arrows_move_by_one_and_stop_at_the_ends() {
            assert_eq!(step(Some(5), 10, 1), Some(6));
            assert_eq!(step(Some(5), 10, -1), Some(4));
            assert_eq!(step(Some(9), 10, 1), Some(9));
            assert_eq!(step(Some(0), 10, -1), Some(0));
        }

        #[test]
        fn the_first_move_without_selection_picks_an_end() {
            assert_eq!(step(None, 10, 1), Some(0));
            assert_eq!(step(None, 10, -1), Some(9));
            assert_eq!(step(None, 10, 7), Some(0));
        }

        #[test]
        fn pages_jump_by_the_visible_row_count_and_clamp() {
            assert_eq!(step(Some(50), 400, 12), Some(62));
            assert_eq!(step(Some(50), 400, -12), Some(38));
            assert_eq!(step(Some(395), 400, 12), Some(399));
            assert_eq!(step(Some(3), 400, -12), Some(0));
            assert_eq!(step(Some(3), 400, isize::MAX), Some(399));
            assert_eq!(first(400), Some(0));
            assert_eq!(last(400), Some(399));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus::ACTIVATABLE_CONTEXT;

    #[test]
    fn the_container_carries_both_key_contexts() {
        let identifiers: Vec<&str> = RENDER_CONTEXT.split_whitespace().collect();
        assert_eq!(identifiers, [KEY_CONTEXT, ACTIVATABLE_CONTEXT]);
    }
}
