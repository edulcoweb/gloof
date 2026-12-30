//! Where each surface sits while the shell runs, and the band it reserves. The core
//! pushes the geometry of a surface with its declaration twice: at its root, where the window shows
//! (a Settings preview included), and under `reservation`, what the running configuration reserves.
//! A preview moves and resizes the window at once, and tells under `reservation_preview` the band it
//! would reserve: the surface takes it once the gesture has been still for [`SETTLE`], so the
//! maximized windows do not jump at each step of a slider. A Save renegotiates the band once,
//! the surfaces that give theirs up first, then the top and bottom ones, then the lateral ones, whose
//! ends stop at the others' bands. The end of a preview brings the window and the band
//! back to what runs. A candidate session reserves nothing. A Dock and a Bar of one edge reserve
//! the widest of their bands alone.

use std::cell::{Cell, RefCell};

use serde_json::Value;

use crate::args::{Edge, SurfaceSpec};
use crate::native::Seat;

/// The geometry the core declares for a surface: where its window shows, or what it reserves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub edge: Edge,
    /// Thickness measured from the edge, as the core declares it: a Dock adds its headroom.
    pub thickness: f32,
    /// The band kept free of maximized windows, when the surface reserves one.
    pub band: Option<f32>,
}

impl Geometry {
    /// The geometry of the launch arguments.
    pub fn of_spec(spec: &SurfaceSpec) -> Self {
        Self {
            edge: spec.edge(),
            thickness: spec.thickness,
            band: spec
                .reserves_space
                .then(|| spec.reserved.unwrap_or(spec.thickness).max(0.)),
        }
    }

    /// The geometry `value` declares (`edge`, `thickness`, `reserved`, `reserves_space`), or `None`
    /// when it says nothing of it. A Bar takes the top or the bottom edge only.
    pub fn parse(value: &Value, bar: bool) -> Option<Self> {
        let edge = Edge::parse(value.get("edge")?.as_str()?);
        let thickness = value.get("thickness")?.as_f64()? as f32;
        let reserves = value.get("reserves_space")?.as_bool()?;
        if (bar && edge.lateral()) || !thickness.is_finite() {
            return None;
        }
        let thickness = thickness.max(1.);
        let reserved = value
            .get("reserved")
            .and_then(Value::as_f64)
            .map_or(thickness, |reserved| reserved as f32);
        Some(Self {
            edge,
            thickness,
            band: reserves.then(|| reserved.max(0.)),
        })
    }
}

/// Logical insets of a surface along its edge: a lateral one stops at the bands that `others` (the
/// other surfaces of its screen) reserve at the top and at the bottom, a top or bottom one keeps the
/// whole width.
pub fn insets<'a>(own: &Geometry, others: impl Iterator<Item = &'a Geometry>) -> (f32, f32) {
    if !own.edge.lateral() {
        return (0., 0.);
    }
    let mut insets = (0f32, 0f32);
    for other in others {
        match (other.edge, other.band) {
            // Two bands of one edge do not add up: the widest holds it.
            (Edge::Top, Some(band)) => insets.0 = insets.0.max(band),
            (Edge::Bottom, Some(band)) => insets.1 = insets.1.max(band),
            _ => {}
        }
    }
    insets
}

/// Whether the band of the surface at `index` is the one reserved on its edge, among `bands` (the
/// screen, edge and band of each surface, `None` for one that reserves nothing). A Dock and a Bar
/// that share an edge do not stack: the widest band alone is reserved, windows stop at it, and both
/// surfaces sit against the edge, the Dock over the Bar. Equal bands: the first declared.
pub fn holds_its_edge<S: PartialEq>(index: usize, bands: &[Option<(S, Edge, f32)>]) -> bool {
    let Some((screen, edge, band)) = &bands[index] else {
        return false;
    };
    !bands.iter().enumerate().any(|(other, held)| {
        held.as_ref().is_some_and(|(on, at, wide)| {
            other != index
                && on == screen
                && at == edge
                && (wide > band || (wide == band && other < index))
        })
    })
}

/// Thickness of a surface window, measured away from its edge. A Dock spans its whole edge and
/// keeps headroom past its capsule: a grabbed item stays visible wherever the pointer takes it.
pub fn window_thickness(thickness: f32, dock: bool) -> f32 {
    if dock {
        thickness + crate::surface::DOCK_HEADROOM
    } else {
        thickness
    }
}

/// A surface as the planning reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Declared {
    pub dock: bool,
    /// Its screen, which the surfaces it shares it with bound (`None`: absent).
    pub screen: Option<loof_monitor::MonitorBounds>,
    /// A candidate session reserves no band.
    pub candidate: bool,
    pub shown: Geometry,
    pub reserved: Geometry,
    /// Thickness its window holds for the length of a thickness change that animates: the
    /// larger of the two ends, so that the plate that grows or shrinks stays inside it. The band
    /// takes its final value at once and is never renegotiated while the change runs.
    pub widen: Option<f32>,
}

/// Where a surface's window goes, and the band it reserves with the seat its window has on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Target {
    pub window: Seat,
    pub appbar: Option<(Seat, f32)>,
}

impl Target {
    /// The seat the window shows at instead of its band, while a preview keeps it away from it.
    fn shown_elsewhere(&self) -> Option<Seat> {
        self.appbar
            .filter(|(seat, _)| *seat != self.window)
            .map(|_| self.window)
    }
}

