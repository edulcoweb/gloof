//! The answer of a Dock icon to a launch: from the action until the
//! application's window appears, the icon bounces, pulses or rises, or a ring ripples or an arc
//! orbits around it, as the Effect gloof-dock-app-response chooses. Without the Effect, with its
//! launch set to none, or when Windows animations are off, it stays still, with nothing waiting in
//! its place. The click on an open application and the closed window have their own module
//! (`dock_response`); the curves of all of them are `loof_style::motion`'s.
//!
//! Like an unpin, the animation follows the action, not the gesture: a click on the
//! icon, on an icon of a group's Flyout, or "New instance" / "Open" in a menu all end in the same
//! [`DockAction::Launch`](crate::dock_unpin::DockAction::Launch), which `Dock::perform` starts. The
//! launch is answered when a window of the application appears (a window the Dock did not know when
//! the launch started, or one of its windows taking the focus), or when the Effect's timeout runs
//! out. The window does not cut the animation short: the icon finishes the cycle under way and
//! plays two of them at least (a Rise counts them after its rise), see
//! [`Response::launch_end_ms`]; it then settles to rest in [`LAND_MS`], from the pose it has at the
//! end of that cycle, and nothing starts after it. A launch no window can answer (a file or a
//! folder) and the icon that arrives with its window play a single cycle. Nothing loops beyond
//! that.

use std::time::{Duration, Instant};

use loof_ipc::dock::WindowId;
use loof_style::motion::Response;

use crate::args::Edge;
use crate::dock::{Entry, EntryKind};
use crate::dock_theme::AppResponse;

pub use loof_style::motion::{LAND_MS, LaunchPose};

/// `ms` milliseconds, to the microsecond.
fn millis(ms: f32) -> Duration {
    Duration::from_micros((ms.max(0.) * 1000.).round() as u64)
}

/// A launch the Dock answers: of item `key`, until a window of it appears.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingLaunch {
    pub key: String,
    /// Windows of the application when the launch started: a new one is the answer.
    known: Vec<WindowId>,
    /// Its focused window then: another one taking the focus answers too (a single-instance
    /// application brings its existing window forward instead of opening one).
    focused: Option<WindowId>,
    started: Instant,
    /// When the launch was answered; `None` while it waits.
    answered: Option<Instant>,
    /// No window of it can ever be known (a file or a folder opens in another application), or it
    /// is there already: it plays a single cycle, then settles.
    one_shot: bool,
}

impl PendingLaunch {
    /// A launch of `entry`, as the Dock shows it when the action starts.
    pub fn new(entry: &Entry, now: Instant) -> Self {
        Self {
            key: entry.key.clone(),
            known: entry.windows.clone(),
            focused: entry.focused,
            started: now,
            answered: None,
            one_shot: entry.kind != EntryKind::Application,
        }
    }

    /// A launch whose window is already listed when the Dock learns of it (the core says that the
    /// application started right after its window showed up): it plays a single cycle, then
    /// settles, as for an item no window can answer.
    pub fn acknowledging(entry: &Entry, now: Instant) -> Self {
        Self {
            one_shot: true,
            ..Self::new(entry, now)
        }
    }

    /// Still waiting for a window.
    pub fn waiting(&self) -> bool {
        self.answered.is_none() && !self.one_shot
    }

    /// The state the core publishes for the application shows the window of this launch.
    pub fn answered_by(&self, entry: &Entry) -> bool {
        entry.windows.iter().any(|id| !self.known.contains(id))
            || entry
                .focused
                .is_some_and(|focused| Some(focused) != self.focused)
    }

    /// Follows the item the launch is about: `entry` as the Dock shows it now, `None` when the
    /// item left the Dock (unpinned, or its last window closed). A window that appears or takes the
    /// focus answers the launch; an item that is gone ends it, since nothing will ever answer.
    pub fn advance(&mut self, entry: Option<&Entry>, now: Instant) {
        if !self.waiting() {
            return;
        }
        if entry.is_none_or(|entry| self.answered_by(entry)) {
            self.answer(now);
        }
    }

