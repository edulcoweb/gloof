//! Pick (Carve): which part of the desktop lies under the pointer.
//!
//! While Settings has Pick on (`settings.pick.start`, nothing else switches it on), the Bar, the
//! Dock and the popups tag the boxes they lay out with a registry node ([`marked`], [`probe`]; the
//! popups through `popup::frame` and `popup::highlight`, as `surfaces.<kind>`, its `.frame`,
//! `.background` and `.items`). Each frame, the
//! overlay of the surface ([`layer`]) takes the boxes of that frame, answers a pointer move with the
//! chain of nodes under it (narrowest first, [`hit`]), takes the clicks unless `Shift` is held, and
//! paints the outlines: hover 1 px with the name of the part beside it, selection 2 px (both draw
//! themselves as they appear, with the look of Carve's sweep, and never have square corners), scope
//! dashed, drop targets filled and the hot one apart. The outlines are drawn in the accent Settings
//! sends with `Start` (the edited Theme's `primary`), each stroke over a dark halo and under a light
//! hairline so that it reads on any Theme. Off, nothing is tagged and nothing is painted: the
//! surfaces lay out exactly as without Pick. While it is on, they also hold still under the pointer:
//! the Dock's wave, its previews and the hover fills of the Bar and the Dock are off, so the box
//! under the hand is the box that was measured.
//!
//! A press on a module of a Bar or a Dock may become a drag ([`pick_drag`]): a ghost, the zones, a
//! caret and the shelf of two tiles (`Standby`, `Remove`) are painted in the window it started in, and
//! its release on a zone or a tile is told as `pick.drop`. A popup
//! opened while Pick is on stays open until Pick ends (`popup::release_pinned`).
//!
//! Settings may ask the user to place something instead (`Show { carry }`): nothing is
//! dragged then, and the pointer is read once for the whole shell, from the system, by the layer of
//! the desktop ([`carry_tick`]), not from the events of the windows. The object nearest to it within
//! [`REACH`](pick_drag::REACH) opens its zones in `info` and its caret at the exact place (each
//! surface paints them in its own window), a click within that reach is told as `pick.placed`, from
//! the surface when the click lands on it and from the layer when it lands in the margin around;
//! a click anywhere else is ignored. The module that has just been placed plays its outline once
//! ([`Fresh`]), whether Pick is still on or not.
//!
//! The free edges of the desktop have no surface to paint in, and neither has the margin around an
//! object: Settings may ask for the first (`Layer`, Carve's `Add` sheet) and a window of its own on
//! each screen says them, and the ghost of the carried module and the outline of the objects that
//! take it ([`pick_layer`]), opened and closed by the Popup connection.
//!
//! The overlay only paints: the boxes, the hit areas and the click-through of the windows do not
//! change.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AnyWindowHandle, App, BorderStyle, Bounds, DispatchPhase, FontWeight, Hsla,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ScrollDelta, ScrollWheelEvent, SharedString, Size,
    Window, canvas, deferred, point, prelude::*, px, size,
};
use loof_gpui_kit::pose::Bezier;
use loof_ipc::pick::{Accepts, Chain, DropTarget, Link, PickEvent, Target, method};

use crate::core_link::Command;
use crate::pick_drag::{self, Carrying, Landing, PickDrag, Release, Step};

/// One box a surface laid out this frame, in window coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub node: String,
    pub instance: Option<String>,
    pub bounds: Bounds<Pixels>,
    /// The node of its border band and the width of that band: a point that close to the edge
    /// names the frame first (`dock.frame` before `dock`).
    pub frame: Option<(&'static str, f32)>,
    /// The node of what shows between its children (`dock.background`), named first when the
    /// point is on no narrower box.
    pub background: Option<&'static str>,
    pub radius: f32,
    /// A drop target only (a zone of a Bar): outlined on demand, never under the pointer.
    pub target_only: bool,
}

impl Spot {
    pub fn new(node: impl Into<String>, instance: Option<String>) -> Self {
        Self {
            node: node.into(),
            instance,
            bounds: Bounds::default(),
            frame: None,
            background: None,
            radius: 0.,
            target_only: false,
        }
    }

    pub fn target(mut self) -> Self {
        self.target_only = true;
        self
    }

    pub fn framed(mut self, frame: &'static str, band: f32, background: &'static str) -> Self {
        self.frame = Some((frame, band));
        self.background = Some(background);
        self
    }

    pub fn rounded(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    fn area(&self) -> f32 {
        f32::from(self.bounds.size.width) * f32::from(self.bounds.size.height)
    }

    fn in_band(&self, at: Point<Pixels>) -> bool {
        let Some((_, band)) = self.frame else {
            return false;
        };
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let left = f32::from(self.bounds.origin.x);
        let top = f32::from(self.bounds.origin.y);
        let right = left + f32::from(self.bounds.size.width);
        let bottom = top + f32::from(self.bounds.size.height);
        x - left < band || right - x < band || y - top < band || bottom - y < band
    }

    /// Whether `target` names this box, or its frame or background.
    fn offers(&self, target: &Target) -> bool {
        let node = target.node.as_str();
        let named = node == self.node
            || self.frame.is_some_and(|(frame, _)| frame == node)
            || self.background == Some(node);
        named && (target.instance.is_none() || target.instance == self.instance)
    }
}

/// The registry nodes under `at`, narrowest first: each box under the point, then the node as a
/// whole when the box is one instance of it, then the registry nodes between it and the next box
/// (`dock.items[firefox]` › `dock.items` › `dock[main-dock]`). `origin` turns window coordinates
/// into screen ones for the bounds sent to Settings.
pub fn hit(spots: &[Spot], at: Point<Pixels>, origin: Point<Pixels>) -> Chain {
    let mut under: Vec<(usize, &Spot)> = spots
        .iter()
        .enumerate()
        .filter(|(_, spot)| !spot.target_only && spot.bounds.contains(&at))
        .collect();
    // Narrowest first; between equal boxes, the one tagged last lies deeper in the tree.
    under.sort_by(|(i, a), (j, b)| a.area().total_cmp(&b.area()).then(j.cmp(i)));
    let screen = |bounds: Bounds<Pixels>| {
        Some([
            f32::from(bounds.origin.x + origin.x),
            f32::from(bounds.origin.y + origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ])
    };
    let mut chain = Chain::new();
    for (rank, (_, spot)) in under.iter().enumerate() {
        let part = if spot.in_band(at) {
            spot.frame.map(|(frame, _)| frame)
        } else if rank == 0 {
            spot.background
        } else {
            None
        };
        if let Some(part) = part {
            chain.push(Link {
                node: part.to_owned(),
                instance: spot.instance.clone(),
                bounds: screen(spot.bounds),
            });
        }
        chain.push(Link {
            node: spot.node.clone(),
            instance: spot.instance.clone(),
            bounds: screen(spot.bounds),
        });
        if spot.instance.is_some() && rank + 1 < under.len() {
            chain.push(Link {
                node: spot.node.clone(),
                instance: None,
                bounds: None,
            });
        }
        let next = under.get(rank + 1).map(|(_, next)| next.node.as_str());
        chain.extend(between(&spot.node, next).map(|node| Link {
            node: node.to_owned(),
            instance: None,
            bounds: None,
        }));
    }
    chain
}

/// The registry nodes above `node`, up to (not including) `next` or one of its ancestors. A root
/// of one segment (`modules`) is left out: it names no part of the desktop.
fn between<'a>(node: &'a str, next: Option<&'a str>) -> impl Iterator<Item = &'a str> {
    let reached = move |prefix: &str| {
        next.is_some_and(|next| {
            next == prefix
                || next
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    };
    std::iter::successors(node.rsplit_once('.').map(|(up, _)| up), |up| {
        up.rsplit_once('.').map(|(up, _)| up)
    })
    .take_while(move |up| !reached(up) && up.contains('.'))
    .filter(|up| loof_registry::Registry.node(up).is_some())
}

/// Pick as the host holds it: on or off, the boxes of each surface, and what the editor asked to
/// outline.
#[derive(Default)]
struct State {
    active: bool,
    /// The colour of the outlines, as `Start` carried it.
    accent: Option<Hsla>,
    surfaces: HashMap<String, Frame>,
    selection: Option<Target>,
    scope: Vec<Target>,
    targets: Vec<Target>,
    /// The drop target the pointer is over during a drag, drawn apart.
    hot: Option<Target>,
    /// The name of what Settings asks the user to place: the zones of `targets` take a click.
    carry: Option<String>,
    /// The colour of the zones and the caret of a carry (`info`), as `Show` carried it.
    carry_colour: Option<Hsla>,
    /// The zones of the objects that take each module type, as the last `Show` told them.
    accepts: Vec<Accepts>,
    /// A module dragged out of its object toward the others, while one is.
    moving: Option<Moving>,
    /// What a carried module is aimed with.
    aim: Aiming,
    latency: Latency,
}

/// A module dragged out of the object it was picked up in. The drag is its object's, shelf and
/// zones; the other objects that take the module are aimed at like a carried module's: they are
/// outlined, and within reach of one its zones open.
struct Moving {
    /// The surface it was picked up in.
    from: String,
    /// What it is called (`Battery`), for the name that follows the pointer.
    name: String,
    /// The zones of the other objects that take it.
    targets: Vec<Target>,
}

impl State {
    /// Something is aimed at the zones of the objects: a Place carries a module to one, or a module
    /// is dragged toward the other objects.
    fn aiming(&self) -> bool {
        self.carry.is_some() || self.moving.is_some()
    }

    /// The zones that may take what is aimed: those of the objects Settings asked for, or those of the
    /// other objects that take the dragged module.
    fn aimed_targets(&self) -> &[Target] {
        match &self.moving {
            Some(moving) if self.carry.is_none() => &moving.targets,
            _ => &self.targets,
        }
    }

    /// Whether the object a module is dragged out of holds the pointer: over one of its zones or of the
    /// tiles of its shelf, where its own drag drops. The other objects then stay shut.
    fn origin_claims(&self) -> bool {
        self.moving
            .as_ref()
            .and_then(|moving| self.surfaces.get(&moving.from))
            .and_then(|frame| frame.drag.dragging())
            .is_some_and(|dragging| dragging.over.is_some() || dragging.tile.is_some())
    }
}

/// What a carried module is aimed with: the pointer as the layer of the desktop reads it, once for
/// every surface, and the surface whose zones are open.
#[derive(Default)]
struct Aiming {
    /// The pointer on the virtual desktop, in physical pixels.
    cursor: Option<(i32, i32)>,
    /// Where the pointer was when the keyboard took the aim: the keyboard's zone is the open one until
    /// the pointer moves from there.
    keyboard: Option<Option<(i32, i32)>>,
    /// The surface whose zones are open: the one the pointer is nearest to within reach, or the
    /// keyboard's.
    open: Option<String>,
}

/// Where a surface window is on the virtual desktop: its client area's corner in physical pixels, and
/// its scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    origin: (f32, f32),
    scale: f32,
}

impl Geometry {
    /// A point of the virtual desktop in the logical pixels of the window.
    fn local(self, (x, y): (i32, i32)) -> (f32, f32) {
        (
            (x as f32 - self.origin.0) / self.scale,
            (y as f32 - self.origin.1) / self.scale,
        )
    }

    /// A point of the window as the virtual desktop has it, in physical pixels.
    fn desktop(self, (x, y): (f32, f32)) -> (f32, f32) {
        (
            self.origin.0 + x * self.scale,
            self.origin.1 + y * self.scale,
        )
    }
}

#[derive(Default)]
struct Frame {
    /// The boxes tagged while this frame is being laid out.
    next: Vec<Spot>,
    /// The boxes of the last painted frame, the ones a pointer move is tested against.
    spots: Vec<Spot>,
    hover: Chain,
    /// A press Pick took: its release is taken too.
    pressed: bool,
    /// The module a press holds or a drag carries.
    drag: PickDrag,
    /// The pointer and the press of a click while something is placed (`State::carry`).
    carrying: Carrying,
    /// Where the window is, as of its last painted frame.
    geometry: Option<Geometry>,
    /// How large it is, in logical pixels, as of its last painted frame.
    extent: Option<(f32, f32)>,
    /// The window, so that a change of the aim repaints it.
    handle: Option<AnyWindowHandle>,
    /// The zone and the place in it that the last frame painted for a carry.
    aimed: Option<(String, usize)>,
    /// Where the pointer last moved over the window, for the box of the hover.
    pointer: Option<Point<Pixels>>,
    /// The outlines drawing themselves: the hover per box, the selection per thing selected.
    hover_trace: Option<Trace<Bounds<Pixels>>>,
    selection_trace: Option<Trace<Target>>,
    /// The level of the hovered chain the user has walked to, while the pointer stays on that chain.
    walked: Option<Walked>,
    /// The wheel travel not yet worth a step.
    wheel: f32,
}

/// A level of the chain under the pointer, as Settings told it: what the hover outlines and says.
#[derive(Clone, Debug, PartialEq)]
struct Walked {
    /// The place the level stands for.
    target: Target,
    /// The thread down to it (`Dock › Applications › Indicators`).
    label: String,
}

/// Pixels of a touchpad's travel for one step along the chain.
const WHEEL_STEP: f32 = 40.;

/// The steps a turn of the wheel makes, `rest` keeping the travel that did not make one: positive
/// toward the child (wheel up), negative toward the parent. A notch of a wheel is one step whatever
/// the lines it counts; a touchpad makes one per [`WHEEL_STEP`] pixels. A change of direction forgets
/// the travel that was left.
fn wheel_steps(rest: &mut f32, delta: ScrollDelta) -> i32 {
    let (amount, lines) = match delta {
        ScrollDelta::Lines(lines) => (lines.y, true),
        ScrollDelta::Pixels(pixels) => (f32::from(pixels.y), false),
    };
    if amount == 0. || !amount.is_finite() {
        return 0;
    }
    if *rest * amount < 0. {
        *rest = 0.;
    }
    *rest += amount;
    if lines {
        // A fraction of a line (a wheel that spins freely) adds up to a step.
        if rest.abs() < 1. {
            return 0;
        }
        let step = rest.signum() as i32;
        *rest = 0.;
        return step;
    }
    let steps = (*rest / WHEEL_STEP).trunc();
    *rest -= steps * WHEEL_STEP;
    steps as i32
}

/// An outline that appeared on `key` at `since`: it draws itself from there.
#[derive(Clone, Copy)]
pub(crate) struct Trace<K> {
    key: K,
    since: Instant,
}

/// How long the outline has been on `key`, in milliseconds. Another key starts again, and `key` says
/// what counts as another: a selection is the thing selected, not its box, so that a value being
/// adjusted resizes the outline without drawing it again.
pub(crate) fn traced<K: PartialEq>(
    slot: &mut Option<Trace<K>>,
    key: Option<K>,
    now: Instant,
) -> Option<f32> {
    let Some(key) = key else {
        *slot = None;
        return None;
    };
    let since = match slot {
        Some(trace) if trace.key == key => trace.since,
        _ => now,
    };
    *slot = Some(Trace { key, since });
    Some(now.saturating_duration_since(since).as_secs_f32() * 1000.)
}

/// The box a hover outlines. Several boxes can answer for one target (the dots of the applications
/// all name their module): the hover is the one the pointer is on, the narrowest if they nest. The
/// selection, itself, stands for all of them.
fn box_under<'a>(
    spots: &'a [Spot],
    target: &Target,
    pointer: Option<Point<Pixels>>,
) -> Option<&'a Spot> {
    let offered = || spots.iter().filter(|spot| spot.offers(target));
    pointer
        .and_then(|at| {
            offered()
                .filter(|spot| spot.bounds.contains(&at))
                .min_by(|a, b| a.area().total_cmp(&b.area()))
        })
        .or_else(|| offered().next())
}

/// How long an outline takes to appear, in milliseconds: the hover quick enough to follow the
/// pointer, the selection a gesture of its own.
const HOVER_TRACE_MS: f32 = 340.;
pub(crate) const SELECTION_TRACE_MS: f32 = 560.;
/// The share of that time spent drawing the perimeter; then the glow leaves the plain outline.
const TRACE_DRAW_SHARE: f32 = 0.7;
/// The least radius of an outline: a square part still gets slightly rounded corners.
pub(crate) const MIN_OUTLINE_RADIUS: f32 = 4.;

/// How an outline `elapsed_ms` old of a `total_ms` gesture looks: the share of its perimeter drawn,
/// the opacity of the trace over it, and whether the plain outline is under it. `None` once over.
pub(crate) fn trace_look(elapsed_ms: f32, total_ms: f32) -> Option<(f32, f32, bool)> {
    if elapsed_ms >= total_ms {
        return None;
    }
    let at = elapsed_ms.max(0.) / total_ms;
    Some(if at < TRACE_DRAW_SHARE {
        (
            crate::carve_sweep::ease_in_out(at / TRACE_DRAW_SHARE),
            1.,
            false,
        )
    } else {
        (
            1.,
            1. - (at - TRACE_DRAW_SHARE) / (1. - TRACE_DRAW_SHARE),
            true,
        )
    })
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| f(&mut state.borrow_mut()))
}

