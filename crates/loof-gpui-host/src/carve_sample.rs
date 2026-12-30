//! What hides, shown while its page is open: a sample popup on the `Popups` page, the
//! Launcher on its page.
//!
//! Settings asks ([`PickEvent::Sample`], on the Popup connection) and the shell opens the **real**
//! thing: the popup of a module of a Bar (the calendar of the clock, the volume, the notifications…)
//! through the module's own opening, or the Launcher's card. It opens without taking the foreground
//! nor the keyboard ([`crate::popup`] reads the owner, [`owner_of`]), stays open whatever takes the
//! activation or a click elsewhere, and repaints with the Theme preview like any popup. The shell
//! answers whether it could ([`PickEvent::Sampled`]): the page shows its eye only then.
//!
//! A popup the user opens takes the sample's place; the sample comes back when nothing else is open
//! ([`poll`], on the host's tick). It goes on `release` (`Hidden as usual`), on a `Sample` without a
//! kind (another page, the editor hidden or gone, `Hold to compare`, `Select on desktop`), on a
//! Settings that closes (the core says so), on a lost link ([`lose_link`]), and while an application
//! is fullscreen in front. Nothing of it runs while no sample is wanted: [`poll`] reads one
//! cell and returns.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use gpui::{AnyWindowHandle, App, WeakEntity};
use loof_ipc::pick::{PickEvent, SampleKind, method};

use crate::bar::Bar;

/// Prefix of the owner of a sample popup: the popup it opens is the module's, held for the editor.
pub const PREFIX: &str = "sample:";

/// How long an opening may take before it is tried again: a module's Flyout asks the core for its
/// details first, the Launcher for its home.
const OPENING_GRACE: Duration = Duration::from_secs(2);

/// The owner of the sample of a popup whose own owner is `real`.
pub fn owner_of(real: &str) -> String {
    format!("{PREFIX}{real}")
}

/// Whether the popup of `owner` is a sample.
pub fn is_sample_owner(owner: &str) -> bool {
    owner.starts_with(PREFIX)
}

/// The sample a popup of the surface `kind` opened by `owner` is.
pub fn kind_of(kind: crate::popup_theme::Kind, owner: &str) -> SampleKind {
    if owner == crate::launcher::SAMPLE_OWNER {
        SampleKind::Launcher
    } else if kind == crate::popup_theme::Kind::Panel {
        SampleKind::Panel
    } else if kind == crate::popup_theme::Kind::Overlay {
        SampleKind::Overlay
    } else {
        SampleKind::Flyout
    }
}

/// What Settings asks to hold open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wanted {
    kind: SampleKind,
    /// The Launcher's card, as the draft says.
    width: Option<u32>,
}

/// The sample on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    id: u64,
    wanted: Wanted,
}

#[derive(Debug, Default)]
struct State {
    wanted: Option<Wanted>,
    shown: Option<Shown>,
    /// Asked to open, not open yet.
    opening: Option<(Instant, Wanted)>,
    /// Nothing on the desktop shows it: not tried again before the next request.
    unavailable: bool,
    /// The kind Settings last asked about, held or released, and what it was told of it.
    asked: Option<(SampleKind, Option<bool>)>,
    /// The Bars changed: whether a sample can be shown is told again if it changed.
    recheck: bool,
}

/// What is to be done with the sample now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    /// The sample on screen goes.
    Close(u64),
    /// The sample is opened, or opened again in place of another one.
    Open(Wanted),
}

/// What the state calls for: `shown_open` says whether the popup of the sample is still open,
/// `other_open` whether a popup the user opened (or the real Launcher) holds the place, `covered`
/// whether an application is fullscreen in front.
fn next(state: &State, shown_open: bool, other_open: bool, covered: bool, now: Instant) -> Step {
    let shown = state.shown.filter(|_| shown_open);
    let Some(wanted) = state.wanted.filter(|_| !covered) else {
        return shown.map_or(Step::Nothing, |shown| Step::Close(shown.id));
    };
    if shown.is_some_and(|shown| shown.wanted == wanted) {
        return Step::Nothing;
    }
    let opening = state
        .opening
        .is_some_and(|(since, asked)| asked == wanted && now.duration_since(since) < OPENING_GRACE);
    if other_open || opening || state.unavailable {
        return Step::Nothing;
    }
    Step::Open(wanted)
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    /// The Bars of the host, in the order of their declaration, with their window.
    static BARS: RefCell<Vec<(AnyWindowHandle, WeakEntity<Bar>)>> = const { RefCell::new(Vec::new()) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| f(&mut state.borrow_mut()))
}

