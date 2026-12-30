//! The layer of Place: one transparent window a screen, for the objects that do not exist yet
//! (Carve's `Add` sheet) and for the margin around the ones that do (a module carried to a zone).
//!
//! A free edge has no surface to paint in, so the host keeps a window of its own on each screen,
//! the size of the screen, and Settings tells it what to say (`Layer { name, places, drafts, hot,
//! under, accent, info, danger }`, [`on_incoming`]):
//!
//! - **Placing** (`places` is not empty). The layer takes the clicks and follows the pointer with a
//!   ghost of what is placed; nothing else is lit. Within [`APPROACH`] pixels of a place the ghost
//!   takes that place's footprint (in [`SNAP_MS`]) and says where it is, in `info` when the place is
//!   free and in `danger` when an object already stands there. A click on a free place is told as
//!   `pick.edge_placed`; a click on a taken place or in the void does nothing; a right click is told
//!   as `pick.cancel`. `Esc`, `Cancel` and the keyboard are Carve's: it keeps the focus and sends
//!   `hot`, the place the keyboard stands on, which is lit until the pointer moves.
//! - **Drafting** (`places` is empty, `drafts` is not). The footprints of the new objects the draft
//!   holds stay on the desktop, dashed and marked `◆ New`, until `Save` makes them real or `Discard`
//!   takes them away. The window lets every click through (`WS_EX_TRANSPARENT`).
//! - **Reserving** (owner's review of 23 Nov; a Bar as a Dock). While the page of
//!   a Dock or of a Bar is open and Settings asks for its strip (`Focus` names it with `strip`: the
//!   user works in its `Position` or `Visibility`, never during `Move`; [`strip_object`]), and no
//!   `Quiet` hides
//!   what the editor brings out, the strip of screen it keeps free of maximized
//!   windows is washed **over the object** with a light `info` ([`strip_rect`]), a firmer line on its
//!   side of the desktop, where the windows stop ([`inner_line`]), as the page shows it: a Status bar
//!   whose band is its own thickness reads under the wash, and a band wider than the object shows
//!   past it. A preview of `Reserved space` or `Reserve screen space` moves it at once, and the
//!   windows make room once the gesture is still (`seating::settle`). Nothing when the object
//!   reserves no space. The window of its
//!   screen alone shows, just above the object and in its band of the order (topmost with a topmost
//!   object, so that no application window covers it; [`seat_over`], kept there by
//!   [`keep_strip_over`]), and lets every click through. A new editor or a new sweep of Carve ends a
//!   `Quiet` left over ([`Layer::hear`]).
//! - **Carrying** (a `Show` that carries a module's name, which the Popup connection hears like the
//!   rest of Pick). The window lies beneath the lowest surface instead of under the editor, so the Bars
//!   and the Docks keep their own zones and caret above it; it takes the clicks, follows the pointer
//!   with a ghost named after the module, and outlines in `info` the objects that take it (the owners
//!   of the zones in `targets`), the one whose zones are open apart. Within [`REACH`](crate::pick_drag::REACH) of an object the
//!   surface paints its zones (`pick::carry_tick`) and a click is told as `pick.placed`, by the
//!   surface when the click lands on one of its hit areas and by the layer when it lands in the margin
//!   around, in the transparent parts of a surface window included: one window hears a click, and the
//!   place it names is the one the pointer of the system names.
//!
//! The pointer has one source: a task reads `GetCursorPos` at every frame while the layer is
//! placing, deduces the screen and the place on it, and repaints only what changed. There is no
//! `on_hover`: GPUI hears the pointer leave a window only if Windows says so, and a zone that stayed
//! lit after the pointer left it was the first complaint of the owner's recipe. The mouse events of
//! the windows serve the clicks alone.
//!
//! A window is a shell window that never takes the focus ([`native::make_shell_surface`]), seated on
//! its screen by [`fit`], and kept just beneath the editor (`under`), so that it covers the Bars and
//! the Docks and never Carve (a carried module: just beneath the lowest of the surfaces instead). It
//! opens once, hidden, and is shown and hidden as the layer needs it, until Pick ends (and, with a
//! draft, until Save or Discard): the time it takes to open is logged (`pick layer opened`), 10 ms in
//! release and 220 to 300 ms in debug. While Settings is open (`Editor { open }`, or the `Sweep` of
//! Carve opening on the desktop), the windows are opened ahead, hidden, one every [`WARM`], so that
//! the first `Select on desktop` only shows them ([`ready_veil`]). It registers nothing with the
//! surfaces: no AppBar, no click-through of the shell, and as the foreground window of another
//! process alone makes a full screen
//! ([`crate::fullscreen::foreground_verdict`]), a window that never activates cannot make one.
//!
//! The windows close with the end of Pick when no draft remains, with an empty layer (Settings
//! closes) and when the Popup connection to the core drops: a layer never outlives the editor that
//! asked for it. Once they have shown the veil of `Select on desktop` ([`crate::pick_veil`]), they
//! stay hidden for [`LINGER`](crate::pick_veil::LINGER) after Pick ends instead, so that the next
//! `Select on desktop` shows it at once; a lost link still closes them at once. The Popup connection is the one that opens them because it hears every event once,
//! where each surface hears it for itself.
//!
//! [`native::make_shell_surface`]: crate::native::make_shell_surface

#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Hsla, IntoElement, MouseButton, MouseUpEvent, Pixels, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div,
    point, prelude::*, px, size,
};
use loof_gpui_kit::pose::Bezier;
use loof_ipc::pick::{PickEvent, Place, Side, method};
use loof_monitor::MonitorBounds;

use crate::args::Edge;
use crate::core_link::Incoming;
use crate::monitor::Candidate;
use crate::native::Seat;
use crate::pick::Takes;

/// How far from a footprint the pointer still takes it, in logical pixels.
pub(crate) const APPROACH: f32 = 96.;

/// How long the ghost takes to reach a footprint, in milliseconds (`.snap` of the prototype); the curve
/// is `cubic-bezier(.2, 0, 0, 1)`.
pub(crate) const SNAP_MS: f32 = 140.;
const SNAP_EASE: Bezier = Bezier([0.2, 0., 0., 1.]);

/// Between two readings of the pointer: one frame.
const POLL: Duration = Duration::from_millis(16);

/// Between two readings of the order of the surfaces, while a module is carried.
const REORDER: Duration = Duration::from_millis(500);

/// Between two windows opened ahead of their screen's turn.
const WARM: Duration = Duration::from_millis(400);
/// The turn the windows of the veil open on, one per turn: Pick's outlines are drawn first.
const VEIL_TURN: Duration = Duration::from_millis(1);

/// The ghost that follows the pointer far from every place: the size of a Dock and of a Status bar
/// drawn small enough to carry (the prototype's), not the size of the object.
const GHOST_DOCK: (f32, f32) = (200., 56.);
const GHOST_BAR: (f32, f32) = (240., 28.);

/// The corner radius of a Dock's outline; a Status bar's keeps the least one.
const DOCK_RADIUS: f32 = 12.;

/// How far the outline of an object that takes the carried module stands off it, and how far the name
/// of the module stands from the pointer, in logical pixels (the prototype's 3 and 10).
const TAKES_GAP: f32 = 3.;
const PILL_OFFSET: f32 = 10.;

/// Fill of the ghost and of a footprint it took, as a fraction of its colour; of a draft's; of the
/// strip an object reserves, and of its edge.
const GHOST_FILL: f32 = 0.28;
const DRAFT_FILL: f32 = 0.14;
/// The strip lies over the object: light enough that the object reads whole through it, and
/// lighter since the windows follow the preview: the line says where they stop.
const STRIP_FILL: f32 = 0.09;
const STRIP_EDGE: f32 = 0.6;
/// The line of the strip on the side of the desktop, where the windows stop, in logical pixels.
const STRIP_LINE: f32 = 1.;

/// The colours the layer keeps when Settings sends none: the semantic `info` and `danger` of the
/// design system, and amber for the mark of a draft.
const INFO: u32 = 0x4c_c2_ff;
const DANGER: u32 = 0xe5_63_6b;
const DRAFT_MARK: u32 = 0xe8_b3_4b;

// ---------------------------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------------------------

/// A rectangle in the logical pixels of a screen, from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn centered(at: (f32, f32), (w, h): (f32, f32)) -> Self {
        Self {
            x: at.0 - w / 2.,
            y: at.1 - h / 2.,
            w,
            h,
        }
    }

    /// How far `at` is from the rectangle: nothing inside it.
    fn distance(self, at: (f32, f32)) -> f32 {
        let dx = (self.x - at.0).max(0.).max(at.0 - self.x - self.w);
        let dy = (self.y - at.1).max(0.).max(at.1 - self.y - self.h);
        dx.hypot(dy)
    }

    fn center(self) -> (f32, f32) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }

    fn lerp(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            x: mix(self.x, to.x),
            y: mix(self.y, to.y),
            w: mix(self.w, to.w),
            h: mix(self.h, to.h),
        }
    }

    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x), px(self.y)), size(px(self.w), px(self.h)))
    }
}