pub fn active() -> bool {
    with(|state| state.active)
}

/// The surfaces tag their boxes: Pick is on, or a module that has just been placed is waiting to play
/// its outline (it needs its box, and Pick may have ended meanwhile).
pub fn tracking() -> bool {
    active() || FRESH.with_borrow(Option::is_some)
}

/// The name of the spot a Dock with nothing in it records: it draws no capsule, so its footprint (the
/// whole of its window) is the only box it has, and the Center the only zone a click can name.
pub(crate) const BARE_DOCK: &str = "dock.bare";

/// Whether Pick outlines the Dock or the Status bar `surface` (`node`: `dock` or `bar`) as its
/// selection, the object itself and not a part of it: what Carve brings out leaves that outline to it.
pub(crate) fn outlines_object(node: &str, surface: &str) -> bool {
    with(|state| {
        state.active
            && state.selection.as_ref().is_some_and(|selection| {
                selection.node == node
                    && selection
                        .instance
                        .as_deref()
                        .is_none_or(|instance| instance == surface)
            })
    })
}

/// The colour of the outlines: the accent Settings sent with `Start`, else the spike's.
pub(crate) fn accent() -> Hsla {
    with(|state| state.accent.unwrap_or(SPIKE_ACCENT))
}

/// A `pick` event of the core reaches a surface. Every surface gets it: each one redraws its own
/// window.
pub fn apply(event: PickEvent) {
    // The sweep and the quiet outline of Carve's entry are not Pick's: they have a state of their
    // own, and Pick's `End` leaves them be.
    crate::carve_sweep::apply(&event);
    crate::carve_focus::apply(&event);
    let ends = matches!(event, PickEvent::End);
    with(|state| match event {
        PickEvent::Start { accent } => {
            state.active = true;
            state.accent = accent.as_deref().and_then(parse_accent);
            state.latency = Latency::default();
        }
        PickEvent::End => {
            if state.active {
                state.latency.report();
            }
            *state = State::default();
        }
        PickEvent::Show {
            selection,
            scope,
            targets,
            hot,
            carry,
            info,
            fresh,
            accepts,
        } => {
            state.accepts = accepts;
            // The keyboard takes the aim of a carry when it names a zone that is new: the pointer
            // taking over is the pointer moving from where it was.
            if carry.is_some() && hot.is_some() && hot != state.hot {
                state.aim.keyboard = Some(state.aim.cursor);
            }
            if carry.is_none() || hot.is_none() {
                state.aim.keyboard = None;
            }
            // A module dragged toward the other objects is not a carry that ended: its aim stays.
            if carry.is_none() && state.moving.is_none() {
                state.aim.open = None;
                for frame in state.surfaces.values_mut() {
                    frame.carrying.left();
                    frame.aimed = None;
                }
            }
            state.selection = selection;
            state.scope = scope;
            state.targets = targets;
            state.hot = hot;
            state.carry = carry;
            state.carry_colour = info.as_deref().and_then(parse_accent);
            if let Some(fresh) = fresh {
                expect_fresh(fresh, state.carry_colour);
            }
        }
        // The level Settings walked the hovered chain to: it holds while the pointer stays on that
        // chain, and is a stale answer for any other.
        PickEvent::Walked {
            surface,
            chain,
            target,
            label,
        } => {
            if let Some(frame) = state.surfaces.get_mut(&surface)
                && frame.hover == chain
            {
                frame.walked = Some(Walked { target, label });
            }
        }
        // The sweep and its quiet outline are `carve_sweep`'s; a drop, a place and a step of the wheel
        // are the host's to send (`pick_drag`, `listen`), never to read; the layer of the free edges
        // is the Popup connection's (`pick_layer`), a surface has nothing to do with it.
        PickEvent::Walk { .. }
        | PickEvent::Hover { .. }
        | PickEvent::Select { .. }
        | PickEvent::Sweep { .. }
        | PickEvent::Quiet { .. }
        | PickEvent::Focus { .. }
        | PickEvent::Drop { .. }
        | PickEvent::Placed { .. }
        | PickEvent::Layer { .. }
        | PickEvent::EdgePlaced { .. }
        | PickEvent::Veil { .. }
        | PickEvent::Release
        // Whether Settings is open is the Popup connection's (`pick_layer` readies the veil).
        | PickEvent::Editor { .. }
        // The sample a page holds open is the Popup connection's (`carve_sample`).
        | PickEvent::Sample { .. }
        | PickEvent::Sampled { .. }
        | PickEvent::Cancel => {}
    });
    if ends {
        // The popups opened while Pick was on were kept open for it: they go now.
        crate::popup::release_pinned();
    }
}

pub(crate) fn record(surface: &str, spot: Spot) {
    with(|state| {
        let frame = state.surfaces.entry(surface.to_owned()).or_default();
        // An element laid out twice in one frame is tagged once.
        if !frame.next.contains(&spot) {
            frame.next.push(spot);
        }
    })
}

/// A box that tags its parent (absolute, full size): for a parent whose builder must stay a `Div`.
/// `None` while Pick is off.
pub fn probe(surface: &str, spot: Spot) -> Option<impl IntoElement + use<>> {
    let surface = surface.to_owned();
    tracking().then(|| {
        canvas(
            move |bounds, _, _| {
                record(
                    &surface,
                    Spot {
                        bounds,
                        ..spot.clone()
                    },
                )
            },
            |_, (), _, _| {},
        )
        .absolute()
        .left_0()
        .top_0()
        .size_full()
    })
}

/// `child`, tagged with `spot` while the surfaces tag their boxes ([`tracking`]): the wrapper lays out
/// and paints as its child.
pub fn marked(child: AnyElement, surface: &str, spot: impl FnOnce() -> Spot) -> AnyElement {
    if !tracking() {
        return child;
    }
    Marked {
        child,
        surface: surface.to_owned(),
        spot: Some(spot()),
    }
    .into_any_element()
}

struct Marked {
    child: AnyElement,
    surface: String,
    spot: Option<Spot>,
}

