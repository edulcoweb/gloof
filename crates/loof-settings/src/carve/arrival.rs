//! The arrival signal of `Open in…`: the row the action leads to is opened, brought into
//! view, and signalled so that the eye finds it.
//!
//! ```text
//! │▒ Window counter            [Dots]      two amber pulses of the row, over 1.4 s,
//! │                                         then a thin amber rule on its left: it stays until the
//!                                           pointer or the keyboard goes to another row
//! ```
//!
//! With reduced animations a fixed amber background replaces the pulses; the rule is the same.
//!
//! What is kept is page state ([`Arrival`], in [`PageUi`](super::options::page)): the key of the row (the
//! key of a configuration option, or of a Theme setting) and the object whose page it is. The row of
//! that key, on that page, asks for its signal when it is drawn ([`Shell::page_arrival_of`]) and wraps
//! itself in it ([`arrived_row`]): the configuration rows of `options/rows.rs` and the Theme rows of
//! `look/row_view.rs` alike. The row is the only one that knows where it stands, so it also does what
//! needs its place: it scrolls the page to itself at its first paint, and it tells where it is so that
//! the pointer can leave it.
//!
//! The signal goes when the pointer, once on the row, moves out of it ([`Shell::page_arrival_pointer`]),
//! at a press anywhere else ([`Shell::page_arrival_press`]), when the keyboard goes to anything else
//! than the row ([`Shell::page_arrival_observe`]), or with the page. The pointer is where the action
//! was clicked, away from the row, and the keyboard is given back to what had it when the bubble of the
//! action closes: neither counts as leaving the row, so the pulses are always seen ([`Arrival::settled`]).

use std::cell::Cell;
use std::f32::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, Context, Div, FocusHandle, InteractiveElement,
    IntoElement, Pixels, Point, ScrollHandle, SharedString, Stateful, Window, canvas, div, point,
    prelude::*, px,
};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::object_page::Section;

use crate::app::Shell;

/// Two pulses, over this long.
const PULSE_MS: u64 = 1_400;
/// How far left of the row its rule stands, in px, and how much of the amber it shows.
pub(crate) const RULE_OUTSET: f32 = 8.;
const RULE_OPACITY: f32 = 0.55;
/// Where the row lands from the top of the view, in px: a little under the edge, with what comes
/// before it still in sight.
const LANDING: f32 = 120.;
/// How many paints scroll the page to the row: the first one lays the section out, the second one
/// corrects the offset against the layout it made.
const SCROLL_PAINTS: u8 = 2;

/// The row the last `Open in…` led to.
#[derive(Clone, Debug)]
pub(crate) struct Arrival {
    /// The object whose page it is: another page has no signal.
    object: Object,
    /// The key of the row (`window_counter`, or a Theme key).
    key: String,
    /// Another arrival on the same row starts its pulses again.
    generation: u64,
    /// The row of a configuration page takes it: the keyboard in the row is not leaving it.
    focus: FocusHandle,
    /// Where the row was painted last; empty until it is.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The paints that still scroll the page to the row.
    scroll: Rc<Cell<u8>>,
    /// The keyboard is in the row of the Theme, which has its own focus handle: the row says so.
    theme_within: Rc<Cell<bool>>,
    /// What had the keyboard when the page was first drawn; a change to anything else leaves the row.
    baseline: Option<Option<FocusHandle>>,
    /// When the action led here: nothing leaves the row before its pulses are over.
    since: Instant,
    /// The pointer was on the row: from then on, moving out of it leaves it.
    entered: bool,
    /// The part of `Appearance` that holds the row is still to be unfolded.
    unfold: bool,
}

impl Arrival {
    /// The pulses are over: the keyboard and a press may now leave the row.
    fn settled(&self) -> bool {
        self.since.elapsed() >= Duration::from_millis(PULSE_MS)
    }
}

/// What a row needs to draw its arrival.
#[derive(Clone)]
pub(crate) struct Arrived {
    generation: u64,
    focus: Option<FocusHandle>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    scroll: Rc<Cell<u8>>,
    theme_within: Rc<Cell<bool>>,
    handle: ScrollHandle,
    reduced: bool,
}

impl Arrived {
    /// A row of the Theme says whether the keyboard is in it.
    pub(crate) fn set_within(&self, within: bool) {
        self.theme_within.set(within);
    }
}

/// How much of the amber the row shows `delta` (0 to 1) through its two pulses: 0 at the start, at
/// the middle and at the end, 1 at a quarter and at three quarters.
pub(crate) fn pulse(delta: f32) -> f32 {
    0.5 - 0.5 * (delta * 4. * PI).cos()
}

