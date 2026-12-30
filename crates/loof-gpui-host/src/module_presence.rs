//! The presence of a Module in a Bar or a Dock: when a configuration adds or removes one,
//! its place opens or closes over [`PRESENCE_MS`] so that the neighbours glide, and the element
//! blooms in or out. Everything here is pure: no window, no clock but the instants it is handed.
//!
//! A presence is three channels, each a [`Transition`] that restarts from its displayed level at
//! every retarget, so that a Module that comes back while it leaves never jumps: `room` (the place
//! it takes), `scale` (it blooms) and `fade` (its opacity). [`pose`] reads the three.

use std::time::{Duration, Instant};

use loof_style::easing::CubicBezier;

use crate::tween::Transition;

/// Duration of a whole entrance or exit, in ms; a retarget takes it times the distance left.
pub(crate) const PRESENCE_MS: f32 = 340.;
/// Share of the travel an entering glyph needs to reach its full opacity; a leaving one fades
/// during the last such share (the time-mirror of the entrance).
pub(crate) const FADE_SHARE: f32 = 0.4;
/// Scale a glyph blooms from, and shrinks to.
pub(crate) const BLOOM_FROM: f32 = 0.4;

/// `POP` run backwards in time (its control points reversed and mirrored): the scale of a leaving
/// element, which swells a little first and then shrinks to [`BLOOM_FROM`], the entrance seen
/// backwards. Its output goes below 0 on purpose: it is a travel from the displayed scale.
const SCALE_OUT: CubicBezier = CubicBezier(0.36, 0., 0.66, -0.56);
/// `EMPHASIZED` run backwards in time: the fade of a leaving glyph, which mirrors the entrance.
const FADE_OUT: CubicBezier = CubicBezier(1., 0., 0.8, 1.);

/// The three levels a Module is displayed at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Levels {
    /// Share of its place it takes, in [0, 1].
    pub room: f32,
    pub scale: f32,
    pub fade: f32,
}

/// How a Module is drawn: the share of its natural length it takes, then its pose in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub room: f32,
    pub scale: f32,
    pub opacity: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Presence {
    room: Transition,
    scale: Transition,
    fade: Transition,
}

impl Presence {
    /// Fully there (`true`) or fully gone, at rest.
    pub(crate) fn at_rest(present: bool) -> Self {
        let (room, scale) = if present { (1., 1.) } else { (0., BLOOM_FROM) };
        Self {
            room: Transition::at_rest(room),
            scale: Transition::at_rest(scale),
            fade: Transition::at_rest(room),
        }
    }

    /// A Module that comes in, from nothing.
    pub(crate) fn entering(now: Instant) -> Self {
        let mut presence = Self::at_rest(false);
        presence.retarget(true, now);
        presence
    }

    /// Aims at present or gone. Every channel restarts from what it displays at `now`, over
    /// [`PRESENCE_MS`] times the room still to cover; aiming where it already goes changes nothing.
    pub(crate) fn retarget(&mut self, present: bool, now: Instant) {
        if self.present() == present {
            return;
        }
        let target = if present { 1. } else { 0. };
        let travel = PRESENCE_MS * (target - self.room.value(now)).abs();
        let emphasized = CubicBezier::EMPHASIZED;
        self.room.retarget(target, now, travel, emphasized);
        if present {
            self.scale.retarget(1., now, travel, CubicBezier::POP);
            self.fade.retarget(1., now, travel * FADE_SHARE, emphasized);
        } else {
            self.scale.retarget(BLOOM_FROM, now, travel, SCALE_OUT);
            // Opaque first, then the fade of the last share of the travel.
            self.fade.retarget(0., now, travel * FADE_SHARE, FADE_OUT);
            let wait = Duration::from_secs_f32(travel * (1. - FADE_SHARE) / 1000.);
            self.fade.start = now + wait;
        }
    }

    pub(crate) fn levels(&self, now: Instant) -> Levels {
        // A channel that has arrived shows its target exactly, without float drift.
        let level = |channel: &Transition| {
            if channel.running(now) {
                channel.value(now)
            } else {
                channel.to
            }
        };
        Levels {
            room: level(&self.room).clamp(0., 1.),
            scale: level(&self.scale),
            fade: level(&self.fade).clamp(0., 1.),
        }
    }

    /// Some channel is still moving.
    pub(crate) fn running(&self, now: Instant) -> bool {
        self.room.running(now) || self.scale.running(now) || self.fade.running(now)
    }

    /// It aims at being there.
    pub(crate) fn present(&self) -> bool {
        self.room.to > 0.5
    }

    /// Absent and settled: nothing is left to draw.
    pub(crate) fn gone(&self, now: Instant) -> bool {
        !self.present() && !self.running(now)
    }
}

