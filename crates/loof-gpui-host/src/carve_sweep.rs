//! The sweep that welcomes Carve on the desktop, and the quiet outline that stays after it.
//!
//! Calling Carve (`Carve this Dock`, the tray icon, the Launcher) sends `Sweep` (see
//! [`loof_ipc::pick::PickEvent`]). Every **Status bar and Dock** (never a module) then draws its
//! outline once, in its own window: the calling screen first, then the others, each screen from
//! Start to End (x, then y). A stroke runs once around it, outside the object: born as a point, it
//! fades in as it grows to its length, a white head and a tail in the accent, goes around in
//! [`Spec::object_ms`] whatever the size of the object, and ends as it began. Towards the end
//! of that life the quiet outline comes: 1 px over a 1 px halo, light, which stays around the objects
//! Carve edits until `Quiet` hides it (`Compare` held, `H`) or Carve is left. The same stroke runs
//! again around the object Carve has selected, each time it answers (`carve_focus`).
//! The editor does not wait for it: it opens at the same time
//! and the sweep goes on around it. The constants are the owner's: those of the stroke that runs
//! were set on a mockup.
//!
//! The timing is **pure** ([`phase`], [`look`], [`order`]): a function of the objects, the calling
//! point and the time since the start, so that a frame of any instant can be asked for and tested.
//! Painting only reads it. The sweep is frame driven: a window asks for the next frame while the
//! sweep or a fade runs and for nothing else, so an idle desktop paints nothing and wakes for
//! nothing. Under reduced motion there is no sweep and no fade: the quiet outline shows at once.
//!
//! The boxes of the objects come from [`track`], a canvas the Bar and the Dock add to their frame
//! (like Pick's probes, but always on and recording a rectangle). The overlay is [`layer`], painted
//! above the surface, never covering the object: it paints, it does not take the mouse.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, BorderStyle, Bounds, Corners, Hsla, IntoElement, PaintQuad, PathBuilder, Pixels,
    Point, Window, canvas, deferred, point, prelude::*, px, size,
};
use loof_ipc::pick::{PickEvent, Target};

/// The constants of the entry sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    /// First stroke to last stroke, in milliseconds. Fixed: the interval between objects follows
    /// from it (`(total − object) / (n − 1)`).
    pub total_ms: f32,
    /// How long a stroke lives around one object: the time it takes to go around it.
    pub object_ms: f32,
    /// The share of that life after which the quiet outline comes in.
    pub draw_share: f32,
    /// The share of that first part during which an outline of Pick fades in.
    pub fade_in_share: f32,
    /// The stroke of an outline of Pick that draws itself ([`paint_trace`]), its halo and its glow.
    pub stroke_px: f32,
    /// Dark halo added on each side of the stroke, for a light wallpaper.
    pub halo_px: f32,
    pub halo_alpha: f32,
    /// The soft glow around the stroke: two wider layers of the accent, each adding this on a side.
    pub glow_px: f32,
    pub glow_alpha: f32,
    /// The outline lies this far outside the object, so that it covers none of it.
    pub outset_px: f32,
    /// The stroke that runs around an object, at the entry and each time Carve's selection
    /// answers: its thickness, and its length as a share of the outline, so that it is as long around
    /// a Status bar as it is short around a small Dock (never under a few pixels). It goes around any
    /// object in `object_ms`, whatever its size. A soft glow in the accent goes from it towards the
    /// middle of the object: how far, and how strong next to the stroke.
    pub run_stroke_px: f32,
    pub run_share: f32,
    pub run_min_px: f32,
    pub run_glow_px: f32,
    pub run_glow_alpha: f32,
    /// The stroke fades in over this share of the outline as it sets off, and out over as much as
    /// it arrives: a long, smooth fade, far longer than the time it takes to grow.
    pub run_fade_share: f32,
    pub quiet_stroke_px: f32,
    pub quiet_halo_px: f32,
    /// The quiet outline stays this far inside the window where its object stands against the edge,
    /// so that it shows all around, with room for the stroke that runs on it.
    pub quiet_keep_px: f32,
    /// How much of the accent the quiet outline shows: light enough that the corners and the
    /// border it surrounds can be judged while they are set. Under reduced motion it is whole.
    pub quiet_alpha: f32,
    /// The quiet outline fades in or out (`Compare`, `H`) in this long.
    pub fade_ms: f32,
}

/// `sweep_*`, `quiet_*` and `compare_ms` of `CarveEntrySpec`.
pub const SPEC: Spec = Spec {
    total_ms: 1_500.,
    object_ms: 1_000.,
    draw_share: 0.7,
    fade_in_share: 0.15,
    stroke_px: 3.,
    halo_px: 1.,
    halo_alpha: 0.55,
    glow_px: 4.,
    glow_alpha: 0.2,
    outset_px: 3.,
    run_stroke_px: 2.,
    run_share: 0.14,
    run_min_px: 48.,
    run_glow_px: 14.,
    run_glow_alpha: 0.16,
    run_fade_share: 0.3,
    quiet_stroke_px: 1.,
    quiet_halo_px: 1.,
    quiet_keep_px: 2.5,
    quiet_alpha: 0.28,
    fade_ms: 90.,
};

const _: () = assert!(SPEC.object_ms <= SPEC.total_ms);

/// An axis-aligned rectangle in physical pixels of the virtual desktop (pure part), or in logical
/// pixels of a window (painting).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, at: (f32, f32)) -> bool {
        at.0 >= self.x && at.0 < self.x + self.w && at.1 >= self.y && at.1 < self.y + self.h
    }

    fn dilate(&self, by: f32) -> Self {
        Self::new(self.x - by, self.y - by, self.w + 2. * by, self.h + 2. * by)
    }

    fn intersects(&self, other: &Self) -> bool {
        self.x < other.x + other.w
            && self.x + self.w > other.x
            && self.y < other.y + other.h
            && self.y + self.h > other.y
    }
}

/// An object to sweep: its rectangle and the screen it stands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Object {
    pub rect: Rect,
    pub screen: Rect,
}

/// The order the objects are swept in, as indices into `objects`: the screen that holds `calling`
/// first, then the other screens from the left (then from the top), and on each screen the objects
/// from Start to End, x then y. Without a calling point, or off every screen, the screens go from
/// the left.
pub fn order(objects: &[Object], calling: Option<(f32, f32)>) -> Vec<usize> {
    let first = calling.and_then(|at| {
        objects
            .iter()
            .map(|object| object.screen)
            .find(|screen| screen.contains(at))
    });
    let mut indices: Vec<usize> = (0..objects.len()).collect();
    indices.sort_by(|&a, &b| {
        let (a, b) = (&objects[a], &objects[b]);
        let behind = |object: &Object| u8::from(Some(object.screen) != first);
        behind(a)
            .cmp(&behind(b))
            .then(a.screen.x.total_cmp(&b.screen.x))
            .then(a.screen.y.total_cmp(&b.screen.y))
            .then(a.rect.x.total_cmp(&b.rect.x))
            .then(a.rect.y.total_cmp(&b.rect.y))
    });
    indices
}

/// When the stroke of the object ranked `rank` among `n` begins, in milliseconds.
pub fn start_ms(spec: &Spec, rank: usize, n: usize) -> f32 {
    if n < 2 {
        return 0.;
    }
    rank as f32 * (spec.total_ms - spec.object_ms) / (n - 1) as f32
}

/// When the last stroke ends: `total_ms`, or the life of the only one.
pub fn end_ms(spec: &Spec, n: usize) -> f32 {
    match n {
        0 => 0.,
        1 => spec.object_ms,
        _ => spec.total_ms,
    }
}

/// Whether frames are still due `elapsed` after the start: never under reduced motion, never once
/// the last stroke has ended.
pub fn running(spec: &Spec, n: usize, elapsed: Duration, reduced_motion: bool) -> bool {
    !reduced_motion && elapsed.as_secs_f32() * 1000. < end_ms(spec, n)
}