impl IntoElement for Marked {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for Marked {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(spot) = self.spot.take() {
            record(&self.surface, Spot { bounds, ..spot });
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// The overlay of a surface while Pick is on: painted above everything, after every box of the
/// frame is tagged (deferred draws are laid out before any paint).
pub fn layer(surface: &str, commands: Sender<Command>) -> Option<AnyElement> {
    if !tracking() {
        return None;
    }
    let surface = surface.to_owned();
    let overlay = canvas(
        |_, _, _| (),
        move |_, (), window, cx| paint_layer(&surface, &commands, window, cx),
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full();
    Some(deferred(overlay).with_priority(1_000).into_any_element())
}

fn paint_layer(surface: &str, commands: &Sender<Command>, window: &mut Window, cx: &mut App) {
    let geometry = geometry_of(window);
    let handle = window.window_handle();
    let painted = with(|state| {
        // Fields, not methods: the frame below borrows `surfaces`.
        let carrying = state.carry.is_some() || state.moving.is_some();
        let aimed: &[Target] = match &state.moving {
            Some(moving) if state.carry.is_none() => &moving.targets,
            _ => &state.targets,
        };
        let frame = state.surfaces.entry(surface.to_owned()).or_default();
        frame.spots = std::mem::take(&mut frame.next);
        frame.geometry = geometry;
        let extent = (
            f32::from(window.bounds().size.width),
            f32::from(window.bounds().size.height),
        );
        #[cfg(test)]
        let extent = PINNED_EXTENT
            .with_borrow(|pinned| pinned.get(surface).copied())
            .unwrap_or(extent);
        frame.extent = Some(extent);
        frame.handle = Some(handle);
        // The level the user walked the chain to, else the narrowest part under the pointer. A level
        // the surface has no box for (a part of another window) leaves the hover where it was.
        let outlined = |target: &Target, name: Option<String>| {
            box_under(&frame.spots, target, frame.pointer)
                .map(|spot| (spot.bounds, spot.radius.max(MIN_OUTLINE_RADIUS), name))
        };
        let hover = frame
            .walked
            .as_ref()
            .and_then(|walked| outlined(&walked.target, Some(walked.label.clone())))
            .or_else(|| {
                frame.hover.first().and_then(|link| {
                    let target = Target {
                        node: link.node.clone(),
                        instance: link.instance.clone(),
                    };
                    outlined(&target, name_of(link))
                })
            });
        let matching = |targets: &[Target]| -> Vec<(Bounds<Pixels>, f32)> {
            frame
                .spots
                .iter()
                .filter(|spot| targets.iter().any(|target| spot.offers(target)))
                .map(|spot| (spot.bounds, spot.radius.max(MIN_OUTLINE_RADIUS)))
                .collect()
        };
        let drag = frame.drag.dragging().map(|dragging| {
            // The name on the ghost: what the dragged module is called.
            let name = module_name(&dragging.from).unwrap_or_else(|| "Module".to_owned());
            (
                pick_drag::View {
                    dragging: dragging.clone(),
                    layout: pick_drag::Layout::of(&frame.spots),
                    window: frame.extent.map(|(width, height)| {
                        pick_drag::Rect::of_size(size(px(width), px(height)))
                    }),
                },
                name,
            )
        });
        // The zones of `targets` and the one the pointer, or the keyboard, is on: only in the object
        // whose zones are open, and read from the pointer of the system, as the layer reads it.
        let aim = state
            .aim
            .open
            .as_deref()
            .filter(|open| carrying && *open == surface)
            .map(|_| {
                let layout = carried_layout(&frame.spots, aimed);
                let keyboard = state.hot.as_ref().and_then(|hot| {
                    layout
                        .zones
                        .iter()
                        .find(|zone| is_target(hot, zone))
                        .map(|zone| zone.ordinal)
                });
                match (state.aim.keyboard, state.aim.cursor, geometry) {
                    (None, Some(cursor), Some(geometry)) => {
                        frame.carrying.moved(geometry.local(cursor))
                    }
                    _ => frame.carrying.left(),
                }
                frame.carrying.aim(layout, keyboard)
            });
        Painted {
            accent: state.accent.unwrap_or(SPIKE_ACCENT),
            colour: state
                .carry_colour
                .unwrap_or(state.accent.unwrap_or(SPIKE_ACCENT)),
            carrying,
            drag,
            aim,
            hover,
            selection: matching(state.selection.as_slice()),
            scope: matching(&state.scope),
            targets: matching(&state.targets),
            hot: matching(state.hot.as_slice()),
        }
    });
    let accent = painted.accent;
    let clear = Hsla::transparent_black();
    let now = Instant::now();
    let reduced = crate::materials::reduced_motion();
    let (hover_age, selection_age) = with(|state| {
        let selected = state.selection.clone();
        let frame = state.surfaces.entry(surface.to_owned()).or_default();
        (
            traced(
                &mut frame.hover_trace,
                painted.hover.as_ref().map(|hover| hover.0),
                now,
            ),
            traced(
                &mut frame.selection_trace,
                selected.filter(|_| !painted.selection.is_empty()),
                now,
            ),
        )
    });
    // While something is placed the zones are the aim's: one stroke each, the hot one filled.
    let (targets, hot) = match painted.carrying {
        true => (Vec::new(), Vec::new()),
        false => (painted.targets, painted.hot),
    };
    for (bounds, radius) in targets {
        // An empty zone still shows where a module would go.
        let bounds = zone_box(bounds);
        let fill = accent.opacity(0.18);
        stroke(
            window,
            accent,
            bounds,
            radius,
            1.,
            BorderStyle::Dashed,
            fill,
        );
    }
    for (bounds, radius) in painted.scope {
        stroke(
            window,
            accent,
            bounds,
            radius,
            1.,
            BorderStyle::Dashed,
            clear,
        );
    }
    for (bounds, radius) in painted.selection {
        let look = selection_age
            .filter(|_| !reduced)
            .and_then(|age| trace_look(age, SELECTION_TRACE_MS));
        paint_outline(window, accent, bounds, radius, 2., look);
    }
    for (bounds, radius) in hot {
        let (bounds, fill) = (zone_box(bounds), accent.opacity(0.36));
        stroke(window, accent, bounds, radius, 2., BorderStyle::Solid, fill);
    }
    if let Some((view, name)) = &painted.drag {
        pick_drag::paint(view, painted.colour, name, window, cx);
    }
    if let Some(aim) = &painted.aim {
        pick_drag::paint_aim(aim, painted.colour, window);
    }
    let quiet = painted.drag.is_some() || painted.carrying;
    if let Some((bounds, radius, name)) = painted.hover.filter(|_| !quiet) {
        let look = hover_age
            .filter(|_| !reduced)
            .and_then(|age| trace_look(age, HOVER_TRACE_MS));
        paint_outline(window, accent, bounds, radius, 1., look);
        if let Some(name) = name {
            paint_label(window, cx, accent, bounds, &name);
        }
    }
    paint_fresh(surface, window);
    // The first frame painted after a move that changed the chain shows its outline, or its
    // absence; that frame is presented before the next one starts.
    if with(|state| state.latency.painted()) {
        window.on_next_frame(|_, _| with(|state| state.latency.presented()));
    }
    // The clicks are Pick's own: a module that is only playing its outline takes none.
    if active() {
        listen(surface, commands, window);
    }
}

/// A solid outline, drawing itself while `look` says so ([`trace_look`]).
pub(crate) fn paint_outline(
    window: &mut Window,
    accent: Hsla,
    bounds: Bounds<Pixels>,
    radius: f32,
    width: f32,
    look: Option<(f32, f32, bool)>,
) {
    let clear = Hsla::transparent_black();
    let Some((drawn, opacity, plain)) = look else {
        stroke(
            window,
            accent,
            bounds,
            radius,
            width,
            BorderStyle::Solid,
            clear,
        );
        return;
    };
    if plain {
        stroke(
            window,
            accent,
            bounds,
            radius,
            width,
            BorderStyle::Solid,
            clear,
        );
    }
    crate::carve_sweep::paint_trace(
        window,
        accent,
        crate::carve_sweep::rect_of(bounds),
        radius,
        width + 1.,
        drawn,
        opacity,
    );
    window.request_animation_frame();
}

/// What one frame of the overlay draws.
struct Painted {
    accent: Hsla,
    /// The colour of the zones and the caret of a carry or a drag: `info`, else the accent.
    colour: Hsla,
    /// Something is placed: the zones are the aim's alone, and the hover is quiet.
    carrying: bool,
    /// A module in the hand: the drag and the name on its ghost. The hover is quiet meanwhile.
    drag: Option<(pick_drag::View, String)>,
    /// Something to place: where it would go in this window, when its object is the one open.
    aim: Option<pick_drag::Aim>,
    hover: Option<(Bounds<Pixels>, f32, Option<String>)>,
    selection: Vec<(Bounds<Pixels>, f32)>,
    scope: Vec<(Bounds<Pixels>, f32)>,
    targets: Vec<(Bounds<Pixels>, f32)>,
    hot: Vec<(Bounds<Pixels>, f32)>,
}

/// Whether `target` names `zone`: its node, and its object when it says which one.
fn is_target(target: &Target, zone: &pick_drag::Zone) -> bool {
    target.node == zone.node && (target.instance.is_none() || target.instance == zone.instance)
}

/// The object of a window as something is placed in it: only the zones Settings asked for take a
/// click, so a Bar that cannot hold the module offers none.
fn carried_layout(spots: &[Spot], targets: &[Target]) -> pick_drag::Layout {
    pick_drag::Layout::of(spots)
        .restricted(|zone| targets.iter().any(|target| is_target(target, zone)))
}

// ---------------------------------------------------------------------------------------------
// A carried module: the pointer of the system, read once
// ---------------------------------------------------------------------------------------------

/// Where a window is on the virtual desktop, if the system says.
fn geometry_of(window: &Window) -> Option<Geometry> {
    let origin = crate::native::client_origin(crate::native::hwnd_of(window)?)?;
    Some(Geometry {
        origin: (origin.0 as f32, origin.1 as f32),
        scale: window.scale_factor().max(f32::EPSILON),
    })
}

/// The surface whose zones a carried module opens, and the place it would take there, for a pointer
/// at `cursor` (physical pixels of the virtual desktop): the object nearest to it within
/// [`pick_drag::REACH`], by the distance to its extent.
fn reading(state: &State, cursor: Option<(i32, i32)>) -> Option<(String, pick_drag::Over)> {
    let cursor = cursor?;
    state
        .surfaces
        .iter()
        .filter_map(|(name, frame)| {
            let local = frame.geometry?.local(cursor);
            let layout = carried_layout(&frame.spots, state.aimed_targets());
            let over = layout.landing_within(local, pick_drag::REACH)?;
            Some((layout.gap(local)?, name, over))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)))
        .map(|(_, name, over)| (name.clone(), over))
}

/// The surface whose zones are open: the one the keyboard names, else the pointer's.
fn open_surface(state: &State) -> Option<String> {
    if !state.aiming() {
        return None;
    }
    if state.aim.keyboard.is_some() {
        let hot = state.hot.as_ref()?;
        return state
            .surfaces
            .iter()
            .find(|(_, frame)| {
                carried_layout(&frame.spots, state.aimed_targets())
                    .zones
                    .iter()
                    .any(|zone| is_target(hot, zone))
            })
            .map(|(name, _)| name.clone());
    }
    // A module dragged over its own object (a zone, a tile of its shelf) drops there: the others stay
    // shut.
    if state.origin_claims() {
        return None;
    }
    reading(state, state.aim.cursor).map(|(name, _)| name)
}

/// What a surface shows of the aim: its zone and the place in it (the keyboard's zone has no place).
fn aimed_at(state: &State, name: &str) -> Option<(String, usize)> {
    if state.aim.open.as_deref() != Some(name) {
        return None;
    }
    let frame = state.surfaces.get(name)?;
    let layout = carried_layout(&frame.spots, state.aimed_targets());
    if state.aim.keyboard.is_some() {
        let zone = layout
            .zones
            .iter()
            .find(|zone| state.hot.as_ref().is_some_and(|hot| is_target(hot, zone)))?;
        return Some((zone.node.clone(), usize::MAX));
    }
    let local = frame.geometry?.local(state.aim.cursor?);
    let over = layout.landing_within(local, pick_drag::REACH)?;
    Some((over.zone.node, over.index))
}

/// The pointer is at `cursor`: the layer of the desktop reads it once for every surface. The zones of
/// the object nearest to it open, the others close, and each window whose zones or caret changed
/// repaints. True if anything changed.
pub(crate) fn carry_tick(cx: &mut App, cursor: Option<(i32, i32)>) -> bool {
    let (handles, changed) = with(|state| aim_at(state, cursor));
    for handle in handles {
        let _ = cx.update_window(handle, |_, window, _| window.refresh());
    }
    changed
}

/// [`carry_tick`] without the windows: the windows to repaint, and whether anything changed.
fn aim_at(state: &mut State, cursor: Option<(i32, i32)>) -> (Vec<AnyWindowHandle>, bool) {
    if !state.aiming() {
        return (Vec::new(), false);
    }
    // The pointer moving from where it was when the keyboard took the aim gives it back.
    if state.aim.keyboard.is_some_and(|at| at != cursor) {
        state.aim.keyboard = None;
    }
    state.aim.cursor = cursor;
    let open = open_surface(state);
    let mut changed = open != state.aim.open;
    state.aim.open = open;
    let mut handles = Vec::new();
    let names: Vec<String> = state.surfaces.keys().cloned().collect();
    for name in names {
        let seen = aimed_at(state, &name);
        if let Some(frame) = state.surfaces.get_mut(&name)
            && frame.aimed != seen
        {
            frame.aimed = seen;
            changed = true;
            handles.extend(frame.handle);
        }
    }
    (handles, changed)
}

/// An object that takes the carried module: where it is on the virtual desktop, for the layer to
/// outline it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Takes {
    pub surface: String,
    /// Its extent in physical pixels of the virtual desktop: left, top, right, bottom.
    pub rect: (f32, f32, f32, f32),
    /// Its corner radius in logical pixels of its own window, and that window's scale.
    pub radius: f32,
    pub scale: f32,
    /// Its zones are open: the surface draws them, and the layer leaves it be.
    pub open: bool,
    /// Whether it is laid along `x`: its tag stands above or below it, else beside it.
    pub horizontal: bool,
    /// When its zones are open: the tag above the caret (`Center · main-dock`) and where along the
    /// object, on the virtual desktop in physical pixels, the caret stands (the middle of the zone
    /// where the keyboard has the aim and there is no caret).
    pub tag: Option<(String, f32)>,
}

/// The objects that take the carried module, if one is carried.
pub(crate) fn takes() -> Vec<Takes> {
    with(|state| {
        if !state.aiming() {
            return Vec::new();
        }
        let mut takes: Vec<Takes> = state
            .surfaces
            .iter()
            .filter_map(|(name, frame)| {
                let geometry = frame.geometry?;
                let layout = carried_layout(&frame.spots, state.aimed_targets());
                let extent = layout
                    .capsule
                    .or(layout.object)
                    .filter(|_| !layout.zones.is_empty())?;
                let radius = frame
                    .spots
                    .iter()
                    .find(|spot| !spot.target_only && matches!(spot.node.as_str(), "bar" | "dock"))
                    .map_or(0., |spot| spot.radius)
                    .max(MIN_OUTLINE_RADIUS);
                let (left, top) = geometry.desktop((extent.left, extent.top));
                let (right, bottom) = geometry.desktop((extent.right, extent.bottom));
                let open = state.aim.open.as_deref() == Some(name.as_str());
                // Where the open zone's tag stands: at the caret, else in the middle of the zone.
                let title = crate::carve_menu::object_title(
                    if layout.dock {
                        crate::carve_menu::Kind::Dock
                    } else {
                        crate::carve_menu::Kind::StatusBar
                    },
                    name,
                );
                let tag = open
                    .then(|| {
                        let (zone, at, rank) = if state.aim.keyboard.is_some() {
                            let zone = layout.zones.iter().find(|zone| {
                                state.hot.as_ref().is_some_and(|hot| is_target(hot, zone))
                            })?;
                            (zone.clone(), zone.rect.centre(), None)
                        } else {
                            let local = geometry.local(state.aim.cursor?);
                            let over = layout.landing_within(local, pick_drag::REACH)?;
                            let rank = layout.rank(&over.zone, local);
                            (over.zone, over.caret.centre(), Some(rank))
                        };
                        let (x, y) = geometry.desktop(at);
                        let along = if layout.horizontal { x } else { y };
                        Some((carry_tag(zone.ordinal, rank, &title), along))
                    })
                    .flatten();
                Some(Takes {
                    surface: name.clone(),
                    rect: (left, top, right, bottom),
                    radius,
                    scale: geometry.scale,
                    open,
                    horizontal: layout.horizontal,
                    tag,
                })
            })
            .collect();
        takes.sort_by(|a, b| a.surface.cmp(&b.surface));
        takes
    })
}

/// The tag over the caret of a carried module: the zone, the place it would take among what the
/// zone shows (`2 of 3`, the module counted in) and the object, as Settings names it:
/// `Center · 2 of 3 · Top bar`. The keyboard's aim names a zone and no place in it.
pub(crate) fn carry_tag(ordinal: usize, rank: Option<(usize, usize)>, title: &str) -> String {
    let zone = ["Start", "Center", "End"][ordinal.min(2)];
    match rank {
        Some((before, shown)) => format!(
            "{zone} \u{b7} {} of {} \u{b7} {title}",
            before + 1,
            shown + 1
        ),
        None => format!("{zone} \u{b7} {title}"),
    }
}

/// Whether Settings carries something to place (a `Show` with `carry`), not a module dragged out of
/// its object: what a `Release` lets go of.
pub(crate) fn carries_place() -> bool {
    with(|state| state.carry.is_some())
}

/// What the layer of the desktop draws around a carried module: the objects that take it, whether the
/// keyboard has the aim (the ghost of the module then does not follow the pointer), and whether the
/// window the module is dragged out of holds the pointer (its own ghost says the name there).
pub(crate) fn around(cursor: Option<(i32, i32)>) -> crate::pick_layer::Around {
    crate::pick_layer::Around {
        takes: takes(),
        keyboard: with(|state| state.aim.keyboard.is_some()),
        owned: with(|state| state.drag_window_holds(cursor)),
    }
}

impl State {
    /// Whether the pointer at `cursor` (physical pixels of the virtual desktop) is in the window of
    /// the object a module is dragged out of.
    fn drag_window_holds(&self, cursor: Option<(i32, i32)>) -> bool {
        let (Some(moving), Some(cursor)) = (&self.moving, cursor) else {
            return false;
        };
        let Some(frame) = self.surfaces.get(&moving.from) else {
            return false;
        };
        let (Some(geometry), Some((width, height))) = (frame.geometry, frame.extent) else {
            return false;
        };
        let (x, y) = geometry.local(cursor);
        (0. ..width).contains(&x) && (0. ..height).contains(&y)
    }
}

/// What a click at `cursor` places, from the margin around an object where no surface hears it: the
/// surface, and the zone and rank the caret stands at.
pub(crate) fn carry_click(cursor: Option<(i32, i32)>) -> Option<(String, DropTarget)> {
    with(|state| {
        // A module dragged to another object is let go by the window it was picked up in, which holds
        // the mouse: a click of the layer is only ever a Place.
        state.carry.as_ref()?;
        let (surface, over) = reading(state, cursor)?;
        Some((
            surface,
            DropTarget {
                node: over.zone.node,
                instance: over.zone.instance,
                index: over.index,
            },
        ))
    })
}

// ---------------------------------------------------------------------------------------------
// The module that has just been placed
// ---------------------------------------------------------------------------------------------

/// A module that has just been placed, waiting to appear on the desktop and play its outline.
struct Fresh {
    target: Target,
    colour: Option<Hsla>,
    /// When its box was first seen: the outline plays from there.
    since: Option<Instant>,
    asked: Instant,
}

thread_local! {
    static FRESH: RefCell<Option<Fresh>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    static FRESH_FROZEN: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// How far into its play the outline is: the clock says `real`, unless a test froze it.
fn fresh_age(real: f32) -> f32 {
    #[cfg(test)]
    if let Some(frozen) = FRESH_FROZEN.get() {
        return frozen;
    }
    real
}

/// How long the outline of a module that has just appeared plays, in milliseconds (`.fresh` of the
/// prototype); the curve is `cubic-bezier(.2, 0, 0, 1)` on each leg, and the ring is at its widest at
/// 35 % of the time.
const FRESH_MS: f32 = 560.;
const FRESH_PEAK: f32 = 0.35;
const FRESH_EASE: Bezier = Bezier([0.2, 0., 0., 1.]);

/// The widest the ring gets around the module, and the opacity of its glow at that moment.
const FRESH_RING: f32 = 3.;
const FRESH_GLOW: f32 = 0.55;

/// How long a module that never appears is waited for.
const FRESH_WAIT: Duration = Duration::from_secs(5);

/// A module has just been placed: its outline plays once when it first appears. The same module told
/// again by another surface, in the same breath, does not play it twice.
fn expect_fresh(target: Target, colour: Option<Hsla>) {
    FRESH.with_borrow_mut(|fresh| {
        if fresh.as_ref().is_none_or(|fresh| fresh.target != target) {
            *fresh = Some(Fresh {
                target,
                colour,
                since: None,
                asked: Instant::now(),
            });
        }
    });
}

/// The ring and the glow `elapsed_ms` into the outline of a module that has just appeared: widening to
/// the peak and fading back, each leg on the prototype's curve. `None` once over.
fn fresh_look(elapsed_ms: f32) -> Option<(f32, f32)> {
    if elapsed_ms >= FRESH_MS {
        return None;
    }
    let at = elapsed_ms.max(0.) / FRESH_MS;
    let level = if at < FRESH_PEAK {
        FRESH_EASE.at(at / FRESH_PEAK)
    } else {
        1. - FRESH_EASE.at((at - FRESH_PEAK) / (1. - FRESH_PEAK))
    };
    Some((FRESH_RING * level, FRESH_GLOW * level))
}

/// Plays the outline of the module that has just been placed, if this window draws it. No motion, no
/// outline: under reduced motion it is not played at all.
fn paint_fresh(surface: &str, window: &mut Window) {
    let Some((bounds, radius, colour, age)) = FRESH.with_borrow_mut(|slot| {
        let fresh = slot.as_mut()?;
        let found = with(|state| {
            state
                .surfaces
                .get(surface)?
                .spots
                .iter()
                .find(|spot| spot.offers(&fresh.target))
                .map(|spot| (spot.bounds, spot.radius.max(MIN_OUTLINE_RADIUS)))
        });
        let Some((bounds, radius)) = found else {
            if fresh.asked.elapsed() > FRESH_WAIT {
                *slot = None;
            }
            return None;
        };
        let now = Instant::now();
        let since = *fresh.since.get_or_insert(now);
        let age = fresh_age(now.saturating_duration_since(since).as_secs_f32() * 1000.);
        let colour = fresh.colour;
        if crate::materials::reduced_motion() || age >= FRESH_MS {
            *slot = None;
            return None;
        }
        Some((bounds, radius, colour, age))
    }) else {
        return;
    };
    let Some((ring, glow)) = fresh_look(age) else {
        return;
    };
    let colour = colour.unwrap_or_else(accent);
    let mut line = |bounds: Bounds<Pixels>, radius: f32, width: f32, colour: Hsla| {
        window.paint_quad(PaintQuad {
            bounds,
            corner_radii: px(radius).into(),
            background: Hsla::transparent_black().into(),
            border_widths: px(width).into(),
            border_color: colour,
            border_style: BorderStyle::Solid,
        });
    };
    // A ring at the widest the time says, and a glow of a few fainter ones beyond it.
    if ring > 0.05 {
        line(bounds.dilate(px(ring)), radius + ring, ring, colour);
    }
    for step in 1..=4 {
        let reach = ring + 3. * step as f32;
        let fade = glow * (1. - step as f32 / 5.) / 2.;
        line(
            bounds.dilate(px(reach)),
            radius + reach,
            3.,
            colour.opacity(fade),
        );
    }
    window.request_animation_frame();
}

/// A drop zone as drawn: at least [`ZONE_MIN`] wide, so that an empty one still shows.
fn zone_box(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::centered_at(
        bounds.center(),
        size(bounds.size.width.max(px(ZONE_MIN)), bounds.size.height),
    )
}

/// Narrowest a drop zone is drawn, in logical pixels.
pub(crate) const ZONE_MIN: f32 = 24.;

/// The accent of the outlines when Settings sent none: the orchid of the spike.
const SPIKE_ACCENT: Hsla = Hsla {
    h: 0.82,
    s: 0.42,
    l: 0.70,
    a: 1.,
};

/// The dark halo under every stroke, so that it reads on a light Theme.
const HALO: f32 = 0.55;

/// The light hairline inside a solid stroke, so that it reads on a dark one or in the accent's own
/// colour.
const HAIRLINE: f32 = 0.85;

/// The colour of `#rrggbb` or `#rrggbbaa`, the form of `Start { accent }`. `None` for anything else:
/// the shell then keeps the colour of the spike.
pub fn parse_accent(text: &str) -> Option<Hsla> {
    if !loof_ipc::pick::is_valid_accent(text) {
        return None;
    }
    let digits = &text[1..];
    let value = u32::from_str_radix(digits, 16).ok()?;
    let rgba = if digits.len() == 6 {
        value << 8 | 0xff
    } else {
        value
    };
    Some(gpui::rgba(rgba).into())
}

/// Fill of a zone or a tile while it is the hot one, as a fraction of the accent; at rest they are a
/// dashed outline alone.
pub(crate) const HOT_FILL: f32 = 0.30;

/// One outline: a dark halo, then the stroke in the accent over it, then (solid strokes) a light
/// hairline just inside. The double stroke over the halo is what makes it read on any background,
/// the Theme's own accent included.
pub(crate) fn stroke(
    window: &mut Window,
    accent: Hsla,
    bounds: Bounds<Pixels>,
    radius: f32,
    width: f32,
    style: BorderStyle,
    fill: Hsla,
) {
    let clear = Hsla::transparent_black();
    let quad = |bounds, radius: f32, fill: Hsla, width: f32, color: Hsla| PaintQuad {
        bounds,
        corner_radii: px(radius).into(),
        background: fill.into(),
        border_widths: px(width).into(),
        border_color: color,
        border_style: style,
    };
    let solid = matches!(style, BorderStyle::Solid);
    let halo = gpui::black().opacity(HALO);
    if solid {
        // One pixel outside the stroke and one inside.
        let outer = bounds.dilate(px(1.));
        window.paint_quad(quad(outer, radius + 1., clear, width + 2., halo));
    } else {
        // A dashed stroke keeps its pattern: the halo is the same dashes, wider, underneath.
        window.paint_quad(quad(bounds, radius, clear, width + 2., halo.opacity(0.6)));
    }
    window.paint_quad(quad(bounds, radius, fill, width, accent));
    let inside = bounds.dilate(px(-width));
    if solid && inside.size.width > px(2.) && inside.size.height > px(2.) {
        let line = gpui::white().opacity(HAIRLINE);
        window.paint_quad(quad(inside, (radius - width).max(0.), clear, 1., line));
    }
}

/// Text size of the name beside the hovered outline.
const NAME_SIZE: f32 = 11.;
/// Gap between the outline and its name.
const NAME_GAP: f32 = 4.;
/// Horizontal and vertical padding of the name's pill.
const NAME_PAD: (f32, f32) = (6., 2.);

/// A name in a small pill next to an outline: the hovered part's, or the dragged module's.
pub(crate) fn paint_label(
    window: &mut Window,
    cx: &mut App,
    accent: Hsla,
    target: Bounds<Pixels>,
    name: &str,
) {
    let window_size = window.bounds().size;
    paint_name_at(window, cx, accent, name, |pill| {
        name_origin(target, pill, window_size)
    });
}

/// A name in a small pill whose top left corner `place` chooses from the pill's size.
pub(crate) fn paint_name_at(
    window: &mut Window,
    cx: &mut App,
    accent: Hsla,
    name: &str,
    place: impl FnOnce(Size<Pixels>) -> Point<Pixels>,
) {
    paint_pill(window, cx, accent, &[(name, gpui::white())], place);
}

/// A pill of text in several colours (`◆ New`), bordered in `accent`, whose top left corner `place`
/// chooses from the pill's size.
pub(crate) fn paint_pill(
    window: &mut Window,
    cx: &mut App,
    accent: Hsla,
    parts: &[(&str, Hsla)],
    place: impl FnOnce(Size<Pixels>) -> Point<Pixels>,
) {
    paint_pill_weighted(window, cx, accent, parts, FontWeight::NORMAL, place);
}

/// The same pill, its text in `weight` (the tag of the zone that is open is semibold).
pub(crate) fn paint_pill_weighted(
    window: &mut Window,
    cx: &mut App,
    accent: Hsla,
    parts: &[(&str, Hsla)],
    weight: FontWeight,
    place: impl FnOnce(Size<Pixels>) -> Point<Pixels>,
) {
    let text: String = parts.iter().map(|(text, _)| *text).collect();
    let runs: Vec<_> = parts
        .iter()
        .map(|(text, color)| {
            let mut style = window.text_style();
            style.color = *color;
            style.font_weight = weight;
            style.to_run(text.len())
        })
        .collect();
    let line =
        window
            .text_system()
            .shape_line(SharedString::from(text), px(NAME_SIZE), &runs, None);
    let height = px(NAME_SIZE * 1.3);
    let pill = size(
        line.width + px(2. * NAME_PAD.0),
        height + px(2. * NAME_PAD.1),
    );
    let origin = place(pill);
    window.paint_quad(PaintQuad {
        bounds: Bounds::new(origin, pill),
        corner_radii: (pill.height / 2.).into(),
        background: gpui::black().opacity(0.82).into(),
        border_widths: px(1.).into(),
        border_color: accent,
        border_style: BorderStyle::Solid,
    });
    let _ = line.paint(
        origin + point(px(NAME_PAD.0), px(NAME_PAD.1)),
        height,
        window,
        cx,
    );
}

/// Side of the glyph of a tile of the shelf, and the gap between it and the word.
pub(crate) const GLYPH: f32 = 14.;
const GLYPH_GAP: f32 = 6.;

/// A glyph and a word, together centred in `bounds`, in `color`: the content of a tile of the shelf.
pub(crate) fn paint_centered(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    glyph: Option<&std::sync::Arc<gpui::RenderImage>>,
    text: &str,
    color: Hsla,
) {
    let mut style = window.text_style();
    style.color = color;
    let run = style.to_run(text.len());
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(NAME_SIZE),
        &[run],
        None,
    );
    let height = px(NAME_SIZE * 1.3);
    let lead = px(if glyph.is_some() {
        GLYPH + GLYPH_GAP
    } else {
        0.
    });
    let left = bounds.center().x - (line.width + lead) / 2.;
    if let Some(glyph) = glyph {
        let at = Bounds::new(
            point(left, bounds.center().y - px(GLYPH) / 2.),
            size(px(GLYPH), px(GLYPH)),
        );
        let _ = window.paint_image(at, gpui::Corners::default(), glyph.clone(), 0, false);
    }
    let origin = point(left + lead, bounds.center().y - height / 2.);
    let _ = line.paint(origin, height, window, cx);
}

/// Where the pill of a name sits for the outline `target`, in a window of size `window`: above the
/// outline when there is room, else below, else to its right or its left; the first place that fits
/// whole in the window. A band as thin as a Status bar has no such place: the pill then sits at the
/// end of the outline, kept inside the window.
pub fn name_origin(
    target: Bounds<Pixels>,
    pill: Size<Pixels>,
    window: Size<Pixels>,
) -> Point<Pixels> {
    let gap = px(NAME_GAP);
    let along = |x: Pixels| x.min(window.width - pill.width).max(px(0.));
    let across = |y: Pixels| y.min(window.height - pill.height).max(px(0.));
    let centered = along(target.center().x - pill.width / 2.);
    let middle = across(target.center().y - pill.height / 2.);
    let fits = |origin: &Point<Pixels>| {
        origin.x >= px(0.)
            && origin.y >= px(0.)
            && origin.x + pill.width <= window.width
            && origin.y + pill.height <= window.height
    };
    [
        point(centered, target.top() - pill.height - gap),
        point(centered, target.bottom() + gap),
        point(target.right() + gap, middle),
        point(target.left() - pill.width - gap, middle),
    ]
    .into_iter()
    .find(fits)
    .unwrap_or_else(|| point(along(target.right() - pill.width), middle))
}

/// The name of the part a link of the chain stands for: its registry label, with the object or the
/// module it belongs to when the label alone would not say (`Dock › Frame`, not `Frame`), and the
/// instance when it says which one (an application key, a Dock name) rather than where (`2:1`, a
/// slot).
pub fn name_of(link: &Link) -> Option<String> {
    let registry = loof_registry::Registry;
    let node = registry.node(&link.node)?;
    let owner = node
        .id
        .rsplit_once('.')
        .and_then(|(parent, _)| registry.node(parent))
        .filter(|parent| names_its_children(parent.id));
    let label = match owner {
        Some(owner) => format!("{} › {}", owner.label, node.label),
        None => node.label.to_owned(),
    };
    Some(match link.instance.as_deref() {
        Some(instance) if !instance.is_empty() && slot_of(instance).is_none() => {
            format!("{label} · {instance}")
        }
        _ => label,
    })
}

/// What the module a chain stands on is called: its type (`CPU`), not the part of it under the pointer.
fn module_name(chain: &Chain) -> Option<String> {
    let link = chain.iter().find(|link| {
        link.instance
            .as_deref()
            .is_some_and(|i| slot_of(i).is_some())
    })?;
    // The nodes a Dock or a Status bar keeps for a module (`dock.modules.applications.indicators.focus`)
    // name the module it is, not the part.
    let node = link
        .node
        .strip_prefix("dock.")
        .or_else(|| link.node.strip_prefix("bar."))
        .unwrap_or(&link.node);
    let id = match node.strip_prefix("modules.") {
        Some(rest) => format!("modules.{}", rest.split('.').next()?),
        None => link.node.clone(),
    };
    Some(loof_registry::Registry.node(&id)?.label.to_owned())
}

/// The type of the module a chain stands on, as the registry segment its nodes carry (`cpu`, `tray`):
/// what `Show.accepts` is keyed by.
fn module_segment(chain: &Chain) -> Option<String> {
    let link = chain.iter().find(|link| {
        link.instance
            .as_deref()
            .is_some_and(|i| slot_of(i).is_some())
    })?;
    let node = link
        .node
        .strip_prefix("bar.")
        .or_else(|| link.node.strip_prefix("dock."))
        .unwrap_or(&link.node);
    Some(node.strip_prefix("modules.")?.split('.').next()?.to_owned())
}

/// A module is dragged out of `surface`, or no more: the drag starts or ends there. Past the
/// threshold, if other objects take the module, they are aimed at like a carried module's (the layer
/// of the desktop follows the pointer with its name, outlines them, and their zones open within reach);
/// when the drag ends, however it ends, they close. Called after every event that may start or end a
/// drag of `surface`, with the App the layer needs to open its windows.
fn sync_move(surface: &str, cx: &mut App) {
    match with(|state| move_change(state, surface)) {
        Some(MoveChange::Began(name)) => crate::pick_layer::moving(cx, Some(name)),
        Some(MoveChange::Ended) => {
            crate::pick_layer::moving(cx, None);
            // The windows that showed the zones of another object repaint without them.
            for handle in with(|state| {
                state
                    .surfaces
                    .values()
                    .filter_map(|frame| frame.handle)
                    .collect::<Vec<_>>()
            }) {
                let _ = cx.update_window(handle, |_, window, _| window.refresh());
            }
        }
        None => {}
    }
}

/// What a drag of `surface` did to the aim at the other objects.
#[derive(Debug, PartialEq)]
enum MoveChange {
    /// The module, named, is dragged toward other objects that take it.
    Began(String),
    /// The drag is over; the aim is shut.
    Ended,
}

/// [`sync_move`] without the layer and the windows.
fn move_change(state: &mut State, surface: &str) -> Option<MoveChange> {
    let dragging = state
        .surfaces
        .get(surface)
        .and_then(|frame| frame.drag.dragging())
        .map(|dragging| dragging.from.clone());
    match (dragging, state.moving.is_some()) {
        (Some(from), false) => {
            // Placing something takes no drag, so there is no Place to share the aim with.
            let targets: Vec<Target> = module_segment(&from)
                .and_then(|segment| {
                    state
                        .accepts
                        .iter()
                        .find(|accepts| accepts.module == segment)
                })
                .map(|accepts| {
                    accepts
                        .targets
                        .iter()
                        .filter(|target| target.instance.as_deref() != Some(surface))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if targets.is_empty() || state.carry.is_some() {
                return None;
            }
            let name = module_name(&from).unwrap_or_else(|| "Module".to_owned());
            state.moving = Some(Moving {
                from: surface.to_owned(),
                name: name.clone(),
                targets,
            });
            Some(MoveChange::Began(name))
        }
        (None, true) if state.moving.as_ref().is_some_and(|m| m.from == surface) => {
            state.moving = None;
            state.aim.open = None;
            state.aim.cursor = None;
            for frame in state.surfaces.values_mut() {
                frame.carrying.left();
                frame.aimed = None;
            }
            Some(MoveChange::Ended)
        }
        _ => None,
    }
}

/// The name that follows the pointer while a module is dragged toward the other objects.
pub(crate) fn moving_name() -> Option<String> {
    with(|state| state.moving.as_ref().map(|moving| moving.name.clone()))
}

/// Where a module let go at `at` (a point of the window of `surface`) lands on another object, if it
/// was dragged toward them and let go within reach of one that takes it: that object, the zone and the
/// rank the caret stands at. The pointer is read in the coordinates of the screen, so a window the
/// pointer has left is no obstacle.
fn moving_landing(state: &State, surface: &str, at: (f32, f32)) -> Option<(String, DropTarget)> {
    let moving = state
        .moving
        .as_ref()
        .filter(|moving| moving.from == surface)?;
    let geometry = state.surfaces.get(&moving.from)?.geometry?;
    let (x, y) = geometry.desktop(at);
    let (surface, over) = reading(state, Some((x.round() as i32, y.round() as i32)))?;
    Some((
        surface,
        DropTarget {
            node: over.zone.node,
            instance: over.zone.instance,
            index: over.index,
        },
    ))
}

/// Whether the label of a child of `node` reads better under it: an object (`dock`, `bar`) or a
/// module (`modules.cpu`), the things a user points at; not a grouping node.
fn names_its_children(node: &str) -> bool {
    matches!(node, "dock" | "bar")
        || matches!(
            node,
            "surfaces.flyout" | "surfaces.panel" | "surfaces.overlay"
        )
        || node
            .strip_prefix("modules.")
            .is_some_and(|rest| !rest.contains('.') && rest != "common")
}

/// `zone:index`, how a module of a Bar or a Dock is named: its zone (0 Start, 1 Center, 2 End) and its
/// place in the declaration of that zone.
pub(crate) fn slot_of(instance: &str) -> Option<(usize, usize)> {
    let (zone, index) = instance.split_once(':')?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(zone) || !digits(index) {
        return None;
    }
    Some((zone.parse().ok()?, index.parse().ok()?))
}

fn listen(surface: &str, commands: &Sender<Command>, window: &mut Window) {
    let origin = window.bounds().origin;
    let (name, link) = (surface.to_owned(), commands.clone());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let whole = pick_drag::Rect::of_size(window.bounds().size);
        let arrived = Instant::now();
        let queued = queued_since();
        // A module in the hand: the pointer is the drag's, the hover is quiet.
        let dragged = with(|state| {
            let frame = state.surfaces.entry(name.clone()).or_default();
            if !frame.drag.busy() {
                return None;
            }
            // The button went up where the window could not hear it, or `Esc` is down: let go.
            if event.pressed_button != Some(MouseButton::Left) || crate::native::escape_down() {
                frame.drag.cancel();
                return Some(Step::Moved);
            }
            Some(
                frame
                    .drag
                    .moved(coords(event.position), &frame.spots, whole),
            )
        });
        if let Some(step) = dragged {
            if step == Step::Moved {
                window.refresh();
            }
            // The window keeps the mouse while the button is held: the pointer may be far outside it,
            // over another object, which the layer and the windows of the others read from the system.
            sync_move(&name, cx);
            return;
        }
        // Something to place: the pointer is the layer's, read from the system, and the hover is quiet.
        let carried = with(|state| {
            state.carry.as_ref()?;
            let frame = state.surfaces.entry(name.clone()).or_default();
            // `Esc` is down: a press that is held is let go.
            if crate::native::escape_down() {
                frame.carrying.cancel();
            }
            frame.hover.clear();
            Some(())
        });
        if carried.is_some() {
            return;
        }
        let changed = with(|state| {
            let frame = state.surfaces.entry(name.clone()).or_default();
            frame.pointer = Some(event.position);
            let chain = hit(&frame.spots, event.position, origin);
            if chain == frame.hover {
                return None;
            }
            frame.hover = chain.clone();
            // Another chain: the walk starts again.
            frame.walked = None;
            frame.wheel = 0.;
            state.latency.moved(arrived, queued);
            Some(chain)
        });
        if let Some(chain) = changed {
            window.refresh();
            tell(&link, method::HOVER, &name, chain);
        }
    });
    let (name, link) = (surface.to_owned(), commands.clone());
    window.on_mouse_event(move |_: &MouseExitEvent, phase, window, _| {
        if phase == DispatchPhase::Capture {
            let left = with(|state| {
                let frame = state.surfaces.entry(name.clone()).or_default();
                frame.walked = None;
                frame.wheel = 0.;
                !std::mem::take(&mut frame.hover).is_empty()
            });
            // Settings walks the chain it was last told: it must not walk one the pointer has left.
            if left {
                tell(&link, method::HOVER, &name, Chain::new());
            }
            window.refresh();
        }
    });
    let (name, link) = (surface.to_owned(), commands.clone());
    window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
        // `Shift` + wheel goes to the desktop, as `Shift` + click does.
        if phase != DispatchPhase::Capture || event.modifiers.shift {
            return;
        }
        // The wheel is Pick's while the pointer is on an object, and the desktop's otherwise, a drag
        // or a Place included.
        let walk = with(|state| {
            if state.carry.is_some() || state.moving.is_some() {
                return None;
            }
            let frame = state.surfaces.entry(name.clone()).or_default();
            if frame.drag.busy() || frame.hover.is_empty() {
                return None;
            }
            let steps = wheel_steps(&mut frame.wheel, event.delta);
            Some((frame.hover.clone(), steps))
        });
        let Some((chain, steps)) = walk else {
            return;
        };
        cx.stop_propagation();
        window.prevent_default();
        for _ in 0..steps.unsigned_abs() {
            tell_event(
                &link,
                method::WALK,
                PickEvent::Walk {
                    surface: name.clone(),
                    chain: chain.clone(),
                    narrower: steps > 0,
                },
            );
        }
    });
    let (name, link) = (surface.to_owned(), commands.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        // `Shift` + click goes to the desktop as if Pick were off.
        if phase != DispatchPhase::Capture || event.modifiers.shift {
            return;
        }
        let (chain, held) = with(|state| {
            let active = state.active;
            let frame = state.surfaces.entry(name.clone()).or_default();
            frame.pressed = true;
            // Something to place: a press is a click on a zone or nothing, never a select or a drag.
            if state.carry.is_some() {
                if event.button == MouseButton::Left {
                    let layout = carried_layout(&frame.spots, &state.targets);
                    frame.carrying.press(coords(event.position), &layout);
                }
                return (Chain::new(), true);
            }
            let chain = hit(&frame.spots, event.position, origin);
            // A press on a module may become a drag: its select waits for the release.
            let held = event.button == MouseButton::Left
                && frame
                    .drag
                    .press(active, &chain, coords(event.position), &frame.spots);
            (chain, held)
        });
        cx.stop_propagation();
        window.prevent_default();
        if !held && !chain.is_empty() {
            walk_done(&name);
            tell(&link, method::SELECT, &name, chain);
        }
    });
    let (name, link) = (surface.to_owned(), commands.clone());
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let whole = pick_drag::Rect::of_size(window.bounds().size);
        let (taken, release, placed, cancels, across) = with(|state| {
            let carrying = state.carry.is_some();
            let frame = state.surfaces.entry(name.clone()).or_default();
            let left = event.button == MouseButton::Left;
            let from = frame.drag.dragging().map(|dragging| dragging.from.clone());
            let release = if left {
                frame
                    .drag
                    .release(coords(event.position), &frame.spots, whole)
            } else {
                Release::Nothing
            };
            // Let go on no zone and no tile of its own object, within reach of another object that
            // takes it: the module goes there. The mouse is this window's whatever the pointer is
            // over, so the place is read in the coordinates of the screen.
            let across = match (&release, from) {
                (Release::Cancelled, Some(from)) => {
                    moving_landing(state, &name, coords(event.position)).map(|to| (from, to))
                }
                _ => None,
            };
            let frame = state.surfaces.entry(name.clone()).or_default();
            // A click that began on a zone and ends on one places; Pick ending or the carry going
            // while the button was down leaves it unheard.
            let placed = if !left {
                None
            } else if carrying {
                let layout = carried_layout(&frame.spots, &state.targets);
                frame.carrying.release(coords(event.position), &layout)
            } else {
                frame.carrying.cancel();
                None
            };
            let cancels = carrying && event.button == MouseButton::Right;
            (
                std::mem::take(&mut frame.pressed),
                release,
                placed,
                cancels,
                across,
            )
        });
        if taken {
            cx.stop_propagation();
        }
        if let Some(to) = placed {
            tell_event(
                &link,
                method::PLACED,
                PickEvent::Placed {
                    surface: name.clone(),
                    to,
                },
            );
            window.refresh();
        }
        // The right button cancels a placement wherever it is clicked, as on the layer.
        if cancels {
            tell_event(&link, method::CANCEL, PickEvent::Cancel);
        }
        match release {
            Release::Click(chain) => {
                walk_done(&name);
                tell(&link, method::SELECT, &name, chain);
            }
            Release::Drop { from, landing } => {
                // Exactly one of the three, as the contract says.
                let (to, standby, outside) = match landing {
                    Landing::Zone(to) => (Some(to), false, false),
                    Landing::Standby => (None, true, false),
                    Landing::Remove => (None, false, true),
                };
                tell_event(
                    &link,
                    method::DROP,
                    PickEvent::Drop {
                        surface: name.clone(),
                        from,
                        to,
                        to_surface: None,
                        outside,
                        standby,
                    },
                );
                window.refresh();
            }
            Release::Cancelled => {
                // On another object that takes the module: it goes there.
                if let Some((from, (to_surface, to))) = across {
                    tell_event(
                        &link,
                        method::DROP,
                        PickEvent::Drop {
                            surface: name.clone(),
                            from,
                            to: Some(to),
                            to_surface: Some(to_surface),
                            outside: false,
                            standby: false,
                        },
                    );
                }
                window.refresh();
            }
            Release::Nothing => {}
        }
        sync_move(&name, cx);
    });
    // `Esc` where the shell window has the keyboard; elsewhere the move above hears it, and Settings
    // ends Pick with it.
    let name = surface.to_owned();
    window.on_key_event(move |event: &KeyDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && event.keystroke.key == "escape"
            && with(|state| {
                state
                    .surfaces
                    .get_mut(&name)
                    .is_some_and(|frame| frame.drag.cancel() | frame.carrying.cancel())
            })
        {
            window.refresh();
            sync_move(&name, cx);
        }
    });
}

