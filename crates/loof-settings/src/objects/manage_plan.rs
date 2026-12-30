//! The pure part of "Manage applications" (`manage.rs`): where a drop lands on an item, and the
//! core commands it comes down to.
//!
//! The pinned items are a tree of one level: top-level applications and groups, a group holding
//! applications and never another group. Here only the shape matters, as ids; labels
//! and icons stay with the dialog.

/// The pinned items by id: each top-level item with, for a group, the ids of its applications.
pub(crate) type Shape = Vec<(String, Option<Vec<String>>)>;

/// Where on an item a drop lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// On the leading edge: the dragged item goes before.
    Before,
    /// On the trailing edge: the dragged item goes after.
    After,
    /// On the middle: the dragged application joins the item, forming a group around an
    /// application.
    Onto,
}

/// Share of an item's width that each edge takes, when its middle can take a drop too.
const EDGE: f32 = 0.25;

/// Where a drop at `fraction` (0 to 1) of an item's width lands. Where the middle takes no drop,
/// the item halves into a leading and a trailing edge.
pub(crate) fn place_in(fraction: f32, middle: bool) -> Place {
    if !middle {
        if fraction < 0.5 {
            Place::Before
        } else {
            Place::After
        }
    } else if fraction < EDGE {
        Place::Before
    } else if fraction > 1. - EDGE {
        Place::After
    } else {
        Place::Onto
    }
}

/// What a dragged item is dropped on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// An item, top-level or inside a group.
    Item(String),
    /// The empty part of the Dock's grid: the end of the Dock.
    Grid,
    /// The empty part of an unfolded group: the end of that group.
    Group(String),
}

/// A command for the core, by ids of the pinned tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Op {
    Group {
        id: String,
        onto: String,
    },
    Ungroup {
        id: String,
    },
    Reorder {
        ids: Vec<String>,
        group: Option<String>,
    },
}

/// Where an item stands: its index at the top level, and inside the group there when it is one of
/// its applications.
#[derive(Clone, Copy)]
struct Spot {
    top: usize,
    inner: Option<usize>,
}

fn spot(shape: &Shape, id: &str) -> Option<Spot> {
    shape.iter().enumerate().find_map(|(top, (item, items))| {
        if item == id {
            return Some(Spot { top, inner: None });
        }
        let inner = items.as_ref()?.iter().position(|inner| inner == id)?;
        Some(Spot {
            top,
            inner: Some(inner),
        })
    })
}

fn top_ids(shape: &Shape) -> Vec<String> {
    shape.iter().map(|(id, _)| id.clone()).collect()
}

fn items_of(shape: &Shape, group: &str) -> Vec<String> {
    shape
        .iter()
        .find(|(id, _)| id == group)
        .and_then(|(_, items)| items.clone())
        .unwrap_or_default()
}

/// What the core does for `Ungroup`: the application lands right after its group, which goes when
/// that leaves it empty.
fn ungrouped(shape: &Shape, id: &str) -> Shape {
    let mut next = shape.clone();
    if let Some(Spot {
        top,
        inner: Some(inner),
    }) = spot(shape, id)
    {
        let items = next[top].1.as_mut().expect("a group holds the application");
        items.remove(inner);
        if items.is_empty() {
            next[top] = (id.to_owned(), None);
        } else {
            next.insert(top + 1, (id.to_owned(), None));
        }
    }
    next
}

/// What the core does for `Group` into the group `group`: the application leaves its place and
/// ends the group; a group it empties goes.
fn joined(shape: &Shape, id: &str, group: &str) -> Shape {
    let mut next = shape.clone();
    match spot(&next, id) {
        Some(Spot { top, inner: None }) => {
            next.remove(top);
        }
        Some(Spot {
            top,
            inner: Some(inner),
        }) => {
            let items = next[top].1.as_mut().expect("a group holds the application");
            items.remove(inner);
            if items.is_empty() {
                next.remove(top);
            }
        }
        None => {}
    }
    if let Some((_, Some(items))) = next.iter_mut().find(|(item, _)| item == group) {
        items.push(id.to_owned());
    }
    next
}

/// `ids` with `id` moved next to `next_to`, or to the end when `next_to` is `None`.
fn moved(ids: &[String], id: &str, next_to: Option<(&str, Place)>) -> Vec<String> {
    let mut next: Vec<String> = ids.iter().filter(|other| *other != id).cloned().collect();
    let at = match next_to {
        Some((anchor, place)) => next.iter().position(|other| other == anchor).map(|index| {
            if place == Place::Before {
                index
            } else {
                index + 1
            }
        }),
        None => None,
    };
    next.insert(at.unwrap_or(next.len()), id.to_owned());
    next
}

/// The reorder `Op` that turns `before` into `after`; none when they are the same.
fn reorder(before: Vec<String>, after: Vec<String>, group: Option<&str>) -> Option<Op> {
    (before != after).then(|| Op::Reorder {
        ids: after,
        group: group.map(str::to_owned),
    })
}