    /// The window appeared at `now`: the icon finishes its cycle, then settles.
    pub fn answer(&mut self, now: Instant) {
        self.answered.get_or_insert(now);
    }

    /// When the launch ends and the icon starts to settle: the end of the cycle under way when the
    /// window appeared or, if it did not, when the timeout ran out, and not before the
    /// two cycles have been played ([`Response::launch_end_ms`]). A launch no window can
    /// answer ends after one cycle, never beyond the timeout.
    pub fn ends_at(&self, effect: &AppResponse) -> Instant {
        let since =
            |at: Instant| at.saturating_duration_since(self.started).as_micros() as f32 / 1000.;
        let timeout_ms = effect.timeout_s.max(0.) * 1000.;
        let motion: Response = effect.motion(0.);
        let end_ms = if self.one_shot {
            motion.one_shot_ms(effect.launch).min(timeout_ms)
        } else {
            let answered_ms = self
                .answered
                .map_or(timeout_ms, |at| since(at).min(timeout_ms));
            motion.launch_end_ms(effect.launch, answered_ms)
        };
        self.started + millis(end_ms)
    }

    /// When the animation is over: [`LAND_MS`] after it ended.
    pub fn over_at(&self, effect: &AppResponse) -> Instant {
        self.ends_at(effect) + millis(LAND_MS)
    }

    /// Still drawn at `now`.
    pub fn running(&self, effect: &AppResponse, now: Instant) -> bool {
        now < self.over_at(effect)
    }

    /// How the icon is drawn at `now`, `None` once the animation is over. A ring goes as far as
    /// `room` logical pixels from the icon (see [`Response::within`]).
    pub fn pose(&self, effect: &AppResponse, room: f32, now: Instant) -> Option<LaunchPose> {
        let since =
            |at: Instant| at.saturating_duration_since(self.started).as_micros() as f32 / 1000.;
        let motion: Response = effect.motion(room);
        motion.launch_frame(effect.launch, since(now), Some(since(self.ends_at(effect))))
    }
}

/// The translation, in logical pixels, that lifts an icon `lift` away from the screen `edge`, into
/// the screen.
pub fn away_from_edge(edge: Edge, lift: f32) -> (f32, f32) {
    match edge {
        Edge::Bottom => (0., -lift),
        Edge::Top => (0., lift),
        Edge::Left => (lift, 0.),
        Edge::Right => (-lift, 0.),
    }
}

