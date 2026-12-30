//! Entrance of the Bars and the Docks: no surface shows before its content is painted, and
//! the surfaces of the shell come in together, plate then items, with the "Cascade" of
//! [`loof_style::entrance`].
//!
//! Each surface opens cloaked (`DWMWA_CLOAK`) and goes through its [`Gate`]: once its content is
//! ready, one frame is painted at rest while still cloaked (texts, images and layout are warm),
//! then the surface reports to the [`Conductor`]. When every expected surface is warm, or after
//! [`WAIT`], the conductor picks one start shared by all of them. Each surface then draws its pose at
//! that start (nothing shows yet), uncloaks on the next frame and lets the clock run. A surface that
//! gets warm after the shared start plays its own entrance alone.
//!
//! The poses come from a [`Play`]: a clock, a direction, the number of items and the travel of the
//! plate.
//!
//! The work area changes before the start, in one pass: the bands of the surfaces are
//! only declared while they warm. Once all are warm the host tells the core `shell.ready`; the core
//! handles the taskbar and answers `enter`, on which the host reserves every band at once
//! ([`crate::native::reserve_all`]) and lets the conductor choose the start [`BAND_SETTLE`] later.
//! Without an answer within [`ENTER_FALLBACK`] (an older or busy core), the host reserves on its
//! own; past [`RESERVE_DEADLINE`] it reserves whatever happened. With no band to reserve (a
//! candidate session, floating surfaces), the start is chosen at once.
//!
//! The exit replays the entrance backwards when the core stops or relaunches its host: every shown
//! surface leaves from one start ([`Departure`]), each is cloaked once the longest exit is over,
//! and the host answers `shell.left` once. A surface that cannot be seen moving ([`exit_of`])
//! is cloaked at once.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{IntoElement, ParentElement, Styled, div};
use loof_style::entrance::{self as cascade, Direction, ItemKind, ItemPose, PlatePose};

/// Travel of a Bar's plate: the mockup's 40 px, half of which is covered.
pub(crate) const BAR_TRAVEL: f32 = 40.;
/// Travel of a Dock's plate: the mockup's 80 px, half of which is covered.
pub(crate) const DOCK_TRAVEL: f32 = 80.;
/// Longest wait for every surface to get warm: past it, the warm ones start and the others come
/// in alone when they are ready.
pub(crate) const WAIT: Duration = Duration::from_millis(2500);
/// Room between the choice of the start and the start itself: each surface draws its first pose and
/// uncloaks within it, so that none starts a frame late.
pub(crate) const LEAD: Duration = Duration::from_millis(34);
/// A surface whose content never gets ready (a core that does not answer) still shows past this.
pub(crate) const FAILSAFE: Duration = Duration::from_secs(5);
/// Past the failsafe, how long a surface may still stay cloaked before it is uncloaked outside
/// any frame ([`Entrance::force_open`]).
pub(crate) const LAST_RESORT: Duration = Duration::from_millis(1500);
/// The bands stay empty this long before the surfaces enter (the mockup's pause).
pub(crate) const BAND_SETTLE: Duration =
    Duration::from_millis(loof_style::entrance::BAND_SETTLE_MS as u64);
/// Past this delay after `shell.ready` without `enter` (an older core, a busy one), the host
/// reserves its bands and enters on its own.
pub(crate) const ENTER_FALLBACK: Duration = Duration::from_secs(4);
/// Past this delay after the host's start, its bands are reserved whatever happened: a surface
/// that never painted, a core that never answered.
pub(crate) const RESERVE_DEADLINE: Duration = Duration::from_secs(10);
/// The longest entrance whatever its item count: the stagger is spread over a fixed window, so
/// [`cascade::total_ms`] never goes past it.
pub(crate) const LONGEST_PLAY: Duration = Duration::from_millis(
    (loof_style::entrance::FIRST_MS
        + loof_style::entrance::STAGGER_WINDOW_MS
        + loof_style::entrance::ITEM_MS) as u64,
);
/// The shell's notifications to the appbars are only noted ([`crate::native::end_quiet`]) from the
/// reservation of the bands until the entrance is over, and at most this long: the settle, then
/// the longest wait for the surfaces to be warm ([`WAIT`]), the lead and the longest play. Past it
/// a stuck entrance cannot keep the bands from being renegotiated.
pub(crate) const QUIET_CAP: Duration = Duration::from_millis(
    loof_style::entrance::BAND_SETTLE_MS as u64
        + WAIT.as_millis() as u64
        + LEAD.as_millis() as u64
        + LONGEST_PLAY.as_millis() as u64,
);

/// Milliseconds from `start` to `now`, negative before the start.
fn elapsed_ms(start: Instant, now: Instant) -> f32 {
    match now.checked_duration_since(start) {
        Some(elapsed) => elapsed.as_secs_f32() * 1000.,
        None => -(start.duration_since(now).as_secs_f32() * 1000.),
    }
}

/// The clock of a play: when it starts, which way, and whether it moves at all (reduced motion, or
/// a surface under a full-screen application: the final state at once).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clock {
    start: Instant,
    direction: Direction,
    still: bool,
}

impl Clock {
    pub(crate) fn enter(start: Instant, still: bool) -> Self {
        Self {
            start,
            direction: Direction::Enter,
            still,
        }
    }

    pub(crate) fn leave(start: Instant, still: bool) -> Self {
        Self {
            start,
            direction: Direction::Leave,
            still,
        }
    }
}

