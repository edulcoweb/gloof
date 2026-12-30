//! The answer of a Dock icon to what happens to its application besides a launch (Effect
//! gloof-dock-app-response; the launch is `dock_launch`).
//!
//! - **A focus** is an application taking the focus, whatever the origin (Alt+Tab, a click on its
//!   window, the taskbar, a click on its icon, which brings its window forward or minimizes it and
//!   answers at once). The icon plays the animation the Effect chooses for it: Press (it sinks toward
//!   the screen edge and comes back), Pulse, Light up, Lift or Ripple, in 150 to 360 ms. The
//!   open-window indicator does not move and stays drawn over the icon. When the Dock plays it is
//!   decided in `dock_follow`.
//! - **A close** answers a window of the application disappearing, seen in the state the core
//!   publishes (the window is destroyed, whatever closed it: the cross, Alt+F4 or "Close window" in
//!   the menu of the Dock; an application that asks "Save changes?" keeps its window, so nothing
//!   happens yet). The icon plays Deflate, Fade, Shrink to dot, Sink or Dissolve and comes back. A
//!   window closed among several only plays half of it ([`ONE_OF_MANY`]); an application that leaves
//!   the Dock with its last window goes on to nothing, on a leg of its own for each animation, and
//!   its neighbours close up ([`Leave`]).
//!
//! Every amplitude is scaled by the Effect's intensity, and every duration by its tempo (its
//! `duration`, the length of one launch hop, over [`REFERENCE_MS`]): the constants of
//! `loof_style::motion` are the times at the reference tempo. The curves themselves are pure
//! functions in that module, shared with Settings; this one holds the answers under way (their
//! clock). Nothing here runs unless something is answered: the Dock asks for a frame only while one
//! of these is under way.

use std::collections::HashSet;
use std::time::Instant;

use loof_ipc::dock::WindowId;
use loof_style::motion::{self, Pose, Response};
use loof_style::{CloseAnimation, FocusAnimation};

use crate::dock::Entry;

// The pure curves and constants live in `loof-style`, shared with Settings (`motion`).
pub use loof_style::motion::tempo;
#[cfg(test)]
use loof_style::motion::{
    DEFLATE_MS, LEAVE_MS, Look, PRESS_MS, deflate_at, leave_at, parabola, press_depth, room_at,
    strength,
};

/// An application that gained a window less than this long ago is still starting: the windows that
/// come and go around it are a hand-over (a splash screen replaced by the main window, a starter
/// replaced by the application proper), not a close. The core publishes one state per window
/// event, so a hand-over reaches the Dock as two states, in either order.
pub const HANDOVER_MS: f32 = 1_500.;
/// An icon whose application leaves while it is still starting waits this long, drawn as it was,
/// before it deflates away: the application usually comes back within it (a window opened right
/// after the splash screen closed), and nothing has happened to the icon then.
pub const HOLD_MS: f32 = 400.;

/// Does a click on `entry` bring its window forward or minimize it (see `dock::click_commands`)?
/// An application with at least one window: a file, a folder, a group tile and an application
/// without a window launch or open something else instead.
pub fn answers_a_click(entry: &Entry) -> bool {
    entry.is_application() && !entry.windows.is_empty()
}

/// The answer to a focus under way on item `key`.
#[derive(Clone, Debug, PartialEq)]
pub struct FocusAnswer {
    pub key: String,
    pub animation: FocusAnimation,
    started: Instant,
    response: Response,
}

impl FocusAnswer {
    /// `response` is the motion of the Effect, in the room a ring has around the icon.
    pub fn new(key: String, animation: FocusAnimation, response: Response, now: Instant) -> Self {
        Self {
            key,
            animation,
            started: now,
            response,
        }
    }

    /// Time run, in wall-clock milliseconds.
    fn elapsed_ms(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.started).as_secs_f32() * 1000.
    }

    /// Still drawn at `now`.
    pub fn running(&self, now: Instant) -> bool {
        self.elapsed_ms(now) < self.response.focus_ms(self.animation)
    }

    /// How the icon is drawn at `now`.
    pub fn pose(&self, now: Instant) -> Pose {
        self.response.focus(self.animation, self.elapsed_ms(now))
    }

    /// How far the icon is sunk toward the screen edge at `now`, in logical pixels.
    pub fn sunk(&self, now: Instant) -> f32 {
        (-self.pose(now).lift).max(0.)
    }
}

