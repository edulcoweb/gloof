//! The reading rule of animated previews: when a card of a [`crate::preview_cards::PreviewCards`]
//! grid plays its demonstration, and when it stays still. Pure logic over a clock the caller owns:
//! no window, no GPUI, nothing that sleeps.
//!
//! The rule, the calmest that still shows what a choice does:
//!
//! 1. **Hover or keyboard focus** on a card plays its demonstration once. One demonstration runs at
//!    a time in a grid: pointing at another card interrupts it, and it ends by itself.
//! 2. **The selected card** plays when the grid arrives in view ([`ARRIVAL_DELAY`] after it does)
//!    and at each new selection, then [`MAX_PLAYS`] times in all, [`REPEAT_EVERY`] apart, and rests.
//!    The count is that of the visit to the page: a grid that leaves the view stops, and one that
//!    comes back only plays what it still owes of the three, never more. The grid is forgotten with
//!    the page.
//! 3. **Reduced motion**: nothing plays, a card shows its final state ([`Playhead::Reduced`]).
//! 4. A change of the settings the previews depend on (`replay` in [`Input`]) plays the selected
//!    card (or the one that plays) again, [`RESTART_DELAY`] after the last change, so that dragging
//!    a slider plays one demonstration, not one per step.
//!
//! The caller feeds [`Playback::advance`] each frame it draws, and asks [`Playback::wake`] what to
//! do next: draw the next frame (a demonstration runs), wake up at a given time (a replay is
//! scheduled), or sleep for good. Nothing asks for a frame while nothing plays.

use std::time::Duration;

/// Time since the origin of the grid's clock.
pub type Time = Duration;

/// The automatic replays of the selected card start this far apart.
pub const REPEAT_EVERY: Duration = Duration::from_secs(6);
/// The selected card plays this many times in all (its arrival or its selection counts as one),
/// then rests.
pub const MAX_PLAYS: u8 = 3;
/// An automatic replay never starts sooner than this after the previous demonstration ended.
pub const MIN_REST: Duration = Duration::from_millis(1_500);
/// A grid that comes into view waits this long before its selected card plays.
pub const ARRIVAL_DELAY: Duration = Duration::from_millis(300);
/// A change of the settings replays the previews this long after the last change.
pub const RESTART_DELAY: Duration = Duration::from_millis(160);

/// Where the demonstration of a card stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playhead {
    /// Not playing: the card shows its starting state.
    Rest,
    /// Playing, this long after it began.
    Playing(Duration),
    /// Reduced motion: the card shows its final state, whatever the demonstration.
    Reduced,
}

impl Playhead {
    /// The time into the demonstration, if it plays.
    pub fn elapsed(self) -> Option<Duration> {
        match self {
            Self::Playing(elapsed) => Some(elapsed),
            _ => None,
        }
    }
}

/// What the caller does next, once a frame is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// A demonstration runs: draw the next frame.
    Frames,
    /// Nothing moves before this long from now, then call [`Playback::advance`] again.
    After(Duration),
    /// Nothing is scheduled.
    Idle,
}

/// What the grid knows at each frame.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    /// The index of the selected card.
    pub selected: Option<usize>,
    /// Is the grid in view?
    pub visible: bool,
    /// Does the system ask for reduced motion?
    pub reduced: bool,
    /// A value that changes when the settings the previews depend on change.
    pub replay: u64,
    /// How long the demonstration of each card lasts; a card with none (zero) never plays.
    pub lengths: &'a [Duration],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Demo {
    card: usize,
    started: Time,
    length: Duration,
}

impl Demo {
    fn ends(&self) -> Time {
        self.started + self.length
    }
}

/// The state of the reading rule of one grid.
#[derive(Clone, Debug, Default)]
pub struct Playback {
    reduced: bool,
    visible: bool,
    /// The selection the rule has seen; `None` before the grid has arrived.
    seen: Option<Option<usize>>,
    replay: Option<u64>,
    demo: Option<Demo>,
    /// When the selected card plays next by itself.
    next: Option<Time>,
    /// How many times the selected card has played since its arrival or selection: the count of
    /// the visit to the page, kept when the grid leaves the view.
    plays: u8,
    /// When the previews replay after a change of the settings.
    restart: Option<Time>,
}