/// What a Surface hands its Bar or Dock for the frame it draws.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Scene {
    /// The window is still cloaked: its material stays cloaked too.
    pub(crate) cloaked: bool,
    /// The clock of the play, once the surface has a start; at rest without one.
    pub(crate) clock: Option<Clock>,
}

impl Scene {
    /// The play of a surface of `items` items whose plate travels `travel` pixels.
    pub(crate) fn play(&self, items: usize, travel: f32) -> Play {
        Play {
            clock: self.clock,
            items,
            travel,
        }
    }
}

/// Where a play stands at an instant.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Moment {
    /// Shown, at rest: no play, a still one, or an entrance that is over.
    Rest,
    /// At local time `u` of the Cascade.
    At(f32),
    /// Gone: an exit that is over.
    Gone,
}

/// The poses of a surface's plate and items for a given instant; at rest by default.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Play {
    clock: Option<Clock>,
    items: usize,
    travel: f32,
}

impl Play {
    fn moment(&self, now: Instant) -> Moment {
        let Some(clock) = self.clock else {
            return Moment::Rest;
        };
        let elapsed = elapsed_ms(clock.start, now);
        match clock.direction {
            Direction::Enter if clock.still || elapsed >= cascade::total_ms(self.items) => {
                Moment::Rest
            }
            Direction::Leave if clock.still => Moment::Gone,
            direction => match cascade::local_ms(elapsed, direction, self.items) {
                Some(u) => Moment::At(u),
                None => Moment::Gone,
            },
        }
    }

    /// Whether the play still moves at `now`, so that the surface asks for the next frame.
    pub(crate) fn running(&self, now: Instant) -> bool {
        self.clock.is_some_and(|clock| !clock.still) && matches!(self.moment(now), Moment::At(_))
    }

    pub(crate) fn plate(&self, now: Instant) -> PlatePose {
        match self.moment(now) {
            Moment::Rest => PlatePose::REST,
            Moment::Gone => PlatePose::HIDDEN,
            Moment::At(u) => cascade::plate(u, self.travel),
        }
    }

    /// Pose of item `index`, counted in visual order across the whole surface.
    pub(crate) fn item(&self, now: Instant, index: usize, kind: ItemKind) -> ItemPose {
        match self.moment(now) {
            Moment::Rest => ItemPose::REST,
            Moment::Gone => ItemPose::HIDDEN,
            Moment::At(u) => {
                let direction = self.clock.map_or(Direction::Enter, |clock| clock.direction);
                cascade::item(u, index, self.items, kind, direction)
            }
        }
    }
}

/// `element` in `pose`: faded, scaled about its centre and lowered by its rise. At rest it is
/// returned as it is, so that nothing is added to the layout once the entrance is over; while it
/// plays, a wrapper carries the opacity (GPUI fades a subtree through a styled element only).
/// `fixed`: the element must not shrink in its row (an item of the Dock).
pub(crate) fn posed(element: gpui::AnyElement, pose: ItemPose, fixed: bool) -> gpui::AnyElement {
    if pose == ItemPose::REST {
        return element;
    }
    div()
        .flex()
        .when(fixed, |wrapper| wrapper.flex_none())
        .opacity(pose.opacity)
        .child(crate::dock::Transformed::around(
            element,
            pose.scale,
            (0.5, 0.5),
            (0., pose.rise),
        ))
        .into_any_element()
}

/// Where a surface stands on its way to the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    /// Cloaked, its content not ready yet.
    Warming,
    /// Its content painted once at rest, cloaked: it reports warm after that frame.
    Painted,
    /// Reported warm: it waits for its start.
    Warm,
    /// Its pose at the start is drawn: it uncloaks on the next frame.
    Primed,
    /// Uncloaked.
    Open,
    /// The shell is going: cloaked for good, whatever it was.
    Left,
}

/// What a frame of the surface has to do besides drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Nothing,
    /// Report warm once this frame is presented ([`Entrance::warmed`]).
    Report,
    /// Uncloak once this frame is presented ([`Entrance::opened`]).
    Uncloak,
}

/// The entrance of one surface.
#[derive(Debug)]
pub(crate) struct Entrance {
    name: String,
    gate: Gate,
    opened: Instant,
    clock: Option<Clock>,
}

impl Entrance {
    /// A surface opening now in window `hwnd`: the conductor waits for it while it is visible.
    pub(crate) fn new(name: &str, hwnd: Option<isize>) -> Self {
        CONDUCTOR.with(|conductor| conductor.borrow_mut().expect(name, hwnd, Instant::now()));
        Self::waiting(name, Instant::now())
    }

