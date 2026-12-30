//! Files dragged onto the Dock from the desktop, the Explorer or another window.
//!
//! This module only decides, with no window and no clock: what a drag of N paths over a position of
//! the capsule means (refused, pinned, or put into a group), which commands that sends and where
//! the insertion mark stands. The platform side is GPUI's own `IDropTarget` (registered on every
//! window; it turns the OLE drag into an `ExternalPaths` active drag), wired in `dock.rs`.
//!
//! The drop is the action `dock.pin_path` (`DockAction::PinPath`): its icon
//! is then drawn nowhere until the core's snapshot shows the new item, which the reorder spring
//! carries from where it was let go into its slot, or into the free cell of the group's tile. A
//! path the core refuses never shows, so nothing is carried.

use crate::args::Edge;
use crate::dock::{GROUP_ENTER, GROUP_LEAVE, GroupPinned, Pose, centre_hit, lerp};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Instant;

/// The Dock's method for a dropped path, `"dock.pin_path"`: params `{ path, onto? }`, answer `"ok"`.
pub const PIN_PATH: &str = loof_ipc::dock::method::PIN_PATH;

/// What releasing the dragged paths right now would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing happens: the drop is not accepted here.
    Refuse,
    /// Each path is pinned. The core appends it to the pinned items; nothing says where.
    Pin,
    /// Each path goes into the group shown at this index.
    Group(usize),
}

/// What the capsule shows, in the same unit as the pointer.
pub struct Layout<'a> {
    /// Centre of every item.
    pub centers: &'a [f32],
    /// Whether each item is a group.
    pub groups: &'a [bool],
    /// Side of an item.
    pub size: f32,
}

/// One look at the drag.
pub struct Hover<'a> {
    pub paths: &'a [PathBuf],
    /// The list can pin: the module is present and does not show running applications only.
    pub pinning: bool,
    /// Pointer abscissa, `None` when it is not over the capsule.
    pub x: Option<f32>,
    /// The group the previous look was over, which widens its zone so that a trembling hand does
    /// not leave it.
    pub armed: Option<usize>,
}

/// A dropped path the core can pin: a real, absolute location, which is what `CF_HDROP` carries
/// for files, folders and `.lnk` shortcuts. Virtual items (Control Panel, Recycle Bin) carry no
/// path at all and never get here.
pub fn acceptable(path: &std::path::Path) -> bool {
    path.is_absolute() && path.to_str().is_some_and(|path| !path.trim().is_empty())
}

/// The meaning of the drag at this position. A group is the only item with a meaning of its own in
/// this batch: dropped on an application's centre, a path is pinned as at its edge (opening it with
/// that application comes later), and external drops never form a group.
pub fn decide(hover: &Hover, layout: &Layout) -> Verdict {
    if !hover.pinning || hover.paths.is_empty() || !hover.paths.iter().all(|path| acceptable(path))
    {
        return Verdict::Refuse;
    }
    let Some(x) = hover.x else {
        return Verdict::Refuse;
    };
    let reach = if hover.armed.is_some() {
        GROUP_LEAVE
    } else {
        GROUP_ENTER
    };
    match centre_hit(layout.centers, usize::MAX, x, layout.size * reach) {
        Some(index) if layout.groups.get(index).copied().unwrap_or(false) => Verdict::Group(index),
        _ => Verdict::Pin,
    }
}

/// Parameters of the `dock.pin_path` of each path, in order: `onto` is the key of the group the
/// paths go into, absent to append them to the pinned items.
pub fn commands(paths: &[PathBuf], onto: Option<&str>) -> Vec<Value> {
    paths
        .iter()
        .filter_map(|path| path.to_str())
        .map(|path| match onto {
            Some(onto) => json!({ "path": path, "onto": onto }),
            None => json!({ "path": path }),
        })
        .collect()
}