impl Playback {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes in what the grid knows at `now`, then moves the rule on: ends a finished demonstration,
    /// starts a replay that is due.
    pub fn advance(&mut self, input: &Input, now: Time) {
        if input.reduced != self.reduced {
            self.reduced = input.reduced;
            self.clear();
        }
        if self.reduced {
            // Nothing plays; when motion comes back the grid starts over, as if it had just arrived.
            self.visible = false;
            self.seen = None;
            self.replay = Some(input.replay);
            return;
        }
        if !input.visible {
            if self.visible {
                // It stops where it is; the count of plays is kept for its return.
                self.visible = false;
                self.demo = None;
                self.next = None;
                self.restart = None;
            }
            self.replay = Some(input.replay);
            return;
        }
        if !self.visible {
            // The grid comes into view: the selected card plays after a short wait, as many times
            // as it still owes: all of them on a first arrival (or if the selection changed while
            // the grid was away), the rest of the three on a return.
            self.visible = true;
            self.demo = None;
            self.next = None;
            self.restart = None;
            if self.seen != Some(input.selected) {
                self.plays = 0;
            }
            self.seen = Some(input.selected);
            self.replay = Some(input.replay);
            if self.plays < MAX_PLAYS
                && input
                    .selected
                    .is_some_and(|card| length_of(input, card) > Duration::ZERO)
            {
                self.next = Some(now + ARRIVAL_DELAY);
            }
        } else if self.seen != Some(input.selected) {
            // A new selection plays at once and starts a new count.
            self.seen = Some(input.selected);
            self.next = None;
            self.plays = 0;
            if let Some(card) = input.selected
                && length_of(input, card) > Duration::ZERO
            {
                self.play(card, input, now);
                self.plays = 1;
                self.schedule(now, now + length_of(input, card));
            }
        }
        if self.replay != Some(input.replay) {
            if self.replay.is_some() {
                self.restart = Some(now + RESTART_DELAY);
            }
            self.replay = Some(input.replay);
        }
        // A demonstration that is over.
        if self.demo.is_some_and(|demo| now >= demo.ends()) {
            self.demo = None;
        }
        // A replay after a change of the settings: the card that plays, else the selected one.
        if self.restart.is_some_and(|due| now >= due) {
            self.restart = None;
            if let Some(card) = self
                .demo
                .map(|demo| demo.card)
                .or(input.selected)
                .filter(|card| length_of(input, *card) > Duration::ZERO)
            {
                self.play(card, input, now);
            }
        }
        // The selected card plays by itself, when nothing else plays.
        if self.demo.is_none()
            && self.next.is_some_and(|due| now >= due)
            && let Some(card) = input
                .selected
                .filter(|card| length_of(input, *card) > Duration::ZERO)
        {
            self.play(card, input, now);
            self.plays = self.plays.saturating_add(1);
            self.schedule(now, now + length_of(input, card));
        } else if self.demo.is_none() && self.next.is_some_and(|due| now >= due) {
            self.next = None;
        }
    }

    /// The pointer enters the card, or the keyboard focus reaches it: its demonstration plays,
    /// unless it already does. Pointing at another card interrupts the one that plays.
    pub fn point_at(&mut self, card: usize, input: &Input, now: Time) {
        if self.reduced || !self.visible || length_of(input, card) == Duration::ZERO {
            return;
        }
        if self
            .demo
            .is_some_and(|demo| demo.card == card && now < demo.ends())
        {
            return;
        }
        self.play(card, input, now);
    }

    /// Where the demonstration of `card` stands at `now`.
    pub fn playhead(&self, card: usize, now: Time) -> Playhead {
        if self.reduced {
            return Playhead::Reduced;
        }
        match self.demo {
            Some(demo) if demo.card == card && now >= demo.started && now < demo.ends() => {
                Playhead::Playing(now - demo.started)
            }
            _ => Playhead::Rest,
        }
    }

