//! The set of surfaces the host shows, and how a Save changes it without a restart of the core.
//!
//! A surface that comes, goes or is renamed, its presence on the desktop (`enabled`) and its screen
//! (`monitor`) decide which windows the host opens, and where. The host opens them at its launch
//! only: a Save that changes them asks the supervision to relaunch the host alone with the new set
//! ([`request_relaunch`]), while the core keeps its services, the Launcher's shortcut and the
//! connection of Settings. A preview never relaunches: it has the host put away the surfaces the
//! draft no longer shows ([`put_away_by`]) and open the ones it brings ([`arrivals_by`]).

use std::sync::atomic::AtomicU64;
#[cfg(not(test))]
use std::sync::atomic::Ordering;

use crate::config::{self, SurfaceConfig};

/// The surfaces that get a window: those not in standby (`enabled = false`). A surface in
/// standby keeps its data (pinned applications, Effects, Theme layers) but the host never hears of
/// it, so it reserves no band and stays out of the presence fallback. A file where every surface is
/// in standby (written by hand: Settings refuses it) would leave no way to Settings: all of
/// them are shown then, and the core says so.
pub(crate) fn shown_surfaces(surfaces: &[SurfaceConfig]) -> Vec<SurfaceConfig> {
    let shown: Vec<SurfaceConfig> = surfaces
        .iter()
        .filter(|surface| surface.is_enabled())
        .cloned()
        .collect();
    if shown.is_empty() && !surfaces.is_empty() {
        eprintln!(
            "[loof-core] every surface is in standby (`enabled = false`): all are shown, so that Settings stays reachable"
        );
        return surfaces.to_vec();
    }
    shown
}

/// What the host opens a window for: a surface, by its name and type, on its screen. Its geometry
/// is not part of it: the host follows that live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostSurface {
    pub name: String,
    pub kind: config::SurfaceKind,
    pub monitor: String,
}

/// The set of the host that shows `shown`, in declaration order: the first Bar is the one the
/// presence fallback and the update offer look for first.
pub(crate) fn host_set(shown: &[SurfaceConfig]) -> Vec<HostSurface> {
    shown
        .iter()
        .map(|surface| HostSurface {
            name: surface.name.clone(),
            kind: surface.kind,
            monitor: surface.monitor_or_default(),
        })
        .collect()
}

/// The set of the host of a configuration, `None` when its surfaces cannot be resolved.
pub(crate) fn host_set_of(config: &config::Config) -> Option<Vec<HostSurface>> {
    let surfaces = config.effective_surfaces().ok()?;
    Some(host_set(&shown_surfaces(&surfaces)))
}

/// Does going from `running` to `candidate` change the windows the host opens? Then the Save that
/// applies it relaunches the host. A configuration that cannot be resolved changes nothing
/// here: it never reaches a Save.
pub(crate) fn relaunches_the_host(running: &config::Config, candidate: &config::Config) -> bool {
    match (host_set_of(running), host_set_of(candidate)) {
        (Some(running), Some(candidate)) => running != candidate,
        _ => false,
    }
}

/// The surfaces the host shows for `running` that it would no longer show for `candidate`: removed,
/// renamed away, or put in standby. A preview puts them away; what comes waits for the Save.
/// A candidate that would show nothing puts nothing away: the way to Settings stays.
pub(crate) fn put_away_by(
    running: &config::Config,
    candidate: &config::Config,
) -> Vec<loof_ipc::SurfaceId> {
    let (Ok(running), Some(kept)) = (running.effective_surfaces(), host_set_of(candidate)) else {
        return Vec::new();
    };
    if kept.is_empty() {
        return Vec::new();
    }
    shown_surfaces(&running)
        .iter()
        .filter(|surface| !kept.iter().any(|kept| kept.name == surface.name))
        .map(SurfaceConfig::surface_id)
        .collect()
}