/// The pose of a Module at `levels`: text and glyph alike bloom and fade (the owner's decision of
/// 2026-11-23, which differs on purpose from the shell's entrance).
pub(crate) fn pose(levels: Levels) -> Pose {
    Pose {
        room: levels.room,
        scale: levels.scale,
        opacity: levels.fade,
    }
}

/// How a child of a flex row with a `gap` takes its place while it opens or closes: the share of
/// its natural length for its width, then its left and right margins. The row adds the gap beside
/// each child, so the margin cancels the part of it the child has not earned yet: the child
/// weighs `room × (natural + gap)` in the row, exactly nothing when it is gone and exactly a
/// normal child when it is there. The margin goes on the side that has a neighbour (before first).
pub(crate) fn margins(room: f32, gap: f32, has_prev: bool, has_next: bool) -> (f32, f32, f32) {
    let cancel = -gap * (1. - room);
    match (has_prev, has_next) {
        (true, _) => (room, cancel, 0.),
        (false, true) => (room, 0., cancel),
        (false, false) => (room, 0., 0.),
    }
}

/// One step of the display list of a zone when its declaration changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edit {
    /// Same Module: it keeps its slot (and comes back if it was leaving).
    Keep {
        shown: usize,
        target: usize,
    },
    /// Same kind, other settings: it keeps its slot and takes the new Module, without animation.
    Modify {
        shown: usize,
        target: usize,
    },
    Enter {
        target: usize,
    },
    Leave {
        shown: usize,
    },
}

