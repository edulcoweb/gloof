//! Presence of the surfaces according to the plugged monitors. A surface
//! whose target monitor is absent disappears: window hidden, reserved band released, surface at
//! rest. When no surface is visible any more, only the fallback group (the surfaces aiming at the
//! same monitor as the first declared Bar, or else the first surface) moves to the primary monitor.
//! The same goes when surfaces remain but no Bar does: the gloof systray icon and the Brand module,
//! the only visible paths to Settings, live in the Bars. In that case a non-Bar surface only
//! comes back if the primary monitor does not already hold a surface on its edge. Evaluated once
//! every surface is placed, then on each display change.

use std::cell::{Cell, RefCell};

/// Placed surface, as the presence puts it back.
pub struct Entry {
    pub hwnd: isize,
    pub target: String,
    pub seat: crate::native::Seat,
    /// A Bar: it carries the systray and the Brand module, hence the visible path to Settings.
    pub bar: bool,
}

/// Screen retained for a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Its target screen.
    Target,
    /// The main screen, for lack of any other visible surface.
    Fallback,
    /// None: the surface disappears.
    Hidden,
}

thread_local! {
    static EXPECTED: Cell<usize> = const { Cell::new(0) };
    static FALLBACK: RefCell<String> = const { RefCell::new(String::new()) };
    static ENTRIES: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    /// The screen each shown surface was last placed on, by window; a hidden one has none.
    static PLACED: RefCell<std::collections::HashMap<isize, loof_monitor::MonitorBounds>> =
        RefCell::new(std::collections::HashMap::new());
    /// The first complete evaluation took place: until then, a surface stands on its target.
    static EVALUATED: Cell<bool> = const { Cell::new(false) };
    /// The windows a preview of Settings puts away: a surface it removes or puts in standby.
    static PUT_AWAY: RefCell<std::collections::HashSet<isize>> =
        RefCell::new(std::collections::HashSet::new());
}

/// A preview of Settings puts the surface away, or brings it back: hidden with its band
/// given back, like a surface whose screen is unplugged, whatever its screen. Says whether that
/// changed anything.
pub fn put_away(hwnd: isize, away: bool) -> bool {
    let changed = PUT_AWAY.with_borrow_mut(|put_away| {
        if away {
            put_away.insert(hwnd)
        } else {
            put_away.remove(&hwnd)
        }
    });
    if changed && EVALUATED.get() {
        apply();
    }
    changed
}

/// The window of a surface a preview brought is gone: the presence no longer counts it, and
/// the foreground no longer tracks its handle, which Windows may give to a later window.
pub fn forget(hwnd: isize) {
    ENTRIES.with_borrow_mut(|entries| entries.retain(|entry| entry.hwnd != hwnd));
    PLACED.with_borrow_mut(|placed| placed.remove(&hwnd));
    PUT_AWAY.with_borrow_mut(|put_away| put_away.remove(&hwnd));
    crate::foreground::forget(hwnd);
}

/// A surface put away is hidden, wherever the screens would place it: it never falls back to the
/// primary monitor either.
fn hide_put_away(placements: &mut [Placement], away: &[bool]) {
    for (placement, away) in placements.iter_mut().zip(away) {
        if *away {
            *placement = Placement::Hidden;
        }
    }
}

/// The screen a surface stands on now: the one [`apply`] placed it on, or its target before the
/// first evaluation. `None` while it is hidden.
fn screen_of(hwnd: isize, target: &str) -> Option<loof_monitor::MonitorBounds> {
    if EVALUATED.get() {
        PLACED.with_borrow(|placed| placed.get(&hwnd).copied())
    } else {
        crate::monitor::find(target).map(|target| target.bounds)
    }
}

/// Is the surface shown, on its screen or on the main one in its stead?
pub fn is_shown(hwnd: isize) -> bool {
    let target = ENTRIES.with_borrow(|entries| {
        entries
            .iter()
            .find(|entry| entry.hwnd == hwnd)
            .map(|entry| entry.target.clone())
    });
    target.is_some_and(|target| screen_of(hwnd, &target).is_some())
}

/// A surface takes another seat while the shell runs: a preview or a Save moved it
/// or changed its thickness. The seat is kept for the next evaluation; with `place`, the window
/// moves there at once, on the screen it stands on. A hidden surface only keeps it.
pub fn reseat(hwnd: isize, seat: crate::native::Seat, place: bool) {
    let target = ENTRIES.with_borrow_mut(|entries| {
        let entry = entries.iter_mut().find(|entry| entry.hwnd == hwnd)?;
        entry.seat = seat;
        Some(entry.target.clone())
    });
    let Some(target) = target else {
        return;
    };
    if let (true, Some(screen)) = (place, screen_of(hwnd, &target)) {
        crate::native::place(hwnd, screen, seat);
    }
}

/// Number of surfaces to place before the first complete evaluation, and screen targeted by the
/// fallback group (see [`fallback_target`]).
pub fn expect(count: usize, fallback: String) {
    EXPECTED.set(count);
    FALLBACK.replace(fallback);
}

