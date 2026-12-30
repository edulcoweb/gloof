//! What the core decides about the Bar's update element and about the autonomous checks,
//! kept as pure functions so that the service ([`super::session`]) only has to wire them:
//!
//! - which Bar receives the offer, and what to send when the offer or the target changes;
//! - when the next check of the feed happens.

use std::time::Duration;

use loof_ipc::SurfaceId;
use loof_ipc::update::OfferEvent;

/// First check, counted from the start of the session: late enough to leave the start-up alone.
pub const FIRST_CHECK: Duration = Duration::from_secs(3 * 60);
/// Every check after the first.
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Seconds before the first check (test harness); `0` checks as soon as the service is up. Ignored
/// on the public install, like the next one.
pub const FIRST_CHECK_ENV: &str = "LOOF_UPDATE_FIRST_CHECK_S";
/// Seconds between two checks (test harness); at least `1`.
pub const CHECK_EVERY_ENV: &str = "LOOF_UPDATE_CHECK_EVERY_S";

/// A Bar as the configuration declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarSlot {
    pub surface: SurfaceId,
    /// Its `monitor` target, as `SurfaceConfig::monitor_or_default` gives it.
    pub monitor: String,
}

/// The Bar that shows the offer: the first declared one whose monitor is the primary monitor.
/// Declaration order decides when several Bars share it; none on the primary monitor, no offer.
pub fn target_bar(
    bars: &[BarSlot],
    on_primary_monitor: impl Fn(&str) -> bool,
) -> Option<&SurfaceId> {
    bars.iter()
        .find(|bar| on_primary_monitor(&bar.monitor))
        .map(|bar| &bar.surface)
}

/// Whether the monitor target of a surface designates the primary monitor right now. Like the UI
/// host, an unknown or disconnected target falls back to the primary monitor, so it counts.
pub fn is_primary_monitor(target: &str) -> bool {
    let target = target.trim();
    if target.is_empty() || target.eq_ignore_ascii_case("primary") {
        return true;
    }
    let primary = loof_monitor::primary_device();
    !primary.is_empty() && loof_monitor::resolve(target).eq_ignore_ascii_case(&primary)
}

/// What was last pushed: to which Bar, and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub surface: SurfaceId,
    pub event: OfferEvent,
}

impl Sent {
    /// What is now on `target`'s screen once `event` has been pushed; nothing without a target.
    pub fn after(target: Option<&SurfaceId>, event: OfferEvent) -> Option<Self> {
        target.map(|surface| Self {
            surface: surface.clone(),
            event,
        })
    }
}

/// The messages to push so that `target` shows `event`, knowing what `last` pushed. The same
/// payload to the same Bar is not sent twice; a Bar that stops being the target while it shows an
/// offer is told to show nothing.
pub fn plan(
    last: Option<&Sent>,
    target: Option<&SurfaceId>,
    event: OfferEvent,
) -> Vec<(SurfaceId, OfferEvent)> {
    let mut sends = Vec::new();
    if let Some(previous) = last
        && Some(&previous.surface) != target
        && previous.event.shows()
    {
        sends.push((previous.surface.clone(), OfferEvent::gloof(None)));
    }
    if let Some(next) = Sent::after(target, event)
        && last != Some(&next)
    {
        sends.push((next.surface, next.event));
    }
    sends
}

/// When the autonomous checks happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
    pub first: Duration,
    pub every: Duration,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            first: FIRST_CHECK,
            every: CHECK_EVERY,
        }
    }
}

impl Schedule {
    /// The defaults, unless the harness overrides them off the public install. A value that
    /// is not a whole number of seconds (or `0` for the period, which would spin) is ignored.
    pub fn from_env() -> Self {
        let public = std::env::current_exe()
            .is_ok_and(|exe| loof_profile::install::public_install_root(&exe).is_some());
        Self::for_install(
            public,
            std::env::var(FIRST_CHECK_ENV).ok().as_deref(),
            std::env::var(CHECK_EVERY_ENV).ok().as_deref(),
        )
    }

    /// [`Self::from_values`] off the public install, the defaults on it.
    pub fn for_install(public: bool, first: Option<&str>, every: Option<&str>) -> Self {
        if public {
            Self::default()
        } else {
            Self::from_values(first, every)
        }
    }

    pub fn from_values(first: Option<&str>, every: Option<&str>) -> Self {
        let seconds = |value: Option<&str>| value?.trim().parse::<u64>().ok();
        let default = Self::default();
        Self {
            first: seconds(first).map_or(default.first, Duration::from_secs),
            every: seconds(every)
                .filter(|seconds| *seconds > 0)
                .map_or(default.every, Duration::from_secs),
        }
    }