/// A Bar of the host, which a sample popup may come from.
pub fn register_bar(window: AnyWindowHandle, bar: WeakEntity<Bar>) {
    BARS.with_borrow_mut(|bars| {
        bars.retain(|(_, bar)| bar.upgrade().is_some());
        bars.push((window, bar));
    });
}

/// A Bar that could hold the sample: whether it stands on the primary screen, whether it shows a
/// module whose popup is of the kind asked, and whether it is on screen at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Candidate {
    primary: bool,
    has: bool,
    shown: bool,
}

/// The first Bar on screen that `fits`, on the primary screen first.
fn first_of(candidates: &[Candidate], fits: impl Fn(&Candidate) -> bool) -> Option<usize> {
    let first = |primary: bool| {
        candidates.iter().position(|candidate| {
            candidate.shown && candidate.primary == primary && fits(candidate)
        })
    };
    first(true).or_else(|| first(false))
}

/// The Bar the sample comes from: the first one of the primary screen that has a module for it, else
/// the first one anywhere.
fn choose(candidates: &[Candidate]) -> Option<usize> {
    first_of(candidates, |candidate| candidate.has)
}

/// Where a sample of `kind` comes from: the Bar of the module that opens it, or, for a Panel or an
/// Overlay that no module opens, the first Bar on screen, which shows its placeholder.
fn source(candidates: &[Candidate], kind: SampleKind) -> Option<(usize, bool)> {
    choose(candidates).map(|at| (at, true)).or_else(|| {
        matches!(kind, SampleKind::Panel | SampleKind::Overlay)
            .then(|| first_of(candidates, |_| true))
            .flatten()
            .map(|at| (at, false))
    })
}

/// The Bar that shows a sample of `kind`, with its window, and whether one of its modules opens it
/// (else it shows the placeholder).
fn bar_for(cx: &mut App, kind: SampleKind) -> Option<(AnyWindowHandle, gpui::Entity<Bar>, bool)> {
    let bars: Vec<_> = BARS.with_borrow(Clone::clone);
    let primary = cx.primary_display().map(|display| display.id());
    let mut found = Vec::with_capacity(bars.len());
    let candidates: Vec<Candidate> = bars
        .iter()
        .map(|(window, bar)| {
            let entity = bar.upgrade();
            let has = entity
                .as_ref()
                .is_some_and(|bar| bar.read(cx).sample_spot(kind).is_some());
            // A Bar hidden for want of its screen shows nothing.
            let (shown, on_primary) = window
                .update(cx, |_, window, cx| {
                    let shown =
                        crate::native::hwnd_of(window).is_some_and(crate::native::is_visible);
                    let display = window.display(cx).map(|display| display.id());
                    (shown, display.is_some() && display == primary)
                })
                .unwrap_or((false, false));
            found.push(entity);
            Candidate {
                primary: on_primary,
                has,
                shown,
            }
        })
        .collect();
    let (at, has) = source(&candidates, kind)?;
    Some((bars[at].0, found[at].clone()?, has))
}

/// Whether the shell can show a sample of `kind` now.
fn available(cx: &mut App, kind: SampleKind) -> bool {
    match kind {
        SampleKind::Launcher => crate::popup::untargeted_link().is_some(),
        SampleKind::Flyout | SampleKind::Panel | SampleKind::Overlay => bar_for(cx, kind).is_some(),
    }
}

/// An application is fullscreen in front of every surface: they all yield to it, and so
/// does the sample. The surfaces' own reading, not a new one.
fn covered() -> bool {
    crate::native::click_through_idle()
}