/// What one object shows at one instant of the sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The share of its life before the quiet outline comes that the object has gone through,
    /// `0..=1`, eased.
    pub drawn: f32,
    /// Whether the object is in its turn: above zero from its start to the end of its life.
    pub stroke: f32,
    /// The opacity the quiet outline has reached, before the fade of `Quiet`.
    pub quiet: f32,
    /// How far the stroke that runs around the object is through its life, `0..=1`.
    pub run: f32,
}

impl Look {
    /// Before its turn, nothing is drawn around the object.
    pub const PENDING: Self = Self {
        drawn: 0.,
        stroke: 0.,
        quiet: 0.,
        run: 0.,
    };
    /// After its life, or at once under reduced motion: the quiet outline alone.
    pub const SETTLED: Self = Self {
        drawn: 1.,
        stroke: 0.,
        quiet: 1.,
        run: 1.,
    };
}

/// The look of the object ranked `rank` among `n`, `elapsed_ms` after the start.
pub fn look(spec: &Spec, rank: usize, n: usize, elapsed_ms: f32) -> Look {
    let local = elapsed_ms - start_ms(spec, rank, n);
    if local < 0. {
        return Look::PENDING;
    }
    if local >= spec.object_ms {
        return Look::SETTLED;
    }
    let draw = spec.object_ms * spec.draw_share;
    let fade_in = draw * spec.fade_in_share;
    let stroke = if local < fade_in {
        local / fade_in
    } else if local <= draw {
        1.
    } else {
        1. - (local - draw) / (spec.object_ms - draw)
    };
    let quiet = if local <= draw {
        0.
    } else {
        (local - draw) / (spec.object_ms - draw)
    };
    Look {
        drawn: ease_in_out((local / draw).min(1.)),
        stroke,
        quiet,
        run: local / spec.object_ms,
    }
}

/// The look of `object` among `all`, `elapsed` after the start: the whole pure sweep. Under
/// reduced motion there is no sweep, only the quiet outline, at once.
pub fn phase(
    spec: &Spec,
    object: &Object,
    all: &[Object],
    calling: Option<(f32, f32)>,
    elapsed: Duration,
    reduced_motion: bool,
) -> Look {
    if reduced_motion {
        return Look::SETTLED;
    }
    let ranked = order(all, calling);
    let Some(rank) = ranked.iter().position(|&index| all[index] == *object) else {
        return Look::SETTLED;
    };
    look(spec, rank, all.len(), elapsed.as_secs_f32() * 1000.)
}

/// `ease-in-out` of CSS, `cubic-bezier(0.42, 0, 0.58, 1)`, of a progress `0..=1`.
pub fn ease_in_out(progress: f32) -> f32 {
    cubic_bezier((0.42, 0.), (0.58, 1.), progress)
}

/// The `y` of a CSS cubic Bézier through `(0, 0)`, `p1`, `p2`, `(1, 1)` at `x` (bisection on `x`).
fn cubic_bezier(p1: (f32, f32), p2: (f32, f32), x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    let at = |a: f32, b: f32, t: f32| {
        let u = 1. - t;
        3. * u * u * t * a + 3. * u * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0f32, 1f32);
    for _ in 0..24 {
        let middle = (low + high) / 2.;
        if at(p1.0, p2.0, middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    at(p1.1, p2.1, (low + high) / 2.)
}

/// How long the stroke that runs around an outline of `perimeter` pixels is.
pub fn run_length(spec: &Spec, perimeter: f32) -> f32 {
    (perimeter * spec.run_share)
        .max(spec.run_min_px)
        .min(perimeter / 2.)
}

/// The stretch of an outline the running stroke covers, as two lengths along it, and how strong it
/// is, when its head has travelled `head` pixels and stops at `end`: born as a point where it sets
/// off, it grows to its length `long`, runs, and at the end its head waits while the tail joins it,
/// down to a point. It fades in smoothly over its first `fade` pixels and out over its last. `None`
/// before it is born and once it is gone.
pub fn run_span(head: f32, end: f32, long: f32, fade: f32) -> Option<(f32, f32, f32)> {
    let (from, to) = ((head - long).max(0.), head.min(end));
    if long <= 0. || to <= from {
        return None;
    }
    let near = (head.min(end + long - head) / fade.max(1.)).clamp(0., 1.);
    Some((from, to, near * near * (3. - 2. * near)))
}

/// The opacity of the quiet outline `elapsed_ms` after a change from `from` to `to`.
pub fn fade(spec: &Spec, from: f32, to: f32, elapsed_ms: f32) -> f32 {
    let progress = (elapsed_ms / spec.fade_ms).clamp(0., 1.);
    from + (to - from) * progress
}

/// Samples of a corner arc.
const ARC_STEPS: usize = 16;

/// The first `fraction` of the perimeter of `rect` with rounded corners of `radius`, as a polyline.
/// It starts on the top edge, after the first corner, and goes clockwise; whole (`fraction` 1) it
/// comes back to its first point.
pub fn perimeter(rect: Rect, radius: f32, fraction: f32) -> Vec<(f32, f32)> {
    perimeter_of(rect, [radius; 4], fraction)
}

/// [`perimeter`] for a rectangle whose corners each have their radius: top left, top right, bottom
/// right, bottom left.
pub fn perimeter_of(rect: Rect, corners: [f32; 4], fraction: f32) -> Vec<(f32, f32)> {
    let [tl, tr, br, bl] = corners.map(|r| r.min(rect.w / 2.).min(rect.h / 2.).max(0.));
    let (left, top, right, bottom) = (rect.x, rect.y, rect.x + rect.w, rect.y + rect.h);
    let mut points = vec![(left + tl, top)];
    let mut corner = |center: (f32, f32), r: f32, from_degrees: f32| {
        for step in 0..=ARC_STEPS {
            let angle = (from_degrees + 90. * step as f32 / ARC_STEPS as f32).to_radians();
            points.push((center.0 + r * angle.cos(), center.1 + r * angle.sin()));
        }
    };
    corner((right - tr, top + tr), tr, -90.);
    corner((right - br, bottom - br), br, 0.);
    corner((left + bl, bottom - bl), bl, 90.);
    corner((left + tl, top + tl), tl, 180.);
    points.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
    // The last arc ends on the first point.
    let first = points[0];
    if let Some(last) = points.last_mut() {
        *last = first;
    }
    let length = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).hypot(b.1 - a.1);
    let total: f32 = points.windows(2).map(|pair| length(pair[0], pair[1])).sum();
    let wanted = total * fraction.clamp(0., 1.);
    if fraction >= 1. {
        return points;
    }
    if fraction <= 0. {
        return vec![points[0]];
    }
    let mut kept = vec![points[0]];
    let mut walked = 0.;
    for pair in points.windows(2) {
        let step = length(pair[0], pair[1]);
        if walked + step >= wanted {
            let share = if step > 0. {
                (wanted - walked) / step
            } else {
                0.
            };
            kept.push((
                pair[0].0 + (pair[1].0 - pair[0].0) * share,
                pair[0].1 + (pair[1].1 - pair[0].1) * share,
            ));
            return kept;
        }
        walked += step;
        kept.push(pair[1]);
    }
    kept
}

/// Length of a polyline.
pub fn length(points: &[(f32, f32)]) -> f32 {
    points
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1))
        .sum()
}

/// The part of the closed polyline `points` that lies between the lengths `from` and `to` along it,
/// one turn at most: one polyline, or two when it passes the first point. What runs around an object
/// reads it (`carve_focus`).
pub fn stretch(points: &[(f32, f32)], from: f32, to: f32) -> Vec<Vec<(f32, f32)>> {
    let total = length(points);
    if total <= 0. || to <= from {
        return Vec::new();
    }
    let start = from.rem_euclid(total);
    let end = start + (to - from).min(total);
    let mut parts = vec![cut(points, start, end.min(total))];
    if end > total {
        parts.push(cut(points, 0., end - total));
    }
    parts.retain(|part| part.len() >= 2);
    parts
}