/// The answer to a closed window of an icon that stays on the Dock.
#[derive(Clone, Debug, PartialEq)]
pub struct CloseAnswer {
    pub key: String,
    pub animation: CloseAnimation,
    started: Instant,
    response: Response,
    /// The last window of its application (the whole answer), else half of it.
    last: bool,
}

impl CloseAnswer {
    pub fn new(
        key: String,
        animation: CloseAnimation,
        last: bool,
        response: Response,
        now: Instant,
    ) -> Self {
        Self {
            key,
            animation,
            started: now,
            response,
            last,
        }
    }

    fn elapsed_ms(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.started).as_secs_f32() * 1000.
    }

    pub fn running(&self, now: Instant) -> bool {
        self.elapsed_ms(now) < self.response.close_ms(self.animation)
    }

    /// How the icon is drawn at `now`.
    pub fn pose(&self, now: Instant) -> Pose {
        self.response
            .close(self.animation, self.elapsed_ms(now), self.last)
    }
}

/// Milliseconds at the reference tempo that an answer started at `started` has run at `now`, at
/// `tempo` (2: twice as slow, so half the reference time has gone).
fn elapsed_ms(started: Instant, tempo: f32, now: Instant) -> f32 {
    now.saturating_duration_since(started).as_secs_f32() * 1000. / tempo.max(0.05)
}

/// An application that left the Dock with its last window: its icon is drawn where it was while it
/// goes, on the leg of its animation, and the room it took closes up.
#[derive(Clone, Debug, PartialEq)]
pub struct Leave {
    /// The item as it was, for its label and kind.
    pub entry: Entry,
    /// Where it stood among the items that remain: the number of those before it.
    pub at: usize,
    /// The separator between the pinned items and the others went with it: it fades and closes up
    /// with the icon.
    pub separator: bool,
    /// How it goes.
    pub animation: CloseAnimation,
    /// Unseen: the application handed over to another icon, which stands in the row already. Only
    /// the room it took closes up, at once.
    silent: bool,
    started: Instant,
    intensity: f32,
    tempo: f32,
}

impl Leave {
    pub fn new(
        entry: Entry,
        at: usize,
        animation: CloseAnimation,
        intensity: f32,
        tempo: f32,
        now: Instant,
    ) -> Self {
        Self {
            entry,
            at,
            separator: false,
            animation,
            silent: false,
            started: now,
            intensity,
            tempo,
        }
    }

    /// Waits `ms` milliseconds before it begins to leave, drawn as it was (see [`HOLD_MS`]).
    pub fn held_for(mut self, ms: f32) -> Self {
        self.started += std::time::Duration::from_micros((ms.max(0.) * 1000.).round() as u64);
        self
    }

    /// Hands over to another icon: no icon is drawn, and the room closes up from the first instant.
    pub fn handed_over(mut self) -> Self {
        self.silent = true;
        self
    }

    /// Time run, in milliseconds at the reference tempo; a silent departure has nothing to wait
    /// for before its room closes.
    fn elapsed_ms(&self, now: Instant) -> f32 {
        let run = elapsed_ms(self.started, self.tempo, now);
        if self.silent {
            run + motion::close_up_after_ms(self.animation)
        } else {
            run
        }
    }

    /// Handed over to another icon: nothing is drawn, only the room closes up.
    pub fn is_silent(&self) -> bool {
        self.silent
    }

    /// Held: the icon is still drawn as it was and has not begun to leave.
    pub fn waiting(&self, now: Instant) -> bool {
        now < self.started
    }

    pub fn running(&self, now: Instant) -> bool {
        self.elapsed_ms(now) < motion::leave_total_ms(self.animation)
    }

    /// How the icon is drawn at `now`.
    pub fn pose(&self, now: Instant) -> Pose {
        if self.silent {
            return Pose {
                opacity: 0.,
                ..Pose::REST
            };
        }
        motion::leave_pose_at(self.animation, self.elapsed_ms(now), self.intensity)
    }

    /// The share of its room it still takes, from 1 to 0.
    pub fn room(&self, now: Instant) -> f32 {
        motion::room_after(self.animation, self.elapsed_ms(now))
    }
}