/// The `sample` events of the Popup connection, and its loss.
fn sample_of(incoming: &crate::core_link::Incoming) -> Option<Option<PickEvent>> {
    match incoming {
        crate::core_link::Incoming::Disconnected(_) => Some(None),
        crate::core_link::Incoming::Event { topic, payload }
            if topic == loof_ipc::pick::TOPIC_PICK
                && payload.get("action").and_then(serde_json::Value::as_str) == Some("sample") =>
        {
            match PickEvent::from_payload(payload) {
                Ok(event) => Some(Some(event)),
                Err(error) => {
                    eprintln!("[loof-gpui-host] unreadable sample ({error})");
                    None
                }
            }
        }
        _ => None,
    }
}

/// Whether [`on_incoming`] has anything to do with `incoming`.
pub fn concerns(incoming: &crate::core_link::Incoming) -> bool {
    sample_of(incoming).is_some()
}

/// A message of the Popup connection: a `sample` of Settings, or the link lost.
pub fn on_incoming(cx: &mut App, incoming: &crate::core_link::Incoming) {
    match sample_of(incoming) {
        Some(Some(event)) => on_event(cx, &event),
        Some(None) => lose_link(),
        None => {}
    }
}

/// A `sample` of Settings: what is wanted now, then the answer.
fn on_event(cx: &mut App, event: &PickEvent) {
    let PickEvent::Sample {
        kind,
        width,
        release,
    } = event
    else {
        return;
    };
    with(|state| {
        state.wanted = kind.filter(|_| !*release).map(|kind| Wanted {
            kind,
            width: width.filter(|_| kind == SampleKind::Launcher),
        });
        state.unavailable = false;
        state.opening = None;
        state.asked = kind.map(|kind| (kind, None));
        state.recheck = kind.is_some();
    });
    settle(cx);
}

/// Tells Settings whether a sample of the kind it asked about can be shown, when that is not what it
/// was last told.
fn answer(cx: &mut App) {
    let Some((kind, told)) = with(|state| {
        std::mem::take(&mut state.recheck)
            .then_some(state.asked)
            .flatten()
    }) else {
        return;
    };
    let available = available(cx, kind);
    with(|state| {
        state.asked = Some((kind, Some(available)));
        state.unavailable = !available;
    });
    if told == Some(available) {
        return;
    }
    if let Some(link) = crate::popup::untargeted_link() {
        crate::pick::tell_event(
            &link,
            method::SAMPLED,
            PickEvent::Sampled { kind, available },
        );
    }
}

/// The host's tick: the sample comes back once the popup that took its place has closed, and goes
/// while an application is fullscreen in front. One cell read while nothing is wanted.
pub fn poll(cx: &mut App) {
    if with(|state| state.wanted.is_none() && state.shown.is_none() && !state.recheck) {
        return;
    }
    settle(cx);
}

/// Does what the state calls for.
fn settle(cx: &mut App) {
    answer(cx);
    let shown_open =
        with(|state| state.shown).is_some_and(|shown| crate::popup::is_open_id(shown.id));
    let other_open = crate::popup::is_open() || crate::launcher::is_open();
    let wanted = with(|state| state.wanted.is_some());
    let covered = wanted && covered();
    match with(|state| next(state, shown_open, other_open, covered, Instant::now())) {
        Step::Nothing => {
            if !shown_open {
                with(|state| state.shown = None);
            }
        }
        Step::Close(id) => {
            crate::popup::close_later(id);
            with(|state| state.shown = None);
        }
        Step::Open(wanted) => open(cx, wanted),
    }
}

fn open(cx: &mut App, wanted: Wanted) {
    with(|state| state.opening = Some((Instant::now(), wanted)));
    let opened = match wanted.kind {
        SampleKind::Launcher => {
            crate::launcher::open_sample(cx, wanted.width);
            true
        }
        kind => bar_for(cx, kind).is_some_and(|(window, bar, has)| {
            window
                .update(cx, |_, window, cx| {
                    bar.update(cx, |bar, cx| {
                        if has {
                            bar.open_sample(kind, window, cx)
                        } else {
                            bar.open_sample_placeholder(kind, window, cx);
                            true
                        }
                    })
                })
                .unwrap_or(false)
        }),
    };
    if !opened {
        with(|state| {
            state.opening = None;
            state.unavailable = true;
        });
    }
}