fn in_fallback_group(target: &str) -> bool {
    FALLBACK.with_borrow(|fallback| fallback.eq_ignore_ascii_case(target.trim()))
}

/// Screen targeted by the fallback group among the `(type, screen)` declarations.
pub fn fallback_target<'a>(surfaces: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let surfaces: Vec<_> = surfaces.into_iter().collect();
    surfaces
        .iter()
        .find(|(kind, _)| *kind == "bar")
        .or_else(|| surfaces.first())
        .map(|(_, monitor)| monitor.trim().to_owned())
        .unwrap_or_default()
}

/// Placement of each surface: `present[i]` says whether the screen of surface `i` is connected,
/// `bar[i]` whether it is a Bar. The fallback group goes back to the main screen when no
/// surface is visible any more, or when Bars are declared but none is visible:
/// Settings stays reachable from the gloof systray icon.
pub fn decide(present: &[bool], fallback: &[bool], bar: &[bool]) -> Vec<Placement> {
    let any = present.iter().any(|&present| present);
    let bars_declared = bar.iter().any(|&bar| bar);
    let bar_visible = present
        .iter()
        .zip(bar)
        .any(|(&present, &bar)| present && bar);
    let needs_fallback = !any || (bars_declared && !bar_visible);
    present
        .iter()
        .zip(fallback)
        .map(|(&present, &fallback)| {
            if present {
                Placement::Target
            } else if needs_fallback && fallback {
                Placement::Fallback
            } else {
                Placement::Hidden
            }
        })
        .collect()
}

/// A fallback surface that is not a Bar gives way when a surface already on the primary monitor
/// holds the same edge: a Bar must come back, a Dock only joins it on an edge nothing holds
/// there. `on_primary[i]` says surface `i` is placed on its own target, the primary monitor.
fn yield_taken_edges(
    placements: &mut [Placement],
    on_primary: &[bool],
    edges: &[crate::args::Edge],
    bar: &[bool],
) {
    for i in 0..placements.len() {
        if placements[i] == Placement::Fallback
            && !bar[i]
            && (0..placements.len()).any(|j| on_primary[j] && edges[j] == edges[i])
        {
            placements[i] = Placement::Hidden;
        }
    }
}

/// Adds a placed surface; the complete evaluation waits for the last one. Until then, a surface
/// whose screen is missing disappears at once, so as not to appear for a moment elsewhere.
pub fn register(entry: Entry) {
    let absent = crate::monitor::find(&entry.target).is_none();
    let hwnd = entry.hwnd;
    let complete = ENTRIES.with_borrow_mut(|entries| {
        entries.push(entry);
        entries.len() >= EXPECTED.get()
    });
    if complete {
        apply();
    } else if absent {
        show(hwnd, Placement::Hidden, None, None);
    }
}

/// Evaluates and applies the presence of all the surfaces.
pub fn apply() {
    let entries: Vec<(isize, String, crate::native::Seat, bool, bool)> =
        ENTRIES.with_borrow_mut(|entries| {
            entries.retain(|entry| crate::native::is_window(entry.hwnd));
            entries
                .iter()
                .map(|entry| {
                    (
                        entry.hwnd,
                        entry.target.clone(),
                        entry.seat,
                        in_fallback_group(&entry.target),
                        entry.bar,
                    )
                })
                .collect()
        });
    let targets: Vec<_> = entries
        .iter()
        .map(|(_, target, ..)| crate::monitor::find(target))
        .collect();
    let present: Vec<bool> = targets.iter().map(Option::is_some).collect();
    let fallback: Vec<bool> = entries.iter().map(|entry| entry.3).collect();
    let bar: Vec<bool> = entries.iter().map(|entry| entry.4).collect();
    let primary = crate::monitor::find("primary");
    let mut placements = decide(&present, &fallback, &bar);
    let on_primary: Vec<bool> = placements
        .iter()
        .zip(&targets)
        .map(|(&placement, target)| {
            placement == Placement::Target
                && target.as_ref().map(|target| target.bounds)
                    == primary.as_ref().map(|primary| primary.bounds)
        })
        .collect();
    let edges: Vec<_> = entries.iter().map(|entry| entry.2.edge).collect();
    yield_taken_edges(&mut placements, &on_primary, &edges, &bar);
    let away: Vec<bool> = PUT_AWAY.with_borrow(|put_away| {
        entries
            .iter()
            .map(|entry| put_away.contains(&entry.0))
            .collect()
    });
    hide_put_away(&mut placements, &away);
    for ((placement, target), (hwnd, name, seat, ..)) in
        placements.into_iter().zip(targets).zip(&entries)
    {
        let bounds = match placement {
            Placement::Target => target.map(|target| target.bounds),
            Placement::Fallback => primary.as_ref().map(|primary| primary.bounds),
            Placement::Hidden => None,
        };
        loof_shell_native::glass_log::line(&format!(
            "surface {hwnd:#x} ({name}) : {}",
            match (placement, bounds) {
                (Placement::Hidden, _) | (_, None) => "hidden, monitor absent".to_owned(),
                (placement, Some(bounds)) => format!(
                    "{} {}x{} @ ({}, {})",
                    if placement == Placement::Fallback {
                        "fallen back to the primary"
                    } else {
                        "on its monitor"
                    },
                    bounds.width,
                    bounds.height,
                    bounds.x,
                    bounds.y
                ),
            }
        ));
        show(*hwnd, placement, bounds, Some(*seat));
        // The scale the window stands at once placed: a change of the screen's scale that
        // left it at the former one shows here.
        if placement != Placement::Hidden {
            loof_shell_native::glass_log::line(&format!(
                "surface {hwnd:#x} placed at {} dpi",
                crate::native::dpi_of(*hwnd)
            ));
        }
    }
    EVALUATED.set(true);
    crate::popup::request_close();
    // A sample held for the editor opens again from a Bar that is still shown.
    crate::carve_sample::reopen_later();
}

