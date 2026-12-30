//! The motion between the two forms of the window, `Compact` and `Extended`.
//!
//! The durations and the curve are the ones of the preview the owner validated
//! and of the Design System (the two forms of the
//! window): they are the only place to change them.
//!
//! **The window's rectangle moves** from where it is to where the other form stands, every edge along
//! the same curve, in one continuous motion, so an edge both forms share does not move at all
//! (`frame::Morph`): the right edge of the window issued from the column, in [`EXPAND_MS`]; any other
//! pair of rectangles (the compact form against its object, the full window where the user left it)
//! in [`MORPH_MS`]. The destination is the rectangle an immediate change gives, to the pixel: the last
//! step lands on it and nothing moves after.
//!
//! **The content follows the rectangle instead of being replaced.** The window draws the full form for
//! the whole motion, its [`State::fullness`] going from 0 (it looks like the compact form) to 1 (the
//! full window), or back: the sidebar comes in from the left as the window widens and goes out as it
//! narrows ([`sidebar_shown`]), so the page keeps its width at the first step and its place on the
//! screen; the three bands keep their height; what only one form has (the buttons `-` and `□` of the
//! window, `Expand` and `Compact`, the way to the Theme) cross-fades and gives up its room as the other
//! takes it. The page is the same, scroll included: nothing is rebuilt, only laid out at each step.
//!
//! Each step is the window resized from the UI thread, which GPUI draws at once (a debug build takes
//! some 75 ms for it, a release build a few): the steps are timed, not counted, so a slow step makes
//! the next one further along and the motion still lasts its duration ([`progress`]).
//!
//! Under reduced motion (`motion`) nothing is played, the change is immediate, as it always was.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use loof_gpui_kit::pose::Bezier;

use crate::frame::{Carry, Mode};

/// `Compact` ⇄ the window issued from the column (the sidebar added on its left, the right edge
/// shared): only the left edge moves, in this time. The preview's `EXPAND_MS`; its variants were 200,
/// 240 and 300.
pub const EXPAND_MS: f32 = 240.;
/// `Compact` ⇄ a window with nothing in common with the column. The preview's `MORPH_MS`; its
/// variants were 240, 280 and 360.
pub const MORPH_MS: f32 = 280.;
/// The curve of both: `cubic-bezier(.2, 0, 0, 1)`, the `emphasized` of the Design System's motion,
/// the preview's `EASE`.
pub const EASE: Bezier = Bezier([0.2, 0., 0., 1.]);
/// The time between two steps of the motion: a frame at 60 Hz. A step that takes longer delays the
/// next one, never the end.
pub const STEP: Duration = Duration::from_millis(16);
/// An interval between two steps of a motion played from the UI thread above this is a stutter
/// (what the self-test reports).
pub const STUTTER_MS: f32 = 50.;

/// What the shell knows of the motion in progress.
#[derive(Default)]
pub(crate) struct State {
    /// Each change of form takes a number; a motion that finds another has been replaced by a later
    /// request and stops (the last request wins).
    epoch: u64,
    /// A motion is playing, toward this form.
    pub playing: Option<Mode>,
    /// How much of the full form the window draws while it plays, 0 to 1 (`None` at rest: all of
    /// it). The form is `Full` for the whole motion, both ways.
    pub fullness: Option<f32>,
    /// What the last motion did, for the self-test.
    pub log: Rc<RefCell<Log>>,
}

impl State {
    pub(crate) fn next_epoch(&mut self) -> u64 {
        self.epoch += 1;
        self.epoch
    }

    pub(crate) fn is_current(&self, epoch: u64) -> bool {
        self.epoch == epoch
    }

    /// How much of the full form is drawn: 1 at rest.
    pub(crate) fn fullness(&self) -> f32 {
        self.fullness.map_or(1., |value| value.clamp(0., 1.))
    }
}