/// The offset, `(x, y)` in logical pixels, that moves an icon `slide` pixels along the Dock, toward
/// its end (to the right on a Dock at the top or the bottom, downward on a Dock at a side): the
/// shake of a Wiggle.
pub fn along_edge(edge: Edge, slide: f32) -> (f32, f32) {
    match edge {
        Edge::Bottom | Edge::Top => (slide, 0.),
        Edge::Left | Edge::Right => (0., slide),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_style::LaunchAnimation;

    fn effect(launch: LaunchAnimation) -> AppResponse {
        AppResponse {
            launch,
            color: loof_style::Rgba::new(0.78, 0.53, 0.83, 1.),
            duration_ms: 500.,
            ..AppResponse::default()
        }
    }

    const ROOM: f32 = 9.;

    fn entry(windows: &[WindowId], focused: Option<WindowId>) -> Entry {
        Entry {
            contrast: Default::default(),
            key: "app".into(),
            label: "App".into(),
            icon: None,
            windows: windows.to_vec(),
            focused,
            minimized: Vec::new(),
            pinned: true,
            items: Vec::new(),
            kind: EntryKind::Application,
        }
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// `at` after `start`, in milliseconds.
    fn since(start: Instant, at: Instant) -> f32 {
        (at - start).as_secs_f32() * 1000.
    }

    const PRESETS: [LaunchAnimation; 5] = [
        LaunchAnimation::Bounce,
        LaunchAnimation::Pulse,
        LaunchAnimation::Rise,
        LaunchAnimation::Ripple,
        LaunchAnimation::Orbit,
    ];

    /// The length of the cycles of `preset` at the duration of [`effect`] (500 ms, a tempo of 5/6):
    /// 500 ms for a Bounce and a Pulse, 1 s for a Rise and an Orbit, 916.67 ms for a Ripple.
    fn cycle(preset: LaunchAnimation) -> f32 {
        match preset {
            LaunchAnimation::Bounce | LaunchAnimation::Pulse => 500.,
            LaunchAnimation::Rise | LaunchAnimation::Orbit => 1_000.,
            LaunchAnimation::Ripple => 11_000. / 12.,
            LaunchAnimation::None => 0.,
        }
    }

    /// The 250 ms that a Rise rises for before its first cycle; nothing for the others.
    fn lead(preset: LaunchAnimation) -> f32 {
        if preset == LaunchAnimation::Rise {
            250.
        } else {
            0.
        }
    }

    #[test]
    fn the_intensity_scales_the_travel_of_a_launch_and_none_draws_nothing() {
        let mut effect = effect(LaunchAnimation::Bounce);
        effect.intensity = 1.5;
        assert!((effect.launch_height() - 15.).abs() < 1e-4);
        let start = Instant::now();
        let launch = PendingLaunch::new(&entry(&[], None), start);
        // Halfway through a 500 ms hop: the whole (scaled) height.
        let pose = launch.pose(&effect, ROOM, start + ms(250)).unwrap();
        assert!((pose.lift - 15.).abs() < 1e-3, "{pose:?}");

        let none = self::effect(LaunchAnimation::None);
        for at in [0, 250, 900] {
            assert_eq!(launch.pose(&none, ROOM, start + ms(at)), None);
        }
    }

    #[test]
    fn every_preset_has_its_own_pose_with_the_common_duration_scaling_its_cycle() {
        let start = Instant::now();
        let launch = PendingLaunch::new(&entry(&[], None), start);
        // A 500 ms duration is a tempo of 5/6: a Rise rises in 250 ms, to five pixels.
        let rise = launch
            .pose(&effect(LaunchAnimation::Rise), ROOM, start + ms(250))
            .unwrap();
        assert!((rise.lift - 5.).abs() < 1e-3, "{rise:?}");
        // A Ripple's ring is out at the end of its 917 ms cycle; before, it spreads.
        let ripple = launch
            .pose(&effect(LaunchAnimation::Ripple), ROOM, start + ms(450))
            .unwrap();
        let ring = ripple.ring.unwrap();
        assert!(
            ring.outset > 0. && ring.outset <= ROOM && ring.closed(),
            "{ring:?}"
        );
        assert_eq!(ripple.lift, 0., "the icon does not move");
        // An Orbit's arc is at a quarter of its turn (1 s) after 250 ms, a quarter of the outline.
        let orbit = launch
            .pose(&effect(LaunchAnimation::Orbit), ROOM, start + ms(250))
            .unwrap()
            .ring
            .unwrap();
        assert!((orbit.head - 90.).abs() < 1e-2 && (orbit.sweep - 90.).abs() < 1e-3);
        // The room is the Dock's: a narrower one holds the ring closer.
        let narrow = launch
            .pose(&effect(LaunchAnimation::Ripple), 2., start + ms(900))
            .unwrap()
            .ring
            .unwrap();
        assert!(narrow.outset <= 2. + 1e-4);
    }

    #[test]
    fn a_hop_heads_into_the_screen_whatever_the_edge() {
        assert_eq!(away_from_edge(Edge::Bottom, 8.), (0., -8.));
        assert_eq!(away_from_edge(Edge::Top, 8.), (0., 8.));
        assert_eq!(away_from_edge(Edge::Left, 8.), (8., 0.));
        assert_eq!(away_from_edge(Edge::Right, 8.), (-8., 0.));
    }

    /// A shake runs along the Dock, whatever its edge: across a Dock at the top or the bottom, down a
    /// Dock at a side.
    #[test]
    fn a_shake_runs_along_the_dock_whatever_the_edge() {
        assert_eq!(along_edge(Edge::Bottom, 3.), (3., 0.));
        assert_eq!(along_edge(Edge::Top, -3.), (-3., 0.));
        assert_eq!(along_edge(Edge::Left, 3.), (0., 3.));
        assert_eq!(along_edge(Edge::Right, -3.), (0., -3.));
        // Along and away from the edge are the two axes of the icon, never the same one.
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            let (along, away) = (along_edge(edge, 1.), away_from_edge(edge, 1.));
            assert_eq!(along.0 * away.0 + along.1 * away.1, 0., "{edge:?}");
        }
    }

    #[test]
    fn a_new_window_or_the_focus_answers_the_launch() {
        let start = Instant::now();
        let idle = PendingLaunch::new(&entry(&[], None), start);
        assert!(idle.waiting());
        assert!(!idle.answered_by(&entry(&[], None)));
        assert!(idle.answered_by(&entry(&[7], None)));

        // "New instance" of a running application: its known windows do not count.
        let running = PendingLaunch::new(&entry(&[3, 4], Some(3)), start);
        assert!(!running.answered_by(&entry(&[3, 4], Some(3))));
        assert!(
            !running.answered_by(&entry(&[3], Some(3))),
            "a window closing"
        );
        assert!(running.answered_by(&entry(&[3, 4, 9], Some(3))));
        // A single-instance application brings its other window forward.
        assert!(running.answered_by(&entry(&[3, 4], Some(4))));
        assert!(!running.answered_by(&entry(&[3, 4], None)));
    }

    #[test]
    fn the_window_does_not_cut_the_animation_the_cycle_ends_then_the_icon_settles_in_120_ms() {
        let start = Instant::now();
        for preset in PRESETS {
            let effect = effect(preset);
            let mut launch = PendingLaunch::new(&entry(&[], None), start);
            // Waiting: every cycle until the timeout, which ends the cycle under way.
            assert!(launch.ends_at(&effect) >= start + ms(9_990));
            assert!(launch.pose(&effect, ROOM, start + ms(1_250)).is_some());

            // Answered at 100 ms, long before two cycles are played: the animation goes on to the
            // end of its second cycle (a Rise counts them after its rise), where the settling
            // starts, and a later answer changes nothing.
            launch.answer(start + ms(100));
            launch.answer(start + ms(4_000));
            assert!(!launch.waiting());
            let end = launch.ends_at(&effect);
            let expected = lead(preset) + 2. * cycle(preset);
            assert!(
                (since(start, end) - expected).abs() < 0.01,
                "{preset:?}: two cycles, {}",
                since(start, end)
            );
            assert_eq!(launch.over_at(&effect), end + ms(120));
            // Still the waiting pose at 300 ms, window or not.
            assert_eq!(
                launch.pose(&effect, ROOM, start + ms(300)),
                Some(effect.motion(ROOM).launch(preset, 300.)),
                "{preset:?}"
            );
            // No jump where the settling starts, then monotonic toward rest, rest after 120 ms.
            let before = launch.pose(&effect, ROOM, end - ms(1)).unwrap();
            let at = launch.pose(&effect, ROOM, end).unwrap();
            assert!(
                (at.lift - before.lift).abs() < 0.2,
                "{preset:?} continues, no jump"
            );
            assert!((at.grow - before.grow).abs() < 0.2, "{preset:?}");
            let halfway = launch.pose(&effect, ROOM, end + ms(60)).unwrap();
            assert!(halfway.lift <= at.lift + 1e-4 && halfway.grow <= at.grow + 1e-4);
            assert!(launch.running(&effect, end + ms(119)));
            assert!(!launch.running(&effect, end + ms(120)));
            assert!(
                launch.pose(&effect, ROOM, end + ms(120)).is_none(),
                "{preset:?}"
            );
            assert!(launch.pose(&effect, ROOM, end + ms(3_000)).is_none());
        }
    }

    #[test]
    fn a_window_in_the_middle_of_the_third_cycle_ends_it_at_the_end_of_the_third() {
        let start = Instant::now();
        let ends = |preset, answered| {
            let mut launch = PendingLaunch::new(&entry(&[], None), start);
            launch.answer(start + ms(answered));
            launch.ends_at(&effect(preset))
        };
        // A Bounce hops every 500 ms at this duration, two hops at least.
        for (answered, end) in [
            (100, 1_000),
            (999, 1_000),
            (1_000, 1_000),
            (1_001, 1_500),
            (1_200, 1_500),
            (2_300, 2_500),
        ] {
            assert_eq!(
                ends(LaunchAnimation::Bounce, answered),
                start + ms(end),
                "answered at {answered}"
            );
        }
        // A Rise counts its cycles (1 s here) after its rise (250 ms): two of them at least.
        for (answered, end) in [(100, 2_250), (2_250, 2_250), (2_255, 3_250), (3_000, 3_250)] {
            assert_eq!(
                ends(LaunchAnimation::Rise, answered),
                start + ms(end),
                "a Rise answered at {answered}"
            );
        }
        // An Orbit turns in 1 s.
        assert_eq!(ends(LaunchAnimation::Orbit, 1_500), start + ms(2_000));
        assert_eq!(ends(LaunchAnimation::Orbit, 2_500), start + ms(3_000));
        // None draws nothing and has nothing to finish.
        let none = effect(LaunchAnimation::None);
        let mut launch = PendingLaunch::new(&entry(&[], None), start);
        launch.answer(start + ms(100));
        assert_eq!(launch.ends_at(&none), start + ms(100));
        assert_eq!(launch.pose(&none, ROOM, start + ms(50)), None);
    }

    #[test]
    fn a_bounce_in_the_air_when_the_window_appears_finishes_its_hop_then_lands_from_the_ground() {
        let effect = effect(LaunchAnimation::Bounce);
        let start = Instant::now();
        let mut launch = PendingLaunch::new(&entry(&[], None), start);
        // 1 250 ms is the top of the third 500 ms hop: 10 px. The window shows then.
        launch.answer(start + ms(1_250));
        let top = launch.pose(&effect, ROOM, start + ms(1_250)).unwrap();
        assert!((top.lift - 10.).abs() < 1e-3);
        // The hop goes on to its end, at 1 500 ms, as if nothing had happened: 7.5 px at 1 375 ms.
        let falling = launch.pose(&effect, ROOM, start + ms(1_375)).unwrap();
        assert!((falling.lift - 7.5).abs() < 1e-3, "{falling:?}");
        // It lands on the ground, so there is nothing left to settle.
        let landed = launch.pose(&effect, ROOM, start + ms(1_500)).unwrap();
        assert!(landed.lift.abs() < 1e-3, "{landed:?}");
        assert!(launch.running(&effect, start + ms(1_619)));
        assert!(launch.pose(&effect, ROOM, start + ms(1_620)).is_none());
    }

    #[test]
    fn a_rise_settles_from_its_height_once_its_cycles_are_played() {
        let effect = effect(LaunchAnimation::Rise);
        let start = Instant::now();
        let mut launch = PendingLaunch::new(&entry(&[], None), start);
        launch.answer(start + ms(100));
        // 250 ms of rise, then two 1 s breaths: the end of a breath is the risen height (5 px).
        assert_eq!(launch.ends_at(&effect), start + ms(2_250));
        let end = launch.pose(&effect, ROOM, start + ms(2_250)).unwrap();
        assert!((end.lift - 5.).abs() < 1e-3, "{end:?}");
        // From there to rest in 120 ms (cubic ease-out): seven eighths of the way after 60 ms.
        let half = launch.pose(&effect, ROOM, start + ms(2_310)).unwrap();
        assert!((half.lift - 5. * 0.125).abs() < 1e-3, "{half:?}");
        assert!(launch.pose(&effect, ROOM, start + ms(2_370)).is_none());
    }

    #[test]
    fn a_ripple_is_out_and_gone_where_its_last_cycle_ends() {
        let effect = effect(LaunchAnimation::Ripple);
        let start = Instant::now();
        let mut launch = PendingLaunch::new(&entry(&[], None), start);
        launch.answer(start + ms(100));
        // Two rings of 916.67 ms: the second one has faded out at the end, the settling does not
        // bring a new one.
        let end = launch.ends_at(&effect);
        assert!((since(start, end) - 2. * cycle(LaunchAnimation::Ripple)).abs() < 0.01);
        let at = launch.pose(&effect, ROOM, end).unwrap();
        assert!(
            at.ring.is_none_or(|ring| ring.opacity < 0.01),
            "no ring at the end: {at:?}"
        );
    }

    #[test]
    fn advance_answers_once_on_a_window_a_focus_or_a_vanished_item() {
        let effect = effect(LaunchAnimation::Bounce);
        let start = Instant::now();
        let running = entry(&[3], Some(3));

        // Nothing changes: it keeps waiting, every cycle until the timeout.
        let mut launch = PendingLaunch::new(&running, start);
        launch.advance(Some(&running), start + ms(100));
        assert!(launch.waiting());

        // A new window answers; a later advance (even with a vanished item) keeps the first answer.
        // At 700 ms the second hop (500 ms hops) is under way, and two at least are played.
        launch.advance(Some(&entry(&[3, 9], Some(3))), start + ms(700));
        assert!(!launch.waiting());
        launch.advance(None, start + ms(3_000));
        assert_eq!(launch.ends_at(&effect), start + ms(1_000));
        assert_eq!(launch.over_at(&effect), start + ms(1_120));

        // The focus moving to another window answers too, and two hops are played at least.
        let mut focus = PendingLaunch::new(&running, start);
        focus.advance(Some(&entry(&[3, 4], Some(4))), start + ms(250));
        assert_eq!(focus.over_at(&effect), start + ms(1_120));

        // The item left the Dock (unpinned while it launched) in the middle of the fourth hop: it
        // ends there, since nothing will ever answer, at the end of that hop.
        let mut gone = PendingLaunch::new(&entry(&[], None), start);
        gone.advance(None, start + ms(1_600));
        assert!(!gone.waiting());
        assert_eq!(gone.over_at(&effect), start + ms(2_120));
    }

    #[test]
    fn a_window_closing_does_not_answer_and_a_path_has_nothing_to_follow() {
        let start = Instant::now();
        let mut launch = PendingLaunch::new(&entry(&[3, 4], Some(3)), start);
        launch.advance(Some(&entry(&[3], Some(3))), start + ms(100));
        launch.advance(Some(&entry(&[3], None)), start + ms(200));
        assert!(launch.waiting(), "a closed window is not the launched one");

        let mut file = entry(&[], None);
        file.kind = EntryKind::File;
        let mut path = PendingLaunch::new(&file, start);
        assert!(!path.waiting(), "no window of a file is ever known");
        path.advance(None, start + ms(900));
        // Its single cycle (500 ms for a Pulse at this duration), then the settling: the two
        // cycles of a launch that waits do not apply to it.
        assert_eq!(
            path.over_at(&effect(LaunchAnimation::Pulse)),
            start + ms(620),
            "its single cycle is not extended"
        );
        assert!(
            path.pose(&effect(LaunchAnimation::Pulse), ROOM, start + ms(300))
                .is_some()
        );
        // A Rise plays its rise and one breath: 250 ms + 1 s at this duration.
        let rise = path.ends_at(&effect(LaunchAnimation::Rise)) - start;
        assert!((rise.as_secs_f32() - 1.25).abs() < 1e-3, "{rise:?}");
        // And never beyond the timeout.
        let mut brief = effect(LaunchAnimation::Orbit);
        brief.timeout_s = 0.5;
        assert_eq!(path.ends_at(&brief), start + ms(500));
    }

    #[test]
    fn an_acknowledging_launch_plays_one_cycle_and_settles_whatever_the_window_does() {
        let effect = effect(LaunchAnimation::Pulse);
        let start = Instant::now();
        let mut launch = PendingLaunch::acknowledging(&entry(&[3], Some(3)), start);
        assert!(
            !launch.waiting(),
            "its window is there: nothing to wait for"
        );
        // A single cycle (500 ms for a Pulse at this duration), then the settling.
        assert_eq!(launch.over_at(&effect), start + ms(620));
        assert!(launch.pose(&effect, ROOM, start + ms(300)).is_some());
        // Another window, or the focus, changes nothing: it was not waiting.
        launch.advance(Some(&entry(&[3, 9], Some(9))), start + ms(100));
        assert_eq!(launch.over_at(&effect), start + ms(620));
        // Never longer than the timeout.
        let mut brief = effect;
        brief.timeout_s = 0.2;
        assert_eq!(launch.ends_at(&brief), start + ms(200));
    }

    #[test]
    fn a_launch_plays_two_cycles_however_early_the_window_shows_whoever_started_it() {
        let effect = effect(LaunchAnimation::Pulse);
        let start = Instant::now();
        // The window shows after 100 ms, for a click as for a start the core told: both go on to
        // the end of the second cycle (500 ms each for a Pulse at this duration), then settle.
        let mut launch = PendingLaunch::new(&entry(&[], None), start);
        launch.advance(Some(&entry(&[7], None)), start + ms(100));
        assert!(!launch.waiting());
        assert_eq!(launch.ends_at(&effect), start + ms(1_000));
        assert_eq!(launch.over_at(&effect), start + ms(1_120));

        // A window that takes longer finishes the cycle it came in.
        let mut late = PendingLaunch::new(&entry(&[], None), start);
        late.advance(Some(&entry(&[7], None)), start + ms(2_300));
        assert_eq!(late.ends_at(&effect), start + ms(2_500));

        // The timeout is rounded up to the end of the cycle under way too, and two cycles are
        // played whatever the timeout.
        let waiting = PendingLaunch::new(&entry(&[], None), start);
        let mut brief = effect;
        brief.timeout_s = 1.3;
        assert_eq!(waiting.ends_at(&brief), start + ms(1_500));
        brief.timeout_s = 0.3;
        assert_eq!(waiting.ends_at(&brief), start + ms(1_000));
    }

    #[test]
    fn a_launch_left_unanswered_ends_its_cycle_at_the_timeout_then_settles() {
        for preset in PRESETS {
            let effect = effect(preset);
            let start = Instant::now();
            let mut launch = PendingLaunch::new(&entry(&[], None), start);
            // The end of the cycle under way at 10 s: 10 s itself for a Bounce, a Pulse and an
            // Orbit (500 ms and 1 s cycles), 10.25 s for a Rise (250 ms, then 10 breaths of 1 s),
            // 11 rings of a Ripple at 10.083 s.
            let end = launch.ends_at(&effect);
            let expected = match preset {
                LaunchAnimation::Rise => 10_250.,
                LaunchAnimation::Ripple => 11. * cycle(preset),
                _ => 10_000.,
            };
            assert!(
                (since(start, end) - expected).abs() < 0.01,
                "{preset:?}: {}",
                since(start, end)
            );
            assert!(launch.running(&effect, start + ms(9_999)));
            assert!(launch.running(&effect, end - ms(1)));
            assert!(launch.running(&effect, end + ms(119)), "settling");
            assert!(!launch.running(&effect, end + ms(120)));
            assert!(launch.pose(&effect, ROOM, end + ms(120)).is_none());
            // A window after the timeout does not bring the animation back, nor extend it.
            launch.answer(start + ms(12_000));
            assert_eq!(launch.ends_at(&effect), end);
        }
    }

    #[test]
    fn a_window_at_once_starts_from_rest_and_a_zero_timeout_still_plays_two_cycles() {
        let effect = effect(LaunchAnimation::Bounce);
        let start = Instant::now();
        let mut launch = PendingLaunch::new(&entry(&[], None), start);
        launch.answer(start);
        assert_eq!(launch.over_at(&effect), start + ms(1_120));
        assert!(launch.pose(&effect, ROOM, start).unwrap().at_rest());
        assert!(
            !launch
                .pose(&effect, ROOM, start + ms(250))
                .unwrap()
                .at_rest()
        );

        let mut instant = effect;
        instant.timeout_s = 0.;
        let waiting = PendingLaunch::new(&entry(&[], None), start);
        assert_eq!(waiting.over_at(&instant), start + ms(1_120));
    }
}