    /// How long to wait before check number `done` (0 is the first of the session).
    pub fn delay(&self, done: u64) -> Duration {
        if done == 0 { self.first } else { self.every }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_ipc::update::UpdateOffer;

    fn surface(name: &str) -> SurfaceId {
        SurfaceId::new_public(name).unwrap()
    }

    fn slot(name: &str, monitor: &str) -> BarSlot {
        BarSlot {
            surface: surface(name),
            monitor: monitor.into(),
        }
    }

    fn offer(version: &str) -> Option<UpdateOffer> {
        Some(UpdateOffer {
            version: version.into(),
            size_bytes: 10,
            state: Default::default(),
        })
    }

    #[test]
    fn the_first_declared_bar_on_the_primary_monitor_gets_the_offer() {
        let on_primary = |monitor: &str| monitor == "primary" || monitor == "DISPLAY1";
        let bars = [
            slot("side", "DISPLAY2"),
            slot("top", "DISPLAY1"),
            slot("bottom", "primary"),
        ];
        assert_eq!(target_bar(&bars, on_primary), Some(&surface("top")));
        assert_eq!(target_bar(&bars[2..], on_primary), Some(&surface("bottom")));
        // Declaration order, not name order, decides.
        let reversed = [slot("bottom", "primary"), slot("top", "DISPLAY1")];
        assert_eq!(target_bar(&reversed, on_primary), Some(&surface("bottom")));
        // No Bar on the primary monitor: nobody shows it.
        assert_eq!(target_bar(&bars[..1], on_primary), None);
        assert_eq!(target_bar(&[], on_primary), None);
    }

    #[test]
    fn the_monitor_aliases_of_the_primary_monitor_need_no_lookup() {
        for target in ["primary", "PRIMARY", " primary ", ""] {
            assert!(is_primary_monitor(target), "{target:?}");
        }
    }

    #[test]
    fn the_same_payload_is_not_sent_twice_to_the_same_bar() {
        let top = surface("top");
        let shown = Sent::after(Some(&top), OfferEvent::gloof(offer("0.2.0")));
        assert_eq!(
            plan(None, Some(&top), OfferEvent::gloof(offer("0.2.0"))),
            [(top.clone(), OfferEvent::gloof(offer("0.2.0")))]
        );
        assert!(
            plan(
                shown.as_ref(),
                Some(&top),
                OfferEvent::gloof(offer("0.2.0"))
            )
            .is_empty()
        );
        // A change goes out, whether to another version or to nothing.
        assert_eq!(
            plan(
                shown.as_ref(),
                Some(&top),
                OfferEvent::gloof(offer("0.3.0"))
            ),
            [(top.clone(), OfferEvent::gloof(offer("0.3.0")))]
        );
        assert_eq!(
            plan(shown.as_ref(), Some(&top), OfferEvent::gloof(None)),
            [(top.clone(), OfferEvent::gloof(None))]
        );
        // Nothing yet pushed: `null` is pushed once (the Bar's state is unknown), then not again.
        let nothing = plan(None, Some(&top), OfferEvent::gloof(None));
        assert_eq!(nothing, [(top.clone(), OfferEvent::gloof(None))]);
        let quiet = Sent::after(Some(&top), OfferEvent::gloof(None));
        assert!(plan(quiet.as_ref(), Some(&top), OfferEvent::gloof(None)).is_empty());
        // No target, nothing to push.
        assert!(plan(None, None, OfferEvent::gloof(offer("0.2.0"))).is_empty());
        assert!(plan(quiet.as_ref(), None, OfferEvent::gloof(offer("0.2.0"))).is_empty());
    }

    #[test]
    fn a_bar_that_stops_being_the_target_is_told_to_show_nothing() {
        let (top, side) = (surface("top"), surface("side"));
        let shown = Sent::after(Some(&top), OfferEvent::gloof(offer("0.2.0")));
        assert_eq!(
            plan(
                shown.as_ref(),
                Some(&side),
                OfferEvent::gloof(offer("0.2.0"))
            ),
            [
                (top.clone(), OfferEvent::gloof(None)),
                (side.clone(), OfferEvent::gloof(offer("0.2.0"))),
            ]
        );
        // A Bar that showed only Theme updates is cleared too.
        let themes = OfferEvent {
            offer: None,
            themes: vec![loof_ipc::update::ThemeWaiting {
                id: "daylight".into(),
                name: "Daylight".into(),
                version: "1.1.0".into(),
            }],
        };
        let shown_themes = Sent::after(Some(&top), themes.clone());
        assert_eq!(
            plan(shown_themes.as_ref(), Some(&side), themes.clone()),
            [
                (top.clone(), OfferEvent::gloof(None)),
                (side.clone(), themes)
            ]
        );
        // No target left: the old one is cleared, nobody else is addressed.
        assert_eq!(
            plan(shown.as_ref(), None, OfferEvent::gloof(offer("0.2.0"))),
            [(top.clone(), OfferEvent::gloof(None))]
        );
        // The old Bar showed nothing: it needs no message.
        let quiet = Sent::after(Some(&top), OfferEvent::gloof(None));
        assert_eq!(
            plan(quiet.as_ref(), Some(&side), OfferEvent::gloof(None)),
            [(side, OfferEvent::gloof(None))]
        );
    }

    #[test]
    fn the_checks_start_after_three_minutes_then_every_six_hours() {
        let schedule = Schedule::default();
        assert_eq!(schedule.delay(0), Duration::from_secs(180));
        assert_eq!(schedule.delay(1), Duration::from_secs(6 * 3600));
        assert_eq!(schedule.delay(41), schedule.delay(1));
    }

    #[test]
    fn the_harness_overrides_the_delays_and_junk_is_ignored() {
        let fast = Schedule::from_values(Some("0"), Some("2"));
        assert_eq!(fast.delay(0), Duration::ZERO);
        assert_eq!(fast.delay(1), Duration::from_secs(2));
        assert_eq!(
            Schedule::from_values(Some(" 5 "), None),
            Schedule {
                first: Duration::from_secs(5),
                every: CHECK_EVERY
            }
        );
        for junk in ["", "soon", "-3", "1.5"] {
            assert_eq!(
                Schedule::from_values(Some(junk), Some(junk)),
                Schedule::default(),
                "{junk:?}"
            );
        }
        // A period of zero would spin: the default stays.
        assert_eq!(Schedule::from_values(None, Some("0")).every, CHECK_EVERY);
    }

    #[test]
    fn the_public_install_keeps_the_default_cadence() {
        assert_eq!(
            Schedule::for_install(true, Some("0"), Some("2")),
            Schedule::default()
        );
        assert_eq!(
            Schedule::for_install(false, Some("0"), Some("2")),
            Schedule::from_values(Some("0"), Some("2"))
        );
    }
}