/// Matches the Modules displayed (`shown`, those leaving included) with the declared ones
/// (`target`): the longest common subsequence on equality keeps its slots; between two kept
/// ones, the Modules left over are paired in order while `same_kind` holds (a change of settings),
/// and the rest leaves or enters. The edits come in display order.
pub(crate) fn align<T: PartialEq>(
    shown: &[T],
    target: &[T],
    same_kind: impl Fn(&T, &T) -> bool,
) -> Vec<Edit> {
    let (n, m) = (shown.len(), target.len());
    // `lcs[i][j]`: length of the common subsequence of `shown[i..]` and `target[j..]`.
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if shown[i] == target[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    // The Modules left over between two kept ones: paired while of the same kind, then the rest.
    let flush = |edits: &mut Vec<Edit>, from: (usize, usize), to: (usize, usize)| {
        let room = (to.0 - from.0).min(to.1 - from.1);
        let mut paired = 0;
        while paired < room && same_kind(&shown[from.0 + paired], &target[from.1 + paired]) {
            edits.push(Edit::Modify {
                shown: from.0 + paired,
                target: from.1 + paired,
            });
            paired += 1;
        }
        edits.extend((from.0 + paired..to.0).map(|shown| Edit::Leave { shown }));
        edits.extend((from.1 + paired..to.1).map(|target| Edit::Enter { target }));
    };
    let mut edits = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut last = (0, 0);
    while i < n && j < m {
        if shown[i] == target[j] {
            flush(&mut edits, last, (i, j));
            edits.push(Edit::Keep {
                shown: i,
                target: j,
            });
            (i, j) = (i + 1, j + 1);
            last = (i, j);
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    flush(&mut edits, last, (n, m));
    edits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: f32) -> Instant {
        base + Duration::from_secs_f32(ms.max(0.) / 1000.)
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn leaving(base: Instant) -> Presence {
        let mut presence = Presence::at_rest(true);
        presence.retarget(false, base);
        presence
    }

    #[test]
    fn rest_levels_are_the_ends_and_nothing_runs() {
        let now = Instant::now();
        let there = Presence::at_rest(true);
        let away = Presence::at_rest(false);
        assert_eq!(
            there.levels(now),
            Levels {
                room: 1.,
                scale: 1.,
                fade: 1.
            }
        );
        assert_eq!(
            away.levels(now),
            Levels {
                room: 0.,
                scale: BLOOM_FROM,
                fade: 0.
            }
        );
        assert!(!there.running(now) && !away.running(now));
        assert!(there.present() && !away.present());
        assert!(!there.gone(now) && away.gone(now));
    }

    #[test]
    fn an_entrance_runs_for_the_whole_duration_then_rests_there() {
        let base = Instant::now();
        let presence = Presence::entering(base);
        assert!(presence.running(at(base, 100.)));
        assert!(!presence.running(at(base, PRESENCE_MS + 1.)));
        assert_eq!(
            presence.levels(at(base, PRESENCE_MS + 1.)),
            Presence::at_rest(true).levels(base)
        );
        assert!(!presence.gone(at(base, 100.)));
    }

    #[test]
    fn an_exit_is_gone_only_when_settled() {
        let base = Instant::now();
        let presence = leaving(base);
        assert!(!presence.present());
        assert!(!presence.gone(at(base, 100.)));
        assert!(!presence.gone(at(base, PRESENCE_MS - 1.)));
        assert!(presence.gone(at(base, PRESENCE_MS + 1.)));
        assert_eq!(
            presence.levels(at(base, PRESENCE_MS + 1.)),
            Presence::at_rest(false).levels(base)
        );
    }

    #[test]
    fn a_retarget_lasts_in_proportion_to_the_room_left() {
        let base = Instant::now();
        let mut presence = leaving(base);
        // The instant where a quarter of the room is left.
        let quarter = (0..340)
            .map(|ms| ms as f32)
            .find(|ms| presence.levels(at(base, *ms)).room <= 0.25)
            .expect("the room closes");
        let now = at(base, quarter);
        let left = presence.levels(now).room;
        assert!(left <= 0.25 && left > 0.);
        presence.retarget(true, now);
        let travel = PRESENCE_MS * (1. - left);
        assert!(presence.running(at(now, travel - 3.)));
        assert!(!presence.running(at(now, travel + 3.)));
        // Closing again from a quarter of the room takes a quarter of the duration.
        let mut closing = Presence::at_rest(true);
        closing.retarget(false, base);
        closing.retarget(true, now);
        closing.retarget(false, now);
        let travel = PRESENCE_MS * left;
        assert!(closing.running(at(now, travel - 3.)));
        assert!(!closing.running(at(now, travel + 3.)));
    }

    #[test]
    fn retargeting_never_jumps_on_any_channel() {
        let base = Instant::now();
        for (from_present, step) in [(false, 60.), (false, 200.), (true, 60.), (true, 230.)] {
            let mut presence = Presence::at_rest(from_present);
            presence.retarget(!from_present, base);
            let now = at(base, step);
            let before = presence.levels(now);
            presence.retarget(from_present, now);
            assert_eq!(
                presence.levels(now),
                before,
                "from {from_present} at {step}"
            );
        }
    }

    #[test]
    fn retargeting_to_the_same_aim_changes_nothing() {
        let base = Instant::now();
        let mut presence = Presence::entering(base);
        let before = presence.levels(at(base, 200.));
        presence.retarget(true, at(base, 120.));
        assert_eq!(presence.levels(at(base, 200.)), before);
    }

    #[test]
    fn a_full_entrance_and_a_full_exit_stay_in_their_bounds() {
        let base = Instant::now();
        let enter = Presence::entering(base);
        let leave = leaving(base);
        let (mut last_in, mut last_out) = (0., 1.);
        let (mut swells_in, mut swells_out) = (false, false);
        for step in 0..=36 {
            let now = at(base, step as f32 * 10.);
            let (inn, out) = (enter.levels(now), leave.levels(now));
            assert!(
                (0.4..=1.06).contains(&inn.scale),
                "in {} at {step}",
                inn.scale
            );
            assert!(
                (0.4..=1.06).contains(&out.scale),
                "out {} at {step}",
                out.scale
            );
            for level in [inn.fade, out.fade, inn.room, out.room] {
                assert!((0.0..=1.).contains(&level));
            }
            assert!(inn.room >= last_in, "the room grows while entering");
            assert!(out.room <= last_out, "the room shrinks while leaving");
            (last_in, last_out) = (inn.room, out.room);
            swells_in |= inn.scale > 1.;
            swells_out |= out.scale > 1.;
        }
        assert!(
            swells_in && swells_out,
            "it swells past 1 a little, both ways"
        );
        assert_eq!(enter.levels(at(base, 400.)).scale, 1.);
        assert_eq!(leave.levels(at(base, 400.)).scale, BLOOM_FROM);
    }

    #[test]
    fn a_full_exit_is_the_entrance_mirrored_in_time() {
        let base = Instant::now();
        let enter = Presence::entering(base);
        let leave = leaving(base);
        for step in 0..=34 {
            let t = step as f32 * 10.;
            let out = leave.levels(at(base, t));
            let back = enter.levels(at(base, PRESENCE_MS - t));
            assert!((out.scale - back.scale).abs() < 2e-3, "scale at {t}");
            assert!((out.fade - back.fade).abs() < 2e-3, "fade at {t}");
        }
    }

    #[test]
    fn an_element_is_opaque_within_the_first_share_in_and_fades_in_the_last_share_out() {
        let base = Instant::now();
        let enter = Presence::entering(base);
        let leave = leaving(base);
        let share = PRESENCE_MS * FADE_SHARE;
        assert_eq!(enter.levels(at(base, share + 1.)).fade, 1.);
        assert!(enter.levels(at(base, 10.)).fade < 1.);
        assert_eq!(leave.levels(at(base, PRESENCE_MS - share - 1.)).fade, 1.);
        assert!(leave.levels(at(base, PRESENCE_MS - 10.)).fade < 1.);
        assert_eq!(leave.levels(at(base, PRESENCE_MS + 1.)).fade, 0.);
    }

    #[test]
    fn a_text_and_a_glyph_get_the_same_pose() {
        let levels = Levels {
            room: 0.3,
            scale: 0.7,
            fade: 0.9,
        };
        assert_eq!(
            pose(levels),
            Pose {
                room: 0.3,
                scale: 0.7,
                opacity: 0.9
            }
        );
    }

    #[test]
    fn a_child_weighs_room_times_natural_plus_gap_in_the_row() {
        let (natural, gap) = (40., 8.);
        for room in [0., 0.1, 0.5, 0.9, 1.] {
            for (prev, next) in [(true, true), (true, false), (false, true), (false, false)] {
                let (factor, left, right) = margins(room, gap, prev, next);
                let neighbours = usize::from(prev) + usize::from(next);
                // What the row gives it: its width, its margins, the gaps beside it.
                let weight = factor * natural + left + right + gap * neighbours as f32;
                // What the row holds without it: the gap left between its neighbours, if both.
                let without = gap * neighbours.saturating_sub(1) as f32;
                let expected = if neighbours == 0 {
                    room * natural
                } else {
                    without + room * (natural + gap)
                };
                assert!(close(weight, expected), "{room} {prev} {next}: {weight}");
                if room == 1. {
                    assert_eq!((left, right), (0., 0.));
                    assert!(close(weight, natural + gap * neighbours as f32));
                }
                if room == 0. {
                    assert!(close(weight, without));
                }
            }
        }
    }

    fn aligned(shown: &[&str], target: &[&str]) -> Vec<Edit> {
        align(shown, target, |a, b| a.chars().next() == b.chars().next())
    }

    fn keep(shown: usize, target: usize) -> Edit {
        Edit::Keep { shown, target }
    }

    #[test]
    fn align_keeps_everything_when_nothing_changed() {
        assert_eq!(
            aligned(&["a", "b"], &["a", "b"]),
            vec![keep(0, 0), keep(1, 1)]
        );
        assert_eq!(aligned(&[], &[]), vec![]);
    }

    #[test]
    fn align_enters_an_addition_and_leaves_a_removal() {
        assert_eq!(
            aligned(&["a", "c"], &["a", "x", "c"]),
            vec![keep(0, 0), Edit::Enter { target: 1 }, keep(1, 2)]
        );
        assert_eq!(
            aligned(&["a", "x", "c"], &["a", "c"]),
            vec![keep(0, 0), Edit::Leave { shown: 1 }, keep(2, 1)]
        );
        assert_eq!(aligned(&[], &["a"]), vec![Edit::Enter { target: 0 }]);
        assert_eq!(aligned(&["a"], &[]), vec![Edit::Leave { shown: 0 }]);
    }

    #[test]
    fn align_follows_duplicates_in_order() {
        assert_eq!(
            aligned(&["s", "s"], &["s", "s", "s"]),
            vec![keep(0, 0), keep(1, 1), Edit::Enter { target: 2 }]
        );
        assert_eq!(
            aligned(&["s", "s", "s"], &["s"]),
            vec![
                keep(0, 0),
                Edit::Leave { shown: 1 },
                Edit::Leave { shown: 2 }
            ]
        );
    }

    #[test]
    fn align_pairs_a_changed_setting_without_animating_it() {
        assert_eq!(
            aligned(&["a", "d1", "z"], &["a", "d2", "z"]),
            vec![
                keep(0, 0),
                Edit::Modify {
                    shown: 1,
                    target: 1
                },
                keep(2, 2)
            ]
        );
        // Not the same kind: one leaves, the other enters.
        assert_eq!(
            aligned(&["a", "d1", "z"], &["a", "q", "z"]),
            vec![
                keep(0, 0),
                Edit::Leave { shown: 1 },
                Edit::Enter { target: 1 },
                keep(2, 2)
            ]
        );
    }

    #[test]
    fn align_brings_back_a_module_that_was_leaving() {
        // `shown` still holds the one that was going: the same Module declared again keeps its slot.
        assert_eq!(
            aligned(&["a", "b", "c"], &["a", "b", "c"]),
            vec![keep(0, 0), keep(1, 1), keep(2, 2)]
        );
        // A move is a leave and an enter around the ones that stay.
        assert_eq!(aligned(&["a", "b", "c"], &["a", "c", "b"]).len(), 4);
    }
}
