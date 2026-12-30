//! What makes an icon answer without a click on it (Dock app response): the application takes
//! the focus from anywhere, or the core says it starts. The curves are those of `dock_response` and
//! `dock_launch`; this module holds the pure rules that decide *when*, and the memories they need.
//!
//! - **Focus**: an application takes the focus whatever the origin (Alt+Tab, a click on its window,
//!   the taskbar, the Dock), and its icon presses ([`taken`]). The click on the Dock already pressed
//!   it: [`Clicks`] remembers it, so that the focus that follows is not played twice.
//! - **Start**: the core tells the Dock that an application starts (`windows` snapshot, `starting`),
//!   once, with a counter ([`Ledger`]). The icon of a pinned application launches until its window
//!   appears; an application with no icon yet is [`Expected`] for a few seconds, and plays one cycle
//!   when its icon arrives.
//!
//! Nothing here runs by itself: it is consulted when a state of the core arrives, which the Dock
//! shows anyway.

use std::time::Instant;

use loof_ipc::dock::Starting;

use crate::dock::Entry;

/// How long after a click on the Dock the focus that follows it is that click's echo. The core
/// publishes the focus when Windows gives it, which can be a few hundred milliseconds after the
/// click for a window that has to be restored.
pub const CLICK_ECHO_MS: f32 = 1_200.;

/// How long the Dock waits for the icon of an application that starts and has none yet (it is not
/// pinned): the window that makes the icon is on its way.
pub const EXPECT_MS: f32 = 4_000.;

/// Milliseconds from `then` to `now`.
fn since_ms(then: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(then).as_secs_f32() * 1000.
}

/// The key of the item that holds the focus in a list of items, if one does: the item whose window
/// is in front. A group tile holds it for the applications inside.
pub fn focused_key<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Option<&'a str> {
    entries
        .into_iter()
        .find(|entry| entry.focused.is_some())
        .map(|entry| entry.key.as_str())
}

/// The item that just took the focus: the one that holds it in `entries` when it was not the one
/// that held it before (`before`). Nothing when no item holds it (the focus went to the desktop,
/// to the Dock or to a window the core does not list), nor when it did not change.
pub fn taken<'a>(
    before: Option<&str>,
    entries: impl IntoIterator<Item = &'a Entry>,
) -> Option<&'a str> {
    let now = focused_key(entries)?;
    (before != Some(now)).then_some(now)
}

/// The clicks on the Dock that pressed an icon, to tell their echo from a focus taken elsewhere.
#[derive(Debug, Default)]
pub struct Clicks {
    list: Vec<(String, Instant)>,
}

impl Clicks {
    /// The click on `key` pressed its icon at `now`.
    pub fn noted(&mut self, key: &str, now: Instant) {
        self.list
            .retain(|(other, at)| other != key && since_ms(*at, now) < CLICK_ECHO_MS);
        self.list.push((key.to_owned(), now));
    }

    /// Is the focus that `key` just took the echo of a click that pressed its icon? The click is
    /// spent: it answers one focus.
    pub fn echoed(&mut self, key: &str, now: Instant) -> bool {
        self.list
            .retain(|(_, at)| since_ms(*at, now) < CLICK_ECHO_MS);
        let before = self.list.len();
        self.list.retain(|(other, _)| other != key);
        self.list.len() != before
    }
}

/// The starts the core told, to play each one once.
#[derive(Debug, Default)]
pub struct Ledger {
    /// The first state has been seen: what it carries is old news, not a start.
    primed: bool,
    /// The highest counter seen.
    seen: u64,
}

impl Ledger {
    /// The starts of a state that the Dock has not played. The first state it ever gets is the
    /// shell as it stands (a Dock that connects in the middle of a start does not replay it); a
    /// core that began again counts from one, so a counter that went down is the same: rebased,
    /// never replayed.
    pub fn fresh(&mut self, starting: &[Starting]) -> Vec<Starting> {
        let highest = starting.iter().map(|start| start.seq).max().unwrap_or(0);
        if !self.primed || (highest != 0 && highest < self.seen) {
            self.primed = true;
            self.seen = highest;
            return Vec::new();
        }
        let fresh: Vec<Starting> = starting
            .iter()
            .filter(|start| start.seq > self.seen)
            .cloned()
            .collect();
        self.seen = self.seen.max(highest);
        fresh
    }
}

/// The applications that start and have no icon on the Dock yet.
#[derive(Debug, Default)]
pub struct Expected {
    list: Vec<(String, Instant)>,
}

impl Expected {
    /// `key` starts and has no icon: it is expected from `now`.
    pub fn expect(&mut self, key: &str, now: Instant) {
        self.list.retain(|(other, _)| other != key);
        self.list.push((key.to_owned(), now));
    }

    /// Forgets those that waited too long.
    pub fn prune(&mut self, now: Instant) {
        self.list.retain(|(_, at)| since_ms(*at, now) < EXPECT_MS);
    }