/// The surfaces the host would show for `candidate` and does not for `running`: added, renamed to,
/// or brought out of standby. A preview opens them. A name the running shell already shows
/// is never one: a surface whose type or screen changes waits for the Save.
pub(crate) fn arrivals_by(
    running: &config::Config,
    candidate: &config::Config,
) -> Vec<SurfaceConfig> {
    let (Some(shown), Ok(candidate)) = (host_set_of(running), candidate.effective_surfaces())
    else {
        return Vec::new();
    };
    shown_surfaces(&candidate)
        .into_iter()
        .filter(|surface| !shown.iter().any(|shown| shown.name == surface.name))
        .collect()
}

/// How many times a Save asked for the host to be relaunched with a new set of surfaces. The
/// supervision of the UI session notes it at each launch and ends the session when it moves.
#[cfg_attr(test, allow(dead_code))]
static RELAUNCHES: AtomicU64 = AtomicU64::new(0);

// Under test, each test thread counts its own requests: the tests that save a configuration run in
// parallel, and none of them may relaunch another's host.
#[cfg(test)]
thread_local! {
    static RELAUNCHES_IN_TEST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A Save changed the set of surfaces: the host is to be relaunched with it, the core stays.
pub(crate) fn request_relaunch() {
    #[cfg(test)]
    RELAUNCHES_IN_TEST.set(RELAUNCHES_IN_TEST.get() + 1);
    #[cfg(not(test))]
    RELAUNCHES.fetch_add(1, Ordering::SeqCst);
}

/// See [`RELAUNCHES`].
pub(crate) fn relaunch_requests() -> u64 {
    #[cfg(test)]
    return RELAUNCHES_IN_TEST.get();
    #[cfg(not(test))]
    RELAUNCHES.load(Ordering::SeqCst)
}

/// The surfaces a Save renames, `(from, to)`: what is kept by name follows them (a Dock's
/// `<surface>-taskbar.json`). The configuration only says which names go and which come, so a rename
/// is read where it cannot be mistaken: see [`renamed_in`].
pub(crate) fn renamed(before: &config::Config, after: &config::Config) -> Vec<(String, String)> {
    let (Ok(before), Ok(after)) = (before.effective_surfaces(), after.effective_surfaces()) else {
        return Vec::new();
    };
    let named = |surfaces: &[SurfaceConfig]| -> Vec<(config::SurfaceKind, String)> {
        surfaces
            .iter()
            .map(|surface| (surface.kind, surface.name.clone()))
            .collect()
    };
    renamed_in(&named(&before), &named(&after))
}

/// Settings renames a surface in place, so a rename is a surface of a type that goes where one of
/// the same type comes: after the same surface that stays (or first), in a list where the surfaces
/// that stay keep their order. Several such at one place pair in order, as many going as coming;
/// any other mix (one removed and another renamed at the same place) is left alone, and the state
/// of the one that goes stays on disk under its name, for a surface of that name that comes back.
fn renamed_in(
    before: &[(config::SurfaceKind, String)],
    after: &[(config::SurfaceKind, String)],
) -> Vec<(String, String)> {
    let named = |list: &[(config::SurfaceKind, String)], name: &str| {
        list.iter().any(|(_, other)| other == name)
    };
    // The surfaces of `kind` in `list` that `other` does not name, each with the last one before it
    // that `other` names too.
    let loose = |kind: config::SurfaceKind,
                 list: &[(config::SurfaceKind, String)],
                 other: &[(config::SurfaceKind, String)]| {
        let mut after_one = None;
        let mut loose = Vec::new();
        for (_, name) in list.iter().filter(|(of, _)| *of == kind) {
            if named(other, name) {
                after_one = Some(name.clone());
            } else {
                loose.push((after_one.clone(), name.clone()));
            }
        }
        loose
    };
    let mut kinds: Vec<config::SurfaceKind> = before.iter().map(|(kind, _)| *kind).collect();
    kinds.sort();
    kinds.dedup();
    let mut renames = Vec::new();
    for kind in kinds {
        let (gone, came) = (loose(kind, before, after), loose(kind, after, before));
        let mut places: Vec<&Option<String>> = gone.iter().map(|(place, _)| place).collect();
        places.dedup();
        for place in places {
            let at = |list: &[(Option<String>, String)]| -> Vec<String> {
                list.iter()
                    .filter(|(other, _)| other == place)
                    .map(|(_, name)| name.clone())
                    .collect()
            };
            let (from, to) = (at(&gone), at(&came));
            if from.len() == to.len() {
                renames.extend(from.into_iter().zip(to));
            }
        }
    }
    renames
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::SurfaceKind::{Bar, Dock};

    fn surfaces(toml: &str) -> config::Config {
        toml::from_str(toml).expect("configuration")
    }

    fn list(entries: &[(config::SurfaceKind, &str)]) -> Vec<(config::SurfaceKind, String)> {
        entries
            .iter()
            .map(|(kind, name)| (*kind, (*name).to_owned()))
            .collect()
    }

    fn pairs(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
            .collect()
    }

    #[test]
    fn a_preview_opens_what_the_draft_adds_or_brings_out_of_standby() {
        let running = surfaces(
            r#"
            [[surface]]
            type = "bar"
            name = "top"
            [[surface]]
            type = "dock"
            name = "dock"
            enabled = false
            "#,
        );
        let names = |candidate: &config::Config| -> Vec<String> {
            arrivals_by(&running, candidate)
                .iter()
                .map(|surface| surface.name.clone())
                .collect()
        };
        assert!(names(&running).is_empty());
        // Out of standby, added, renamed to.
        let mut awake = running.clone();
        awake.surfaces[1].enabled = Some(true);
        assert_eq!(names(&awake), ["dock"]);
        let mut added = running.clone();
        added.surfaces.push(awake.surfaces[1].clone());
        added.surfaces[2].name = "side".into();
        assert_eq!(names(&added), ["side"]);
        let mut renamed = running.clone();
        renamed.surfaces[0].name = "main".into();
        assert_eq!(names(&renamed), ["main"]);
        // Its geometry or its type under the same name: the running one stays, nothing comes.
        let mut moved = running.clone();
        moved.surfaces[0].edge = Some("bottom".into());
        assert!(names(&moved).is_empty());
    }

    #[test]
    fn a_preview_puts_away_what_the_draft_removes_or_puts_in_standby() {
        let running = surfaces(
            r#"
            [[surface]]
            type = "bar"
            name = "top"
            [[surface]]
            type = "dock"
            name = "dock"
            "#,
        );
        let names = |candidate: &config::Config| -> Vec<String> {
            put_away_by(&running, candidate)
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        assert!(names(&running).is_empty());
        // Its geometry moved: still shown.
        let mut moved = running.clone();
        moved.surfaces[1].edge = Some("left".into());
        assert!(names(&moved).is_empty());
        // Removed, in standby, renamed away: put away. What comes is not the preview's business.
        let mut removed = running.clone();
        removed.surfaces.remove(1);
        assert_eq!(names(&removed).len(), 1);
        let mut asleep = running.clone();
        asleep.surfaces[1].enabled = Some(false);
        assert_eq!(names(&asleep), names(&removed));
        let mut renamed = running.clone();
        renamed.surfaces[1].name = "side".into();
        assert_eq!(names(&renamed), names(&removed));
        // A draft that would show nothing puts nothing away: the way to Settings stays.
        let mut none = running.clone();
        none.surfaces[0].enabled = Some(false);
        none.surfaces[1].enabled = Some(false);
        assert!(names(&none).is_empty());
    }

    #[test]
    fn the_host_set_follows_the_names_the_presence_and_the_screens_not_the_geometry() {
        let running = surfaces(
            r#"
            [[surface]]
            type = "bar"
            name = "top"
            [[surface]]
            type = "dock"
            name = "dock"
            "#,
        );
        assert!(!relaunches_the_host(&running, &running));
        // The geometry is live: the host follows it without a relaunch.
        let mut moved = running.clone();
        moved.surfaces[1].edge = Some("left".into());
        moved.surfaces[1].thickness = Some(72.0);
        assert!(!relaunches_the_host(&running, &moved));
        // Renamed, on another screen, in standby, added, removed, reordered.
        let mut renamed = running.clone();
        renamed.surfaces[1].name = "side".into();
        let mut elsewhere = running.clone();
        elsewhere.surfaces[0].monitor = Some("\\\\.\\DISPLAY2".into());
        let mut asleep = running.clone();
        asleep.surfaces[1].enabled = Some(false);
        let mut added = running.clone();
        let mut second = added.surfaces[1].clone();
        second.name = "second".into();
        added.surfaces.push(second);
        let mut removed = running.clone();
        removed.surfaces.pop();
        let mut reordered = running.clone();
        reordered.surfaces.reverse();
        for candidate in [renamed, elsewhere, asleep, added, removed, reordered] {
            assert!(relaunches_the_host(&running, &candidate), "{candidate:?}");
        }
        // A surface in standby that stays in standby: nothing for the host.
        let mut asleep = running.clone();
        asleep.surfaces[1].enabled = Some(false);
        let mut asleep_elsewhere = asleep.clone();
        asleep_elsewhere.surfaces[1].monitor = Some("\\\\.\\DISPLAY2".into());
        assert!(!relaunches_the_host(&asleep, &asleep_elsewhere));
    }

    #[test]
    fn every_surface_in_standby_is_shown() {
        let mut config = surfaces(
            r#"
            [[surface]]
            type = "dock"
            name = "dock"
            enabled = false
            "#,
        );
        let all = config.effective_surfaces().unwrap();
        assert_eq!(shown_surfaces(&all).len(), 1);
        config.surfaces[0].enabled = Some(true);
        assert_eq!(host_set_of(&config).unwrap()[0].name, "dock");
    }

    #[test]
    fn a_surface_renamed_in_place_is_read_as_renamed() {
        let before = list(&[(Bar, "top"), (Dock, "dock"), (Dock, "side")]);
        assert_eq!(
            renamed_in(
                &before,
                &list(&[(Bar, "top"), (Dock, "main"), (Dock, "side")])
            ),
            pairs(&[("dock", "main")])
        );
        // Two at once, in place, pair in order.
        assert_eq!(
            renamed_in(
                &before,
                &list(&[(Bar, "top"), (Dock, "one"), (Dock, "two")])
            ),
            pairs(&[("dock", "one"), ("side", "two")])
        );
        // Renamed and moved after another surface: no longer in place.
        assert_eq!(
            renamed_in(
                &before,
                &list(&[(Bar, "top"), (Dock, "side"), (Dock, "main")])
            ),
            pairs(&[])
        );
        // A Bar and a Dock never pair, whatever their places.
        assert_eq!(
            renamed_in(&list(&[(Dock, "dock")]), &list(&[(Bar, "dock-bar")])),
            pairs(&[])
        );
    }

    #[test]
    fn a_surface_removed_or_added_is_no_rename() {
        let before = list(&[(Bar, "top"), (Dock, "dock"), (Dock, "side")]);
        for after in [
            // Removed, added at the end, both.
            list(&[(Bar, "top"), (Dock, "side")]),
            list(&[(Bar, "top"), (Dock, "dock"), (Dock, "side"), (Dock, "new")]),
            list(&[(Bar, "top"), (Dock, "side"), (Dock, "new")]),
            // One removed and the other renamed: which is which cannot be told.
            list(&[(Bar, "top"), (Dock, "main")]),
            // Unchanged.
            before.clone(),
        ] {
            assert_eq!(renamed_in(&before, &after), pairs(&[]), "{after:?}");
        }
    }

    #[test]
    fn renamed_reads_the_configurations() {
        let before = surfaces(
            r#"
            [[surface]]
            type = "dock"
            name = "Dock"
            "#,
        );
        let mut after = before.clone();
        after.surfaces[0].name = "Side".into();
        // The names as the core resolves them: trimmed and lowercased.
        assert_eq!(renamed(&before, &after), pairs(&[("dock", "side")]));
    }
}