    fn waiting(name: &str, opened: Instant) -> Self {
        Self {
            name: name.to_owned(),
            gate: Gate::Warming,
            opened,
            clock: None,
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    #[cfg(test)]
    fn gate(&self) -> Gate {
        self.gate
    }

    /// The frame drawn now: `ready` when the content is there, `still` when nothing may move,
    /// `start` the start the conductor gives this surface, if any yet.
    pub(crate) fn step(
        &mut self,
        ready: bool,
        still: bool,
        now: Instant,
        start: Option<Instant>,
    ) -> Step {
        match self.gate {
            Gate::Warming if ready || now.saturating_duration_since(self.opened) >= FAILSAFE => {
                self.gate = Gate::Painted;
                Step::Report
            }
            Gate::Warm => match start {
                Some(start) => {
                    self.clock = Some(Clock::enter(start, still));
                    self.gate = Gate::Primed;
                    Step::Uncloak
                }
                None => Step::Nothing,
            },
            _ => Step::Nothing,
        }
    }

    /// The painted frame was presented: the surface is warm.
    pub(crate) fn warmed(&mut self) -> bool {
        let warmed = self.gate == Gate::Painted;
        if warmed {
            self.gate = Gate::Warm;
        }
        warmed
    }

    /// The pose at the start was presented: the window uncloaks.
    pub(crate) fn opened(&mut self) -> bool {
        let opened = self.gate == Gate::Primed;
        if opened {
            self.gate = Gate::Open;
        }
        opened
    }

    /// The last resort: a surface still cloaked long after the failsafe (no frame was drawn for
    /// it) shows at rest at once, without an entrance. An invisible shell is the one outcome this
    /// gate must never have.
    pub(crate) fn force_open(&mut self, now: Instant) -> bool {
        if matches!(self.gate, Gate::Open | Gate::Left) {
            return false;
        }
        self.gate = Gate::Open;
        self.clock = Some(Clock::enter(now, true));
        true
    }

    pub(crate) fn scene(&self) -> Scene {
        Scene {
            cloaked: self.gate != Gate::Open,
            clock: self.clock,
        }
    }

    /// Whether the surface is on screen: uncloaked, not gone.
    pub(crate) fn is_open(&self) -> bool {
        self.gate == Gate::Open
    }

    /// The surface starts its exit at `start`: it stays uncloaked while it plays.
    pub(crate) fn leave(&mut self, start: Instant) {
        if self.gate == Gate::Open {
            self.clock = Some(Clock::leave(start, false));
        }
    }

    /// The surface is gone: cloaked from now on, drawn hidden, it never opens again.
    pub(crate) fn close(&mut self) {
        self.gate = Gate::Left;
        if !matches!(self.clock, Some(clock) if clock.direction == Direction::Leave) {
            self.clock = Some(Clock::leave(Instant::now(), true));
        }
    }
}

/// How a surface leaves the screen when the shell goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exit {
    /// Its entrance backwards, then cloaked.
    Play,
    /// Cloaked at once: nothing would be seen moving.
    Cloak,
    /// Never entered: it stays cloaked.
    Stay,
}

/// The exit of a surface: `cloaked` when it never entered, `still` under reduced motion or a
/// full-screen application, `retracted` for a Dock its auto-hide has put away, `shown` when its
/// window is visible at all (`presence` hides the window of an absent screen).
pub(crate) fn exit_of(cloaked: bool, still: bool, retracted: bool, shown: bool) -> Exit {
    if cloaked {
        Exit::Stay
    } else if still || retracted || !shown {
        Exit::Cloak
    } else {
        Exit::Play
    }
}

/// Past the end of the longest exit, room for its last frame to be presented before the cloak.
pub(crate) const LAST_FRAME: Duration = Duration::from_millis(20);

/// When the surfaces that play, with these numbers of items, have all left from `start`. `None`
/// when none plays: the cloak and the answer come at once.
pub(crate) fn exit_end(start: Instant, plays: &[usize]) -> Option<Instant> {
    let longest = plays
        .iter()
        .map(|&items| cascade::exit_ms(items))
        .fold(None, |longest: Option<f32>, ms| {
            Some(longest.map_or(ms, |longest| longest.max(ms)))
        })?;
    Some(start + Duration::from_secs_f32(longest.max(0.) / 1000.) + LAST_FRAME)
}

/// The shell's exit on the host side: started once, answered once.
#[derive(Debug, Default)]
pub(crate) struct Departure {
    started: bool,
    answered: bool,
}

impl Departure {
    /// The core asks the surfaces to leave: `false` when they already are.
    pub(crate) fn begin(&mut self) -> bool {
        !std::mem::replace(&mut self.started, true)
    }

    /// Every exit is over: `true` the first time only, when the host answers the core.
    pub(crate) fn finish(&mut self) -> bool {
        self.started && !std::mem::replace(&mut self.answered, true)
    }
}

thread_local! {
    static DEPARTURE: RefCell<Departure> = RefCell::new(Departure::default());
}

/// The core asks the surfaces to leave: `false` when they already are.
pub(crate) fn begin_departure() -> bool {
    DEPARTURE.with_borrow_mut(Departure::begin)
}

/// The shell is going: nothing opens any more.
pub(crate) fn departing() -> bool {
    DEPARTURE.with_borrow(|departure| departure.started)
}

/// Every exit is over: `true` the first time only.
pub(crate) fn finish_departure() -> bool {
    DEPARTURE.with_borrow_mut(Departure::finish)
}

impl Drop for Entrance {
    fn drop(&mut self) {
        // At the end of the thread the conductor may already be gone: nothing is waited for then.
        let _ = CONDUCTOR.try_with(|conductor| conductor.borrow_mut().forget(&self.name));
    }
}

/// Whether the warm surfaces may start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Start,
    /// Not yet: some expected surface is still warming, for at most this long.
    Wait(Duration),
}

/// Every expected surface is warm, or the wait is over.
pub(crate) fn decide(expected: usize, warm: usize, waited: Duration) -> Decision {
    if warm >= expected || waited >= WAIT {
        Decision::Start
    } else {
        Decision::Wait(WAIT - waited)
    }
}

/// What the conductor asks of the host after a surface got warm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wake {
    Nothing,
    /// The shared start is chosen: every surface draws again to read it.
    All,
    /// Check again once this delay is over.
    After(Duration),
    /// The surfaces may start, but the work area is not settled yet: the host says it is ready and
    /// waits for its bands ([`Conductor::settle`]).
    Ready,
}