/// A popup of a sample owner asks to open as `kind`: only while that is what is wanted and no popup
/// the user opened, nor the real Launcher, holds the place. A release that came while it was on its
/// way, or a page left, leaves it unopened.
pub fn accepts(kind: SampleKind) -> bool {
    with(|state| state.wanted.is_some_and(|wanted| wanted.kind == kind))
        && !crate::popup::is_open()
        && !crate::launcher::is_open()
}

/// The popup `id` of a sample of `kind` is open.
pub fn opened(id: u64, kind: SampleKind) {
    with(|state| {
        // A popup that opens again in place by itself (a Flyout once its details came) is the one
        // wanted.
        let width = match state.opening.take() {
            Some((_, asked)) if asked.kind == kind => asked.width,
            _ => state
                .wanted
                .filter(|wanted| wanted.kind == kind)
                .and_then(|wanted| wanted.width),
        };
        state.shown = Some(Shown {
            id,
            wanted: Wanted { kind, width },
        });
    });
}

/// The modules of a Bar changed, or it moved: the sample is opened again, from the module that now
/// shows it.
pub fn reopen_later() {
    with(|state| {
        // Whether one can be shown may have changed: Settings hears it at the next tick.
        state.recheck = state.asked.is_some();
        if state.wanted.is_some()
            && let Some(shown) = state.shown.take()
        {
            // Opened again in place at the next tick.
            crate::popup::close_later(shown.id);
        }
    });
}