/// A click ends the walk of the chain under the pointer: Settings selects the level it reached, and
/// the next click starts from the funnel again.
fn walk_done(surface: &str) {
    with(|state| {
        if let Some(frame) = state.surfaces.get_mut(surface) {
            frame.walked = None;
        }
    });
}

/// A point of the window as the drag reads it.
fn coords(at: Point<Pixels>) -> (f32, f32) {
    (f32::from(at.x), f32::from(at.y))
}

fn tell(commands: &Sender<Command>, method: &'static str, surface: &str, chain: Chain) {
    let event = match method {
        method::SELECT => PickEvent::Select {
            surface: surface.to_owned(),
            chain,
        },
        _ => PickEvent::Hover {
            surface: surface.to_owned(),
            chain,
        },
    };
    tell_event(commands, method, event);
}

/// Sends `event` as the params of `method`: the fields of the event, without its `action`.
pub(crate) fn tell_event(commands: &Sender<Command>, method: &'static str, event: PickEvent) {
    let mut params = event.to_payload();
    if let Some(fields) = params.as_object_mut() {
        fields.remove("action");
    }
    let _ = commands.send(Command::notify(method, params));
}

/// How long the message being handled waited in the thread's queue, by the clock of Windows
/// (`GetMessageTime`, 10 to 16 ms granularity).
fn queued_since() -> Option<Duration> {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetTickCount;
        use windows::Win32::UI::WindowsAndMessaging::GetMessageTime;
        // SAFETY: both read a clock of the calling thread and take no argument.
        let (now, sent) = unsafe { (GetTickCount(), GetMessageTime() as u32) };
        let waited = now.wrapping_sub(sent);
        (waited < 10_000).then(|| Duration::from_millis(u64::from(waited)))
    }
    #[cfg(not(windows))]
    None
}