/// The footprint nearest to `at` within [`APPROACH`], by index.
fn nearest(footprints: &[(usize, Rect)], at: (f32, f32)) -> Option<usize> {
    footprints
        .iter()
        .map(|(index, rect)| (*index, rect.distance(at)))
        .filter(|(_, distance)| *distance < APPROACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

/// The object whose reserved strip is washed, from what `Focus` says (`target`, `wanted`): a Dock
/// or a Bar with a name, and only when Settings asks for it (the user works in its `Position` or
/// `Visibility`). Nothing for a type, for no target (the editor let go), or not wanted.
/// Settings decides, the layer only draws.
fn strip_object(target: Option<&loof_ipc::pick::Target>, wanted: bool) -> Option<String> {
    target
        .filter(|target| wanted && matches!(target.node.as_str(), "dock" | "bar"))
        .and_then(|target| target.instance.clone())
}

/// The rectangle, in logical pixels from the top left corner of `screen`, that `seat` takes on it at
/// `scale`: the footprint of a place, or the strip an object reserves.
pub(crate) fn strip_rect(seat: Seat, screen: MonitorBounds, scale: f32) -> Rect {
    let scale = if scale > 0. { scale } else { 1. };
    let (x, y, w, h) = seat.rect(screen, scale);
    let logical = |physical: i32| physical as f32 / scale;
    Rect {
        x: logical(x - screen.x),
        y: logical(y - screen.y),
        w: logical(w),
        h: logical(h),
    }
}

/// The line of a strip along `edge` on its side of the desktop: the inner boundary of the
/// reservation, where the maximized windows stop.
fn inner_line(strip: Rect, edge: Edge) -> Rect {
    let line = STRIP_LINE.min(strip.w).min(strip.h);
    match edge {
        Edge::Top => Rect {
            y: strip.y + strip.h - line,
            h: line,
            ..strip
        },
        Edge::Bottom => Rect { h: line, ..strip },
        Edge::Left => Rect {
            x: strip.x + strip.w - line,
            w: line,
            ..strip
        },
        Edge::Right => Rect { w: line, ..strip },
    }
}

/// The seat a place has on its screen, as the object's would be.
fn seat_of(place: &Place) -> Seat {
    Seat {
        edge: match place.edge {
            Side::Top => Edge::Top,
            Side::Bottom => Edge::Bottom,
            Side::Left => Edge::Left,
            Side::Right => Edge::Right,
        },
        thickness: place.thickness,
        insets: (place.insets[0], place.insets[1]),
    }
}

fn ghost_size(kind: &str) -> (f32, f32) {
    if kind == "bar" { GHOST_BAR } else { GHOST_DOCK }
}

fn radius_of(kind: &str) -> f32 {
    if kind == "bar" {
        crate::pick::MIN_OUTLINE_RADIUS
    } else {
        DOCK_RADIUS
    }
}

// ---------------------------------------------------------------------------------------------
// What the layer holds
// ---------------------------------------------------------------------------------------------

/// A screen of the layer: what identifies it, where it is, and its window once opened.
struct Screen {
    candidate: Candidate,
    /// Physical rectangle in the virtual desktop.
    bounds: MonitorBounds,
    /// GPUI's number of the display.
    display: Option<u32>,
    /// Physical pixels per logical pixel on that screen.
    scale: f32,
    window: Option<WindowHandle<LayerView>>,
    /// The handle of the window, once it is seated.
    hwnd: Option<isize>,
    shown: bool,
    transparent: bool,
    /// The veil is painted on this screen: no surface of it yields to a full screen, and no full
    /// screen of another application is in front on it.
    veiled: bool,
}

/// The colours the editor sent.
#[derive(Clone, Copy, Default)]
struct Look {
    accent: Option<Hsla>,
    info: Option<Hsla>,
    danger: Option<Hsla>,
}

/// The place the editor's keyboard stands on, and where the pointer was when it got there: the
/// pointer taking over is the pointer moving.
struct Keyboard {
    place: usize,
    cursor: Option<(i32, i32)>,
}

/// Where the pointer is: its screen, its place on it in logical pixels, the place it takes.
#[derive(Clone, Copy, PartialEq)]
struct Pointer {
    screen: usize,
    at: (f32, f32),
    hot: Option<usize>,
}

/// The ghost on its way to a footprint.
struct Snap {
    screen: usize,
    from: Rect,
    since: Instant,
}

#[derive(Default)]
struct Layer {
    screens: Vec<Screen>,
    /// Pick is on: the windows stay for the next placement.
    pick_on: bool,
    name: String,
    places: Vec<Place>,
    drafts: Vec<Place>,
    /// The `hot` of the last event, to tell a new one.
    told_hot: Option<usize>,
    keyboard: Option<Keyboard>,
    pointer: Option<Pointer>,
    snap: Option<Snap>,
    under: Option<isize>,
    /// The name of the module carried to a zone, while one is: the layer then lies beneath the
    /// surfaces and follows the pointer with a ghost of it.
    carry: Option<String>,
    /// The lowest surface, which a layer that carries a module lies just beneath, and when it was last
    /// looked for (a Dock that rises again changes it).
    beneath: Option<isize>,
    ordered: Option<Instant>,
    look: Look,
    polling: bool,
    /// Windows are being opened ahead of need, one at a time ([`warm_up`]).
    warming: bool,
    /// Settings asked for the veil of `Select on desktop`, and how much of it shows.
    veil_asked: bool,
    veil: crate::pick_veil::Veil,
    /// The veil is coming in or going away: a task repaints it ([`fade_veil`]).
    veil_fading: bool,
    /// The windows of the veil are being opened, one per turn ([`bring_veil`]).
    veil_opening: bool,
    /// The veil was shown since the windows opened: they stay, hidden, for
    /// [`LINGER`](crate::pick_veil::LINGER) after Pick ends ([`linger`]).
    veil_shown: bool,
    /// Counts the times the layer fell idle: a close planned by [`linger`] goes ahead only if no
    /// other idle came since.
    idles: u64,
    /// Settings is open: the windows are kept ready, hidden, for `Select on desktop`; once it
    /// closes they stay [`LINGER`](crate::pick_veil::LINGER) more, like after a veil.
    editor: bool,
    /// The windows are being opened ahead, one every [`WARM`] ([`ready_veil`]).
    readying: bool,
    /// The Status bar or Dock whose page is open (`Focus`), whose reserved strip shows.
    strip: Option<String>,
    /// `Quiet` hides what the editor brings out (`Hold to compare`, leaving the editor).
    quiet: bool,
    /// Where that strip is, read when the page, `Quiet` or a declaration changes it
    /// ([`Layer::read_strip`]): its screen and its seat. `None` when it shows none.
    strip_seat: Option<(MonitorBounds, Seat)>,
    /// A task keeps the strip's window just above the object ([`keep_strip_over`]).
    strip_kept: bool,
}

/// How a shape of the layer is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Info,
    Danger,
}

/// The ghost of what is placed: following the pointer, or on the footprint it took.
#[derive(Clone, Debug, PartialEq)]
struct Ghost {
    screen: usize,
    rect: Rect,
    radius: f32,
    tone: Tone,
    label: String,
    /// On a footprint: the label says the place, not the object.
    snapped: bool,
}

/// What a screen shows.
#[derive(Debug, Default, PartialEq)]
struct Scene {
    ghost: Option<Ghost>,
    /// The strip the object whose page is open reserves on this screen.
    strip: Option<Rect>,
    /// Its line on the side of the desktop ([`inner_line`]).
    strip_line: Option<Rect>,
    /// The footprints of the draft on this screen: rectangle and radius.
    drafts: Vec<(Rect, f32)>,
    /// The objects on this screen that take the carried module, outlined: rectangle and radius. The
    /// one whose zones are open is not among them.
    takes: Vec<(Rect, f32)>,
    /// The tags of the objects on this screen that take the carried module.
    tags: Vec<Tag>,
    /// The name of the carried module and where the pointer is on this screen, if it is.
    pill: Option<(String, (f32, f32))>,
    /// The ghost is on its way: the next frame is wanted.
    animating: bool,
}

/// A tag in a pill: the name of an object that takes the carried module (normal weight), or, over the one
/// whose zones are open, the zone and the object above the caret (`Center · main-dock`, semibold).
#[derive(Clone, Debug, PartialEq)]
struct Tag {
    text: String,
    /// Where it stands, in the logical pixels of the screen, and which of its points that is.
    at: (f32, f32),
    align: Align,
    bold: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Align {
    /// `at` is its middle.
    Middle,
    /// `at` is its left edge, or its right edge.
    Left,
    Right,
}

/// The distance, in logical pixels, from an object to the middle of its tag: below a Status bar, above
/// a Dock (the prototype's 18 and 16), on the side of the inside of the screen.
const TAG_BELOW: f32 = 18.;
const TAG_ABOVE: f32 = 16.;
/// How far a tag stands from the side of an object laid along `y`.
const TAG_BESIDE: f32 = 8.;

/// What the surfaces say of a carried module around the pointer: the objects that take it, and
/// whether the keyboard has the aim.
#[derive(Clone, Debug, Default)]
pub(crate) struct Around {
    pub takes: Vec<Takes>,
    pub keyboard: bool,
    /// A module is dragged out of an object and the pointer is in that object's window, whose own ghost
    /// says the name: the layer's does not.
    pub owned: bool,
}

impl Layer {
    fn placing(&self) -> bool {
        !self.places.is_empty()
    }

    fn drafting(&self) -> bool {
        !self.drafts.is_empty()
    }

    fn carrying(&self) -> bool {
        self.carry.is_some()
    }

    /// The window the layer is seated against: just beneath the editor's, or the lowest surface's
    /// while a module is carried; just above the object's while only its reserved strip shows.
    fn above(&self) -> Option<isize> {
        if self.carrying() {
            self.beneath
        } else if !self.placing() && !self.drafting() && self.strip_shows() {
            self.strip.as_deref().and_then(object_window).or(self.under)
        } else {
            self.under
        }
    }

    fn visible(&self) -> bool {
        let veiled = self.veil.shows(Instant::now());
        ((self.placing() || self.drafting() || self.carrying() || self.strip_shows())
            && self.above().is_some())
            || veiled
    }

    /// The strip of screen the object whose page is open reserves, where it is: its screen and its
    /// rectangle there. `None` when no page of a Status bar or a Dock is open, when it is quieted,
    /// or when the object reserves no space.
    fn strip(&self) -> Option<(usize, Rect)> {
        let (bounds, seat) = self.strip_seat?;
        let index = self
            .screens
            .iter()
            .position(|screen| screen.bounds == bounds)?;
        Some((index, strip_rect(seat, bounds, self.screens[index].scale)))
    }

    /// Whether a reserved strip is to show (its screen known or not yet).
    fn strip_shows(&self) -> bool {
        self.strip_seat.is_some()
    }

    /// The layer shows the reserved strip alone: nothing is placed, drafted or carried. Its windows
    /// then lie just above the object, in the object's band of the order (topmost with it).
    fn strip_only(&self) -> bool {
        self.strip_shows() && !self.placing() && !self.drafting() && !self.carrying()
    }

    /// What the reserved strip needs to be seen now: its screen, its rectangle there, and the window
    /// of the object it lies just above. `None` when any of them is missing (no page of a Status bar
    /// or a Dock, `Quiet`, no space reserved, a screen or a window not known): nothing is shown for it.
    fn strip_view(&self) -> Option<(usize, Rect, isize)> {
        let (screen, rect) = self.strip()?;
        let above = self.above()?;
        (rect.w > 0. && rect.h > 0.).then_some((screen, rect, above))
    }

    /// What an event of the editor changes of the reserved strip: the object whose page is open
    /// (`Focus`, a Status bar or a Dock with a name), and whether `Quiet` hides it. A new editor
    /// (`Editor { open }`) or a new sweep of Carve shows again what the editor brings out, as the
    /// sweep's outline does: a `Quiet` left from an editor that closed, or from leaving Carve, no longer
    /// hides the strip of the next page. True when the strip may have changed.
    fn hear(&mut self, event: &PickEvent) -> bool {
        match event {
            PickEvent::Focus { target, strip, .. } => {
                let strip = strip_object(target.as_ref(), *strip);
                std::mem::replace(&mut self.strip, strip.clone()) != strip
            }
            PickEvent::Quiet { visible } => {
                std::mem::replace(&mut self.quiet, !visible) == *visible
            }
            PickEvent::Editor { open: true } | PickEvent::Sweep { .. } => {
                std::mem::replace(&mut self.quiet, false)
            }
            _ => false,
        }
    }

    /// Reads again where the strip of the object whose page is open lies: once per change of the
    /// page, of `Quiet` or of a declaration, never per frame (the screens are enumerated).
    fn read_strip(&mut self) {
        self.strip_seat = self
            .strip
            .as_deref()
            .filter(|_| !self.quiet)
            .and_then(shown_band);
    }

    /// The layer takes the clicks: something is placed on it, or carried over it.
    fn taking(&self) -> bool {
        self.placing() || self.carrying()
    }

    /// Whether the veil of `Select on desktop` is wanted now.
    fn veil_wanted(&self) -> bool {
        crate::pick_veil::wanted(self.pick_on, self.veil_asked, self.placing())
    }

    /// The veil follows what is wanted, fading; true when it changed.
    fn follow_veil(&mut self, now: Instant, reduced: bool) -> bool {
        let wanted = self.veil_wanted();
        self.veil.set(wanted, now, reduced)
    }

    /// Nothing is placed, drafted or carried, Pick is off, no veil and no reserved strip shows: the
    /// windows can go.
    fn idle(&self, now: Instant) -> bool {
        !self.taking()
            && !self.drafting()
            && !self.pick_on
            && !self.veil.shows(now)
            && !self.strip_shows()
    }

    /// Whether the windows are kept, hidden, while the layer is idle: they showed a veil, or Settings
    /// is open, and some are open.
    fn kept(&self) -> bool {
        (self.veil_shown || self.editor)
            && self.screens.iter().any(|screen| screen.window.is_some())
    }

    /// The screen whose veil window opens next: the pointer's first, then the others in order
    /// (the veil covers every screen); `None` once each has its window.
    fn next_veil_screen(&self, cursor: Option<(i32, i32)>) -> Option<usize> {
        let pointer = cursor
            .and_then(|cursor| self.pointer_at(cursor))
            .map(|pointer| pointer.screen)
            .filter(|screen| self.screens[*screen].window.is_none());
        pointer.or_else(|| {
            self.screens
                .iter()
                .position(|screen| screen.window.is_none())
        })
    }

    /// Whether `screen` has something to show or hold the pointer now: it has the pointer, the place
    /// the keyboard stands on, or a draft. The veil opens its windows on its own ([`bring_veil`]).
    fn needed(&self, screen: usize) -> bool {
        let on = |place: &Place| self.screen_of(place) == Some(screen);
        self.strip().is_some_and(|(on, _)| on == screen)
            || self.pointer.is_some_and(|pointer| pointer.screen == screen)
            || self
                .hot()
                .and_then(|hot| self.places.get(hot))
                .is_some_and(on)
            || self.drafts.iter().any(on)
    }

    /// The screen that holds `place`.
    fn screen_of(&self, place: &Place) -> Option<usize> {
        let candidates: Vec<Candidate> = self
            .screens
            .iter()
            .map(|screen| screen.candidate.clone())
            .collect();
        let device = crate::monitor::device_for(&place.monitor, &candidates)?;
        self.screens
            .iter()
            .position(|screen| screen.candidate.device == device)
    }

    /// Where the footprint of `place` is: its screen and its rectangle in the logical pixels of it.
    fn footprint(&self, place: &Place) -> Option<(usize, Rect)> {
        let index = self.screen_of(place)?;
        let screen = &self.screens[index];
        Some((
            index,
            strip_rect(seat_of(place), screen.bounds, screen.scale),
        ))
    }

    /// The footprints of `places` on `screen`, by index.
    fn footprints_on(&self, screen: usize) -> Vec<(usize, Rect)> {
        self.places
            .iter()
            .enumerate()
            .filter_map(|(index, place)| {
                self.footprint(place)
                    .filter(|(on, _)| *on == screen)
                    .map(|(_, rect)| (index, rect))
            })
            .collect()
    }

    /// The place `at` (logical pixels of `screen`) takes, if it is near enough.
    fn near(&self, screen: usize, at: (f32, f32)) -> Option<usize> {
        nearest(&self.footprints_on(screen), at)
    }

    /// The place that is lit: the keyboard's until the pointer moves, else the pointer's.
    fn hot(&self) -> Option<usize> {
        self.keyboard
            .as_ref()
            .map(|keyboard| keyboard.place)
            .filter(|place| *place < self.places.len())
            .or_else(|| self.pointer.and_then(|pointer| pointer.hot))
    }

    /// The ghost `now`, while something is placed and there is somewhere to draw it.
    fn ghost(&self, now: Instant, reduced: bool) -> Option<Ghost> {
        if !self.placing() {
            return None;
        }
        if let Some(index) = self.hot() {
            let place = &self.places[index];
            let (screen, to) = self.footprint(place)?;
            let rect = match &self.snap {
                Some(snap) if snap.screen == screen && !reduced => {
                    snap.from.lerp(to, SNAP_EASE.at(snap.progress(now)))
                }
                _ => to,
            };
            return Some(Ghost {
                screen,
                rect,
                radius: radius_of(&place.kind),
                tone: if place.taken {
                    Tone::Danger
                } else {
                    Tone::Info
                },
                label: place.label.clone(),
                snapped: true,
            });
        }
        let pointer = self.pointer?;
        let kind = self
            .places
            .first()
            .map_or("dock", |place| place.kind.as_str());
        Some(Ghost {
            screen: pointer.screen,
            rect: Rect::centered(pointer.at, ghost_size(kind)),
            radius: radius_of(kind),
            tone: Tone::Info,
            label: self.name.clone(),
            snapped: false,
        })
    }

    /// The outlines of the objects that take the carried module, on `screen`, in its logical pixels.
    fn takes_on(&self, screen: usize, takes: &[Takes]) -> Vec<(Rect, f32)> {
        let on = &self.screens[screen];
        takes
            .iter()
            .filter(|takes| !takes.open)
            .filter(|takes| {
                let (left, top, right, bottom) = takes.rect;
                self.screen_at(((left + right) / 2., (top + bottom) / 2.)) == Some(screen)
            })
            .map(|takes| {
                let (left, top, right, bottom) = takes.rect;
                let logical = |value: f32, origin: i32| (value - origin as f32) / on.scale;
                let rect = Rect {
                    x: logical(left, on.bounds.x),
                    y: logical(top, on.bounds.y),
                    w: (right - left) / on.scale,
                    h: (bottom - top) / on.scale,
                };
                (rect, takes.radius * takes.scale / on.scale)
            })
            .collect()
    }

    /// The tags of the objects on `screen` that take the carried module: each one's name, centred on it,
    /// outside it on the side of the inside of the screen; the one whose zones are open says the zone
    /// and the object, at the caret.
    fn tags_on(&self, screen: usize, takes: &[Takes]) -> Vec<Tag> {
        let on = &self.screens[screen];
        let (width, height) = (
            on.bounds.width as f32 / on.scale,
            on.bounds.height as f32 / on.scale,
        );
        let logical = |value: f32, origin: i32| (value - origin as f32) / on.scale;
        takes
            .iter()
            .filter(|takes| {
                let (left, top, right, bottom) = takes.rect;
                self.screen_at(((left + right) / 2., (top + bottom) / 2.)) == Some(screen)
            })
            .filter_map(|takes| {
                let (left, top, right, bottom) = takes.rect;
                let (x, y) = (logical(left, on.bounds.x), logical(top, on.bounds.y));
                let (w, h) = ((right - left) / on.scale, (bottom - top) / on.scale);
                let (text, bold, along) = match (&takes.tag, takes.open) {
                    (Some((text, along)), _) => {
                        let origin = if takes.horizontal {
                            on.bounds.x
                        } else {
                            on.bounds.y
                        };
                        (text.clone(), true, logical(*along, origin))
                    }
                    // The one that is open has no place to tell: its zones are the surface's.
                    (None, true) => return None,
                    (None, false) => (
                        takes.surface.clone(),
                        false,
                        if takes.horizontal {
                            x + w / 2.
                        } else {
                            y + h / 2.
                        },
                    ),
                };
                Some(if takes.horizontal {
                    let below = y + h / 2. < height / 2.;
                    Tag {
                        text,
                        at: (
                            along,
                            if below {
                                y + h + TAG_BELOW
                            } else {
                                y - TAG_ABOVE
                            },
                        ),
                        align: Align::Middle,
                        bold,
                    }
                } else if x + w / 2. < width / 2. {
                    Tag {
                        text,
                        at: (x + w + TAG_BESIDE, along),
                        align: Align::Left,
                        bold,
                    }
                } else {
                    Tag {
                        text,
                        at: (x - TAG_BESIDE, along),
                        align: Align::Right,
                        bold,
                    }
                })
            })
            .collect()
    }

    /// The screen that holds a point of the virtual desktop, in physical pixels.
    fn screen_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        self.screens.iter().position(|screen| {
            let b = screen.bounds;
            x >= b.x as f32
                && x < (b.x + b.width) as f32
                && y >= b.y as f32
                && y < (b.y + b.height) as f32
        })
    }

    /// What `screen` shows `now`. `around` is what the surfaces say of a carried module.
    fn scene(&self, screen: usize, now: Instant, reduced: bool, around: &Around) -> Scene {
        let ghost = self
            .ghost(now, reduced)
            .filter(|ghost| ghost.screen == screen);
        let animating = ghost.is_some()
            && !reduced
            && self
                .snap
                .as_ref()
                .is_some_and(|snap| snap.screen == screen && snap.progress(now) < 1.);
        let drafts = self
            .drafts
            .iter()
            .filter_map(|draft| {
                self.footprint(draft)
                    .filter(|(on, _)| *on == screen)
                    .map(|(_, rect)| (rect, radius_of(&draft.kind)))
            })
            .collect();
        let carried = self.carrying();
        let strip = self
            .strip()
            .filter(|(on, _)| *on == screen)
            .map(|(_, rect)| rect);
        Scene {
            ghost,
            strip,
            strip_line: strip
                .zip(self.strip_seat)
                .map(|(rect, (_, seat))| inner_line(rect, seat.edge)),
            drafts,
            takes: if carried {
                self.takes_on(screen, &around.takes)
            } else {
                Vec::new()
            },
            tags: if carried {
                self.tags_on(screen, &around.takes)
            } else {
                Vec::new()
            },
            pill: self
                .carry
                .clone()
                .filter(|_| !around.keyboard && !around.owned)
                .zip(self.pointer.filter(|pointer| pointer.screen == screen))
                .map(|(name, pointer)| (name, pointer.at)),
            animating,
        }
    }

    /// The pointer moved to `cursor` while a module is carried: the screens whose ghost differs.
    fn move_carried(&mut self, cursor: Option<(i32, i32)>) -> Vec<usize> {
        let before = self.pointer;
        self.pointer = cursor.and_then(|cursor| self.pointer_at(cursor));
        if before == self.pointer {
            return Vec::new();
        }
        let mut screens: Vec<usize> = [before, self.pointer]
            .into_iter()
            .flatten()
            .map(|pointer| pointer.screen)
            .collect();
        screens.dedup();
        screens
    }

    /// The pointer at `cursor` (physical pixels of the virtual desktop), if it is on a screen.
    fn pointer_at(&self, cursor: (i32, i32)) -> Option<Pointer> {
        let screen = self.screens.iter().position(|screen| {
            let b = screen.bounds;
            cursor.0 >= b.x
                && cursor.0 < b.x + b.width
                && cursor.1 >= b.y
                && cursor.1 < b.y + b.height
        })?;
        let on = &self.screens[screen];
        let at = (
            (cursor.0 - on.bounds.x) as f32 / on.scale,
            (cursor.1 - on.bounds.y) as f32 / on.scale,
        );
        Some(Pointer {
            screen,
            at,
            hot: self.near(screen, at),
        })
    }

    /// The pointer moved to `cursor`: whether what is drawn changes, and on which screens. A place
    /// newly lit starts the ghost's way to it from where the ghost is.
    fn move_pointer(
        &mut self,
        cursor: Option<(i32, i32)>,
        now: Instant,
        reduced: bool,
    ) -> Vec<usize> {
        let before = self.ghost(now, reduced);
        let hot_before = self.hot();
        if self
            .keyboard
            .as_ref()
            .is_some_and(|keyboard| keyboard.cursor != cursor)
        {
            self.keyboard = None;
        }
        self.pointer = cursor.and_then(|cursor| self.pointer_at(cursor));
        self.retarget(before.as_ref(), hot_before, now);
        let after = self.ghost(now, reduced);
        self.changed(before, after)
    }

    /// The lit place changed: the ghost leaves from where it was drawn.
    fn retarget(&mut self, before: Option<&Ghost>, hot_before: Option<usize>, now: Instant) {
        let hot = self.hot();
        if hot == hot_before {
            return;
        }
        self.snap = match (hot, before) {
            (Some(_), Some(before)) => Some(Snap {
                screen: before.screen,
                from: before.rect,
                since: now,
            }),
            _ => None,
        };
    }

    /// The screens whose picture differs between two ghosts.
    fn changed(&self, before: Option<Ghost>, after: Option<Ghost>) -> Vec<usize> {
        if before == after {
            return Vec::new();
        }
        let mut screens: Vec<usize> = [before, after]
            .into_iter()
            .flatten()
            .map(|ghost| ghost.screen)
            .collect();
        screens.dedup();
        screens
    }
}

impl Snap {
    /// How far along the way the ghost is, 0 to 1.
    fn progress(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32() * 1000.;
        (elapsed / SNAP_MS).clamp(0., 1.)
    }
}

thread_local! {
    static LAYER: RefCell<Layer> = RefCell::new(Layer::default());
}

fn with<R>(f: impl FnOnce(&mut Layer) -> R) -> R {
    LAYER.with(|layer| f(&mut layer.borrow_mut()))
}

// Tests only: the windows open hidden and are parked beyond every screen, never on the desktop, and
// the pointer is the one the test says.
#[cfg(test)]
thread_local! {
    static PARKED: Cell<bool> = const { Cell::new(false) };
    static CURSOR: Cell<Option<Option<(i32, i32)>>> = const { Cell::new(None) };
    static BENEATH: Cell<Option<Option<isize>>> = const { Cell::new(None) };
    static TOLD: RefCell<Vec<(&'static str, PickEvent)>> = const { RefCell::new(Vec::new()) };
    static OPENED: RefCell<Vec<(String, f32)>> = const { RefCell::new(Vec::new()) };
    /// The strips the objects reserve, as the test says: name, screen and seat.
    static STRIPS: RefCell<Vec<(String, MonitorBounds, Seat)>> = const { RefCell::new(Vec::new()) };
}

/// Tests only: the layer opens no window on any screen (`beneath`: it has no surface to lie beneath, so
/// it is never shown), and the pointer is where the test says.
#[cfg(test)]
pub(crate) fn keep_off_the_screens_for_test() {
    PARKED.set(true);
    BENEATH.set(Some(None));
}

/// Tests only: the pointer is where the test says, as the layer reads it (`None`: the system's).
#[cfg(test)]
pub(crate) fn set_cursor_for_test(cursor: Option<Option<(i32, i32)>>) {
    CURSOR.set(cursor);
}

/// Whether the windows are parked (tests only).
fn parked() -> bool {
    #[cfg(test)]
    return PARKED.get();
    #[cfg(not(test))]
    false
}

/// Where the pointer is, in physical pixels of the virtual desktop.
fn cursor() -> Option<(i32, i32)> {
    #[cfg(test)]
    if let Some(cursor) = CURSOR.get() {
        return cursor;
    }
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut at = POINT::default();
    // SAFETY: Win32 state read into a local structure.
    unsafe { GetCursorPos(&mut at) }.ok().map(|()| (at.x, at.y))
}

// ---------------------------------------------------------------------------------------------
// What the Popup connection says
// ---------------------------------------------------------------------------------------------

/// What the Popup connection's messages do to the layer, once read.
#[derive(Debug, PartialEq)]
enum Route {
    /// An event of Pick that is the layer's: `Start` and `End` frame it, `Layer` fills it, and a `Show`
    /// says whether a module is carried.
    Event(Box<PickEvent>),
    /// The link to the core dropped: nobody can say that Pick ended.
    Lost,
}

/// What a message of the Popup connection means for the layer, if anything.
fn route(incoming: &Incoming) -> Option<Route> {
    match incoming {
        Incoming::Disconnected(_) => Some(Route::Lost),
        Incoming::Event { topic, payload } if topic == loof_ipc::pick::TOPIC_PICK => {
            match PickEvent::from_payload(payload) {
                Ok(
                    event @ (PickEvent::Start { .. }
                    | PickEvent::End
                    | PickEvent::Layer { .. }
                    | PickEvent::Show { .. }
                    | PickEvent::Veil { .. }
                    | PickEvent::Release
                    | PickEvent::Editor { .. }
                    | PickEvent::Sweep { .. }
                    | PickEvent::Focus { .. }
                    | PickEvent::Quiet { .. }),
                ) => Some(Route::Event(Box::new(event))),
                Ok(_) => None,
                Err(error) => {
                    eprintln!("[loof-gpui-host] unreadable pick event ({error})");
                    None
                }
            }
        }
        _ => None,
    }
}

/// Whether [`on_incoming`] has anything to do with `incoming`.
pub fn concerns(incoming: &Incoming) -> bool {
    route(incoming).is_some()
}

/// A message of the Popup connection: the layer opens, changes or closes.
pub fn on_incoming(cx: &mut App, incoming: &Incoming) {
    let Some(route) = route(incoming) else {
        return;
    };
    let event = match route {
        Route::Lost => return close_all(cx),
        Route::Event(event) => *event,
    };
    match event {
        PickEvent::Start { accent } => {
            forget_moved_screens(cx);
            with(|layer| {
                layer.pick_on = true;
                // The veil is tinted by the Theme's primary, the accent of the outlines.
                if let Some(primary) = accent.as_deref().and_then(crate::pick::parse_accent) {
                    layer.veil.primary = Some(primary);
                }
            });
            veil_changed(cx);
        }
        PickEvent::End => end(cx),
        PickEvent::Veil { visible, colour } => {
            with(|layer| {
                layer.veil_asked = visible;
                if let Some(colour) = colour.as_deref().and_then(crate::pick::parse_accent) {
                    layer.veil.scrim = Some(colour);
                }
            });
            veil_changed(cx);
        }
        PickEvent::Release => released(),
        // Settings opened, or Carve opened on the desktop: the veil's windows open ahead, hidden. A new
        // editor, or a new sweep, shows what the editor brings out again (`Quiet` is over).
        PickEvent::Editor { open: true } | PickEvent::Sweep { .. } => {
            with(|layer| layer.editor = true);
            if with(|layer| layer.hear(&event)) {
                strip_changed(cx);
            }
            ready_veil(cx);
        }
        // Settings closed: they stay a while, then go ([`linger`]).
        PickEvent::Editor { open: false } => {
            with(|layer| layer.editor = false);
            settle(cx);
        }
        // The page of a Status bar or a Dock opens, or closes, or `Quiet` hides what the editor
        // brings out: its reserved strip shows, or goes.
        PickEvent::Focus { .. } | PickEvent::Quiet { .. } => {
            if with(|layer| layer.hear(&event)) {
                strip_changed(cx);
            }
        }
        PickEvent::Show { carry, info, .. } => carried(cx, carry, info),
        PickEvent::Layer {
            name,
            places,
            drafts,
            hot,
            under,
            accent,
            info,
            danger,
        } => {
            let colour =
                |colour: Option<String>| colour.as_deref().and_then(crate::pick::parse_accent);
            let look = Look {
                accent: colour(accent),
                info: colour(info),
                danger: colour(danger),
            };
            say(cx, name, places, drafts, hot, under, look);
        }
        _ => {}
    }
}

/// A module is carried to a zone, or no more (`Show`): the layer follows the pointer beneath the
/// surfaces, or lets go.
fn carried(cx: &mut App, carry: Option<String>, info: Option<String>) {
    // A module dragged toward the other objects is carried too, as far as the layer goes: a `Show`
    // that carries nothing does not take that away.
    let carry = carry.or_else(crate::pick::moving_name);
    // The screens are known before the pointer is looked for on them.
    if carry.is_some() && with(|layer| layer.screens.is_empty()) {
        let screens = discover();
        with(|layer| layer.screens = screens);
    }
    with(|layer| {
        let before = layer.carry.is_some();
        layer.carry = carry;
        if let Some(info) = info.as_deref().and_then(crate::pick::parse_accent) {
            layer.look.info = Some(info);
        }
        if layer.carry.is_some() {
            layer.beneath = lowest_surface();
            layer.pointer = cursor().and_then(|cursor| layer.pointer_at(cursor));
        } else if before {
            layer.pointer = None;
            layer.beneath = None;
        }
    });
    settle(cx);
}

/// A module is dragged out of its object toward the others, or no more: the layer carries its
/// name as it does for a Place. It follows the pointer over the whole desktop, beneath the surfaces,
/// and outlines the objects that take the module, which the window the drag started in cannot do
/// once the pointer has left it. The Popup connection that hears `Show` is the layer's; the drag is
/// the host's, in the same process, so it says so directly. Opening a window costs the UI thread
/// 10 ms in release (220 to 300 ms in debug) the first time the pointer is on a screen.
pub(crate) fn moving(cx: &mut App, name: Option<String>) {
    carried(cx, name, None);
}

/// The lowest of the surfaces that are shown (tests: the one the test says).
fn lowest_surface() -> Option<isize> {
    #[cfg(test)]
    if let Some(beneath) = BENEATH.get() {
        return beneath;
    }
    crate::native::lowest_surface()
}

/// The veil may have to come or go: it fades, and the windows follow. A veil that comes waits for
/// nothing here: its windows open after this event ([`bring_veil`]), so that Pick's outlines, drawn
/// by the surfaces from the same events, come first.
fn veil_changed(cx: &mut App) {
    if with(|layer| layer.veil_wanted() && !layer.veil.on()) {
        bring_veil(cx);
        return;
    }
    let reduced = crate::materials::reduced_motion();
    if with(|layer| layer.follow_veil(Instant::now(), reduced)) {
        fade_veil(cx);
    }
    settle(cx);
}

/// Opens the windows of the veil, one per turn of the UI thread (opening one costs it 10 ms in
/// release, 220 to 300 in debug), the pointer's screen first: the veil comes in on it as soon as its
/// window is there, and on each other screen as its window is seated. Windows kept from an earlier
/// Pick ([`linger`]) need no opening: the veil comes at the first turn. One task at a time; it stops
/// when the veil is no longer wanted.
fn bring_veil(cx: &mut App) {
    if with(|layer| std::mem::replace(&mut layer.veil_opening, true)) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            gpui::Timer::after(VEIL_TURN).await;
            let done = cx
                .update(|cx| {
                    if !with(|layer| layer.veil_wanted()) {
                        with(|layer| layer.veil_opening = false);
                        return true;
                    }
                    if with(|layer| layer.screens.is_empty()) {
                        let screens = discover();
                        with(|layer| layer.screens = screens);
                    }
                    let next = with(|layer| layer.next_veil_screen(cursor()));
                    if let Some(index) = next {
                        open_one(cx, index);
                    }
                    // The veil comes in as soon as the first window is there.
                    let reduced = crate::materials::reduced_motion();
                    let came = with(|layer| {
                        layer.veil_shown = true;
                        layer.follow_veil(Instant::now(), reduced)
                    });
                    if came {
                        fade_veil(cx);
                    }
                    settle(cx);
                    let more = with(|layer| layer.next_veil_screen(None).is_some());
                    if !more {
                        with(|layer| layer.veil_opening = false);
                    }
                    !more
                })
                .unwrap_or(true);
            if done {
                break;
            }
        }
    })
    .detach();
}