/// A window that disappeared from the state the Dock shows, and what it means for the icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Closure {
    /// A window of an application that stays on the Dock disappeared; `last`: it has none left.
    Stays { key: String, last: bool },
    /// The application left the Dock with its window(s); `index` is its place in the state shown
    /// before, `at` the number of items before it that remain.
    Leaves {
        key: String,
        index: usize,
        at: usize,
    },
}

/// The closures between the state shown (`before`) and the state the core published: a window of an
/// application that is in no application of the new state (`alive` holds the windows of all of
/// them, listed on the Dock or not) was destroyed. An application that left the Dock with windows
/// that still live went into a group, or is not listed any more: no closure. A group tile, a file
/// and a folder have no windows to answer for.
///
/// A window that goes while the Dock sees another one *arrive* in the same state is a hand-over,
/// not a close: a splash screen replaced by the main window of the same application (no closure),
/// or a starter stub whose process gave way to the application proper under another key (no
/// closure, and the stub is not told to leave: its neighbours would close up on a gap that the
/// newcomer fills in the same instant).
pub fn closures(before: &[&Entry], alive: &HashSet<WindowId>, after: &[Entry]) -> Vec<Closure> {
    let known: HashSet<WindowId> = before
        .iter()
        .flat_map(|entry| entry.windows.iter().copied())
        .collect();
    let arrived = |entry: &Entry| entry.windows.iter().any(|id| !known.contains(id));
    let appeared = after.iter().any(|new| {
        new.is_application() && arrived(new) && !before.iter().any(|old| old.key == new.key)
    });
    let mut closures = Vec::new();
    for (index, old) in before.iter().enumerate() {
        if !old.is_application() {
            continue;
        }
        let gone = old.windows.iter().filter(|id| !alive.contains(id)).count();
        if gone == 0 {
            continue;
        }
        match after.iter().find(|new| new.key == old.key) {
            Some(new) if new.is_application() => {
                if !arrived(new) {
                    closures.push(Closure::Stays {
                        key: old.key.clone(),
                        last: new.windows.is_empty(),
                    });
                }
            }
            Some(_) => {}
            None if gone == old.windows.len() && !appeared => {
                let at = before[..index]
                    .iter()
                    .filter(|earlier| after.iter().any(|new| new.key == earlier.key))
                    .count();
                closures.push(Closure::Leaves {
                    key: old.key.clone(),
                    index,
                    at,
                });
            }
            None => {}
        }
    }
    closures
}

/// An application of the new state that just got a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrived {
    pub key: String,
    /// Its icon was not listed in the state shown: it is a newcomer in the row.
    pub icon: bool,
}