    /// Its icon arrived: was it expected? Spent either way.
    pub fn arrived(&mut self, key: &str, now: Instant) -> bool {
        self.prune(now);
        let before = self.list.len();
        self.list.retain(|(other, _)| other != key);
        self.list.len() != before
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use loof_ipc::dock::StartSource;

    use super::*;
    use crate::dock::EntryKind;

    fn entry(key: &str, focused: bool) -> Entry {
        Entry {
            contrast: Default::default(),
            key: key.into(),
            label: key.into(),
            icon: None,
            windows: vec![1],
            focused: focused.then_some(1),
            minimized: Vec::new(),
            pinned: false,
            items: Vec::new(),
            kind: EntryKind::Application,
        }
    }

    fn start(key: &str, seq: u64) -> Starting {
        Starting {
            app_key: key.into(),
            source: StartSource::FirstWindow,
            seq,
        }
    }

    fn ms(base: Instant, value: u64) -> Instant {
        base + Duration::from_millis(value)
    }

    #[test]
    fn the_focus_is_taken_by_the_item_that_holds_it_now_and_did_not_before() {
        let row = [entry("a", false), entry("b", true), entry("c", false)];
        assert_eq!(focused_key(&row), Some("b"));
        assert_eq!(taken(None, &row), Some("b"), "from nothing");
        assert_eq!(taken(Some("a"), &row), Some("b"), "from another");
        assert_eq!(taken(Some("b"), &row), None, "it held it already");

        // The desktop, the Dock itself or a window the core does not list: nobody holds it.
        let none = [entry("a", false), entry("b", false)];
        assert_eq!(focused_key(&none), None);
        assert_eq!(taken(Some("a"), &none), None);
        assert_eq!(taken(None, &none), None);
        assert_eq!(taken(Some("a"), &[] as &[Entry]), None);
    }

    #[test]
    fn the_echo_of_a_click_answers_one_focus_of_that_item_and_fades_away() {
        let now = Instant::now();
        let mut clicks = Clicks::default();
        assert!(!clicks.echoed("a", now), "no click, no echo");

        clicks.noted("a", now);
        assert!(!clicks.echoed("b", ms(now, 100)), "another item's focus");
        assert!(clicks.echoed("a", ms(now, 100)));
        assert!(
            !clicks.echoed("a", ms(now, 150)),
            "a click answers one focus"
        );

        // A click that nothing followed is forgotten, not kept for a later focus.
        clicks.noted("a", now);
        assert!(!clicks.echoed("a", ms(now, 1_200)));
        clicks.noted("a", now);
        assert!(clicks.echoed("a", ms(now, 1_199)));

        // Two clicks on two items are two echoes; a second click on one replaces the first.
        clicks.noted("a", now);
        clicks.noted("b", ms(now, 10));
        clicks.noted("a", ms(now, 20));
        assert!(clicks.echoed("b", ms(now, 30)));
        assert!(clicks.echoed("a", ms(now, 30)));
    }

    #[test]
    fn the_first_state_is_the_shell_as_it_stands_and_each_start_is_played_once() {
        let mut ledger = Ledger::default();
        // The Dock connects while the core remembers two starts: neither is played.
        assert!(
            ledger
                .fresh(&[start("old", 3), start("older", 4)])
                .is_empty()
        );
        assert!(
            ledger
                .fresh(&[start("old", 3), start("older", 4)])
                .is_empty()
        );

        // A new one comes, alone or with the old ones still told.
        let fresh = ledger.fresh(&[start("older", 4), start("a", 5)]);
        assert_eq!(fresh, [start("a", 5)]);
        assert!(ledger.fresh(&[start("a", 5)]).is_empty(), "once");
        assert!(ledger.fresh(&[]).is_empty());
        assert!(ledger.fresh(&[start("a", 5)]).is_empty(), "never again");

        // Two at once, in the order the core told them.
        let fresh = ledger.fresh(&[start("b", 6), start("c", 7)]);
        assert_eq!(fresh, [start("b", 6), start("c", 7)]);
    }

    #[test]
    fn a_core_that_began_again_is_rebased_and_never_replayed() {
        let mut ledger = Ledger::default();
        assert!(ledger.fresh(&[]).is_empty());
        assert_eq!(ledger.fresh(&[start("a", 40)]), [start("a", 40)]);
        // The counter went down: another core, whose old starts are not news to this Dock.
        assert!(ledger.fresh(&[start("x", 2)]).is_empty());
        assert_eq!(
            ledger.fresh(&[start("x", 2), start("y", 3)]),
            [start("y", 3)]
        );
    }

    #[test]
    fn an_application_without_an_icon_is_expected_for_four_seconds_and_once() {
        let now = Instant::now();
        let mut expected = Expected::default();
        assert!(expected.is_empty());
        expected.expect("a", now);
        expected.expect("b", ms(now, 1_000));
        assert!(
            !expected.arrived("c", ms(now, 1_100)),
            "nobody waited for it"
        );
        assert!(expected.arrived("a", ms(now, 3_999)));
        assert!(!expected.arrived("a", ms(now, 4_000)), "spent");
        assert!(
            !expected.arrived("b", ms(now, 5_000)),
            "it waited from 1 000 ms, 4 000 ms is over"
        );
        assert!(expected.is_empty());

        // Told twice, expected from the later time.
        expected.expect("a", now);
        expected.expect("a", ms(now, 3_000));
        assert!(expected.arrived("a", ms(now, 6_000)));
    }
}