/// The surfaces of the shell on their way in, for a shared start.
#[derive(Debug, Default)]
struct Conductor {
    /// When the first surface opened: the wait counts from there.
    since: Option<Instant>,
    /// The surfaces opened, with their window.
    expected: Vec<(String, Option<isize>)>,
    warm: Vec<String>,
    /// The start shared by the surfaces warm in time, once chosen.
    shared: Option<Instant>,
    starts: Vec<(String, Instant)>,
    timer: bool,
    /// Every expected surface is warm, or the wait is over: only the work area holds the start.
    ready: bool,
    /// The bands are reserved and settled (or there are none): the start may be chosen.
    settled: bool,
}

impl Conductor {
    fn expect(&mut self, name: &str, hwnd: Option<isize>, now: Instant) {
        self.since.get_or_insert(now);
        self.expected.retain(|(known, _)| known != name);
        self.expected.push((name.to_owned(), hwnd));
    }

    fn forget(&mut self, name: &str) {
        self.expected.retain(|(known, _)| known != name);
        self.warm.retain(|known| known != name);
        self.starts.retain(|(known, _)| known != name);
    }

    /// How many surfaces the start waits for: the warm ones, and those still warming whose window
    /// is shown. A hidden window (its screen is absent, `presence`) is never painted: it comes in
    /// alone when its screen returns.
    fn waited_for(&self, visible: &dyn Fn(isize) -> bool) -> usize {
        self.expected
            .iter()
            .filter(|(name, hwnd)| {
                self.warm.iter().any(|warm| warm == name) || hwnd.is_none_or(visible)
            })
            .count()
    }

    fn start_all(&mut self, now: Instant) {
        let start = now + LEAD;
        self.shared = Some(start);
        for name in &self.warm {
            if !self.starts.iter().any(|(known, _)| known == name) {
                self.starts.push((name.clone(), start));
            }
        }
    }

    fn warm(&mut self, name: &str, now: Instant, visible: &dyn Fn(isize) -> bool) -> Wake {
        if !self.warm.iter().any(|known| known == name) {
            self.warm.push(name.to_owned());
        }
        // Late, or opened after the shell's entrance (a display that comes back): alone.
        if self.shared.is_some() {
            self.starts.retain(|(known, _)| known != name);
            self.starts.push((name.to_owned(), now + LEAD));
            return Wake::Nothing;
        }
        let waited = now.saturating_duration_since(self.since.unwrap_or(now));
        match decide(self.waited_for(visible), self.warm.len(), waited) {
            Decision::Start => self.arrive(now),
            Decision::Wait(_) if self.timer => Wake::Nothing,
            Decision::Wait(left) => {
                self.timer = true;
                Wake::After(left)
            }
        }
    }

    /// The surfaces may start: at once when the work area is settled, else once it is.
    fn arrive(&mut self, now: Instant) -> Wake {
        self.ready = true;
        if self.settled {
            self.start_all(now);
            Wake::All
        } else {
            Wake::Ready
        }
    }

    /// The wait is over: the warm surfaces start without the others.
    fn time_out(&mut self, now: Instant) -> Wake {
        self.timer = false;
        if self.shared.is_some() {
            return Wake::Nothing;
        }
        self.arrive(now)
    }

    /// The bands are reserved and settled, or there are none: the surfaces start now if they
    /// may, else as soon as they may. Whether a start was chosen.
    fn settle(&mut self, now: Instant) -> bool {
        self.settled = true;
        if self.ready && self.shared.is_none() {
            self.start_all(now);
            true
        } else {
            false
        }
    }

    fn start_of(&self, name: &str) -> Option<Instant> {
        self.starts
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, start)| *start)
    }
}

thread_local! {
    static CONDUCTOR: RefCell<Conductor> = RefCell::new(Conductor::default());
}

/// A surface painted its content: once all are warm, every surface draws again and reads its start.
pub(crate) fn warm(name: &str, cx: &mut gpui::App) {
    let wake = CONDUCTOR.with(|conductor| {
        conductor
            .borrow_mut()
            .warm(name, Instant::now(), &crate::native::is_visible)
    });
    wake_up(wake, cx);
}

fn wake_up(wake: Wake, cx: &mut gpui::App) {
    match wake {
        Wake::Nothing => {}
        Wake::All => {
            end_quiet_after_play(cx);
            cx.refresh_windows();
        }
        Wake::Ready => ready(cx),
        Wake::After(delay) => cx
            .spawn(async move |cx| {
                cx.background_executor().timer(delay).await;
                let _ = cx.update(|cx| {
                    let wake =
                        CONDUCTOR.with(|conductor| conductor.borrow_mut().time_out(Instant::now()));
                    wake_up(wake, cx);
                });
            })
            .detach(),
    }
}

/// What the host does once its surfaces may start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ready {
    /// Tell the core `shell.ready` (once).
    say: bool,
    then: Then,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    /// No band to wait for: the surfaces start now.
    Start,
    /// Wait for the core's `enter`, up to [`ENTER_FALLBACK`].
    AwaitEnter,
    /// The bands are already on their way: their settling starts the surfaces.
    Nothing,
}

/// What the host does on `enter`, or when it stops waiting for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reserve {
    /// Reserve every declared band now (once).
    bands: bool,
    /// Let the bands settle, then start the surfaces (once).
    settle: bool,
    /// The bands were reserved before: the stale ones this call names are removed on their own,
    /// since no pass removes them any more.
    late_stale: bool,
}

/// The host's side of the work area at the start: when it says ready, when it reserves.
#[derive(Debug, Default)]
struct Arrival {
    announced: bool,
    reserved: bool,
    settling: bool,
    /// The shell is going: nothing is reserved or started any more.
    stopped: bool,
}