/// The time from a pointer move that changes the hovered part to its outline: on screen (painted,
/// then presented), and how long Windows held the move before GPUI read it.
#[derive(Default)]
struct Latency {
    pending: Option<(Instant, Option<Duration>)>,
    painting: Option<(Instant, Option<Duration>)>,
    paint: Vec<Duration>,
    present: Vec<Duration>,
    queue: Vec<Duration>,
}

impl Latency {
    fn moved(&mut self, at: Instant, queued: Option<Duration>) {
        self.pending = Some((at, queued));
    }

    fn painted(&mut self) -> bool {
        let Some((at, queued)) = self.pending.take() else {
            return false;
        };
        self.paint.push(at.elapsed());
        self.painting = Some((at, queued));
        true
    }

    fn presented(&mut self) {
        if let Some((at, queued)) = self.painting.take() {
            let present = at.elapsed();
            self.present.push(present);
            if let Some(queued) = queued {
                self.queue.push(queued);
            }
            if self.present.len().is_multiple_of(200) {
                self.report();
            }
        }
    }

    fn report(&self) {
        eprintln!(
            "[loof-gpui-host] pick latency: {} moves · paint p50 {} p95 {} · present p50 {} p95 {} · queue p95 {}",
            self.present.len(),
            ms(percentile(&self.paint, 0.50)),
            ms(percentile(&self.paint, 0.95)),
            ms(percentile(&self.present, 0.50)),
            ms(percentile(&self.present, 0.95)),
            ms(percentile(&self.queue, 0.95)),
        );
    }
}

fn ms(duration: Option<Duration>) -> String {
    duration.map_or("–".into(), |duration| {
        format!("{:.1} ms", duration.as_secs_f64() * 1000.)
    })
}

/// The `rank` quantile (nearest rank) of `samples`.
pub fn percentile(samples: &[Duration], rank: f64) -> Option<Duration> {
    let mut sorted = samples.to_vec();
    sorted.sort();
    let index = ((rank * sorted.len() as f64).ceil() as usize).checked_sub(1)?;
    sorted.get(index.min(sorted.len() - 1)).copied()
}

/// Tests only: the latency samples so far (paint, present, queue).
#[cfg(test)]
pub fn samples() -> (Vec<Duration>, Vec<Duration>, Vec<Duration>) {
    with(|state| {
        let latency = &state.latency;
        (
            latency.paint.clone(),
            latency.present.clone(),
            latency.queue.clone(),
        )
    })
}

/// Tests only: the pointer is at `cursor`, as the layer of the desktop reads it.
#[cfg(test)]
pub(crate) fn tick_for_test(cursor: Option<(i32, i32)>) {
    with(|state| aim_at(state, cursor));
}

/// Tests only: the outline of the module that has just appeared is frozen `at` milliseconds into its
/// play, for a picture (reading one back takes longer than the outline lasts).
#[cfg(test)]
pub(crate) fn freeze_fresh(at: Option<f32>) {
    FRESH_FROZEN.set(at);
}

/// Tests only: a surface that painted `spots` last, in a window whose client area starts at `origin`
/// (physical pixels of the virtual desktop) at `scale`, without there being a window to paint them.
#[cfg(test)]
pub(crate) fn seed(surface: &str, origin: (f32, f32), scale: f32, spots: Vec<Spot>) {
    with(|state| {
        state.surfaces.insert(
            surface.to_owned(),
            Frame {
                spots,
                geometry: Some(Geometry { origin, scale }),
                ..Frame::default()
            },
        );
    });
}

/// Tests only: the surface whose zones a carried or dragged module has open.
#[cfg(test)]
pub(crate) fn open_for_test() -> Option<String> {
    with(|state| state.aim.open.clone())
}

#[cfg(test)]
thread_local! {
    /// Tests only: the size of the window of a surface, when the stage that paints it is larger.
    static PINNED_EXTENT: RefCell<HashMap<String, (f32, f32)>> = RefCell::new(HashMap::new());
}

/// Tests only: `surface` is a window of `extent` logical pixels, whatever window paints it.
#[cfg(test)]
pub(crate) fn pin_extent_for_test(surface: &str, extent: (f32, f32)) {
    PINNED_EXTENT.with_borrow_mut(|pinned| pinned.insert(surface.to_owned(), extent));
}

/// Tests only: the module `chain` of `surface` is pressed at `press` and dragged to `to` (both in the
/// window of `surface`, which is `window`), as the mouse events of its window would do. True if other
/// objects are now aimed at.
#[cfg(test)]
pub(crate) fn drag_for_test(
    surface: &str,
    chain: &Chain,
    press: (f32, f32),
    to: (f32, f32),
    window: pick_drag::Rect,
) -> bool {
    with(|state| {
        let frame = state.surfaces.entry(surface.to_owned()).or_default();
        let spots = frame.spots.clone();
        if !frame.drag.busy() {
            assert!(frame.drag.press(true, chain, press, &spots), "a module");
        }
        frame.drag.moved(to, &spots, window);
        move_change(state, surface);
        state.moving.is_some()
    })
}

/// Tests only: the boxes `surface` painted last.
#[cfg(test)]
pub fn spots(surface: &str) -> Vec<Spot> {
    with(|state| {
        state
            .surfaces
            .get(surface)
            .map(|frame| frame.spots.clone())
            .unwrap_or_default()
    })
}

/// The registry node of a Bar or Dock module: its chip when it has one, else the module.
pub fn module_node(module: &crate::bar::Module, surface: Object) -> String {
    use crate::bar::Module;
    match (module.chip_kind(), module) {
        (Some(kind), _) if surface == Object::Bar => format!("modules.{}.chip", type_of(kind)),
        (Some(crate::bar_theme::ChipKind::Tray), _) => "dock.modules.tray".into(),
        (Some(kind), _) => format!("modules.{}", type_of(kind)),
        (None, Module::Separator) => format!("{}.modules.separator", surface.id()),
        (None, Module::Spacer(_)) => "modules.spacer".into(),
        (None, _) => "modules".into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Object {
    Bar,
    Dock,
}

impl Object {
    pub fn id(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Dock => "dock",
        }
    }
}

/// The registry segment of a module type (`modules.<segment>`).
pub fn type_of(kind: crate::bar_theme::ChipKind) -> &'static str {
    kind.registry_id()
}

/// How a node of the registry is designated on the desktop: the coverage gate below reads it.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub enum Carry {
    /// The host tags boxes with this node (`{type}`: any module type).
    Marked,
    /// Designated through another node's box, then chosen in `Parts` or `States`.
    Via(&'static str),
    /// No box on the desktop, for a reason of the closed list [`reason`].
    Unmarked(&'static str),
}

/// Why a node has no box on the desktop. The list is closed: the gate refuses any other text, and
/// refuses a reason nobody uses, so a reason cannot linger once its work is done.
pub mod reason {
    /// A decision of the Theme's recipe, shown by the scope (◎) wherever it applies.
    pub const RECIPE: &str = "recipe: shown by the scope";
    /// Drawn by no surface (shell behaviour, the Launcher that opens on its shortcut).
    pub const NO_SURFACE: &str = "no surface";
    /// The defaults of an object that does not exist yet.
    pub const DEFAULTS: &str = "defaults of an object not created yet";

    /// Every reason there is.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: &[&str] = &[RECIPE, NO_SURFACE, DEFAULTS];
}

/// What carries each part of the registry, by node id: a simple setting is carried by the entry of
/// its nearest node listed here.
#[cfg_attr(not(test), allow(dead_code))]
pub const COVERAGE: &[(&str, Carry)] = &[
    ("bar", Carry::Marked),
    ("bar.frame", Carry::Marked),
    ("bar.background", Carry::Marked),
    ("bar.modules.separator", Carry::Marked),
    ("bar.modules.common", Carry::Via("modules.{type}.chip")),
    (
        "bar.modules.applications",
        Carry::Via("modules.applications.chip"),
    ),
    ("bar.modules.tray", Carry::Via("modules.tray.chip")),
    ("dock", Carry::Marked),
    ("dock.frame", Carry::Marked),
    ("dock.background", Carry::Marked),
    ("dock.items", Carry::Marked),
    ("dock.modules.tray", Carry::Marked),
    ("dock.modules.separator", Carry::Marked),
    ("dock.modules.common", Carry::Via("modules.{type}")),
    ("dock.modules.text", Carry::Via("modules.{type}")),
    // The marks on the icons of the applications, tagged with the slot of the module in the Dock;
    // the setting they share is carried by any of them.
    (
        "dock.modules.applications.indicators.open-window",
        Carry::Marked,
    ),
    ("dock.modules.applications.indicators.focus", Carry::Marked),
    (
        "dock.modules.applications.indicators.counter",
        Carry::Marked,
    ),
    (
        "dock.modules.applications.indicators",
        Carry::Via("dock.modules.applications.indicators.focus"),
    ),
    ("dock.modules.applications", Carry::Via("dock.items")),
    ("modules.{type}", Carry::Marked),
    ("modules.{type}.chip", Carry::Marked),
    ("modules.spacer", Carry::Marked),
    ("modules.common", Carry::Via("modules.{type}.chip")),
    ("modules.separator", Carry::Via("bar.modules.separator")),
    ("modules.applications.previews", Carry::Via("dock.items")),
    ("effects.dock-app-response", Carry::Via("dock.items")),
    ("effects.dock-organic-motion", Carry::Via("dock.items")),
    ("effects.liquid", Carry::Via("dock.items")),
    // The wind of Weather leans the icons of a Dock in its gusts.
    ("effects.weather", Carry::Via("dock.items")),
    // The tray's drag plays on the systray of a Bar, a module like the others.
    ("effects.systray-drag", Carry::Via("modules.{type}.chip")),
    // The popups: each kind tags its surface, its frame and background, and its items
    // (`popup::tag_frame`, `popup::tag_item`). The Launcher draws none of them (`launcher` below).
    ("surfaces", Carry::Marked),
    ("surfaces.common", Carry::Via("surfaces.{kind}")),
    ("effects.surface-motion", Carry::Via("surfaces")),
    ("shell", Carry::Unmarked(reason::RECIPE)),
    ("palette", Carry::Unmarked(reason::RECIPE)),
    ("shape", Carry::Unmarked(reason::RECIPE)),
    ("material", Carry::Unmarked(reason::RECIPE)),
    // The icon pack the Modules draw from: a decision of the recipe, which their `icon` part
    // inherits.
    ("icons", Carry::Unmarked(reason::RECIPE)),
    ("behavior", Carry::Unmarked(reason::NO_SURFACE)),
    ("launcher", Carry::Unmarked(reason::NO_SURFACE)),
    ("bar.defaults", Carry::Unmarked(reason::DEFAULTS)),
    ("dock.defaults", Carry::Unmarked(reason::DEFAULTS)),
];

/// The entry of [`COVERAGE`] that carries `id` (a param or a node): the nearest of its ancestors
/// listed, a module type matching `{type}`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn carrier(id: &str) -> Option<(&'static str, Carry)> {
    std::iter::successors(Some(id), |id| id.rsplit_once('.').map(|(up, _)| up)).find_map(|up| {
        COVERAGE
            .iter()
            .find(|(node, _)| matches_pattern(node, up))
            .copied()
    })
}