fn show(
    hwnd: isize,
    placement: Placement,
    bounds: Option<loof_monitor::MonitorBounds>,
    seat: Option<crate::native::Seat>,
) {
    PLACED.with_borrow_mut(|placed| match bounds {
        Some(bounds) if placement != Placement::Hidden && seat.is_some() => {
            placed.insert(hwnd, bounds)
        }
        _ => placed.remove(&hwnd),
    });
    match bounds.zip(seat) {
        Some((bounds, seat)) if placement != Placement::Hidden => {
            crate::native::place(hwnd, bounds, seat);
            crate::native::show_window(hwnd);
            crate::native::set_appbar_hidden(hwnd, false);
            crate::foreground::set_absent(hwnd, false);
        }
        _ => {
            crate::foreground::set_absent(hwnd, true);
            crate::native::set_appbar_hidden(hwnd, true);
            crate::native::hide_window(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_a_preview_puts_away_is_hidden_wherever_it_would_stand() {
        let mut placements = [Placement::Target, Placement::Fallback, Placement::Target];
        hide_put_away(&mut placements, &[true, true, false]);
        assert_eq!(
            placements,
            [Placement::Hidden, Placement::Hidden, Placement::Target]
        );
    }

    #[test]
    fn surfaces_of_an_unplugged_monitor_disappear() {
        assert_eq!(
            decide(&[true, false, false], &[true, true, false], &[false; 3]),
            [Placement::Target, Placement::Hidden, Placement::Hidden]
        );
    }

    #[test]
    fn only_the_fallback_group_moves_to_the_primary_when_nothing_else_is_visible() {
        assert_eq!(
            decide(&[false, false, false], &[true, true, false], &[false; 3]),
            [Placement::Fallback, Placement::Fallback, Placement::Hidden]
        );
    }

    #[test]
    fn the_fallback_group_returns_when_only_docks_remain_visible() {
        // Surfaces: Bar (unplugged screen), its Dock (same screen), a Dock on a screen still there.
        assert_eq!(
            decide(
                &[false, false, true],
                &[true, true, false],
                &[true, false, false]
            ),
            [Placement::Fallback, Placement::Fallback, Placement::Target]
        );
    }

    #[test]
    fn a_dock_does_not_come_back_onto_an_edge_the_primary_already_holds() {
        use crate::args::Edge;
        // Bar and Dock of an unplugged screen, plus a bottom Dock on the primary monitor.
        let mut placements = decide(
            &[false, false, true],
            &[true, true, false],
            &[true, false, false],
        );
        let edges = [Edge::Top, Edge::Bottom, Edge::Bottom];
        yield_taken_edges(
            &mut placements,
            &[false, false, true],
            &edges,
            &[true, false, false],
        );
        assert_eq!(
            placements,
            [Placement::Fallback, Placement::Hidden, Placement::Target]
        );
        // Another edge: no overlap, the Dock comes back with the Bar.
        let mut placements = decide(
            &[false, false, true],
            &[true, true, false],
            &[true, false, false],
        );
        let edges = [Edge::Top, Edge::Left, Edge::Bottom];
        yield_taken_edges(
            &mut placements,
            &[false, false, true],
            &edges,
            &[true, false, false],
        );
        assert_eq!(
            placements,
            [Placement::Fallback, Placement::Fallback, Placement::Target]
        );
    }

    #[test]
    fn a_visible_bar_keeps_the_other_surfaces_hidden() {
        assert_eq!(
            decide(
                &[false, true, false],
                &[true, false, true],
                &[true, true, false]
            ),
            [Placement::Hidden, Placement::Target, Placement::Hidden]
        );
    }

    #[test]
    fn without_any_declared_bar_a_visible_surface_is_enough() {
        assert_eq!(
            decide(&[false, true], &[true, false], &[false, false]),
            [Placement::Hidden, Placement::Target]
        );
    }

    #[test]
    fn the_fallback_group_follows_the_first_bar_or_the_first_surface() {
        assert_eq!(
            fallback_target([("dock", "edid:A"), ("bar", "edid:B"), ("bar", "edid:C")]),
            "edid:B"
        );
        assert_eq!(
            fallback_target([("dock", "edid:A"), ("dock", "edid:B")]),
            "edid:A"
        );
    }
}