    /// What to do once the frame of `now` is drawn.
    pub fn wake(&self, now: Time) -> Wake {
        if self.demo.is_some_and(|demo| now < demo.ends()) {
            return Wake::Frames;
        }
        let due = [self.next, self.restart].into_iter().flatten().min();
        match due {
            Some(due) if due > now => Wake::After(due - now),
            // Due already: one more frame runs the rule.
            Some(_) => Wake::Frames,
            None => Wake::Idle,
        }
    }

    /// Is a demonstration running at `now`?
    pub fn playing(&self, now: Time) -> bool {
        self.demo.is_some_and(|demo| now < demo.ends())
    }

    fn clear(&mut self) {
        self.demo = None;
        self.next = None;
        self.restart = None;
        self.plays = 0;
    }

    fn play(&mut self, card: usize, input: &Input, now: Time) {
        let length = length_of(input, card);
        self.demo = (length > Duration::ZERO).then_some(Demo {
            card,
            started: now,
            length,
        });
    }

    /// The next automatic play of the selected card: [`REPEAT_EVERY`] after this one began, and not
    /// before it has rested; none once it has played [`MAX_PLAYS`] times.
    fn schedule(&mut self, started: Time, ended: Time) {
        self.next =
            (self.plays < MAX_PLAYS).then(|| (started + REPEAT_EVERY).max(ended + MIN_REST));
    }
}