/// Windows kept from an earlier Pick ([`linger`]) whose screens have changed since (one came, went
/// or moved) are closed first: the layer reads the screens again.
fn forget_moved_screens(cx: &mut App) {
    let kept: Option<Vec<(String, MonitorBounds)>> = with(|layer| {
        layer
            .screens
            .iter()
            .any(|screen| screen.window.is_some())
            .then(|| {
                layer
                    .screens
                    .iter()
                    .map(|screen| (screen.candidate.device.clone(), screen.bounds))
                    .collect()
            })
    });
    let Some(kept) = kept else {
        return;
    };
    let now: Vec<(String, MonitorBounds)> = crate::monitor::screens()
        .into_iter()
        .map(|(candidate, target)| (candidate.device, target.bounds))
        .collect();
    if now != kept {
        // Settings is still open: the windows are opened again on the new screens.
        let editor = with(|layer| layer.editor);
        close_all(cx);
        with(|layer| layer.editor = editor);
    }
}

/// Opens the windows of the veil ahead, hidden, one every [`WARM`] (opening one costs the UI thread
/// 10 ms in release, 220 to 300 in debug), while Settings is open and nothing else opens them: the
/// first `Select on desktop` then shows the veil on every screen at once. They take no click and
/// draw nothing while hidden; the task stops once each screen has its window, when Settings closes
/// or when `Select on desktop` opens them itself ([`bring_veil`]).
fn ready_veil(cx: &mut App) {
    if with(|layer| std::mem::replace(&mut layer.readying, true)) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            gpui::Timer::after(WARM).await;
            let more = cx
                .update(|cx| {
                    let go_on = with(|layer| layer.editor && !layer.veil_opening);
                    if !go_on {
                        return false;
                    }
                    if with(|layer| layer.screens.is_empty()) {
                        let screens = discover();
                        with(|layer| layer.screens = screens);
                    }
                    if let Some(index) = with(|layer| layer.next_veil_screen(None)) {
                        open_one(cx, index);
                        seat_and_show(cx);
                    }
                    with(|layer| layer.next_veil_screen(None).is_some())
                })
                .unwrap_or(false);
            if !more {
                with(|layer| layer.readying = false);
                break;
            }
        }
    })
    .detach();
}

/// The layer fell idle with the windows of the veil open: they are hidden now and closed after
/// [`LINGER`](crate::pick_veil::LINGER), unless the layer is needed again meanwhile.
fn linger(cx: &mut App) {
    let idle = with(|layer| {
        layer.idles += 1;
        layer.idles
    });
    cx.spawn(async move |cx| {
        gpui::Timer::after(crate::pick_veil::LINGER).await;
        let _ = cx.update(|cx| {
            // Settings open keeps them: it lingers again once it closes.
            let still =
                with(|layer| layer.idles == idle && layer.idle(Instant::now()) && !layer.editor);
            if still {
                close_all(cx);
            }
        });
    })
    .detach();
}

/// Repaints the veil while it comes in or goes away, then settles the windows (a veil that went
/// away hides them). One task at a time, bounded by the fade.
fn fade_veil(cx: &mut App) {
    if with(|layer| std::mem::replace(&mut layer.veil_fading, true)) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            gpui::Timer::after(POLL).await;
            let more = cx
                .update(|cx| {
                    notify_all(cx);
                    let more = with(|layer| layer.veil.fading(Instant::now()));
                    if !more {
                        with(|layer| layer.veil_fading = false);
                        settle(cx);
                    }
                    more
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        }
    })
    .detach();
}

/// The button that carried a module from Settings' tray was let go: the module lands where
/// the pointer stands, or the carry is cancelled. Nothing without a carry of Settings'.
fn released() {
    if !crate::pick::carries_place() {
        return;
    }
    match crate::pick::carry_click(cursor()) {
        Some((surface, to)) => tell(method::PLACED, PickEvent::Placed { surface, to }),
        None => tell(method::CANCEL, PickEvent::Cancel),
    }
}

/// Pick ended: nothing is placed any more; the windows go unless a draft keeps them.
fn end(cx: &mut App) {
    let reduced = crate::materials::reduced_motion();
    let fading = with(|layer| {
        layer.pick_on = false;
        layer.veil_asked = false;
        layer.follow_veil(Instant::now(), reduced)
    });
    if fading {
        fade_veil(cx);
    }
    with(|layer| {
        layer.pick_on = false;
        layer.places.clear();
        layer.carry = None;
        layer.beneath = None;
        layer.keyboard = None;
        layer.told_hot = None;
        layer.snap = None;
    });
    settle(cx);
}

/// A Status bar or a Dock moved, or changed the strip it reserves (a preview of its edge, thickness,
/// reserved space or reservation): the strip of the page that is open follows at once. Nothing when no
/// such page is open.
pub fn object_moved(cx: &mut App) {
    if with(|layer| layer.strip.is_some()) {
        strip_changed(cx);
    }
}

/// The reserved strip shows, moves or goes: the screens are read if they are not yet, and the windows
/// follow.
fn strip_changed(cx: &mut App) {
    with(Layer::read_strip);
    if with(|layer| layer.strip_seat.is_some() && layer.screens.is_empty()) {
        let screens = discover();
        with(|layer| layer.screens = screens);
    }
    settle(cx);
}

/// The object whose page is open changed its level (a Dock that windows can cover, held above them
/// while it is edited, or let go): the strip's window takes its place just above it again.
pub fn object_level_changed(cx: &mut App) {
    if with(|layer| layer.strip_shows()) {
        seat_and_show(cx);
    }
}