/// What a motion did, as the self-test reads it.
#[derive(Clone, Debug, Default)]
pub struct Log {
    pub carry: Option<Carry>,
    /// The duration it was asked for, in milliseconds.
    pub asked_ms: f32,
    /// When the motion began (its first step) and when its last step was set.
    pub began: Option<Instant>,
    pub ended: Option<Instant>,
    /// The time the UI thread spent preparing it (the frame of the full window taken, if it is the
    /// way it goes), in microseconds.
    pub start_us: u64,
    /// The steps the window was moved by, and the longest interval between two of them.
    pub steps: u32,
    pub longest_step_ms: f32,
}

impl Log {
    pub(crate) fn new(carry: Carry, asked_ms: f32) -> Self {
        Self {
            carry: Some(carry),
            asked_ms,
            ..Self::default()
        }
    }

    /// How long the motion lasted, in milliseconds: from its first step to its last.
    pub fn duration_ms(&self) -> Option<f32> {
        Some(self.ended?.duration_since(self.began?).as_secs_f32() * 1000.)
    }
}

/// The duration of a change of form: the shorter one when the full window is the one issued from the
/// column (`frame::slides`), the other otherwise.
pub(crate) fn duration_for(issued_from_column: bool) -> f32 {
    if issued_from_column {
        EXPAND_MS
    } else {
        MORPH_MS
    }
}

/// How far along a motion of `duration_ms` is after `elapsed_ms`, 0 to 1, before the curve.
pub(crate) fn progress(elapsed_ms: f32, duration_ms: f32) -> f32 {
    if duration_ms <= 0. {
        return 1.;
    }
    (elapsed_ms / duration_ms).clamp(0., 1.)
}

/// The rectangle `progress` of the way from `from` to `to` (`[left, top, right, bottom]`, pixels):
/// each edge along the same line. `from` at 0, `to` at 1, to the pixel.
pub(crate) fn mix_rect(from: [i32; 4], to: [i32; 4], progress: f32) -> [i32; 4] {
    let progress = progress.clamp(0., 1.);
    let mix = |a: i32, b: i32| a + ((b - a) as f32 * progress).round() as i32;
    [
        mix(from[0], to[0]),
        mix(from[1], to[1]),
        mix(from[2], to[2]),
        mix(from[3], to[3]),
    ]
}

/// How much of the full form the window draws `progress` of the way (eased) toward `target`.
pub(crate) fn fullness(target: Mode, progress: f32) -> f32 {
    let progress = progress.clamp(0., 1.);
    match target {
        Mode::Full => progress,
        Mode::Compact => 1. - progress,
    }
}

/// The width of the sidebar that shows, its own width being `width`, at `fullness`: none in the
/// compact form, all of it in the full window. The sidebar keeps its width and slides in from the
/// left: what shows is its right part.
pub(crate) fn sidebar_shown(width: f32, fullness: f32) -> f32 {
    (width * fullness.clamp(0., 1.)).max(0.)
}

/// What a part that exists in one form only weighs at `fullness`: its opacity and the share of its
/// room it takes. `full`: it is the full window's (`-`, `□`, `Compact`); otherwise the compact
/// form's (`Expand`, the way to the Theme).
pub(crate) fn presence(full: bool, fullness: f32) -> f32 {
    let fullness = fullness.clamp(0., 1.);
    if full { fullness } else { 1. - fullness }
}