/// The link to the core is lost: nobody can say that the page closed. The sample goes.
pub fn lose_link() {
    let shown = with(|state| std::mem::take(state).shown);
    if let Some(shown) = shown {
        crate::popup::close_later(shown.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flyout() -> Wanted {
        Wanted {
            kind: SampleKind::Flyout,
            width: None,
        }
    }

    fn launcher(width: u32) -> Wanted {
        Wanted {
            kind: SampleKind::Launcher,
            width: Some(width),
        }
    }

    fn wanting(wanted: Option<Wanted>, shown: Option<Wanted>) -> State {
        State {
            wanted,
            shown: shown.map(|wanted| Shown { id: 7, wanted }),
            ..State::default()
        }
    }

    #[test]
    fn a_sample_wanted_and_not_shown_opens_and_one_shown_stays() {
        let now = Instant::now();
        let state = wanting(Some(flyout()), None);
        assert_eq!(next(&state, false, false, false, now), Step::Open(flyout()));
        let state = wanting(Some(flyout()), Some(flyout()));
        assert_eq!(next(&state, true, false, false, now), Step::Nothing);
        // Closed by anything but a release (an action, Esc, a module that left): opened again.
        assert_eq!(next(&state, false, false, false, now), Step::Open(flyout()));
    }

    #[test]
    fn another_kind_or_another_width_opens_in_place_of_the_one_shown() {
        let now = Instant::now();
        let panel = Wanted {
            kind: SampleKind::Panel,
            width: None,
        };
        let state = wanting(Some(panel), Some(flyout()));
        assert_eq!(next(&state, true, false, false, now), Step::Open(panel));
        let state = wanting(Some(launcher(640)), Some(launcher(560)));
        assert_eq!(
            next(&state, true, false, false, now),
            Step::Open(launcher(640))
        );
    }

    /// Every release path ends in a `Sample` without a kind (the eye, another page, the editor
    /// hidden or gone, `Hold to compare`, `Select on desktop`, a Settings that closes): the sample
    /// goes, and nothing goes twice.
    #[test]
    fn nothing_wanted_closes_the_sample_once() {
        let now = Instant::now();
        let state = wanting(None, Some(flyout()));
        assert_eq!(next(&state, true, false, false, now), Step::Close(7));
        assert_eq!(next(&state, false, false, false, now), Step::Nothing);
        assert_eq!(
            next(&State::default(), false, false, false, now),
            Step::Nothing
        );
    }

    /// A popup the user opened, or the real Launcher, takes the place: the sample waits for it to
    /// close, then comes back.
    #[test]
    fn a_popup_the_user_opens_takes_the_place_and_the_sample_comes_back_after_it() {
        let now = Instant::now();
        let state = wanting(Some(launcher(560)), Some(launcher(560)));
        // The real Launcher replaced the sample in its window: the sample is not open any more.
        assert_eq!(next(&state, false, true, false, now), Step::Nothing);
        assert_eq!(
            next(&state, false, false, false, now),
            Step::Open(launcher(560))
        );
    }

    #[test]
    fn a_fullscreen_application_in_front_sends_the_sample_away() {
        let now = Instant::now();
        let state = wanting(Some(flyout()), Some(flyout()));
        assert_eq!(next(&state, true, false, true, now), Step::Close(7));
        let state = wanting(Some(flyout()), None);
        assert_eq!(next(&state, false, false, true, now), Step::Nothing);
    }

    #[test]
    fn an_opening_on_its_way_is_not_asked_twice_and_one_that_never_came_is_tried_again() {
        let now = Instant::now();
        let mut state = wanting(Some(flyout()), None);
        state.opening = Some((now, flyout()));
        assert_eq!(next(&state, false, false, false, now), Step::Nothing);
        let later = now + OPENING_GRACE;
        assert_eq!(
            next(&state, false, false, false, later),
            Step::Open(flyout())
        );
        // Nothing on the desktop shows it: not tried again before the next request.
        let mut state = wanting(Some(flyout()), None);
        state.unavailable = true;
        assert_eq!(next(&state, false, false, false, now), Step::Nothing);
    }

    #[test]
    fn the_bar_of_the_primary_screen_comes_first_then_the_first_one_anywhere() {
        let bar = |primary, has| Candidate {
            primary,
            has,
            shown: true,
        };
        assert_eq!(
            choose(&[bar(false, true), bar(true, false), bar(true, true)]),
            Some(2)
        );
        assert_eq!(choose(&[bar(false, false), bar(false, true)]), Some(1));
        assert_eq!(choose(&[bar(true, false), bar(false, false)]), None);
        assert_eq!(choose(&[]), None);
    }

    /// A Panel that no module opens comes from the first Bar on screen, as its placeholder; a
    /// Flyout never does, nor a Bar off screen.
    #[test]
    fn a_panel_no_module_opens_is_a_placeholder_on_the_first_bar_on_screen() {
        let bar = |primary, has, shown| Candidate {
            primary,
            has,
            shown,
        };
        let bars = [bar(false, false, true), bar(true, false, true)];
        assert_eq!(source(&bars, SampleKind::Panel), Some((1, false)));
        assert_eq!(source(&bars, SampleKind::Overlay), Some((1, false)));
        assert_eq!(source(&bars, SampleKind::Flyout), None);
        let bars = [bar(true, false, true), bar(false, true, true)];
        assert_eq!(source(&bars, SampleKind::Panel), Some((1, true)));
        assert_eq!(source(&[bar(true, false, false)], SampleKind::Panel), None);
    }

    #[test]
    fn a_sample_owner_is_told_apart_and_names_its_kind() {
        assert!(is_sample_owner(&owner_of("calendar:main:bar-2-0")));
        assert!(!is_sample_owner("calendar:main:bar-2-0"));
        assert!(is_sample_owner(crate::launcher::SAMPLE_OWNER));
        use crate::popup_theme::Kind;
        assert_eq!(
            kind_of(Kind::Flyout, crate::launcher::SAMPLE_OWNER),
            SampleKind::Launcher
        );
        assert_eq!(
            kind_of(Kind::Panel, "sample:notifications"),
            SampleKind::Panel
        );
        assert_eq!(kind_of(Kind::Flyout, "sample:calendar"), SampleKind::Flyout);
        assert_eq!(
            kind_of(Kind::Overlay, "sample:notifications"),
            SampleKind::Overlay
        );
    }

    /// The link lost: nothing is wanted any more and the next request starts afresh.
    #[test]
    fn a_lost_link_forgets_the_sample() {
        with(|state| *state = wanting(Some(flyout()), None));
        lose_link();
        assert!(!accepts(SampleKind::Flyout));
        assert!(with(|state| state.wanted.is_none()
            && state.shown.is_none()
            && state.opening.is_none()));
    }
}