/// The popup surfaces, as the registry segment `surfaces.<kind>` names them.
#[cfg_attr(not(test), allow(dead_code))]
pub const POPUP_KINDS: [&str; 3] = ["flyout", "panel", "overlay"];

/// The ids a pattern stands for: `modules.{type}.chip` is `modules.cpu.chip` for every module type of
/// the host, `surfaces.{kind}` the Flyout, the Panel and the Overlay.
#[cfg_attr(not(test), allow(dead_code))]
fn expand(pattern: &str) -> Vec<String> {
    if let Some((head, tail)) = pattern.split_once("{type}") {
        return crate::bar_theme::ChipKind::ALL
            .iter()
            .map(|kind| format!("{head}{}{tail}", type_of(*kind)))
            .collect();
    }
    if let Some((head, tail)) = pattern.split_once("{kind}") {
        return POPUP_KINDS
            .iter()
            .map(|kind| format!("{head}{kind}{tail}"))
            .collect();
    }
    vec![pattern.to_owned()]
}

#[cfg_attr(not(test), allow(dead_code))]
fn matches_pattern(pattern: &str, id: &str) -> bool {
    expand(pattern).iter().any(|expanded| expanded == id)
}

#[cfg(test)]
mod trace_tests {
    use super::*;

    #[test]
    fn an_outline_draws_itself_then_the_glow_leaves_the_plain_one() {
        let start = trace_look(0., 340.).unwrap();
        assert!(start.0.abs() < 1e-3);
        assert_eq!((start.1, start.2), (1., false));
        let drawing = trace_look(120., 340.).unwrap();
        assert!(drawing.0 > 0. && drawing.0 < 1. && !drawing.2);
        let leaving = trace_look(300., 340.).unwrap();
        assert_eq!(leaving.0, 1.);
        assert!(leaving.1 > 0. && leaving.1 < 1. && leaving.2);
        assert_eq!(trace_look(340., 340.), None);
    }

    #[test]
    fn a_hover_outlines_the_box_under_the_pointer_when_several_answer_for_it() {
        // The dots of the applications: three boxes, one module.
        let dot = |x: f32| {
            let mut spot = Spot::new(
                "dock.modules.applications.indicators.open-window",
                Some("1:0".to_owned()),
            );
            spot.bounds = Bounds::new(point(px(x), px(50.)), size(px(4.), px(4.)));
            spot
        };
        let spots = [dot(10.), dot(60.), dot(110.)];
        let target = Target {
            node: spots[0].node.clone(),
            instance: spots[0].instance.clone(),
        };
        let at = |x: f32| Some(point(px(x), px(52.)));
        let under = |pointer| box_under(&spots, &target, pointer).map(|spot| spot.bounds);
        assert_eq!(under(at(112.)), Some(spots[2].bounds));
        assert_eq!(under(at(62.)), Some(spots[1].bounds));
        // The pointer on none of them, or unknown: a box all the same.
        assert_eq!(under(at(300.)), Some(spots[0].bounds));
        assert_eq!(under(None), Some(spots[0].bounds));
    }

    #[test]
    fn nested_boxes_of_one_target_give_the_hover_the_narrowest() {
        let boxed = |x: f32, side: f32| {
            let mut spot = Spot::new("dock.items", None);
            spot.bounds = Bounds::new(point(px(x), px(0.)), size(px(side), px(side)));
            spot
        };
        let spots = [boxed(0., 100.), boxed(20., 10.)];
        let target = Target {
            node: "dock.items".to_owned(),
            instance: None,
        };
        let at = Some(point(px(25.), px(5.)));
        assert_eq!(
            box_under(&spots, &target, at).map(|spot| spot.bounds),
            Some(spots[1].bounds)
        );
    }

    #[test]
    fn a_selection_keeps_its_trace_while_its_box_changes() {
        let selected = |node: &str| Target {
            node: node.to_owned(),
            instance: None,
        };
        let (mut slot, start) = (None, Instant::now());
        assert_eq!(traced(&mut slot, Some(selected("dock")), start), Some(0.));
        // The box grows with the value being set: the key is the thing, so nothing draws again.
        let later = start + Duration::from_millis(100);
        assert_eq!(traced(&mut slot, Some(selected("dock")), later), Some(100.));
        assert_eq!(traced(&mut slot, Some(selected("bar")), later), Some(0.));
    }

    #[test]
    fn a_notch_of_the_wheel_is_one_step_whatever_the_lines_it_counts() {
        let lines = |y: f32| ScrollDelta::Lines(point(0., y));
        let mut rest = 0.;
        // Up is toward the child, down toward the parent.
        assert_eq!(wheel_steps(&mut rest, lines(3.)), 1);
        assert_eq!(wheel_steps(&mut rest, lines(1.)), 1);
        assert_eq!(wheel_steps(&mut rest, lines(-3.)), -1);
        // A wheel that spins freely adds up its fractions to a step.
        assert_eq!(wheel_steps(&mut rest, lines(0.4)), 0);
        assert_eq!(wheel_steps(&mut rest, lines(0.4)), 0);
        assert_eq!(wheel_steps(&mut rest, lines(0.4)), 1);
        assert_eq!(rest, 0.);
        assert_eq!(wheel_steps(&mut rest, lines(0.)), 0);
    }

    #[test]
    fn a_touchpad_makes_a_step_per_forty_pixels_and_forgets_its_travel_when_it_turns() {
        let pixels = |y: f32| ScrollDelta::Pixels(point(px(0.), px(y)));
        let mut rest = 0.;
        assert_eq!(wheel_steps(&mut rest, pixels(25.)), 0);
        assert_eq!(wheel_steps(&mut rest, pixels(25.)), 1);
        assert_eq!(rest, 10.);
        // The other way: the 10 px left are not owed to the new direction.
        assert_eq!(wheel_steps(&mut rest, pixels(-30.)), 0);
        assert_eq!(wheel_steps(&mut rest, pixels(-50.)), -2);
        assert_eq!(rest, -0.);
        assert_eq!(wheel_steps(&mut rest, pixels(f32::NAN)), 0);
    }

    #[test]
    fn the_level_walked_to_holds_for_the_chain_it_was_told_for_and_no_other() {
        let link = |node: &str, instance: Option<&str>| Link {
            node: node.to_owned(),
            instance: instance.map(str::to_owned),
            bounds: None,
        };
        let items = vec![
            link("dock.items", Some("firefox")),
            link("dock", Some("main")),
        ];
        let walked = |chain: Vec<Link>| PickEvent::Walked {
            surface: "main".into(),
            chain,
            target: Target {
                node: "dock".into(),
                instance: Some("main".into()),
            },
            label: "Dock".into(),
        };
        seed("main", (0., 0.), 1., Vec::new());
        with(|state| state.surfaces.get_mut("main").unwrap().hover = items.clone());
        // Told for another chain (the pointer moved on): ignored.
        apply(walked(vec![link("dock", Some("main"))]));
        assert_eq!(with(|state| state.surfaces["main"].walked.clone()), None);
        apply(walked(items));
        let held = with(|state| state.surfaces["main"].walked.clone());
        assert_eq!(held.map(|walked| walked.label), Some("Dock".to_owned()));
        // Pick ending lets everything go.
        apply(PickEvent::End);
        assert!(with(|state| state.surfaces.is_empty()));
    }