/// The polyline `points` between the lengths `from` and `to` along it.
fn cut(points: &[(f32, f32)], from: f32, to: f32) -> Vec<(f32, f32)> {
    let mut kept = Vec::new();
    let mut walked = 0.;
    for pair in points.windows(2) {
        let step = (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1);
        let next = walked + step;
        if step > 0. && next > from && walked < to {
            let at = |length: f32| {
                let share = ((length - walked) / step).clamp(0., 1.);
                (
                    pair[0].0 + (pair[1].0 - pair[0].0) * share,
                    pair[0].1 + (pair[1].1 - pair[0].1) * share,
                )
            };
            if kept.is_empty() {
                kept.push(at(from));
            }
            kept.push(at(to));
        }
        walked = next;
        if walked >= to {
            break;
        }
    }
    kept
}

/// The rectangle and the four radii of the quiet outline of an object whose corners each have their
/// radius: outside it by the outset, and kept inside the window where the object stands against its
/// edge, so that a Status bar on the top of the screen is outlined all around. What it paints, and
/// what runs along it, follow the shape that is being set.
pub fn quiet_shape(spec: &Spec, object: Rect, corners: [f32; 4], window: Rect) -> (Rect, [f32; 4]) {
    let outer = object.dilate(spec.outset_px);
    let keep = spec.quiet_keep_px;
    let (left, top) = (outer.x.max(window.x + keep), outer.y.max(window.y + keep));
    let right = (outer.x + outer.w).min(window.x + window.w - keep);
    let bottom = (outer.y + outer.h).min(window.y + window.h - keep);
    let rect = Rect::new(left, top, (right - left).max(0.), (bottom - top).max(0.));
    (
        rect,
        corners.map(|radius| (radius + spec.outset_px).min(rect.h / 2.)),
    )
}

/// Which kind of object a frame outlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bar,
    Dock,
}

impl Kind {
    /// The registry node of the object, the one `Sweep { outline }` names.
    pub(crate) fn node(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Dock => "dock",
        }
    }
}

/// Whether the target `outline` names the object of `kind` on `surface`: its node, its frame or its
/// background, for any surface or for that one.
fn names(outline: &[Target], kind: Kind, surface: &str) -> bool {
    let node = kind.node();
    outline.iter().any(|target| {
        let rest = target.node.strip_prefix(node);
        matches!(rest, Some("" | ".frame" | ".background"))
            && target
                .instance
                .as_deref()
                .is_none_or(|name| name == surface)
    })
}

/// A frame of an object, as the surface laid it out: the box, in window coordinates, and what is
/// needed to put it on the desktop.
#[derive(Clone, Debug)]
struct Tracked {
    surface: String,
    id: &'static str,
    kind: Kind,
    bounds: Bounds<Pixels>,
    /// Top left, top right, bottom right, bottom left.
    corners: [f32; 4],
    /// The Theme's own accent: the colour when Settings sent none.
    accent: Hsla,
    /// Logical origin of the window, its scale and its handle, to find the object's place and
    /// screen on the desktop.
    origin: Point<Pixels>,
    scale: f32,
    hwnd: Option<isize>,
}

impl Tracked {
    /// The box on the virtual desktop, in physical pixels.
    fn physical(&self) -> Rect {
        let at = |window: Pixels, local: Pixels| f32::from(window + local) * self.scale;
        Rect::new(
            at(self.origin.x, self.bounds.origin.x),
            at(self.origin.y, self.bounds.origin.y),
            f32::from(self.bounds.size.width) * self.scale,
            f32::from(self.bounds.size.height) * self.scale,
        )
    }

    /// The screen that holds the window, in physical pixels.
    fn screen(&self) -> Rect {
        self.hwnd
            .and_then(crate::native::monitor_rect)
            .map(|(left, top, right, bottom)| {
                Rect::new(
                    left as f32,
                    top as f32,
                    (right - left) as f32,
                    (bottom - top) as f32,
                )
            })
            // No screen to ask: the window's own box stands for it.
            .unwrap_or_else(|| self.physical())
    }
}

/// The sweep in progress.
struct Playing {
    /// The first frame painted after `Sweep`, which every window shares; `None` until then.
    started: Option<Instant>,
    /// The objects there were when the sweep started, on the desktop: the order is fixed then.
    objects: Vec<(String, &'static str, Object)>,
}

/// The opacity the quiet outline is heading for and how it gets there.
#[derive(Clone, Copy, Debug)]
struct Level {
    from: f32,
    to: f32,
    since: Option<Instant>,
}

impl Level {
    fn at(&self, now: Instant) -> f32 {
        match self.since {
            None => self.to,
            Some(since) => fade(
                &SPEC,
                self.from,
                self.to,
                now.saturating_duration_since(since).as_secs_f32() * 1000.,
            ),
        }
    }