fn length_of(input: &Input, card: usize) -> Duration {
    input.lengths.get(card).copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENGTH: Duration = Duration::from_millis(2_000);

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn input(selected: Option<usize>, lengths: &[Duration]) -> Input<'_> {
        Input {
            selected,
            visible: true,
            reduced: false,
            replay: 0,
            lengths,
        }
    }

    const THREE: [Duration; 3] = [LENGTH, LENGTH, LENGTH];

    #[test]
    fn a_grid_that_has_never_been_seen_plays_nothing_until_it_arrives() {
        let mut rule = Playback::new();
        let hidden = Input {
            visible: false,
            ..input(Some(1), &THREE)
        };
        rule.advance(&hidden, ms(0));
        assert_eq!(rule.wake(ms(0)), Wake::Idle);
        assert_eq!(rule.playhead(1, ms(0)), Playhead::Rest);
        rule.point_at(0, &hidden, ms(10));
        assert_eq!(
            rule.playhead(0, ms(10)),
            Playhead::Rest,
            "hover needs a view"
        );
    }

    #[test]
    fn the_selected_card_plays_when_the_grid_arrives_then_three_times_and_rests() {
        let mut rule = Playback::new();
        let input = input(Some(1), &THREE);
        rule.advance(&input, ms(1_000));
        assert_eq!(rule.wake(ms(1_000)), Wake::After(ARRIVAL_DELAY));
        assert_eq!(rule.playhead(1, ms(1_100)), Playhead::Rest);
        // 1st play, after the arrival delay.
        rule.advance(&input, ms(1_300));
        assert_eq!(rule.playhead(1, ms(1_800)), Playhead::Playing(ms(500)));
        assert_eq!(rule.playhead(0, ms(1_800)), Playhead::Rest);
        assert_eq!(rule.wake(ms(1_800)), Wake::Frames);
        // It ends by itself; the next one is 6 s after the first began.
        rule.advance(&input, ms(3_300));
        assert_eq!(rule.playhead(1, ms(3_300)), Playhead::Rest);
        assert_eq!(rule.wake(ms(3_300)), Wake::After(ms(4_000)));
        // 2nd and 3rd plays.
        rule.advance(&input, ms(7_300));
        assert_eq!(rule.playhead(1, ms(7_300)), Playhead::Playing(ms(0)));
        rule.advance(&input, ms(9_300));
        assert_eq!(rule.wake(ms(9_300)), Wake::After(ms(4_000)));
        rule.advance(&input, ms(13_300));
        assert_eq!(rule.playhead(1, ms(13_300)), Playhead::Playing(ms(0)));
        // Then it rests for good.
        rule.advance(&input, ms(15_300));
        assert_eq!(rule.playhead(1, ms(15_300)), Playhead::Rest);
        assert_eq!(rule.wake(ms(15_300)), Wake::Idle);
        rule.advance(&input, ms(60_000));
        assert_eq!(rule.wake(ms(60_000)), Wake::Idle);
    }

    #[test]
    fn a_selection_plays_at_once_and_starts_a_new_count() {
        let mut rule = Playback::new();
        rule.advance(&input(Some(0), &THREE), ms(0));
        rule.advance(&input(Some(0), &THREE), ms(300));
        rule.advance(&input(Some(0), &THREE), ms(2_300));
        // The user picks another card: it plays now, the schedule is its own.
        rule.advance(&input(Some(2), &THREE), ms(3_000));
        assert_eq!(rule.playhead(2, ms(3_000)), Playhead::Playing(ms(0)));
        assert_eq!(rule.playhead(0, ms(3_000)), Playhead::Rest);
        rule.advance(&input(Some(2), &THREE), ms(5_000));
        assert_eq!(rule.wake(ms(5_000)), Wake::After(ms(4_000)));
        // Three plays after the selection, not after the arrival.
        rule.advance(&input(Some(2), &THREE), ms(9_000));
        assert!(rule.playing(ms(9_000)));
        rule.advance(&input(Some(2), &THREE), ms(15_000));
        assert!(rule.playing(ms(15_000)));
        rule.advance(&input(Some(2), &THREE), ms(17_000));
        assert_eq!(rule.wake(ms(17_000)), Wake::Idle);
    }

    #[test]
    fn hovering_a_card_plays_it_once_and_another_card_interrupts_it() {
        let mut rule = Playback::new();
        let input = input(None, &THREE);
        rule.advance(&input, ms(0));
        rule.point_at(0, &input, ms(100));
        assert_eq!(rule.playhead(0, ms(600)), Playhead::Playing(ms(500)));
        // Pointing again at the card that plays changes nothing.
        rule.point_at(0, &input, ms(700));
        assert_eq!(rule.playhead(0, ms(700)), Playhead::Playing(ms(600)));
        // Another card takes over.
        rule.point_at(2, &input, ms(900));
        assert_eq!(rule.playhead(0, ms(900)), Playhead::Rest);
        assert_eq!(rule.playhead(2, ms(900)), Playhead::Playing(ms(0)));
        // It ends by itself and nothing is scheduled.
        rule.advance(&input, ms(3_000));
        assert_eq!(rule.playhead(2, ms(3_000)), Playhead::Rest);
        assert_eq!(rule.wake(ms(3_000)), Wake::Idle);
        // Pointing at it again, once it is over, plays it again.
        rule.point_at(2, &input, ms(4_000));
        assert!(rule.playing(ms(4_000)));
    }

    #[test]
    fn pointing_at_another_card_interrupts_the_selected_one_and_its_schedule_goes_on() {
        let mut rule = Playback::new();
        let input = input(Some(1), &THREE);
        rule.advance(&input, ms(0));
        rule.advance(&input, ms(300));
        assert_eq!(rule.playhead(1, ms(400)), Playhead::Playing(ms(100)));
        rule.point_at(0, &input, ms(400));
        assert_eq!(rule.playhead(1, ms(400)), Playhead::Rest);
        // The second automatic play still comes 6 s after the first began, once nothing else plays.
        rule.advance(&input, ms(2_500));
        assert_eq!(rule.wake(ms(2_500)), Wake::After(ms(3_800)));
        rule.advance(&input, ms(6_300));
        assert_eq!(rule.playhead(1, ms(6_300)), Playhead::Playing(ms(0)));
    }

    #[test]
    fn an_automatic_replay_waits_for_the_demonstration_in_progress() {
        let mut rule = Playback::new();
        let input = input(Some(1), &THREE);
        rule.advance(&input, ms(0));
        rule.advance(&input, ms(300));
        // A hover demonstration is still running when the replay falls due.
        rule.point_at(2, &input, ms(5_500));
        rule.advance(&input, ms(6_300));
        assert_eq!(rule.playhead(2, ms(6_300)), Playhead::Playing(ms(800)));
        assert_eq!(rule.playhead(1, ms(6_300)), Playhead::Rest);
        rule.advance(&input, ms(7_500));
        assert_eq!(rule.playhead(1, ms(7_500)), Playhead::Playing(ms(0)));
    }

    #[test]
    fn a_long_demonstration_still_rests_before_the_next() {
        let long = [Duration::from_millis(5_900); 2];
        let mut rule = Playback::new();
        let input = input(Some(0), &long);
        rule.advance(&input, ms(0));
        rule.advance(&input, ms(300));
        rule.advance(&input, ms(6_300));
        // 6 s after it began is 100 ms after it ended: it waits for the rest.
        assert_eq!(rule.wake(ms(6_300)), Wake::After(MIN_REST - ms(100)));
    }

    #[test]
    fn reduced_motion_plays_nothing_and_shows_the_final_state() {
        let mut rule = Playback::new();
        let reduced = Input {
            reduced: true,
            ..input(Some(1), &THREE)
        };
        rule.advance(&reduced, ms(0));
        rule.point_at(0, &reduced, ms(10));
        assert_eq!(rule.playhead(0, ms(10)), Playhead::Reduced);
        assert_eq!(rule.playhead(1, ms(500)), Playhead::Reduced);
        assert_eq!(rule.wake(ms(10)), Wake::Idle);
        rule.advance(&reduced, ms(10_000));
        assert_eq!(rule.wake(ms(10_000)), Wake::Idle);
        // Motion comes back: the grid starts over as if it had just arrived.
        let motion = input(Some(1), &THREE);
        rule.advance(&motion, ms(20_000));
        assert_eq!(rule.playhead(1, ms(20_000)), Playhead::Rest);
        assert_eq!(rule.wake(ms(20_000)), Wake::After(ARRIVAL_DELAY));
    }

    #[test]
    fn reduced_motion_that_starts_mid_demonstration_stops_it() {
        let mut rule = Playback::new();
        let motion = input(Some(0), &THREE);
        rule.advance(&motion, ms(0));
        rule.advance(&motion, ms(300));
        assert!(rule.playing(ms(400)));
        let reduced = Input {
            reduced: true,
            ..motion
        };
        rule.advance(&reduced, ms(400));
        assert!(!rule.playing(ms(400)));
        assert_eq!(rule.playhead(0, ms(400)), Playhead::Reduced);
    }

    #[test]
    fn a_grid_that_leaves_the_view_stops_and_only_plays_what_it_still_owes_when_it_returns() {
        let mut rule = Playback::new();
        let seen = input(Some(1), &THREE);
        rule.advance(&seen, ms(0));
        rule.advance(&seen, ms(300));
        assert!(rule.playing(ms(400)), "the 1st of three");
        let hidden = Input {
            visible: false,
            ..seen
        };
        rule.advance(&hidden, ms(500));
        assert!(!rule.playing(ms(500)));
        assert_eq!(rule.wake(ms(500)), Wake::Idle);
        rule.advance(&hidden, ms(20_000));
        assert_eq!(rule.wake(ms(20_000)), Wake::Idle);
        // Back in view: it goes on with the two it owes, not with a fresh three.
        rule.advance(&seen, ms(30_000));
        assert_eq!(rule.wake(ms(30_000)), Wake::After(ARRIVAL_DELAY));
        rule.advance(&seen, ms(30_300));
        assert!(rule.playing(ms(30_300)), "the 2nd");
        rule.advance(&seen, ms(32_300));
        rule.advance(&seen, ms(36_300));
        assert!(rule.playing(ms(36_300)), "the 3rd");
        rule.advance(&seen, ms(38_300));
        assert_eq!(rule.wake(ms(38_300)), Wake::Idle, "and then it rests");
    }

    #[test]
    fn a_grid_that_has_played_its_three_does_not_start_again_when_it_comes_back() {
        let mut rule = Playback::new();
        let seen = input(Some(1), &THREE);
        for at in [0, 300, 2_300, 6_300, 8_300, 12_300, 14_300] {
            rule.advance(&seen, ms(at));
        }
        assert_eq!(rule.wake(ms(14_300)), Wake::Idle);
        let hidden = Input {
            visible: false,
            ..seen
        };
        rule.advance(&hidden, ms(20_000));
        // It comes back, again and again: nothing plays by itself.
        for round in 0..3u64 {
            rule.advance(&seen, ms(30_000 + round * 20_000));
            assert_eq!(rule.wake(ms(30_000 + round * 20_000)), Wake::Idle);
            assert!(!rule.playing(ms(30_300 + round * 20_000)));
            rule.advance(&hidden, ms(40_000 + round * 20_000));
        }
        // Pointing at a card still plays it: hovering is the user's.
        rule.advance(&seen, ms(100_000));
        rule.point_at(2, &seen, ms(100_100));
        assert!(rule.playing(ms(100_200)));
    }

    #[test]
    fn a_new_selection_made_away_from_the_view_starts_a_new_count() {
        let mut rule = Playback::new();
        let seen = input(Some(1), &THREE);
        for at in [0, 300, 2_300, 6_300, 8_300, 12_300, 14_300] {
            rule.advance(&seen, ms(at));
        }
        let hidden = Input {
            visible: false,
            ..seen
        };
        rule.advance(&hidden, ms(20_000));
        // Another card was chosen meanwhile (a keyboard shortcut, a model update): it plays on return.
        let chosen = input(Some(2), &THREE);
        rule.advance(&chosen, ms(30_000));
        assert_eq!(rule.wake(ms(30_000)), Wake::After(ARRIVAL_DELAY));
        rule.advance(&chosen, ms(30_300));
        assert_eq!(rule.playhead(2, ms(30_300)), Playhead::Playing(ms(0)));
    }

    #[test]
    fn a_change_of_the_settings_replays_once_after_the_last_change() {
        let mut rule = Playback::new();
        let first = input(Some(1), &THREE);
        rule.advance(&first, ms(0));
        rule.advance(&first, ms(300));
        rule.advance(&first, ms(2_300));
        assert!(!rule.playing(ms(2_300)));
        // A slider dragged: a change every 50 ms.
        for step in 1..=5u64 {
            let moved = Input {
                replay: step,
                ..first
            };
            rule.advance(&moved, ms(3_000 + 50 * step));
            assert!(
                !rule.playing(ms(3_000 + 50 * step)),
                "waits for the last change"
            );
        }
        let last = Input { replay: 5, ..first };
        assert_eq!(rule.wake(ms(3_250)), Wake::After(RESTART_DELAY));
        rule.advance(&last, ms(3_250) + RESTART_DELAY);
        assert_eq!(
            rule.playhead(1, ms(3_250) + RESTART_DELAY),
            Playhead::Playing(ms(0))
        );
        // The count of the selected card is untouched: the replay is not one of the three.
        assert!(rule.wake(ms(3_250) + RESTART_DELAY) == Wake::Frames);
    }

    #[test]
    fn a_change_of_the_settings_replays_the_card_that_plays() {
        let mut rule = Playback::new();
        let first = input(Some(1), &THREE);
        rule.advance(&first, ms(0));
        rule.point_at(2, &first, ms(100));
        let moved = Input { replay: 1, ..first };
        rule.advance(&moved, ms(600));
        rule.advance(&moved, ms(600) + RESTART_DELAY);
        assert_eq!(
            rule.playhead(2, ms(600) + RESTART_DELAY),
            Playhead::Playing(ms(0))
        );
    }

    #[test]
    fn a_card_without_a_demonstration_never_plays() {
        let none = [Duration::ZERO; 3];
        let mut rule = Playback::new();
        let input = input(Some(1), &none);
        rule.advance(&input, ms(0));
        rule.advance(&input, ms(1_000));
        rule.point_at(1, &input, ms(1_000));
        assert_eq!(rule.playhead(1, ms(1_000)), Playhead::Rest);
        assert_eq!(rule.wake(ms(1_000)), Wake::Idle);
    }
}