impl Arrival {
    /// The surfaces may start; `pending`, some band waits to be reserved.
    fn ready(&mut self, pending: bool) -> Ready {
        let say = !self.stopped && !std::mem::replace(&mut self.announced, true);
        let then = if self.stopped || self.settling {
            Then::Nothing
        } else if !pending {
            self.settling = true;
            Then::Start
        } else if say {
            Then::AwaitEnter
        } else {
            Then::Nothing
        };
        Ready { say, then }
    }

    /// The core said `enter`, or the host stops waiting for it ([`ENTER_FALLBACK`],
    /// [`RESERVE_DEADLINE`]): the bands are reserved once, then settle once.
    fn reserve(&mut self) -> Reserve {
        if self.stopped {
            return Reserve {
                bands: false,
                settle: false,
                late_stale: false,
            };
        }
        let bands = !std::mem::replace(&mut self.reserved, true);
        Reserve {
            bands,
            settle: !std::mem::replace(&mut self.settling, true),
            late_stale: !bands,
        }
    }

    fn stop(&mut self) {
        self.stopped = true;
    }
}

thread_local! {
    static ARRIVAL: RefCell<Arrival> = RefCell::new(Arrival::default());
    /// The generation of this host, which `shell.ready` names.
    static SESSION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The host's start: its generation for `shell.ready`, and the deadline past which its
/// bands are reserved whatever happened.
pub(crate) fn begin(session: u64, cx: &mut gpui::App) {
    SESSION.set(session);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(RESERVE_DEADLINE).await;
        let _ = cx.update(|cx| reserve(cx, &[], "deadline"));
    })
    .detach();
}

/// Every surface is warm, or the wait is over: the host tells the core, then starts at once with
/// no band to reserve, or waits for `enter`.
fn ready(cx: &mut gpui::App) {
    let pending = crate::native::has_pending_bands();
    let Ready { say, then } = ARRIVAL.with_borrow_mut(|arrival| arrival.ready(pending));
    if say {
        crate::startup_phases::mark("surfaces ready");
        if let Some(link) = crate::popup::untargeted_link() {
            let _ = link.send(crate::core_link::Command::notify(
                loof_ipc::shell::method::READY,
                serde_json::json!({ "session": SESSION.get() }),
            ));
        }
    }
    match then {
        Then::Start => settle(cx),
        Then::AwaitEnter => {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(ENTER_FALLBACK).await;
                let _ = cx.update(|cx| reserve(cx, &[], "no enter from the core"));
            })
            .detach();
        }
        Then::Nothing => {}
    }
}

/// The core handled the taskbar: the bands are reserved now, with the stale ones of a
/// previous host removed first, then the surfaces enter.
pub(crate) fn enter(cx: &mut gpui::App, stale: &[i64]) {
    let stale: Vec<isize> = stale.iter().map(|&key| key as isize).collect();
    reserve(cx, &stale, "enter");
}

/// Reserves every declared band in one pass, once, then lets them settle before the start.
fn reserve(cx: &mut gpui::App, stale: &[isize], why: &str) {
    let Reserve {
        bands,
        settle: then_settle,
        late_stale,
    } = ARRIVAL.with_borrow_mut(Arrival::reserve);
    if late_stale && crate::native::remove_late_stale(stale) > 0 {
        crate::startup_phases::mark(&format!("stale bands removed after the pass ({why})"));
    }
    if bands {
        crate::startup_phases::mark(&format!("bands reserved ({why})"));
        if crate::native::reserve_all(stale) > 0 {
            // Whatever the entrance does, the shell's notifications are heard again by then.
            cx.spawn(async move |cx| {
                cx.background_executor().timer(QUIET_CAP).await;
                let _ = cx.update(|_| crate::native::end_quiet());
            })
            .detach();
        }
    }
    if then_settle {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(BAND_SETTLE).await;
            let _ = cx.update(settle);
        })
        .detach();
    }
}

/// The work area is settled: the surfaces that may start, start.
fn settle(cx: &mut gpui::App) {
    let started = CONDUCTOR.with(|conductor| conductor.borrow_mut().settle(Instant::now()));
    if started {
        end_quiet_after_play(cx);
        cx.refresh_windows();
    }
}

/// The shared start is chosen: once the longest play is over, the shell's notifications noted
/// since the bands were reserved renegotiate them once. With reduced motion nothing plays, so
/// this is a little later than needed, which costs nothing.
fn end_quiet_after_play(cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(LEAD + LONGEST_PLAY).await;
        let _ = cx.update(|_| crate::native::end_quiet());
    })
    .detach();
}

/// The shell is going: nothing is reserved or started any more.
pub(crate) fn stop_arrival() {
    ARRIVAL.with_borrow_mut(Arrival::stop);
}