/// What each surface should be: its window where its shown geometry puts it, its band where the
/// running configuration puts it, each bounded by the others of the same kind on its screen.
pub(crate) fn targets(surfaces: &[Declared]) -> Vec<Target> {
    let seat = |index: usize, geometry: fn(&Declared) -> &Geometry, held: bool| {
        let own = &surfaces[index];
        let neighbours = surfaces
            .iter()
            .enumerate()
            .filter(|(other, surface)| *other != index && surface.screen == own.screen)
            .map(|(_, surface)| geometry(surface));
        let geometry = geometry(own);
        // Held: the window only, never the band.
        let thickness = match own.widen.filter(|_| held) {
            Some(widen) => geometry.thickness.max(widen),
            None => geometry.thickness,
        };
        Seat {
            edge: geometry.edge,
            thickness: window_thickness(thickness, own.dock),
            insets: insets(geometry, neighbours),
        }
    };
    let bands: Vec<_> = surfaces
        .iter()
        .map(|surface| {
            let band = surface.reserved.band.filter(|_| !surface.candidate)?;
            Some((surface.screen, surface.reserved.edge, band))
        })
        .collect();
    (0..surfaces.len())
        .map(|index| {
            let surface = &surfaces[index];
            Target {
                window: seat(index, |surface| &surface.shown, true),
                appbar: surface
                    .reserved
                    .band
                    .filter(|_| holds_its_edge(index, &bands))
                    .map(|band| (seat(index, |surface| &surface.reserved, false), band)),
            }
        })
        .collect()
}

/// One native step of a reseat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The surface no longer reserves a band: it is given back.
    Release(usize),
    /// The surface reserves a band, or another one: it is negotiated with the shell.
    Reserve(usize),
    /// The window takes its seat: shown elsewhere during a preview, glued to its band otherwise.
    Place(usize),
}

/// The steps that bring the surfaces from what is in place (`placed`, `None` for a window not open
/// yet, left alone) to what is wanted: the bands given up first, then the top and bottom bands, then
/// the lateral ones, which stop at them; then the windows that move. A preview changes no band, so
/// it never reaches a step that negotiates one.
pub(crate) fn steps(placed: &[Option<Target>], wanted: &[Target]) -> Vec<Step> {
    let open = || {
        placed
            .iter()
            .zip(wanted)
            .enumerate()
            .filter_map(|(index, (placed, wanted))| Some((index, (*placed)?, *wanted)))
    };
    let mut steps: Vec<Step> = open()
        .filter(|(_, placed, wanted)| placed.appbar.is_some() && wanted.appbar.is_none())
        .map(|(index, ..)| Step::Release(index))
        .collect();
    for lateral in [false, true] {
        steps.extend(
            open()
                .filter(|(_, placed, wanted)| {
                    wanted.appbar.is_some() && placed.appbar != wanted.appbar
                })
                .filter(|(.., wanted)| {
                    wanted
                        .appbar
                        .is_some_and(|(seat, _)| seat.edge.lateral() == lateral)
                })
                .map(|(index, ..)| Step::Reserve(index)),
        );
    }
    steps.extend(
        open()
            .filter(|(_, placed, wanted)| placed != wanted)
            .map(|(index, ..)| Step::Place(index)),
    );
    steps
}

/// Whether the declaration `value` keeps the surface above the windows: `on_top`, or always while
/// it auto-hides (an auto-hiding Dock comes out above them). `None` when it says nothing of it (an
/// older core): the surface keeps its level.
pub fn on_top_of(value: &Value) -> Option<bool> {
    let on_top = value.get("on_top")?.as_bool()?;
    let hides = value.get("auto_hide").and_then(Value::as_bool) == Some(true);
    Some(on_top || hides)
}

/// The order in which bands are negotiated with the shell when several are at once: screen by
/// screen, in the order they first appear, the top and bottom bands before the lateral ones, which
/// stop at them, the order of declaration kept otherwise; the same order as [`steps`].
/// `bands`: each band's window, screen and edge.
pub(crate) fn band_order(bands: &[(isize, isize, Edge)]) -> Vec<isize> {
    let mut screens: Vec<isize> = Vec::new();
    for (_, screen, _) in bands {
        if !screens.contains(screen) {
            screens.push(*screen);
        }
    }
    let mut order = Vec::with_capacity(bands.len());
    for screen in screens {
        for lateral in [false, true] {
            order.extend(
                bands
                    .iter()
                    .filter(|(_, on, edge)| *on == screen && edge.lateral() == lateral)
                    .map(|(window, ..)| *window),
            );
        }
    }
    order
}

/// A surface the host has opened, or is opening.
struct Seated {
    name: String,
    dock: bool,
    /// It stays above the windows, or sits under them (a Dock windows can cover).
    on_top: bool,
    target: String,
    candidate: bool,
    hwnd: Option<isize>,
    shown: Geometry,
    reserved: Geometry,
    /// What is in place, once its window is open.
    placed: Option<Target>,
    /// The thickness its window holds while a thickness change animates (see [`Declared::widen`]).
    widen: Option<f32>,
    /// The band a preview of Settings would reserve, which the surface takes once the gesture has
    /// settled.
    settling: Option<Geometry>,
    /// A preview of Settings puts it away: it bounds no other surface meanwhile.
    away: bool,
}