/// The applications of the new state that just got a window: those the state shown did not list,
/// and those with a window it did not know. What the core publishes one window event at a time
/// reaches the Dock as a succession of such arrivals and closures, which [`HANDOVER_MS`] tells
/// apart from a real close: a splash screen goes within moments of the main window appearing,
/// however long it lasted before.
pub fn arrivals(before: &[&Entry], after: &[Entry]) -> Vec<Arrived> {
    after
        .iter()
        .filter(|new| new.is_application())
        .filter_map(|new| {
            let icon = match before.iter().find(|old| old.key == new.key) {
                None => true,
                Some(old) if new.windows.iter().any(|id| !old.windows.contains(id)) => false,
                Some(_) => return None,
            };
            Some(Arrived {
                key: new.key.clone(),
                icon,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::EntryKind;
    use loof_style::motion::REFERENCE_MS;
    use std::time::Duration;

    fn entry(key: &str, windows: &[WindowId]) -> Entry {
        Entry {
            contrast: Default::default(),
            key: key.into(),
            label: key.into(),
            icon: None,
            windows: windows.to_vec(),
            focused: windows.first().copied(),
            minimized: Vec::new(),
            pinned: false,
            items: Vec::new(),
            kind: EntryKind::Application,
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// A Press at this tempo (twice as slow: 2).
    fn press_at(tempo: f32, start: Instant) -> FocusAnswer {
        FocusAnswer::new(
            "app".into(),
            FocusAnimation::Press,
            Response::new(1., 600. * tempo),
            start,
        )
    }

    /// The Deflate of the last window of an application at this tempo.
    fn deflate_at_tempo(tempo: f32, start: Instant) -> CloseAnswer {
        CloseAnswer::new(
            "app".into(),
            CloseAnimation::Deflate,
            true,
            Response::new(1., 600. * tempo),
            start,
        )
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn alive(ids: &[WindowId]) -> HashSet<WindowId> {
        ids.iter().copied().collect()
    }

    #[test]
    fn the_press_is_the_bounce_parabola_upside_down() {
        assert_eq!(parabola(0.), 0.);
        assert_eq!(parabola(1.), 0.);
        assert!(close(parabola(0.5), 1.));
        assert!(close(parabola(0.25), 0.75));
        assert!(close(parabola(0.25), parabola(0.75)), "symmetric");
        assert_eq!(parabola(-1.), 0., "clamped");

        let start = Instant::now();
        let press = press_at(1., start);
        assert_eq!(press.sunk(start), 0.);
        assert!(close(press.sunk(start + ms(75)), 3.), "3 px halfway");
        assert!(close(press.sunk(start + ms(37)), 3. * parabola(37. / 150.)));
        assert!(press.running(start + ms(149)));
        assert!(!press.running(start + ms(150)));
        assert_eq!(press.sunk(start + ms(150)), 0., "back at rest");
    }

    /// Every answer to a focus plays for its own share of the common duration, within 360 ms at the
    /// default one, and the room of a ring is the Dock's.
    #[test]
    fn every_answer_to_a_focus_runs_its_share_of_the_duration_and_ends_at_rest() {
        let start = Instant::now();
        for (animation, total) in [
            (FocusAnimation::Press, 150),
            (FocusAnimation::Pulse, 240),
            (FocusAnimation::LightUp, 200),
            (FocusAnimation::Lift, 220),
            (FocusAnimation::Ripple, 360),
        ] {
            let answer = FocusAnswer::new(
                "app".into(),
                animation,
                Response::new(1., 600.).within(6.),
                start,
            );
            assert!(answer.running(start + ms(total - 1)), "{animation:?}");
            assert!(!answer.running(start + ms(total)), "{animation:?}");
            assert!(answer.pose(start + ms(total)).at_rest(), "{animation:?}");
            assert!(
                !answer.pose(start + ms(total / 2)).at_rest(),
                "{animation:?}"
            );
            // Twice the duration, twice as long.
            let slow = FocusAnswer::new(
                "app".into(),
                animation,
                Response::new(1., 1_200.).within(6.),
                start,
            );
            assert!(slow.running(start + ms(2 * total - 1)), "{animation:?}");
            assert!(!slow.running(start + ms(2 * total)), "{animation:?}");
        }
        // A ring is held by the room the Dock gives it.
        let tight = FocusAnswer::new(
            "app".into(),
            FocusAnimation::Ripple,
            Response::new(2., 600.).within(2.),
            start,
        );
        assert!(
            tight
                .pose(start + ms(359))
                .ring
                .is_some_and(|ring| ring.outset <= 2.)
        );
        let flush = FocusAnswer::new(
            "app".into(),
            FocusAnimation::Ripple,
            Response::new(1., 600.).within(0.),
            start,
        );
        assert!(flush.pose(start + ms(100)).ring.is_none());
    }

    /// Every answer to a closed window, and the way out of an application that leaves, has its own
    /// length; the neighbours close up 20 ms before the icon has gone, whichever it is.
    #[test]
    fn every_close_animation_answers_and_leaves_in_its_own_time() {
        let start = Instant::now();
        for (animation, total, leg) in [
            (CloseAnimation::Deflate, 360, 180),
            (CloseAnimation::Fade, 300, 180),
            (CloseAnimation::Sink, 360, 220),
            (CloseAnimation::Dissolve, 420, 300),
            (CloseAnimation::ShrinkToDot, 380, 260),
        ] {
            let answer = CloseAnswer::new(
                "app".into(),
                animation,
                true,
                Response::new(1., 600.),
                start,
            );
            assert!(answer.running(start + ms(total - 1)), "{animation:?}");
            assert!(!answer.running(start + ms(total)), "{animation:?}");
            assert!(answer.pose(start + ms(total)).at_rest(), "{animation:?}");
            assert!(
                !answer.pose(start + ms(total / 2)).at_rest(),
                "{animation:?}"
            );
            // A window among several plays half of it.
            let half = CloseAnswer::new(
                "app".into(),
                animation,
                false,
                Response::new(1., 600.),
                start,
            );
            let (whole, partial) = (
                answer.pose(start + ms(total / 2)),
                half.pose(start + ms(total / 2)),
            );
            assert_ne!(whole, partial, "{animation:?}");

            let leave = Leave::new(entry("app", &[]), 1, animation, 1., 1., start);
            let stay = leg - 20 + 220;
            assert!(leave.running(start + ms(stay - 1)), "{animation:?}");
            assert!(!leave.running(start + ms(stay)), "{animation:?}");
            assert!(leave.pose(start).at_rest(), "{animation:?}");
            assert!(leave.pose(start + ms(leg)).gone(), "{animation:?}");
            assert_eq!(leave.room(start + ms(leg - 20)), 1., "{animation:?}");
            assert!(leave.room(start + ms(leg + 100)) < 1., "{animation:?}");
            assert_eq!(leave.room(start + ms(stay)), 0., "{animation:?}");
            // Handed over to another icon: nothing drawn, and the room closes up at once.
            let silent = leave.clone().handed_over();
            assert!(silent.pose(start).gone(), "{animation:?}");
            assert_eq!(silent.room(start), 1., "{animation:?}");
            assert_eq!(silent.room(start + ms(220)), 0., "{animation:?}");
        }
    }

    #[test]
    fn the_press_depth_scales_with_the_intensity_and_nothing_else() {
        assert!(close(press_depth(1.), 3.));
        assert!(close(press_depth(0.5), 1.5));
        assert!(close(press_depth(2.), 6.));
        assert_eq!(press_depth(-1.), 0.);
    }

    #[test]
    fn only_an_open_application_answers_a_click_with_a_press() {
        assert!(answers_a_click(&entry("app", &[1])));
        assert!(answers_a_click(&entry("app", &[1, 2])));
        // No window: the click launches it (the launch answers).
        assert!(!answers_a_click(&entry("app", &[])));
        let mut file = entry("C:\\Docs\\notes.txt", &[]);
        file.kind = EntryKind::File;
        assert!(!answers_a_click(&file));
        file.windows = vec![3];
        assert!(
            !answers_a_click(&file),
            "a file never has windows of its own"
        );
        let mut group = entry("group:1", &[4]);
        group.items = vec![entry("a", &[4])];
        assert!(!answers_a_click(&group), "a group tile opens its Flyout");
    }

    #[test]
    fn a_deflate_shrinks_sixteen_percent_and_fades_by_forty_eight_then_comes_back() {
        let rest = deflate_at(0., 1.);
        assert_eq!(rest, Look::REST);
        let bottom = deflate_at(180., 1.);
        assert!(close(bottom.scale, 0.84), "{bottom:?}");
        assert!(close(bottom.opacity, 0.52), "{bottom:?}");
        // Over after 360 ms, and it stays over.
        assert!(close(deflate_at(360., 1.).scale, 1.));
        assert!(close(deflate_at(360., 1.).opacity, 1.));
        assert_eq!(deflate_at(900., 1.), Look::REST);
        // Ease-in down: slow at first (less than half the way after a third of the leg), then ease-out
        // back: fast at first (more than half the way back after a third of the leg).
        let early = deflate_at(60., 1.);
        assert!(early.scale > 1. - 0.5 * 0.16, "{early:?}");
        let late = deflate_at(240., 1.);
        assert!(late.scale > 0.84 + 0.5 * 0.16, "{late:?}");
        // Monotonic on each leg.
        let mut previous = 1.;
        for step in 0..=18 {
            let look = deflate_at(step as f32 * 10., 1.);
            assert!(look.scale <= previous + 1e-6);
            previous = look.scale;
        }
        let mut previous = 0.;
        for step in 18..=36 {
            let look = deflate_at(step as f32 * 10., 1.);
            assert!(look.scale >= previous - 1e-6);
            previous = look.scale;
        }
    }

    #[test]
    fn the_strength_of_a_deflate_scales_it_and_one_window_among_several_halves_it() {
        assert_eq!(strength(1., true), 1.);
        assert_eq!(strength(1., false), 0.5);
        assert_eq!(strength(1.5, false), 0.75);
        // Half the strength: half the shrink and half the fade.
        let one_of_many = deflate_at(180., strength(1., false));
        assert!(close(one_of_many.scale, 0.92), "{one_of_many:?}");
        assert!(close(one_of_many.opacity, 0.76), "{one_of_many:?}");
        // Intensity 2: 32 % of size, and the opacity never goes below nothing.
        let strong = deflate_at(180., 2.);
        assert!(close(strong.scale, 0.68), "{strong:?}");
        assert!(strong.opacity >= 0. && strong.opacity < 0.05, "{strong:?}");
        assert!(deflate_at(180., 9.).opacity >= 0.);
        // Nothing to answer: it does not move.
        assert_eq!(deflate_at(180., 0.), Look::REST);
    }

    #[test]
    fn an_icon_that_leaves_goes_on_to_nothing_then_the_neighbours_close_up() {
        assert_eq!(leave_at(0., 1.), Look::REST);
        // The first leg is that of a Deflate; at its bottom it has reached nothing instead of 84 %.
        let gone = leave_at(180., 1.);
        assert!(close(gone.scale, 0.68), "{gone:?}");
        assert_eq!(gone.opacity, 0.);
        assert_eq!(leave_at(500., 1.), gone, "it does not come back");
        // Same ease-in as the pinned icon, so that the two are the same gesture to the bottom.
        assert!(close(
            leave_at(90., 1.).scale,
            1. - 2. * (1. - deflate_at(90., 1.).scale)
        ));

        // The room it took stays whole until 20 ms before it has gone, then closes in 220 ms.
        assert_eq!(room_at(0.), 1.);
        assert_eq!(room_at(160.), 1.);
        assert!(
            room_at(270.) < 0.2,
            "ease-out: most of the way at half time"
        );
        assert_eq!(room_at(380.), 0.);
        assert_eq!(room_at(1_000.), 0.);
        assert!(close(LEAVE_MS, 380.));

        let start = Instant::now();
        let leave = Leave::new(entry("app", &[]), 2, CloseAnimation::Deflate, 1., 1., start);
        assert!(leave.running(start + ms(379)));
        assert!(!leave.running(start + ms(380)));
        assert_eq!(leave.room(start + ms(100)), 1.);
        assert_eq!(leave.room(start + ms(380)), 0.);
        assert_eq!(leave.pose(start), Look::REST.into());
    }

    #[test]
    fn a_window_that_closes_is_seen_when_it_is_in_no_application_of_the_new_state() {
        let app = entry("app", &[1, 2]);
        let other = entry("other", &[3]);
        let before = [&app, &other];

        // Nothing changed.
        let same = [app.clone(), other.clone()];
        assert!(closures(&before, &alive(&[1, 2, 3]), &same).is_empty());

        // One window among two closed: the application stays with one.
        let after = [entry("app", &[2]), other.clone()];
        assert_eq!(
            closures(&before, &alive(&[2, 3]), &after),
            [Closure::Stays {
                key: "app".into(),
                last: false
            }]
        );

        // Its last windows closed together, a pinned application stays: the whole answer.
        let after = [entry("app", &[]), other.clone()];
        assert_eq!(
            closures(&before, &alive(&[3]), &after),
            [Closure::Stays {
                key: "app".into(),
                last: true
            }]
        );
    }

    #[test]
    fn an_application_that_leaves_with_its_last_window_is_told_where_it_stood() {
        let first = entry("first", &[1]);
        let middle = entry("middle", &[2]);
        let last = entry("last", &[3]);
        let before = [&first, &middle, &last];

        // The middle one closed: it stood after one item that remains.
        let after = [first.clone(), last.clone()];
        assert_eq!(
            closures(&before, &alive(&[1, 3]), &after),
            [Closure::Leaves {
                key: "middle".into(),
                index: 1,
                at: 1
            }]
        );

        // Two closed at once: each is counted among the items that remain only.
        let after = [middle.clone()];
        assert_eq!(
            closures(&before, &alive(&[2]), &after),
            [
                Closure::Leaves {
                    key: "first".into(),
                    index: 0,
                    at: 0
                },
                Closure::Leaves {
                    key: "last".into(),
                    index: 2,
                    at: 1
                }
            ]
        );
    }

    #[test]
    fn what_leaves_the_dock_with_its_windows_alive_closed_nothing() {
        let app = entry("app", &[1, 2]);
        let before = [&app];

        // Moved into a group: the tile holds its windows, which live.
        let mut group = entry("group:1", &[1, 2]);
        group.items = vec![app.clone()];
        assert!(closures(&before, &alive(&[1, 2]), &[group]).is_empty());

        // Not listed any more (the list shows pinned applications only): its windows live.
        assert!(closures(&before, &alive(&[1, 2]), &[]).is_empty());

        // Some of its windows live elsewhere and some are gone: it did not close as a whole.
        assert!(closures(&before, &alive(&[2]), &[]).is_empty());

        // A group tile, a file and a folder answer for no window.
        let mut tile = entry("group:2", &[5]);
        tile.items = vec![entry("x", &[5])];
        let mut file = entry("C:\\a.txt", &[]);
        file.kind = EntryKind::File;
        assert!(closures(&[&tile, &file], &alive(&[]), &[]).is_empty());
    }

    #[test]
    fn a_pinned_application_that_stays_but_is_hidden_from_the_list_leaves() {
        // A list of running applications only drops a pinned one with its last window.
        let mut app = entry("app", &[1]);
        app.pinned = true;
        let other = entry("other", &[9]);
        let after = [other.clone()];
        assert_eq!(
            closures(&[&app, &other], &alive(&[9]), &after),
            [Closure::Leaves {
                key: "app".into(),
                index: 0,
                at: 0
            }]
        );
    }

    #[test]
    fn the_applications_that_just_got_a_window_are_the_newcomers_and_those_with_a_new_window() {
        let shown = [entry("a", &[1]), entry("b", &[2, 3]), entry("c", &[])];
        let before: Vec<&Entry> = shown.iter().collect();
        let arrived = |key: &str, icon: bool| Arrived {
            key: key.into(),
            icon,
        };

        // Nothing new.
        assert!(arrivals(&before, &shown).is_empty());
        // A window less (one among several, or the last one) is a closure, not an arrival.
        let after = [entry("a", &[]), entry("b", &[3]), entry("c", &[])];
        assert!(arrivals(&before, &after).is_empty());
        // An application the Dock did not list, and a window it did not know.
        let after = [
            entry("a", &[1, 9]),
            entry("b", &[2, 3]),
            entry("c", &[7]),
            entry("d", &[8]),
        ];
        assert_eq!(
            arrivals(&before, &after),
            [arrived("a", false), arrived("c", false), arrived("d", true)]
        );
        // A window replaced by another is a window that arrived.
        let after = [entry("a", &[2]), entry("b", &[2, 3]), entry("c", &[])];
        assert_eq!(arrivals(&before, &after), [arrived("a", false)]);
        // A group tile, a file and a folder have no windows of their own to arrive.
        let mut tile = entry("group:1", &[5]);
        tile.items = vec![entry("x", &[5])];
        let mut file = entry("C:\\a.txt", &[]);
        file.kind = EntryKind::File;
        assert!(arrivals(&before, &[tile, file]).is_empty());
    }

    #[test]
    fn an_icon_that_leaves_while_its_application_starts_waits_or_hands_over() {
        let start = Instant::now();
        let held = Leave::new(entry("app", &[]), 1, CloseAnimation::Deflate, 1., 1., start)
            .held_for(HOLD_MS);
        // Drawn as it was, whole room, until the hold is over; then the usual way out.
        assert!(held.waiting(start + ms(399)));
        assert!(!held.waiting(start + ms(400)));
        assert_eq!(held.pose(start + ms(399)), Look::REST.into());
        assert_eq!(held.room(start + ms(399)), 1.);
        assert!(held.running(start + ms(399)));
        assert!(held.running(start + ms(400 + 379)));
        assert!(!held.running(start + ms(400 + 380)));
        assert_eq!(held.pose(start + ms(400 + 180)), leave_at(180., 1.).into());
        assert!(!held.is_silent());

        // Handed over to another icon: nothing is drawn, the room closes up from the first
        // instant, in the time it takes after the icon has gone.
        let handed = Leave::new(
            entry("stub", &[]),
            1,
            CloseAnimation::Deflate,
            1.,
            1.,
            start,
        )
        .handed_over();
        assert!(handed.is_silent() && !handed.waiting(start));
        assert_eq!(handed.pose(start).opacity, 0.);
        assert_eq!(handed.room(start), 1., "the room is whole at first");
        assert!(handed.room(start + ms(110)) < 0.2, "and closes up at once");
        assert!(handed.running(start + ms(219)));
        assert!(!handed.running(start + ms(220)));
        assert_eq!(handed.room(start + ms(220)), 0.);
    }

    #[test]
    fn the_tempo_stretches_every_answer_and_the_reference_is_the_default_duration() {
        assert!(close(tempo(600.), 1.));
        assert!(close(tempo(1_200.), 2.));
        assert!(close(tempo(300.), 0.5));
        assert!(tempo(0.) > 0., "never stands still");
        assert!(close(PRESS_MS / REFERENCE_MS, 0.25));
        assert!(close(DEFLATE_MS / REFERENCE_MS, 0.6));

        let start = Instant::now();
        // A Press at twice the tempo: 300 ms instead of 150, its bottom halfway at 150.
        let slow = press_at(2., start);
        assert!(slow.running(start + ms(299)));
        assert!(!slow.running(start + ms(300)));
        assert!(close(slow.sunk(start + ms(150)), 3.));
        // At half the tempo: 75 ms.
        let fast = press_at(0.5, start);
        assert!(!fast.running(start + ms(75)));
        assert!(close(
            fast.sunk(start + ms(37) + Duration::from_micros(500)),
            3.
        ));

        // A Deflate: 720 ms at twice the tempo, with the same look at the same share of its time.
        let slow = deflate_at_tempo(2., start);
        assert!(slow.running(start + ms(719)));
        assert!(!slow.running(start + ms(720)));
        assert_eq!(slow.pose(start + ms(360)), deflate_at(180., 1.).into());
        let fast = deflate_at_tempo(0.5, start);
        assert!(!fast.running(start + ms(180)));
        assert_eq!(fast.pose(start + ms(90)), deflate_at(180., 1.).into());

        // An icon that leaves: the whole of it, neighbours closing up included, is stretched.
        let slow = Leave::new(entry("app", &[]), 0, CloseAnimation::Deflate, 1., 2., start);
        assert!(slow.running(start + ms(759)));
        assert!(!slow.running(start + ms(760)));
        assert_eq!(
            slow.room(start + ms(320)),
            1.,
            "still whole at 160 reference ms"
        );
        assert_eq!(slow.room(start + ms(760)), 0.);
        assert_eq!(slow.pose(start + ms(360)), leave_at(180., 1.).into());
    }

    #[test]
    fn a_window_replaced_in_the_same_state_is_not_a_close() {
        // A splash screen (1) gives way to the main window (2) of the same application.
        let splash = entry("app", &[1]);
        let other = entry("other", &[3]);
        let before = [&splash, &other];
        let after = [entry("app", &[2]), other.clone()];
        assert!(closures(&before, &alive(&[2, 3]), &after).is_empty());

        // The main window opens before the splash screen goes, in two states: the second is a close
        // of the splash screen alone, the application stays with a window.
        let both = entry("app", &[1, 2]);
        let before = [&both, &other];
        let after = [entry("app", &[2]), other.clone()];
        assert_eq!(
            closures(&before, &alive(&[2, 3]), &after),
            [Closure::Stays {
                key: "app".into(),
                last: false
            }]
        );
    }

    #[test]
    fn a_stub_that_gives_way_to_the_application_proper_does_not_leave() {
        // The starter (key `stub`, window 1) is gone and the application (key `main`, window 2) is
        // there in the same state: nothing closed, nothing leaves.
        let stub = entry("stub", &[1]);
        let other = entry("other", &[3]);
        let before = [&stub, &other];
        let after = [other.clone(), entry("main", &[2])];
        assert!(closures(&before, &alive(&[2, 3]), &after).is_empty());

        // The same stub closing with no newcomer does leave.
        let after = [other.clone()];
        assert_eq!(
            closures(&before, &alive(&[3]), &after),
            [Closure::Leaves {
                key: "stub".into(),
                index: 0,
                at: 0
            }]
        );

        // An application with no window yet (a pinned one) is not a newcomer.
        let after = [other.clone(), entry("pinned", &[])];
        assert_eq!(closures(&before, &alive(&[3]), &after).len(), 1);
    }
}