/// The pointer is out of the row that was painted at `bounds` (nothing was painted yet: it is not).
pub(crate) fn pointer_left(bounds: Bounds<Pixels>, at: Point<Pixels>) -> bool {
    bounds.size.width > px(0.) && !bounds.contains(&at)
}

/// The row of an arrival, dressed: the amber pulses (or the fixed background), the rule on its left,
/// its place told to the page, and the scroll to it. `row` is the row's own element.
pub(crate) fn arrived_row(row: Stateful<Div>, arrived: Option<Arrived>, t: &Tokens) -> AnyElement {
    let Some(arrived) = arrived else {
        return row.into_any_element();
    };
    let warn = t.colors.warn;
    let (bounds, scroll, handle) = (
        arrived.bounds.clone(),
        arrived.scroll.clone(),
        arrived.handle.clone(),
    );
    // Painted with the row: its bounds, and the scroll to it.
    let probe = canvas(
        move |at, window, _| {
            bounds.set(at);
            if scroll.get() > 0 {
                scroll.set(scroll.get() - 1);
                let viewport = handle.bounds();
                let offset = handle.offset();
                let max = handle.max_offset();
                let wanted = (offset.y - (at.origin.y - viewport.origin.y) + px(LANDING))
                    .min(px(0.))
                    .max(-max.height);
                handle.set_offset(point(offset.x, wanted));
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let rule = div()
        .absolute()
        .top_0()
        .bottom_0()
        // Clear of the mark of the row, and quieter than it.
        .left(px(-RULE_OUTSET))
        .w(px(2.))
        .bg(warn.opacity(RULE_OPACITY));
    let row = row
        .relative()
        .when_some(arrived.focus.as_ref(), |row, focus| row.track_focus(focus))
        .child(probe)
        .child(rule);
    if arrived.reduced {
        return row.bg(warn.opacity(0.14)).into_any_element();
    }
    row.with_animation(
        SharedString::from(format!("page-arrived-{}", arrived.generation)),
        Animation::new(Duration::from_millis(PULSE_MS)),
        move |row, delta| row.bg(warn.opacity(0.22 * pulse(delta))),
    )
    .into_any_element()
}

/// The key an arrival on the head of `section` carries: a link that leads to a section as a
/// whole, not to one of its rows.
pub(crate) fn section_arrival_key(section: &Section) -> String {
    format!("section:{}", section.key())
}

impl Shell {
    /// `Open in…` led to the row `key` of the page of `object`: its section opens (and the part of the
    /// module type that holds it), and the row signals itself when it is drawn. The caller moves the
    /// selection there.
    pub(crate) fn page_arrive(
        &mut self,
        object: &Object,
        section: Option<&Section>,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(section) = section {
            self.page_open_section(object, section);
        }
        // The row the link was followed from is a place of the history.
        self.history.link_followed(self.row_window_open_id());
        let page = &mut self.carve.page;
        page.arrivals += 1;
        page.arrived = Some(Arrival {
            object: object.clone(),
            key: key.to_owned(),
            generation: page.arrivals,
            focus: cx.focus_handle(),
            bounds: Rc::new(Cell::new(Bounds::default())),
            scroll: Rc::new(Cell::new(SCROLL_PAINTS)),
            theme_within: Rc::new(Cell::new(false)),
            baseline: None,
            since: Instant::now(),
            entered: false,
            unfold: true,
        });
    }

    /// `Open in…` on the configuration row `key`: the page of `selection` opens on the section that
    /// holds the row, and the row arrives ([`Shell::page_arrive`]).
    pub(crate) fn page_open_in(&mut self, selection: Selection, key: &str, cx: &mut Context<Self>) {
        let section = self
            .settings
            .object_page(&selection)
            .and_then(|page| page.section_of_key(key).cloned());
        self.page_arrive(selection.object(), section.as_ref(), key, cx);
        self.look_goto(selection, cx);
    }

    /// The key of the row an arrival on the page being drawn still has to unfold a part of
    /// `Appearance` for: asked once, by the page that draws the parts.
    pub(crate) fn page_arrival_unfold(&mut self) -> Option<String> {
        let object = self.carve.selection().object().clone();
        let arrival = self.carve.page.arrived.as_mut()?;
        if arrival.object != object || !std::mem::take(&mut arrival.unfold) {
            return None;
        }
        Some(arrival.key.clone())
    }

    /// The arrival of the row that stands for `keys`, when it is the one of the page being drawn.
    /// `theme`: a row of the Theme, which keeps its own focus handle.
    pub(crate) fn page_arrival_of(&mut self, keys: &[String], theme: bool) -> Option<Arrived> {
        let object = self.carve.selection().object();
        let arrival = self.carve.page.arrived.as_ref()?;
        if &arrival.object != object || !keys.contains(&arrival.key) {
            return None;
        }
        Some(Arrived {
            generation: arrival.generation,
            focus: (!theme).then(|| arrival.focus.clone()),
            bounds: arrival.bounds.clone(),
            scroll: arrival.scroll.clone(),
            theme_within: arrival.theme_within.clone(),
            handle: self.scroll_handle("carve-scroll"),
            reduced: crate::motion::reduced_motion(),
        })
    }

    /// The arrival on the head of `section`, when it is the one of the page being drawn.
    pub(crate) fn page_arrival_of_section(&mut self, section: &Section) -> Option<Arrived> {
        self.carve.page.arrived.as_ref()?;
        self.page_arrival_of(&[section_arrival_key(section)], false)
    }

    /// Whether the row or the head of the last arrival was painted (the self-tests).
    pub(crate) fn page_arrival_painted(&self) -> bool {
        self.carve
            .page
            .arrived
            .as_ref()
            .is_some_and(|arrival| arrival.bounds.get().size.width > px(0.))
    }

    /// The signal goes with its page, whatever page comes after it.
    pub(crate) fn page_arrival_leave(&mut self) {
        let object = self.carve.selection().object();
        let arrived = &self.carve.page.arrived;
        if arrived.as_ref().is_some_and(|own| &own.object != object) {
            self.carve.page.arrived = None;
        }
    }

    /// Once a frame, before the page is drawn: the signal goes with its page, and when the keyboard
    /// goes to anything but the row.
    pub(crate) fn page_arrival_observe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let object = self.carve.selection().object().clone();
        let Some(arrival) = self.carve.page.arrived.as_mut() else {
            return;
        };
        if arrival.object != object {
            self.carve.page.arrived = None;
            return;
        }
        let now = window.focused(cx);
        let within = arrival.focus.contains_focused(window, cx) || arrival.theme_within.get();
        // While the row pulses, the keyboard settles (the bubble of the action gives it back).
        let leaves = match &arrival.baseline {
            Some(before) if *before != now => arrival.settled() && now.is_some() && !within,
            _ => false,
        };
        arrival.baseline = Some(now);
        if leaves {
            self.carve.page.arrived = None;
        }
    }

    /// The pointer moved over the page: the signal goes when it leaves the row it was on. A pointer
    /// that never came to the row (it is where the action was clicked) leaves nothing.
    pub(crate) fn page_arrival_pointer(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(arrival) = self.carve.page.arrived.as_mut() else {
            return;
        };
        let bounds = arrival.bounds.get();
        if bounds.contains(&at) {
            arrival.entered = true;
        } else if arrival.entered && pointer_left(bounds, at) {
            self.carve.page.arrived = None;
            cx.notify();
        }
    }

    /// A press on the page: anywhere but on the row, once its pulses are over, the signal goes.
    pub(crate) fn page_arrival_press(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(arrival) = self.carve.page.arrived.as_ref() else {
            return;
        };
        if arrival.settled() && pointer_left(arrival.bounds.get(), at) {
            self.carve.page.arrived = None;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn the_row_pulses_twice_and_ends_quiet() {
        assert!(pulse(0.).abs() < 1e-6);
        assert!((pulse(0.25) - 1.).abs() < 1e-6);
        assert!(pulse(0.5).abs() < 1e-6);
        assert!((pulse(0.75) - 1.).abs() < 1e-6);
        assert!(pulse(1.).abs() < 1e-6);
        // Never more than the amber of the peak, never less than none.
        for step in 0..=100 {
            let shown = pulse(step as f32 / 100.);
            assert!((0. ..=1.0001).contains(&shown), "{shown}");
        }
    }

    #[test]
    fn the_pointer_leaves_the_row_only_once_the_row_was_painted() {
        let row = Bounds::new(point(px(10.), px(100.)), size(px(300.), px(44.)));
        assert!(!pointer_left(row, point(px(20.), px(120.))));
        assert!(pointer_left(row, point(px(20.), px(160.))));
        assert!(pointer_left(row, point(px(400.), px(120.))));
        // Nothing painted yet: nothing to leave.
        assert!(!pointer_left(Bounds::default(), point(px(20.), px(160.))));
    }
}