/// Rank, among the items shown, before which a pinned path appears: after the pinned block, which
/// is where the core appends. With the pinned applications grouped at the end, or not grouped, the
/// new item can only be last.
pub fn landing_rank(pinned: &[bool], mode: GroupPinned) -> usize {
    match mode {
        GroupPinned::Start => pinned.iter().filter(|pinned| **pinned).count(),
        GroupPinned::End | GroupPinned::Ungrouped => pinned.len(),
    }
}

/// Abscissa of the insertion mark before the item of rank `rank`: halfway between its two
/// neighbours, half a stride beyond the first and the last. `empty` stands for a capsule with no
/// item.
pub fn mark_x(centers: &[f32], rank: usize, stride: f32, empty: f32) -> f32 {
    match (
        rank.checked_sub(1).and_then(|r| centers.get(r)),
        centers.get(rank),
    ) {
        (Some(before), Some(after)) => (before + after) / 2.,
        (None, Some(after)) => after - stride / 2.,
        (Some(before), None) => before + stride / 2.,
        (None, None) => empty,
    }
}

/// How long a drop waits for the core's snapshot to show what it pinned, in milliseconds. Past it
/// (the core refused the path, or it was pinned already), nothing is carried.
pub const ARRIVAL_WAIT_MS: u64 = 1_500;

/// A drop the core has not shown yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrival {
    /// Where the paths were let go, along the edge, in the window.
    pub along: f32,
    /// The group they go into, `None` for the end of the pinned items.
    pub onto: Option<String>,
    /// What was there at the drop: the keys of the pinned items, or of the items of the group.
    pub known: Vec<String>,
    /// Past this instant the drop is not waited for any more.
    pub until: Instant,
}

impl Arrival {
    pub fn waits(&self, now: Instant) -> bool {
        now < self.until
    }

    /// The first of `shown` (the pinned items of a snapshot, or the items of the group) that was
    /// not there at the drop: the item it brought.
    pub fn newcomer<'a>(&self, shown: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
        shown
            .into_iter()
            .find(|key| !self.known.iter().any(|known| known == key))
    }
}

/// How far each item of `after` is drawn back to stay where it was in `before` (both `(key,
/// centre)` along the edge, in the window), so that the hole the new item lands in opens as the
/// items return to their places. A new item had no place.
pub fn openings(before: &[(String, f32)], after: &[(String, f32)]) -> Vec<f32> {
    after
        .iter()
        .map(|(key, center)| {
            before
                .iter()
                .find(|(was, _)| was == key)
                .map_or(0., |(_, was)| was - center)
        })
        .collect()
}

/// Where an icon carried into a tile lands, from the centre of the tile at rest in the axes of a
/// pose (along the edge, toward it), and the scale it then has: the free cell at `cell` (from the
/// centre of the tile, y down), `side` px wide, in a tile of icons `icon` px wide whose item is
/// `size` px wide and magnified `wave` from its screen edge.
pub fn cell_target(
    edge: Edge,
    cell: (f32, f32),
    side: f32,
    icon: f32,
    size: f32,
    wave: f32,
) -> (f32, f32, f32) {
    let (along, toward) = crate::dock_group::cell_axes(edge, cell);
    // Magnified from its screen edge, the tile's centre moves into the screen.
    (
        along * wave,
        toward * wave - (wave - 1.) * size / 2.,
        side * wave / icon.max(1.),
    )
}