/// The commands for dropping `dragged` on `target` at `place`, in the order the core runs them;
/// none when the drop changes nothing or is not allowed.
///
/// A group is only ever reordered at the top level. An application dropped on the middle of an
/// application forms a group around it, on a group it joins it; dropped on the edge of an item
/// inside a group it goes there, and on the edge of a top-level item it leaves its group, if it
/// had one, and goes there.
pub(crate) fn plan(shape: &Shape, dragged: &str, target: &Target, place: Place) -> Vec<Op> {
    let Some(from) = spot(shape, dragged) else {
        return Vec::new();
    };
    let is_group = from.inner.is_none() && shape[from.top].1.is_some();
    let source_group = from.inner.map(|_| shape[from.top].0.as_str());
    let id = dragged.to_owned();
    match target {
        Target::Grid => {
            let mut ops = Vec::new();
            let mut now = shape.clone();
            if from.inner.is_some() {
                ops.push(Op::Ungroup { id: id.clone() });
                now = ungrouped(&now, dragged);
            }
            ops.extend(reorder(
                top_ids(&now),
                moved(&top_ids(&now), dragged, None),
                None,
            ));
            ops
        }
        Target::Group(group) => {
            if is_group || source_group == Some(group.as_str()) {
                return Vec::new();
            }
            vec![Op::Group {
                id,
                onto: group.clone(),
            }]
        }
        Target::Item(item) if item == dragged => Vec::new(),
        Target::Item(item) => {
            let Some(to) = spot(shape, item) else {
                return Vec::new();
            };
            let Some(group) = to.inner.map(|_| shape[to.top].0.clone()) else {
                return plan_top(shape, dragged, from, item, place);
            };
            // Inside a group: an application joins it if it is not there, then takes its place.
            if is_group {
                return Vec::new();
            }
            let mut ops = Vec::new();
            let mut now = shape.clone();
            if source_group != Some(group.as_str()) {
                ops.push(Op::Group {
                    id: id.clone(),
                    onto: group.clone(),
                });
                now = joined(&now, dragged, &group);
            }
            let place = if place == Place::Onto {
                Place::After
            } else {
                place
            };
            let before = items_of(&now, &group);
            let after = moved(&before, dragged, Some((item, place)));
            ops.extend(reorder(before, after, Some(&group)));
            ops
        }
    }
}