thread_local! {
    /// The last preview that asked for a band: a later one starts the wait again.
    static SETTLING: Cell<u64> = const { Cell::new(0) };
    /// The surfaces, in the order of their declaration.
    static SEATED: RefCell<Vec<Seated>> = const { RefCell::new(Vec::new()) };
    /// A reseat is due shortly.
    static SCHEDULED: Cell<bool> = const { Cell::new(false) };
}

/// The messages of one Save reach each surface on its own link: the reseat waits this long, so that
/// it negotiates the bands of all of them at once and in order.
const GATHER: std::time::Duration = std::time::Duration::from_millis(40);

/// A preview renegotiates a band once the gesture has been still this long: every renegotiation
/// makes the maximized windows jump, so the steps of a slider and the
/// clicks on `+` or `-` in a row pass without one.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(350);

/// A surface the host opens, at the geometry of its launch arguments.
pub fn declare(spec: &SurfaceSpec, candidate: bool) {
    let geometry = Geometry::of_spec(spec);
    SEATED.with_borrow_mut(|seated| {
        seated.retain(|surface| surface.name != spec.name.as_str());
        seated.push(Seated {
            name: spec.name.to_string(),
            dock: spec.is_dock(),
            on_top: spec.on_top(),
            target: spec.monitor.clone(),
            candidate,
            hwnd: None,
            shown: geometry,
            reserved: geometry,
            placed: None,
            widen: None,
            settling: None,
            away: false,
        });
    });
}

/// Its window is open and seated at `window`, with its band at `appbar` if it reserves one. It takes
/// its level: above the windows, or under them.
pub fn opened(name: &str, hwnd: isize, window: Seat, appbar: Option<f32>) {
    let on_top = SEATED.with_borrow_mut(|seated| {
        let surface = seated.iter_mut().find(|surface| surface.name == name)?;
        surface.hwnd = Some(hwnd);
        surface.placed = Some(Target {
            window,
            appbar: appbar.map(|band| (window, band)),
        });
        Some(surface.on_top)
    });
    if let Some(on_top) = on_top {
        crate::foreground::set_on_top(hwnd, on_top);
    }
    keep_docks_above_bars();
}

/// The pairs `(dock, bar)` of `surfaces` (`dock`, screen, edge of each) that share an edge of a
/// screen: the Dock stands above the Bar there. A surface whose screen is absent pairs with
/// none.
pub(crate) fn shared_edges<S: PartialEq>(
    surfaces: &[(bool, Option<S>, Edge)],
) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for (dock, (is_dock, screen, edge)) in surfaces.iter().enumerate() {
        if !is_dock || screen.is_none() {
            continue;
        }
        for (bar, (other_dock, other_screen, other_edge)) in surfaces.iter().enumerate() {
            if !other_dock && other_screen == screen && other_edge == edge {
                pairs.push((dock, bar));
            }
        }
    }
    pairs
}

/// A Dock that shares an edge of a screen with a Bar stands above it: a fixed Bar, and a Dock
/// that comes out over it. Both are in the topmost band then; a Dock under the windows, or a surface
/// that yielded to a full screen, is left where it is. Called whenever a surface takes its level.
pub fn keep_docks_above_bars() {
    let pairs: Vec<(isize, isize)> = SEATED.with_borrow(|seated| {
        let open: Vec<&Seated> = seated
            .iter()
            .filter(|surface| surface.hwnd.is_some())
            .collect();
        let surfaces: Vec<_> = open
            .iter()
            .map(|surface| {
                (
                    surface.dock,
                    crate::monitor::resolve(&surface.target).map(|monitor| monitor.bounds),
                    surface.shown.edge,
                )
            })
            .collect();
        shared_edges(&surfaces)
            .into_iter()
            .filter_map(|(dock, bar)| Some((open[dock].hwnd?, open[bar].hwnd?)))
            .collect()
    });
    for (dock, bar) in pairs {
        if crate::native::is_topmost(dock) && crate::native::is_topmost(bar) {
            crate::native::seat_above(dock, bar);
        }
    }
}

/// The window of the surface `name`, once it is open.
pub fn hwnd_of(name: &str) -> Option<isize> {
    SEATED.with_borrow(|seated| {
        seated
            .iter()
            .find(|surface| surface.name == name)
            .and_then(|surface| surface.hwnd)
    })
}

/// The strip of screen the surface `name` keeps free of maximized windows as it shows now (a Settings
/// preview included, before Save renegotiates it): its screen, and the seat of the strip along its
/// edge, the band's thickness, bounded at its ends by the bands the other surfaces of the screen
/// keep at the top and the bottom. `None` when it reserves none, in a candidate session,
/// or when its screen is absent.
pub fn shown_band(name: &str) -> Option<(loof_monitor::MonitorBounds, Seat)> {
    let (target, own, others) = SEATED.with_borrow(|seated| {
        let surface = seated
            .iter()
            .find(|surface| surface.name == name && !surface.candidate)?;
        let others: Vec<(String, Geometry)> = seated
            .iter()
            .filter(|other| other.name != name)
            .map(|other| (other.target.clone(), other.shown))
            .collect();
        Some((surface.target.clone(), surface.shown, others))
    })?;
    let band = own.band.filter(|band| *band > 0.)?;
    let screen = crate::monitor::resolve(&target)?.bounds;
    let neighbours: Vec<Geometry> = others
        .into_iter()
        .filter(|(other, _)| {
            crate::monitor::resolve(other).map(|monitor| monitor.bounds) == Some(screen)
        })
        .map(|(_, geometry)| geometry)
        .collect();
    Some((
        screen,
        Seat {
            edge: own.edge,
            thickness: band,
            insets: insets(&own, neighbours.iter()),
        },
    ))
}