/// Pose of an icon carried into a tile: the spring's `pose` along the edge, drawn to the cell's
/// `toward` and shrunk to its `scale` as it nears it (its `lift` falls to 0).
pub fn into_cell(pose: Pose, lift: f32, toward: f32, scale: f32) -> Pose {
    let near = 1. - lift.clamp(0., 1.);
    Pose {
        dx: pose.dx,
        dy: lerp(pose.dy, toward, near),
        scale: pose.scale * lerp(1., scale, near),
        tilt_deg: pose.tilt_deg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> PathBuf {
        PathBuf::from(format!("C:\\Users\\alex\\{name}"))
    }

    /// Four items 48 apart, the third one a group; size 40, so the group zone is ±12 and, once
    /// armed, ±22.
    const CENTERS: [f32; 4] = [20., 68., 116., 164.];
    const GROUPS: [bool; 4] = [false, false, true, false];

    fn layout() -> Layout<'static> {
        Layout {
            centers: &CENTERS,
            groups: &GROUPS,
            size: 40.,
        }
    }

    fn look(paths: &[PathBuf], x: Option<f32>, armed: Option<usize>) -> Verdict {
        decide(
            &Hover {
                paths,
                pinning: true,
                x,
                armed,
            },
            &layout(),
        )
    }

    #[test]
    fn free_space_and_edges_pin() {
        let paths = [path("report.docx")];
        // Past the last item, in the gap between two, over the edge of one.
        for x in [260., 92., 80., 8.] {
            assert_eq!(look(&paths, Some(x), None), Verdict::Pin, "at {x}");
        }
    }

    #[test]
    fn the_centre_of_a_group_puts_the_paths_into_it() {
        let paths = [path("a.exe"), path("b.lnk")];
        assert_eq!(look(&paths, Some(116.), None), Verdict::Group(2));
        assert_eq!(look(&paths, Some(127.), None), Verdict::Group(2));
        assert_eq!(look(&paths, Some(129.), None), Verdict::Pin);
    }

    #[test]
    fn the_centre_of_an_application_pins_and_never_groups() {
        let paths = [path("Projects")];
        for centre in [20., 68., 164.] {
            assert_eq!(look(&paths, Some(centre), None), Verdict::Pin);
        }
    }

    #[test]
    fn an_armed_group_keeps_the_drop_while_the_pointer_trembles() {
        let paths = [path("a.exe")];
        // 18 px from the centre: outside the zone when entering, inside once armed.
        assert_eq!(look(&paths, Some(134.), None), Verdict::Pin);
        assert_eq!(look(&paths, Some(134.), Some(2)), Verdict::Group(2));
        assert_eq!(look(&paths, Some(142.), Some(2)), Verdict::Pin);
    }

    #[test]
    fn nothing_is_accepted_off_the_capsule_or_in_a_list_that_cannot_pin() {
        let paths = [path("a.exe")];
        assert_eq!(look(&paths, None, None), Verdict::Refuse);
        let running = Hover {
            paths: &paths,
            pinning: false,
            x: Some(116.),
            armed: None,
        };
        assert_eq!(decide(&running, &layout()), Verdict::Refuse);
    }

    #[test]
    fn only_real_absolute_paths_are_accepted() {
        assert_eq!(look(&[], Some(20.), None), Verdict::Refuse);
        for bad in [
            "",
            "   ",
            "report.docx",
            "..\\report.docx",
            "https://example.org",
        ] {
            let paths = [path("ok.exe"), PathBuf::from(bad)];
            assert_eq!(look(&paths, Some(20.), None), Verdict::Refuse, "{bad:?}");
        }
        for good in [
            "C:\\Program Files\\App\\app.exe",
            "C:\\Users\\alex\\Desktop\\Project",
            "\\\\server\\share\\doc.pdf",
        ] {
            assert_eq!(
                look(&[PathBuf::from(good)], Some(20.), None),
                Verdict::Pin,
                "{good:?}"
            );
        }
    }

    #[test]
    fn each_path_is_pinned_in_order_into_the_group_when_there_is_one() {
        let paths = [path("one.exe"), path("two.lnk"), path("three")];
        assert_eq!(
            commands(&paths, None),
            [
                json!({ "path": "C:\\Users\\alex\\one.exe" }),
                json!({ "path": "C:\\Users\\alex\\two.lnk" }),
                json!({ "path": "C:\\Users\\alex\\three" }),
            ]
        );
        let into = commands(&paths[..2], Some("group:3"));
        assert_eq!(
            into,
            [
                json!({ "path": "C:\\Users\\alex\\one.exe", "onto": "group:3" }),
                json!({ "path": "C:\\Users\\alex\\two.lnk", "onto": "group:3" }),
            ]
        );
    }

    #[test]
    fn the_mark_stands_after_the_pinned_block() {
        let pinned = [true, true, false, false];
        assert_eq!(landing_rank(&pinned, GroupPinned::Start), 2);
        assert_eq!(landing_rank(&pinned, GroupPinned::End), 4);
        assert_eq!(landing_rank(&pinned, GroupPinned::Ungrouped), 4);
        assert_eq!(landing_rank(&[false, false], GroupPinned::Start), 0);
    }

    #[test]
    fn the_mark_sits_between_neighbours_and_beyond_the_ends() {
        let centers = [20., 68., 116.];
        assert_eq!(mark_x(&centers, 1, 48., 0.), 44.);
        assert_eq!(mark_x(&centers, 0, 48., 0.), -4.);
        assert_eq!(mark_x(&centers, 3, 48., 0.), 140.);
        assert_eq!(mark_x(&[], 0, 48., 12.), 12.);
    }

    // ── The icon carried home ──

    fn arrival(known: &[&str], until: Instant) -> Arrival {
        Arrival {
            along: 100.,
            onto: None,
            known: known.iter().map(|key| key.to_string()).collect(),
            until,
        }
    }

    #[test]
    fn the_item_a_drop_brings_is_the_first_one_not_there_before() {
        let now = Instant::now();
        let waiting = arrival(&["a", "b"], now + std::time::Duration::from_millis(10));
        assert_eq!(waiting.newcomer(["a", "x", "b", "y"]), Some("x"));
        // Refused, or already pinned: the state brings nothing new.
        assert_eq!(waiting.newcomer(["a", "b"]), None);
        assert_eq!(waiting.newcomer([]), None);
        assert!(waiting.waits(now));
        assert!(!waiting.waits(now + std::time::Duration::from_millis(10)));
    }

    #[test]
    fn the_others_start_where_they_were_and_open_the_hole() {
        let before = [("a".to_string(), 20.), ("b".to_string(), 68.)];
        // The capsule grew by one item around its centre, the new one between a and b.
        let after = [
            ("a".to_string(), -4.),
            ("new".to_string(), 44.),
            ("b".to_string(), 92.),
        ];
        assert_eq!(openings(&before, &after), [24., 0., -24.]);
        assert_eq!(openings(&[], &after), [0., 0., 0.]);
    }

    #[test]
    fn an_icon_carried_into_a_tile_aims_at_its_free_cell() {
        // At rest on a bottom Dock: the cell itself, the icon at the cell's size.
        assert_eq!(
            cell_target(Edge::Bottom, (5., -3.), 10., 40., 48., 1.),
            (5., -3., 0.25)
        );
        // Magnified twice from its screen edge: the cell scales with the tile, whose centre
        // rises half an item into the screen.
        assert_eq!(
            cell_target(Edge::Bottom, (5., -3.), 10., 40., 48., 2.),
            (10., -6. - 24., 0.5)
        );
        // A top Dock reads the tile upside down; a side Dock turned a quarter.
        assert_eq!(
            cell_target(Edge::Top, (5., -3.), 10., 40., 48., 1.),
            (5., 3., 0.25)
        );
        assert_eq!(
            cell_target(Edge::Left, (5., -3.), 10., 40., 48., 1.),
            (-3., -5., 0.25)
        );
    }

    #[test]
    fn a_carried_icon_shrinks_into_the_cell_as_it_nears_it() {
        let lifted = Pose {
            dx: -60.,
            dy: -12.,
            scale: 2.,
            tilt_deg: 8.,
        };
        // Far away, fully lifted: the spring's own pose.
        assert_eq!(into_cell(lifted, 1., -4., 0.25), lifted);
        // Landed: in the cell, at its size.
        let landed = Pose {
            dx: 3.,
            dy: 0.,
            scale: 1.,
            tilt_deg: 0.,
        };
        assert_eq!(
            into_cell(landed, 0., -4., 0.25),
            Pose {
                dx: 3.,
                dy: -4.,
                scale: 0.25,
                tilt_deg: 0.,
            }
        );
        // Halfway, halfway there.
        let half = into_cell(landed, 0.5, -4., 0.25);
        assert_eq!((half.dy, half.scale), (-2., 0.625));
    }
}