/// A drop on a top-level item `item`.
fn plan_top(shape: &Shape, dragged: &str, from: Spot, item: &str, place: Place) -> Vec<Op> {
    let is_group = from.inner.is_none() && shape[from.top].1.is_some();
    if place == Place::Onto {
        // Nothing nests, and an application dropped on its own group is already there.
        let own = from.inner.is_some_and(|_| shape[from.top].0 == item);
        return if is_group || own {
            Vec::new()
        } else {
            vec![Op::Group {
                id: dragged.to_owned(),
                onto: item.to_owned(),
            }]
        };
    }
    let mut ops = Vec::new();
    let mut now = shape.clone();
    if from.inner.is_some() {
        ops.push(Op::Ungroup {
            id: dragged.to_owned(),
        });
        now = ungrouped(&now, dragged);
    }
    // The group the application was alone in went with the ungrouping: the application already
    // stands where that group was.
    if spot(&now, item).is_none() {
        return ops;
    }
    let before = top_ids(&now);
    let after = moved(&before, dragged, Some((item, place)));
    ops.extend(reorder(before, after, None));
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `a`, `g` holding `b` and `c`, `d`, `e`.
    fn shape() -> Shape {
        let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
        vec![
            ("a".into(), None),
            ("g".into(), Some(ids(&["b", "c"]))),
            ("d".into(), None),
            ("e".into(), None),
        ]
    }

    fn strings(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn item(id: &str) -> Target {
        Target::Item(id.to_owned())
    }

    fn reorder_top(ids: &[&str]) -> Op {
        Op::Reorder {
            ids: strings(ids),
            group: None,
        }
    }

    #[test]
    fn a_drop_lands_on_an_edge_or_the_middle() {
        assert_eq!(place_in(0.1, true), Place::Before);
        assert_eq!(place_in(0.5, true), Place::Onto);
        assert_eq!(place_in(0.9, true), Place::After);
        // Where the middle takes nothing the item halves.
        assert_eq!(place_in(0.4, false), Place::Before);
        assert_eq!(place_in(0.5, false), Place::After);
    }

    #[test]
    fn top_level_items_reorder_on_the_edges() {
        assert_eq!(
            plan(&shape(), "e", &item("a"), Place::Before),
            [reorder_top(&["e", "a", "g", "d"])]
        );
        assert_eq!(
            plan(&shape(), "a", &item("d"), Place::After),
            [reorder_top(&["g", "d", "a", "e"])]
        );
        // A group is reordered like an application; dropping back in place changes nothing.
        assert_eq!(
            plan(&shape(), "g", &item("e"), Place::After),
            [reorder_top(&["a", "d", "e", "g"])]
        );
        assert!(plan(&shape(), "a", &item("g"), Place::Before).is_empty());
        assert!(plan(&shape(), "d", &item("d"), Place::Before).is_empty());
    }

    #[test]
    fn the_middle_groups_applications_and_never_nests_groups() {
        let group = |id: &str, onto: &str| {
            vec![Op::Group {
                id: id.into(),
                onto: onto.into(),
            }]
        };
        assert_eq!(
            plan(&shape(), "a", &item("d"), Place::Onto),
            group("a", "d")
        );
        assert_eq!(
            plan(&shape(), "a", &item("g"), Place::Onto),
            group("a", "g")
        );
        // From inside a group, onto an application or another group.
        assert_eq!(
            plan(&shape(), "b", &item("d"), Place::Onto),
            group("b", "d")
        );
        // A group is never dropped on the middle of anything; nor an application on its own group.
        assert!(plan(&shape(), "g", &item("d"), Place::Onto).is_empty());
        assert!(plan(&shape(), "b", &item("g"), Place::Onto).is_empty());
    }

    #[test]
    fn dragging_out_of_a_group_ungroups_then_places() {
        // On the edge of an item: it leaves the group, then goes there.
        assert_eq!(
            plan(&shape(), "b", &item("e"), Place::Before),
            [
                Op::Ungroup { id: "b".into() },
                reorder_top(&["a", "g", "d", "b", "e"])
            ]
        );
        // Right after its own group is where the core lands it: nothing more to do.
        assert_eq!(
            plan(&shape(), "b", &item("g"), Place::After),
            [Op::Ungroup { id: "b".into() }]
        );
        assert_eq!(
            plan(&shape(), "b", &item("g"), Place::Before),
            [
                Op::Ungroup { id: "b".into() },
                reorder_top(&["a", "b", "g", "d", "e"])
            ]
        );
        // On the empty part of the Dock: the end, past the place right after its group.
        assert_eq!(
            plan(&shape(), "c", &Target::Grid, Place::After),
            [
                Op::Ungroup { id: "c".into() },
                reorder_top(&["a", "g", "d", "e", "c"])
            ]
        );
    }

    #[test]
    fn an_application_alone_in_its_group_takes_the_place_of_the_group() {
        let alone: Shape = vec![
            ("a".into(), None),
            ("g".into(), Some(strings(&["b"]))),
            ("d".into(), None),
        ];
        // The group goes with the ungrouping: nothing is left to place against.
        assert_eq!(
            plan(&alone, "b", &item("g"), Place::Before),
            [Op::Ungroup { id: "b".into() }]
        );
        assert_eq!(
            plan(&alone, "b", &item("a"), Place::Before),
            [
                Op::Ungroup { id: "b".into() },
                reorder_top(&["b", "a", "d"])
            ]
        );
    }

    #[test]
    fn the_empty_part_of_the_dock_moves_to_the_end() {
        assert_eq!(
            plan(&shape(), "a", &Target::Grid, Place::After),
            [reorder_top(&["g", "d", "e", "a"])]
        );
        assert!(plan(&shape(), "e", &Target::Grid, Place::After).is_empty());
    }

    #[test]
    fn dropping_inside_a_group_joins_it_and_orders_there() {
        let reorder_in = |ids: &[&str]| Op::Reorder {
            ids: strings(ids),
            group: Some("g".into()),
        };
        // From the same group: a reorder.
        assert_eq!(
            plan(&shape(), "c", &item("b"), Place::Before),
            [reorder_in(&["c", "b"])]
        );
        assert!(plan(&shape(), "b", &item("c"), Place::Before).is_empty());
        // From the Dock: it joins at the end, then takes its place.
        assert_eq!(
            plan(&shape(), "a", &item("b"), Place::Before),
            [
                Op::Group {
                    id: "a".into(),
                    onto: "g".into()
                },
                reorder_in(&["a", "b", "c"])
            ]
        );
        // Dropped after the last one it is already there.
        assert_eq!(
            plan(&shape(), "a", &item("c"), Place::After),
            [Op::Group {
                id: "a".into(),
                onto: "g".into()
            }]
        );
        // Another application of the Dock does the same; a group never goes inside a group.
        assert_eq!(
            plan(&shape(), "d", &item("b"), Place::Before),
            [
                Op::Group {
                    id: "d".into(),
                    onto: "g".into()
                },
                reorder_in(&["d", "b", "c"])
            ]
        );
        assert!(plan(&shape(), "g", &item("b"), Place::Before).is_empty());
    }

    #[test]
    fn the_empty_part_of_a_group_adds_to_it() {
        assert_eq!(
            plan(&shape(), "e", &Target::Group("g".into()), Place::After),
            [Op::Group {
                id: "e".into(),
                onto: "g".into()
            }]
        );
        assert!(plan(&shape(), "b", &Target::Group("g".into()), Place::After).is_empty());
        assert!(plan(&shape(), "g", &Target::Group("g".into()), Place::After).is_empty());
    }

    #[test]
    fn unknown_ids_plan_nothing() {
        assert!(plan(&shape(), "zzz", &item("a"), Place::Before).is_empty());
        assert!(plan(&shape(), "a", &item("zzz"), Place::Before).is_empty());
    }
}