    fn settled(&self, now: Instant) -> bool {
        self.since.is_none_or(|since| {
            now.saturating_duration_since(since).as_secs_f32() * 1000. >= SPEC.fade_ms
        })
    }
}

/// What the host keeps of Carve's entry on the desktop.
struct State {
    /// The colour Settings sent; without it, each object's own Theme accent.
    accent: Option<Hsla>,
    reduced_motion: bool,
    /// The last `Sweep` was received at this time with these fields (copies from each surface's
    /// connection arrive within a few milliseconds of each other and count once).
    last: Option<(Instant, PickEvent)>,
    calling: Option<(f32, f32)>,
    /// The objects Carve edits: they keep the quiet outline.
    outline: Vec<Target>,
    /// A `Sweep` set the outline up: `Quiet` only shows what it set.
    established: bool,
    level: Level,
    playing: Option<Playing>,
    tracked: Vec<Tracked>,
    #[cfg(test)]
    test: TestHooks,
}

#[cfg(test)]
#[derive(Default)]
struct TestHooks {
    /// The time since the start every frame is painted at, instead of the clock.
    pinned: Option<Duration>,
    /// Reduced motion as the test wants it, instead of the system's.
    reduced_motion: Option<bool>,
    /// What each painted frame drew.
    frames: Vec<Frame>,
}

/// What one painted frame of a surface drew (tests).
#[cfg(test)]
#[derive(Clone, Debug)]
pub struct Frame {
    pub surface: String,
    pub elapsed_ms: f32,
    /// Inside the 280 ms: another frame was asked for.
    pub sweeping: bool,
    /// `(id, look, quiet outline painted)` of each object painted.
    pub objects: Vec<(&'static str, Look, bool)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            accent: None,
            reduced_motion: false,
            last: None,
            calling: None,
            outline: Vec::new(),
            established: false,
            level: Level {
                from: 0.,
                to: 0.,
                since: None,
            },
            playing: None,
            tracked: Vec::new(),
            #[cfg(test)]
            test: TestHooks::default(),
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| f(&mut state.borrow_mut()))
}

/// How many copies of one `Sweep` count as one: a surface each has its own link, so the event comes
/// in once per surface.
const DUPLICATE_WITHIN: Duration = Duration::from_millis(250);

/// A `pick` event of the core: `Sweep` plays the sweep and sets the quiet outline up, `Quiet` shows
/// or hides it. Anything else is Pick's.
pub fn apply(event: &PickEvent) {
    apply_at(event, Instant::now(), None);
}

fn apply_at(event: &PickEvent, now: Instant, reduced_motion: Option<bool>) {
    with(|state| match event {
        PickEvent::Sweep {
            accent,
            calling,
            outline,
        } => {
            if let Some((at, last)) = &state.last
                && last == event
                && now.saturating_duration_since(*at) < DUPLICATE_WITHIN
            {
                return;
            }
            let reduced = reduced_motion.unwrap_or_else(|| {
                #[cfg(test)]
                if let Some(forced) = state.test.reduced_motion {
                    return forced;
                }
                crate::materials::reduced_motion()
            });
            state.last = Some((now, event.clone()));
            state.accent = accent.as_deref().and_then(crate::pick::parse_accent);
            state.calling = calling.map(|at| (at.x as f32, at.y as f32));
            state.outline = outline.clone();
            state.established = true;
            state.reduced_motion = reduced;
            // Shown at once: the sweep hands over to it object by object.
            state.level = Level {
                from: 1.,
                to: 1.,
                since: None,
            };
            state.playing = (!reduced).then_some(Playing {
                started: None,
                objects: Vec::new(),
            });
        }
        PickEvent::Quiet { visible } => {
            let to = f32::from(u8::from(*visible && state.established));
            if (state.level.to - to).abs() < f32::EPSILON {
                return;
            }
            let from = state.level.at(now);
            let instant = state.reduced_motion;
            state.level = Level {
                from,
                to,
                since: (!instant).then_some(now),
            };
            // Hiding the outline leaves Carve or looks away from the desktop: a stroke still being
            // drawn has nothing left to hand over to.
            if !visible {
                state.playing = None;
            }
        }
        _ => {}
    });
}

/// A surface is about to lay its frames out again: those of the last frame go, and the ones it still
/// draws are tracked anew. A frame it no longer draws (a Dock whose Start capsule emptied) is not an
/// object to outline any more.
pub(crate) fn begin_frame(surface: &str) {
    with(|state| state.tracked.retain(|tracked| tracked.surface != surface));
}

/// A surface is gone: its boxes no longer count among the objects to sweep.
pub fn forget(surface: &str) {
    with(|state| state.tracked.retain(|tracked| tracked.surface != surface));
}

/// Whether the overlay has anything to paint: a sweep in progress, or an outline showing or
/// fading.
fn engaged() -> bool {
    let now = Instant::now();
    with(|state| {
        state.playing.is_some()
            || (state.established
                && !state.outline.is_empty()
                && (state.level.to > 0. || !state.level.settled(now)))
    })
}

/// A box that records the frame of its parent as an object to sweep: absolute, full size, always
/// on, painting nothing. `accent` is the Theme's own, used when Settings sends none; `corners` the
/// radii of the object as it stands on the screen: top left, top right, bottom right, bottom left.
pub fn track(
    surface: &str,
    id: &'static str,
    kind: Kind,
    corners: [f32; 4],
    accent: gpui::Rgba,
) -> impl IntoElement + use<> {
    let (surface, accent) = (surface.to_owned(), Hsla::from(accent));
    canvas(
        move |bounds, window, _| {
            let tracked = Tracked {
                surface,
                id,
                kind,
                bounds,
                corners,
                accent,
                origin: window.bounds().origin,
                scale: window.scale_factor(),
                hwnd: crate::native::hwnd_of(window),
            };
            with(|state| {
                match state
                    .tracked
                    .iter_mut()
                    .find(|known| known.surface == tracked.surface && known.id == id)
                {
                    Some(known) => *known = tracked,
                    None => state.tracked.push(tracked),
                }
            })
        },
        |_, (), _, _| {},
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

/// A frame an object of a surface draws, as the surface laid it out: its box in window coordinates
/// its four radii and the accent it is outlined in. What paints around an object reads these
/// (`carve_focus`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ObjectBox {
    pub id: &'static str,
    pub bounds: Bounds<Pixels>,
    pub corners: [f32; 4],
    pub accent: Hsla,
}

/// The frames `surface` laid out in its last frame, in the order they were tracked.
pub(crate) fn boxes_of(surface: &str) -> Vec<ObjectBox> {
    with(|state| {
        state
            .tracked
            .iter()
            .filter(|tracked| tracked.surface == surface)
            .map(|tracked| ObjectBox {
                id: tracked.id,
                bounds: tracked.bounds,
                corners: tracked.corners,
                accent: state.accent.unwrap_or(tracked.accent),
            })
            .collect()
    })
}

/// Whether the quiet outline is shown around the object of `kind` on `surface`: what marks that
/// object need not draw it again.
pub(crate) fn outlines(kind: Kind, surface: &str) -> bool {
    with(|state| state.established && state.level.to > 0. && names(&state.outline, kind, surface))
}

/// How much of the accent the quiet outline shows: light while things may move, whole otherwise.
pub(crate) fn quiet_alpha(reduced_motion: bool) -> f32 {
    if reduced_motion { 1. } else { SPEC.quiet_alpha }
}

/// The overlay of a surface: the sweep and the quiet outline around its objects, above everything,
/// `None` when there is nothing to paint (no frame, no cost).
pub fn layer(surface: &str) -> Option<AnyElement> {
    if !engaged() {
        return None;
    }
    let surface = surface.to_owned();
    let overlay = canvas(
        |_, _, _| (),
        move |_, (), window, _| paint_layer(&surface, window),
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full();
    Some(deferred(overlay).with_priority(900).into_any_element())
}

/// One object to paint in a frame.
struct Drawing {
    /// Which object of the surface, for the frames the tests read.
    #[cfg(test)]
    id: &'static str,
    bounds: Bounds<Pixels>,
    corners: [f32; 4],
    accent: Hsla,
    look: Look,
    outlined: bool,
}

fn paint_layer(surface: &str, window: &mut Window) {
    let now = Instant::now();
    let (drawings, level, again) = with(|state| plan(state, surface, now));
    let level = level * quiet_alpha(with(|state| state.reduced_motion));
    let viewport = window.bounds().size;
    let window_rect = Rect::new(
        0.,
        0.,
        f32::from(viewport.width),
        f32::from(viewport.height),
    );
    for drawing in &drawings {
        let object = rect_of(drawing.bounds);
        // An object slid off its window (a Dock that hides) has nothing to outline.
        if !object.intersects(&window_rect) {
            continue;
        }
        let (rect, corners) = quiet_shape(&SPEC, object, drawing.corners, window_rect);
        let quiet = drawing.look.quiet * level;
        if drawing.outlined && quiet > 0.001 {
            paint_quiet_shape(window, drawing.accent, rect, corners, quiet);
        }
        if drawing.look.run > 0. && drawing.look.run < 1. {
            paint_run(
                window,
                drawing.accent,
                rect,
                corners,
                (drawing.look.run, 0.),
                1.,
            );
        }
    }
    if again {
        window.request_animation_frame();
    }
}

/// What `surface` paints in the frame at `now`, the opacity of the quiet outline, and whether another
/// frame is due. Starts the clock at the first frame of a sweep and ends the sweep once its last
/// stroke is over.
fn plan(state: &mut State, surface: &str, now: Instant) -> (Vec<Drawing>, f32, bool) {
    if let Some(playing) = &mut state.playing
        && playing.started.is_none()
    {
        playing.started = Some(now);
        playing.objects = state
            .tracked
            .iter()
            .map(|tracked| {
                let object = Object {
                    rect: tracked.physical(),
                    screen: tracked.screen(),
                };
                (tracked.surface.clone(), tracked.id, object)
            })
            .collect();
    }
    let elapsed = match &state.playing {
        Some(playing) => {
            #[cfg(test)]
            let pinned = state.test.pinned;
            #[cfg(not(test))]
            let pinned = None;
            pinned.or_else(|| {
                playing
                    .started
                    .map(|started| now.saturating_duration_since(started))
            })
        }
        None => None,
    };
    let sweeping = state.playing.is_some();
    let count = state
        .playing
        .as_ref()
        .map_or(0, |playing| playing.objects.len());
    let running_now = sweeping
        && elapsed.is_some_and(|elapsed| running(&SPEC, count, elapsed, state.reduced_motion));
    // Where each object stands among the others, as of the start of the sweep.
    let all: Vec<Object> = state
        .playing
        .iter()
        .flat_map(|playing| playing.objects.iter().map(|(_, _, object)| *object))
        .collect();
    let drawings: Vec<Drawing> = state
        .tracked
        .iter()
        .filter(|tracked| tracked.surface == surface)
        .map(|tracked| {
            let look = match (&state.playing, elapsed) {
                (Some(playing), Some(elapsed)) => playing
                    .objects
                    .iter()
                    .find(|(name, id, _)| name == surface && *id == tracked.id)
                    .map_or(
                        // An object that appeared after the sweep began has no stroke.
                        Look::SETTLED,
                        |(_, _, object)| {
                            phase(
                                &SPEC,
                                object,
                                &all,
                                state.calling,
                                elapsed,
                                state.reduced_motion,
                            )
                        },
                    ),
                _ => Look::SETTLED,
            };
            Drawing {
                #[cfg(test)]
                id: tracked.id,
                bounds: tracked.bounds,
                corners: tracked.corners,
                accent: state.accent.unwrap_or(tracked.accent),
                look,
                outlined: names(&state.outline, tracked.kind, surface),
            }
        })
        .collect();
    let level = state.level.at(now);
    let fading = !state.level.settled(now);
    #[cfg(test)]
    state.test.frames.push(Frame {
        surface: surface.to_owned(),
        elapsed_ms: elapsed.map_or(0., |elapsed| elapsed.as_secs_f32() * 1000.),
        sweeping: running_now,
        objects: drawings
            .iter()
            .map(|drawing| {
                (
                    drawing.id,
                    drawing.look,
                    drawing.outlined && drawing.look.quiet * level > 0.001,
                )
            })
            .collect(),
    });
    // The last stroke is over: what remains is the quiet outline, still.
    if sweeping && !running_now {
        state.playing = None;
    }
    (drawings, level, running_now || fading)
}

pub(crate) fn rect_of(bounds: Bounds<Pixels>) -> Rect {
    Rect::new(
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    )
}

pub(crate) fn bounds_of(rect: Rect) -> Bounds<Pixels> {
    Bounds::new(point(px(rect.x), px(rect.y)), size(px(rect.w), px(rect.h)))
}

/// The dark halo under every stroke.
pub(crate) fn night(alpha: f32) -> Hsla {
    Hsla::from(gpui::rgba(0x08090aff)).opacity(alpha)
}

/// The stroke that runs once around the outline `rect` ([`run_span`]), from the middle of its top
/// side: a gradient from a white head, so that it reads on a border in the accent too, to a tail in
/// the accent that fades out, over a dark halo, with a glow towards the middle of the object.
/// `travel` is how far it is through its life, `0..=1`, and how much of a life was added to it since
/// it set off (an answer while it ran: it goes on for one more turn). Whether it is still there.
pub(crate) fn paint_run(
    window: &mut Window,
    accent: Hsla,
    rect: Rect,
    corners: [f32; 4],
    travel: (f32, f32),
    opacity: f32,
) -> bool {
    let points = perimeter_of(rect, corners, 1.);
    let total = length(&points);
    let long = run_length(&SPEC, total);
    let life = total + long;
    let fade = total * SPEC.run_fade_share;
    let Some((from, to, strength)) = run_span(travel.0 * life, total + travel.1 * life, long, fade)
    else {
        return false;
    };
    let opacity = strength * opacity;
    let width = SPEC.run_stroke_px;
    // It sets off from the middle of the top side, not from a corner.
    let [top_left, top_right, _, _] = corners.map(|r| r.min(rect.w / 2.).min(rect.h / 2.).max(0.));
    let (from, to) = {
        let start = (rect.w - top_left - top_right) / 2.;
        (from + start, to + start)
    };
    let stroke = |window: &mut Window, part: &[(f32, f32)], width: f32, color: Hsla| {
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(point(px(part[0].0), px(part[0].1)));
        for &(x, y) in &part[1..] {
            path.line_to(point(px(x), px(y)));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    // The glow, inside the outline: three bands, each fainter than the one before, each along the
    // same share of a smaller outline.
    let band = SPEC.run_glow_px / 3.;
    let bands: Vec<_> = [(0., 1.), (1., 0.6), (2., 0.3)]
        .into_iter()
        .filter_map(|(nth, share)| {
            let inset = band * (nth + 0.5);
            let inner = rect.dilate(-inset);
            (inner.w > 0. && inner.h > 0.).then(|| {
                let points = perimeter_of(inner, corners.map(|r| (r - inset).max(0.)), 1.);
                let scale = length(&points) / total;
                (points, scale, share)
            })
        })
        .collect();
    // From the tail to the head, in steps: the stroke goes from the accent, faint, to white, and its
    // glow and its dark halo grow with it.
    let (plain, white) = (gpui::Rgba::from(accent), gpui::Rgba::from(Hsla::white()));
    for step in 0..RUN_STEPS {
        let (a, b) = (
            from + (to - from) * step as f32 / RUN_STEPS as f32,
            from + (to - from) * (step + 1) as f32 / RUN_STEPS as f32,
        );
        let at = (step as f32 + 0.5) / RUN_STEPS as f32;
        let strength = (0.08 + 0.92 * at) * opacity;
        for (points, scale, share) in &bands {
            let color = accent.opacity(SPEC.run_glow_alpha * share * strength);
            for part in stretch(points, a * scale, b * scale) {
                stroke(window, &part, band, color);
            }
        }
        let whiteness = at * at * at;
        let mix = |from: f32, to: f32| from + (to - from) * whiteness;
        let color = Hsla::from(gpui::Rgba {
            r: mix(plain.r, white.r),
            g: mix(plain.g, white.g),
            b: mix(plain.b, white.b),
            a: 1.,
        });
        for part in stretch(&points, a, b) {
            stroke(window, &part, width + 2., night(0.6 * strength));
            stroke(window, &part, width, color.opacity(strength));
        }
    }
    true
}

/// Steps of the gradient along the stroke that runs.
const RUN_STEPS: usize = 12;

/// A stroke that draws itself around `rect`, up to the share `drawn` of its perimeter, at `opacity`:
/// the look of the sweep, which Pick's outlines share. Its layers: a thin dark halo, the glow, the
/// accent.
pub(crate) fn paint_trace(
    window: &mut Window,
    accent: Hsla,
    rect: Rect,
    radius: f32,
    stroke_px: f32,
    drawn: f32,
    opacity: f32,
) {
    let points = perimeter(rect, radius, drawn);
    if points.len() < 2 {
        return;
    }
    let closed = drawn >= 1.;
    let glow = accent.opacity(SPEC.glow_alpha * opacity);
    for (width, color) in [
        (
            stroke_px + 2. * SPEC.halo_px,
            night(SPEC.halo_alpha * opacity),
        ),
        (stroke_px + 2. * SPEC.glow_px, glow),
        (stroke_px + SPEC.glow_px, glow),
        (stroke_px, accent.opacity(opacity)),
    ] {
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(point(px(points[0].0), px(points[0].1)));
        for &(x, y) in &points[1..] {
            path.line_to(point(px(x), px(y)));
        }
        if closed {
            path.close();
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

/// The quiet outline along its shape ([`quiet_shape`]): a halo, then the accent over it, each a
/// border centered on the outline's path.
pub(crate) fn paint_quiet_shape(
    window: &mut Window,
    accent: Hsla,
    rect: Rect,
    [tl, tr, br, bl]: [f32; 4],
    opacity: f32,
) {
    let quad = |around: f32, width: f32, color: Hsla| {
        let bounds = bounds_of(rect.dilate(around));
        PaintQuad {
            bounds,
            corner_radii: Corners {
                top_left: px(tl + around),
                top_right: px(tr + around),
                bottom_right: px(br + around),
                bottom_left: px(bl + around),
            },
            background: Hsla::transparent_black().into(),
            border_widths: px(width).into(),
            border_color: color,
            border_style: BorderStyle::Solid,
        }
    };
    let halo = SPEC.quiet_stroke_px / 2. + SPEC.quiet_halo_px;
    window.paint_quad(quad(
        halo,
        SPEC.quiet_stroke_px + 2. * SPEC.quiet_halo_px,
        night(SPEC.halo_alpha * opacity),
    ));
    window.paint_quad(quad(
        SPEC.quiet_stroke_px / 2.,
        SPEC.quiet_stroke_px,
        accent.opacity(opacity),
    ));
}

/// Tests only: reset the module's state.
#[cfg(test)]
pub fn reset() {
    with(|state| *state = State::default());
}

/// Tests only: paint every frame at this time since the start of the sweep.
#[cfg(test)]
pub fn pin(elapsed: Option<Duration>) {
    with(|state| state.test.pinned = elapsed);
}

/// Tests only: reduced motion as given, instead of the system's.
#[cfg(test)]
pub fn force_reduced_motion(reduced: Option<bool>) {
    with(|state| state.test.reduced_motion = reduced);
}

/// Tests only: the frames painted so far.
#[cfg(test)]
pub fn frames() -> Vec<Frame> {
    with(|state| state.test.frames.clone())
}

/// Tests only: forget the frames painted so far.
#[cfg(test)]
pub fn clear_frames() {
    with(|state| state.test.frames.clear());
}

/// Tests only: whether the overlay would paint anything now.
#[cfg(test)]
pub fn is_engaged() -> bool {
    engaged()
}

/// Frames tracked for the sweep, for the tracer's census.
pub fn tracked_count() -> usize {
    with(|state| state.tracked.len())
}

/// Tests only: how many objects are tracked.
#[cfg(test)]
pub fn tracked_ids() -> Vec<(String, &'static str)> {
    with(|state| {
        state
            .tracked
            .iter()
            .map(|tracked| (tracked.surface.clone(), tracked.id))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_ipc::pick::Point as Desktop;

    fn screen(x: f32) -> Rect {
        Rect::new(x, 0., 1920., 1080.)
    }

    /// A Bar on top of `screen`, a Dock at its bottom.
    fn pair(screen: Rect) -> [Object; 2] {
        [
            Object {
                rect: Rect::new(screen.x, 0., 1920., 36.),
                screen,
            },
            Object {
                rect: Rect::new(screen.x + 600., 1000., 720., 68.),
                screen,
            },
        ]
    }

    fn ms(value: f32) -> Duration {
        Duration::from_secs_f32(value / 1000.)
    }

    #[test]
    fn the_constants_are_the_owners() {
        assert_eq!(
            (SPEC.total_ms, SPEC.object_ms, SPEC.draw_share),
            (1_500., 1_000., 0.7)
        );
        assert_eq!(
            (SPEC.run_stroke_px, SPEC.run_share, SPEC.quiet_alpha),
            (2., 0.14, 0.28)
        );
        assert_eq!(
            (SPEC.stroke_px, SPEC.halo_px, SPEC.halo_alpha),
            (3., 1., 0.55)
        );
        assert_eq!((SPEC.glow_px, SPEC.glow_alpha), (4., 0.2));
        assert_eq!(SPEC.outset_px, 3.);
        assert_eq!((SPEC.quiet_stroke_px, SPEC.quiet_halo_px), (1., 1.));
    }

    #[test]
    fn strokes_start_in_order_and_the_last_one_ends_at_the_total() {
        for n in 2..=12 {
            let starts: Vec<f32> = (0..n).map(|rank| start_ms(&SPEC, rank, n)).collect();
            assert_eq!(starts[0], 0.);
            assert!(
                starts.windows(2).all(|pair| pair[0] < pair[1]),
                "{starts:?}"
            );
            let last = starts[n - 1] + SPEC.object_ms;
            assert!((last - SPEC.total_ms).abs() < 1e-3, "{n}: {last}");
            assert_eq!(end_ms(&SPEC, n), SPEC.total_ms);
        }
        // Four objects: 166.7 ms apart.
        assert!((start_ms(&SPEC, 1, 4) - 166.667).abs() < 0.01);
        assert_eq!(end_ms(&SPEC, 1), SPEC.object_ms);
        assert_eq!(end_ms(&SPEC, 0), 0.);
    }

    #[test]
    fn the_stroke_that_runs_is_born_a_point_goes_around_and_ends_as_it_began() {
        // Its length is a share of the outline: long around a Status bar, short around a small Dock,
        // never under a few pixels nor over half of the outline.
        assert_eq!(run_length(&SPEC, 1_000.), 140.);
        assert_eq!(run_length(&SPEC, 4_000.), 560.);
        assert_eq!(run_length(&SPEC, 200.), 48.);
        assert_eq!(run_length(&SPEC, 60.), 30.);
        let (end, long, fade) = (1_000., 140., 300.);
        let span = |head: f32, end: f32| run_span(head, end, long, fade);
        // Nothing before it sets off; then a point at its start, hardly there, that grows.
        assert_eq!(span(0., end), None);
        let (from, to, strength) = span(7., end).unwrap();
        assert_eq!((from, to), (0., 7.));
        assert!(strength > 0. && strength < 0.01);
        // At its length it runs, still coming in: the fade is far longer than the growth.
        let (from, to, strength) = span(140., end).unwrap();
        assert_eq!((from, to), (0., 140.));
        assert!(strength > 0.3 && strength < 0.6);
        assert_eq!(span(300., end), Some((160., 300., 1.)));
        assert_eq!(span(600., end), Some((460., 600., 1.)));
        // It fades out as smoothly before it is back; there the head waits and the tail joins it,
        // down to a point.
        let (from, to, strength) = span(990., end).unwrap();
        assert_eq!((from, to), (850., 990.));
        assert!(strength > 0.4 && strength < 0.6);
        let (from, to, strength) = span(1_133., end).unwrap();
        assert_eq!((from, to), (993., 1_000.));
        assert!(strength > 0. && strength < 0.01);
        assert_eq!(span(1_140., end), None);
        // One more turn was asked for while it ran: it goes on, whole, to the later end.
        assert_eq!(span(1_070., 1_500.), Some((930., 1_070., 1.)));
    }

    #[test]
    fn the_whole_sweep_lasts_its_fixed_total_whatever_the_number_of_objects() {
        for n in 2..=40 {
            assert_eq!(end_ms(&SPEC, n), SPEC.total_ms, "{n}");
        }
    }

    #[test]
    fn a_look_only_moves_forward() {
        for n in [1, 2, 4, 7] {
            for rank in 0..n {
                let mut last = Look::PENDING;
                let mut stroke_peak = 0f32;
                for step in 0..=30_000 {
                    let at = step as f32 / 10.;
                    let now = look(&SPEC, rank, n, at);
                    assert!(now.drawn >= last.drawn - 1e-6, "drawn {n}/{rank}@{at}");
                    assert!(now.quiet >= last.quiet - 1e-6, "quiet {n}/{rank}@{at}");
                    assert!((0. ..=1.).contains(&now.drawn));
                    assert!((0. ..=1.).contains(&now.stroke));
                    assert!((0. ..=1.).contains(&now.quiet));
                    stroke_peak = stroke_peak.max(now.stroke);
                    last = now;
                }
                assert_eq!(last, Look::SETTLED);
                assert_eq!(stroke_peak, 1.);
            }
        }
    }

    #[test]
    fn a_stroke_draws_then_hands_over_to_the_quiet_outline() {
        let draw = SPEC.object_ms * SPEC.draw_share;
        let before = look(&SPEC, 0, 1, -1.);
        assert_eq!(before, Look::PENDING);
        let drawing = look(&SPEC, 0, 1, draw / 2.);
        assert!(
            (drawing.drawn - 0.5).abs() < 0.01,
            "half way, the ease is symmetric"
        );
        assert_eq!((drawing.stroke, drawing.quiet), (1., 0.));
        let at_draw_end = look(&SPEC, 0, 1, draw);
        assert!((at_draw_end.drawn - 1.).abs() < 1e-3);
        assert_eq!(at_draw_end.quiet, 0.);
        let handing = look(&SPEC, 0, 1, draw + (SPEC.object_ms - draw) / 2.);
        assert!((handing.stroke - 0.5).abs() < 1e-3 && (handing.quiet - 0.5).abs() < 1e-3);
        assert_eq!(look(&SPEC, 0, 1, SPEC.object_ms), Look::SETTLED);
    }

    #[test]
    fn nothing_is_asked_after_the_end() {
        for n in 1..=8 {
            let end = end_ms(&SPEC, n);
            assert!(running(&SPEC, n, ms(end - 1.), false), "{n} just before");
            assert!(!running(&SPEC, n, ms(end), false), "{n} at the end");
            assert!(!running(&SPEC, n, ms(end + 500.), false), "{n} after");
            for rank in 0..n {
                assert_eq!(look(&SPEC, rank, n, end), Look::SETTLED);
                assert_eq!(look(&SPEC, rank, n, end + 10_000.), Look::SETTLED);
            }
        }
        assert!(!running(&SPEC, 0, Duration::ZERO, false));
    }

    #[test]
    fn the_calling_screen_is_swept_first() {
        let [bar_a, dock_a] = pair(screen(0.));
        let [bar_b, dock_b] = pair(screen(1920.));
        let all = [bar_a, dock_a, bar_b, dock_b];
        // Called on the right screen: its two objects first, each from Start to End.
        let calling = Some((2500., 500.));
        assert_eq!(order(&all, calling), vec![2, 3, 0, 1]);
        // Called on the left one, or nowhere: left to right.
        assert_eq!(order(&all, Some((10., 10.))), vec![0, 1, 2, 3]);
        assert_eq!(order(&all, None), vec![0, 1, 2, 3]);
        // A point off every screen is no screen either.
        assert_eq!(order(&all, Some((-50_000., 0.))), vec![0, 1, 2, 3]);
        // And the strokes follow that order in time.
        let at = |object: &Object| phase(&SPEC, object, &all, calling, ms(300.), false);
        assert!(at(&bar_b).drawn > at(&dock_b).drawn);
        assert!(at(&dock_b).drawn > at(&bar_a).drawn);
        assert!(at(&bar_a).drawn >= at(&dock_a).drawn);
        assert_eq!(at(&dock_a), Look::PENDING);
    }

    #[test]
    fn two_screens_with_a_negative_origin() {
        // A screen to the left of the main one, a screen above it.
        let left = Rect::new(-2560., -120., 2560., 1440.);
        let main = Rect::new(0., 0., 1920., 1080.);
        let above = Rect::new(0., -1080., 1920., 1080.);
        let on = |screen: Rect, x: f32| Object {
            rect: Rect::new(screen.x + x, screen.y + 4., 300., 36.),
            screen,
        };
        let all = [on(main, 10.), on(above, 10.), on(left, 10.), on(left, 700.)];
        assert_eq!(
            order(&all, None),
            vec![2, 3, 1, 0],
            "left to right, then top to bottom"
        );
        assert_eq!(order(&all, Some((-1000., 300.))), vec![2, 3, 1, 0]);
        assert_eq!(order(&all, Some((100., -500.))), vec![1, 2, 3, 0]);
        assert_eq!(order(&all, Some((100., 500.))), vec![0, 2, 3, 1]);
        // On one screen, x then y.
        let stacked = [
            Object {
                rect: Rect::new(100., 500., 10., 10.),
                screen: main,
            },
            Object {
                rect: Rect::new(100., 20., 10., 10.),
                screen: main,
            },
            Object {
                rect: Rect::new(40., 900., 10., 10.),
                screen: main,
            },
        ];
        assert_eq!(order(&stacked, None), vec![2, 1, 0]);
    }

    #[test]
    fn reduced_motion_draws_no_stroke_and_shows_the_quiet_outline_at_once() {
        let all = pair(screen(0.));
        for object in &all {
            for at in [0., 50., 150., 279., 280., 5_000.] {
                let look = phase(&SPEC, object, &all, None, ms(at), true);
                assert_eq!(look, Look::SETTLED, "{at}");
                assert_eq!(look.stroke, 0.);
            }
        }
        for at in [0., 100., 279.] {
            assert!(!running(&SPEC, 2, ms(at), true), "no frame is due at {at}");
        }
    }

    #[test]
    fn the_quiet_outline_fades_in_ninety_milliseconds() {
        assert_eq!(fade(&SPEC, 1., 0., 0.), 1.);
        assert!((fade(&SPEC, 1., 0., 45.) - 0.5).abs() < 1e-6);
        assert_eq!(fade(&SPEC, 1., 0., 90.), 0.);
        assert_eq!(fade(&SPEC, 1., 0., 9_000.), 0.);
        assert_eq!(fade(&SPEC, 0., 1., 90.), 1.);
        assert_eq!(fade(&SPEC, 0.3, 1., -5.), 0.3);
    }

    #[test]
    fn the_ease_is_the_css_ease_in_out() {
        assert!(ease_in_out(0.).abs() < 1e-4);
        assert!((ease_in_out(1.) - 1.).abs() < 1e-4);
        let mut last = 0.;
        for step in 0..=100 {
            let eased = ease_in_out(step as f32 / 100.);
            assert!(eased >= last - 1e-4, "{step}");
            last = eased;
        }
        // Symmetric: slow at both ends, half way in the middle.
        assert!((ease_in_out(0.5) - 0.5).abs() < 0.01);
        assert!(ease_in_out(0.1) < 0.1);
    }

    #[test]
    fn the_perimeter_grows_with_the_fraction() {
        let rect = Rect::new(10., 20., 200., 60.);
        let whole = perimeter(rect, 12., 1.);
        assert_eq!(
            whole.first(),
            whole.last(),
            "a whole outline closes on itself"
        );
        let total = length(&whole);
        let straight = 2. * (200. - 24.) + 2. * (60. - 24.);
        let corners = 2. * std::f32::consts::PI * 12.;
        assert!((total - (straight + corners)).abs() < 1.5, "{total}");
        assert_eq!(perimeter(rect, 12., 0.).len(), 1);
        let mut last = 0.;
        for step in 0..=20 {
            let fraction = step as f32 / 20.;
            let points = perimeter(rect, 12., fraction);
            let drawn = length(&points);
            assert!(drawn >= last - 1e-3);
            assert!(
                (drawn - total * fraction).abs() < 0.01,
                "{fraction}: {drawn}"
            );
            last = drawn;
        }
        // It starts on the top edge and goes right first.
        let start = perimeter(rect, 12., 0.1);
        assert_eq!(start[0], (22., 20.));
        assert!(start.iter().all(|&(_, y)| (y - 20.).abs() < 1e-3));
        // Everything stays on the rectangle.
        for &(x, y) in &whole {
            assert!((10. ..=210.).contains(&x) && (20. ..=80.).contains(&y));
        }
    }

    #[test]
    fn a_radius_larger_than_the_object_is_a_pill() {
        let rect = Rect::new(0., 0., 100., 20.);
        let pill = perimeter(rect, 500., 1.);
        assert!(
            pill.iter()
                .all(|&(x, y)| (0. ..=100.).contains(&x) && (0. ..=20.).contains(&y))
        );
        let square = perimeter(rect, 0., 1.);
        assert_eq!(square.first(), square.last());
        assert!((length(&square) - 240.).abs() < 0.1);
    }

    #[test]
    fn the_stroke_lies_outside_the_object_and_inside_the_window() {
        let window = Rect::new(0., 0., 1920., 80.);
        // A Dock capsule well inside its window: the outset on every side.
        let dock = Rect::new(600., 10., 720., 60.);
        let (rect, corners) = quiet_shape(&SPEC, dock, [14.; 4], window);
        assert_eq!((rect.x, rect.y, rect.w, rect.h), (597., 7., 726., 66.));
        assert_eq!(corners, [17.; 4]);
        let bar = Rect::new(0., 0., 1920., 36.);
        // A Bar against the top of its window: pulled back, to show all around.
        let (quiet, _) = quiet_shape(&SPEC, bar, [0.; 4], window);
        assert_eq!((quiet.x, quiet.y), (2.5, 2.5));
        assert_eq!((quiet.w, quiet.h), (1915., 36.5));
        // Away from the edges it lies outside the object; each corner keeps its own radius, and none
        // exceeds half the height.
        let (rect, corners) = quiet_shape(
            &SPEC,
            Rect::new(100., 20., 200., 34.),
            [0., 6., 30., 12.],
            window,
        );
        assert_eq!((rect.x, rect.y, rect.w, rect.h), (97., 17., 206., 40.));
        assert_eq!(corners, [3., 9., 20., 15.]);
    }

    #[test]
    fn an_outline_names_a_bar_or_a_dock_by_surface() {
        let target = |node: &str, instance: Option<&str>| Target {
            node: node.into(),
            instance: instance.map(Into::into),
        };
        let docks = [target("dock", Some("main-dock"))];
        assert!(names(&docks, Kind::Dock, "main-dock"));
        assert!(!names(&docks, Kind::Dock, "side-dock"));
        assert!(
            !names(&docks, Kind::Bar, "main-dock"),
            "a Dock is not a Bar"
        );
        let every_bar = [target("bar.frame", None)];
        assert!(names(&every_bar, Kind::Bar, "top"));
        assert!(names(&every_bar, Kind::Bar, "bottom"));
        assert!(!names(&every_bar, Kind::Dock, "top"));
        // A module, a zone or another Dock-looking node is not an object of the sweep.
        for node in [
            "dock.items",
            "bar.start",
            "dock.modules.tray",
            "docks",
            "barx",
            "",
        ] {
            assert!(!names(&[target(node, None)], Kind::Dock, "d"), "{node}");
            assert!(!names(&[target(node, None)], Kind::Bar, "d"), "{node}");
        }
        assert!(!names(&[], Kind::Dock, "d"));
    }

    #[test]
    fn sweep_and_quiet_events_drive_the_state() {
        reset();
        let sweep = |outline: Vec<Target>| PickEvent::Sweep {
            accent: Some("#c887d3".into()),
            calling: Some(Desktop { x: 960, y: 1040 }),
            outline,
        };
        let edited = vec![Target {
            node: "dock".into(),
            instance: None,
        }];
        let t0 = Instant::now();
        assert!(!engaged(), "nothing before a sweep");
        apply_at(&PickEvent::Quiet { visible: true }, t0, Some(false));
        assert!(!engaged(), "a show without a sweep draws nothing");

        apply_at(&sweep(edited.clone()), t0, Some(false));
        assert!(engaged());
        assert!(with(|state| state.playing.is_some()));
        assert_eq!(with(|state| state.calling), Some((960., 1040.)));
        assert!(with(|state| state.accent.is_some()));
        // The copy that each surface's link brings counts once; a later one is a new sweep.
        with(|state| state.playing.as_mut().unwrap().started = Some(t0));
        apply_at(&sweep(edited.clone()), t0 + ms(5.), Some(false));
        assert!(with(|state| state
            .playing
            .as_ref()
            .unwrap()
            .started
            .is_some()));
        apply_at(&sweep(edited.clone()), t0 + ms(900.), Some(false));
        assert!(with(|state| state
            .playing
            .as_ref()
            .unwrap()
            .started
            .is_none()));

        // Hiding fades the outline out in 90 ms and then there is nothing to paint.
        let t1 = t0 + ms(1_000.);
        apply_at(&PickEvent::Quiet { visible: false }, t1, Some(false));
        assert!(with(|state| state.playing.is_none()));
        assert!((with(|state| state.level.at(t1 + ms(45.))) - 0.5).abs() < 0.01);
        assert_eq!(with(|state| state.level.at(t1 + ms(95.))), 0.);
        // And showing it again brings it back.
        let t2 = t1 + ms(500.);
        apply_at(&PickEvent::Quiet { visible: true }, t2, Some(false));
        assert_eq!(with(|state| state.level.at(t2 + ms(95.))), 1.);

        // Under reduced motion: no sweep, the outline at once, and hiding is instant too.
        apply_at(&sweep(edited), t2 + ms(1_000.), Some(true));
        assert!(with(|state| state.playing.is_none()));
        assert_eq!(with(|state| state.level.at(t2 + ms(1_000.))), 1.);
        apply_at(
            &PickEvent::Quiet { visible: false },
            t2 + ms(2_000.),
            Some(true),
        );
        assert_eq!(with(|state| state.level.at(t2 + ms(2_000.))), 0.);
        assert!(!engaged(), "an empty or hidden outline paints nothing");
        reset();
    }

    #[test]
    fn a_sweep_without_edited_objects_leaves_no_quiet_outline() {
        reset();
        let t0 = Instant::now();
        let sweep = PickEvent::Sweep {
            accent: None,
            calling: None,
            outline: Vec::new(),
        };
        apply_at(&sweep, t0, Some(true));
        assert!(!engaged(), "reduced motion, nothing to outline");
        apply_at(&sweep, t0 + ms(1_000.), Some(false));
        assert!(engaged(), "the sweep itself still plays");
        reset();
    }

    #[test]
    fn a_perimeter_follows_four_radii_and_a_stretch_of_it_may_pass_its_first_point() {
        let rect = Rect::new(0., 0., 100., 40.);
        // Square corners: the plain rectangle. One radius everywhere: the same as `perimeter`.
        assert!((length(&perimeter_of(rect, [0.; 4], 1.)) - 280.).abs() < 1e-3);
        assert_eq!(perimeter_of(rect, [8.; 4], 1.), perimeter(rect, 8., 1.));
        // Top left square, the others round: it starts on that corner and is shorter than the rectangle.
        let mixed = perimeter_of(rect, [0., 10., 10., 10.], 1.);
        assert_eq!(mixed[0], (0., 0.));
        assert_eq!(mixed.last(), mixed.first());
        assert!(length(&mixed) < 280.);
        // A stretch inside the outline is one polyline of that length.
        let square = perimeter_of(rect, [0.; 4], 1.);
        let near = |part: &[(f32, f32)], wanted: &[(f32, f32)]| {
            part.len() == wanted.len()
                && part
                    .iter()
                    .zip(wanted)
                    .all(|(a, b)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3)
        };
        let parts = stretch(&square, 20., 60.);
        assert!(parts.len() == 1 && near(&parts[0], &[(20., 0.), (60., 0.)]));
        // Round a corner: it keeps the corner.
        let parts = stretch(&square, 90., 110.);
        assert!(parts.len() == 1 && near(&parts[0], &[(90., 0.), (100., 0.), (100., 10.)]));
        // Past the first point, and from before it (a head that has just set off): two parts.
        for (from, to) in [(270., 290.), (-10., 10.), (550., 570.)] {
            let parts = stretch(&square, from, to);
            assert_eq!(parts.len(), 2, "{from}..{to}");
            let whole: f32 = parts.iter().map(|part| length(part)).sum();
            assert!((whole - 20.).abs() < 1e-3);
            assert_eq!(parts[0].last(), Some(&(0., 0.)));
            assert_eq!(parts[1][0], (0., 0.));
        }
        // Nothing to draw: nothing.
        assert!(stretch(&square, 10., 10.).is_empty());
    }
}
