//! Idle opacity of application icons: the icon of a pinned application that has no window
//! is drawn at `modules.applications.icons.idle-opacity`, to tell what runs from what is only a
//! shortcut.
//!
//! It is a plain opacity of the element, applied at paint time: the images of the icon cache are
//! never redrawn for it, and at 1 (the default) nothing is applied at all.
//!
//! "Not launched" means "without a window": an application that lives in the notification area
//! fades too. The rules, in [`opacity`]:
//!
//! - only a pinned application is concerned: an open one that is not pinned always has a window,
//!   and a group, a file or a folder never runs;
//! - a window anywhere counts, whatever the screen: on a Bar of the scope `this_monitor`, an
//!   application open on another screen is not faded;
//! - the icon lights up as soon as it is clicked ([`Lit`]) and until its window shows, for a
//!   moment at most;
//! - the pointer does not light it: a faded icon under the pointer keeps its fade and only gets
//!   the usual hover of the item (its chip background);
//! - no animation: the change is immediate.

use std::time::{Duration, Instant};

/// How long a launched icon stays lit while its window has not shown: a launch that never gets one
/// fades again after this.
pub const LIT_FOR: Duration = Duration::from_secs(10);

/// The opacity read from a Theme, bounded: a value that is not a number leaves the icon alone.
pub fn clamp(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0., 1.)
    } else {
        1.
    }
}

/// What the host knows of an item that decides whether its icon fades.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Presence {
    /// A real application: neither a group tile nor a pinned file or folder.
    pub application: bool,
    pub pinned: bool,
    /// It has a window in what this list shows.
    pub window: bool,
    /// It has a window the list does not show: on another screen, for a Bar of `this_monitor`.
    pub window_elsewhere: bool,
    /// It was clicked to launch and its window has not shown yet.
    pub launching: bool,
}

impl Presence {
    /// A pinned application at rest, with no window anywhere and nothing under way.
    pub fn is_idle(self) -> bool {
        self.application && self.pinned && !self.window && !self.window_elsewhere && !self.launching
    }
}

/// Opacity of the icon of an item: `idle` while it is idle, 1 otherwise. `idle` at 1 is answered
/// without looking at the item.
pub fn opacity(idle: f32, presence: Presence) -> f32 {
    if idle >= 1. || !presence.is_idle() {
        1.
    } else {
        idle
    }
}

/// The applications clicked to launch whose window has not shown yet.
#[derive(Clone, Debug, Default)]
pub struct Lit {
    keys: Vec<(String, Instant)>,
}

impl Lit {
    /// `key` was clicked to launch at `now`.
    pub fn light(&mut self, key: &str, now: Instant) {
        self.keys.retain(|(lit, _)| lit != key);
        self.keys.push((key.to_owned(), now));
    }

    /// Is `key` lit at `now`?
    pub fn is_lit(&self, key: &str, now: Instant) -> bool {
        self.keys
            .iter()
            .any(|(lit, since)| lit == key && now.saturating_duration_since(*since) < LIT_FOR)
    }

    /// Forgets those whose window showed (`has_window`) and those that waited for too long.
    pub fn settle(&mut self, has_window: impl Fn(&str) -> bool, now: Instant) {
        self.keys.retain(|(key, since)| {
            now.saturating_duration_since(*since) < LIT_FOR && !has_window(key)
        });
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// How long until the first lit key times out, to wake up and fade it again; `None` when
    /// nothing is lit.
    pub fn next_expiry(&self, now: Instant) -> Option<Duration> {
        self.keys
            .iter()
            .map(|(_, since)| LIT_FOR.saturating_sub(now.saturating_duration_since(*since)))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned() -> Presence {
        Presence {
            application: true,
            pinned: true,
            ..Presence::default()
        }
    }

    #[test]
    fn a_pinned_application_without_a_window_fades() {
        assert_eq!(opacity(0.4, pinned()), 0.4);
    }

    #[test]
    fn the_default_changes_nothing() {
        assert_eq!(opacity(1., pinned()), 1.);
    }

    #[test]
    fn a_window_keeps_the_icon_whole() {
        let open = Presence {
            window: true,
            ..pinned()
        };
        assert_eq!(opacity(0.4, open), 1.);
    }

    #[test]
    fn a_window_on_another_screen_counts_as_open() {
        let elsewhere = Presence {
            window_elsewhere: true,
            ..pinned()
        };
        assert_eq!(opacity(0.4, elsewhere), 1.);
    }

    #[test]
    fn a_launching_application_lights_up_before_its_window() {
        let launching = Presence {
            launching: true,
            ..pinned()
        };
        assert_eq!(opacity(0.4, launching), 1.);
    }

    #[test]
    fn what_is_not_a_pinned_application_never_fades() {
        let unpinned = Presence {
            pinned: false,
            ..pinned()
        };
        let folder = Presence {
            application: false,
            ..pinned()
        };
        assert_eq!(opacity(0.4, unpinned), 1.);
        assert_eq!(opacity(0.4, folder), 1.);
    }

    #[test]
    fn the_value_of_a_theme_is_bounded() {
        assert_eq!(clamp(0.4), 0.4);
        assert_eq!(clamp(-3.), 0.);
        assert_eq!(clamp(7.), 1.);
        assert_eq!(clamp(f32::NAN), 1.);
    }

    #[test]
    fn a_launch_stays_lit_until_its_window_shows_or_it_times_out() {
        let start = Instant::now();
        let mut lit = Lit::default();
        lit.light("a", start);
        assert!(lit.is_lit("a", start + Duration::from_secs(1)));
        assert!(!lit.is_lit("b", start));
        assert!(!lit.is_lit("a", start + LIT_FOR));
        // The window showed: forgotten at the next settling, even before the timeout.
        lit.settle(|key| key == "a", start + Duration::from_secs(2));
        assert!(lit.is_empty());
        // A launch that never gets a window is forgotten once it waited long enough.
        lit.light("c", start);
        lit.settle(|_| false, start + Duration::from_secs(5));
        assert!(!lit.is_empty());
        lit.settle(|_| false, start + LIT_FOR);
        assert!(lit.is_empty());
    }

    #[test]
    fn the_next_expiry_is_the_oldest_launch() {
        let start = Instant::now();
        let mut lit = Lit::default();
        assert_eq!(lit.next_expiry(start), None);
        lit.light("a", start);
        lit.light("b", start + Duration::from_secs(4));
        assert_eq!(lit.next_expiry(start), Some(LIT_FOR));
        assert_eq!(
            lit.next_expiry(start + Duration::from_secs(6)),
            Some(Duration::from_secs(4))
        );
        // Lit again, a launch starts its wait over.
        lit.light("a", start + Duration::from_secs(8));
        assert_eq!(
            lit.next_expiry(start + Duration::from_secs(8)),
            Some(Duration::from_secs(6))
        );
        assert_eq!(lit.next_expiry(start + LIT_FOR * 3), Some(Duration::ZERO));
    }
}