/// The start of the surface `name`, once chosen.
pub(crate) fn start_of(name: &str) -> Option<Instant> {
    CONDUCTOR.with(|conductor| conductor.borrow().start_of(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn no_entrance_outlasts_the_longest_play_nor_the_quiet_cap() {
        for count in [0, 1, 2, 3, 7, 30, 500] {
            let play = Duration::from_secs_f32(cascade::total_ms(count) / 1000.);
            assert!(play <= LONGEST_PLAY + ms(1), "{count}: {play:?}");
        }
        assert!(BAND_SETTLE + LEAD + LONGEST_PLAY < QUIET_CAP);
        assert!(QUIET_CAP < RESERVE_DEADLINE);
    }

    #[test]
    fn the_surfaces_wait_for_each_other_up_to_the_limit() {
        assert_eq!(decide(2, 1, ms(0)), Decision::Wait(WAIT));
        assert_eq!(decide(2, 1, ms(1000)), Decision::Wait(WAIT - ms(1000)));
        assert_eq!(decide(2, 2, ms(10)), Decision::Start);
        assert_eq!(decide(2, 1, WAIT), Decision::Start);
        assert_eq!(decide(0, 0, ms(0)), Decision::Start);
    }

    /// A conductor expecting `names`, each in a window of its index, its work area settled.
    fn conductor(names: &[&str], t0: Instant) -> Conductor {
        let mut conductor = Conductor::default();
        for (index, name) in names.iter().enumerate() {
            conductor.expect(name, Some(index as isize + 1), t0);
        }
        assert!(!conductor.settle(t0), "nothing to start yet");
        conductor
    }

    const SHOWN: &dyn Fn(isize) -> bool = &|_| true;

    #[test]
    fn the_last_warm_surface_starts_them_all_together() {
        let t0 = Instant::now();
        let mut conductor = conductor(&["bar", "dock"], t0);
        assert_eq!(
            conductor.warm("bar", t0 + ms(100), SHOWN),
            Wake::After(WAIT - ms(100))
        );
        assert_eq!(conductor.start_of("bar"), None);
        assert_eq!(conductor.warm("dock", t0 + ms(200), SHOWN), Wake::All);
        let start = t0 + ms(200) + LEAD;
        assert_eq!(conductor.start_of("bar"), Some(start));
        assert_eq!(conductor.start_of("dock"), Some(start));
        // The timer armed for the Bar finds the start already chosen.
        assert_eq!(conductor.time_out(t0 + WAIT), Wake::Nothing);
        assert_eq!(conductor.start_of("bar"), Some(start));
    }

    #[test]
    fn the_start_waits_for_the_bands_to_settle() {
        let t0 = Instant::now();
        let mut conductor = Conductor::default();
        conductor.expect("bar", Some(1), t0);
        conductor.expect("dock", Some(2), t0);
        assert!(matches!(conductor.warm("bar", t0, SHOWN), Wake::After(_)));
        // All warm, the bands not reserved yet: the host says ready, no start is chosen.
        assert_eq!(conductor.warm("dock", t0 + ms(10), SHOWN), Wake::Ready);
        assert_eq!(conductor.start_of("bar"), None);
        assert_eq!(conductor.time_out(t0 + WAIT), Wake::Ready);
        // The bands are reserved and settled: both start together.
        let settled = t0 + ms(400);
        assert!(conductor.settle(settled));
        assert_eq!(conductor.start_of("bar"), Some(settled + LEAD));
        assert_eq!(conductor.start_of("dock"), Some(settled + LEAD));
        assert!(!conductor.settle(settled + ms(5)), "started once");
    }

    #[test]
    fn bands_settled_before_the_surfaces_are_warm_hold_nothing() {
        let t0 = Instant::now();
        let mut conductor = Conductor::default();
        conductor.expect("bar", Some(1), t0);
        // `enter` came first (the core's timeout): the bands settle before the Bar is painted.
        assert!(!conductor.settle(t0));
        assert_eq!(conductor.warm("bar", t0 + ms(50), SHOWN), Wake::All);
        assert_eq!(conductor.start_of("bar"), Some(t0 + ms(50) + LEAD));
    }

    #[test]
    fn the_host_says_ready_once_and_starts_at_once_without_a_band() {
        // A candidate session, or floating surfaces: nothing to reserve.
        let mut arrival = Arrival::default();
        assert_eq!(
            arrival.ready(false),
            Ready {
                say: true,
                then: Then::Start
            }
        );
        assert_eq!(
            arrival.ready(false),
            Ready {
                say: false,
                then: Then::Nothing
            }
        );
        // The core's `enter` still comes: the gathering ends (stale bands, late declarations),
        // the surfaces already started.
        assert_eq!(
            arrival.reserve(),
            Reserve {
                bands: true,
                settle: false,
                late_stale: false
            }
        );
    }

    #[test]
    fn with_bands_the_host_waits_for_enter_then_reserves_once() {
        let mut arrival = Arrival::default();
        assert_eq!(
            arrival.ready(true),
            Ready {
                say: true,
                then: Then::AwaitEnter
            }
        );
        // A surface late past the wait: no second announcement, no second fallback.
        assert_eq!(
            arrival.ready(true),
            Ready {
                say: false,
                then: Then::Nothing
            }
        );
        assert_eq!(
            arrival.reserve(),
            Reserve {
                bands: true,
                settle: true,
                late_stale: false
            }
        );
        // The fallback and the deadline find it done; they name no stale band, so the late
        // removal has nothing to do.
        assert_eq!(
            arrival.reserve(),
            Reserve {
                bands: false,
                settle: false,
                late_stale: true
            }
        );
    }

    #[test]
    fn without_enter_the_fallback_reserves_and_starts() {
        let mut arrival = Arrival::default();
        assert_eq!(arrival.ready(true).then, Then::AwaitEnter);
        // No `enter` within ENTER_FALLBACK: the timer reserves, exactly as `enter` would.
        assert_eq!(
            arrival.reserve(),
            Reserve {
                bands: true,
                settle: true,
                late_stale: false
            }
        );
        // A late `enter` reserves nothing more, but its stale bands are still removed.
        assert_eq!(
            arrival.reserve(),
            Reserve {
                bands: false,
                settle: false,
                late_stale: true
            }
        );
    }

    #[test]
    fn an_enter_before_the_surfaces_are_warm_reserves_at_once() {
        let mut arrival = Arrival::default();
        assert_eq!(
            arrival.reserve(),
            Reserve {
                bands: true,
                settle: true,
                late_stale: false
            }
        );
        // Warm later: the settling already under way starts them.
        assert_eq!(
            arrival.ready(false),
            Ready {
                say: true,
                then: Then::Nothing
            }
        );
    }

    #[test]
    fn a_going_shell_reserves_and_announces_nothing() {
        let mut arrival = Arrival::default();
        arrival.stop();
        assert_eq!(
            arrival.ready(true),
            Ready {
                say: false,
                then: Then::Nothing
            }
        );
        assert_eq!(
            arrival.reserve(),
            Reserve {
                bands: false,
                settle: false,
                late_stale: false
            }
        );
    }

    #[test]
    fn past_the_wait_the_warm_ones_start_and_a_late_one_comes_alone() {
        let t0 = Instant::now();
        let mut conductor = conductor(&["bar", "dock"], t0);
        assert!(matches!(conductor.warm("bar", t0, SHOWN), Wake::After(_)));
        assert_eq!(conductor.time_out(t0 + WAIT), Wake::All);
        assert_eq!(conductor.start_of("bar"), Some(t0 + WAIT + LEAD));
        assert_eq!(conductor.start_of("dock"), None);
        let late = t0 + ms(4000);
        assert_eq!(conductor.warm("dock", late, SHOWN), Wake::Nothing);
        assert_eq!(conductor.start_of("dock"), Some(late + LEAD));
    }

    #[test]
    fn a_hidden_window_is_not_waited_for() {
        let t0 = Instant::now();
        let mut conductor = conductor(&["bar", "dock"], t0);
        // The Dock's screen is absent: `presence` hid its window (the second one).
        let hidden_dock: &dyn Fn(isize) -> bool = &|hwnd| hwnd != 2;
        assert_eq!(conductor.warm("bar", t0, hidden_dock), Wake::All);
        assert_eq!(conductor.start_of("bar"), Some(t0 + LEAD));
    }

    #[test]
    fn a_single_timer_is_armed_while_waiting() {
        let t0 = Instant::now();
        let mut conductor = conductor(&["a", "b", "c"], t0);
        assert!(matches!(conductor.warm("a", t0, SHOWN), Wake::After(_)));
        assert_eq!(conductor.warm("b", t0 + ms(10), SHOWN), Wake::Nothing);
    }

    #[test]
    fn a_forgotten_surface_is_no_longer_waited_for() {
        let t0 = Instant::now();
        let mut conductor = conductor(&["bar", "dock"], t0);
        conductor.forget("dock");
        assert_eq!(conductor.warm("bar", t0, SHOWN), Wake::All);
    }

    #[test]
    fn the_gate_paints_reports_primes_then_opens() {
        let t0 = Instant::now();
        let mut entrance = Entrance::waiting("bar", t0);
        assert_eq!(entrance.step(false, false, t0, None), Step::Nothing);
        assert!(entrance.scene().cloaked);
        assert_eq!(entrance.step(true, false, t0, None), Step::Report);
        assert_eq!(entrance.gate(), Gate::Painted);
        // The painted frame is at rest, still cloaked.
        assert_eq!(entrance.scene().clock, None);
        assert!(!entrance.opened());
        assert!(entrance.warmed());
        assert_eq!(entrance.step(true, false, t0, None), Step::Nothing);
        let start = t0 + LEAD;
        assert_eq!(entrance.step(true, false, t0, Some(start)), Step::Uncloak);
        assert!(entrance.scene().cloaked);
        assert_eq!(entrance.scene().clock, Some(Clock::enter(start, false)));
        assert!(entrance.opened());
        assert!(!entrance.scene().cloaked);
        assert_eq!(entrance.step(true, false, t0, Some(start)), Step::Nothing);
    }

    #[test]
    fn a_surface_whose_content_never_comes_still_shows() {
        let t0 = Instant::now();
        let mut entrance = Entrance::waiting("dock", t0);
        assert_eq!(
            entrance.step(false, false, t0 + ms(4999), None),
            Step::Nothing
        );
        assert_eq!(
            entrance.step(false, false, t0 + FAILSAFE, None),
            Step::Report
        );
    }

    #[test]
    fn the_pose_at_the_start_hides_everything() {
        let t0 = Instant::now();
        let scene = Scene {
            cloaked: true,
            clock: Some(Clock::enter(t0 + LEAD, false)),
        };
        let play = scene.play(5, DOCK_TRAVEL);
        assert_eq!(play.plate(t0).opacity, 0.);
        assert_eq!(play.item(t0, 0, ItemKind::Icon).opacity, 0.);
        assert!(play.running(t0));
    }

    #[test]
    fn an_entrance_is_at_rest_exactly_once_over_and_stops_asking_for_frames() {
        let t0 = Instant::now();
        let play = Scene {
            cloaked: false,
            clock: Some(Clock::enter(t0, false)),
        }
        .play(7, BAR_TRAVEL);
        let middle = t0 + ms(300);
        assert!(play.running(middle));
        assert!(play.plate(middle).opacity > 0.);
        let over = t0 + ms(cascade::total_ms(7) as u64);
        assert!(!play.running(over));
        assert_eq!(play.plate(over), PlatePose::REST);
        for index in 0..7 {
            assert_eq!(play.item(over, index, ItemKind::Icon), ItemPose::REST);
            assert_eq!(play.item(over, index, ItemKind::Text), ItemPose::REST);
        }
    }

    #[test]
    fn a_still_entrance_is_at_rest_at_once() {
        let t0 = Instant::now();
        let play = Scene {
            cloaked: false,
            clock: Some(Clock::enter(t0, true)),
        }
        .play(7, BAR_TRAVEL);
        assert!(!play.running(t0));
        assert_eq!(play.plate(t0), PlatePose::REST);
        assert_eq!(play.item(t0, 3, ItemKind::Icon), ItemPose::REST);
    }

    #[test]
    fn without_a_clock_everything_is_at_rest() {
        let play = Scene::default().play(3, DOCK_TRAVEL);
        let now = Instant::now();
        assert!(!play.running(now));
        assert_eq!(play.plate(now), PlatePose::REST);
        assert_eq!(play.item(now, 0, ItemKind::Text), ItemPose::REST);
    }

    #[test]
    fn a_leaving_play_ends_hidden() {
        let t0 = Instant::now();
        let play = Play {
            clock: Some(Clock {
                start: t0,
                direction: Direction::Leave,
                still: false,
            }),
            items: 4,
            travel: DOCK_TRAVEL,
        };
        // Not started: fully shown.
        let shown = play.plate(t0 - ms(5));
        assert!(shown.opacity > 0.999 && shown.offset.abs() < 1e-3);
        let gone = t0 + ms(cascade::exit_ms(4) as u64 + 1);
        assert_eq!(play.plate(gone), PlatePose::HIDDEN);
        assert!(!play.running(gone));
    }

    #[test]
    fn a_surface_plays_its_exit_only_when_it_can_be_seen_moving() {
        assert_eq!(exit_of(false, false, false, true), Exit::Play);
        // Reduced motion, or a full-screen application over it.
        assert_eq!(exit_of(false, true, false, true), Exit::Cloak);
        // A Dock its auto-hide has put away has nothing to play.
        assert_eq!(exit_of(false, false, true, true), Exit::Cloak);
        // Its screen is absent: `presence` hid the window.
        assert_eq!(exit_of(false, false, false, false), Exit::Cloak);
        // Never entered: it stays cloaked, whatever else holds.
        assert_eq!(exit_of(true, false, false, true), Exit::Stay);
        assert_eq!(exit_of(true, true, true, false), Exit::Stay);
    }

    #[test]
    fn the_host_answers_once_when_every_exit_is_over() {
        let mut departure = Departure::default();
        // Nothing to answer before the core asked.
        assert!(!departure.finish());
        assert!(departure.begin());
        assert!(!departure.begin(), "a second leave is ignored");
        assert!(departure.finish());
        assert!(!departure.finish(), "answered once");
    }

    #[test]
    fn the_exits_end_with_the_longest_one() {
        let t0 = Instant::now();
        assert_eq!(exit_end(t0, &[]), None);
        let end = exit_end(t0, &[3, 20, 7]).unwrap();
        let longest = cascade::exit_ms(20).max(cascade::exit_ms(3));
        let expected = t0 + Duration::from_secs_f32(longest / 1000.) + LAST_FRAME;
        assert!(end.max(expected) - end.min(expected) < ms(1));
        // Every surface that plays is gone by then.
        for items in [3, 20, 7] {
            let play = Play {
                clock: Some(Clock::leave(t0, false)),
                items,
                travel: DOCK_TRAVEL,
            };
            assert_eq!(play.plate(end), PlatePose::HIDDEN, "{items} items");
            assert!(!play.running(end));
        }
    }

    #[test]
    fn an_open_surface_leaves_then_stays_cloaked() {
        let t0 = Instant::now();
        let mut entrance = Entrance::waiting("dock", t0);
        entrance.force_open(t0);
        assert!(entrance.is_open());
        let start = t0 + LEAD;
        entrance.leave(start);
        // Uncloaked while it plays, fully shown until its start.
        assert!(!entrance.scene().cloaked);
        let play = entrance.scene().play(5, DOCK_TRAVEL);
        assert!(play.plate(t0).opacity > 0.999);
        assert!(play.running(start + ms(10)));
        entrance.close();
        assert!(entrance.scene().cloaked);
        assert!(!entrance.is_open());
        assert!(!entrance.force_open(t0 + ms(5000)));
    }

    #[test]
    fn a_surface_still_warming_when_the_shell_goes_never_opens() {
        let t0 = Instant::now();
        let mut entrance = Entrance::waiting("bar", t0);
        assert_eq!(entrance.step(true, false, t0, None), Step::Report);
        assert!(entrance.warmed());
        entrance.close();
        assert_eq!(entrance.step(true, false, t0, Some(t0)), Step::Nothing);
        assert!(!entrance.opened());
        assert!(!entrance.force_open(t0 + FAILSAFE + LAST_RESORT));
        assert!(entrance.scene().cloaked);
        let play = entrance.scene().play(4, BAR_TRAVEL);
        assert_eq!(play.plate(t0), PlatePose::HIDDEN);
    }

    #[test]
    fn a_still_exit_is_gone_at_once() {
        let t0 = Instant::now();
        let play = Play {
            clock: Some(Clock::leave(t0, true)),
            items: 6,
            travel: BAR_TRAVEL,
        };
        assert_eq!(play.plate(t0), PlatePose::HIDDEN);
        assert_eq!(play.item(t0, 0, ItemKind::Icon), ItemPose::HIDDEN);
        assert!(!play.running(t0));
    }

    #[test]
    fn elapsed_time_is_negative_before_the_start() {
        let t0 = Instant::now();
        assert!((elapsed_ms(t0 + ms(20), t0) + 20.).abs() < 0.01);
        assert!((elapsed_ms(t0, t0 + ms(20)) - 20.).abs() < 0.01);
    }
}