/// What a new declaration changes of the geometry of a surface.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Change {
    /// The geometry where the window shows moved.
    pub moved: bool,
    /// What the running configuration reserves moved.
    pub renegotiated: bool,
    /// `(from, to)`: the thickness of the window changed, on the same edge.
    pub thickness: Option<(f32, f32)>,
    /// The window changed edge: nothing animates then.
    pub edge: bool,
    /// The level changed (above or under the windows), which the next reseat applies.
    pub level: bool,
    /// A preview asks for another band: [`settle`] takes it once the gesture is still.
    pub settling: bool,
}

/// What a declaration says of the band of a surface that reserves `reserved`, and waits for
/// `settling`: the band to reserve now, and the one to wait for. Outside a preview the band is the
/// running configuration's, at once (a Save, a Discard). In a preview the band it would reserve
/// waits, unless it is already the one reserved, or the one that runs.
pub(crate) fn band_of(
    running: Option<Geometry>,
    previewed: Option<Geometry>,
    reserved: Geometry,
) -> (Geometry, Option<Geometry>) {
    match previewed {
        // Saved while the preview shows it: the running band is the previewed one, taken at once.
        Some(previewed) if running == Some(previewed) => (previewed, None),
        Some(previewed) => (reserved, Some(previewed).filter(|band| *band != reserved)),
        None => (running.unwrap_or(reserved), None),
    }
}

/// What a new declaration of `name` changes of its geometry. A declaration without a geometry (an
/// older core, a test) changes nothing.
pub fn declared(name: &str, declaration: &Value) -> Change {
    SEATED.with_borrow_mut(|seated| {
        let Some(surface) = seated.iter_mut().find(|surface| surface.name == name) else {
            return Change::default();
        };
        let on_top = on_top_of(declaration)
            .filter(|_| surface.dock)
            .unwrap_or(surface.on_top);
        let level = std::mem::replace(&mut surface.on_top, on_top) != on_top;
        let bar = !surface.dock;
        let shown = Geometry::parse(declaration, bar).unwrap_or(surface.shown);
        let band = |key: &str| {
            declaration
                .get(key)
                .and_then(|reservation| Geometry::parse(reservation, bar))
        };
        let (reserved, settling) = band_of(
            band("reservation"),
            band("reservation_preview"),
            surface.reserved,
        );
        let waits = settling.is_some() && settling != surface.settling;
        surface.settling = settling;
        let same_edge = shown.edge == surface.shown.edge;
        let change = Change {
            moved: shown != surface.shown,
            renegotiated: reserved != surface.reserved,
            thickness: (same_edge && shown.thickness != surface.shown.thickness)
                .then_some((surface.shown.thickness, shown.thickness)),
            edge: !same_edge,
            level,
            settling: waits,
        };
        surface.shown = shown;
        surface.reserved = reserved;
        change
    })
}

/// The window of `name` holds `thickness` (logical, without headroom) for the length of a thickness
/// change that animates, or stops holding it. Takes effect with the next reseat.
pub fn hold(name: &str, thickness: Option<f32>) {
    SEATED.with_borrow_mut(|seated| {
        if let Some(surface) = seated.iter_mut().find(|surface| surface.name == name) {
            surface.widen = thickness;
        }
    });
}

/// The animated change of `name` is over: its window gives the held thickness back and glues to its
/// final size (one reseat, the band already being final).
pub fn end_widen(name: &str, cx: &mut gpui::App) {
    hold(name, None);
    schedule(cx);
}

