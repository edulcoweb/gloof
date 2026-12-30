//! The Flyout's rank in the Z-order while the application of an icon shows what a right click asks
//! for.
//!
//! The Flyout is `WS_EX_TOPMOST` and stays open while the context menu of the application is
//! displayed. A menu is topmost too and shows above it, but a window of the application itself (the
//! panel of OneDrive) is an ordinary one: it opened under the Flyout, which hid most of it. So the
//! Flyout leaves the topmost band from the relayed click, and takes its place back once what the
//! application showed is gone, or at once if the Flyout closes. A menu, itself topmost, stays above
//! the Flyout either way, and the system material follows the owner (`WM_WINDOWPOSCHANGED`, see
//! `materials::owner_proc`).
//!
//! Chosen against closing the Flyout when what opens is not a menu: nothing tells a menu from a
//! panel in a window of another process, whereas dropping the band is harmless for either, and keeps
//! the behavior validated (an entry closes the Flyout, Escape closes only the menu, a click
//! outside closes the Flyout) untouched.

use std::cell::RefCell;
use std::time::Instant;

use crate::popup::MENU_GRACE;

/// What the tick sees of the Flyout and its surroundings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Observation {
    pub now: Instant,
    /// The popup is still the open one.
    pub open: bool,
    /// Its window holds the foreground.
    pub active: bool,
    /// A window that was not there at the click is above the Flyout over its area, or a menu is
    /// being tracked.
    pub covered: bool,
}

/// The Flyout dropped out of the topmost band, waiting to take its place back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lowered {
    pub id: u64,
    pub hwnd: isize,
    since: Instant,
    /// The activation has left the Flyout since the click (it went to the application).
    away: bool,
}

impl Lowered {
    pub fn new(id: u64, hwnd: isize, now: Instant) -> Self {
        Self {
            id,
            hwnd,
            since: now,
            away: false,
        }
    }

    /// Does the Flyout take its place back? True once, then the caller drops the state.
    ///
    /// It does when the popup closed (its window is reused by the next one, which must be topmost),
    /// when the keyboard came back to it after leaving (the menu was dismissed), and when, past
    /// [`MENU_GRACE`], nothing of the application covers it any more. While something does, it
    /// stays down: taking the top of the band back would hide a menu over it.
    pub fn restores(&mut self, observation: &Observation) -> bool {
        if !observation.open {
            return true;
        }
        if !observation.active {
            self.away = true;
        } else if self.away {
            return true;
        }
        !observation.covered && observation.now.saturating_duration_since(self.since) > MENU_GRACE
    }
}

thread_local! {
    static STATE: RefCell<Option<(Lowered, Vec<isize>)>> = const { RefCell::new(None) };
}

/// A right click was relayed for the popup `id`: lowers its window out of the topmost band.
pub fn begin(id: u64) {
    let Some(hwnd) = crate::popup::window_of(id) else {
        return;
    };
    let known = crate::native::visible_windows();
    // An earlier lowering, of another popup, is put back first.
    end();
    crate::native::set_topmost(hwnd, false);
    STATE.with_borrow_mut(|state| *state = Some((Lowered::new(id, hwnd, Instant::now()), known)));
}

/// Puts the lowered window back in the topmost band, if one is.
fn end() {
    if let Some((lowered, _)) = STATE.with_borrow_mut(Option::take) {
        crate::native::set_topmost(lowered.hwnd, true);
    }
}

/// Called at the host's tick.
pub fn poll() {
    let Some((mut lowered, known)) = STATE.with_borrow_mut(Option::take) else {
        return;
    };
    let observation = Observation {
        now: Instant::now(),
        open: crate::popup::is_open_id(lowered.id),
        active: crate::native::is_foreground(lowered.hwnd),
        covered: crate::native::covered_by_newcomer(lowered.hwnd, &known),
    };
    if lowered.restores(&observation) {
        crate::native::set_topmost(lowered.hwnd, true);
    } else {
        STATE.with_borrow_mut(|state| *state = Some((lowered, known)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn seen(start: Instant, after_ms: u64, open: bool, active: bool, covered: bool) -> Observation {
        Observation {
            now: start + Duration::from_millis(after_ms),
            open,
            active,
            covered,
        }
    }

    fn lowered(start: Instant) -> Lowered {
        Lowered::new(1, 100, start)
    }

    #[test]
    fn a_menu_open_keeps_the_flyout_down() {
        let t = Instant::now();
        let mut state = lowered(t);
        assert!(!state.restores(&seen(t, 100, true, false, true)));
        // Long past the grace period, as long as the menu is there.
        assert!(!state.restores(&seen(t, 30_000, true, false, true)));
    }

    #[test]
    fn a_panel_taking_the_foreground_keeps_the_flyout_below_it() {
        let t = Instant::now();
        let mut state = lowered(t);
        assert!(!state.restores(&seen(t, 300, true, false, true)));
        assert!(!state.restores(&seen(t, 5_000, true, false, true)));
    }

    #[test]
    fn the_menu_closed_without_a_choice_gives_the_rank_back() {
        let t = Instant::now();
        let mut state = lowered(t);
        assert!(!state.restores(&seen(t, 300, true, false, true)));
        // Dismissed: nothing covers the Flyout, past the grace period.
        assert!(state.restores(&seen(t, 4_000, true, false, false)));
    }

    #[test]
    fn nothing_covering_it_within_the_grace_period_does_not_restore_yet() {
        let t = Instant::now();
        let mut state = lowered(t);
        // The application has not shown anything yet.
        assert!(!state.restores(&seen(t, 50, true, false, false)));
        assert!(!state.restores(&seen(t, 1_900, true, false, false)));
        assert!(state.restores(&seen(t, 2_100, true, false, false)));
    }

    #[test]
    fn the_keyboard_back_to_the_flyout_restores_it() {
        let t = Instant::now();
        let mut state = lowered(t);
        // Still the foreground at the click: not a return.
        assert!(!state.restores(&seen(t, 10, true, true, false)));
        assert!(!state.restores(&seen(t, 200, true, false, true)));
        assert!(state.restores(&seen(t, 900, true, true, true)));
    }

    #[test]
    fn an_entry_chosen_or_a_click_elsewhere_closes_the_flyout_and_restores_the_band() {
        let t = Instant::now();
        let mut state = lowered(t);
        assert!(!state.restores(&seen(t, 200, true, false, true)));
        // The popup is closed (entry, click outside, Escape on the Flyout): its reused window must
        // be topmost for the next one.
        assert!(state.restores(&seen(t, 300, false, false, true)));
    }

    #[test]
    fn the_start_of_the_click_does_not_look_like_a_return() {
        let t = Instant::now();
        let mut state = lowered(t);
        for ms in [0, 16, 32] {
            assert!(!state.restores(&seen(t, ms, true, true, false)));
        }
    }
}