/// Whether a change of form may be played: a gesture of the user (`requested`), and Windows does not
/// ask for reduced motion.
pub(crate) fn plays(requested: bool, reduced: bool) -> bool {
    requested && !reduced
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_are_the_previews() {
        assert_eq!((EXPAND_MS, MORPH_MS), (240., 280.));
        assert_eq!(EASE, Bezier([0.2, 0., 0., 1.]));
        // The change that moves the whole window takes longer than the one that moves one edge.
        const { assert!(EXPAND_MS < MORPH_MS) };
        assert_eq!(duration_for(true), EXPAND_MS);
        assert_eq!(duration_for(false), MORPH_MS);
    }

    #[test]
    fn the_rectangle_goes_from_one_form_to_the_other_and_lands_on_it() {
        let compact = [1380, 400, 1900, 1040];
        let full = [400, 120, 1500, 900];
        assert_eq!(mix_rect(compact, full, 0.), compact);
        assert_eq!(mix_rect(compact, full, 1.), full);
        // Past the end, still the destination: the last step is the rectangle the form settles on.
        assert_eq!(mix_rect(compact, full, 1.4), full);
        let half = mix_rect(compact, full, 0.5);
        assert_eq!(half, [890, 260, 1700, 970]);
        // An edge both share does not move at all.
        let issued = [860, 400, 1900, 1040];
        for step in 0..=10 {
            let at = mix_rect(compact, issued, step as f32 / 10.);
            assert_eq!((at[1], at[2], at[3]), (400, 1900, 1040));
        }
    }

    #[test]
    fn the_steps_are_timed_and_the_motion_ends_on_time() {
        assert_eq!(progress(0., MORPH_MS), 0.);
        assert_eq!(progress(140., MORPH_MS), 0.5);
        // A slow step (a debug build) makes the next one further along, never later than the end.
        assert_eq!(progress(MORPH_MS + 75., MORPH_MS), 1.);
        assert_eq!(progress(10., 0.), 1.);
        // The curve starts and ends where the motion does.
        assert!(EASE.at(0.).abs() < 1e-4);
        assert!((EASE.at(1.) - 1.).abs() < 1e-4);
    }

    #[test]
    fn the_sidebar_comes_in_with_the_window_and_the_page_keeps_its_width_at_the_start() {
        let sidebar = 272.;
        // Expand: nothing of the sidebar at the first step, all of it at the last.
        assert_eq!(sidebar_shown(sidebar, fullness(Mode::Full, 0.)), 0.);
        assert_eq!(sidebar_shown(sidebar, fullness(Mode::Full, 1.)), sidebar);
        assert_eq!(sidebar_shown(sidebar, fullness(Mode::Full, 0.5)), 136.);
        // Compact: the other way.
        assert_eq!(sidebar_shown(sidebar, fullness(Mode::Compact, 0.)), sidebar);
        assert_eq!(sidebar_shown(sidebar, fullness(Mode::Compact, 1.)), 0.);
        // The page at the first step of Expand is the compact form's width: the window is the
        // column, nothing of the sidebar shows.
        let compact_width = 520.;
        assert_eq!(compact_width - sidebar_shown(sidebar, 0.), compact_width);
        // It only grows along the way.
        let mut shown = 0.;
        for step in 0..=20 {
            let now = sidebar_shown(sidebar, fullness(Mode::Full, EASE.at(step as f32 / 20.)));
            assert!(now >= shown);
            shown = now;
        }
        // At rest the full window draws all of itself.
        assert_eq!(State::default().fullness(), 1.);
    }

    #[test]
    fn what_one_form_has_alone_cross_fades() {
        // The buttons of the full window are not there in the compact look, all there in the full one.
        assert_eq!(presence(true, 0.), 0.);
        assert_eq!(presence(true, 1.), 1.);
        // `Expand` the other way; half way both are half there.
        assert_eq!(presence(false, 0.), 1.);
        assert_eq!(presence(false, 1.), 0.);
        assert_eq!(presence(true, 0.5) + presence(false, 0.5), 1.);
    }

    #[test]
    fn reduced_motion_plays_nothing() {
        assert!(plays(true, false));
        assert!(!plays(true, true));
        assert!(!plays(false, false));
    }

    #[test]
    fn the_log_reads_its_duration() {
        let now = Instant::now();
        let log = Log {
            began: Some(now),
            ended: Some(now + Duration::from_millis(40)),
            ..Log::default()
        };
        assert!((log.duration_ms().unwrap() - 40.).abs() < 0.5);
        assert!(Log::default().duration_ms().is_none());
    }
}