/// Grows the held windows now, without waiting for the gather of a Save: the plate that grows must
/// not be clipped by a window that has not grown yet. Only the window moves: a band is negotiated by
/// the reseat that follows [`GATHER`], in its order.
pub fn widen(cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        gpui::Timer::after(std::time::Duration::ZERO).await;
        if widen_windows() {
            let _ = cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// Places the windows whose held seat is not the one in place; their bands are left to the reseat.
fn widen_windows() -> bool {
    let work: Vec<(isize, Target)> = SEATED.with_borrow(|seated| {
        let declared: Vec<Declared> = seated
            .iter()
            .map(|surface| Declared {
                dock: surface.dock,
                screen: crate::monitor::resolve(&surface.target).map(|monitor| monitor.bounds),
                candidate: surface.candidate,
                shown: surface.shown,
                reserved: surface.reserved,
                widen: surface.widen,
            })
            .collect();
        let wanted = targets(&declared);
        seated
            .iter()
            .zip(wanted)
            .filter(|(surface, _)| surface.widen.is_some())
            .filter_map(|(surface, wanted)| {
                let hwnd = surface.hwnd?;
                let placed = surface.placed?;
                (placed.window != wanted.window).then_some((hwnd, wanted))
            })
            .collect()
    });
    for (hwnd, wanted) in &work {
        crate::native::show_appbar_at(*hwnd, Some(wanted.window));
        crate::presence::reseat(*hwnd, wanted.window, true);
    }
    SEATED.with_borrow_mut(|seated| {
        for (hwnd, wanted) in &work {
            if let Some(placed) = seated
                .iter_mut()
                .find(|surface| surface.hwnd == Some(*hwnd))
                .and_then(|surface| surface.placed.as_mut())
            {
                placed.window = wanted.window;
            }
        }
    });
    !work.is_empty()
}

/// A preview of Settings puts the surface `name` away, or brings it back: its window hides
/// and its band is given back ([`crate::presence::put_away`]), and the others stop being bounded by
/// it at the next reseat. Says whether that changed anything.
pub fn put_away(name: &str, away: bool) -> bool {
    let hwnd = SEATED.with_borrow_mut(|seated| {
        let surface = seated.iter_mut().find(|surface| surface.name == name)?;
        let changed = std::mem::replace(&mut surface.away, away) != away;
        surface.hwnd.filter(|_| changed)
    });
    hwnd.is_some_and(|hwnd| crate::presence::put_away(hwnd, away))
}

/// The window of the surface `name`, which a preview brought, is going: it has no seat any
/// more, and bounds no other surface at the next reseat.
pub fn forget(name: &str) {
    SEATED.with_borrow_mut(|seated| seated.retain(|surface| surface.name != name));
}

/// A preview asks for another band: once no other has for [`SETTLE`], the surfaces take the bands
/// they wait for, in one reseat.
pub fn settle(cx: &mut gpui::App) {
    let turn = SETTLING.get().wrapping_add(1);
    SETTLING.set(turn);
    cx.spawn(async move |cx| {
        gpui::Timer::after(SETTLE).await;
        if SETTLING.get() != turn {
            return;
        }
        let taken = SEATED.with_borrow_mut(|seated| {
            let mut taken = false;
            for surface in seated.iter_mut() {
                if let Some(band) = surface.settling.take() {
                    taken |= band != surface.reserved;
                    surface.reserved = band;
                }
            }
            taken
        });
        if taken {
            let _ = cx.update(schedule);
        }
    })
    .detach();
}

/// Reseats the surfaces shortly, outside any GPUI update: a move resizes a window synchronously, and
/// GPUI must be free to handle that resize.
pub fn schedule(cx: &mut gpui::App) {
    if SCHEDULED.replace(true) {
        return;
    }
    cx.spawn(async move |cx| {
        gpui::Timer::after(GATHER).await;
        SCHEDULED.set(false);
        if apply() {
            // The windows redraw at their new size; their glass follows their move on its own.
            let _ = cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// Brings every open surface to its declared seat, band and level. Returns whether anything moved.
fn apply() -> bool {
    let levels: Vec<(isize, bool)> = SEATED.with_borrow(|seated| {
        seated
            .iter()
            .filter_map(|surface| Some((surface.hwnd?, surface.on_top)))
            .collect()
    });
    // Nothing happens to a surface already at its level.
    for (hwnd, on_top) in levels {
        crate::foreground::set_on_top(hwnd, on_top);
    }
    let (declared, placed, hwnds): (Vec<Declared>, Vec<Option<Target>>, Vec<Option<isize>>) =
        SEATED.with_borrow(|seated| {
            let mut screens: Vec<(String, Option<loof_monitor::MonitorBounds>)> = Vec::new();
            let mut screen_of = |target: &str| {
                if let Some((_, screen)) = screens.iter().find(|(known, _)| known == target) {
                    return *screen;
                }
                let screen = crate::monitor::resolve(target).map(|monitor| monitor.bounds);
                screens.push((target.to_owned(), screen));
                screen
            };
            let declared = seated
                .iter()
                .map(|surface| Declared {
                    dock: surface.dock,
                    // Put away, it stands on no screen: it bounds nothing and holds no edge.
                    screen: screen_of(&surface.target).filter(|_| !surface.away),
                    candidate: surface.candidate,
                    shown: surface.shown,
                    reserved: surface.reserved,
                    widen: surface.widen,
                })
                .collect();
            let placed = seated
                .iter()
                .map(|surface| surface.placed.filter(|_| surface.hwnd.is_some()))
                .collect();
            let hwnds = seated.iter().map(|surface| surface.hwnd).collect();
            (declared, placed, hwnds)
        });
    let wanted = targets(&declared);
    let steps = steps(&placed, &wanted);
    if steps.is_empty() {
        keep_docks_above_bars();
        return false;
    }
    for step in &steps {
        let (Step::Release(index) | Step::Reserve(index) | Step::Place(index)) = *step;
        let Some(hwnd) = hwnds[index] else {
            continue;
        };
        let target = wanted[index];
        match *step {
            Step::Release(_) => crate::native::release(hwnd),
            Step::Reserve(_) => {
                if let Some((seat, band)) = target.appbar {
                    let hidden = !crate::presence::is_shown(hwnd);
                    crate::native::reserve(hwnd, seat, band, target.shown_elsewhere(), hidden);
                }
            }
            Step::Place(_) => {
                crate::native::show_appbar_at(hwnd, target.shown_elsewhere());
                // A window on its band goes where the band holds it, without negotiating it again.
                let on_its_band = target.appbar.is_some() && target.shown_elsewhere().is_none();
                crate::presence::reseat(hwnd, target.window, !on_its_band);
                if on_its_band && !crate::native::glue_to_band(hwnd) {
                    crate::presence::reseat(hwnd, target.window, true);
                }
            }
        }
    }
    SEATED.with_borrow_mut(|seated| {
        for (surface, wanted) in seated.iter_mut().zip(&wanted) {
            if surface.hwnd.is_some() {
                surface.placed = Some(*wanted);
            }
        }
    });
    keep_docks_above_bars();
    loof_shell_native::glass_log::line(&format!("surfaces reseated without a restart: {steps:?}"));
    // A popup hangs from where its surface was.
    crate::popup::request_close();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: loof_monitor::MonitorBounds = loof_monitor::MonitorBounds {
        x: 0,
        y: 0,
        width: 2_560,
        height: 1_440,
    };
    const OTHER: loof_monitor::MonitorBounds = loof_monitor::MonitorBounds {
        x: 2_560,
        y: 0,
        width: 1_920,
        height: 1_080,
    };

    fn geometry(edge: Edge, thickness: f32, band: Option<f32>) -> Geometry {
        Geometry {
            edge,
            thickness,
            band,
        }
    }

    fn surface(dock: bool, geometry: Geometry) -> Declared {
        Declared {
            dock,
            screen: Some(SCREEN),
            candidate: false,
            shown: geometry,
            reserved: geometry,
            widen: None,
        }
    }

    /// A reserving Bar at the top, a reserving Dock at the bottom, a floating Dock on the left.
    fn desktop() -> Vec<Declared> {
        vec![
            surface(false, geometry(Edge::Top, 34., Some(40.))),
            surface(true, geometry(Edge::Bottom, 110., Some(64.))),
            surface(true, geometry(Edge::Left, 110., None)),
        ]
    }

    fn running(surfaces: &[Declared]) -> Vec<Option<Target>> {
        targets(surfaces).into_iter().map(Some).collect()
    }

    #[test]
    fn reads_the_geometry_the_core_declares() {
        let declared = serde_json::json!({
            "edge": "left", "thickness": 72.0, "reserved": 80.0, "reserves_space": true,
        });
        assert_eq!(
            Geometry::parse(&declared, true),
            None,
            "a Bar never rests against a side"
        );
        assert_eq!(
            Geometry::parse(&declared, false),
            Some(geometry(Edge::Left, 72., Some(80.)))
        );
        let floating = serde_json::json!({
            "edge": "bottom", "thickness": 44.0, "reserved": 0.0, "reserves_space": false,
        });
        assert_eq!(
            Geometry::parse(&floating, true),
            Some(geometry(Edge::Bottom, 44., None))
        );
        // A declaration without a geometry says nothing of it.
        assert_eq!(
            Geometry::parse(&serde_json::json!({ "edge": "top" }), false),
            None
        );
    }

    #[test]
    fn a_dock_pairs_with_the_bar_of_its_edge_on_its_screen() {
        let surfaces = [
            (false, Some(SCREEN), Edge::Top),
            (true, Some(SCREEN), Edge::Top),
            (true, Some(SCREEN), Edge::Bottom),
            (true, Some(OTHER), Edge::Top),
            (false, Some(OTHER), Edge::Bottom),
            // An absent screen pairs with nothing, not even another absent one.
            (true, None, Edge::Left),
            (false, None, Edge::Left),
        ];
        assert_eq!(shared_edges(&surfaces), [(1, 0)]);
        // Two Docks on the edge of a Bar both stand above it; two Bars are both under the Dock.
        let crowded = [
            (true, Some(SCREEN), Edge::Top),
            (false, Some(SCREEN), Edge::Top),
            (true, Some(SCREEN), Edge::Top),
            (false, Some(SCREEN), Edge::Top),
        ];
        assert_eq!(shared_edges(&crowded), [(0, 1), (0, 3), (2, 1), (2, 3)]);
    }

    #[test]
    fn a_preview_makes_its_band_wait_and_a_save_or_a_discard_takes_the_running_one() {
        let running = geometry(Edge::Bottom, 40., Some(40.));
        let wider = geometry(Edge::Bottom, 40., Some(64.));
        // In a preview: the band reserved stays, the one it asks for waits.
        assert_eq!(
            band_of(Some(running), Some(wider), running),
            (running, Some(wider))
        );
        // Once taken, the same preview asks for nothing more.
        assert_eq!(band_of(Some(running), Some(wider), wider), (wider, None));
        // Saved before the wait is over: taken at once.
        assert_eq!(band_of(Some(wider), Some(wider), running), (wider, None));
        // Discarded: back to the running band at once. Saved: the running band is the new one.
        assert_eq!(band_of(Some(running), None, wider), (running, None));
        assert_eq!(band_of(Some(wider), None, wider), (wider, None));
        // A declaration without a geometry changes nothing.
        assert_eq!(band_of(None, None, running), (running, None));
    }

    #[test]
    fn a_dock_and_a_bar_of_one_edge_reserve_the_widest_band_alone() {
        let mut surfaces = desktop();
        // The Dock joins the top Bar and reserves 64 where the Bar reserves 40.
        surfaces[2].shown.edge = Edge::Top;
        surfaces[2].reserved.edge = Edge::Top;
        surfaces[2].reserved.band = Some(64.);
        let wanted = targets(&surfaces);
        assert_eq!(
            wanted[0].appbar, None,
            "the Bar leaves the band to the Dock"
        );
        assert_eq!(wanted[2].appbar.map(|(_, band)| band), Some(64.));
        assert_eq!(
            wanted[0].window.edge,
            Edge::Top,
            "and stays against the edge"
        );
        // A narrower Dock: the Bar holds the edge. Equal bands: the first declared.
        surfaces[2].reserved.band = Some(30.);
        let wanted = targets(&surfaces);
        assert_eq!(wanted[0].appbar.map(|(_, band)| band), Some(40.));
        assert_eq!(wanted[2].appbar, None);
        surfaces[2].reserved.band = Some(40.);
        let wanted = targets(&surfaces);
        assert!(wanted[0].appbar.is_some() && wanted[2].appbar.is_none());
        // On another screen each keeps its own.
        surfaces[2].screen = Some(OTHER);
        assert!(
            targets(&surfaces)
                .iter()
                .filter(|target| target.appbar.is_some())
                .count()
                >= 2
        );
        // A lateral surface stops at the widest band of the edge, not at their sum.
        let geometry = |edge, band| Geometry {
            edge,
            thickness: 40.,
            band,
        };
        let lateral = geometry(Edge::Left, None);
        let others = [
            geometry(Edge::Top, Some(40.)),
            geometry(Edge::Top, Some(64.)),
        ];
        assert_eq!(insets(&lateral, others.iter()), (64., 0.));
    }

    #[test]
    fn a_lateral_window_stops_at_the_bands_of_its_screen() {
        let mut surfaces = desktop();
        surfaces[2].shown.edge = Edge::Left;
        let wanted = targets(&surfaces);
        assert_eq!(wanted[2].window.insets, (40., 64.));
        assert_eq!(
            wanted[2].window.thickness,
            110. + crate::surface::DOCK_HEADROOM
        );
        assert_eq!(wanted[2].appbar, None, "it floats");
        assert_eq!(wanted[0].window.insets, (0., 0.));
        assert_eq!(wanted[0].appbar.map(|(_, band)| band), Some(40.));
        // A surface of another screen bounds nothing.
        surfaces[1].screen = Some(OTHER);
        assert_eq!(targets(&surfaces)[2].window.insets, (40., 0.));
    }

    #[test]
    fn a_preview_moves_the_windows_and_leaves_every_band() {
        let mut surfaces = desktop();
        let placed = running(&surfaces);
        // The Bar's thickness is being previewed: the Bar grows, the lateral Dock stops lower.
        surfaces[0].shown = geometry(Edge::Top, 60., Some(60.));
        let wanted = targets(&surfaces);
        assert_eq!(steps(&placed, &wanted), [Step::Place(0), Step::Place(2)]);
        assert_eq!(wanted[0].window.thickness, 60.);
        assert_eq!(wanted[2].window.insets, (60., 64.));
        assert_eq!(
            wanted[0].appbar,
            placed[0].unwrap().appbar,
            "the band stays"
        );
        assert_eq!(wanted[0].shown_elsewhere(), Some(wanted[0].window));
        // Discarded: everything goes back, the windows to their bands.
        let previewed: Vec<_> = wanted.into_iter().map(Some).collect();
        surfaces[0].shown = surfaces[0].reserved;
        let back = targets(&surfaces);
        assert_eq!(steps(&previewed, &back), [Step::Place(0), Step::Place(2)]);
        assert_eq!(back[0].shown_elsewhere(), None);
    }

    #[test]
    fn a_save_renegotiates_the_top_and_bottom_bands_before_the_lateral_ones() {
        let mut surfaces = desktop();
        // Saved: the lateral Dock reserves, the bottom Dock moves to the right and gives up its
        // band, the Bar goes to the bottom. Declared in an order the negotiation does not follow.
        surfaces.swap(0, 2);
        let placed = running(&surfaces);
        surfaces[0].shown = geometry(Edge::Left, 110., Some(64.));
        surfaces[1].shown = geometry(Edge::Right, 110., None);
        surfaces[2].shown = geometry(Edge::Bottom, 34., Some(40.));
        for surface in &mut surfaces {
            surface.reserved = surface.shown;
        }
        let wanted = targets(&surfaces);
        assert_eq!(
            steps(&placed, &wanted),
            [
                Step::Release(1),
                Step::Reserve(2),
                Step::Reserve(0),
                Step::Place(0),
                Step::Place(1),
                Step::Place(2),
            ]
        );
        // The lateral band stops at the Bar's, which is at the bottom now.
        assert_eq!(wanted[0].appbar.unwrap().0.insets, (0., 40.));
        assert!(
            wanted
                .iter()
                .all(|target| target.shown_elsewhere().is_none())
        );
    }

    #[test]
    fn a_save_that_the_preview_already_shows_only_renegotiates() {
        let mut surfaces = desktop();
        surfaces[1].shown = geometry(Edge::Bottom, 90., Some(90.));
        let previewed: Vec<_> = targets(&surfaces).into_iter().map(Some).collect();
        surfaces[1].reserved = surfaces[1].shown;
        let saved = targets(&surfaces);
        assert_eq!(
            steps(&previewed, &saved),
            [Step::Reserve(1), Step::Place(1)],
            "the window, already there, is glued to its new band"
        );
        assert_eq!(saved[1].shown_elsewhere(), None);
    }

    /// A Save that makes the Bar thinner while the plate shrinks: the window holds the larger
    /// end, the band is final at once.
    #[test]
    fn a_shrink_holds_the_window_and_gives_the_band_its_final_value_at_once() {
        let mut surfaces = desktop();
        let placed = running(&surfaces);
        surfaces[0].shown = geometry(Edge::Top, 30., Some(30.));
        surfaces[0].reserved = surfaces[0].shown;
        surfaces[0].widen = Some(34.);
        let wanted = targets(&surfaces);
        assert_eq!(wanted[0].window.thickness, 34., "the larger end");
        let (seat, band) = wanted[0].appbar.expect("it reserves");
        assert_eq!((seat.thickness, band), (30., 30.), "the band is final");
        assert_eq!(wanted[0].shown_elsewhere(), Some(wanted[0].window));
        assert_eq!(
            steps(&placed, &wanted),
            [Step::Reserve(0), Step::Place(0), Step::Place(2)],
            "one negotiation of the band"
        );
        // The change is over: the same surfaces, the hold gone. The band is not touched again, the
        // window glues back to it.
        let held: Vec<_> = wanted.into_iter().map(Some).collect();
        surfaces[0].widen = None;
        let back = targets(&surfaces);
        assert_eq!(back[0].window.thickness, 30.);
        assert_eq!(back[0].shown_elsewhere(), None);
        assert_eq!(steps(&held, &back), [Step::Place(0)]);
    }

    #[test]
    fn a_grow_holds_the_larger_end_which_is_the_final_one() {
        let mut surfaces = desktop();
        let placed = running(&surfaces);
        surfaces[0].shown = geometry(Edge::Top, 44., Some(44.));
        surfaces[0].reserved = surfaces[0].shown;
        surfaces[0].widen = Some(44.);
        let wanted = targets(&surfaces);
        assert_eq!(wanted[0].window.thickness, 44.);
        assert_eq!(wanted[0].appbar.map(|(_, band)| band), Some(44.));
        assert_eq!(wanted[0].shown_elsewhere(), None, "nothing to give back");
        assert_eq!(steps(&placed, &wanted)[0], Step::Reserve(0));
    }

    #[test]
    fn a_hold_during_a_preview_moves_the_window_and_leaves_the_band() {
        let mut surfaces = desktop();
        let placed = running(&surfaces);
        surfaces[0].shown = geometry(Edge::Top, 30., Some(40.));
        surfaces[0].widen = Some(34.);
        let wanted = targets(&surfaces);
        assert_eq!(
            wanted[0].appbar,
            placed[0].unwrap().appbar,
            "the band stays"
        );
        assert!(!steps(&placed, &wanted).contains(&Step::Reserve(0)));
    }

    #[test]
    fn a_hold_widens_the_window_of_a_dock_by_its_thickness_only() {
        let mut surfaces = desktop();
        surfaces[1].shown = geometry(Edge::Bottom, 100., Some(64.));
        surfaces[1].widen = Some(110.);
        let wanted = targets(&surfaces);
        assert_eq!(
            wanted[1].window.thickness,
            110. + crate::surface::DOCK_HEADROOM
        );
        // The held larger end never narrows a window.
        surfaces[1].widen = Some(60.);
        assert_eq!(
            targets(&surfaces)[1].window.thickness,
            100. + crate::surface::DOCK_HEADROOM
        );
    }

    #[test]
    fn a_candidate_session_reserves_nothing() {
        let mut surfaces = desktop();
        for surface in &mut surfaces {
            surface.candidate = true;
        }
        let placed = running(&surfaces);
        assert!(placed.iter().all(|target| target.unwrap().appbar.is_none()));
        surfaces[1].shown = geometry(Edge::Right, 80., Some(80.));
        surfaces[1].reserved = surfaces[1].shown;
        assert_eq!(
            steps(&placed, &targets(&surfaces)),
            [Step::Place(1), Step::Place(2)]
        );
    }

    #[test]
    fn bands_are_negotiated_screen_by_screen_top_and_bottom_before_lateral() {
        const A: isize = 100;
        const B: isize = 200;
        let bands = [
            (1, A, Edge::Left),
            (2, B, Edge::Right),
            (3, A, Edge::Bottom),
            (4, B, Edge::Top),
            (5, A, Edge::Top),
            (6, A, Edge::Right),
        ];
        assert_eq!(band_order(&bands), [3, 5, 1, 6, 4, 2]);
        assert!(band_order(&[]).is_empty());
    }

    #[test]
    fn a_window_not_open_yet_is_left_alone() {
        let mut surfaces = desktop();
        let mut placed = running(&surfaces);
        placed[1] = None;
        surfaces[1].shown = geometry(Edge::Top, 90., None);
        surfaces[1].reserved = surfaces[1].shown;
        // It is seated once open; the lateral Dock, which it no longer bounds, moves now.
        assert_eq!(steps(&placed, &targets(&surfaces)), [Step::Place(2)]);
        assert!(steps(&running(&desktop()), &targets(&desktop())).is_empty());
    }
}