    #[test]
    fn a_new_box_starts_again_and_no_box_forgets() {
        let bounds = |x: f32| Bounds::new(point(px(x), px(0.)), size(px(10.), px(10.)));
        let (mut slot, start) = (None, Instant::now());
        assert_eq!(traced(&mut slot, Some(bounds(0.)), start), Some(0.));
        let later = start + Duration::from_millis(100);
        assert_eq!(traced(&mut slot, Some(bounds(0.)), later), Some(100.));
        assert_eq!(traced(&mut slot, Some(bounds(5.)), later), Some(0.));
        assert_eq!(traced(&mut slot, None, later), None);
        assert!(slot.is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};
    use loof_registry::Registry;

    fn spot(node: &str, instance: Option<&str>, x: f32, y: f32, w: f32, h: f32) -> Spot {
        Spot {
            bounds: Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
            ..Spot::new(node, instance.map(str::to_owned))
        }
    }

    fn dock() -> Vec<Spot> {
        vec![
            spot("dock", Some("main-dock"), 100., 220., 400., 64.).framed(
                "dock.frame",
                4.,
                "dock.background",
            ),
            spot("dock.items", Some("firefox"), 120., 228., 48., 48.),
            spot("dock.items", Some("code"), 176., 228., 48., 48.),
            spot("modules.datetime", Some("3"), 400., 228., 80., 48.),
        ]
    }

    fn nodes(chain: &Chain) -> Vec<String> {
        chain
            .iter()
            .map(|link| match &link.instance {
                Some(instance) => format!("{}[{instance}]", link.node),
                None => link.node.clone(),
            })
            .collect()
    }

    #[test]
    fn an_item_names_itself_then_the_items_then_its_dock() {
        let chain = hit(&dock(), point(px(130.), px(240.)), point(px(0.), px(0.)));
        assert_eq!(
            nodes(&chain),
            ["dock.items[firefox]", "dock.items", "dock[main-dock]"]
        );
        // The bounds go to Settings in screen coordinates.
        let chain = hit(&dock(), point(px(130.), px(240.)), point(px(10.), px(800.)));
        assert_eq!(chain[0].bounds, Some([130., 1028., 48., 48.]));
        assert_eq!(chain[1].bounds, None);
    }

    #[test]
    fn the_edge_names_the_frame_and_the_gaps_the_background() {
        let at_edge = hit(&dock(), point(px(102.), px(250.)), point(px(0.), px(0.)));
        assert_eq!(
            nodes(&at_edge),
            ["dock.frame[main-dock]", "dock[main-dock]"]
        );
        let between = hit(&dock(), point(px(171.), px(250.)), point(px(0.), px(0.)));
        assert_eq!(
            nodes(&between),
            ["dock.background[main-dock]", "dock[main-dock]"]
        );
        assert!(hit(&dock(), point(px(50.), px(50.)), point(px(0.), px(0.))).is_empty());
    }

    #[test]
    fn a_chip_names_its_module_between_itself_and_the_bar() {
        let spots = vec![
            spot("bar", Some("main-bar"), 0., 0., 1920., 32.),
            spot("modules.cpu.chip", Some("2:1"), 1500., 4., 60., 24.),
        ];
        let chain = hit(&spots, point(px(1510.), px(10.)), point(px(0.), px(0.)));
        assert_eq!(
            nodes(&chain),
            [
                "modules.cpu.chip[2:1]",
                "modules.cpu.chip",
                "modules.cpu",
                "bar[main-bar]"
            ]
        );
    }

    #[test]
    fn hit_test_of_a_crowded_dock_stays_far_below_a_frame() {
        // 60 items and 6 modules: more than a real Dock shows.
        let mut spots = dock();
        for index in 0..66 {
            let x = 100. + index as f32 * 6.;
            spots.push(spot(
                "dock.items",
                Some(&index.to_string()),
                x,
                228.,
                6.,
                48.,
            ));
        }
        let started = Instant::now();
        let rounds = 10_000;
        for round in 0..rounds {
            let x = 100. + (round % 400) as f32;
            std::hint::black_box(hit(&spots, point(px(x), px(250.)), point(px(0.), px(0.))));
        }
        let each = started.elapsed() / rounds;
        eprintln!("hit test, 70 boxes: {each:?} per call");
        assert!(each < Duration::from_millis(1), "{each:?}");
    }

    /// The gate: a `simple` setting that is added to the registry must be designable on the desktop
    /// or say, from the closed list [`reason`], why it is not. The build fails otherwise.
    #[test]
    fn every_simple_setting_has_a_carrier_on_the_desktop_or_a_stated_reason() {
        use loof_registry::{Level, Registry, Status};
        let mut missing = Vec::new();
        let mut strays = Vec::new();
        let mut unmarked: HashMap<&str, usize> = HashMap::new();
        let mut designable = 0;
        for param in Registry.params() {
            if param.level != Level::Simple || param.status != Status::Active {
                continue;
            }
            match carrier(param.id) {
                None => missing.push(param.id),
                Some((_, Carry::Marked | Carry::Via(_))) => designable += 1,
                Some((node, Carry::Unmarked(why))) => {
                    if !reason::ALL.contains(&why) {
                        strays.push(format!("{} ({node}): {why}", param.id));
                    }
                    *unmarked.entry(why).or_default() += 1;
                }
            }
        }
        let mut unmarked: Vec<_> = unmarked.into_iter().collect();
        unmarked.sort();
        eprintln!("designable: {designable}, without a carrier: {unmarked:?}");
        assert!(
            missing.is_empty(),
            "no carrier nor stated reason, list them in COVERAGE: {missing:#?}"
        );
        assert!(
            strays.is_empty(),
            "a reason outside the closed list `pick::reason`: {strays:#?}"
        );
        assert!(designable > 0);
    }

    #[test]
    fn the_reasons_are_a_closed_list_that_is_all_used() {
        for why in reason::ALL {
            assert!(
                COVERAGE
                    .iter()
                    .any(|(_, carry)| matches!(carry, Carry::Unmarked(used) if used == why)),
                "{why:?} explains no node any more: remove it"
            );
        }
        for (node, carry) in COVERAGE {
            if let Carry::Unmarked(why) = carry {
                assert!(
                    reason::ALL.contains(why),
                    "{node}: {why:?} is not in the list"
                );
            }
        }
    }

    /// The 62 popup settings are carried: the surfaces by the nodes the popups tag, the common
    /// recipe and the motion through them.
    #[test]
    fn the_popup_settings_are_carried_by_the_popups() {
        use loof_registry::{Level, Registry, Status};
        let mut popup_settings = 0;
        for param in Registry.params() {
            let popup =
                param.id.starts_with("surfaces.") || param.id.starts_with("effects.surface-motion");
            if !popup || param.level != Level::Simple || param.status != Status::Active {
                continue;
            }
            popup_settings += 1;
            assert!(
                matches!(carrier(param.id), Some((_, Carry::Marked | Carry::Via(_)))),
                "{} has no carrier",
                param.id
            );
        }
        assert!(popup_settings >= 50, "{popup_settings} popup settings");
        assert!(matches!(
            carrier("surfaces.common.frame.border.color"),
            Some((_, Carry::Via(_)))
        ));
        assert!(matches!(
            carrier("surfaces.flyout.items.background.opacity"),
            Some(("surfaces", Carry::Marked))
        ));
    }

    /// Everything the popups tag is a registry node a user can read the name of.
    #[test]
    fn every_node_the_popups_tag_is_a_named_registry_node_under_a_marked_carrier() {
        let tagged = crate::popup::tagged_nodes();
        assert_eq!(tagged.len(), 12);
        for node in tagged {
            assert!(
                Registry.node(node).is_some(),
                "{node} is not a registry node"
            );
            assert!(name_of(&link(node, None)).is_some(), "{node} has no name");
            assert!(
                matches!(carrier(node), Some((_, Carry::Marked))),
                "{node} is tagged but not marked"
            );
        }
        for kind in POPUP_KINDS {
            assert!(Registry.node(&format!("surfaces.{kind}")).is_some());
        }
    }

    #[test]
    fn every_carrier_is_a_registry_node_and_every_via_leads_to_a_marked_one() {
        use loof_registry::Registry;
        for (node, carry) in COVERAGE {
            for id in &expand(node) {
                assert!(Registry.node(id).is_some(), "{id} is not a registry node");
            }
            if let Carry::Via(target) = carry {
                let marked = COVERAGE
                    .iter()
                    .any(|(other, carry)| other == target && matches!(carry, Carry::Marked))
                    || expand(target)
                        .iter()
                        .all(|id| matches!(carrier(id), Some((_, Carry::Marked))));
                assert!(marked, "{node} goes through {target}, which nobody tags");
            }
        }
    }

    #[test]
    fn every_module_the_host_tags_is_marked_in_the_coverage() {
        use crate::bar::Module;
        let kinds = crate::bar_theme::ChipKind::ALL;
        for object in [Object::Bar, Object::Dock] {
            let mut modules: Vec<Module> = kinds
                .iter()
                .map(|kind| {
                    let name = match kind {
                        crate::bar_theme::ChipKind::Tray => "systray",
                        crate::bar_theme::ChipKind::SystemMenu => "system_menu",
                        crate::bar_theme::ChipKind::ActiveWindow => "active_window",
                        crate::bar_theme::ChipKind::WindowsUpdate => "windows_update",
                        other => type_of(*other),
                    };
                    Module::parse(&serde_json::json!({ "type": name }))
                })
                .collect();
            modules.push(Module::Separator);
            modules.push(Module::Spacer(8.));
            for module in &modules {
                let node = module_node(module, object);
                assert!(
                    matches!(carrier(&node), Some((_, Carry::Marked))),
                    "{node} ({object:?}) is tagged but not marked"
                );
            }
        }
    }

    #[test]
    fn the_accent_is_the_hex_colour_settings_sent() {
        let orchid = parse_accent("#a78bfa").expect("a colour");
        assert_eq!(orchid.a, 1.);
        let rgba: gpui::Rgba = orchid.into();
        assert_eq!(
            [
                (rgba.r * 255.).round() as u8,
                (rgba.g * 255.).round() as u8,
                (rgba.b * 255.).round() as u8
            ],
            [0xa7, 0x8b, 0xfa]
        );
        // Upper case is the same colour; the last pair is the alpha.
        assert_eq!(parse_accent("#A78BFA"), Some(orchid));
        let half = parse_accent("#a78bfa80").expect("a colour");
        assert!((half.a - 128. / 255.).abs() < 1e-3);
        // Anything else is refused, not guessed: the shell keeps its own colour.
        for bad in [
            "",
            "a78bfa",
            "#a78bf",
            "#fff",
            "red",
            "#a78bfg",
            "#a78bfa; x",
            "#a78bfé",
        ] {
            assert_eq!(parse_accent(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn start_sets_the_accent_and_end_gives_it_back() {
        apply(PickEvent::Start {
            accent: Some("#336699".into()),
        });
        assert!(active());
        assert_eq!(with(|state| state.accent), parse_accent("#336699"));
        apply(PickEvent::Show {
            selection: None,
            scope: Vec::new(),
            targets: vec![Target {
                node: "dock.start".into(),
                instance: None,
            }],
            hot: Some(Target {
                node: "dock.start".into(),
                instance: None,
            }),
            carry: Some("Battery".into()),
            info: Some("#4cc2ff".into()),
            fresh: None,
            accepts: Vec::new(),
        });
        assert!(with(|state| state.hot.is_some() && state.carry.is_some()));
        assert_eq!(
            with(|state| state.carry_colour),
            parse_accent("#4cc2ff"),
            "the zones of a carry take the colour Settings sent"
        );
        // A second Start without an accent keeps the shell's own colour.
        apply(PickEvent::Start { accent: None });
        assert_eq!(with(|state| state.accent), None);
        apply(PickEvent::End);
        assert!(!active());
        assert!(with(|state| state.hot.is_none()
            && state.accent.is_none()
            && state.carry.is_none()));
    }

    fn link(node: &str, instance: Option<&str>) -> Link {
        Link {
            node: node.into(),
            instance: instance.map(str::to_owned),
            bounds: None,
        }
    }

    #[test]
    fn a_part_is_named_by_its_registry_label() {
        let named = |node: &str, instance: Option<&str>| name_of(&link(node, instance));
        for node in [
            "dock",
            "dock.items",
            "dock.frame",
            "bar",
            "bar.background",
            "modules.cpu.chip",
        ] {
            let name = named(node, None).unwrap_or_else(|| panic!("{node} has no name"));
            let label = Registry.node(node).expect("a registry node").label;
            assert!(name.ends_with(label), "{node}: {name}");
        }
        // A part says what it is a part of; an object or a module stands alone.
        assert_eq!(named("dock", None).as_deref(), Some("Dock"));
        assert_eq!(named("dock.frame", None).as_deref(), Some("Dock › Frame"));
        assert_eq!(named("dock.items", None).as_deref(), Some("Dock › Items"));
        assert_eq!(
            named("bar.background", None).as_deref(),
            Some("Bar › Background")
        );
        eprintln!(
            "names: {:?}",
            [
                "modules.cpu.chip",
                "modules.cpu",
                "dock.modules.tray",
                "bar.modules.separator",
                "modules.spacer"
            ]
            .map(|node| named(node, None))
        );
        // The instance tells which one when it is a name, never where when it is a slot.
        let dock = Registry.node("dock").expect("dock").label;
        assert_eq!(
            named("dock", Some("main-dock")),
            Some(format!("{dock} · main-dock"))
        );
        assert_eq!(
            named("modules.cpu.chip", Some("2:1")),
            named("modules.cpu.chip", None)
        );
        assert_eq!(
            named("dock.items", Some("firefox")).as_deref(),
            Some("Dock › Items · firefox")
        );
        // A drop zone, or any id the registry does not know, has no name to show.
        assert_eq!(named("dock.start", Some("main-dock")), None);
        assert_eq!(named("nothing.here", None), None);
    }

    #[test]
    fn a_slot_is_a_zone_and_an_index() {
        assert_eq!(slot_of("0:0"), Some((0, 0)));
        assert_eq!(slot_of("2:13"), Some((2, 13)));
        for bad in [
            "",
            "3",
            "a:1",
            "1:b",
            ":1",
            "1:",
            "1:2:3",
            "-1:2",
            "main-dock",
            "app-0",
        ] {
            assert_eq!(slot_of(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_parts_of_a_popup_are_named_after_their_surface() {
        let named = |node: &str| name_of(&link(node, None));
        let flyout = Registry.node("surfaces.flyout").expect("a node").label;
        for part in ["frame", "background", "items"] {
            let name = named(&format!("surfaces.flyout.{part}")).expect("a name");
            assert!(name.starts_with(&format!("{flyout} › ")), "{name}");
        }
        assert_eq!(
            named("surfaces.panel").as_deref().map(|n| n.contains('›')),
            Some(false)
        );
    }

    #[test]
    fn the_dragged_module_is_named_by_its_type_not_by_the_part_under_the_pointer() {
        let chip = vec![
            link("modules.cpu.chip", Some("2:1")),
            link("bar", Some("main-bar")),
        ];
        let module = Registry.node("modules.cpu").expect("a node").label;
        assert_eq!(module_name(&chip).as_deref(), Some(module));
        let tray = vec![link("dock.modules.tray", Some("1:0"))];
        assert_eq!(
            module_name(&tray).as_deref(),
            Registry.node("dock.modules.tray").map(|node| node.label)
        );
        // A mark of the applications is the module's: pressing on it drags the module, by its name.
        let dot = vec![
            link(
                "dock.modules.applications.indicators.open-window",
                Some("1:1"),
            ),
            link("dock", Some("main-dock")),
        ];
        assert_eq!(
            module_name(&dot).as_deref(),
            Registry.node("modules.applications").map(|node| node.label)
        );
        assert_eq!(module_name(&vec![link("bar", Some("main-bar"))]), None);
    }

    #[test]
    fn every_node_the_host_tags_has_a_name() {
        // What the Bar and the Dock tag (`COVERAGE` marks them), by the nodes the hit test returns.
        for (node, carry) in COVERAGE {
            if !matches!(carry, Carry::Marked) {
                continue;
            }
            for node in expand(node) {
                assert!(name_of(&link(&node, None)).is_some(), "{node} has no label");
            }
        }
    }

    #[test]
    fn a_name_sits_above_the_outline_then_below_then_aside() {
        let window = size(px(800.), px(300.));
        let pill = size(px(80.), px(18.));
        let target =
            |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        // Room above: centred over the outline, clear of it.
        let at = name_origin(target(300., 200., 50., 50.), pill, window);
        assert_eq!(at, point(px(285.), px(178.)));
        // Against the top: below it.
        let at = name_origin(target(300., 4., 50., 50.), pill, window);
        assert_eq!(at, point(px(285.), px(58.)));
        // A band as high as the window: beside the outline, here on its right.
        let band = size(px(800.), px(32.));
        let at = name_origin(target(100., 2., 40., 28.), pill, band);
        assert_eq!(at, point(px(144.), px(7.)));
        // At the right end: on its left.
        let at = name_origin(target(740., 2., 40., 28.), pill, band);
        assert_eq!(at, point(px(656.), px(7.)));
        // Never outside the window, even when nothing fits.
        let tiny = size(px(100.), px(20.));
        let at = name_origin(target(0., 0., 100., 20.), pill, tiny);
        assert!(at.x >= px(0.) && at.x + pill.width <= tiny.width);
        assert!(at.y >= px(0.) && at.y + pill.height <= tiny.height);
        // Near the left edge the pill is kept inside.
        let at = name_origin(target(0., 200., 20., 50.), pill, window);
        assert_eq!(at.x, px(0.));
    }

    #[test]
    fn percentiles_take_the_nearest_rank() {
        let samples: Vec<Duration> = (1..=100).map(Duration::from_millis).collect();
        assert_eq!(percentile(&samples, 0.95), Some(Duration::from_millis(95)));
        assert_eq!(percentile(&samples, 0.50), Some(Duration::from_millis(50)));
        assert_eq!(percentile(&[], 0.95), None);
    }

    /// Only the zones Settings asked for take a click: a Bar that cannot hold the module offers none,
    /// a target without an instance means every object that has the zone.
    #[test]
    fn a_carried_module_lands_in_the_zones_of_the_targets_alone() {
        let zone = |node: &str, x: f32| {
            let mut spot = Spot::new(node, Some("main-bar".to_owned())).target();
            spot.bounds = Bounds::new(point(px(x), px(4.)), size(px(100.), px(24.)));
            spot
        };
        let mut band = Spot::new("bar", Some("main-bar".to_owned()));
        band.bounds = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(32.)));
        let spots = vec![
            band,
            zone("bar.start", 0.),
            zone("bar.center", 150.),
            zone("bar.end", 300.),
        ];
        let target = |node: &str, instance: Option<&str>| Target {
            node: node.into(),
            instance: instance.map(str::to_owned),
        };
        let nodes = |targets: &[Target]| -> Vec<String> {
            carried_layout(&spots, targets)
                .zones
                .into_iter()
                .map(|zone| zone.node)
                .collect()
        };
        assert_eq!(nodes(&[target("bar.end", Some("main-bar"))]), ["bar.end"]);
        assert_eq!(
            nodes(&[target("bar.start", None), target("bar.end", None)]),
            ["bar.start", "bar.end"]
        );
        // Another object's zones, or none: nothing to land in, so nothing to click.
        assert!(nodes(&[target("bar.end", Some("other-bar"))]).is_empty());
        assert!(nodes(&[target("dock.end", None)]).is_empty());
        assert!(nodes(&[]).is_empty());
        assert!(carried_layout(&spots, &[]).landing((200., 16.)).is_none());
    }

    // -----------------------------------------------------------------------------------------
    // A carried module: the pointer of the system, read once
    // -----------------------------------------------------------------------------------------

    fn zones_of(object: &str, kind: &str) -> Vec<Target> {
        ["start", "center", "end"]
            .map(|zone| Target {
                node: format!("{kind}.{zone}"),
                instance: Some(object.to_owned()),
            })
            .to_vec()
    }

    fn frame(origin: (f32, f32), scale: f32, spots: Vec<Spot>) -> Frame {
        Frame {
            spots,
            geometry: Some(Geometry { origin, scale }),
            ..Frame::default()
        }
    }

    /// A Bar across the top of the desktop (1200 x 32 at the origin) and a Dock whose window starts
    /// 900 px down the desktop, its capsule 400 px wide in the middle of it, with one module; both take
    /// the carried Battery.
    fn desk() {
        let bar = vec![
            spot("bar", Some("main-bar"), 0., 0., 1200., 32.),
            spot("bar.start", Some("main-bar"), 8., 4., 200., 24.).target(),
            spot("bar.center", Some("main-bar"), 600., 4., 0., 24.).target(),
            spot("bar.end", Some("main-bar"), 1000., 4., 192., 24.).target(),
            spot("modules.brand.chip", Some("0:0"), 8., 4., 60., 24.),
            spot("modules.cpu.chip", Some("0:1"), 76., 4., 60., 24.),
            spot("modules.bat.chip", Some("2:0"), 1100., 4., 80., 24.),
        ];
        let dock = vec![
            spot("dock", Some("main-dock"), 500., 40., 400., 64.),
            spot("dock.start", Some("main-dock"), 0., 40., 500., 64.).target(),
            spot("dock.center", Some("main-dock"), 500., 40., 400., 64.).target(),
            spot("dock.end", Some("main-dock"), 900., 40., 500., 64.).target(),
            spot("modules.tray", Some("1:0"), 520., 52., 40., 40.),
        ];
        with(|state| {
            state.active = true;
            state.carry = Some("Battery".into());
            state.targets = zones_of("main-bar", "bar")
                .into_iter()
                .chain(zones_of("main-dock", "dock"))
                .collect();
            state
                .surfaces
                .insert("main-bar".into(), frame((0., 0.), 1., bar));
            state
                .surfaces
                .insert("main-dock".into(), frame((0., 900.), 1., dock));
        });
    }

    fn aim(cursor: Option<(i32, i32)>) -> bool {
        with(|state| aim_at(state, cursor).1)
    }

    fn open() -> Option<String> {
        with(|state| state.aim.open.clone())
    }

    #[test]
    fn the_object_nearest_to_the_pointer_within_44_pixels_opens_its_zones_and_nothing_else() {
        desk();
        // Far from both: nothing is open.
        aim(Some((700, 500)));
        assert_eq!(open(), None);
        // 28 px below the Bar, and 10 px above the capsule of the Dock (its window is 900 down).
        aim(Some((300, 60)));
        assert_eq!(open().as_deref(), Some("main-bar"));
        aim(Some((700, 930)));
        assert_eq!(open().as_deref(), Some("main-dock"));
        // 45 px from the Bar is out of reach, 44 is not.
        aim(Some((300, 32 + 45)));
        assert_eq!(open(), None);
        aim(Some((300, 32 + 44)));
        assert_eq!(open().as_deref(), Some("main-bar"));
        // The pointer on neither: no desktop under it.
        aim(None);
        assert_eq!(open(), None);
    }

    #[test]
    fn the_zones_and_the_caret_repaint_their_window_only_when_they_change() {
        desk();
        assert!(aim(Some((300, 16))), "the Bar opens");
        // Still over the empty Center, between the same two modules: nothing changes.
        assert!(!aim(Some((310, 16))));
        assert!(!aim(Some((420, 16))));
        // Over the Start zone, in front of the second module and then after it: the caret moves.
        assert!(aim(Some((100, 16))));
        assert!(!aim(Some((104, 16))));
        assert!(aim(Some((130, 16))));
        // The pointer goes from the Bar to the Dock: both change, the Bar closes.
        assert!(aim(Some((700, 930))));
        assert_eq!(open().as_deref(), Some("main-dock"));
        // Far from all: it closes.
        assert!(aim(Some((700, 500))));
        assert!(!aim(Some((701, 500))));
        // Nothing carried: nothing to read.
        with(|state| state.carry = None);
        assert!(!aim(Some((300, 16))));
    }

    #[test]
    fn the_keyboard_holds_the_aim_until_the_pointer_moves_from_where_it_was() {
        desk();
        aim(Some((700, 500)));
        // The editor names the End zone of the Dock: it opens, without a caret, wherever the pointer is.
        let hot = Target {
            node: "dock.end".into(),
            instance: Some("main-dock".into()),
        };
        with(|state| {
            state.hot = Some(hot);
            state.aim.keyboard = Some(state.aim.cursor);
        });
        assert!(aim(Some((700, 500))));
        assert_eq!(open().as_deref(), Some("main-dock"));
        assert_eq!(
            with(|state| aimed_at(state, "main-dock")),
            Some(("dock.end".to_owned(), usize::MAX))
        );
        assert!(with(|state| state.aim.keyboard.is_some()));
        // The pointer moves, still far from everything: the keyboard lets go and the Dock closes.
        assert!(aim(Some((701, 500))));
        assert!(with(|state| state.aim.keyboard.is_none()));
        assert_eq!(open(), None);
    }

    #[test]
    fn a_click_in_the_margin_names_the_zone_and_the_rank_the_caret_stands_at() {
        desk();
        // Above the Start zone of the Bar, in front of the module `0:1`: the margin, outside the
        // window of the Bar, is the layer's.
        let (surface, to) = carry_click(Some((80, 32 + 30))).expect("a place");
        assert_eq!(surface, "main-bar");
        assert_eq!(
            (to.node.as_str(), to.instance.as_deref(), to.index),
            ("bar.start", Some("main-bar"), 1)
        );
        // Over the capsule of the Dock, in the part of its window that is click-through: in front of the tray.
        let (surface, to) = carry_click(Some((530, 900 + 70))).expect("a place");
        assert_eq!(surface, "main-dock");
        assert_eq!((to.node.as_str(), to.index), ("dock.center", 0));
        // Out of reach of both, or no pointer: nothing to place.
        assert!(carry_click(Some((700, 500))).is_none());
        assert!(carry_click(None).is_none());
        // Only the objects Settings named take it.
        with(|state| state.targets = zones_of("main-bar", "bar"));
        assert!(carry_click(Some((530, 900 + 70))).is_none());
    }

    // -----------------------------------------------------------------------------------------
    // A module dragged out of its object toward the others
    // -----------------------------------------------------------------------------------------

    /// The Bar and the Dock of [`desk`], nothing carried, and the zones of both (and of a third
    /// object, which does not take it) told for the type `cpu`.
    fn desk_with_a_drag() {
        desk();
        let other = vec![
            spot("dock", Some("other-dock"), 500., 40., 400., 64.),
            spot("dock.center", Some("other-dock"), 500., 40., 400., 64.).target(),
            spot("modules.tray", Some("1:0"), 520., 52., 40., 40.),
        ];
        with(|state| {
            state.carry = None;
            state.targets.clear();
            state.accepts = vec![Accepts {
                module: "cpu".into(),
                targets: zones_of("main-bar", "bar")
                    .into_iter()
                    .chain(zones_of("main-dock", "dock"))
                    .collect(),
            }];
            state
                .surfaces
                .insert("other-dock".into(), frame((0., 1_400.), 1., other));
            state.surfaces.get_mut("main-bar").unwrap().extent = Some((1_200., 32.));
        });
    }

    const BAR_WINDOW: pick_drag::Rect = pick_drag::Rect {
        left: 0.,
        top: 0.,
        right: 1_200.,
        bottom: 32.,
    };

    /// The second module of the Bar (`cpu`) is picked up and dragged to `at`, in the window of the Bar.
    fn drag_the_cpu_to(at: (f32, f32)) {
        let chain = vec![
            Link {
                node: "modules.cpu.chip".into(),
                instance: Some("0:1".into()),
                bounds: None,
            },
            Link {
                node: "bar".into(),
                instance: Some("main-bar".into()),
                bounds: None,
            },
        ];
        with(|state| {
            let frame = state.surfaces.get_mut("main-bar").unwrap();
            let spots = frame.spots.clone();
            if !frame.drag.busy() {
                assert!(frame.drag.press(true, &chain, (106., 16.), &spots));
            }
            frame.drag.moved(at, &spots, BAR_WINDOW);
        });
    }

    fn change() -> Option<MoveChange> {
        with(|state| move_change(state, "main-bar"))
    }

    #[test]
    fn a_module_dragged_past_the_threshold_aims_at_the_other_objects_that_take_it_and_those_alone()
    {
        desk_with_a_drag();
        // Held, not dragged: nothing is aimed at.
        drag_the_cpu_to((108., 16.));
        assert_eq!(change(), None);
        assert!(with(|state| state.moving.is_none()));
        // Dragged: its name goes with the pointer, the zones aimed at are the Dock's alone (its own
        // object's are its drag's), and the Dock that does not take it has none.
        drag_the_cpu_to((140., 16.));
        assert_eq!(change(), Some(MoveChange::Began("CPU".into())));
        assert_eq!(moving_name().as_deref(), Some("CPU"));
        let targets = with(|state| state.moving.as_ref().unwrap().targets.clone());
        assert_eq!(
            targets
                .iter()
                .map(|target| (target.node.as_str(), target.instance.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("dock.start", Some("main-dock")),
                ("dock.center", Some("main-dock")),
                ("dock.end", Some("main-dock")),
            ]
        );
        // It goes on without a second beginning.
        assert_eq!(change(), None);
        // Far from the Dock: its outline, no zones. Within reach: its zones open, the other Dock stays shut.
        aim(Some((700, 500)));
        assert_eq!(open(), None);
        assert_eq!(
            takes()
                .iter()
                .map(|t| t.surface.as_str())
                .collect::<Vec<_>>(),
            ["main-dock"]
        );
        drag_the_cpu_to((700., 930.));
        aim(Some((700, 930)));
        assert_eq!(open().as_deref(), Some("main-dock"));
        aim(Some((700, 1_400 + 30)));
        assert_eq!(open(), None, "an object that does not take it has no zones");
    }

    #[test]
    fn the_object_it_comes_from_keeps_the_pointer_over_its_zones_and_its_shelf() {
        desk_with_a_drag();
        drag_the_cpu_to((140., 16.));
        assert_eq!(change(), Some(MoveChange::Began("CPU".into())));
        // Over a zone of its own object, whatever the other objects are doing: its drop is the Bar's.
        assert!(with(|state| state.origin_claims()));
        aim(Some((700, 930)));
        assert_eq!(open(), None);
        // The Bar's drag reads its own pointer; the Dock opens when that one leaves the Bar.
        drag_the_cpu_to((700., 930.));
        assert!(!with(|state| state.origin_claims()));
        aim(Some((700, 930)));
        assert_eq!(open().as_deref(), Some("main-dock"));
        drag_the_cpu_to((300., 16.));
        aim(Some((300, 16)));
        assert_eq!(open(), None, "over its own zones, the others stay shut");
    }

    #[test]
    fn a_module_let_go_within_reach_of_another_object_names_its_zone_and_the_rank_of_the_caret() {
        desk_with_a_drag();
        drag_the_cpu_to((700., 930.));
        assert!(change().is_some());
        // The window of the Bar holds the mouse; the place is read on the screen, in the Dock.
        let landing = with(|state| moving_landing(state, "main-bar", (700., 930.)));
        let (surface, to) = landing.expect("the Dock");
        assert_eq!(surface, "main-dock");
        assert_eq!(
            (to.node.as_str(), to.instance.as_deref(), to.index),
            ("dock.end", Some("main-dock"), 0)
        );
        // On the tray, in front of its middle: the first rank of the zone that holds it.
        let (_, to) =
            with(|state| moving_landing(state, "main-bar", (530., 900. + 70.))).expect("the Dock");
        assert_eq!((to.node.as_str(), to.index), ("dock.center", 0));
        // Behind its middle: the next one.
        let (_, to) =
            with(|state| moving_landing(state, "main-bar", (555., 900. + 70.))).expect("the Dock");
        assert_eq!((to.node.as_str(), to.index), ("dock.center", 1));
        // Out of reach of every object that takes it, or another object's drag: nowhere.
        assert!(with(|state| moving_landing(state, "main-bar", (700., 500.))).is_none());
        assert!(with(|state| moving_landing(state, "main-dock", (700., 930.))).is_none());
        // The Dock that does not take it is not a place, however close.
        assert!(with(|state| moving_landing(state, "main-bar", (700., 1_400. + 30.))).is_none());
    }

    #[test]
    fn an_object_that_no_other_takes_leaves_the_drag_to_its_own_object_and_a_drag_that_ends_shuts_the_aim()
     {
        desk_with_a_drag();
        // No other object takes the type: the drag is the Bar's alone.
        with(|state| {
            state.accepts = vec![Accepts {
                module: "cpu".into(),
                targets: zones_of("main-bar", "bar"),
            }];
        });
        drag_the_cpu_to((140., 16.));
        assert_eq!(change(), None);
        assert!(with(|state| state.moving.is_none()));
        // A type the shell was told nothing of, either.
        with(|state| state.accepts.clear());
        assert_eq!(change(), None);
        // A Place in the hand takes no drag, so no move starts.
        desk_with_a_drag();
        with(|state| state.carry = Some("Battery".into()));
        drag_the_cpu_to((140., 16.));
        assert_eq!(change(), None);
        // A drag that ends, however (`Esc`, a release): the aim closes, the windows repaint.
        desk_with_a_drag();
        drag_the_cpu_to((700., 930.));
        assert!(change().is_some());
        aim(Some((700, 930)));
        assert_eq!(open().as_deref(), Some("main-dock"));
        with(|state| state.surfaces.get_mut("main-bar").unwrap().drag.cancel());
        assert_eq!(change(), Some(MoveChange::Ended));
        assert_eq!(open(), None);
        assert!(with(|state| state.moving.is_none()));
        assert!(moving_name().is_none());
        assert!(takes().is_empty());
        // And nothing is left of it to end twice.
        assert_eq!(change(), None);
    }

    #[test]
    fn the_name_that_follows_the_pointer_is_the_layers_outside_the_window_the_module_comes_from() {
        desk_with_a_drag();
        drag_the_cpu_to((140., 16.));
        assert!(change().is_some());
        // In the Bar's window its own ghost says the name; elsewhere, on the desktop, the layer's does.
        assert!(around(Some((300, 16))).owned);
        assert!(!around(Some((300, 200))).owned);
        assert!(!around(Some((700, 930))).owned);
        assert!(!around(None).owned);
        // No drag, no owner.
        with(|state| state.moving = None);
        assert!(!around(Some((300, 16))).owned);
    }

    #[test]
    fn the_module_type_is_read_from_the_nodes_the_desktop_tags() {
        let chain = |node: &str, instance: Option<&str>| {
            vec![Link {
                node: node.into(),
                instance: instance.map(str::to_owned),
                bounds: None,
            }]
        };
        let segment = |node: &str, instance: Option<&str>| module_segment(&chain(node, instance));
        assert_eq!(
            segment("modules.cpu.chip", Some("0:1")).as_deref(),
            Some("cpu")
        );
        assert_eq!(segment("modules.cpu", Some("0:1")).as_deref(), Some("cpu"));
        assert_eq!(
            segment("dock.modules.tray", Some("1:0")).as_deref(),
            Some("tray")
        );
        assert_eq!(
            segment("modules.active-window.chip", Some("2:0")).as_deref(),
            Some("active-window")
        );
        assert_eq!(
            segment("bar.modules.separator", Some("0:2")).as_deref(),
            Some("separator")
        );
        // No slot, or no module: no type.
        assert_eq!(segment("modules.cpu.chip", None), None);
        assert_eq!(segment("modules", Some("0:0")), None);
        assert_eq!(segment("dock.items", Some("firefox")), None);
    }

    /// The tag over the caret reads the zone, the place among what the zone shows (the carried
    /// module counted in) and the object by its name.
    #[test]
    fn the_tag_reads_the_zone_the_rank_and_the_object() {
        assert_eq!(
            carry_tag(1, Some((1, 2)), "Top bar"),
            "Center \u{b7} 2 of 3 \u{b7} Top bar"
        );
        assert_eq!(
            carry_tag(0, Some((0, 0)), "Left dock"),
            "Start \u{b7} 1 of 1 \u{b7} Left dock"
        );
        assert_eq!(carry_tag(2, None, "Top bar"), "End \u{b7} Top bar");
    }

    #[test]
    fn the_objects_that_take_the_module_are_outlined_where_they_are_on_the_desktop() {
        desk();
        // The Dock window of a screen scaled 150 %: its capsule is 600 x 96 physical pixels.
        with(|state| {
            state.surfaces.get_mut("main-dock").unwrap().geometry = Some(Geometry {
                origin: (100., 1000.),
                scale: 1.5,
            });
        });
        aim(Some((300, 16)));
        let takes = takes();
        assert_eq!(
            takes.iter().map(|t| t.surface.as_str()).collect::<Vec<_>>(),
            ["main-bar", "main-dock"]
        );
        let dock = &takes[1];
        // The capsule (500, 40, 400, 64) of its own window, at the corner and scale of that window.
        assert_eq!(dock.rect, (850., 1060., 1450., 1156.));
        assert_eq!(dock.scale, 1.5);
        assert!(!dock.open);
        // The Bar has its zones open: the layer leaves it be, and its tag says the zone and the object
        // at the caret (the middle of the Bar, where the Center's first module would appear).
        assert!(takes[0].open);
        assert_eq!(
            takes[0].tag,
            Some(("Center \u{b7} 1 of 1 \u{b7} main-bar".to_owned(), 600.))
        );
        assert!(takes[0].horizontal);
        assert_eq!(takes[1].tag, None);
        // Nothing carried, nothing to outline.
        with(|state| state.carry = None);
        assert!(super::takes().is_empty());
    }

    #[test]
    fn a_carry_that_ends_closes_every_zone() {
        desk();
        aim(Some((300, 16)));
        assert_eq!(open().as_deref(), Some("main-bar"));
        apply(PickEvent::Show {
            selection: None,
            scope: Vec::new(),
            targets: Vec::new(),
            hot: None,
            carry: None,
            info: None,
            fresh: None,
            accepts: Vec::new(),
        });
        assert_eq!(open(), None);
        assert!(!aim(Some((300, 16))), "nothing is carried: nothing is read");
    }

    #[test]
    fn the_keyboard_takes_the_aim_when_the_editor_names_a_new_zone_and_gives_it_up_with_none() {
        desk();
        aim(Some((300, 16)));
        let show = |hot: Option<&str>| PickEvent::Show {
            selection: None,
            scope: Vec::new(),
            targets: zones_of("main-bar", "bar"),
            hot: hot.map(|node| Target {
                node: node.into(),
                instance: Some("main-bar".into()),
            }),
            carry: Some("Battery".into()),
            info: None,
            fresh: None,
            accepts: Vec::new(),
        };
        apply(show(Some("bar.end")));
        assert_eq!(with(|state| state.aim.keyboard), Some(Some((300, 16))));
        // The same zone told again by another surface does not take the pointer's place back.
        aim(Some((310, 16)));
        apply(show(Some("bar.end")));
        assert_eq!(with(|state| state.aim.keyboard), None);
        apply(show(Some("bar.center")));
        assert_eq!(with(|state| state.aim.keyboard), Some(Some((310, 16))));
        apply(show(None));
        assert_eq!(with(|state| state.aim.keyboard), None);
    }

    #[test]
    fn the_outline_of_a_module_that_just_appeared_rises_to_a_peak_then_fades() {
        let (ring, glow) = fresh_look(0.).expect("the start");
        assert!(ring.abs() < 1e-3 && glow.abs() < 1e-3);
        let peak = FRESH_MS * FRESH_PEAK;
        let (ring, glow) = fresh_look(peak).expect("the peak");
        assert!((ring - FRESH_RING).abs() < 1e-3 && (glow - FRESH_GLOW).abs() < 1e-3);
        // Each leg is an ease out: past the middle of its way at the middle of its time.
        let (before, _) = fresh_look(peak / 2.).unwrap();
        assert!(before > FRESH_RING / 2., "{before}");
        let (after, _) = fresh_look(peak + (FRESH_MS - peak) / 2.).unwrap();
        assert!(after < FRESH_RING / 2., "{after}");
        assert_eq!(fresh_look(FRESH_MS), None);
        assert_eq!(fresh_look(FRESH_MS + 100.), None);
        // 560 ms is the prototype's.
        assert_eq!(FRESH_MS, 560.);
    }

    #[test]
    fn a_module_just_placed_is_waited_for_even_after_pick_ends() {
        let target = |node: &str| Target {
            node: node.into(),
            instance: Some("2:1".into()),
        };
        assert!(!tracking());
        apply(PickEvent::Show {
            selection: None,
            scope: Vec::new(),
            targets: Vec::new(),
            hot: None,
            carry: None,
            info: Some("#4cc2ff".into()),
            fresh: Some(target("modules.battery.chip")),
            accepts: Vec::new(),
        });
        // Pick was never on, or has ended: the surfaces tag their boxes all the same.
        assert!(!active() && tracking());
        let waiting = |node: &str| {
            FRESH.with_borrow(|fresh| {
                fresh
                    .as_ref()
                    .is_some_and(|fresh| fresh.target.node == node)
            })
        };
        assert!(waiting("modules.battery.chip"));
        // Told again by another surface: the same one, not a second outline.
        FRESH.with_borrow_mut(|fresh| fresh.as_mut().unwrap().since = Some(Instant::now()));
        expect_fresh(target("modules.battery.chip"), None);
        assert!(FRESH.with_borrow(|fresh| fresh.as_ref().unwrap().since.is_some()));
        // Another module takes its place.
        expect_fresh(target("modules.cpu.chip"), None);
        assert!(waiting("modules.cpu.chip"));
        FRESH.with_borrow_mut(Option::take);
        assert!(!tracking());
    }
}