/// Closes every window and forgets everything: the editor is gone.
pub fn close_all(cx: &mut App) {
    let windows = with(|layer| {
        let windows: Vec<_> = layer
            .screens
            .iter_mut()
            .filter_map(|screen| screen.window.take())
            .collect();
        *layer = Layer::default();
        windows
    });
    for window in windows {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    // No veil any more: a Dock under the windows goes back under them.
    cx.spawn(async move |_| raise_all_under(false)).detach();
}

/// A new layer, which replaces the one before.
fn say(
    cx: &mut App,
    name: String,
    places: Vec<Place>,
    drafts: Vec<Place>,
    hot: Option<usize>,
    under: Option<i64>,
    look: Look,
) {
    // The screens are known before the pointer is looked for on them.
    if (!places.is_empty() || !drafts.is_empty()) && with(|layer| layer.screens.is_empty()) {
        let screens = discover();
        with(|layer| layer.screens = screens);
    }
    with(|layer| {
        let hot_before = layer.hot();
        let same = layer.places == places;
        layer.name = name;
        layer.places = places;
        layer.drafts = drafts;
        layer.under = under.and_then(|under| isize::try_from(under).ok());
        layer.look = look;
        if !same {
            layer.keyboard = None;
            layer.told_hot = None;
        }
        // A `hot` that is new is the keyboard's: it holds until the pointer moves.
        if hot != layer.told_hot {
            layer.told_hot = hot;
            layer.keyboard = hot.map(|place| Keyboard {
                place,
                cursor: cursor(),
            });
        }
        let now = Instant::now();
        let reduced = crate::materials::reduced_motion();
        let before = layer.ghost(now, reduced);
        layer.pointer = cursor().and_then(|cursor| layer.pointer_at(cursor));
        layer.retarget(before.as_ref(), hot_before, now);
    });
    settle(cx);
}

/// Brings the windows to what the layer needs: opened when something is to be said, shown or hidden,
/// transparent to the clicks while nothing is placed, kept beneath the editor; closed when the layer
/// has nothing to say and Pick is off.
fn settle(cx: &mut App) {
    let (visible, idle, keep, polling) = with(|layer| {
        let idle = layer.idle(Instant::now());
        (
            layer.visible(),
            idle,
            // The windows of a veil stay a while, hidden, for the next `Select on desktop`, and
            // so do those readied while Settings is open.
            idle && layer.kept(),
            layer.taking() && !layer.polling,
        )
    });
    if idle && !keep {
        close_all(cx);
        return;
    }
    if keep {
        linger(cx);
    }
    if visible {
        open_missing(cx, false);
        warm_up(cx);
    }
    if polling {
        poll_pointer(cx);
    }
    if with(|layer| layer.strip_only()) {
        keep_strip_over(cx);
    }
    notify_all(cx);
    seat_and_show(cx);
}

/// Seats the windows just opened and shows, hides and orders them as the layer needs. The Win32 side
/// changes windows, which GPUI answers synchronously: it runs outside any borrow of the application.
fn seat_and_show(cx: &mut App) {
    cx.spawn(async move |cx| {
        fit_fresh(cx);
        apply();
    })
    .detach();
}

/// Opening a window costs the UI thread 10 ms in release and 220 to 300 ms in debug (GPUI makes its
/// renderer for it; the first measures, the time of each opening is logged), so the screens
/// that wait their turn are opened one by one while the user reads the column, and the first one at
/// once: the screen of the pointer, or of the place the keyboard stands on, or of a draft.
fn warm_up(cx: &mut App) {
    if with(|layer| layer.warming || layer.screens.iter().all(|screen| screen.window.is_some())) {
        return;
    }
    with(|layer| layer.warming = true);
    cx.spawn(async move |cx| {
        loop {
            gpui::Timer::after(WARM).await;
            let more = cx
                .update(|cx| {
                    if !with(|layer| layer.visible()) {
                        with(|layer| layer.warming = false);
                        return false;
                    }
                    open_missing(cx, true);
                    seat_and_show(cx);
                    let more = with(|layer| layer.screens.iter().any(|s| s.window.is_none()));
                    if !more {
                        with(|layer| layer.warming = false);
                    }
                    more
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        }
    })
    .detach();
}

/// The views repaint.
fn notify_all(cx: &mut App) {
    let windows: Vec<_> = with(|layer| {
        layer
            .screens
            .iter()
            .filter_map(|screen| screen.window)
            .collect()
    });
    for window in windows {
        let _ = window.update(cx, |_, _, cx| cx.notify());
    }
}

// ---------------------------------------------------------------------------------------------
// The pointer
// ---------------------------------------------------------------------------------------------

/// Reads the pointer at every frame while something is placed.
fn poll_pointer(cx: &mut App) {
    with(|layer| layer.polling = true);
    cx.spawn(async move |cx| {
        loop {
            gpui::Timer::after(POLL).await;
            let keep = cx
                .update(|cx| {
                    if !with(|layer| layer.taking()) {
                        with(|layer| layer.polling = false);
                        return false;
                    }
                    let reduced = crate::materials::reduced_motion();
                    let cursor = cursor();
                    let mut screens = with(|layer| {
                        if layer.carrying() {
                            layer.move_carried(cursor)
                        } else {
                            layer.move_pointer(cursor, Instant::now(), reduced)
                        }
                    });
                    // A carried module is aimed from the same reading: the surfaces open or close
                    // their zones, and the outlines around follow.
                    if with(|layer| layer.carrying()) && crate::pick::carry_tick(cx, cursor) {
                        screens = (0..with(|layer| layer.screens.len())).collect();
                    }
                    // A surface that rises again, or comes, changes which one is the lowest.
                    let reordered = with(|layer| {
                        let due = layer.carrying()
                            && layer.ordered.is_none_or(|at| at.elapsed() >= REORDER);
                        if !due {
                            return false;
                        }
                        layer.ordered = Some(Instant::now());
                        let lowest = lowest_surface();
                        let changed = lowest.is_some() && lowest != layer.beneath;
                        layer.beneath = lowest.or(layer.beneath);
                        changed
                    });
                    if reordered {
                        seat_and_show(cx);
                    }
                    // The pointer reached a screen that had no window yet.
                    if open_missing(cx, false) {
                        seat_and_show(cx);
                    }
                    repaint(cx, &screens);
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        }
    })
    .detach();
}

/// The views of these screens repaint.
fn repaint(cx: &mut App, screens: &[usize]) {
    for screen in screens {
        let window = with(|layer| layer.screens.get(*screen).and_then(|screen| screen.window));
        if let Some(window) = window {
            let _ = window.update(cx, |_, _, cx| cx.notify());
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The windows
// ---------------------------------------------------------------------------------------------

/// Reads the screens, once per layer.
fn discover() -> Vec<Screen> {
    crate::monitor::screens()
        .into_iter()
        .map(|(candidate, target)| {
            let scale = scale_of(target.bounds);
            Screen {
                candidate,
                bounds: target.bounds,
                display: target.index,
                scale,
                window: None,
                hwnd: None,
                shown: false,
                transparent: false,
                veiled: false,
            }
        })
        .collect()
}

/// Physical pixels per logical pixel of the screen `bounds`.
fn scale_of(bounds: MonitorBounds) -> f32 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (mut dpi, mut unused) = (96, 96);
    // SAFETY: Win32 state reads on local values.
    unsafe {
        let monitor = MonitorFromPoint(
            POINT {
                x: bounds.x + bounds.width / 2,
                y: bounds.y + bounds.height / 2,
            },
            MONITOR_DEFAULTTOPRIMARY,
        );
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
    }
    dpi.max(1) as f32 / 96.
}

/// Opens, hidden, the windows of the screens that have none and are needed now; with `one`, the first
/// of those that have none, needed or not. Whether one opened.
fn open_missing(cx: &mut App, one: bool) -> bool {
    if with(|layer| layer.screens.is_empty()) {
        let screens = discover();
        with(|layer| layer.screens = screens);
    }
    let missing: Vec<usize> = with(|layer| {
        layer
            .screens
            .iter()
            .enumerate()
            .filter(|(index, screen)| screen.window.is_none() && (one || layer.needed(*index)))
            .map(|(index, _)| index)
            .take(if one { 1 } else { usize::MAX })
            .collect()
    });
    let opened = !missing.is_empty();
    for index in missing {
        open_one(cx, index);
    }
    opened
}

/// Opens the window of the screen `index`, hidden, and logs the time it took.
fn open_one(cx: &mut App, index: usize) {
    let started = Instant::now();
    let Some(window) = open_window(cx, index) else {
        return;
    };
    let took = started.elapsed().as_secs_f32() * 1000.;
    let device = with(|layer| {
        layer.screens[index].window = Some(window);
        layer.screens[index].candidate.device.clone()
    });
    eprintln!("[loof-gpui-host] pick layer opened: {device} in {took:.0} ms");
    #[cfg(test)]
    OPENED.with_borrow_mut(|opened| opened.push((device, took)));
}

/// Opens the window of the screen `index`: hidden, transparent, without the focus.
fn open_window(cx: &mut App, index: usize) -> Option<WindowHandle<LayerView>> {
    let display = with(|layer| layer.screens[index].display);
    let display = display
        .and_then(|number| {
            cx.displays()
                .into_iter()
                .find(|display| u32::from(display.id()) == number)
        })
        .or_else(|| cx.primary_display())?;
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(display.bounds())),
            display_id: Some(display.id()),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        |window, cx| {
            window.set_window_title("gloof place");
            crate::native::make_shell_surface(window);
            // The client area is the whole window: no border of the screen is left uncovered.
            if let Some(hwnd) = crate::native::hwnd_of(window) {
                crate::native::fill_client_area(hwnd);
            }
            cx.new(|_| LayerView { screen: index })
        },
    )
    .map_err(|error| eprintln!("[loof-gpui-host] pick layer not opened: {error}"))
    .ok()
}

/// Seats the windows that were just opened on their screens, in physical pixels at the scale of each.
fn fit_fresh(cx: &mut gpui::AsyncApp) {
    let fresh: Vec<(usize, WindowHandle<LayerView>)> = with(|layer| {
        layer
            .screens
            .iter()
            .enumerate()
            .filter(|(_, screen)| screen.hwnd.is_none())
            .filter_map(|(index, screen)| screen.window.map(|window| (index, window)))
            .collect()
    });
    for (index, window) in fresh {
        let hwnd = window
            .update(cx, |_, window, _| crate::native::hwnd_of(window))
            .ok()
            .flatten();
        let Some(hwnd) = hwnd else {
            continue;
        };
        let bounds = with(|layer| layer.screens[index].bounds);
        fit(hwnd, bounds);
        with(|layer| layer.screens[index].hwnd = Some(hwnd));
    }
}

/// Seats the window on the screen `bounds`, the whole monitor. The first move makes the window
/// change scale (`WM_DPICHANGED`, which resizes it its own way); the second sets the exact size at
/// the new one.
fn fit(hwnd: isize, bounds: MonitorBounds) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
    let (x, y, width, height) = crate::pick_veil::window_rect(bounds);
    // Tests: beyond every screen, at the size of the screen.
    let (x, y) = if parked() {
        (-30_000 - x, -30_000 - y)
    } else {
        (x, y)
    };
    for _ in 0..2 {
        // SAFETY: the window of this process, on its own thread: position and size only.
        if let Err(error) = unsafe {
            SetWindowPos(
                HWND(hwnd as *mut _),
                None,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        } {
            eprintln!("[loof-gpui-host] pick layer placement: {error}");
            return;
        }
    }
}

/// Shows, hides and orders the windows as the layer needs: shown while there is something to say and
/// the editor is known, transparent to the clicks unless something is placed, beneath the editor.
/// While the veil of `Select on desktop` shows, every window sits where
/// [`pick_veil::seat`](crate::pick_veil::seat) says (under the whole topmost band: every Bar, Dock,
/// popup and the editor's column stay above it), takes the clicks (the veil does nothing with them),
/// and a screen where a surface yields to a full screen, or where a full screen is in front, shows no
/// veil.
fn apply() {
    let now = Instant::now();
    let (visible, veil, only_veil, transparent, editor, beneath, strip_only) = with(|layer| {
        let veil = layer.veil.shows(now);
        (
            layer.visible(),
            veil,
            veil && !layer.placing() && !layer.drafting() && !layer.carrying(),
            !(layer.taking() || veil && layer.veil.on()),
            layer.under,
            layer.above(),
            layer.strip_only(),
        )
    });
    // The strip alone shows on its own screen only: the windows of the others stay hidden.
    let strip_screen = with(|layer| layer.strip().map(|(screen, _)| screen));
    // A Dock that sits under the windows by choice is held above them while the veil shows, so that
    // it stands above the veil like every surface; it goes back under once the veil is gone.
    raise_all_under(veil);
    // The editor stays above the veil: just beneath it when it is an ordinary window.
    let veil_seat =
        veil.then(|| crate::pick_veil::seat(editor.map(|editor| (editor, is_topmost(editor)))));
    // Whether each screen's veil is painted: read from Windows, outside any borrow of the layer.
    let seats: Vec<(usize, bool)> = with(|layer| {
        layer
            .screens
            .iter()
            .enumerate()
            .filter(|(_, screen)| screen.hwnd.is_some())
            .map(|(index, screen)| {
                let b = screen.bounds;
                (index, b.x, b.y, b.x + b.width, b.y + b.height)
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .map(|(index, left, top, right, bottom)| {
        if !veil {
            return (index, false);
        }
        let bounds = (left, top, right, bottom);
        // A surface that yields to a full screen, not one that sits under the windows by choice.
        let yields = surfaces_on(bounds).into_iter().any(yields_to_fullscreen);
        (
            index,
            crate::pick_veil::veiled(yields, !yields && fullscreen_in_front(bounds)),
        )
    })
    .collect();
    let changes: Vec<(isize, bool, bool, bool)> = with(|layer| {
        seats
            .into_iter()
            .filter_map(|(index, veiled)| {
                let screen = layer.screens.get_mut(index)?;
                let hwnd = screen.hwnd?;
                let shown = if veil {
                    // A screen kept only for the veil, where it must not show, is hidden.
                    visible && (veiled || !only_veil)
                } else {
                    visible && beneath.is_some() && (!strip_only || strip_screen == Some(index))
                };
                let change = (
                    hwnd,
                    screen.shown != shown,
                    screen.transparent != transparent,
                    shown,
                );
                screen.shown = shown;
                screen.transparent = transparent;
                screen.veiled = veiled;
                Some(change)
            })
            .collect()
    });
    for (hwnd, show, click_through, shown) in changes {
        if click_through {
            set_transparent(hwnd, transparent);
        }
        match veil_seat {
            Some(crate::pick_veil::Seat::TopOfOrdinary) if shown => {
                seat_on_top_of_the_ordinary(hwnd);
            }
            Some(crate::pick_veil::Seat::Beneath(editor)) if shown => {
                crate::native::seat_beneath(hwnd, editor, true);
            }
            _ => {
                if let Some(beneath) = beneath.filter(|_| shown) {
                    if strip_only {
                        // Just above the object, in its band: the wash lies over a topmost Bar or
                        // Dock and stays topmost with it, above every application window; over a
                        // Dock under the windows it stays under them with it.
                        seat_over(hwnd, beneath);
                    } else {
                        set_beneath(hwnd, beneath);
                    }
                }
                if show && shown {
                    crate::native::show_window(hwnd);
                }
            }
        }
        if show && !shown {
            crate::native::hide_window(hwnd);
        }
    }
}

/// Where the window of the strip goes to lie just above the object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Over {
    /// It already lies right above it.
    Stay,
    /// Just beneath the window that lies above the object, in the same band.
    After(isize),
    /// The object heads its band: at the top of it (`true`: the topmost one).
    TopOf(bool),
}

/// Where the strip's window `hwnd` goes to lie just above an object (`object_topmost`: in the topmost
/// band), from the window right above the object (`previous`, with whether it is topmost). A window
/// of another band above it (the lowest topmost window above an ordinary object) is not one to lie
/// beneath: the strip then heads the object's band.
fn over_seat(hwnd: isize, object_topmost: bool, previous: Option<(isize, bool)>) -> Over {
    match previous {
        Some((window, _)) if window == hwnd => Over::Stay,
        Some((window, topmost)) if topmost == object_topmost => Over::After(window),
        _ => Over::TopOf(object_topmost),
    }
}

/// The band a window must move to before it lies next to another, if any: `Some(true)` into the
/// topmost one, `Some(false)` out of it, `None` when it is already in the other's.
fn band_change(topmost: bool, other_topmost: bool) -> Option<bool> {
    (topmost != other_topmost).then_some(other_topmost)
}

/// Puts the window `hwnd` just above `object` and in the same band of the order: topmost when the
/// object is, ordinary when it is not (inserting an ordinary window among topmost ones does not make
/// it topmost reliably, and a layer window that showed the veil left the topmost band). Nothing when
/// it lies there already: [`keep_strip_over`] calls it twice a second.
fn seat_over(hwnd: isize, object: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GetWindow, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SetWindowPos,
    };
    let object_topmost = is_topmost(object);
    // SAFETY: a read of the order of the windows; a stale handle gives nothing.
    let previous = unsafe { GetWindow(HWND(object as *mut _), GW_HWNDPREV) }
        .ok()
        .filter(|window| !window.is_invalid())
        .map(|window| window.0 as isize)
        .map(|window| (window, is_topmost(window)));
    let place = |after: HWND| {
        // SAFETY: a window of this process, on its own thread: order only.
        let _ = unsafe {
            SetWindowPos(
                HWND(hwnd as *mut _),
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    };
    match over_seat(hwnd, object_topmost, previous) {
        Over::Stay => {}
        Over::After(window) => {
            if let Some(band) = band_change(is_topmost(hwnd), object_topmost) {
                place(if band { HWND_TOPMOST } else { HWND_NOTOPMOST });
            }
            place(HWND(window as *mut _));
        }
        Over::TopOf(true) => place(HWND_TOPMOST),
        Over::TopOf(false) => {
            if is_topmost(hwnd) {
                place(HWND_NOTOPMOST);
            }
            place(HWND_TOP);
        }
    }
}

/// While the strip shows alone, its window is kept just above the object: a Bar or a Dock that
/// takes its level again (a change of foreground, a full screen that ends) rises to the top of its
/// band, over the strip. Twice a second, one read of the order when nothing moved; the task ends with
/// the strip.
fn keep_strip_over(cx: &mut App) {
    if with(|layer| std::mem::replace(&mut layer.strip_kept, true)) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            gpui::Timer::after(REORDER).await;
            let go_on = cx
                .update(|_| with(|layer| layer.strip_only() && layer.strip_view().is_some()))
                .unwrap_or(false);
            if !go_on {
                with(|layer| layer.strip_kept = false);
                break;
            }
            apply();
        }
    })
    .detach();
}

/// Shows the window `hwnd` at the top of the ordinary band (tests: beneath nothing, shown).
fn seat_on_top_of_the_ordinary(hwnd: isize) {
    crate::native::seat_on_top_of_the_ordinary(hwnd, true);
}

/// Whether a full screen of another application is in front on the screen `bounds` (tests: never).
fn fullscreen_in_front(bounds: (i32, i32, i32, i32)) -> bool {
    #[cfg(test)]
    if parked() {
        let _ = bounds;
        return false;
    }
    crate::fullscreen::fullscreen_in_front_on(bounds)
}

/// The surfaces of a screen (tests: none).
fn surfaces_on(bounds: (i32, i32, i32, i32)) -> Vec<isize> {
    #[cfg(test)]
    if parked() {
        let _ = bounds;
        return Vec::new();
    }
    crate::native::surfaces_on(bounds)
}

/// The strip the surface `name` reserves as it shows now (tests: the one the test says).
fn shown_band(name: &str) -> Option<(MonitorBounds, Seat)> {
    #[cfg(test)]
    if parked() {
        return STRIPS.with_borrow(|strips| {
            strips
                .iter()
                .find(|(candidate, ..)| candidate == name)
                .map(|(_, bounds, seat)| (*bounds, *seat))
        });
    }
    crate::seating::shown_band(name)
}

/// The window of the surface `name` (tests: a fixed one).
fn object_window(name: &str) -> Option<isize> {
    #[cfg(test)]
    if parked() {
        let _ = name;
        return Some(7);
    }
    crate::seating::hwnd_of(name)
}

fn is_topmost(hwnd: isize) -> bool {
    #[cfg(test)]
    if parked() {
        let _ = hwnd;
        return true;
    }
    crate::native::is_topmost(hwnd)
}

/// Whether the surface `hwnd` yields to a full screen of its screen (tests: never).
fn yields_to_fullscreen(hwnd: isize) -> bool {
    #[cfg(test)]
    if parked() {
        let _ = hwnd;
        return false;
    }
    crate::foreground::is_covered(hwnd)
}

/// Holds every surface under the windows above them while the veil shows (tests: nothing).
fn raise_all_under(veil: bool) {
    #[cfg(test)]
    if parked() {
        let _ = veil;
        return;
    }
    crate::foreground::raise_all_under(veil);
}

/// The window lets every click through, or takes them. A transparent GPUI window is hit-tested whole,
/// so click-through is the layered style with `WS_EX_TRANSPARENT`.
fn set_transparent(hwnd: isize, on: bool) {
    use windows::Win32::Foundation::{COLORREF, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
        WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };
    let window = HWND(hwnd as *mut _);
    // SAFETY: the window of this process, on its own thread: styles only.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let wanted = if on {
            style | WS_EX_LAYERED.0 as isize | WS_EX_TRANSPARENT.0 as isize
        } else {
            (style | WS_EX_LAYERED.0 as isize) & !(WS_EX_TRANSPARENT.0 as isize)
        };
        SetWindowLongPtrW(window, GWL_EXSTYLE, wanted);
        // Layered, fully opaque: the composition stays what GPUI draws.
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA);
        let _ = SetWindowPos(
            window,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    // Hidden, the window keeps an update region that GPUI cannot clear.
    crate::native::settle_hidden(hwnd);
}

/// Puts the window `hwnd` just beneath `above`, without moving, sizing or activating it.
fn set_beneath(hwnd: isize, above: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    // SAFETY: both are window handles, ours and the editor's; a handle that is not a window is
    // refused by the call, and nothing is read through either.
    if let Err(error) = unsafe {
        SetWindowPos(
            HWND(hwnd as *mut _),
            Some(HWND(above as *mut _)),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    } {
        eprintln!("[loof-gpui-host] pick layer kept beneath the editor: {error}");
    }
}

// ---------------------------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------------------------

/// The view of the window of a screen.
pub(crate) struct LayerView {
    screen: usize,
}

impl LayerView {
    /// A left click at `at`, in the logical pixels of the window: a free place is told, a taken one
    /// and the void are not. A carried module is placed where the pointer of the system names, within
    /// reach of an object: the click that lands in the margin around it, or in the transparent part
    /// of its window, is the layer's; the surface hears the others.
    fn clicked(&self, at: (f32, f32)) {
        if with(|layer| layer.carrying()) {
            if let Some((surface, to)) = crate::pick::carry_click(cursor()) {
                tell(method::PLACED, PickEvent::Placed { surface, to });
            }
            return;
        }
        let place = with(|layer| {
            let index = layer.near(self.screen, at)?;
            layer
                .places
                .get(index)
                .filter(|place| !place.taken)
                .cloned()
        });
        if let Some(place) = place {
            tell(
                method::EDGE_PLACED,
                PickEvent::EdgePlaced {
                    kind: place.kind,
                    monitor: place.monitor,
                    edge: place.edge,
                },
            );
        }
    }
}

/// Sends `event` to Settings through the Popup connection.
fn tell(method: &'static str, event: PickEvent) {
    #[cfg(test)]
    TOLD.with_borrow_mut(|told| told.push((method, event.clone())));
    let Some(link) = crate::popup::untargeted_link() else {
        return;
    };
    crate::pick::tell_event(&link, method, event);
}

impl Render for LayerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = crate::frame_trace::span("render place layer");
        let screen = self.screen;
        // The veil alone points nothing: the arrow stays the arrow.
        let aiming = with(|layer| layer.taking());
        div()
            .id("pick-layer")
            .size_full()
            .when(aiming, |layer| layer.cursor_crosshair())
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, event: &MouseUpEvent, _, _| {
                    view.clicked((f32::from(event.position.x), f32::from(event.position.y)))
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|_, _: &MouseUpEvent, _, _| tell(method::CANCEL, PickEvent::Cancel)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, cx| paint(screen, window, cx),
                )
                .size_full(),
            )
    }
}

/// The colour of a tone.
fn colour(look: Look, tone: Tone) -> Hsla {
    match tone {
        Tone::Info => look.info.unwrap_or_else(|| gpui::rgb(INFO).into()),
        Tone::Danger => look.danger.unwrap_or_else(|| gpui::rgb(DANGER).into()),
    }
}

/// What the surfaces say of a carried module, if one is carried.
fn around() -> Around {
    if with(|layer| layer.carrying()) {
        crate::pick::around(cursor())
    } else {
        Around::default()
    }
}

/// What `screen` shows: the ghost, in the tone of the place it took; the footprints of the draft; the
/// objects that take a carried module, and the module's name at the pointer.
fn paint(screen: usize, window: &mut Window, cx: &mut App) {
    let reduced = crate::materials::reduced_motion();
    let around = around();
    let (scene, look) = with(|layer| {
        (
            layer.scene(screen, Instant::now(), reduced, &around),
            layer.look,
        )
    });
    // The veil first, under everything the layer says: its gradient, band by band.
    let size = window.bounds().size;
    let scale = window.scale_factor();
    let bands = with(|layer| {
        let now = Instant::now();
        let here = layer
            .screens
            .get(screen)
            .is_some_and(|screen| screen.veiled);
        (here && layer.veil.shows(now))
            .then(|| layer.veil.bands(f32::from(size.height), scale, now))
    });
    for band in bands.into_iter().flatten() {
        window.paint_quad(gpui::fill(
            Bounds::new(
                point(px(0.), px(band.top)),
                gpui::size(size.width, px(band.bottom - band.top)),
            ),
            band.colour,
        ));
    }
    let accent = look.accent.unwrap_or_else(crate::pick::accent);
    let info = colour(look, Tone::Info);
    for (rect, radius) in &scene.takes {
        // A thin dashed line a few pixels off the object: the same dashes as its zones, so that the
        // zones that open when the pointer comes close read as the object's own.
        crate::pick::stroke(
            window,
            info,
            Rect {
                x: rect.x - TAKES_GAP,
                y: rect.y - TAKES_GAP,
                w: rect.w + 2. * TAKES_GAP,
                h: rect.h + 2. * TAKES_GAP,
            }
            .bounds(),
            *radius + TAKES_GAP,
            1.,
            gpui::BorderStyle::Dashed,
            Hsla::transparent_black(),
        );
    }
    for tag in &scene.tags {
        let size = window.bounds().size;
        let weight = if tag.bold {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::NORMAL
        };
        crate::pick::paint_pill_weighted(
            window,
            cx,
            info,
            &[(tag.text.as_str(), gpui::white())],
            weight,
            |pill| {
                // Where the tag stands, kept inside the screen (a Status bar's is not cut by it).
                let (x, y) = (px(tag.at.0), px(tag.at.1));
                let left = match tag.align {
                    Align::Middle => x - pill.width / 2.,
                    Align::Left => x,
                    Align::Right => x - pill.width,
                };
                point(
                    left.min(size.width - pill.width).max(px(0.)),
                    (y - pill.height / 2.)
                        .min(size.height - pill.height)
                        .max(px(0.)),
                )
            },
        );
    }
    if let Some((name, (x, y))) = &scene.pill {
        let size = window.bounds().size;
        crate::pick::paint_name_at(window, cx, info, name, |pill| {
            point(
                px(x + PILL_OFFSET).min(size.width - pill.width).max(px(0.)),
                px(y + PILL_OFFSET)
                    .min(size.height - pill.height)
                    .max(px(0.)),
            )
        });
    }
    for (rect, radius) in &scene.drafts {
        crate::pick::stroke(
            window,
            accent,
            rect.bounds(),
            *radius,
            2.,
            gpui::BorderStyle::Dashed,
            accent.opacity(DRAFT_FILL),
        );
        let centre = rect.center();
        crate::pick::paint_pill(
            window,
            cx,
            accent,
            &[
                ("\u{25c6} ", gpui::rgb(DRAFT_MARK).into()),
                ("New", gpui::white()),
            ],
            |pill| point(px(centre.0), px(centre.1)) - point(pill.width / 2., pill.height / 2.),
        );
    }
    if let Some(strip) = &scene.strip {
        // The strip the object reserves, over it: a light wash of `info`, and a firmer line on the
        // side of the desktop, where the windows stop.
        window.paint_quad(gpui::fill(strip.bounds(), info.opacity(STRIP_FILL)));
    }
    if let Some(line) = &scene.strip_line {
        window.paint_quad(gpui::fill(line.bounds(), info.opacity(STRIP_EDGE)));
    }
    if let Some(ghost) = &scene.ghost {
        let tone = colour(look, ghost.tone);
        crate::pick::stroke(
            window,
            tone,
            ghost.rect.bounds(),
            ghost.radius,
            2.,
            gpui::BorderStyle::Solid,
            tone.opacity(GHOST_FILL),
        );
        let centre = ghost.rect.center();
        crate::pick::paint_name_at(window, cx, tone, &ghost.label, |pill| {
            point(px(centre.0), px(centre.1)) - point(pill.width / 2., pill.height / 2.)
        });
    }
    if scene.animating {
        window.request_animation_frame();
    }
}

/// The layer in a state of its own, for the captures: one synthetic screen, no window, the pointer
/// where the picture says.
#[cfg(test)]
pub(crate) mod pictures {
    use super::*;

    #[derive(Clone, Copy)]
    pub(crate) enum Picture {
        /// The ghost follows the pointer, far from every place.
        Far,
        /// Within reach of a free place.
        Free,
        /// Within reach of a place where an object stands.
        Taken,
        /// A draft only: the footprint stays.
        Draft,
    }

    /// The view of the screen the pictures seed.
    pub(crate) fn view() -> LayerView {
        LayerView { screen: 0 }
    }

    /// Seeds the layer for a carried module over a screen of `size` physical pixels whose corner is
    /// at `origin` on the desktop, drawn at `scale`, with the pointer at `at` (logical pixels).
    pub(crate) fn carry(origin: (i32, i32), size: (i32, i32), scale: f32, at: Option<(f32, f32)>) {
        carry_named("Battery", origin, size, scale, at);
    }

    /// [`carry`] for the module `name`.
    pub(crate) fn carry_named(
        name: &str,
        origin: (i32, i32),
        size: (i32, i32),
        scale: f32,
        at: Option<(f32, f32)>,
    ) {
        let mut layer = Layer {
            screens: vec![Screen {
                candidate: Candidate {
                    device: "picture".into(),
                    physical_id: None,
                    primary: true,
                },
                bounds: MonitorBounds {
                    x: origin.0,
                    y: origin.1,
                    width: size.0,
                    height: size.1,
                },
                display: None,
                scale,
                window: None,
                hwnd: None,
                shown: true,
                transparent: false,
                veiled: false,
            }],
            carry: Some(name.into()),
            pick_on: true,
            beneath: Some(1),
            look: Look {
                info: crate::pick::parse_accent("#4cc2ff"),
                ..Look::default()
            },
            ..Layer::default()
        };
        layer.pointer = at.and_then(|(x, y)| {
            layer.pointer_at((
                origin.0 + (x * scale).round() as i32,
                origin.1 + (y * scale).round() as i32,
            ))
        });
        with(|state| *state = layer);
    }

    /// Nothing is carried.
    pub(crate) fn clear() {
        with(|state| *state = Layer::default());
    }

    /// Seeds the layer for `picture` on a screen of `size` physical pixels at scale 1.
    pub(crate) fn show(picture: Picture, size: (i32, i32)) {
        let place = |edge: Side, label: &str, taken: bool| Place {
            kind: "dock".into(),
            monitor: "primary".into(),
            edge,
            thickness: 110.,
            insets: [0., 0.],
            label: label.into(),
            taken,
        };
        let mut layer = Layer {
            screens: vec![Screen {
                candidate: Candidate {
                    device: "picture".into(),
                    physical_id: None,
                    primary: true,
                },
                bounds: MonitorBounds {
                    x: 0,
                    y: 0,
                    width: size.0,
                    height: size.1,
                },
                display: None,
                scale: 1.,
                window: None,
                hwnd: None,
                shown: true,
                transparent: false,
                veiled: false,
            }],
            name: "Dock".into(),
            places: vec![
                place(Side::Bottom, "Bottom", false),
                place(Side::Left, "Left \u{b7} main-dock", true),
            ],
            pick_on: true,
            under: Some(1),
            ..Layer::default()
        };
        let at = match picture {
            Picture::Far => (size.0 / 2, size.1 / 3),
            Picture::Free => (size.0 / 2, size.1 - 150),
            Picture::Taken | Picture::Draft => (90, size.1 / 2),
        };
        if matches!(picture, Picture::Draft) {
            layer.places.clear();
            layer.drafts = vec![place(Side::Bottom, "New", false)];
        } else {
            layer.pointer = layer.pointer_at(at);
        }
        with(|state| *state = layer);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const MONITOR: MonitorBounds = MonitorBounds {
        x: 0,
        y: 0,
        width: 1_920,
        height: 1_080,
    };

    /// Whether the window has an update region waiting for a paint.
    fn has_update_region(hwnd: isize) -> bool {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::Graphics::Gdi::GetUpdateRect;
        let mut rect = RECT::default();
        // SAFETY: a read of the window of this test, on its own thread.
        unsafe { GetUpdateRect(HWND(hwnd as *mut _), Some(&mut rect), false) }.as_bool()
    }

    /// Switching the click-through of a hidden window must leave it nothing to paint: its update
    /// region is one that `ValidateRect` (all GPUI does on `WM_PAINT`) cannot clear, so the message
    /// would come back at once, thousands of times a second.
    #[test]
    fn click_through_of_a_hidden_window_leaves_no_update_region() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
            WS_EX_TOPMOST, WS_POPUP,
        };
        use windows::core::w;
        // SAFETY: a window of this test, created hidden and destroyed before it ends.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST,
                w!("STATIC"),
                w!("pick layer test"),
                WS_POPUP,
                0,
                0,
                400,
                300,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a hidden window");
        let hwnd = window.0 as isize;
        for on in [true, false, true] {
            set_transparent(hwnd, on);
            assert!(
                !has_update_region(hwnd),
                "click-through {on}: the hidden window waits for a paint"
            );
        }
        // SAFETY: the window created above.
        let _ = unsafe { DestroyWindow(window) };
    }

    fn screen(device: &str, primary: bool, bounds: MonitorBounds, scale: f32) -> Screen {
        Screen {
            candidate: Candidate {
                device: device.into(),
                physical_id: None,
                primary,
            },
            bounds,
            display: None,
            scale,
            window: None,
            hwnd: None,
            shown: false,
            transparent: false,
            veiled: false,
        }
    }

    fn place(edge: Side, taken: bool) -> Place {
        Place {
            kind: "dock".into(),
            monitor: "primary".into(),
            edge,
            thickness: 100.,
            insets: [0., 0.],
            label: format!("{edge:?}"),
            taken,
        }
    }

    /// A layer on one 1920 x 1080 screen at scale 1, with a free bottom edge and a taken left one.
    fn layer() -> Layer {
        Layer {
            screens: vec![screen(r"\\.\DISPLAY1", true, MONITOR, 1.)],
            name: "Dock".into(),
            places: vec![place(Side::Bottom, false), place(Side::Left, true)],
            ..Layer::default()
        }
    }

    fn now() -> Instant {
        Instant::now()
    }

    /// Nothing around: no module is carried.
    fn no_one() -> Around {
        Around::default()
    }

    /// The strip an object reserves runs along its whole edge, as thick as the band, in logical
    /// pixels of its screen, wherever that screen is and at any scale; a side one stops at the bands
    /// kept at the top and the bottom.
    #[test]
    fn the_reserved_strip_runs_along_the_edge_as_thick_as_the_band() {
        let seat = |edge, thickness, insets| Seat {
            edge,
            thickness,
            insets,
        };
        let rect = |x, y, w, h| Rect { x, y, w, h };
        assert_eq!(
            strip_rect(seat(Edge::Bottom, 64., (0., 0.)), MONITOR, 1.),
            rect(0., 1_016., 1_920., 64.)
        );
        assert_eq!(
            strip_rect(seat(Edge::Top, 40., (0., 0.)), MONITOR, 1.),
            rect(0., 0., 1_920., 40.)
        );
        assert_eq!(
            strip_rect(seat(Edge::Left, 80., (40., 64.)), MONITOR, 1.),
            rect(0., 40., 80., 976.)
        );
        assert_eq!(
            strip_rect(seat(Edge::Right, 80., (0., 0.)), MONITOR, 1.),
            rect(1_840., 0., 80., 1_080.)
        );
        // A screen on the left of the main one, at 150 %: logical pixels of that screen.
        let left = MonitorBounds {
            x: -2_880,
            y: -200,
            width: 2_880,
            height: 1_620,
        };
        assert_eq!(
            strip_rect(seat(Edge::Bottom, 64., (0., 0.)), left, 1.5),
            rect(0., 1_016., 1_920., 64.)
        );
        assert_eq!(
            strip_rect(seat(Edge::Left, 64., (32., 0.)), left, 1.5),
            rect(0., 32., 64., 1_048.)
        );
    }

    /// The strip shows while the page of a Status bar or a Dock that reserves space is open, on
    /// its screen only, over the object; `Quiet`, another page, or no reservation take it away.
    #[test]
    fn the_strip_shows_while_the_page_of_an_object_that_reserves_is_open() {
        keep_off_the_screens_for_test();
        STRIPS.with_borrow_mut(|strips| {
            *strips = vec![(
                "main-dock".to_owned(),
                MONITOR,
                Seat {
                    edge: Edge::Bottom,
                    thickness: 64.,
                    insets: (0., 0.),
                },
            )]
        });
        let other = MonitorBounds {
            x: 1_920,
            ..MONITOR
        };
        let mut layer = Layer {
            screens: vec![
                screen(r"\\.\DISPLAY1", true, MONITOR, 1.),
                screen(r"\\.\DISPLAY2", false, other, 1.),
            ],
            ..Layer::default()
        };
        assert!(layer.idle(now()), "no page open: nothing to show");
        layer.strip = Some("main-dock".to_owned());
        layer.read_strip();
        let shown = layer.scene(0, now(), false, &no_one()).strip;
        assert_eq!(
            shown,
            Some(Rect {
                x: 0.,
                y: 1_016.,
                w: 1_920.,
                h: 64.
            })
        );
        assert_eq!(layer.scene(1, now(), false, &no_one()).strip, None);
        assert!(layer.visible() && !layer.idle(now()) && !layer.taking());
        assert_eq!(layer.above(), Some(7), "seated against the object");
        // Its line on the side of the desktop: the top of a band at the foot.
        assert_eq!(
            layer.scene(0, now(), false, &no_one()).strip_line,
            Some(Rect {
                x: 0.,
                y: 1_016.,
                w: 1_920.,
                h: 1.
            })
        );
        assert!(layer.needed(0) && !layer.needed(1));
        // `Hold to compare`, leaving the editor: gone, and back.
        layer.quiet = true;
        layer.read_strip();
        assert_eq!(layer.scene(0, now(), false, &no_one()).strip, None);
        assert!(layer.idle(now()));
        layer.quiet = false;
        layer.read_strip();
        assert!(layer.scene(0, now(), false, &no_one()).strip.is_some());
        // An object that reserves nothing (a floating Dock, an auto-hiding one) shows none.
        layer.strip = Some("side-dock".to_owned());
        layer.read_strip();
        assert_eq!(layer.scene(0, now(), false, &no_one()).strip, None);
        assert!(layer.idle(now()));
        STRIPS.with_borrow_mut(Vec::clear);
    }

    /// The owner's run of 20 Nov (nothing seen): the strip as the editor's events really set it,
    /// one after the other, through what the Popup connection hears (`hear`), not by setting the
    /// layer's fields. A `Quiet` left by an editor that closed, or by leaving Carve, used to hide the
    /// strip of every page of the next editor: a new editor or a new sweep shows it again.
    #[test]
    fn what_the_strip_shows_follows_the_events_of_the_editor() {
        keep_off_the_screens_for_test();
        let bottom = |thickness| Seat {
            edge: Edge::Bottom,
            thickness,
            insets: (0., 0.),
        };
        STRIPS.with_borrow_mut(|strips| {
            *strips = vec![
                (
                    "main-bar".to_owned(),
                    MONITOR,
                    Seat {
                        edge: Edge::Top,
                        thickness: 32.,
                        insets: (0., 0.),
                    },
                ),
                ("main-dock".to_owned(), MONITOR, bottom(64.)),
            ]
        });
        // Settings asks for the strip (`strip`) while the user works in `Position` or `Visibility`.
        let asked = |node: &str, instance: Option<&str>, strip: bool| PickEvent::Focus {
            target: Some(loof_ipc::pick::Target {
                node: node.into(),
                instance: instance.map(str::to_owned),
            }),
            accent: None,
            also: Vec::new(),
            release: false,
            strip,
        };
        let focus = |node: &str, instance: Option<&str>| asked(node, instance, true);
        let none = PickEvent::Focus {
            target: None,
            accent: None,
            also: Vec::new(),
            release: false,
            strip: false,
        };
        let mut layer = Layer {
            screens: vec![screen(r"\\.\DISPLAY1", true, MONITOR, 1.)],
            editor: true,
            ..Layer::default()
        };
        let hear = |layer: &mut Layer, event: PickEvent| {
            if layer.hear(&event) {
                layer.read_strip();
            }
            layer.strip_view()
        };
        let strip = |y: f32, h: f32| {
            Some((
                0,
                Rect {
                    x: 0.,
                    y,
                    w: 1_920.,
                    h,
                },
                7,
            ))
        };
        // The page of a reserving Status bar, as a Dock's: its band at the top; no longer
        // asked for, it goes.
        assert_eq!(
            hear(&mut layer, focus("bar", Some("main-bar"))),
            strip(0., 32.)
        );
        assert_eq!(
            hear(&mut layer, asked("bar", Some("main-bar"), false)),
            None
        );
        assert!(layer.idle(now()));
        // The page of a reserving Dock, its `Position` or `Visibility` worked on: its band at the foot.
        assert_eq!(
            hear(&mut layer, focus("dock", Some("main-dock"))),
            strip(1_016., 64.)
        );
        assert!(layer.strip_only() && layer.visible());
        // The same page, the pointer gone to `Appearance` (or `Move` begun): Settings no longer
        // asks, the strip goes; asked again, it comes back.
        assert_eq!(
            hear(&mut layer, asked("dock", Some("main-dock"), false)),
            None
        );
        assert!(layer.idle(now()));
        assert_eq!(
            hear(&mut layer, focus("dock", Some("main-dock"))),
            strip(1_016., 64.)
        );
        // A Dock that reserves nothing, a type without a name, a module's node: none.
        assert_eq!(hear(&mut layer, focus("dock", Some("side-dock"))), None);
        assert_eq!(hear(&mut layer, focus("dock", None)), None);
        assert_eq!(
            hear(&mut layer, focus("modules.cpu", Some("main-dock"))),
            None
        );
        assert!(layer.idle(now()));
        // `Quiet` hides it and brings it back.
        hear(&mut layer, focus("dock", Some("main-dock")));
        assert_eq!(hear(&mut layer, PickEvent::Quiet { visible: false }), None);
        assert!(layer.idle(now()));
        assert!(hear(&mut layer, PickEvent::Quiet { visible: true }).is_some());
        // Released: another page, or the editor closing (`Focus` with nothing, then `Quiet`).
        assert_eq!(hear(&mut layer, none.clone()), None);
        assert_eq!(hear(&mut layer, PickEvent::Quiet { visible: false }), None);
        assert!(layer.idle(now()));
        // The next editor opens while the windows linger: its first page shows the strip.
        hear(&mut layer, PickEvent::Editor { open: true });
        assert_eq!(
            hear(&mut layer, focus("dock", Some("main-dock"))),
            strip(1_016., 64.)
        );
        // Leaving Carve hides it; coming back through a new sweep shows it again.
        assert_eq!(hear(&mut layer, PickEvent::Quiet { visible: false }), None);
        let sweep = PickEvent::Sweep {
            accent: None,
            calling: None,
            outline: Vec::new(),
        };
        assert!(hear(&mut layer, sweep).is_some());
        // Nothing to see without the window of the object to lie beneath.
        let mut alone = Layer {
            strip: Some("main-dock".to_owned()),
            ..Layer::default()
        };
        alone.read_strip();
        assert_eq!(alone.strip_view(), None, "no screen known yet");
        STRIPS.with_borrow_mut(Vec::clear);
    }

    /// Owner's review of 23 Nov: Settings decides, the layer draws. A Dock or a Bar with a
    /// name when asked for; not asked for, a type, another node, no target (released): none.
    #[test]
    fn the_strip_is_a_docks_or_a_bars_and_only_when_settings_asks_for_it() {
        let target = |node: &str, instance: Option<&str>| loof_ipc::pick::Target {
            node: node.into(),
            instance: instance.map(str::to_owned),
        };
        let bar = target("bar", Some("main-bar"));
        let dock = target("dock", Some("main-dock"));
        assert_eq!(strip_object(Some(&bar), true), Some("main-bar".to_owned()));
        assert_eq!(strip_object(Some(&bar), false), None);
        assert_eq!(
            strip_object(Some(&target("launcher", Some("x"))), true),
            None
        );
        assert_eq!(
            strip_object(Some(&dock), true),
            Some("main-dock".to_owned())
        );
        assert_eq!(strip_object(Some(&dock), false), None);
        assert_eq!(strip_object(Some(&target("dock", None)), true), None);
        assert_eq!(strip_object(None, true), None);
    }

    /// The strip's window lies just above its object, in the object's band: right beneath the
    /// window above the object when that one is of the same band, at the head of the band when the
    /// object heads it (or when the window above is a topmost one over an ordinary Dock), unmoved when
    /// it lies there already; into the topmost band over a topmost Bar or Dock (a window that showed
    /// the veil left it), out of it over a Dock that windows cover.
    #[test]
    fn the_strip_window_lies_just_above_its_object_in_its_band() {
        const STRIP: isize = 5;
        assert_eq!(over_seat(STRIP, true, Some((STRIP, true))), Over::Stay);
        assert_eq!(over_seat(STRIP, true, Some((9, true))), Over::After(9));
        assert_eq!(over_seat(STRIP, true, None), Over::TopOf(true));
        assert_eq!(over_seat(STRIP, false, Some((9, false))), Over::After(9));
        assert_eq!(over_seat(STRIP, false, Some((9, true))), Over::TopOf(false));
        assert_eq!(over_seat(STRIP, false, None), Over::TopOf(false));
        assert_eq!(band_change(false, true), Some(true));
        assert_eq!(band_change(true, false), Some(false));
        assert_eq!(band_change(true, true), None);
        assert_eq!(band_change(false, false), None);
    }

    /// The line of the strip runs on its side of the desktop, the inner boundary of the
    /// reservation, one pixel thick, whatever the edge.
    #[test]
    fn the_line_of_the_strip_is_on_the_side_of_the_desktop() {
        let strip = Rect {
            x: 0.,
            y: 1_016.,
            w: 1_920.,
            h: 64.,
        };
        let line = |x, y, w, h| Rect { x, y, w, h };
        assert_eq!(
            inner_line(strip, Edge::Bottom),
            line(0., 1_016., 1_920., 1.)
        );
        let top = Rect { y: 0., ..strip };
        assert_eq!(inner_line(top, Edge::Top), line(0., 63., 1_920., 1.));
        let left = line(0., 40., 80., 1_000.);
        assert_eq!(inner_line(left, Edge::Left), line(79., 40., 1., 1_000.));
        let right = line(1_840., 0., 80., 1_080.);
        assert_eq!(inner_line(right, Edge::Right), line(1_840., 0., 1., 1_080.));
    }

    #[test]
    fn a_footprint_is_the_seat_of_its_object_in_the_logical_pixels_of_its_screen() {
        let mut layer = layer();
        layer.screens[0].scale = 1.5;
        layer.screens[0].bounds = MonitorBounds {
            x: 1_920,
            y: 0,
            width: 2_880,
            height: 1_620,
        };
        let bottom = layer.footprint(&layer.places[0]).expect("a footprint");
        assert_eq!(bottom.0, 0);
        // 100 logical pixels thick at the bottom, the whole width of the screen, from its corner.
        assert_eq!(
            bottom.1,
            Rect {
                x: 0.,
                y: 980.,
                w: 1_920.,
                h: 100.
            }
        );
        let mut left = place(Side::Left, false);
        left.insets = [40., 24.];
        let left = layer.footprint(&left).expect("a footprint");
        assert_eq!(
            left.1,
            Rect {
                x: 0.,
                y: 40.,
                w: 100.,
                h: 1_016.
            }
        );
    }

    #[test]
    fn a_place_whose_screen_is_gone_has_no_footprint() {
        let layer = layer();
        let mut gone = place(Side::Top, false);
        gone.monitor = "edid:GONE".into();
        assert!(layer.footprint(&gone).is_none());
    }

    #[test]
    fn nothing_is_lit_far_from_a_place_and_the_ghost_follows_the_pointer() {
        let mut layer = layer();
        let moved = layer.move_pointer(Some((960, 400)), now(), false);
        assert_eq!(moved, [0]);
        assert_eq!(layer.hot(), None);
        let ghost = layer.ghost(now(), false).expect("a ghost");
        assert_eq!(
            (ghost.snapped, ghost.tone, ghost.label.as_str()),
            (false, Tone::Info, "Dock")
        );
        assert_eq!(ghost.rect, Rect::centered((960., 400.), GHOST_DOCK));
        // The same spot again changes nothing; another one moves the ghost.
        assert!(
            layer
                .move_pointer(Some((960, 400)), now(), false)
                .is_empty()
        );
        assert_eq!(layer.move_pointer(Some((900, 400)), now(), false), [0]);
    }

    #[test]
    fn within_reach_of_a_free_place_the_ghost_takes_its_footprint_in_info() {
        let mut layer = layer();
        // 60 px above the bottom footprint (which starts at 980): within 96.
        layer.move_pointer(Some((960, 920)), now(), false);
        assert_eq!(layer.hot(), Some(0));
        let ghost = layer
            .ghost(now() + Duration::from_millis(500), false)
            .unwrap();
        assert!(ghost.snapped);
        assert_eq!(ghost.tone, Tone::Info);
        assert_eq!(ghost.label, "Bottom");
        assert_eq!(
            ghost.rect,
            Rect {
                x: 0.,
                y: 980.,
                w: 1_920.,
                h: 100.
            }
        );
        // 120 px away: out of reach again.
        layer.move_pointer(Some((960, 860)), now(), false);
        assert_eq!(layer.hot(), None);
    }

    #[test]
    fn a_taken_place_is_lit_in_danger_with_its_occupant_and_never_clicked() {
        let mut layer = layer();
        layer.places[1].label = "Left \u{b7} main-dock".into();
        layer.move_pointer(Some((30, 500)), now(), false);
        assert_eq!(layer.hot(), Some(1));
        let ghost = layer.ghost(now(), false).unwrap();
        assert_eq!(ghost.tone, Tone::Danger);
        assert_eq!(ghost.label, "Left \u{b7} main-dock");
        // The view tells the click on the free place and not the one on the taken place.
        TOLD.with_borrow_mut(Vec::clear);
        with(|state| *state = layer);
        let view = LayerView { screen: 0 };
        view.clicked((30., 500.));
        assert!(
            TOLD.with_borrow(Vec::is_empty),
            "a taken place does nothing"
        );
        view.clicked((960., 1_040.));
        let told = TOLD.with_borrow(|told| told.clone());
        assert_eq!(
            told,
            [(
                method::EDGE_PLACED,
                PickEvent::EdgePlaced {
                    kind: "dock".into(),
                    monitor: "primary".into(),
                    edge: Side::Bottom
                }
            )]
        );
        // The void, far from every place, does nothing.
        TOLD.with_borrow_mut(Vec::clear);
        view.clicked((960., 300.));
        assert!(TOLD.with_borrow(Vec::is_empty));
        with(|state| *state = Layer::default());
    }

    fn takes(surface: &str, rect: (f32, f32, f32, f32), tag: Option<(&str, f32)>) -> Takes {
        Takes {
            surface: surface.to_owned(),
            rect,
            radius: 4.,
            scale: 1.,
            open: tag.is_some(),
            horizontal: true,
            tag: tag.map(|(text, along)| (text.to_owned(), along)),
        }
    }

    /// The prototype's tags: the name of each object that takes the module, below a Bar and above a Dock,
    /// centred on it and kept inside the screen; over the one that is open the zone and the object, at
    /// the caret, in the same place for it.
    #[test]
    fn each_object_that_takes_the_module_has_a_tag_and_the_open_one_says_the_zone_at_the_caret() {
        let layer = layer();
        // A Bar across the top, a Dock at the foot of the 1920 x 1080 screen.
        let bar = takes("main-bar", (0., 0., 1_920., 32.), None);
        let dock = takes("main-dock", (760., 1_000., 1_160., 1_064.), None);
        let tags = layer.tags_on(0, &[bar.clone(), dock.clone()]);
        let tag = |text: &str, x: f32, y: f32, bold: bool| Tag {
            text: text.to_owned(),
            at: (x, y),
            align: Align::Middle,
            bold,
        };
        assert_eq!(
            tags,
            [
                tag("main-bar", 960., 32. + TAG_BELOW, false),
                tag("main-dock", 960., 1_000. - TAG_ABOVE, false),
            ]
        );
        // Open: its tag moves to the caret, in semibold, on the same side; the other keeps its name.
        let open = takes(
            "main-dock",
            (760., 1_000., 1_160., 1_064.),
            Some(("Center \u{b7} main-dock", 900.)),
        );
        let tags = layer.tags_on(0, &[bar, open]);
        assert_eq!(tags[0], tag("main-bar", 960., 32. + TAG_BELOW, false));
        assert_eq!(
            tags[1],
            tag("Center \u{b7} main-dock", 900., 1_000. - TAG_ABOVE, true)
        );
        // An object that is open but has no place to tell has no tag of its own.
        let mut silent = takes("main-bar", (0., 0., 1_920., 32.), None);
        silent.open = true;
        assert!(layer.tags_on(0, &[silent]).is_empty());
        // Down a side edge the tag stands beside the object, on the side of the inside of the screen.
        let mut side = takes("side-dock", (0., 400., 64., 700.), None);
        side.horizontal = false;
        let tags = layer.tags_on(0, &[side]);
        assert_eq!(
            tags,
            [Tag {
                text: "side-dock".into(),
                at: (64. + TAG_BESIDE, 550.),
                align: Align::Left,
                bold: false,
            }]
        );
    }

    #[test]
    fn the_ghost_reaches_the_footprint_in_140_ms_along_the_prototypes_curve() {
        let mut layer = layer();
        let start = now();
        layer.move_pointer(Some((960, 400)), start, false);
        let far = layer.ghost(start, false).unwrap().rect;
        layer.move_pointer(Some((960, 960)), start, false);
        let target = layer.footprint(&layer.places[0]).unwrap().1;
        // At the start it is still where it was; at 140 ms it is on the footprint, between it is on
        // the way (the curve is fast at first).
        assert_eq!(layer.ghost(start, false).unwrap().rect, far);
        let midway = layer
            .ghost(start + Duration::from_millis(70), false)
            .unwrap()
            .rect;
        assert!(midway.y > far.y && midway.y < target.y, "{midway:?}");
        assert!(midway.w > far.w && midway.w < target.w, "{midway:?}");
        assert!(
            (midway.y - far.y) > (target.y - far.y) / 2.,
            "an ease out is past the middle at the middle of the time"
        );
        assert_eq!(
            layer
                .ghost(start + Duration::from_millis(140), false)
                .unwrap()
                .rect,
            target
        );
        // Under reduced motion only the final state shows.
        assert_eq!(layer.ghost(start, true).unwrap().rect, target);
        let scene = layer.scene(0, start + Duration::from_millis(10), false, &no_one());
        assert!(scene.animating);
        assert!(
            !layer
                .scene(0, start + Duration::from_millis(200), false, &no_one())
                .animating
        );
        assert!(
            !layer
                .scene(0, start + Duration::from_millis(10), true, &no_one())
                .animating
        );
    }

    #[test]
    fn the_keyboards_place_is_lit_until_the_pointer_moves() {
        let mut layer = layer();
        layer.move_pointer(Some((960, 400)), now(), false);
        // The editor says the keyboard stands on the bottom place; the pointer has not moved.
        layer.keyboard = Some(Keyboard {
            place: 0,
            cursor: Some((960, 400)),
        });
        assert_eq!(layer.hot(), Some(0));
        assert!(
            layer
                .move_pointer(Some((960, 400)), now(), false)
                .is_empty()
        );
        assert_eq!(layer.hot(), Some(0));
        // The pointer moves, still far from every place: the keyboard lets go.
        layer.move_pointer(Some((900, 400)), now(), false);
        assert_eq!(layer.hot(), None);
        // A place that is not there is not lit.
        layer.keyboard = Some(Keyboard {
            place: 7,
            cursor: None,
        });
        assert_eq!(layer.hot(), None);
    }

    #[test]
    fn the_ghost_is_on_the_screen_of_the_pointer_and_the_footprint_on_the_screen_of_the_place() {
        let mut layer = layer();
        layer.screens.push(screen(
            r"\\.\DISPLAY2",
            false,
            MonitorBounds {
                x: 1_920,
                y: 0,
                width: 1_280,
                height: 720,
            },
            1.,
        ));
        let on = |layer: &Layer, screen: usize| layer.scene(screen, now(), true, &no_one()).ghost;
        layer.move_pointer(Some((2_400, 300)), now(), true);
        assert!(on(&layer, 0).is_none());
        assert_eq!(on(&layer, 1).unwrap().rect.center(), (480., 300.));
        // The keyboard lights a place of the first screen: the ghost is there, not under the pointer.
        layer.keyboard = Some(Keyboard {
            place: 0,
            cursor: Some((2_400, 300)),
        });
        assert!(on(&layer, 1).is_none());
        assert!(on(&layer, 0).unwrap().snapped);
        // Outside every screen there is nothing to follow.
        layer.keyboard = None;
        layer.move_pointer(Some((-50, 300)), now(), true);
        assert!(on(&layer, 0).is_none() && on(&layer, 1).is_none());
    }

    #[test]
    fn a_ghost_follows_the_pointer_as_the_size_of_the_object_it_carries() {
        let mut layer = layer();
        layer.places[0].kind = "bar".into();
        layer.move_pointer(Some((500, 300)), now(), false);
        let ghost = layer.ghost(now(), false).unwrap();
        assert_eq!((ghost.rect.w, ghost.rect.h), GHOST_BAR);
        assert_eq!(ghost.radius, crate::pick::MIN_OUTLINE_RADIUS);
    }

    #[test]
    fn the_footprints_of_a_draft_are_on_their_screens_and_need_no_place() {
        let mut layer = layer();
        layer.places.clear();
        layer.drafts = vec![place(Side::Bottom, false)];
        assert!(layer.drafting() && !layer.placing());
        let scene = layer.scene(0, now(), false, &no_one());
        assert_eq!(scene.ghost, None);
        assert_eq!(scene.drafts.len(), 1);
        assert_eq!(scene.drafts[0].0.h, 100.);
        // Nothing is placed: the pointer has no ghost, and the window needs no pointer task.
        assert!(layer.ghost(now(), false).is_none());
    }

    /// The veil of `Select on desktop`: wanted while Pick is on and Settings asked for it, on
    /// every screen (a screen without a Bar or a Dock too), never while a new object is placed on an
    /// edge; shown even before the editor is known (it lies under every topmost window), and gone
    /// with Pick. Its windows open the pointer's screen first, then the others.
    #[test]
    fn the_veil_covers_every_screen_while_pick_is_on_and_no_edge_is_placed() {
        let mut layer = layer();
        let right = MonitorBounds {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
        };
        layer
            .screens
            .push(screen(r"\\.\DISPLAY2", false, right, 1.5));
        layer.places.clear();
        layer.pick_on = true;
        layer.veil_asked = true;
        assert!(layer.veil_wanted());
        // Every screen opens, the pointer's first.
        assert_eq!(layer.next_veil_screen(Some((2500, 700))), Some(1));
        assert_eq!(layer.next_veil_screen(Some((100, 100))), Some(0));
        assert_eq!(layer.next_veil_screen(None), Some(0));
        assert!(layer.follow_veil(now(), true));
        assert!(layer.visible(), "the editor need not be known");
        assert!(!layer.taking(), "it places nothing");
        assert!(!layer.idle(now()), "Pick is on");
        // A new object placed on an edge: the places lie above the surfaces, no veil.
        layer.places = vec![place(Side::Bottom, false)];
        assert!(!layer.veil_wanted());
        assert!(layer.follow_veil(now(), true));
        assert!(!layer.veil.on());
        // Pick off: none.
        layer.places.clear();
        layer.pick_on = false;
        assert!(!layer.veil_wanted());
    }

    #[test]
    fn veil_and_release_are_the_layer_s_to_hear() {
        let event = |event: PickEvent| Incoming::Event {
            topic: loof_ipc::pick::TOPIC_PICK.to_owned(),
            payload: event.to_payload(),
        };
        assert!(concerns(&event(PickEvent::Veil {
            visible: true,
            colour: None,
        })));
        assert!(concerns(&event(PickEvent::Release)));
    }

    /// The layer is shown when it has something to say and the editor is known to stay beneath.
    #[test]
    fn the_layer_is_shown_only_when_it_has_something_to_say_and_knows_the_editor() {
        let mut layer = layer();
        assert!(!layer.visible(), "the editor is not known");
        layer.under = Some(1);
        assert!(layer.visible());
        layer.places.clear();
        assert!(!layer.visible());
        layer.drafts = vec![place(Side::Top, false)];
        assert!(layer.visible());
    }

    /// Settings gone, the link lost, or Pick over: the layer closes. What is not its own is let be.
    #[test]
    fn the_layer_hears_start_end_and_layer_and_the_link_dropping_and_nothing_else() {
        let event = |event: PickEvent| Incoming::Event {
            topic: loof_ipc::pick::TOPIC_PICK.to_owned(),
            payload: event.to_payload(),
        };
        assert_eq!(
            route(&event(PickEvent::End)),
            Some(Route::Event(Box::new(PickEvent::End)))
        );
        assert!(concerns(&event(PickEvent::Start { accent: None })));
        assert_eq!(
            route(&Incoming::Disconnected("reset".into())),
            Some(Route::Lost)
        );
        let layer = PickEvent::Layer {
            name: "Dock".into(),
            places: vec![place(Side::Top, false)],
            drafts: Vec::new(),
            hot: Some(0),
            under: Some(7),
            accent: None,
            info: Some("#4cc2ff".into()),
            danger: None,
        };
        assert!(matches!(
            route(&event(layer)),
            Some(Route::Event(ref event)) if matches!(**event, PickEvent::Layer { .. })
        ));
        // A `Show` says whether a module is carried: the layer hears it.
        let show = PickEvent::Show {
            selection: None,
            scope: Vec::new(),
            targets: Vec::new(),
            hot: None,
            carry: Some("Battery".into()),
            info: Some("#4cc2ff".into()),
            fresh: None,
            accepts: Vec::new(),
        };
        assert!(matches!(
            route(&event(show)),
            Some(Route::Event(ref event)) if matches!(**event, PickEvent::Show { .. })
        ));
        // A `Quiet` hides the reserved strip, and brings it back: the layer hears it.
        assert!(concerns(&event(PickEvent::Quiet { visible: false })));
        // The Popup connection hears the whole of Pick: the rest is not the layer's.
        assert!(!concerns(&event(PickEvent::Cancel)));
        assert!(!concerns(&Incoming::Connected));
        let elsewhere = Incoming::Event {
            topic: "launcher".to_owned(),
            payload: json!({ "action": "end" }),
        };
        assert!(!concerns(&elsewhere));
        // An event that does not read, or goes beyond the bounds, opens nothing.
        let broken = Incoming::Event {
            topic: loof_ipc::pick::TOPIC_PICK.to_owned(),
            payload: json!({ "action": "layer", "places": [], "hot": 2 }),
        };
        assert!(!concerns(&broken));
    }

    /// What the host does with real windows, parked beyond every screen: the layer opens one window
    /// a screen, hidden, then shown without taking the focus, beneath the editor, catching the clicks
    /// and letting them through as the layer asks, closing with the end of Pick, with the link and
    /// with an empty layer. Nothing is ever shown on the desktop, and the pointer is the test's.
    #[test]
    #[ignore = "opens windows beyond every screen; run it alone"]
    fn the_layer_is_a_window_a_screen_that_never_takes_the_focus_and_never_outlives_pick() {
        use gpui::Application;
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            GW_HWNDPREV, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
            GetWindowRect, IsWindow, IsWindowVisible, PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP,
            WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TRANSPARENT,
        };

        /// Whether `low` is beneath `high` in the order of the windows.
        fn is_beneath(low: isize, high: isize) -> bool {
            // SAFETY: handles of windows of this process, read only.
            unsafe {
                let mut at = HWND(low as *mut _);
                while let Ok(above) = GetWindow(at, GW_HWNDPREV) {
                    if above.0 as isize == high {
                        return true;
                    }
                    at = above;
                }
            }
            false
        }
        fn exists(hwnd: isize) -> bool {
            // SAFETY: a window handle, tested.
            unsafe { IsWindow(Some(HWND(hwnd as *mut _))).as_bool() }
        }
        fn visible(hwnd: isize) -> bool {
            // SAFETY: a window handle, tested.
            unsafe { IsWindowVisible(HWND(hwnd as *mut _)).as_bool() }
        }
        fn style(hwnd: isize) -> isize {
            // SAFETY: reads the style of a window of this process.
            unsafe { GetWindowLongPtrW(HWND(hwnd as *mut _), GWL_EXSTYLE) }
        }

        let report = std::rc::Rc::new(RefCell::new(Vec::<(String, bool)>::new()));
        let sink = report.clone();
        Application::new().run(move |cx| {
            std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"));
            PARKED.set(true);
            let sink = sink;
            let check = move |what: &str, ok: bool| {
                eprintln!("[pick layer] {} {what}", if ok { "ok  " } else { "FAIL" });
                sink.borrow_mut().push((what.to_owned(), ok));
            };
            // The window of the editor, for the layer to stay beneath.
            let editor = cx
                .open_window(
                    WindowOptions {
                        focus: false,
                        show: false,
                        kind: gpui::WindowKind::PopUp,
                        ..Default::default()
                    },
                    |window, cx| {
                        crate::native::make_shell_surface(window);
                        cx.new(|_| LayerView { screen: 0 })
                    },
                )
                .expect("a window");
            // A surface of the shell for a layer that carries a module to lie beneath: registered as
            // click-through like a Bar or a Dock, so that the lowest of them is found as in the shell.
            let surface = cx
                .open_window(
                    WindowOptions {
                        focus: false,
                        show: false,
                        kind: gpui::WindowKind::PopUp,
                        ..Default::default()
                    },
                    |window, cx| {
                        crate::native::make_shell_surface(window);
                        crate::native::install_click_through(window);
                        cx.new(|_| LayerView { screen: 0 })
                    },
                )
                .expect("a window");
            cx.spawn(async move |cx| {
                let wait = async |cx: &mut gpui::AsyncApp, ms: u64| {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await
                };
                wait(cx, 300).await;
                let surface_hwnd = surface
                    .update(cx, |_, window, _| crate::native::hwnd_of(window))
                    .ok()
                    .flatten()
                    .expect("its handle");
                let editor_hwnd = editor
                    .update(cx, |_, window, _| crate::native::hwnd_of(window))
                    .ok()
                    .flatten()
                    .expect("its handle");
                // The editor is shown, parked, and above the windows (as Carve is): the layer takes
                // its place in the order from it.
                // SAFETY: the window of this process, on its own thread: position and order only.
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::{
                        HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos,
                    };
                    let _ = SetWindowPos(
                        HWND(editor_hwnd as *mut _),
                        Some(HWND_TOPMOST),
                        -31_000,
                        -31_000,
                        320,
                        200,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                // The surface is shown, parked, and topmost like the others.
                // SAFETY: the window of this process, on its own thread: position and order only.
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::{
                        HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos,
                    };
                    let _ = SetWindowPos(
                        HWND(surface_hwnd as *mut _),
                        Some(HWND_TOPMOST),
                        -31_000,
                        -31_000,
                        400,
                        100,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                wait(cx, 300).await;
                // SAFETY: reads the foreground window, nothing else.
                let foreground = unsafe { GetForegroundWindow() }.0 as isize;
                let verdict = format!("{:?}", crate::fullscreen::foreground_verdict());
                let screens = crate::monitor::screens();
                let first = screens[0].1.bounds;
                let layer =
                    |places: Vec<Place>, drafts: Vec<Place>, hot: Option<usize>| Incoming::Event {
                        topic: loof_ipc::pick::TOPIC_PICK.to_owned(),
                        payload: PickEvent::Layer {
                            name: "Dock".into(),
                            places,
                            drafts,
                            hot,
                            under: Some(editor_hwnd as i64),
                            accent: Some("#c887d3".into()),
                            info: Some("#4cc2ff".into()),
                            danger: Some("#e5636b".into()),
                        }
                        .to_payload(),
                    };
                let pick = |event: PickEvent| Incoming::Event {
                    topic: loof_ipc::pick::TOPIC_PICK.to_owned(),
                    payload: event.to_payload(),
                };
                let hwnds = || -> Vec<isize> {
                    with(|layer| layer.screens.iter().filter_map(|s| s.hwnd).collect())
                };
                let bottom = place(Side::Bottom, false);
                let left = place(Side::Left, true);
                // The pointer is far from every place, on the first screen.
                CURSOR.set(Some(Some((first.x + first.width / 2, first.y + 300))));
                TOLD.with_borrow_mut(Vec::clear);

                // Waits for the windows of every screen to be seated (the others open ahead of need,
                // one by one).
                let seated = async |cx: &mut gpui::AsyncApp, count: usize| {
                    for _ in 0..120 {
                        wait(cx, 100).await;
                        if hwnds().len() == count {
                            return;
                        }
                    }
                };
                let open_now =
                    || with(|layer| layer.screens.iter().filter(|s| s.window.is_some()).count());

                // 1. Placing: the window of the pointer's screen at once, the others in their turn.
                let _ = cx.update(|cx| on_incoming(cx, &pick(PickEvent::Start { accent: None })));
                let _ = cx.update(|cx| {
                    on_incoming(
                        cx,
                        &layer(vec![bottom.clone(), left.clone()], Vec::new(), None),
                    )
                });
                check(
                    "only the screen of the pointer is open at first",
                    open_now() == 1,
                );
                seated(cx, screens.len()).await;
                let opened = hwnds();
                check(
                    "one window a screen, seated",
                    opened.len() == screens.len() && !opened.is_empty(),
                );
                let took = OPENED.with_borrow(|opened| opened.clone());
                for (device, ms) in &took {
                    eprintln!("[pick layer] opening {device}: {ms:.0} ms");
                }
                check(
                    "the opening of each window was measured",
                    took.len() == opened.len(),
                );
                check(
                    "they are shown while something is placed",
                    opened.iter().all(|hwnd| visible(*hwnd)),
                );
                let styles: Vec<isize> = opened.iter().map(|hwnd| style(*hwnd)).collect();
                // (`WS_EX_TOPMOST` is not readable back on every build of Windows, even after
                // `SetWindowPos(HWND_TOPMOST)`: the order below is what counts.)
                check(
                    "they never activate and take the clicks",
                    styles.iter().all(|style| {
                        style & WS_EX_NOACTIVATE.0 as isize != 0
                            && style & WS_EX_TRANSPARENT.0 as isize == 0
                    }),
                );
                // SAFETY: reads rectangles of windows of this process.
                let sizes: Vec<(i32, i32)> = opened
                    .iter()
                    .map(|hwnd| unsafe {
                        let mut rect = windows::Win32::Foundation::RECT::default();
                        let _ = GetWindowRect(HWND(*hwnd as *mut _), &mut rect);
                        (rect.right - rect.left, rect.bottom - rect.top)
                    })
                    .collect();
                check(
                    "each is the size of its screen",
                    sizes.iter().zip(&screens).all(|(size, (_, target))| {
                        *size == (target.bounds.width, target.bounds.height)
                    }),
                );
                // SAFETY: reads the foreground window, nothing else.
                let after = unsafe { GetForegroundWindow() }.0 as isize;
                check(
                    "the foreground window is still the one it was",
                    after == foreground,
                );
                check(
                    "no full screen is made of the layer",
                    format!("{:?}", crate::fullscreen::foreground_verdict()) == verdict,
                );
                check(
                    "they stay beneath the window of the editor",
                    opened.iter().all(|hwnd| is_beneath(*hwnd, editor_hwnd)),
                );

                // 2. The pointer: the ghost follows it and a place within reach is lit.
                let first_window = with(|layer| layer.screens[0].window).expect("a window");
                let scale = with(|layer| layer.screens[0].scale);
                let hwnd = opened[0];
                let post = |message: u32, buttons: usize, at: (f32, f32)| {
                    let (x, y) = ((at.0 * scale).round() as i32, (at.1 * scale).round() as i32);
                    // SAFETY: a message to this process's own window.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            message,
                            WPARAM(buttons),
                            LPARAM(((y & 0xffff) << 16 | (x & 0xffff)) as isize),
                        );
                    }
                };
                let near_bottom = (first.x + 600, first.y + first.height - 160);
                CURSOR.set(Some(Some(near_bottom)));
                wait(cx, 150).await;
                check(
                    "a place within reach is lit",
                    with(|layer| layer.hot()) == Some(0),
                );
                CURSOR.set(Some(Some((first.x + 600, first.y + 300))));
                wait(cx, 150).await;
                check(
                    "and is let go of when the pointer leaves",
                    with(|layer| layer.hot()).is_none(),
                );
                let _ = first_window;

                // 3. The clicks: a free place is told, a taken one and the void are not, a right
                //    click cancels.
                let click = async |cx: &mut gpui::AsyncApp, button: u32, at: (f32, f32)| {
                    TOLD.with_borrow_mut(Vec::clear);
                    let (down, up, held) = match button {
                        0 => (WM_LBUTTONDOWN, WM_LBUTTONUP, 1),
                        _ => (WM_RBUTTONDOWN, WM_RBUTTONUP, 2),
                    };
                    post(WM_MOUSEMOVE, 0, at);
                    wait(cx, 40).await;
                    post(down, held, at);
                    wait(cx, 30).await;
                    post(up, 0, at);
                    wait(cx, 150).await;
                    TOLD.with_borrow(|told| told.iter().map(|(m, _)| *m).collect::<Vec<_>>())
                };
                let height = first.height as f32 / scale;
                let on_bottom = click(cx, 0, (600., height - 40.)).await;
                check(
                    "a click on a free place is told as edge_placed",
                    on_bottom == [method::EDGE_PLACED],
                );
                let on_left = click(cx, 0, (40., 400.)).await;
                check("a click on a taken place does nothing", on_left.is_empty());
                let in_void = click(cx, 0, (600., 300.)).await;
                check("a click in the void does nothing", in_void.is_empty());
                let cancelled = click(cx, 1, (600., 300.)).await;
                check(
                    "a right click is told as cancel",
                    cancelled == [method::CANCEL],
                );

                // 4. Drafting: the places go, the footprint stays, the clicks pass through.
                let _ =
                    cx.update(|cx| on_incoming(cx, &layer(Vec::new(), vec![bottom.clone()], None)));
                wait(cx, 300).await;
                let styles: Vec<isize> = opened.iter().map(|hwnd| style(*hwnd)).collect();
                check(
                    "with a draft only, the windows let every click through",
                    styles.iter().all(|style| {
                        style & WS_EX_TRANSPARENT.0 as isize != 0
                            && style & WS_EX_LAYERED.0 as isize != 0
                            && style & WS_EX_NOACTIVATE.0 as isize != 0
                    }),
                );
                check("and stay shown", opened.iter().all(|hwnd| visible(*hwnd)));
                check(
                    "and stay beneath the editor",
                    opened.iter().all(|hwnd| is_beneath(*hwnd, editor_hwnd)),
                );
                let still = click(cx, 0, (600., height - 40.)).await;
                check("nothing is told from a draft", still.is_empty());
                // Placing again takes the clicks back.
                let _ = cx.update(|cx| {
                    on_incoming(cx, &layer(vec![bottom.clone()], vec![bottom.clone()], None))
                });
                wait(cx, 300).await;
                check(
                    "placing again takes the clicks back",
                    opened
                        .iter()
                        .all(|hwnd| style(*hwnd) & WS_EX_TRANSPARENT.0 as isize == 0),
                );
                check("the same windows serve", hwnds() == opened);

                // 5. Nothing to say, Pick on: hidden, not closed. Pick ending closes them.
                let _ = cx.update(|cx| on_incoming(cx, &layer(Vec::new(), Vec::new(), None)));
                wait(cx, 300).await;
                check(
                    "with nothing to say the windows are hidden, not closed",
                    opened.iter().all(|hwnd| exists(*hwnd) && !visible(*hwnd)),
                );
                let _ =
                    cx.update(|cx| on_incoming(cx, &layer(vec![bottom.clone()], Vec::new(), None)));
                wait(cx, 300).await;
                check(
                    "and shown again by the next placement, the same windows",
                    hwnds() == opened && opened.iter().all(|hwnd| visible(*hwnd)),
                );
                // A draft survives the end of Pick; the end of the draft closes the windows.
                let _ = cx.update(|cx| {
                    on_incoming(cx, &layer(vec![bottom.clone()], vec![bottom.clone()], None))
                });
                let _ = cx.update(|cx| on_incoming(cx, &pick(PickEvent::End)));
                wait(cx, 300).await;
                check(
                    "the end of Pick keeps the footprint of a draft and drops the places",
                    opened.iter().all(|hwnd| exists(*hwnd) && visible(*hwnd))
                        && !with(|layer| layer.placing()),
                );
                let _ = cx.update(|cx| on_incoming(cx, &layer(Vec::new(), Vec::new(), None)));
                wait(cx, 300).await;
                check(
                    "the draft gone, Pick over: the windows close",
                    hwnds().is_empty() && opened.iter().all(|hwnd| !exists(*hwnd)),
                );

                // 6. The end of Pick alone closes a layer that holds places only; so does the link.
                for (how, closing) in [
                    ("the end of Pick", pick(PickEvent::End)),
                    ("the link lost", Incoming::Disconnected("reset".into())),
                    (
                        "an empty layer after Pick ended",
                        layer(Vec::new(), Vec::new(), None),
                    ),
                ] {
                    let _ =
                        cx.update(|cx| on_incoming(cx, &pick(PickEvent::Start { accent: None })));
                    let _ = cx.update(|cx| {
                        on_incoming(cx, &layer(vec![bottom.clone()], Vec::new(), None))
                    });
                    seated(cx, screens.len()).await;
                    let open = hwnds();
                    if how == "an empty layer after Pick ended" {
                        let _ = cx.update(|cx| on_incoming(cx, &pick(PickEvent::End)));
                    }
                    let _ = cx.update(|cx| on_incoming(cx, &closing));
                    wait(cx, 300).await;
                    check(
                        &format!("{how} closes every window"),
                        !open.is_empty()
                            && hwnds().is_empty()
                            && open.iter().all(|hwnd| !exists(*hwnd)),
                    );
                }
                // 7. A module carried: the layer lies beneath the lowest surface, takes the clicks,
                //    follows the pointer with a ghost and outlines the object that takes the module;
                //    within 44 px of it the object's zones are the surface's, and a click in the margin
                //    places where the pointer of the system names.
                let scale = scale_of(first);
                let origin = (
                    first.x as f32,
                    (first.y + first.height) as f32 - 160. * scale,
                );
                let at = |x: f32, y: f32| {
                    (
                        (origin.0 + x * scale).round() as i32,
                        (origin.1 + y * scale).round() as i32,
                    )
                };
                let spot = |node: &str, instance: &str, x: f32, y: f32, w: f32, h: f32| {
                    let mut spot = crate::pick::Spot::new(node, Some(instance.to_owned()));
                    spot.bounds = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
                    spot
                };
                crate::pick::seed(
                    "spike-dock",
                    origin,
                    scale,
                    vec![
                        spot("dock", "spike-dock", 500., 40., 400., 64.),
                        spot("dock.start", "spike-dock", 0., 40., 500., 64.).target(),
                        spot("dock.center", "spike-dock", 500., 40., 400., 64.).target(),
                        spot("dock.end", "spike-dock", 900., 40., 500., 64.).target(),
                        spot("modules.tray", "1:0", 520., 52., 40., 40.),
                    ],
                );
                let target = |node: &str| loof_ipc::pick::Target {
                    node: node.to_owned(),
                    instance: Some("spike-dock".to_owned()),
                };
                let show = |carry: Option<&str>, hot: Option<&str>| PickEvent::Show {
                    selection: None,
                    scope: Vec::new(),
                    targets: ["dock.start", "dock.center", "dock.end"]
                        .map(target)
                        .to_vec(),
                    hot: hot.map(target),
                    carry: carry.map(str::to_owned),
                    info: Some("#4cc2ff".into()),
                    fresh: None,
                    accepts: Vec::new(),
                };
                CURSOR.set(Some(Some((first.x + first.width / 2, first.y + 200))));
                TOLD.with_borrow_mut(Vec::clear);
                let _ = cx.update(|cx| {
                    let start = PickEvent::Start { accent: None };
                    crate::pick::apply(start.clone());
                    on_incoming(cx, &pick(start));
                    crate::pick::apply(show(Some("Battery"), None));
                    on_incoming(cx, &pick(show(Some("Battery"), None)));
                });
                seated(cx, screens.len()).await;
                let carried = hwnds();
                check(
                    "a carried module opens the windows of the layer",
                    carried.len() == screens.len() && carried.iter().all(|hwnd| visible(*hwnd)),
                );
                check(
                    "they lie beneath the lowest surface",
                    carried.iter().all(|hwnd| is_beneath(*hwnd, surface_hwnd)),
                );
                check(
                    "and take the clicks",
                    carried
                        .iter()
                        .all(|hwnd| style(*hwnd) & WS_EX_TRANSPARENT.0 as isize == 0),
                );
                // Far from the object: the ghost follows the pointer, the object is outlined, the
                // zones are closed.
                wait(cx, 150).await;
                let around = crate::pick::around(None);
                let scene = with(|layer| layer.scene(0, Instant::now(), true, &around));
                check(
                    "far from it, the module's name follows the pointer",
                    scene
                        .pill
                        .as_ref()
                        .is_some_and(|(name, _)| name == "Battery"),
                );
                check(
                    "and the object that takes it is outlined, its zones closed",
                    around.takes.len() == 1 && !around.takes[0].open && scene.takes.len() == 1,
                );
                // Within 44 px of it, in the margin above its capsule (which is in the layer's reach,
                // not in the surface's window): the zones are open and the layer leaves the outline.
                CURSOR.set(Some(Some(at(550., 10.))));
                wait(cx, 150).await;
                let around = crate::pick::around(None);
                let scene = with(|layer| layer.scene(0, Instant::now(), true, &around));
                check(
                    "within 44 px of it, its zones open and the layer lets go of its outline",
                    around.takes.len() == 1 && around.takes[0].open && scene.takes.is_empty(),
                );
                // A click on the layer there places where the pointer names: the Center, after the
                // module that is in it; one click, one event.
                let post = |hwnd: isize, message: u32, buttons: usize| {
                    // SAFETY: a message to this process's own window.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            message,
                            WPARAM(buttons),
                            LPARAM(0),
                        );
                    }
                };
                let click_layer = async |cx: &mut gpui::AsyncApp, button: u32| {
                    TOLD.with_borrow_mut(Vec::clear);
                    let (down, up, held) = match button {
                        0 => (WM_LBUTTONDOWN, WM_LBUTTONUP, 1),
                        _ => (WM_RBUTTONDOWN, WM_RBUTTONUP, 2),
                    };
                    post(carried[0], down, held);
                    wait(cx, 30).await;
                    post(carried[0], up, 0);
                    wait(cx, 150).await;
                    TOLD.with_borrow(|told| told.clone())
                };
                let told = click_layer(cx, 0).await;
                check(
                    "a click in the margin is told once, as the zone and rank the caret stands at",
                    told.len() == 1
                        && told[0].0 == method::PLACED
                        && matches!(
                            &told[0].1,
                            PickEvent::Placed { surface, to }
                                if surface == "spike-dock"
                                    && to.node == "dock.center"
                                    && to.instance.as_deref() == Some("spike-dock")
                                    && to.index == 1
                        ),
                );
                // Far from the object a click does nothing, and a right click cancels.
                CURSOR.set(Some(Some((first.x + first.width / 2, first.y + 200))));
                wait(cx, 150).await;
                let told = click_layer(cx, 0).await;
                check("far from the object a click does nothing", told.is_empty());
                let told = click_layer(cx, 1).await;
                check(
                    "and a right click is told as cancel",
                    told.len() == 1 && told[0].0 == method::CANCEL,
                );
                // The keyboard has the aim: the zones stay open wherever the pointer is, until it moves.
                let hot = show(Some("Battery"), Some("dock.end"));
                let _ = cx.update(|cx| {
                    crate::pick::apply(hot.clone());
                    on_incoming(cx, &pick(hot));
                });
                wait(cx, 150).await;
                let around = crate::pick::around(None);
                let scene = with(|layer| layer.scene(0, Instant::now(), true, &around));
                check(
                    "the keyboard opens the zones wherever the pointer is, and the ghost stays out",
                    around.keyboard
                        && around.takes.first().is_some_and(|takes| takes.open)
                        && scene.pill.is_none(),
                );
                CURSOR.set(Some(Some((first.x + first.width / 2 + 5, first.y + 200))));
                wait(cx, 150).await;
                let around = crate::pick::around(None);
                check(
                    "and the pointer moving takes the aim back",
                    !around.keyboard && around.takes.first().is_some_and(|takes| !takes.open),
                );
                // Nothing carried any more: the windows are hidden, not closed; the end of Pick closes.
                let _ = cx.update(|cx| {
                    crate::pick::apply(show(None, None));
                    on_incoming(cx, &pick(show(None, None)));
                });
                wait(cx, 300).await;
                check(
                    "with nothing carried the windows are hidden, not closed",
                    carried.iter().all(|hwnd| exists(*hwnd) && !visible(*hwnd)),
                );
                let _ = cx.update(|cx| on_incoming(cx, &pick(PickEvent::End)));
                wait(cx, 300).await;
                check(
                    "and the end of Pick closes them",
                    hwnds().is_empty() && carried.iter().all(|hwnd| !exists(*hwnd)),
                );
                check(
                    "no full screen was made of the layer meanwhile",
                    format!("{:?}", crate::fullscreen::foreground_verdict()) == verdict,
                );

                // A place whose screen is gone is skipped: the layer still serves the others.
                let mut gone = place(Side::Top, false);
                gone.monitor = "edid:not-here".into();
                let _ = cx.update(|cx| on_incoming(cx, &pick(PickEvent::Start { accent: None })));
                let _ = cx.update(|cx| on_incoming(cx, &layer(vec![gone], Vec::new(), None)));
                wait(cx, 600).await;
                check(
                    "a place on a screen that is gone is not lit",
                    with(|layer| layer.ghost(Instant::now(), true))
                        .is_none_or(|ghost| !ghost.snapped),
                );
                let _ = cx.update(|cx| on_incoming(cx, &Incoming::Disconnected(String::new())));
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let report = report.borrow();
        assert!(report.len() >= 35, "{report:?}");
        assert!(report.iter().all(|(_, ok)| *ok), "{report:?}");
    }
}
